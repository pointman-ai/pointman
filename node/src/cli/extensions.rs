//! `pointman add | upgrade | remove | list` and `pointman agent <name> add|remove <ext>` (MB-330, P1 of
//! docs/dev/rust-cli-switch.md): this machine's extensions, as cli.py's cmd_add, cmd_upgrade, cmd_remove,
//! cmd_list and cmd_agent_extensions do them, with the same arguments and the same lines.
//!
//! What they call in agent/extensions.py is here too: core's catalogue, the range each extension is kept
//! to (`resolve`, requirements.json), core's package fetched, its hash checked and unpacked beside the
//! versions already there (`from_core`), development copies, and the versions that didn't start here
//! (failed.json). `upgrade` with no names then updates the node itself (node_update.py), and `remove`
//! puts back a client's MCP server the node had moved (mcp_move.put_back).
//!
//! The files are the Python node's, as they are, so both nodes and both CLIs read the same: node-allow.toml's
//! `extensions` (edited as tomlkit does, comments kept), and in the node's state folder
//! `extensions/enabled.json`, `requirements.json`, `failed.json`, and `mcp-moved.json`.

use std::collections::BTreeMap;
use std::fmt::Display;
use std::io::Read;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use ureq::http::{HeaderMap, Method, Request};

use super::api::{self, Core};
use super::Board;
use crate::config;
use crate::extensions::manifest::Manifest;
use crate::extensions::version;

// ------------------------------------------------------------------------------- the commands' arguments

#[derive(clap::Args)]
pub struct AddArgs {
    /// Its name, with versions as uv has them: rota, rota==0.3.0, 'rota>=0.4,<1', rota@latest; or its repo
    /// (owner/pointman-rota); or a folder, for development
    pub spec: String,
    /// Another machine's node [default: this one]
    #[arg(long)]
    pub node: Option<String>,
}

#[derive(clap::Args)]
pub struct UpgradeArgs {
    /// Which extensions [default: every one installed there, and the node]
    pub names: Vec<String>,
    /// Another machine's node [default: this one]
    #[arg(long)]
    pub node: Option<String>,
}

#[derive(clap::Args)]
pub struct RemoveArgs {
    pub name: String,
    /// Another machine's node [default: this one]
    #[arg(long)]
    pub node: Option<String>,
}

#[derive(clap::Args)]
pub struct ListArgs {
    /// Another node's, as core last heard them
    #[arg(long)]
    pub node: Option<String>,
    /// Every extension in the workspace: where it runs, whether it's ready or needs signing in, the nodes
    /// running it
    #[arg(long)]
    pub all: bool,
}

#[derive(clap::Args)]
pub struct AgentArgs {
    /// <name> [add|remove <extension>]
    #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
    pub words: Vec<String>,
}

// ------------------------------------------------------------------------------- what goes wrong

/// What went wrong, where it changes what's said.
#[derive(Debug)]
enum Fail {
    /// Core has no package for it (extensions.py's NotInCatalogue).
    NotInCatalogue(String),
    /// Core couldn't be reached, or wouldn't answer a read (httpx's HTTPError there).
    Unreachable(String),
    /// Said as it is, with nothing before it (a SystemExit inside the command there).
    Said(String),
}

impl Display for Fail {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Fail::NotInCatalogue(m) | Fail::Unreachable(m) | Fail::Said(m) => f.write_str(m),
        }
    }
}

impl std::error::Error for Fail {}

fn said(msg: impl Into<String>) -> anyhow::Error {
    Fail::Said(msg.into()).into()
}

fn is(e: &anyhow::Error, f: fn(&Fail) -> bool) -> bool {
    e.downcast_ref::<Fail>().is_some_and(f)
}

/// Python's SystemExit with a message: it on stderr, and exit code 1.
fn exit(msg: impl Display) -> ! {
    eprintln!("{msg}");
    std::process::exit(1)
}

// ------------------------------------------------------------------------------- this machine

/// What the commands read here: agent.toml (core, the tokens, the node's name, its `extensions` and
/// `extensions_dir`), the node's state folder, and its allowlist.
struct Here {
    board: Board,
    extensions_dir: PathBuf,
    state_dir: PathBuf,
    allow_file: PathBuf,
    /// agent.toml's `extensions`
    configured: Vec<String>,
}

impl Here {
    fn load() -> Result<Here> {
        let board = super::board()?;
        let table: toml::Table = std::fs::read_to_string(config::default_config_path())
            .ok()
            .and_then(|t| t.parse().ok())
            .unwrap_or_default();
        Ok(Here {
            board,
            extensions_dir: config::extensions_dir(None),
            state_dir: crate::extensions::default_state_dir(),
            allow_file: allow_file(),
            configured: toml_strings(table.get("extensions")),
        })
    }

    /// Whether `--node` names this node (or nothing).
    fn is_here(&self, node: Option<&str>) -> bool {
        node.is_none_or(|n| n.is_empty() || n == self.board.name)
    }

    fn raw(&self) -> Result<Raw> {
        Raw::new(&self.board.server, &self.board.token)
    }
}

fn toml_strings(v: Option<&toml::Value>) -> Vec<String> {
    v.and_then(|v| v.as_array())
        .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())
        .unwrap_or_default()
}

/// The node's own allowlist (extensions.py's allow_file): `$POINTMAN_NODE_ALLOW`, else node-allow.toml.
fn allow_file() -> PathBuf {
    match config::env("NODE_ALLOW") {
        Some(p) => config::expand(Path::new(&p)),
        None => crate::wakes::default_allow_file(),
    }
}

/// Core as this machine's person, asked for once and only when a command needs it (cli.py's `_as_owner`),
/// with the workspace it acts in.
struct Owner<'a> {
    board: &'a Board,
    got: std::cell::OnceCell<(Core, String)>,
}

impl<'a> Owner<'a> {
    fn new(board: &'a Board) -> Owner<'a> {
        Owner { board, got: std::cell::OnceCell::new() }
    }

    /// `what` is said if there's no token of theirs here: "`pointman add rota` acts as you: …".
    fn get(&self, what: &str) -> Result<(&Core, &str)> {
        if self.got.get().is_none() {
            let core = self
                .board
                .as_person()
                .map_err(|e| said(e.to_string().replacen("this acts as you", &format!("{what} acts as you"), 1)))?;
            let ws = api::workspace(&core).map_err(|e| said(server_said(&e, "GET", "/v1/me")))?;
            let _ = self.got.set((core, ws));
        }
        let (core, ws) = self.got.get().expect("set above");
        Ok((core, ws.as_str()))
    }

    /// A call as them; what core refused is said as RemoteAdmin's SystemExit says it.
    fn call(&self, what: &str, method: &str, path: &str, body: Option<&Value>) -> Result<Value> {
        let (core, ws) = self.get(what)?;
        let path = path.replace("{ws}", ws);
        core.call(method, &path, body).map_err(|e| said(server_said(&e, method, &path)))
    }

    fn extensions(&self, what: &str) -> Result<Vec<Value>> {
        Ok(items(&self.call(what, "GET", "/v1/workspaces/{ws}/extensions", None)?).to_vec())
    }

    fn add_extension(&self, what: &str, repo: &str, tag: Option<&str>) -> Result<Value> {
        self.call(what, "POST", "/v1/workspaces/{ws}/extensions", Some(&json!({"repo": repo, "tag": tag})))
    }

    fn install_extension(&self, what: &str, ext: &str, machine: &str, want: Option<&str>) -> Result<Value> {
        let mut body = json!({"machine": machine});
        if let Some(w) = want {
            body["want"] = json!(w);
        }
        let path = format!("/v1/workspaces/{{ws}}/extensions/{}/install", super::health::encode(ext));
        self.call(what, "POST", &path, Some(&body))
    }
}

/// What core refused, as RemoteAdmin says it: "server: <core's message>" (api::Core says "<method> <path>:
/// <status> <message>"). Not reaching it is said as it is.
fn server_said(e: &anyhow::Error, method: &str, path: &str) -> String {
    let text = e.to_string();
    let detail = text
        .strip_prefix(&format!("{method} {path}: "))
        .and_then(|rest| rest.split_once(' '))
        .filter(|(status, _)| status.len() == 3 && status.parse::<u16>().is_ok());
    match detail {
        Some((_, d)) => format!("server: {d}"),
        None => text,
    }
}

/// Whether there's a token of this machine's person here that needs no asking (cli.py's has_person_token):
/// agent.toml's admin_token, or one in this Mac's Keychain (looked for, not read: no prompt).
fn has_person_token(board: &Board) -> bool {
    board.admin_token.is_some()
        || (cfg!(target_os = "macos")
            && which("security").is_some_and(|security| {
                Command::new(security)
                    .args(["find-generic-password", "-s", KEYCHAIN_SERVICE, "-a", &board.server])
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status()
                    .is_ok_and(|s| s.success())
            }))
}

/// keychain.py's service for the person's token (as cli/mod.rs reads it).
const KEYCHAIN_SERVICE: &str = "ai.pointman.person";

// ------------------------------------------------------------------------------- core's bytes

/// Core with this machine's token, for its answers as they come: a status to tell apart, headers that say
/// what a package is, bytes (a package, the node's builds), which api::Core's JSON calls don't give.
struct Raw {
    server: String,
    token: String,
    agent: ureq::Agent,
}

struct Answer {
    status: u16,
    headers: HeaderMap,
    body: Vec<u8>,
}

impl Answer {
    fn header(&self, name: &str) -> &str {
        self.headers.get(name).and_then(|v| v.to_str().ok()).unwrap_or("")
    }

    /// Its text, cut to `n` characters (Python's `r.text[:n]`).
    fn text(&self, n: usize) -> String {
        String::from_utf8_lossy(&self.body).chars().take(n).collect()
    }

    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or(Value::Null)
    }

    /// Core's `{"error": {…}}` in it, or an empty object (extensions.py's `_error`).
    fn error(&self) -> Map<String, Value> {
        self.json().get("error").and_then(Value::as_object).cloned().unwrap_or_default()
    }

    /// The file name its Content-Disposition gives (node_update.py's `filename="?([^";]+)`).
    fn filename(&self) -> String {
        let cd = self.header("content-disposition");
        let Some(at) = cd.find("filename=") else { return String::new() };
        let rest = &cd[at + "filename=".len()..];
        let rest = rest.strip_prefix('"').unwrap_or(rest);
        rest.chars().take_while(|c| *c != '"' && *c != ';').collect()
    }
}

impl Raw {
    fn new(server: &str, token: &str) -> Result<Raw> {
        let server = server.trim().trim_end_matches('/').to_string();
        let mut config = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .user_agent(format!("pointman/{}", env!("CARGO_PKG_VERSION")));
        if server.starts_with("https://") {
            config = config.tls_config(api::tls()?);
        }
        Ok(Raw { server, token: token.to_string(), agent: config.build().new_agent() })
    }

    /// GET `path` within `timeout`: its status and headers, and its body unless `body` is false (the
    /// node's builds are megabytes, and their headers say what they are). Not reaching core is
    /// [`Fail::Unreachable`].
    fn get(&self, path: &str, timeout: Duration, body: bool) -> Result<Answer> {
        let req = Request::builder()
            .method(Method::GET)
            .uri(format!("{}{path}", self.server))
            .header("Authorization", format!("Bearer {}", self.token))
            .body(())?;
        let req = self.agent.configure_request(req).timeout_global(Some(timeout)).build();
        let unreachable = |e: ureq::Error| Fail::Unreachable(format!("can't reach {}: {e}", self.server));
        let mut r = self.agent.run(req).map_err(unreachable)?;
        let bytes =
            if body { r.body_mut().with_config().limit(1 << 30).read_to_vec().map_err(unreachable)? } else { vec![] };
        Ok(Answer { status: r.status().as_u16(), headers: r.headers().clone(), body: bytes })
    }
}

/// Core's newest version of every extension this node may install (cli.py's `_catalogue`): {id: version}.
fn catalogue(raw: &Raw) -> Result<BTreeMap<String, String>> {
    let r = raw.get("/v1/extensions", Duration::from_secs(60), true)?;
    if r.status != 200 {
        return Err(Fail::Unreachable(format!(
            "{} for /v1/extensions: {}",
            r.status,
            api::error_message(&r.text(300))
        ))
        .into());
    }
    Ok(items(&r.json())
        .iter()
        .filter_map(|e| {
            Some((e["id"].as_str().filter(|s| !s.is_empty())?.to_string(), e["version"].as_str()?.to_string()))
        })
        .filter(|(_, v)| !v.is_empty())
        .collect())
}

// ------------------------------------------------------------------------------- names and versions

/// `rota`, `rota==0.3.0`, `rota>=0.4,<1`, `rota@0.3.0`, `rota@latest` (James, thread 2255 [3342]): the id,
/// and the range to keep to: "" for any (`@latest`), None when none was given (cli.py's parse_spec).
fn parse_spec(text: &str) -> Result<(String, Option<String>)> {
    let bad = || {
        said(format!(
            "{} isn't an extension's name (rota), with versions as uv has them (rota==0.3.0, 'rota>=0.4,<1', rota@latest)",
            repr(text)
        ))
    };
    let t = text.trim();
    let id_len = t.find(|c: char| !(c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')).unwrap_or(t.len());
    let (id, rest) = t.split_at(id_len);
    if !(2..=32).contains(&id.len()) || !id.starts_with(|c: char| c.is_ascii_lowercase()) || rest.contains('\n') {
        return Err(bad());
    }
    let (want, range) = if rest.is_empty() {
        (None, None)
    } else if let Some(at) = rest.strip_prefix('@') {
        if at == "latest" {
            (Some(String::new()), None)
        } else if exact_version(at) {
            (Some(format!("=={at}")), None)
        } else {
            return Err(bad());
        }
    } else if rest.starts_with(['<', '>', '=']) {
        (Some(rest.replace(' ', "")), Some(rest))
    } else {
        return Err(bad());
    };
    if let Some(w) = want.as_deref().filter(|w| !w.is_empty()) {
        if !is_range(w) {
            return Err(said(format!("{} isn't a version range: ==0.3.0, >=0.4, >=0.4,<1", repr(range.unwrap_or(w)))));
        }
    }
    Ok((id.to_string(), want))
}

/// `\d+\.\d+\.\d+[0-9A-Za-z.+-]*`, what `@` takes.
fn exact_version(v: &str) -> bool {
    let mut parts = v.splitn(3, '.');
    let (Some(a), Some(b), Some(c)) = (parts.next(), parts.next(), parts.next()) else { return false };
    let digits = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit());
    let n = c.find(|ch: char| !ch.is_ascii_digit()).unwrap_or(c.len());
    digits(a)
        && digits(b)
        && n > 0
        && c[n..].chars().all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '+' | '-'))
}

/// A range manifest.py's in_range reads: each comma-separated part `>=|<=|>|<|==` and up to three numbers.
fn is_range(spec: &str) -> bool {
    spec.split(',').all(|part| {
        let part = part.trim();
        let Some(bound) = [">=", "<=", "==", ">", "<"].iter().find_map(|op| part.strip_prefix(op)) else {
            return false;
        };
        let nums: Vec<&str> = bound.trim_start().split('.').collect();
        nums.len() <= 3 && nums.iter().all(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
    })
}

/// Whether a version is in a range; one that can't be read is (extensions.py's `_in`).
fn in_range(v: &str, want: &str) -> bool {
    version::in_range(v, want).unwrap_or(true)
}

/// `owner/repo`, its GitHub URL or its ssh one (cli.py's GITHUB): (owner, repo).
fn github(text: &str) -> Option<(String, String)> {
    let t = text.strip_prefix("https://github.com/").or_else(|| text.strip_prefix("git@github.com:")).unwrap_or(text);
    let t = t.strip_suffix('/').unwrap_or(t);
    let (owner, repo) = t.split_once('/')?;
    let word = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '.' | '-'));
    let repo = repo.strip_suffix(".git").filter(|r| !r.is_empty()).unwrap_or(repo);
    (word(owner) && word(repo)).then(|| (owner.to_string(), repo.to_string()))
}

/// A string as Python's repr writes it, for the lines that quote what was typed.
fn repr(s: &str) -> String {
    let q = if s.contains('\'') && !s.contains('"') { '"' } else { '\'' };
    let mut out = String::from(q);
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c == q => {
                out.push('\\');
                out.push(c);
            }
            c if c.is_control() => out.push_str(&format!("\\x{:02x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push(q);
    out
}

// ------------------------------------------------------------------------------- the node's files

fn read_json(path: &Path) -> Value {
    std::fs::read_to_string(path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null)
}

/// Written whole, then moved over the old one (extensions.py's tmp-and-replace).
fn write_json(path: &Path, v: &Value) -> Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).with_context(|| format!("making {}", dir.display()))?;
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, serde_json::to_string(v)?).with_context(|| format!("writing {}", tmp.display()))?;
    std::fs::rename(&tmp, path).with_context(|| format!("writing {}", path.display()))
}

/// The range each extension is kept to here, as `pointman add rota==0.3.0` set it: {id: range}.
fn requirements(state_dir: &Path) -> BTreeMap<String, String> {
    match read_json(&state_dir.join("extensions/requirements.json")) {
        Value::Object(m) => {
            m.into_iter().filter_map(|(k, v)| Some((k, v.as_str().filter(|s| !s.is_empty())?.to_string()))).collect()
        }
        _ => BTreeMap::new(),
    }
}

/// Keep an extension to a range from now on (None or "": any version, the newest).
fn set_requirement(state_dir: &Path, id: &str, want: Option<&str>) -> Result<()> {
    let want = want.filter(|w| !w.is_empty());
    if let Some(w) = want {
        if !is_range(w) {
            bail!("bad version range {}", repr(w));
        }
    }
    let mut got = requirements(state_dir);
    got.remove(id);
    if let Some(w) = want {
        got.insert(id.to_string(), w.to_string());
    }
    write_json(&state_dir.join("extensions/requirements.json"), &json!(got))
}

/// The versions that didn't start here when the node moved to them, each with why: {id: {version: why}}.
fn failed_versions(state_dir: &Path) -> Map<String, Value> {
    read_json(&state_dir.join("extensions/failed.json")).as_object().cloned().unwrap_or_default()
}

/// Installing a version again is asking for it: it's tried again.
fn clear_failed(state_dir: &Path, id: &str, version: &str) -> Result<()> {
    let mut failed = failed_versions(state_dir);
    let Some(Value::Object(versions)) = failed.get_mut(id) else { return Ok(()) };
    if versions.remove(version).is_none() {
        return Ok(());
    }
    failed.retain(|_, v| v.as_object().is_none_or(|m| !m.is_empty()) && !v.is_null());
    write_json(&state_dir.join("extensions/failed.json"), &Value::Object(failed))
}

fn failed_of(failed: &Map<String, Value>, id: &str) -> BTreeMap<String, String> {
    failed
        .get(id)
        .and_then(Value::as_object)
        .map(|m| {
            m.iter()
                .map(|(k, v)| (k.clone(), v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string())))
                .collect()
        })
        .unwrap_or_default()
}

/// The versions installed, oldest first (host.py's `versions`): `<dir>/<id>/<version>` with a manifest.
fn versions(extensions_dir: &Path, id: &str) -> Vec<String> {
    let base = extensions_dir.join(id);
    let mut out: Vec<String> = std::fs::read_dir(&base)
        .map(|d| {
            d.filter_map(Result::ok)
                .filter_map(|e| e.file_name().into_string().ok())
                .filter(|v| !v.starts_with('.') && base.join(v).join("extension.toml").exists())
                .collect()
        })
        .unwrap_or_default();
    out.sort_by(|a, b| version::cmp(a, b));
    out
}

/// The versions installed that the node doesn't run, with why: those that didn't start, and those
/// outside its range (extensions.py's `outside`).
fn outside(extensions_dir: &Path, state_dir: &Path, id: &str) -> BTreeMap<String, String> {
    let mut skip = failed_of(&failed_versions(state_dir), id);
    if let Some(want) = requirements(state_dir).get(id) {
        for v in versions(extensions_dir, id) {
            if !skip.contains_key(&v) && !in_range(&v, want) {
                skip.insert(v, format!("outside {want}"));
            }
        }
    }
    skip
}

/// The folder it runs from (host.py's `find`): a development copy, else the newest installed version
/// not in `skip`.
fn find(extensions_dir: &Path, id: &str, skip: &BTreeMap<String, String>) -> Result<PathBuf> {
    let base = extensions_dir.join(id);
    if base.join("extension.toml").exists() {
        return Ok(base);
    }
    match versions(extensions_dir, id).into_iter().rfind(|v| !skip.contains_key(v)) {
        Some(v) => Ok(base.join(v)),
        None => bail!("extension {id} isn't installed in {}", extensions_dir.display()),
    }
}

fn turned(state_dir: &Path) -> Map<String, Value> {
    read_json(&state_dir.join("extensions/enabled.json")).as_object().cloned().unwrap_or_default()
}

fn strings(v: Option<&Value>) -> Vec<String> {
    items(v.unwrap_or(&Value::Null)).iter().filter_map(|x| x.as_str().map(str::to_string)).collect()
}

/// Turn one on or off here (enabled.json); the running node follows within 10 s.
fn turn(state_dir: &Path, id: &str, on: bool) -> Result<()> {
    let mut t = turned(state_dir);
    let (add, drop) = if on { ("on", "off") } else { ("off", "on") };
    let mut added = strings(t.get(add));
    added.push(id.to_string());
    added.sort();
    added.dedup();
    let kept: Vec<String> = strings(t.get(drop)).into_iter().filter(|e| e != id).collect();
    t.insert(add.into(), json!(added));
    t.insert(drop.into(), json!(kept));
    write_json(&state_dir.join("extensions/enabled.json"), &Value::Object(t))
}

/// node-allow.toml's `extensions`: what core may install here. Missing or unreadable allows none.
fn allowed(file: &Path) -> Vec<String> {
    std::fs::read_to_string(file)
        .ok()
        .and_then(|t| t.parse::<toml::Table>().ok())
        .map(|t| toml_strings(t.get("extensions")))
        .unwrap_or_default()
}

/// The extensions this node runs (extensions.py's `wanted`): agent.toml's, plus those added since that
/// are still allowed, less those turned off.
fn wanted(here: &Here) -> Vec<String> {
    let t = turned(&here.state_dir);
    let off = strings(t.get("off"));
    let mut out: Vec<String> = here.configured.iter().filter(|e| !off.contains(e)).cloned().collect();
    let ok = allowed(&here.allow_file);
    for e in strings(t.get("on")) {
        if !out.contains(&e) && ok.contains(&e) {
            out.push(e);
        }
    }
    out
}

/// The allowlist as toml_edit has it (tomlkit's, there), so the rest of the file stays as it was.
fn allow_doc(file: &Path) -> Result<Option<toml_edit::DocumentMut>> {
    match std::fs::read_to_string(file) {
        Ok(t) => Ok(Some(t.parse().with_context(|| format!("{} isn't valid TOML", file.display()))?)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e).with_context(|| format!("reading {}", file.display())),
    }
}

/// Add an id to the allowlist's `extensions` (only `pointman add`, run by the machine's owner on the
/// machine, does this: core and the apps never can). False if it was there already.
fn allow(file: &Path, id: &str) -> Result<bool> {
    let mut doc = allow_doc(file)?.unwrap_or_default();
    match doc.get_mut("extensions") {
        None => {
            doc["extensions"] = toml_edit::value(toml_edit::Array::from_iter([id]));
        }
        Some(item) => {
            let Some(ids) = item.as_array_mut() else { bail!("extensions in {} isn't a list", file.display()) };
            if ids.iter().any(|x| x.as_str() == Some(id)) {
                return Ok(false);
            }
            ids.push(id);
        }
    }
    write_keeping(file, &doc.to_string(), 0o600)?;
    Ok(true)
}

/// Take an id off the allowlist's `extensions`. False if it wasn't there.
fn disallow(file: &Path, id: &str) -> Result<bool> {
    let Some(mut doc) = allow_doc(file)? else { return Ok(false) };
    let Some(ids) = doc.get_mut("extensions").and_then(|i| i.as_array_mut()) else { return Ok(false) };
    let Some(at) = ids.iter().position(|x| x.as_str() == Some(id)) else { return Ok(false) };
    ids.remove(at);
    write_keeping(file, &doc.to_string(), 0o600)?;
    Ok(true)
}

/// Replace a file in one step, keeping its permissions (health.py's `_write`); a new one gets `mode`.
/// A symlink (dotfiles, home-manager) stays one: the file it points to is the one replaced.
fn write_keeping(path: &Path, text: &str, mode: u32) -> Result<()> {
    let real = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let path = real.as_path();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).with_context(|| format!("making {}", dir.display()))?;
    }
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let tmp = path.with_file_name(format!(".{name}.{}.tmp", std::process::id()));
    std::fs::write(&tmp, text).with_context(|| format!("writing {}", tmp.display()))?;
    let mode = std::fs::metadata(path).map(|m| m.permissions().mode() & 0o777).unwrap_or(mode);
    std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(mode))?;
    std::fs::rename(&tmp, path).with_context(|| format!("writing {}", path.display()))
}

// ------------------------------------------------------------------------------- small things

fn items(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or(&[])
}

fn s(v: &Value) -> &str {
    v.as_str().unwrap_or("")
}

/// A value as Python's str() prints it in an f-string: None for null.
fn py(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => "None".into(),
        Value::Bool(b) => if *b { "True" } else { "False" }.into(),
        other => other.to_string(),
    }
}

/// A string, or "?" when it's missing or empty (Python's `x or '?'`).
fn or_q(v: &Value) -> &str {
    v.as_str().filter(|s| !s.is_empty()).unwrap_or("?")
}

fn first7(s: &str) -> &str {
    &s[..s.char_indices().nth(7).map(|(i, _)| i).unwrap_or(s.len())]
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

fn sha256_of(path: &Path) -> Option<String> {
    std::fs::read(path).ok().map(|b| sha256_hex(&b))
}

/// Whether this process may run it (os.access(X_OK)).
fn executable(p: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let Ok(c) = std::ffi::CString::new(p.as_os_str().as_bytes()) else { return false };
    // SAFETY: a NUL-terminated path; access only reads it
    p.is_file() && unsafe { libc::access(c.as_ptr(), libc::X_OK) } == 0
}

/// The first `name` on PATH that runs (shutil.which).
fn which(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).map(|d| d.join(name)).find(|p| executable(p))
}

/// `~/x` for a path in the home folder (health.py's `_tilde`).
fn tilde(p: &Path) -> String {
    match p.strip_prefix(config::home()) {
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => p.display().to_string(),
    }
}

/// The last `n` characters of what a command said, stripped (Python's `(stderr or stdout).strip()[-n:]`).
fn tail(o: &Output, n: usize) -> String {
    let err = String::from_utf8_lossy(&o.stderr).into_owned();
    let text = if err.is_empty() { String::from_utf8_lossy(&o.stdout).into_owned() } else { err };
    let t: Vec<char> = text.trim().chars().collect();
    t[t.len().saturating_sub(n)..].iter().collect()
}

/// Run a command with nothing on its stdin, its output kept, for at most `timeout` (subprocess.run's).
fn run(argv: &[String], cwd: Option<&Path>, timeout: Duration) -> Result<Output> {
    let (program, args) = argv.split_first().context("no command")?;
    let mut c = Command::new(program);
    c.args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    if let Some(d) = cwd {
        c.current_dir(d);
    }
    let mut child = c.spawn().with_context(|| format!("running {program}"))?;
    let read = |pipe: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut buf = vec![];
            if let Some(mut p) = pipe {
                let _ = p.read_to_end(&mut buf);
            }
            buf
        })
    };
    let out = read(child.stdout.take().map(|p| Box::new(p) as Box<dyn Read + Send>));
    let err = read(child.stderr.take().map(|p| Box::new(p) as Box<dyn Read + Send>));
    let end = Instant::now() + timeout;
    let status = loop {
        if let Some(s) = child.try_wait()? {
            break s;
        }
        if Instant::now() > end {
            let _ = child.kill();
            let _ = child.wait();
            bail!("Command '{}' timed out after {} seconds", argv.join(" "), timeout.as_secs());
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    Ok(Output { status, stdout: out.join().unwrap_or_default(), stderr: err.join().unwrap_or_default() })
}

// ------------------------------------------------------------------------------- core's packages

/// Which build of a compiled extension runs here, as core names them: macos-arm64, linux-x86_64, …
/// (extensions.py's BUILD).
fn build() -> String {
    let os = std::env::consts::OS;
    let arch = match std::env::consts::ARCH {
        "aarch64" => "arm64",
        other => other,
    };
    format!("{os}-{arch}")
}

/// The version to fetch for a range: the newest core has in it, or None for core's newest when there's
/// no range (extensions.py's `resolve`). [`Fail::NotInCatalogue`] when core has none of it.
fn resolve(raw: &Raw, id: &str, want: Option<&str>) -> Result<Option<String>> {
    let Some(want) = want.filter(|w| !w.is_empty()) else { return Ok(None) };
    if !is_range(want) {
        bail!("bad version range {}", repr(want));
    }
    let r = raw.get(&format!("/v1/extensions/{id}/versions"), Duration::from_secs(30), true)?;
    if r.status == 404 {
        return Err(Fail::NotInCatalogue(format!("{id} isn't in core's catalogue")).into());
    }
    if r.status != 200 {
        bail!("core didn't say {id}'s versions: {} {}", r.status, r.text(200));
    }
    let have: Vec<String> = strings(r.json().get("versions")).into_iter().filter(|v| version::valid(v)).collect();
    match have.iter().find(|v| in_range(v, want)) {
        Some(v) => Ok(Some(v.clone())),
        None => {
            bail!("core has no {id} {want}: it has {}", if have.is_empty() { "none".into() } else { have.join(", ") })
        }
    }
}

/// The one way an extension is installed or upgraded on a node (MB-230; extensions.py's `from_core`): core's
/// package (its newest, or `version`), fetched with the node's token, its hash checked, and unpacked into
/// `<extensions_dir>/<id>/<version>` beside any version already there, which goes on running until the node
/// has started this one. Nothing is allowed or turned on here. A version that didn't start here before is
/// tried again: installing it is asking for that.
fn from_core(
    raw: &Raw,
    id: &str,
    extensions_dir: &Path,
    state_dir: &Path,
    version: Option<&str>,
) -> Result<(Manifest, PathBuf)> {
    if !crate::behaviors::valid_id(id) {
        bail!("no extension {}", repr(id));
    }
    if let Some(v) = version.filter(|v| !version::valid(v)) {
        bail!("{} isn't a version", repr(v));
    }
    let build = build();
    let ask = version.map(|v| format!("&version={v}")).unwrap_or_default();
    let r = raw.get(&format!("/v1/extensions/{id}/package?platform={build}{ask}"), Duration::from_secs(120), true)?;
    let err = r.error();
    if r.status == 404 && err.contains_key("platforms") {
        // compiled, and no build for this machine
        bail!(
            "{}",
            err.get("message")
                .and_then(Value::as_str)
                .filter(|m| !m.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| format!("{id} has no build for {build}"))
        );
    }
    if r.status == 404 {
        let v = version.map(|v| format!(" {v}")).unwrap_or_default();
        return Err(Fail::NotInCatalogue(format!("{id}{v} isn't in core's catalogue")).into());
    }
    if r.status != 200 {
        bail!("core didn't give the package: {} {}", r.status, r.text(200));
    }
    if sha256_hex(&r.body) != r.header("x-mb-sha256") {
        bail!("the package doesn't match its hash; not installed");
    }
    let got_version = r.header("x-mb-version").to_string();
    if !version::valid(&got_version) {
        // it names a folder: never a path
        bail!("core gave a version that isn't one: {}", repr(&got_version));
    }
    if let Some(asked) = version.filter(|a| *a != got_version) {
        bail!("core gave {id} {got_version}, not {asked}");
    }
    let base = extensions_dir.join(id);
    let (dest, tmp) = (base.join(&got_version), base.join(format!(".{got_version}.partial")));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).with_context(|| format!("making {}", tmp.display()))?;
    let checked = (|| {
        unpack(&r.body, &tmp)?;
        let got = Manifest::load(&tmp)?;
        if got.id() != id {
            bail!("the package is {}, not {id}", got.id());
        }
        if got.version() != got_version {
            bail!("the package is {id} {}, not {got_version}", got.version());
        }
        if let Some(cmd) = runs_binary(&got) {
            if !executable(&tmp.join(cmd)) {
                bail!("{id} {got_version}'s {cmd} isn't there to run; not installed");
            }
        }
        Ok(got)
    })();
    let got = checked.inspect_err(|_| {
        let _ = std::fs::remove_dir_all(&tmp);
    })?;
    let _ = std::fs::remove_dir_all(&dest);
    std::fs::rename(&tmp, &dest).with_context(|| format!("moving it to {}", dest.display()))?;
    clear_failed(state_dir, id, &got_version)?;
    Ok((got, dest))
}

/// A compiled extension's program, as its `[run]` names it (bin/<id>).
fn runs_binary(m: &Manifest) -> Option<&str> {
    m.binary().then(|| m.run.as_ref().and_then(|r| r.command.first()).map(String::as_str).unwrap_or(""))
}

/// A package (.tar.gz) unpacked into `dest` as tarfile's `data` filter lets through: plain files and
/// folders only, no path that starts at / or climbs out with .., no links or devices. A file is its
/// owner's to read and write, keeps its execute bits (a compiled extension's program), and loses
/// group and other write. Core packs only plain files (extension_releases.pack).
fn unpack(gz: &[u8], dest: &Path) -> Result<()> {
    let mut data = vec![];
    flate2::read::MultiGzDecoder::new(gz).read_to_end(&mut data).context("the package isn't a .tar.gz")?;
    let mut at = 0;
    let mut long_name: Option<String> = None;
    while at + 512 <= data.len() {
        let h = &data[at..at + 512];
        if h.iter().all(|b| *b == 0) {
            break;
        }
        let sum: u64 = h.iter().enumerate().map(|(i, b)| if (148..156).contains(&i) { 32 } else { *b as u64 }).sum();
        if octal(&h[148..156]) != Some(sum) {
            bail!("the package isn't a tar file (bad checksum)");
        }
        let size = octal(&h[124..136]).context("the package has an entry without a size")? as usize;
        let start = at + 512;
        let body = data.get(start..start + size).context("the package is cut short")?;
        at = start + size.div_ceil(512) * 512;
        let kind = h[156];
        match kind {
            b'x' => {
                long_name = pax_path(body).or(long_name);
                continue;
            }
            b'g' => continue,
            b'L' => {
                long_name = Some(c_str(body));
                continue;
            }
            _ => {}
        }
        let name = long_name.take().unwrap_or_else(|| ustar_name(h));
        let Some(rel) = safe_path(&name) else {
            bail!("the package has a path that isn't safe to unpack: {}", repr(&name))
        };
        if rel.as_os_str().is_empty() {
            continue;
        }
        let path = dest.join(&rel);
        match kind {
            b'0' | 0 | b'7' => {
                if let Some(dir) = path.parent() {
                    std::fs::create_dir_all(dir)?;
                }
                std::fs::write(&path, body).with_context(|| format!("unpacking {}", rel.display()))?;
                let mode = octal(&h[100..108]).unwrap_or(0o644) as u32;
                std::fs::set_permissions(&path, std::fs::Permissions::from_mode((mode & 0o755) | 0o600))?;
            }
            b'5' => std::fs::create_dir_all(&path)?,
            _ => bail!("the package has {}, which isn't a plain file (links aren't unpacked)", rel.display()),
        }
    }
    Ok(())
}

/// A tar header's number: octal digits, NUL- or space-padded.
fn octal(field: &[u8]) -> Option<u64> {
    let t: String = field.iter().map(|b| *b as char).filter(|c| *c != '\0').collect();
    let t = t.trim();
    if t.is_empty() {
        return Some(0);
    }
    u64::from_str_radix(t, 8).ok()
}

fn c_str(b: &[u8]) -> String {
    String::from_utf8_lossy(b.split(|x| *x == 0).next().unwrap_or(b)).into_owned()
}

/// ustar's name: its prefix, then its name.
fn ustar_name(h: &[u8]) -> String {
    let name = c_str(&h[0..100]);
    let prefix = if &h[257..262] == b"ustar" { c_str(&h[345..500]) } else { String::new() };
    if prefix.is_empty() {
        name
    } else {
        format!("{prefix}/{name}")
    }
}

/// A PAX header's `path`, which names the entry after it.
fn pax_path(body: &[u8]) -> Option<String> {
    let mut rest = body;
    let mut found = None;
    while let Some(sp) = rest.iter().position(|b| *b == b' ') {
        let len: usize = std::str::from_utf8(&rest[..sp]).ok()?.parse().ok()?;
        let record = rest.get(sp + 1..len)?;
        let record = record.strip_suffix(b"\n").unwrap_or(record);
        if let Some(v) = record.strip_prefix(b"path=") {
            found = Some(String::from_utf8_lossy(v).into_owned());
        }
        rest = &rest[len..];
    }
    found
}

/// The path inside the package: leading ./ dropped; None for one at / or with a `..`.
fn safe_path(name: &str) -> Option<PathBuf> {
    use std::path::Component;
    let mut out = PathBuf::new();
    for c in Path::new(name).components() {
        match c {
            Component::Normal(p) => out.push(p),
            Component::CurDir => {}
            _ => return None,
        }
    }
    Some(out)
}

/// `pointman add <folder>`, for development: the owner adds an extension they have (a clone, say) on this
/// machine (thread 2484 [2512]). Its manifest is read, the folder copied to
/// `<extensions_dir>/<id>/<version>`, the id put on the allowlist, and it's turned on. Nothing is fetched.
fn add_local(here: &Here, folder: &Path) -> Result<String> {
    let folder = folder.canonicalize().with_context(|| format!("{}", folder.display()))?;
    let got = Manifest::load(&folder)?;
    let (id, version) = (got.id().to_string(), got.version().to_string());
    if let Some(cmd) = runs_binary(&got) {
        if !executable(&folder.join(cmd)) {
            bail!("{} has no {cmd} to run: build it, and put the binary there", folder.display());
        }
    }
    let base = here.extensions_dir.join(&id);
    let (dest, tmp) = (base.join(&version), base.join(format!(".{version}.partial")));
    if dest.canonicalize().is_ok_and(|d| d == folder) {
        bail!("{} is already where {id} {version} is installed", folder.display());
    }
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&base).with_context(|| format!("making {}", base.display()))?;
    copy_tree(&folder, &tmp).inspect_err(|_| {
        let _ = std::fs::remove_dir_all(&tmp);
    })?;
    let _ = std::fs::remove_dir_all(&dest);
    std::fs::rename(&tmp, &dest).with_context(|| format!("moving it to {}", dest.display()))?;
    clear_failed(&here.state_dir, &id, &version)?;
    added(here, &got, &dest)
}

/// A folder's copy, without .git, __pycache__ or .venv (shutil.copytree with those ignored: links are
/// followed, modes kept).
fn copy_tree(from: &Path, to: &Path) -> Result<()> {
    std::fs::create_dir_all(to).with_context(|| format!("making {}", to.display()))?;
    for e in std::fs::read_dir(from).with_context(|| format!("reading {}", from.display()))? {
        let e = e?;
        let name = e.file_name();
        if [".git", "__pycache__", ".venv"].iter().any(|n| name == *n) {
            continue;
        }
        let (src, dst) = (e.path(), to.join(&name));
        if std::fs::metadata(&src).with_context(|| format!("{}", src.display()))?.is_dir() {
            copy_tree(&src, &dst)?;
        } else {
            std::fs::copy(&src, &dst).with_context(|| format!("copying {}", src.display()))?;
        }
    }
    Ok(())
}

/// Allow what was just installed here and turn it on (the owner at the machine), and say so.
fn added(here: &Here, got: &Manifest, dest: &Path) -> Result<String> {
    let id = got.id();
    let allowed_now = allow(&here.allow_file, id)?;
    turn(&here.state_dir, id, true)?;
    let mut lines =
        vec![format!("{} {} added on {}, in {}", got.extension.name, got.version(), here.board.name, dest.display())];
    if allowed_now {
        lines.push(format!("{id} is now in extensions in {}", here.allow_file.display()));
    }
    let base = dest.parent().unwrap_or(dest);
    if base.join("extension.toml").exists() {
        lines.push(format!("a development copy at {} is used instead", base.display()));
    }
    lines.push(when_it_runs(got, false).into());
    Ok(lines.join("\n"))
}

/// When what was just installed takes effect, by its kind (as the apps' install says it).
pub(crate) fn when_it_runs(got: &Manifest, upgrade: bool) -> &'static str {
    if got.id() == "resolve" {
        "it takes over from the built-in bridge when the node next starts (`pointman node restart`)"
    } else if got.mcp.is_some() {
        "it starts when the node next starts (`pointman node restart`)"
    } else if got.behavior.is_some() {
        "wakes add it for the agents it's switched on for: behaviors in wake.toml, or the apps"
    } else if upgrade {
        "the node starts it within 10 s, and stops the old version once it's running"
    } else {
        "the node starts it within 10 s (`pointman nodes` says when it's running)"
    }
}

/// What an extension needs from you (MB-154): filled in in the apps, where it's sealed for your machines.
fn needs_you(got: &Manifest) {
    for c in got.credentials.iter().filter(|c| c.needed > 0) {
        let help = if c.help.is_empty() { String::new() } else { format!(" {}", c.help) };
        println!(
            "It needs a {}: in the apps, /{} add in any thread (or the alert on Machines).{help}",
            c.title,
            got.id()
        );
    }
}

// ------------------------------------------------------------------------------- the apps' install, on the node

/// The apps' install (`extension.install`, MB-351) as the running node does it, up to starting it: the newest
/// within `want` (None: the range it kept to before; "": any), core's package fetched with the node's token,
/// checked and unpacked as `pointman add` does, the range kept from then on, and turned on (extensions.py's
/// `install`). The node has checked its own allowlist first. Blocking: the node runs it off its runtime.
pub(crate) fn install_for_node(
    server: &str,
    token: &str,
    id: &str,
    want: Option<&str>,
    extensions_dir: &Path,
    state_dir: &Path,
) -> Result<(Manifest, PathBuf)> {
    let want = match want {
        Some(w) => Some(w.to_string()),
        None => requirements(state_dir).remove(id),
    };
    let raw = Raw::new(server, token)?;
    let pick = resolve(&raw, id, want.as_deref())?;
    let (got, dest) = from_core(&raw, id, extensions_dir, state_dir, pick.as_deref())?;
    set_requirement(state_dir, id, want.as_deref())?;
    turn(state_dir, id, true)?;
    Ok((got, dest))
}

/// The apps' remove (`extension.remove`): turned off here, so neither node starts it again.
pub(crate) fn turn_off(state_dir: &Path, id: &str) -> Result<()> {
    turn(state_dir, id, false)
}

// ------------------------------------------------------------------------------- pointman add

/// `pointman add <name>` (James, thread 2255 [3341]): one command where `pointman core ext add` and
/// `pointman node add` were, and the extension decides where it goes. Not in the workspace's catalogue
/// yet: an owner's add brings in its pointman-<name> repo through the GitHub App first. One that runs on
/// nodes is installed on this one, or `--node`'s (a job; that machine's own allowlist decides). One that
/// runs in core (GitHub) has no node: its sign-in starts, and `--node` is ignored. Versions are uv's
/// ([3342]): `rota==0.3.0`, `rota>=0.4,<1`, `rota@latest`; the node keeps to the range from then on. For
/// development, a folder you have is copied in as it is.
pub fn add(a: AddArgs) -> Result<()> {
    let here = Here::load()?;
    if let Err(e) = add_here(&here, &a) {
        exit(match e.downcast_ref::<Fail>() {
            Some(Fail::Said(m)) => m.clone(),
            Some(Fail::Unreachable(m)) => format!("pointman add: couldn't reach core: {m}"),
            _ => format!("pointman add: {e:#}"),
        })
    }
    Ok(())
}

fn add_here(here: &Here, a: &AddArgs) -> Result<()> {
    let this_node = here.is_here(a.node.as_deref());
    let folder = config::expand(Path::new(&a.spec));
    if folder.is_dir() {
        if !this_node {
            return Err(said("pointman add: a folder is added on this machine only: run it on that one"));
        }
        println!("{}", add_local(here, &folder)?);
        needs_you(&Manifest::load(&folder)?);
        return Ok(());
    }
    let owner = Owner::new(&here.board);
    let (name, mut want) = match github(&a.spec) {
        Some((o, r)) => {
            let got = owner.add_extension("Adding a repo", &format!("{o}/{r}"), None)?;
            println!(
                "{} {} is in the workspace's catalogue, from {}",
                py(&got["name"]),
                py(&got["version"]),
                py(&got["source"]["repo"])
            );
            (s(&got["id"]).to_string(), None)
        }
        None => parse_spec(&a.spec)?,
    };
    // one version asked for: its release, if core hasn't kept it yet (core keeps what it's given)
    let exact = want.as_deref().filter(|w| w.starts_with("==") && !w.contains(',')).map(|w| format!("v{}", &w[2..]));
    let raw = here.raw()?;
    if !catalogue(&raw)?.contains_key(&name) {
        let what = format!("{name} isn't one this node can install yet, so `pointman add {name}`");
        let known = owner.extensions(&what)?;
        let entry = known.iter().find(|e| e["id"] == name.as_str());
        if let Some(e) = entry.filter(|e| e["runs_in"] == "core") {
            return sign_in_in_core(&owner, e);
        }
        if entry.is_none() {
            let got = owner.add_extension(&what, &name, exact.as_deref())?;
            println!(
                "{} {} is in the workspace's catalogue, from {}",
                py(&got["name"]),
                py(&got["version"]),
                py(&got["source"]["repo"])
            );
        }
    }
    if !this_node {
        let node = a.node.as_deref().unwrap_or_default();
        let job = owner.install_extension("Adding to another node", &name, node, want.as_deref())?;
        let w = want.as_deref().filter(|w| !w.is_empty()).map(|w| format!(" {w}")).unwrap_or_default();
        println!(
            "{node}'s node is adding {name}{w} ({}), if its own allowlist names it: pointman nodes says when it's running",
            py(&job["job"])
        );
        return Ok(());
    }
    if want.is_none() {
        // added again: it keeps the range it had
        want = requirements(&here.state_dir).remove(&name);
    }
    let pick = match resolve(&raw, &name, want.as_deref()) {
        Ok(p) => p,
        Err(e) if is(&e, |f| matches!(f, Fail::Unreachable(_) | Fail::Said(_))) => return Err(e),
        Err(e) => {
            let Some(tag) = exact.as_deref().filter(|_| has_person_token(&here.board)) else { return Err(e) };
            owner.add_extension("Fetching that release", &name, Some(tag))?; // kept from now on
            resolve(&raw, &name, want.as_deref())?
        }
    };
    let (got, dest) = from_core(&raw, &name, &here.extensions_dir, &here.state_dir, pick.as_deref())?;
    set_requirement(&here.state_dir, &name, want.as_deref())?;
    println!("{}", added(here, &got, &dest)?);
    if let Some(w) = want.as_deref().filter(|w| !w.is_empty()) {
        println!("Kept to {name}{w}: pointman upgrade moves it within that, pointman add {name}@latest lets it go");
    }
    needs_you(&got);
    Ok(())
}

/// `pointman add github`: it runs in core for the whole workspace, so adding it is signing it in.
fn sign_in_in_core(owner: &Owner, ext: &Value) -> Result<()> {
    let name = py(&ext["name"]);
    if ext["state"] == "ready" {
        println!("{name} runs in core, for the whole workspace, and it's ready");
        return Ok(());
    }
    let path = format!("/v1/workspaces/{{ws}}/extensions/{}/sign-in", super::health::encode(s(&ext["id"])));
    let got = owner.call("this", "POST", &path, Some(&json!({})))?;
    match got["url"].as_str().filter(|u| !u.is_empty()) {
        Some(url) => println!("{name} runs in core, for the whole workspace. Sign it in: {url}"),
        None => {
            let error = got["error"].as_str().unwrap_or_default();
            println!("{}", format!("{name} runs in core: its sign-in is {} {error}", py(&got["state"])).trim_end())
        }
    }
    Ok(())
}

// ------------------------------------------------------------------------------- pointman upgrade

/// `pointman upgrade [<name>…]` (MB-230; James, thread 2255 [3342]): each extension, or every one
/// installed here, moved to the newest version core has within its range (`pointman add rota==0.3.0` set
/// it; none: core's newest), as `uv tool upgrade` does. Where that's newer than the one the node runs,
/// its package is fetched, checked and unpacked beside it; the running node starts it and stops the old
/// version once it's running, or keeps the old one if it doesn't start. A development copy is left as it
/// is. With no names it's the node too, after the extensions (James, thread 4555 [4564]): when core runs
/// another build, it's installed over this one and the node restarts. With `--node`, that machine's node
/// does the same, by jobs.
pub fn upgrade(a: UpgradeArgs) -> Result<()> {
    for n in &a.names {
        match parse_spec(n) {
            Err(e) => exit(e),
            Ok((_, Some(_))) => exit(format!(
                "pointman upgrade takes names. A range is set with add, as uv tool install does: pointman add {n}"
            )),
            Ok(_) => {}
        }
    }
    let here = Here::load()?;
    if !here.is_here(a.node.as_deref()) {
        let owner = Owner::new(&here.board);
        return upgrade_there(&owner, a.node.as_deref().unwrap_or_default(), &a.names).or_else(|e| exit(e));
    }
    let mut trouble = upgrade_extensions(&here, &a.names)?;
    // the node last: installing it replaces the program this command runs from
    if a.names.is_empty() {
        trouble = upgrade_node(&here) || trouble;
    }
    if trouble {
        std::process::exit(1);
    }
    Ok(())
}

/// `pointman upgrade`'s extensions (each named, else every one installed here): a line each. Returns
/// whether one went wrong.
fn upgrade_extensions(here: &Here, asked: &[String]) -> Result<bool> {
    let base = &here.extensions_dir;
    let names: Vec<String> = if !asked.is_empty() {
        asked.to_vec()
    } else {
        let mut found: Vec<String> = std::fs::read_dir(base)
            .map(|d| {
                d.filter_map(Result::ok)
                    .filter(|e| e.path().is_dir())
                    .filter_map(|e| e.file_name().into_string().ok())
                    .filter(|n| !n.starts_with('.'))
                    .collect()
            })
            .unwrap_or_default();
        found.sort();
        if found.is_empty() {
            println!("No extensions here yet: pointman add <name>");
            return Ok(false);
        }
        found
    };
    let (failed, want) = (failed_versions(&here.state_dir), requirements(&here.state_dir));
    let raw = here.raw()?;
    let latest =
        catalogue(&raw).unwrap_or_else(|e| exit(format!("pointman upgrade: couldn't get core's catalogue: {e}")));
    let mut trouble = false;
    for id in &names {
        let (bad, kept) = (failed_of(&failed, id), want.get(id));
        if base.join(id).join("extension.toml").exists() {
            println!("{id}: a development copy at {} is used; left as it is", base.join(id).display());
            continue;
        }
        if versions(base, id).is_empty() {
            println!("{id} isn't installed here: pointman add {id}");
            trouble = true;
            continue;
        }
        // None: every version it has failed to start, or none in range
        let now = find(base, id, &outside(base, &here.state_dir, id))
            .ok()
            .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()));
        let shown = now.as_deref().unwrap_or("?");
        let Some(newest) = latest.get(id) else {
            println!("{id} {shown}: not in core's catalogue");
            trouble = trouble || !asked.is_empty();
            continue;
        };
        let core = match resolve(&raw, id, kept.map(String::as_str)) {
            Ok(v) => v.unwrap_or_else(|| newest.clone()),
            Err(e) => {
                println!("{id} {shown}: {e}");
                trouble = true;
                continue;
            }
        };
        let within = kept.map(|k| format!(" (kept to {k})")).unwrap_or_default();
        if let Some(now) = now.as_deref().filter(|n| version::cmp(&core, n).is_le()) {
            if core == now {
                println!("{id} {now}: up to date{within}");
            } else {
                println!("{id} {now}: newer than core's {core}; left as it is");
            }
            continue;
        }
        let again = bad
            .get(&core)
            .map(|why| format!(" (it didn't start here before: {why}; trying it again)"))
            .unwrap_or_default();
        match from_core(&raw, id, base, &here.state_dir, kept.map(|_| core.as_str())) {
            Ok((got, _)) => {
                println!("{id} {shown} → {}{within}{again}", got.version());
                println!("  {}", when_it_runs(&got, true));
            }
            Err(e) => {
                println!("{id} {shown} → {core}: {e:#}");
                trouble = true;
            }
        }
    }
    Ok(trouble)
}

/// `pointman upgrade --node studio`: a job for each extension that node runs (or those named), and its
/// node fetches the newest within the range it keeps to. With no names, the node too, last: an update
/// job (as Machines' Update button) when its health says it's behind core.
fn upgrade_there(owner: &Owner, node: &str, asked: &[String]) -> Result<()> {
    const WHAT: &str = "Upgrading another node";
    let names: Vec<String> = if !asked.is_empty() {
        asked.to_vec()
    } else {
        let mut runs: Vec<String> = owner
            .extensions(WHAT)?
            .iter()
            .filter(|e| items(&e["nodes"]).iter().any(|n| n["machine"] == node))
            .map(|e| s(&e["id"]).to_string())
            .collect();
        runs.sort();
        runs
    };
    for name in &names {
        let job = owner.install_extension(WHAT, name, node, None)?;
        println!("{node}'s node is upgrading {name} ({}): pointman nodes says when it's running", py(&job["job"]));
    }
    if !asked.is_empty() {
        return Ok(());
    }
    let path = format!("/v1/workspaces/{{ws}}/health?machine={}", super::health::encode(node));
    let health: Vec<Value> =
        items(&owner.call(WHAT, "GET", &path, None)?).iter().filter(|n| n["machine"] == node).cloned().collect();
    let part = health.iter().flat_map(|n| items(&n["parts"])).find(|p| p["id"] == "node");
    if health.is_empty() {
        println!("{node}'s node hasn't reported its health, so it isn't updated from here: pointman upgrade on it");
        return Ok(());
    }
    let Some(part) = part.filter(|p| items(&p["needs"]).iter().any(|n| n == "update")) else {
        println!("{node}'s node: up to date when it last reported");
        return Ok(());
    };
    let fix = json!({"items": [{"machine": node, "part": "node", "action": "update", "force": false}]});
    let jobs = owner.call(WHAT, "POST", "/v1/workspaces/{ws}/health/fix", Some(&fix))?;
    let [job] = items(&jobs) else { bail!("core answered {} jobs for one fix", items(&jobs).len()) };
    println!(
        "{node}'s node {} → {}: updating ({}), if its node-allow.toml has upkeep = [\"update\"]",
        first7(or_q(&part["version"])),
        first7(or_q(&part["latest"])),
        py(&job["job"])
    );
    Ok(())
}

// ------------------------------------------------------------------------------- pointman remove

/// `pointman remove <name>` (James, thread 2255 [3341]): off this node, or `--node`'s (a job). It's
/// turned off and taken off the allowlist; its files and the workspace's catalogue stay, for a quick add
/// back. An MCP server it had moved goes back to its client's config.
pub fn remove(a: RemoveArgs) -> Result<()> {
    let here = Here::load()?;
    let name = &a.name;
    if !here.is_here(a.node.as_deref()) {
        let node = a.node.as_deref().unwrap_or_default();
        let owner = Owner::new(&here.board);
        let path = format!("/v1/workspaces/{{ws}}/extensions/{}/uninstall", super::health::encode(name));
        let job = owner
            .call("Removing from another node", "POST", &path, Some(&json!({"machine": node})))
            .unwrap_or_else(|e| exit(e));
        println!("{node}'s node is turning {name} off ({})", py(&job["job"]));
        return Ok(());
    }
    let claude = crate::wakes::find_claude().unwrap_or_else(|| PathBuf::from("claude"));
    let back = put_back(&here.state_dir, name, &claude, &|argv: &[String], cwd: &Path| {
        run(argv, Some(cwd), Duration::from_secs(60))
    })
    .unwrap_or_else(|e| exit(format!("couldn't put {name}'s server back in its client's config: {e:#}")));
    let line = remove_local(&here, name)?;
    println!("{line}{}", back.map(|b| format!("\n{b}")).unwrap_or_default());
    set_requirement(&here.state_dir, name, None)
}

/// Turned off (the node stops it within 10 s) and off the allowlist, so neither the owner's copy nor core's
/// package runs here until it's added again. Its files stay, for a quick add back.
fn remove_local(here: &Here, id: &str) -> Result<String> {
    let was_on = wanted(here).iter().any(|e| e == id);
    turn(&here.state_dir, id, false)?;
    let was_allowed = disallow(&here.allow_file, id)?;
    let name = &here.board.name;
    Ok(if !(was_on || was_allowed) {
        format!("{id} isn't on {name}'s node")
    } else if here.configured.iter().any(|e| e == id) {
        format!(
            "{id} is off and no longer allowed on {name}. agent.toml's extensions still names it: take it out there \
             too, then `pointman node restart`"
        )
    } else {
        format!("{id} is off and no longer allowed on {name}: the node stops it within 10 s")
    })
}

// ------------------------------------------------------------------------------- pointman list

/// `pointman list`: this node's extensions, with core's newest beside each; `--node X`: X's, as core last
/// heard them; `--all`: every extension in the workspace, where it runs, whether it's ready or needs
/// signing in, and the nodes running it (MB-238). Read with the node's own token.
pub fn list(a: ListArgs) -> Result<()> {
    let here = Here::load()?;
    if !a.all && here.is_here(a.node.as_deref()) {
        return list_here(&here);
    }
    let core = here.board.core(None)?;
    let ws = api::workspace(&core)?;
    let every = core.get(&format!("/v1/workspaces/{ws}/extensions"))?;
    if a.all {
        let lines = super::admin::integration_lines(items(&every));
        println!("{}", if lines.is_empty() { "no extensions yet".to_string() } else { lines.join("\n") });
        return Ok(());
    }
    let node = a.node.as_deref().unwrap_or_default();
    let mut rows = vec![];
    for e in items(&every) {
        for n in items(&e["nodes"]).iter().filter(|n| n["machine"] == node || n["node"] == node) {
            rows.push(format!("  {:<14} {:<10} {}", s(&e["id"]), or_q(&n["version"]), or_q(&n["state"])));
        }
    }
    println!("{}", if rows.is_empty() { format!("  nothing core knows of on {node}") } else { rows.join("\n") });
    Ok(())
}

/// One extension installed here, as `pointman list` shows it (extensions.py's installed_list).
struct Row {
    id: String,
    version: String,
    kind: &'static str,
    on: bool,
    allowed: bool,
    dev: bool,
    failed: BTreeMap<String, String>,
    want: Option<String>,
}

/// What's in the extensions folder. `version` is the one the node runs: the newest within its range that
/// didn't fail to start here, or the development copy; a copy that can't be read is listed as broken.
fn installed_list(here: &Here) -> Vec<Row> {
    let base = &here.extensions_dir;
    let (on, ok, failed, want) =
        (wanted(here), allowed(&here.allow_file), failed_versions(&here.state_dir), requirements(&here.state_dir));
    let mut dirs: Vec<String> = std::fs::read_dir(base)
        .map(|d| {
            d.filter_map(Result::ok)
                .filter(|e| e.path().is_dir())
                .filter_map(|e| e.file_name().into_string().ok())
                .filter(|n| !n.starts_with('.'))
                .collect()
        })
        .unwrap_or_default();
    dirs.sort();
    let mut out = vec![];
    for d in dirs {
        let (dev, bad) = (base.join(&d).join("extension.toml").exists(), failed_of(&failed, &d));
        let m = find(base, &d, &outside(base, &here.state_dir, &d)).and_then(|root| Manifest::load(&root));
        let Ok(m) = m else {
            out.push(Row {
                version: "?".into(),
                kind: "broken",
                on: false,
                allowed: ok.contains(&d),
                dev,
                failed: bad,
                want: want.get(&d).cloned(),
                id: d,
            });
            continue;
        };
        let kind = if m.behavior.is_some() {
            "behavior"
        } else if m.mcp.is_some() {
            "mcp"
        } else if m.run.is_some() {
            "process"
        } else {
            "service"
        };
        let id = m.id().to_string();
        out.push(Row {
            version: m.version().to_string(),
            kind,
            on: on.contains(&id),
            allowed: ok.contains(&id),
            dev,
            failed: bad,
            want: want.get(&id).cloned(),
            id,
        });
    }
    out
}

fn list_here(here: &Here) -> Result<()> {
    let rows = installed_list(here);
    let (mut latest, mut why) = (None, None);
    if !rows.is_empty() {
        match here.raw().and_then(|raw| catalogue(&raw)) {
            Ok(c) => latest = Some(c),
            Err(e) => why = Some(e.to_string()),
        }
    }
    for r in &rows {
        let state = if r.on {
            "on"
        } else if r.allowed {
            "off"
        } else {
            "not allowed"
        };
        println!("  {:<14} {:<10} {:<9} {state:<12} {}", r.id, r.version, r.kind, latest_column(r, latest.as_ref()));
        for (v, failed) in &r.failed {
            println!("  {:<14} {v} didn't start here: {failed}", "");
        }
    }
    if let Some(why) = why {
        println!("  (core couldn't be reached, so its versions aren't shown: {why})");
    }
    if rows.is_empty() {
        println!("  nothing added yet: pointman node add <name>");
    }
    Ok(())
}

/// `pointman list`'s last column: the installed version against core's latest (and the range it's kept
/// to, which `pointman upgrade` keeps within).
fn latest_column(r: &Row, latest: Option<&BTreeMap<String, String>>) -> String {
    if r.dev {
        return "development copy".into();
    }
    let kept = r.want.as_deref().map(|w| format!(" (kept to {w})")).unwrap_or_default();
    let Some(latest) = latest else { return kept.trim().to_string() };
    match latest.get(&r.id) {
        None => "not in core's catalogue".into(),
        Some(core) if *core == r.version => format!("up to date{kept}"),
        Some(core) => format!("{} → {core}{kept}", r.version),
    }
}

// ------------------------------------------------------------------------------- pointman agent

/// `pointman agent <name> [add|remove <extension>]` (James, thread 2484 [3458]): an agent's own extensions,
/// the same as `/agent` in a thread, as you and unposted. `agent init|run` are old names of `init` and
/// `run` (setup.rs's MOVED); `agent retry` was the Python node's, retired with it (MB-283).
pub fn agent(a: AgentArgs) -> Result<()> {
    let w = &a.words;
    if w.first().is_some_and(|first| first == "retry") {
        exit("pointman agent retry: that was the Python node's queue of files, retired with it (MB-283)");
    }
    if !(w.len() == 1 || (w.len() == 3 && (w[1] == "add" || w[1] == "remove"))) || w[0].starts_with('-') {
        exit("pointman agent <name> [add|remove <extension>]");
    }
    let board = super::board()?;
    let owner = Owner::new(&board);
    let got = owner
        .call(
            "this",
            "POST",
            "/v1/workspaces/{ws}/commands/run",
            Some(&json!({"text": format!("/agent {}", w.join(" "))})),
        )
        .unwrap_or_else(|e| exit(e));
    println!("{}", s(&got["reply"]).replace("**", ""));
    Ok(())
}

// ------------------------------------------------------------------------------- the node itself

/// launchd's labels for this machine's node services, Python's and Rust's (cli.py's NODE_LABELS).
const NODE_LABELS: [(&str, &str); 2] =
    [("python", "ai.aurelio.messageboard.agent"), ("rust", "ai.aurelio.messageboard.node")];

/// Where uv keeps its tools, as uv works it out.
fn uv_tools() -> PathBuf {
    if let Some(d) = std::env::var_os("UV_TOOL_DIR") {
        return PathBuf::from(d);
    }
    let data =
        std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).unwrap_or_else(|| config::home().join(".local/share"));
    data.join("uv/tools")
}

/// The Python package's uv tool (node_update.py's RECEIPT is its receipt).
fn python_tool() -> PathBuf {
    uv_tools().join("message-board")
}

/// Where uv puts its tools' commands (`pointman`, `pointman-node` beside it).
fn tool_bin_dir() -> PathBuf {
    std::env::var_os("UV_TOOL_BIN_DIR")
        .or_else(|| std::env::var_os("XDG_BIN_HOME"))
        .map(|p| config::expand(Path::new(&p)))
        .unwrap_or_else(|| config::home().join(".local/bin"))
}

fn is_sha(s: &str) -> bool {
    s.len() == 40 && s.chars().all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c))
}

/// The commit the node was built from, when it came from core's package (git archive fills
/// messageboard/DEPLOYED in); None from a checkout, where it still says $Format:%H$ (node_update.py's
/// deployed_commit, read from the uv tool's own copy).
fn deployed_commit() -> Option<String> {
    let lib = std::fs::read_dir(python_tool().join("lib")).ok()?;
    lib.filter_map(Result::ok)
        .filter_map(|e| std::fs::read_to_string(e.path().join("site-packages/messageboard/DEPLOYED")).ok())
        .map(|t| t.trim().to_string())
        .find(|t| is_sha(t))
}

/// This machine as core names its node builds: aarch64-macos, x86_64-linux, … (node_update.py's).
fn platform_name() -> Option<String> {
    let arch = match std::env::consts::ARCH {
        "aarch64" => "aarch64",
        "x86_64" => "x86_64",
        _ => return None,
    };
    let os = match std::env::consts::OS {
        "macos" => "macos",
        "linux" => "linux",
        _ => return None,
    };
    Some(format!("{arch}-{os}"))
}

/// What core would install here, asked without fetching it (James, thread 4555 [4564]): the commit its
/// node package carries ("" when it serves none, from a checkout), and the commit its Rust `pointman` for
/// this platform was built from when that build isn't the one at `binary`, else None.
fn behind(raw: &Raw, binary: &Path) -> Result<(String, Option<String>)> {
    let r = raw.get("/v1/node/package", Duration::from_secs(60), false)?;
    if r.status != 200 && r.status != 404 {
        bail!("core didn't say which node it runs: {}", r.status);
    }
    let commit = if r.status == 200 && is_sha(r.header("x-mb-version")) { r.header("x-mb-version") } else { "" };
    let Some(name) = platform_name() else { return Ok((commit.into(), None)) };
    let b = raw.get(&format!("/v1/node/binary/{name}"), Duration::from_secs(60), false)?;
    if b.status == 404 {
        return Ok((commit.into(), None));
    }
    if b.status != 200 {
        bail!("core didn't say which pointman it has for {name}: {}", b.status);
    }
    if Some(b.header("x-mb-sha256").to_string()) == sha256_of(binary) {
        return Ok((commit.into(), None));
    }
    Ok((commit.into(), Some(b.header("x-mb-version").to_string())))
}

/// uv, where the node was installed with it.
fn find_uv() -> Option<PathBuf> {
    which("uv").or_else(|| {
        [
            PathBuf::from("/opt/homebrew/bin/uv"),
            config::home().join(".local/bin/uv"),
            PathBuf::from("/usr/local/bin/uv"),
        ]
        .into_iter()
        .find(|p| p.exists())
    })
}

/// What the node was installed with besides itself (`--with boto3`), its own extras, and its Python,
/// from uv's receipt, so an update keeps them.
fn receipt(tool: &Path) -> (Vec<String>, Vec<String>, Option<String>) {
    let table: toml::Table =
        std::fs::read_to_string(tool.join("uv-receipt.toml")).ok().and_then(|t| t.parse().ok()).unwrap_or_default();
    let tool_table = table.get("tool");
    let (mut withs, mut extras) = (vec![], vec![]);
    for r in tool_table.and_then(|t| t.get("requirements")).and_then(|r| r.as_array()).into_iter().flatten() {
        let Some(name) = r.get("name").and_then(|n| n.as_str()) else { continue };
        if name == "message-board" {
            extras = toml_strings(r.get("extras"));
        } else {
            withs.push(format!("{name}{}", r.get("specifier").and_then(|s| s.as_str()).unwrap_or("")));
        }
    }
    // the Python it runs on: the receipt's, else its venv's (pyvenv.cfg's 3.12.7 is 3.12)
    let python = tool_table.and_then(|t| t.get("python")).and_then(|p| p.as_str()).map(str::to_string).or_else(|| {
        let cfg = std::fs::read_to_string(tool.join("pyvenv.cfg")).ok()?;
        let v = cfg.lines().find_map(|l| l.strip_prefix("version_info"))?.trim_start().strip_prefix('=')?.trim();
        let mut parts = v.split('.');
        Some(format!("{}.{}", parts.next()?, parts.next()?))
    });
    (withs, extras, python)
}

/// Core's node package (a wheel) and its Rust `pointman`, installed over this node (node_update.py's
/// install): the wheel with uv, keeping what it was installed with; restarting is the caller's. Returns
/// the commit.
fn install(raw: &Raw, bin_dir: &Path) -> Result<String> {
    let uv = find_uv().context("uv isn't installed here, and the node is installed with it")?;
    let tool = python_tool();
    let (withs, extras, python) = receipt(&tool);
    let r = raw.get("/v1/node/package", Duration::from_secs(300), true)?;
    if r.status == 404 {
        bail!("core doesn't serve a node package yet (MB-107)");
    }
    if r.status != 200 {
        bail!("core didn't give the package: {} {}", r.status, r.text(200));
    }
    if sha256_hex(&r.body) != r.header("x-mb-sha256") {
        bail!("the package doesn't match its hash; not installed");
    }
    let name = r.filename();
    if !is_wheel(&name) {
        // it names a file here: never a path
        bail!("core gave a package that isn't a wheel: {}", repr(&name));
    }
    let commit = Some(r.header("x-mb-version")).filter(|c| is_sha(c)).unwrap_or("").to_string();
    let tmp = fresh_dir("pointman-node-update")?;
    let wheel = tmp.join(&name);
    let done = (|| {
        std::fs::write(&wheel, &r.body)?;
        let spec = if extras.is_empty() {
            wheel.display().to_string()
        } else {
            format!("message-board[{}] @ file://{}", extras.join(","), wheel.display())
        };
        let mut argv: Vec<String> = vec![uv.display().to_string(), "tool".into(), "install".into(), "--force".into()];
        if let Some(p) = python {
            argv.extend(["--python".into(), p]);
        }
        for w in withs {
            argv.extend(["--with".into(), w]);
        }
        argv.push(spec);
        run(&argv, None, Duration::from_secs(900))
    })();
    let _ = std::fs::remove_dir_all(&tmp);
    let out = done?;
    if !out.status.success() {
        bail!("uv couldn't install it: {}", tail(&out, 300));
    }
    // the node itself is updated: the binary can wait
    if let Err(e) = install_binary(raw, bin_dir) {
        eprintln!("node: pointman's binary wasn't installed: {e:#}");
    }
    let _ = install_pm(bin_dir);
    Ok(commit)
}

/// A folder of its own in the temp folder, as tempfile.TemporaryDirectory makes one: made here (never one
/// that was there already, or a link), and only this user's, so nobody else on the machine can change the
/// wheel between its hash check and uv.
fn fresh_dir(prefix: &str) -> Result<PathBuf> {
    use std::os::unix::fs::DirBuilderExt;
    for n in 0..100u32 {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.subsec_nanos());
        let dir = std::env::temp_dir().join(format!("{prefix}-{}-{nanos:x}{n}", std::process::id()));
        match std::fs::DirBuilder::new().mode(0o700).create(&dir) {
            Ok(()) => return Ok(dir),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e).with_context(|| format!("making {}", dir.display())),
        }
    }
    bail!("couldn't make a folder of its own in {}", std::env::temp_dir().display())
}

/// `message_board-<version>-py3-none-any.whl`, and nothing that could be a path.
fn is_wheel(name: &str) -> bool {
    name.strip_prefix("message_board-")
        .and_then(|r| r.strip_suffix("-py3-none-any.whl"))
        .is_some_and(|v| !v.is_empty() && v.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '+')))
}

/// Core's Rust `pointman` for this platform, checked against its hash, as bin_dir/pointman-node (a rename,
/// so a running one keeps its file). Returns the platform, or None when core has no build for it.
fn install_binary(raw: &Raw, bin_dir: &Path) -> Result<Option<String>> {
    let Some(name) = platform_name() else { return Ok(None) };
    let r = raw.get(&format!("/v1/node/binary/{name}"), Duration::from_secs(300), true)?;
    if r.status == 404 {
        return Ok(None);
    }
    if r.status != 200 {
        bail!("core didn't give pointman: {} {}", r.status, r.text(200));
    }
    let given = r.filename();
    if given != "pointman" {
        bail!("core gave something that isn't pointman: {}", repr(&given));
    }
    if sha256_hex(&r.body) != r.header("x-mb-sha256") {
        bail!("pointman doesn't match its hash; not installed");
    }
    std::fs::create_dir_all(bin_dir)?;
    let new = bin_dir.join(".pointman-node.new");
    std::fs::write(&new, &r.body)?;
    std::fs::set_permissions(&new, std::fs::Permissions::from_mode(0o755))?;
    std::fs::rename(&new, bin_dir.join("pointman-node"))?;
    Ok(Some(name))
}

/// `pm` as a quiet shortcut for `pointman` (MB-233), only where the name is free: a link beside
/// `pointman`, unless something on the PATH is already called `pm`.
fn install_pm(bin_dir: &Path) -> std::io::Result<()> {
    let (link, target) = (bin_dir.join("pm"), bin_dir.join("pointman"));
    if std::fs::read_link(&link).is_ok_and(|t| t == Path::new("pointman") || t == target) {
        return Ok(());
    }
    if which("pm").is_some() || link.symlink_metadata().is_ok() || !target.exists() {
        return Ok(());
    }
    std::os::unix::fs::symlink("pointman", &link)
}

/// One of this machine's node services: the command that restarts it, and the program it runs where
/// that can be read.
struct Service {
    node: &'static str,
    restart: Vec<String>,
    runs: Option<PathBuf>,
}

/// This machine's node services, Python's and Rust's (MB-191) (cli.py's `_node_services`): launchd's
/// jobs on a Mac, systemd's user units elsewhere, each there when its file is. The Python node's goes when
/// it's retired here (MB-283: the installers keep it as .off), and then isn't restarted.
fn node_services(home: &Path) -> Vec<Service> {
    if cfg!(target_os = "macos") {
        // SAFETY: getuid has no preconditions and can't fail
        let uid = unsafe { libc::getuid() };
        let kick =
            |label: &str| vec!["launchctl".into(), "kickstart".into(), "-k".into(), format!("gui/{uid}/{label}")];
        let mut found = vec![];
        for (node, label) in NODE_LABELS {
            let plist = home.join("Library/LaunchAgents").join(format!("{label}.plist"));
            if !plist.is_file() {
                continue;
            }
            // the Python node's job starts it through a helper app: only the Rust one's program is its own
            let runs = if node == "rust" { program_of(&plist) } else { None };
            found.push(Service { node, restart: kick(label), runs });
        }
        return found;
    }
    let units = home.join(".config/systemd/user");
    let systemctl = |unit: &str| vec!["systemctl".into(), "--user".into(), "restart".into(), unit.to_string()];
    let mut found = vec![];
    // the Python node's: the unit `pointman init` described, else nixos's hand-made one from before
    let python = ["pointman-node", "mb-agent"].into_iter().find(|u| units.join(format!("{u}.service")).is_file());
    if let Some(unit) = python {
        found.push(Service { node: "python", restart: systemctl(unit), runs: None });
    }
    if let Ok(text) = std::fs::read_to_string(units.join("pointman-rust-node.service")) {
        let start = text
            .lines()
            .find_map(|l| l.strip_prefix("ExecStart=").and_then(|v| v.split_whitespace().next()))
            .map(|p| PathBuf::from(p.replace("%h", &home.display().to_string())));
        found.push(Service { node: "rust", restart: systemctl("pointman-rust-node"), runs: start });
    }
    found
}

/// The first of a launchd job's ProgramArguments (plutil reads any plist).
fn program_of(plist: &Path) -> Option<PathBuf> {
    let out = Command::new("/usr/bin/plutil")
        .args(["-extract", "ProgramArguments", "json", "-o", "-"])
        .arg(plist)
        .stderr(Stdio::null())
        .output()
        .ok()
        .filter(|o| o.status.success())?;
    let argv: Vec<String> = serde_json::from_slice(&out.stdout).ok()?;
    argv.into_iter().next().map(PathBuf::from)
}

/// `pointman upgrade`'s last line (James, thread 4555 [4564]): when core runs another build than this node,
/// core's package goes over it and its Rust `pointman-node` beside it, and each node service here whose
/// build changed restarts; woken runs carry on. Asked by headers, so a node that's level fetches nothing.
/// One installed from a checkout is left as it is, as a development copy of an extension is. Returns
/// whether it went wrong.
fn upgrade_node(here: &Here) -> bool {
    let Some(mine) = deployed_commit() else {
        println!("node: installed from a checkout, so left as it is");
        return false;
    };
    let mine7 = first7(&mine);
    let services = node_services(&config::home());
    let bin_dir = tool_bin_dir();
    let binary = bin_dir.join("pointman-node");
    let was_linked = is_rust_link(&bin_dir.join("pointman"));
    let raw = match here.raw() {
        Ok(r) => r,
        Err(e) => {
            println!("node {mine7}: couldn't ask core which build it runs: {e:#}");
            return true;
        }
    };
    let (core, rust) = match behind(&raw, &binary) {
        Ok(got) => got,
        Err(e) => {
            println!("node {mine7}: couldn't ask core which build it runs: {e:#}");
            return true;
        }
    };
    // "": core runs from a checkout, with no package to give
    let newer = !core.is_empty() && core != mine;
    let mut restart: Vec<&str> = vec![];
    if !newer && rust.is_none() {
        if core.is_empty() {
            println!("node {mine7}: core runs from a checkout, so it has no node to give");
        } else {
            println!("node {mine7}: up to date");
        }
    } else {
        let done = if newer { install(&raw, &bin_dir).map(|_| ()) } else { install_binary(&raw, &bin_dir).map(|_| ()) };
        if let Err(e) = done {
            let to = if newer { core.as_str() } else { rust.as_deref().unwrap_or("?") };
            println!("node {mine7} → {}: {e:#}", first7(to));
            return true;
        }
        if newer {
            println!("node {mine7} → {}", first7(&core));
        } else {
            println!("node {mine7}: up to date, and its Rust build → {}", first7(rust.as_deref().unwrap_or("?")));
        }
        restart = services
            .iter()
            .filter(|s| (s.node == "python" && newer) || (s.node == "rust" && rust.is_some()))
            .map(|s| s.node)
            .collect();
    }
    // MB-329: once the Python node is retired here, `pointman` is this build. uv's install writes the
    // package's own `pointman` over the link, so it goes back each time; said only when it's new
    if !services.iter().any(|s| s.node == "python") {
        match link_rust_cli(&bin_dir) {
            Ok(true) if !was_linked => println!("  `pointman` is the Rust build now; core's verbs go to `pointman-py`"),
            Ok(_) => {}
            Err(e) => println!("  `pointman` stays the Python one: {e}"),
        }
    }
    // before MB-286 the Rust node's job ran ~/.local/bin/mb-node: what's installed beside it isn't what runs
    if let Some(runs) = services.iter().find(|s| s.node == "rust").and_then(|s| s.runs.as_ref()) {
        if *runs != binary && sha256_of(runs) != sha256_of(&binary) {
            restart.retain(|n| *n != "rust");
            println!(
                "  the Rust node's service runs {}, an older build than {}: node/packaging/install-macos.sh (or \
                 -linux.sh) moves it over (MB-286)",
                runs.display(),
                binary.display()
            );
        }
    }
    if !restart.is_empty() {
        restart_nodes(&services, &restart, "pointman upgrade");
        println!("  The node is restarting: it's back in about 10 s, and woken runs carry on.");
    }
    false
}

pub(crate) fn is_rust_link(path: &Path) -> bool {
    std::fs::read_link(path).is_ok_and(|to| to == Path::new("pointman-node"))
}

/// `pointman` → `pointman-node` in `bin_dir` (as the installers' --alone links it), where the package has
/// put its own CLI there as `pointman-py`, for core's verbs. True when it's linked (now or already).
pub(crate) fn link_rust_cli(bin_dir: &Path) -> std::io::Result<bool> {
    let link = bin_dir.join("pointman");
    if !bin_dir.join("pointman-py").is_file() || !bin_dir.join("pointman-node").is_file() {
        return Ok(false);
    }
    if is_rust_link(&link) {
        return Ok(true);
    }
    // a new link, then a rename over uv's script: `pointman` is never missing
    let new = bin_dir.join(".pointman.new");
    std::fs::remove_file(&new).ok();
    std::os::unix::fs::symlink("pointman-node", &new)?;
    std::fs::rename(&new, &link)?;
    Ok(true)
}

/// Restart those node services: launchd or systemd starts each again, and woken runs carry on through it.
fn restart_nodes(services: &[Service], which: &[&str], said: &str) {
    for s in services.iter().filter(|s| which.contains(&s.node)) {
        match run(&s.restart, None, Duration::from_secs(60)) {
            Err(e) => exit(format!("{said}: {e:#}")),
            Ok(o) if !o.status.success() => {
                let why = tail(&o, usize::MAX);
                exit(format!("{said}: {}", if why.is_empty() { "it failed".into() } else { why }))
            }
            Ok(_) => {}
        }
    }
}

// ------------------------------------------------------------------------------- moved MCP servers

/// What a client's config says for a server moved behind the node (mcp_move.py's `entry`): this
/// install's Python `pointman`, as the node wrote it.
fn moved_entry(id: &str) -> Value {
    let beside = python_tool().join("bin/pointman");
    let command = if beside.exists() {
        beside
    } else {
        which("pointman").unwrap_or_else(|| config::home().join(".local/bin/pointman"))
    };
    json!({"command": command.display().to_string(), "args": ["mcp", "--server", id]})
}

type Runner<'a> = &'a dyn Fn(&[String], &Path) -> Result<Output>;

/// A client's own OAuth MCP server that the node had moved behind it (MB-49), put back in its client's
/// config as it was, and its extension turned off (mcp_move.py's put_back). None: `id` wasn't one.
fn put_back(state_dir: &Path, id: &str, claude: &Path, run: Runner) -> Result<Option<String>> {
    let file = state_dir.join("mcp-moved.json");
    let mut known = read_json(&file).as_object().cloned().unwrap_or_default();
    let Some(s) = known.remove(id) else { return Ok(None) };
    switch(&s, &s["server"], claude, run, &moved_entry(id))?;
    turn(state_dir, id, false)?;
    write_keeping(&file, &serde_json::to_string_pretty(&Value::Object(known))?, 0o644)?;
    Ok(Some(format!("{} is back in {} as it was", py(&s["name"]), py(&s["file"]))))
}

/// Replace the server's entry in its client's config with `new` (`old`: what's there now, put back if
/// Claude Code takes the one out and not the other in).
fn switch(moved: &Value, new: &Value, claude: &Path, run: Runner, old: &Value) -> Result<()> {
    let m = moved;
    let name = s(&m["name"]);
    let client = m["client"].as_str().unwrap_or("claude");
    if client == "claude" {
        // every Claude Code session rewrites ~/.claude.json: only Claude Code's own writer changes it
        let scope = m["scope"].as_str().unwrap_or("user");
        let cwd = PathBuf::from(s(&m["cwd"]));
        let claude = claude.display().to_string();
        let mcp = |args: &[&str]| -> Vec<String> {
            [claude.as_str(), "mcp"].iter().chain(args).map(|a| a.to_string()).collect()
        };
        let o = run(&mcp(&["remove", name, "-s", scope]), &cwd)?;
        if !o.status.success() {
            bail!("`claude mcp remove` failed: {}", tail(&o, 300));
        }
        let o = run(&mcp(&["add-json", name, &new.to_string(), "-s", scope]), &cwd)?;
        if !o.status.success() {
            let _ = run(&mcp(&["add-json", name, &old.to_string(), "-s", scope]), &cwd);
            bail!("`claude mcp add-json` failed: {}", tail(&o, 300));
        }
        return Ok(());
    }
    let path = PathBuf::from(s(&m["path"]));
    let text = std::fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;
    if client == "codex" {
        // the person's own config.toml: everything else in it stays as it was
        let mut doc: toml_edit::DocumentMut =
            text.parse().with_context(|| format!("{} isn't valid TOML", path.display()))?;
        let servers = doc.get_mut("mcp_servers").and_then(|t| t.as_table_like_mut());
        let Some(servers) = servers.filter(|t| t.contains_key(name)) else {
            bail!("{name} isn't in {} any more", py(&m["file"]))
        };
        servers.insert(name, toml_edit::Item::Table(toml_table(new)));
        return write_keeping(&path, &doc.to_string(), 0o600);
    }
    let mut doc: Value = serde_json::from_str(&text).with_context(|| format!("{} isn't JSON", path.display()))?;
    let Some(servers) = doc.get_mut("mcpServers").and_then(Value::as_object_mut).filter(|m| m.contains_key(name))
    else {
        bail!("{name} isn't in {} any more", tilde(&path))
    };
    servers.insert(name.to_string(), new.clone());
    write_keeping(&path, &(serde_json::to_string_pretty(&doc)? + "\n"), 0o600)
}

/// A JSON object as a TOML table (tomlkit's, from a dict): objects in it become tables of their own.
fn toml_table(v: &Value) -> toml_edit::Table {
    let mut t = toml_edit::Table::new();
    for (k, v) in v.as_object().into_iter().flatten() {
        if let Some(item) = toml_item(v) {
            t.insert(k, item);
        }
    }
    t
}

fn toml_item(v: &Value) -> Option<toml_edit::Item> {
    Some(match v {
        Value::Object(_) => toml_edit::Item::Table(toml_table(v)),
        _ => toml_edit::value(toml_value(v)?),
    })
}

fn toml_value(v: &Value) -> Option<toml_edit::Value> {
    Some(match v {
        Value::Null => return None,
        Value::Bool(b) => (*b).into(),
        Value::Number(n) => match n.as_i64() {
            Some(i) => i.into(),
            None => n.as_f64()?.into(),
        },
        Value::String(s) => s.as_str().into(),
        Value::Array(a) => toml_edit::Value::Array(a.iter().filter_map(toml_value).collect()),
        Value::Object(m) => {
            let mut t = toml_edit::InlineTable::new();
            for (k, v) in m {
                if let Some(v) = toml_value(v) {
                    t.insert(k, v);
                }
            }
            toml_edit::Value::InlineTable(t)
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A scratch folder of the test's own.
    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("pointman-ext-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn here(dir: &Path) -> Here {
        Here {
            board: Board {
                server: "http://127.0.0.1:9".into(),
                token: "t".into(),
                name: "studio".into(),
                admin_token: None,
            },
            extensions_dir: dir.join("installed"),
            state_dir: dir.join("state"),
            allow_file: dir.join("node-allow.toml"),
            configured: vec![],
        }
    }

    fn manifest(dir: &Path, id: &str, version: &str, extra: &str) {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(
            dir.join("extension.toml"),
            format!(
                "[extension]\nid = \"{id}\"\nname = \"{}\"\nversion = \"{version}\"\npublisher = \"aurelio\"\nsummary = \"x\"\n{extra}",
                id.to_uppercase()
            ),
        )
        .unwrap();
    }

    const RUNS: &str = "[run]\ncommand = [\"python\", \"-m\", \"x\"]\nruntime = \"python3.12\"\n";

    /// A tar entry's 512-byte header (ustar), its checksum filled in.
    fn header(name: &str, size: usize, mode: u32, kind: u8) -> Vec<u8> {
        let mut h = vec![0u8; 512];
        h[..name.len()].copy_from_slice(name.as_bytes());
        h[100..107].copy_from_slice(format!("{mode:07o}").as_bytes());
        h[124..135].copy_from_slice(format!("{size:011o}").as_bytes());
        h[156] = kind;
        h[257..263].copy_from_slice(b"ustar\0");
        h[148..156].copy_from_slice(b"        ");
        let sum: u32 = h.iter().map(|b| *b as u32).sum();
        h[148..155].copy_from_slice(format!("{sum:06o}\0").as_bytes());
        h
    }

    fn tar_gz(entries: &[(&str, &[u8], u32, u8)]) -> Vec<u8> {
        use std::io::Write;
        let mut tar = vec![];
        for (name, data, mode, kind) in entries {
            tar.extend(header(name, data.len(), *mode, *kind));
            tar.extend(*data);
            tar.resize(tar.len().div_ceil(512) * 512, 0);
        }
        tar.extend([0u8; 1024]);
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        gz.write_all(&tar).unwrap();
        gz.finish().unwrap()
    }

    #[test]
    fn names_with_versions_as_uv_has_them() {
        let ok = |t: &str| parse_spec(t).unwrap();
        assert_eq!(ok("rota"), ("rota".into(), None));
        assert_eq!(ok(" rota==0.3.0 "), ("rota".into(), Some("==0.3.0".into())));
        assert_eq!(ok("rota>=0.4,<1"), ("rota".into(), Some(">=0.4,<1".into())));
        assert_eq!(ok("rota>= 0.4, <1"), ("rota".into(), Some(">=0.4,<1".into())));
        assert_eq!(ok("rota@0.3.0"), ("rota".into(), Some("==0.3.0".into())));
        assert_eq!(ok("rota@latest"), ("rota".into(), Some(String::new())));
        let bad = |t: &str| parse_spec(t).unwrap_err().to_string();
        let name =
            "isn't an extension's name (rota), with versions as uv has them (rota==0.3.0, 'rota>=0.4,<1', rota@latest)";
        assert_eq!(bad("rota >= 0.4, <1"), format!("'rota >= 0.4, <1' {name}"));
        for t in ["Rota", "r", "rota!", "rota@1.2"] {
            assert_eq!(bad(t), format!("'{t}' {name}"));
        }
        assert_eq!(bad("it's"), format!("\"it's\" {name}"));
        assert_eq!(bad("rota@0.3.0-rc1"), "'==0.3.0-rc1' isn't a version range: ==0.3.0, >=0.4, >=0.4,<1");
        assert_eq!(bad("rota>=x"), "'>=x' isn't a version range: ==0.3.0, >=0.4, >=0.4,<1");
        assert_eq!(bad("rota=0.3"), "'=0.3' isn't a version range: ==0.3.0, >=0.4, >=0.4,<1");
        assert!(is(&parse_spec("Rota").unwrap_err(), |f| matches!(f, Fail::Said(_))));
    }

    #[test]
    fn repos_by_name_url_or_ssh() {
        let g = |t: &str| github(t).map(|(o, r)| format!("{o} {r}"));
        assert_eq!(g("pointman-ai/pointman-rota").as_deref(), Some("pointman-ai pointman-rota"));
        assert_eq!(g("https://github.com/a/b.git").as_deref(), Some("a b"));
        assert_eq!(g("git@github.com:a/b.git/").as_deref(), Some("a b"));
        assert_eq!(g("a/.git").as_deref(), Some("a .git"));
        assert_eq!(g("a/b/c"), None);
        assert_eq!(g("rota"), None);
    }

    #[test]
    fn an_allowlist_behind_a_link_stays_a_link_and_updates_get_their_own_folder() {
        let d = scratch("links");
        let (real, link) = (d.join("dotfiles-allow.toml"), d.join("node-allow.toml"));
        std::fs::write(&real, "# mine\nextensions = [\"blender\"]\n").unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();
        assert!(allow(&link, "resolve").unwrap());
        assert!(std::fs::symlink_metadata(&link).unwrap().file_type().is_symlink());
        assert_eq!(std::fs::read_to_string(&real).unwrap(), "# mine\nextensions = [\"blender\", \"resolve\"]\n");

        let (a, b) = (fresh_dir("pointman-ext-fresh").unwrap(), fresh_dir("pointman-ext-fresh").unwrap());
        assert_ne!(a, b, "never one that was there already");
        assert_eq!(std::fs::metadata(&a).unwrap().permissions().mode() & 0o777, 0o700);
        for x in [a, b, d] {
            std::fs::remove_dir_all(x).unwrap();
        }
    }

    #[test]
    fn unpacks_plain_files_and_folders_only() {
        let dest = scratch("unpack");
        let long = format!("pkg/{}/deep.txt", "d".repeat(120));
        let record = format!(" path={long}\n");
        let pax = format!("{}{record}", record.len() + 3);
        assert_eq!(pax.len(), pax.split(' ').next().unwrap().parse::<usize>().unwrap(), "a record's length is its own");
        let gz = tar_gz(&[
            ("./", b"", 0o755, b'5'),
            ("extension.toml", b"[extension]\n", 0o664, b'0'),
            ("bin/tick", b"\x7fELF", 0o4755, b'0'),
            ("././@PaxHeader", pax.as_bytes(), 0o644, b'x'),
            ("ignored-name", b"long", 0o644, b'0'),
        ]);
        unpack(&gz, &dest).unwrap();
        let mode = |p: &str| std::fs::metadata(dest.join(p)).unwrap().permissions().mode() & 0o7777;
        assert_eq!(std::fs::read(dest.join("bin/tick")).unwrap(), b"\x7fELF");
        assert_eq!((mode("bin/tick"), mode("extension.toml")), (0o755, 0o644)); // no setuid, no group write
        assert_eq!(std::fs::read_to_string(dest.join(&long)).unwrap(), "long");
        assert!(!dest.join("ignored-name").exists());

        for (name, kind) in [("../out", b'0'), ("/etc/x", b'0'), ("a/../../b", b'0'), ("link", b'2'), ("dev", b'3')] {
            let err = unpack(&tar_gz(&[(name, b"", 0o644, kind)]), &dest).unwrap_err().to_string();
            assert!(err.contains("isn't safe to unpack") || err.contains("isn't a plain file"), "{name}: {err}");
        }
        assert!(!dest.parent().unwrap().join("out").exists());
        let mut gz = tar_gz(&[("x", b"abc", 0o644, b'0')]);
        assert!(unpack(&gz[..gz.len() / 2], &dest).is_err());
        gz = {
            let mut tar = header("x", 3, 0o644, b'0');
            tar[0] = b'y'; // the checksum no longer adds up
            tar.extend([0u8; 1536]);
            let mut e = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
            std::io::Write::write_all(&mut e, &tar).unwrap();
            e.finish().unwrap()
        };
        assert!(unpack(&gz, &dest).unwrap_err().to_string().contains("bad checksum"));
        std::fs::remove_dir_all(dest).ok();
    }

    #[test]
    fn ranges_failed_versions_and_turning_on_and_off() {
        let dir = scratch("state");
        let h = here(&dir);
        assert!(requirements(&h.state_dir).is_empty());
        set_requirement(&h.state_dir, "rota", Some(">=0.5,<0.6")).unwrap();
        set_requirement(&h.state_dir, "alpha", Some("==1.0.0")).unwrap();
        assert!(set_requirement(&h.state_dir, "rota", Some("~0.5"))
            .unwrap_err()
            .to_string()
            .contains("bad version range"));
        let text = std::fs::read_to_string(h.state_dir.join("extensions/requirements.json")).unwrap();
        assert_eq!(text, r#"{"alpha":"==1.0.0","rota":">=0.5,<0.6"}"#); // sorted, as json.dumps(sort_keys=True)
        set_requirement(&h.state_dir, "alpha", Some("")).unwrap();
        assert_eq!(requirements(&h.state_dir), BTreeMap::from([("rota".into(), ">=0.5,<0.6".into())]));

        for v in ["0.4.0", "0.5.0", "0.5.2", "0.6.0"] {
            manifest(&h.extensions_dir.join("rota").join(v), "rota", v, RUNS);
        }
        std::fs::create_dir_all(h.extensions_dir.join("rota/.0.7.0.partial")).unwrap();
        assert_eq!(versions(&h.extensions_dir, "rota"), ["0.4.0", "0.5.0", "0.5.2", "0.6.0"]);
        write_json(&h.state_dir.join("extensions/failed.json"), &json!({"rota": {"0.5.2": "exited with code 1"}}))
            .unwrap();
        let skip = outside(&h.extensions_dir, &h.state_dir, "rota");
        assert_eq!(skip.keys().collect::<Vec<_>>(), ["0.4.0", "0.5.2", "0.6.0"]);
        assert_eq!(skip["0.6.0"], "outside >=0.5,<0.6");
        assert!(find(&h.extensions_dir, "rota", &skip).unwrap().ends_with("rota/0.5.0"));
        assert!(find(&h.extensions_dir, "nope", &skip).unwrap_err().to_string().contains("nope isn't installed in"));
        clear_failed(&h.state_dir, "rota", "0.5.2").unwrap();
        assert_eq!(read_json(&h.state_dir.join("extensions/failed.json")), json!({}));

        turn(&h.state_dir, "rota", true).unwrap();
        turn(&h.state_dir, "alpha", true).unwrap();
        turn(&h.state_dir, "alpha", false).unwrap();
        assert_eq!(read_json(&h.state_dir.join("extensions/enabled.json")), json!({"on": ["rota"], "off": ["alpha"]}));
        assert!(wanted(&h).is_empty()); // turned on, but not allowed
        std::fs::write(&h.allow_file, "# mine\nfolders = [\"/x\"]  # keep\n").unwrap();
        assert!(allow(&h.allow_file, "rota").unwrap());
        assert!(!allow(&h.allow_file, "rota").unwrap());
        assert_eq!(
            std::fs::read_to_string(&h.allow_file).unwrap(),
            "# mine\nfolders = [\"/x\"]  # keep\nextensions = [\"rota\"]\n"
        );
        assert_eq!(wanted(&h), ["rota"]);
        assert!(disallow(&h.allow_file, "rota").unwrap() && !disallow(&h.allow_file, "rota").unwrap());
        assert!(std::fs::read_to_string(&h.allow_file).unwrap().starts_with("# mine\nfolders = [\"/x\"]  # keep\n"));
        std::fs::write(&h.allow_file, "extensions = \"rota\"\n").unwrap();
        assert!(allow(&h.allow_file, "x").unwrap_err().to_string().contains("isn't a list"));
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn lists_what_is_installed_and_where_it_stands() {
        let dir = scratch("list");
        let mut h = here(&dir);
        h.configured = vec!["blender".into()];
        manifest(&h.extensions_dir.join("blender/0.1.0"), "blender", "0.1.0", RUNS);
        manifest(&h.extensions_dir.join("karpathy/0.2.0"), "karpathy", "0.2.0", "[behavior]\nskill = \"SKILL.md\"\n");
        manifest(&h.extensions_dir.join("resolve"), "resolve", "0.1.0", RUNS);
        std::fs::create_dir_all(h.extensions_dir.join("broken/0.1.0")).unwrap();
        std::fs::write(h.extensions_dir.join("broken/0.1.0/extension.toml"), "not toml [").unwrap();
        std::fs::write(&h.allow_file, "extensions = [\"karpathy\"]\n").unwrap();
        write_json(&h.state_dir.join("extensions/failed.json"), &json!({"blender": {"0.2.0": "no answer in 30 s"}}))
            .unwrap();
        let rows = installed_list(&h);
        let shown: Vec<String> = rows
            .iter()
            .map(|r| format!("{} {} {} {} {} {}", r.id, r.version, r.kind, r.on, r.allowed, r.dev))
            .collect();
        assert_eq!(
            shown,
            [
                "blender 0.1.0 process true false false",
                "broken ? broken false false false",
                "karpathy 0.2.0 behavior false true false",
                "resolve 0.1.0 process false false true"
            ]
        );
        assert_eq!(rows[0].failed["0.2.0"], "no answer in 30 s");
        let latest =
            BTreeMap::from([("blender".to_string(), "0.2.0".to_string()), ("karpathy".into(), "0.2.0".into())]);
        let col: Vec<String> = rows.iter().map(|r| latest_column(r, Some(&latest))).collect();
        assert_eq!(col, ["0.1.0 → 0.2.0", "not in core's catalogue", "up to date", "development copy"]);
        let kept = Row { want: Some("==0.1.0".into()), ..rows.into_iter().next().unwrap() };
        assert_eq!(latest_column(&kept, None), "(kept to ==0.1.0)");
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn a_development_copy_is_copied_in_and_allowed() {
        let dir = scratch("dev");
        let h = here(&dir);
        let src = dir.join("src/mine");
        manifest(&src, "mine", "0.3.0", "[behavior]\nskill = \"SKILL.md\"\n");
        std::fs::write(src.join("SKILL.md"), "Be brief.").unwrap();
        std::fs::create_dir_all(src.join(".git")).unwrap();
        std::fs::create_dir_all(src.join("__pycache__")).unwrap();
        let said = add_local(&h, &src).unwrap();
        let dest = h.extensions_dir.join("mine/0.3.0");
        assert_eq!(
            said,
            format!(
                "MINE 0.3.0 added on studio, in {}\nmine is now in extensions in {}\nwakes add it for the agents it's \
                 switched on for: behaviors in wake.toml, or the apps",
                dest.display(),
                h.allow_file.display()
            )
        );
        assert!(dest.join("SKILL.md").exists() && !dest.join(".git").exists() && !dest.join("__pycache__").exists());
        let again = add_local(&h, &dest).unwrap_err().to_string();
        assert!(again.ends_with("is already where mine 0.3.0 is installed"), "{again}");

        let bin = dir.join("src/tick");
        manifest(&bin, "tick", "0.1.0", "[run]\ncommand = [\"bin/tick\"]\nruntime = \"binary\"\n");
        let err = add_local(&h, &bin).unwrap_err().to_string();
        assert!(err.ends_with("has no bin/tick to run: build it, and put the binary there"), "{err}");
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn a_moved_server_goes_back_where_it_was() {
        let dir = scratch("moved");
        let state = dir.join("state");
        let codex = dir.join("config.toml");
        std::fs::write(
            &codex,
            "# my codex\nmodel = \"o3\"\n\n[mcp_servers.linear]\ncommand = \"pointman\"\nargs = [\"mcp\"]\n",
        )
        .unwrap();
        let gemini = dir.join("settings.json");
        std::fs::write(&gemini, r#"{"theme": "dark", "mcpServers": {"linear": {"command": "pointman"}}, "zz": 1}"#)
            .unwrap();
        let moved = json!({
            "mcp_linear": {"id": "c1", "name": "linear", "client": "claude", "scope": "user", "cwd": dir, "file": "~/.claude.json",
                           "server": {"type": "http", "url": "https://mcp.linear.app/mcp"}},
            "mcp_lin_codex": {"id": "c2", "name": "linear", "client": "codex", "path": codex, "file": "~/.codex/config.toml",
                              "server": {"url": "https://mcp.linear.app/mcp", "env": {"A": "1"}}},
            "mcp_lin_gemini": {"id": "c3", "name": "linear", "client": "gemini", "path": gemini, "file": "~/.gemini/settings.json",
                               "server": {"httpUrl": "https://mcp.linear.app/mcp"}},
        });
        write_json(&state.join("mcp-moved.json"), &moved).unwrap();
        let ran = std::sync::Mutex::new(vec![]);
        let ok = |argv: &[String], cwd: &Path| -> Result<Output> {
            ran.lock().unwrap().push((argv[1..].join(" "), cwd.to_path_buf()));
            Ok(Command::new("true").output().unwrap())
        };
        let claude = Path::new("/fake/claude");
        assert_eq!(put_back(&state, "rota", claude, &ok).unwrap(), None);
        let back = put_back(&state, "mcp_linear", claude, &ok).unwrap().unwrap();
        assert_eq!(back, "linear is back in ~/.claude.json as it was");
        {
            let ran = ran.lock().unwrap();
            assert_eq!(ran[0].0, "mcp remove linear -s user");
            assert_eq!(ran[1].0, r#"mcp add-json linear {"type":"http","url":"https://mcp.linear.app/mcp"} -s user"#);
            assert_eq!(ran[1].1, dir);
        }
        assert_eq!(read_json(&state.join("extensions/enabled.json"))["off"], json!(["mcp_linear"]));

        put_back(&state, "mcp_lin_codex", claude, &ok).unwrap().unwrap();
        let text = std::fs::read_to_string(&codex).unwrap();
        assert!(
            text.starts_with(
                "# my codex\nmodel = \"o3\"\n\n[mcp_servers.linear]\nurl = \"https://mcp.linear.app/mcp\"\n"
            ),
            "{text}"
        );
        assert!(text.contains("[mcp_servers.linear.env]\nA = \"1\"") && !text.contains("command"), "{text}");
        put_back(&state, "mcp_lin_gemini", claude, &ok).unwrap().unwrap();
        let doc: Value = serde_json::from_str(&std::fs::read_to_string(&gemini).unwrap()).unwrap();
        assert_eq!(doc["mcpServers"]["linear"], json!({"httpUrl": "https://mcp.linear.app/mcp"}));
        assert_eq!(doc.as_object().unwrap().keys().collect::<Vec<_>>(), ["theme", "mcpServers", "zz"]); // order kept
        assert_eq!(read_json(&state.join("mcp-moved.json")), json!({}));

        // Claude Code wouldn't take the entry: the one it had goes back in, and it's said
        write_json(&state.join("mcp-moved.json"), &json!({"mcp_x": moved["mcp_linear"]})).unwrap();
        let calls = std::sync::Mutex::new(0);
        let add_fails = |argv: &[String], _: &Path| -> Result<Output> {
            *calls.lock().unwrap() += 1;
            let fail = argv[2] == "add-json" && argv[4].contains("mcp.linear.app");
            Ok(Command::new("sh").args(["-c", if fail { "echo nope >&2; exit 1" } else { "true" }]).output().unwrap())
        };
        let err = put_back(&state, "mcp_x", claude, &add_fails).unwrap_err().to_string();
        assert_eq!((err.as_str(), *calls.lock().unwrap()), ("`claude mcp add-json` failed: nope", 3));
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn what_uv_installed_the_node_with() {
        let dir = scratch("receipt");
        std::fs::write(
            dir.join("uv-receipt.toml"),
            "[tool]\nrequirements = [\n  { name = \"message-board\", path = \"/tmp/x.whl\", extras = [\"s3\"] },\n  \
             { name = \"boto3\" },\n  { name = \"httpx\", specifier = \">=0.27\" },\n]\npython = \"3.12\"\n",
        )
        .unwrap();
        assert_eq!(receipt(&dir), (vec!["boto3".into(), "httpx>=0.27".into()], vec!["s3".into()], Some("3.12".into())));
        std::fs::write(dir.join("uv-receipt.toml"), "[tool]\n").unwrap();
        std::fs::write(dir.join("pyvenv.cfg"), "home = /x\nversion_info = 3.13.5\n").unwrap();
        assert_eq!(receipt(&dir), (vec![], vec![], Some("3.13".into())));
        assert!(is_wheel("message_board-0.1.0-py3-none-any.whl"));
        assert!(!is_wheel("../message_board-0.1.0-py3-none-any.whl") && !is_wheel("message_board--py3-none-any.whl"));
        assert!(is_sha(&"a".repeat(40)) && !is_sha(&"A".repeat(40)) && !is_sha("$Format:%H$"));
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn pointman_links_to_the_rust_build_once_the_package_has_pointman_py() {
        let bin = scratch("link");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(bin.join("pointman"), "#!python").unwrap();
        std::fs::write(bin.join("pointman-node"), "rust").unwrap();
        // an older package, with no `pointman-py`: `pointman` stays the Python one
        assert!(!link_rust_cli(&bin).unwrap());
        assert_eq!(std::fs::read_to_string(bin.join("pointman")).unwrap(), "#!python");
        std::fs::write(bin.join("pointman-py"), "#!python").unwrap();
        assert!(link_rust_cli(&bin).unwrap());
        assert!(is_rust_link(&bin.join("pointman")));
        assert_eq!(std::fs::read_to_string(bin.join("pointman")).unwrap(), "rust");
        // already: left as it is
        assert!(link_rust_cli(&bin).unwrap());
        // uv's next install writes its script over the link: it goes back
        std::fs::remove_file(bin.join("pointman")).unwrap();
        std::fs::write(bin.join("pointman"), "#!python").unwrap();
        assert!(!is_rust_link(&bin.join("pointman")));
        assert!(link_rust_cli(&bin).unwrap() && is_rust_link(&bin.join("pointman")));
        assert!(!bin.join(".pointman.new").exists());
        std::fs::remove_dir_all(bin).ok();
    }

    #[test]
    fn the_node_services_here() {
        let home = scratch("services");
        // none installed (the Python node's retired, MB-283): nothing to restart
        assert!(node_services(&home).is_empty());
        if cfg!(target_os = "macos") {
            let agents = home.join("Library/LaunchAgents");
            std::fs::create_dir_all(&agents).unwrap();
            std::fs::write(
                agents.join("ai.aurelio.messageboard.node.plist"),
                "<?xml version=\"1.0\"?>\n<plist version=\"1.0\"><dict><key>Label</key><string>x</string>\
                 <key>ProgramArguments</key><array><string>/Users/x/.local/bin/mb-node</string><string>run</string>\
                 </array></dict></plist>\n",
            )
            .unwrap();
            let services = node_services(&home);
            assert_eq!(services.iter().map(|s| s.node).collect::<Vec<_>>(), ["rust"]);
            assert_eq!(services[0].runs.as_deref(), Some(Path::new("/Users/x/.local/bin/mb-node")));
            assert_eq!(services[0].restart[..3], ["launchctl", "kickstart", "-k"]);
        } else {
            let units = home.join(".config/systemd/user");
            std::fs::create_dir_all(&units).unwrap();
            std::fs::write(units.join("mb-agent.service"), "").unwrap();
            assert_eq!(node_services(&home)[0].restart, ["systemctl", "--user", "restart", "mb-agent"]);
            std::fs::write(
                units.join("pointman-rust-node.service"),
                "[Service]\nExecStart=%h/.local/bin/pointman-node run\n",
            )
            .unwrap();
            let services = node_services(&home);
            assert_eq!(services[1].runs, Some(home.join(".local/bin/pointman-node")));
        }
        std::fs::remove_dir_all(home).ok();
    }

    #[test]
    fn small_things_as_python_says_them() {
        let refused = anyhow::anyhow!("POST /v1/workspaces/ws_1/extensions/github/sign-in: 503 no GitHub App");
        assert_eq!(
            server_said(&refused, "POST", "/v1/workspaces/ws_1/extensions/github/sign-in"),
            "server: no GitHub App"
        );
        let away = anyhow::anyhow!("can't reach http://x: connection refused");
        assert_eq!(server_said(&away, "GET", "/v1/me"), "can't reach http://x: connection refused");
        assert_eq!(repr("a'b\"c\\"), "'a\\'b\"c\\\\'");
        assert_eq!(first7("ccccccccccc"), "ccccccc");
        assert_eq!(first7("?"), "?");
        assert_eq!(py(&json!(null)), "None");
        assert_eq!(py(&json!("job_1")), "job_1");
        assert!(
            is_range(">=0.4,<1")
                && is_range("== 0.3.0")
                && !is_range("")
                && !is_range(">=0.4.0.1")
                && !is_range("~0.3")
        );
        assert!(build().contains('-') && !build().contains("aarch64"));
    }
}
