//! `pointman add | upgrade | remove | list` and `pointman agent <name> add|remove <ext>` (MB-330, P1 of
//! docs/dev/rust-cli-switch.md): this machine's extensions, as cli.py's cmd_add, cmd_upgrade, cmd_remove,
//! cmd_list and cmd_agent_extensions do them, with the same arguments and the same lines.
//!
//! What they call in agent/extensions.py is here too: core's catalogue, the range each extension is kept
//! to (`resolve`, requirements.json), core's package fetched, its hash checked and unpacked beside the
//! versions already there (`from_core`), development copies, and the versions that didn't start here
//! (failed.json). `upgrade` with no names then updates the node itself (node_update.py), and `remove`
//! puts back a harness's MCP server the node had moved (mcp_move.put_back).
//!
//! A coding harness (claude, codex, gemini: kind `harness` in core's catalogue) is added, removed, listed and upgraded
//! by the same commands (James, thread 10399 [10869]): the node's own copy from the harness's maker (harnesses.rs),
//! never core's, with no allowlist to edit.
//!
//! Adding, removing and upgrading ask core as this machine's node, with nothing to approve and no list of
//! extensions on any machine (James, thread 649 [12177]). The files are the Python node's, as they were: in the
//! node's state folder `extensions/enabled.json`, `requirements.json`, `failed.json`, and `mcp-moved.json`.

use std::collections::BTreeMap;
use std::fmt::Display;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Context, Result};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use ureq::http::{HeaderMap, Method, Request};

use super::api::{self, Card, Core};
use super::mcp_servers::{self, text, word, Catalogue, McpShape};
use super::nodes::{self, NodesArg, Pick, Sent};
use super::setup::{RUST_LABEL, RUST_UNIT};
use super::typed;
use super::Board;
use crate::compat::fs::PermissionsExt;
use crate::config;
use crate::extensions::manifest::Manifest;
use crate::extensions::version;

// ------------------------------------------------------------------------------- the commands' arguments

#[derive(clap::Args)]
pub struct AddArgs {
    /// Its name, with versions as uv has them: rota, rota==0.3.0, 'rota>=0.4,<1', rota@latest; a harness agents run
    /// on (claude, codex, gemini), at its newest; or its repo (owner/pointman-rota); or a folder, for development;
    /// or, with --url or --command, an MCP server's name
    pub spec: String,
    #[command(flatten)]
    pub nodes: NodesArg,
    #[command(flatten)]
    pub mcp: McpShape,
    /// Add it even though it's from a community publisher Pointman hasn't checked, and its community dependencies with
    /// it, with nothing to approve. Only when a person asked for that extension (James, thread 21796 [21888])
    #[arg(long)]
    pub unverified: bool,
}

#[derive(clap::Args)]
pub struct UpgradeArgs {
    /// Which extensions [default: every one installed there, and the node]
    pub names: Vec<String>,
    #[command(flatten)]
    pub nodes: NodesArg,
    /// Leave agents' sessions as they are. Otherwise, once the node is upgraded, each one an earlier build of
    /// it started restarts when it's next idle, its conversation resumed with this build's settings
    #[arg(long)]
    pub keep_sessions: bool,
}

#[derive(clap::Args)]
pub struct RemoveArgs {
    /// An extension, an MCP server, or a harness `pointman add` installed (one you installed yourself stays)
    pub name: String,
    #[command(flatten)]
    pub nodes: NodesArg,
}

#[derive(clap::Args)]
pub struct ListArgs {
    /// Those nodes' extensions, as core last heard them (this one's in full) [default: the workspace's catalogue,
    /// with the nodes running each]
    #[command(flatten)]
    pub nodes: NodesArg,
}

// ------------------------------------------------------------------------------- what goes wrong

/// What went wrong, where it changes what's said.
#[derive(Debug)]
enum Fail {
    StartupUpgradeTimeout,
    Retryable(String),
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
            Fail::StartupUpgradeTimeout => f.write_str("startup extension upgrade timed out"),
            Fail::NotInCatalogue(m) | Fail::Unreachable(m) | Fail::Retryable(m) | Fail::Said(m) => f.write_str(m),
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
/// `extensions_dir`) and the node's state folder.
struct Here {
    board: Board,
    extensions_dir: PathBuf,
    state_dir: PathBuf,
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
            configured: toml_strings(table.get("extensions")),
        })
    }

    /// Whether `--nodes` names only this node (or nothing).
    fn only_here(&self, pick: &Pick) -> bool {
        pick.only_here(&self.board.name)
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

/// Core as this machine's node, in its workspace, asked for once and only when a command needs it: what adds,
/// removes and upgrades extensions, with nothing to approve (James, thread 649 [12181]).
struct Node<'a> {
    board: &'a Board,
    got: std::cell::OnceCell<(Core, String)>,
    /// `pointman add --unverified`: a community publisher's extension, and an install's community dependencies,
    /// are added with `allow_unverified` (EXT-88). Without it they stop at the marketplace's warning.
    unverified: bool,
}

impl<'a> Node<'a> {
    fn new(board: &'a Board) -> Node<'a> {
        Node { board, got: std::cell::OnceCell::new(), unverified: false }
    }

    fn unverified(mut self, yes: bool) -> Self {
        self.unverified = yes;
        self
    }

    fn get(&self) -> Result<(&Core, &str)> {
        if self.got.get().is_none() {
            let _ = self.got.set((self.board.core(None)?, self.board.workspace()?));
        }
        let (core, ws) = self.got.get().expect("set above");
        Ok((core, ws.as_str()))
    }

    /// A typed call as this node, in its workspace; what core refused is said as RemoteAdmin's SystemExit says it
    /// (`server: …`).
    fn call(&self, method: &str, mut req: Value) -> Result<Value> {
        let (core, ws) = self.get()?;
        req["workspace"] = json!({"id": ws});
        typed::call(core, method, req).map_err(|e| said(format!("{e:#}")))
    }

    /// The workspace's catalogue.
    fn extensions(&self) -> Result<Catalogue> {
        let (core, ws) = self.get()?;
        mcp_servers::catalogue(core, ws)
    }

    /// CreateExtension: a repo's release into the workspace's catalogue. One the marketplace lists as a community
    /// publisher's is core's 409 `unverified_publisher`: that's said as a warning, then it's added with
    /// `allow_unverified` when `--unverified` was given ([`add_unverified`]), and refused saying so when it wasn't.
    fn install_extension(&self, repo: &str, tag: Option<&str>) -> Result<Value> {
        let (core, ws) = self.get()?;
        let mut req = json!({"workspace": {"id": ws}, "repo": repo});
        if let Some(t) = tag {
            req["tag"] = json!(t);
        }
        let (status, got) =
            typed::send(core, "ExtensionService.CreateExtension", req.clone()).map_err(|e| said(format!("{e:#}")))?;
        match status {
            409 if got["code"] == "unverified_publisher" && self.unverified => add_unverified(core, &got, req),
            409 if got["code"] == "unverified_publisher" => Err(said(format!(
                "{}\nNot added: pointman add {repo} --unverified adds it, once a person has asked for that extension",
                unverified_warning(s(&got["publisher"]), s(&got["repo"]))
            ))),
            400.. => Err(said(format!("server: {}", s(&got["message"])))),
            _ => Ok(got),
        }
    }

    /// Each job sent, followed until its node says how it went (a line each, or with `done` each node that took
    /// it, for one line after): how many didn't go well. A look at the workspace's open jobs each round, and each
    /// job that's left them asked after once (thread 10562 [11221]).
    fn follow(&self, sent: Vec<Sent>, done: Option<&mut Vec<String>>) -> Result<usize> {
        if sent.is_empty() {
            return Ok(0);
        }
        let mut open: Option<(Instant, Vec<Value>)> = None;
        let mut get = |job: &str| -> Result<Value> {
            if open.as_ref().is_none_or(|(at, _)| at.elapsed() >= FOLLOW_TICK / 2) {
                let page = self.call("JobService.ListJobs", json!({"open": true, "page": {"limit": 200}}))?;
                open = Some((Instant::now(), items(&page["jobs"]).to_vec()));
            }
            if let Some(j) = open.as_ref().and_then(|(_, o)| o.iter().find(|j| text(&j["id"]) == job)) {
                return Ok(j.clone());
            }
            Ok(self.call("JobService.GetJob", json!({"job": {"id": job}}))?["job"].take())
        };
        let mut out = std::io::stdout();
        nodes::follow(sent, &mut get, FOLLOW_WAIT, FOLLOW_TICK, &mut std::thread::sleep, &mut out, done)
    }

    /// A fresh report from `machine`'s node: a `health.check` job (CheckHealth), waited for until it's done, since a
    /// report from before core's last deploy says the node is up to date when it isn't (ttystay, thread 9175
    /// [13210]). Why there's none, when there isn't.
    fn check(&self, machine: &str) -> std::result::Result<(), String> {
        let asked = json!({"machine": {"name": machine}});
        let jobs = self.call("HealthService.CheckHealth", asked).map_err(|e| format!("{e:#}"))?;
        let job = items(&jobs["jobs"]).iter().find(|j| text(&j["machine"]) == machine).map(|j| text(&j["job"]));
        let job = json!({"job": {"id": job.ok_or("core sent it no check")?}});
        let until = Instant::now() + CHECK_WAIT;
        loop {
            let j = self.call("JobService.GetJob", job.clone()).map_err(|e| format!("{e:#}"))?["job"].take();
            match j["state"].as_str().unwrap_or_default() {
                "STATE_DONE" => return Ok(()),
                "STATE_FAILED" | "STATE_CANCELLED" => {
                    return Err(format!("its check {}: {}", word(&j["state"], "STATE_"), s(&j["message"])))
                }
                _ if Instant::now() >= until => {
                    return Err(format!("it didn't check again within {} s", CHECK_WAIT.as_secs()))
                }
                _ => std::thread::sleep(CHECK_TICK),
            }
        }
    }

    /// InstallExtension (thread 10562 [10804]): core's job for each node `nodes` names (none: every node), as
    /// (node, job).
    fn install(&self, ext: &str, nodes: &[String], want: Option<&str>) -> Result<Vec<(String, String)>> {
        Ok(jobs_of(&self.install_answer(ext, nodes, want)?))
    }

    /// [`Node::install`], core's answer whole: its `needs` too (AP4, MB-402), what the extension depends on.
    /// With `--unverified`, a community publisher's dependency is added with it (EXT-88): the lines after say which,
    /// with the marketplace's warning.
    fn install_answer(&self, ext: &str, nodes: &[String], want: Option<&str>) -> Result<Value> {
        let mut req = on_nodes(ext, nodes);
        if self.unverified {
            req["allowUnverified"] = json!(true);
        }
        if let Some(w) = want {
            req["want"] = json!(w);
        }
        self.call("ExtensionService.InstallExtension", req)
    }

    /// ApproveExtension: a profile's version that waits for an OK (AP6, MB-404), approved as this node, so
    /// `pointman upgrade` moves to it with nothing to approve (James, thread 21796 [21894], EXT-88).
    fn approve(&self, ext: &str, version: &str) -> Result<Value> {
        self.call("ExtensionService.ApproveExtension", json!({"extension": {"id": ext}, "version": version}))
    }

    /// UninstallExtension: as [`Node::install`].
    fn uninstall(&self, ext: &str, nodes: &[String]) -> Result<Vec<(String, String)>> {
        Ok(jobs_of(&self.call("ExtensionService.UninstallExtension", on_nodes(ext, nodes))?))
    }

    /// Core's jobs as `Sent`s to follow, leaving out this node's (done here already).
    fn sent(&self, jobs: Vec<(String, String)>, here: &str, doing: &str) -> Vec<Sent> {
        jobs.into_iter()
            .filter(|(m, _)| m != here)
            .map(|(node, job)| Sent { node, doing: doing.to_string(), job })
            .collect()
    }
}

/// Core as you, for what only you may do (sign-ins): the command's card, approved on your device, and the
/// workspace. `what` is said if it couldn't be: "`pointman sign-in` acts as you, and …".
fn as_you(board: &Board, card: Card, what: &str) -> Result<(Core, String)> {
    let core = board
        .as_person(card)
        .map_err(|e| said(e.to_string().replacen("this acts as you", &format!("{what} acts as you"), 1)))?;
    let ws = api::workspace(&core)?;
    Ok((core, ws))
}

/// A request for one extension on the nodes `nodes` names (none: every node, ones that join later too).
fn on_nodes(ext: &str, nodes: &[String]) -> Value {
    let mut req = json!({"extension": {"id": ext}});
    if !nodes.is_empty() {
        req["nodes"] = nodes.iter().map(|n| json!({"name": n})).collect();
    }
    req
}

/// A community publisher's extension, with `--unverified` (docs/dev/marketplace.md, "Installing from it"): the
/// marketplace's warning, then added with `allow_unverified` and this node's token, with no card. Agents add official
/// and verified extensions on their own, and others when a person asked (James, thread 21796 [21888], EXT-88).
/// Core's audit says which node did.
fn add_unverified(core: &Core, refused: &Value, mut req: Value) -> Result<Value> {
    let (publisher, repo) = (s(&refused["publisher"]), s(&refused["repo"]));
    eprintln!("{}", unverified_warning(publisher, repo));
    req["allowUnverified"] = json!(true);
    typed::call(core, "ExtensionService.CreateExtension", req).map_err(|e| said(format!("{e:#}")))
}

/// What's said before a community publisher's extension is added: the marketplace's own warning.
fn unverified_warning(publisher: &str, repo: &str) -> String {
    format!(
        "{repo} is from {publisher}, an unverified publisher: Pointman hasn't checked who they are or reviewed \
         their extensions. It runs on your machines with what its extension.toml asks for. Add it only if you trust \
         {publisher}."
    )
}

/// How long jobs are followed, and how often.
const FOLLOW_WAIT: Duration = Duration::from_secs(60);
const FOLLOW_TICK: Duration = Duration::from_secs(2);
/// How long `upgrade --nodes` waits for a node to check its health again, and how often it looks.
const CHECK_WAIT: Duration = Duration::from_secs(30);
const CHECK_TICK: Duration = Duration::from_secs(1);

/// When a node reported, as a line says it: `2026-10-18 07:40` from core's ISO time.
fn reported(at: &Value) -> String {
    let at = s(at);
    match at.get(..16) {
        Some(minute) => minute.replace('T', " "),
        None if at.is_empty() => "?".into(),
        None => at.to_string(),
    }
}

/// Core's answer to an install or uninstall (its `jobs`, or a dependency's): (node, job) each.
fn jobs_of(answer: &Value) -> Vec<(String, String)> {
    items(&answer["jobs"]).iter().map(|j| (text(&j["machine"]).to_string(), text(&j["job"]).to_string())).collect()
}

/// The workspace's nodes (ListNodes, with this node's token), to pick `--nodes` from.
fn workspace_nodes(here: &Here) -> Result<Vec<Value>> {
    let core = here.board.core(None)?;
    let ws = here.board.workspace()?;
    typed::every(&core, "NodeService.ListNodes", json!({"workspace": {"id": ws}}), "nodes")
}

/// Where a change reaches, from `--nodes` (thread 10562 [10776]): this machine's node, done here, and the nodes core
/// is asked to send jobs to, none named for every node. A node named that's offline or that core doesn't know says
/// so on its own line and counts against the command; with `all`, one that's offline gets nothing now and doesn't.
struct Reach {
    here: bool,
    send: Option<Vec<String>>,
    bad: usize,
}

fn reach(here: &Here, pick: &Pick) -> Result<Reach> {
    let (mut r, mut others) = (Reach { here: false, send: None, bad: 0 }, Vec::new());
    for n in nodes::targets(pick, &here.board.name, &workspace_nodes(here)?) {
        if let Some(line) = n.unreachable() {
            println!("{line}");
            if !matches!(pick, Pick::All) {
                r.bad += 1;
            }
        } else if n.here {
            r.here = true;
        } else {
            others.push(n.name);
        }
    }
    r.send = match pick {
        Pick::All => Some(vec![]),
        _ if others.is_empty() => None,
        _ => Some(others),
    };
    Ok(r)
}

// ------------------------------------------------------------------------------- core's bytes

/// Core with this machine's token, for its answers as they come: a status to tell apart, headers that say
/// what a package is, bytes (a package, the node's builds), which api::Core's JSON calls don't give.
struct Raw {
    server: String,
    token: String,
    agent: ureq::Agent,
    deadline: Option<Instant>,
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

    /// Its JSON read as `method`'s typed answer.
    fn typed(&self, method: &str) -> Result<Value> {
        typed::answer(typed::door_of(method)?, &self.json())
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
        Ok(Raw { server, token: token.to_string(), agent: config.build().new_agent(), deadline: None })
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
        let timeout = self.deadline.map_or(timeout, |end| timeout.min(end.saturating_duration_since(Instant::now())));
        if timeout.is_zero() {
            return Err(Fail::StartupUpgradeTimeout.into());
        }
        let req = self.agent.configure_request(req).timeout_global(Some(timeout)).build();
        let unreachable = |e: ureq::Error| {
            if self.deadline.is_some() && matches!(e, ureq::Error::Timeout(_)) {
                Fail::StartupUpgradeTimeout
            } else {
                Fail::Unreachable(format!("can't reach {}: {e}", self.server))
            }
        };
        let mut r = self.agent.run(req).map_err(unreachable)?;
        let bytes =
            if body { r.body_mut().with_config().limit(1 << 30).read_to_vec().map_err(unreachable)? } else { vec![] };
        Ok(Answer { status: r.status().as_u16(), headers: r.headers().clone(), body: bytes })
    }

    /// A typed list call within `timeout`, `req` its path's fields: each page's `list`, every page, or core's answer
    /// to the one it didn't give (a 404: not in the catalogue).
    fn every(
        &self,
        method: &str,
        req: &Value,
        list: &str,
        timeout: Duration,
    ) -> Result<std::result::Result<Vec<Value>, Answer>> {
        let (path, _) = typed::route(typed::door_of(method)?, req, &[])?;
        let (mut out, mut after) = (vec![], None::<String>);
        loop {
            let query = api::query(&after.iter().map(|a| ("after", a.as_str())).collect::<Vec<_>>());
            let r = self.get(&format!("{path}{query}"), timeout, true)?;
            if r.status != 200 {
                return Ok(Err(r));
            }
            let page = r.typed(method)?;
            out.extend(items(&page[list]).iter().cloned());
            match page["page"]["next"].as_str() {
                Some(next) if after.as_deref() == Some(next) => bail!("{method}: core gave page {next} twice"),
                Some(next) => after = Some(next.to_string()),
                None => return Ok(Ok(out)),
            }
        }
    }
}

/// Core's newest version of every extension this node may install (ListPackages), with its name (cli.py's
/// `_catalogue`): {id: (name, version)}.
fn catalogue(raw: &Raw) -> Result<BTreeMap<String, (String, String)>> {
    let packages = match raw.every("PackageService.ListPackages", &json!({}), "packages", Duration::from_secs(60))? {
        Ok(p) => p,
        Err(r) => {
            let why = api::error_message(&r.text(300));
            return Err(Fail::Unreachable(format!("{} for core's packages: {why}", r.status)).into());
        }
    };
    Ok(packages
        .iter()
        .filter_map(|e| {
            let id = Some(text(&e["id"])).filter(|s| !s.is_empty())?.to_string();
            let version = e["version"].as_str().filter(|v| !v.is_empty())?.to_string();
            let name = e["name"].as_str().filter(|n| !n.is_empty()).unwrap_or(&id).to_string();
            Some((id, (name, version)))
        })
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

/// The extensions this node runs: every one installed, and agent.toml's, less those turned off.
fn wanted(here: &Here) -> Vec<String> {
    crate::extensions::turned_on(&here.extensions_dir, &here.state_dir.join("extensions"), &here.configured)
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
    crate::compat::set_mode(&tmp, mode)?;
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
#[cfg(unix)]
fn executable(p: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let Ok(c) = std::ffi::CString::new(p.as_os_str().as_bytes()) else { return false };
    // SAFETY: a NUL-terminated path; access only reads it
    p.is_file() && unsafe { libc::access(c.as_ptr(), libc::X_OK) } == 0
}

/// Windows: a file with an extension PATHEXT runs.
#[cfg(windows)]
fn executable(p: &Path) -> bool {
    let exts = std::env::var("PATHEXT").unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".into());
    let Some(ext) = p.extension().and_then(|e| e.to_str()) else { return false };
    p.is_file() && exts.split(';').any(|e| e.trim_start_matches('.').eq_ignore_ascii_case(ext))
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

/// Which build of a compiled extension runs here, as core names them: macos-arm64, linux-x86_64, … (extensions.py's
/// BUILD). A manifest's `platforms` names machines the same way, so it's node health's `platform` too (AP4, MB-402).
pub(crate) fn build() -> String {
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
    let versions = match package_versions(raw, id)? {
        Ok(v) => v,
        Err(r) if r.status == 404 => return Err(Fail::NotInCatalogue(format!("{id} isn't in core's catalogue")).into()),
        Err(r) => {
            let why = format!("core didn't say {id}'s versions: {} {}", r.status, r.text(200));
            return Err(if raw.deadline.is_some() && (500..600).contains(&r.status) {
                Fail::Retryable(why).into()
            } else {
                anyhow::anyhow!(why)
            });
        }
    };
    let approved = versions.iter().filter(|v| v["state"] == "STATE_APPROVED").map(|v| s(&v["version"]));
    let have: Vec<String> = approved.filter(|v| version::valid(v)).map(str::to_string).collect();
    if let Some(v) = have.iter().find(|v| in_range(v, want)) {
        return Ok(Some(v.clone()));
    }
    // only a version an owner hasn't allowed yet is in it (AP6, MB-404): said as it is, and never asked for again
    if let Some(h) = held(&versions, Some(want), None) {
        return Err(said(h.line(id)));
    }
    bail!("core has no {id} {want}: it has {}", if have.is_empty() { "none".into() } else { have.join(", ") })
}

/// A package's versions (ListPackageVersions), newest first: approved ones, and newer ones that wait for an owner's
/// OK; or core's answer when it gave none (a 404: not in the catalogue).
fn package_versions(raw: &Raw, id: &str) -> Result<std::result::Result<Vec<Value>, Answer>> {
    let req = json!({"package": {"id": id}});
    raw.every("PackageService.ListPackageVersions", &req, "versions", Duration::from_secs(30))
}

/// A newer version of a profile that core holds until an owner allows it, because it asks for more than the one
/// approved (AP6, MB-404; thread 7431 [13456]): a package's version that's `STATE_PENDING`, beside the approved
/// ones, which are all that's installed or upgraded to meanwhile.
#[derive(Debug, PartialEq)]
struct Held {
    version: String,
    /// What it asks for that the approved one doesn't: each dependency, rule and capability added, in words.
    asks: Vec<String>,
}

impl Held {
    /// How `pointman list` says it, under the profile's row.
    fn said(&self) -> String {
        let asks = if self.asks.is_empty() { String::new() } else { format!(": it asks for {}", self.asks.join(", ")) };
        format!("{} waits for approval{asks}", self.version)
    }

    /// How `pointman add` says it when only this version is in the range asked for.
    fn line(&self, id: &str) -> String {
        format!("{id} {}", self.said())
    }

    /// How `pointman upgrade` says it approved it (EXT-88).
    fn approved(&self) -> String {
        let asks = if self.asks.is_empty() { String::new() } else { format!(": it asks for {}", self.asks.join(", ")) };
        format!("approved {}{asks}", self.version)
    }
}

/// The newest held version among a package's `versions` within `want` (none, or "": any) and newer than `past`, if
/// any.
fn held(versions: &[Value], want: Option<&str>, past: Option<&str>) -> Option<Held> {
    let fits = |v: &str| {
        version::valid(v)
            && want.is_none_or(|w| w.is_empty() || in_range(v, w))
            && past.is_none_or(|p| version::cmp(v, p).is_gt())
    };
    let p = versions
        .iter()
        .filter(|p| p["state"] == "STATE_PENDING" && fits(s(&p["version"])))
        .max_by(|a, b| version::cmp(s(&a["version"]), s(&b["version"])))?;
    let added = &p["added"];
    let mut asks = vec![];
    for (key, what) in [("dependencies", "dependency"), ("rules", "rule"), ("capabilities", "capability")] {
        asks.extend(strings(added.get(key)).into_iter().map(|x| format!("{x} ({what})")));
    }
    if p["personaChanged"] == true {
        asks.push("changes to its persona or skills".into());
    }
    Some(Held { version: s(&p["version"]).to_string(), asks })
}

/// The newest held version of `id` within `want` and newer than `past` (AP6, MB-404), from core.
fn held_now(raw: &Raw, id: &str, want: Option<&str>, past: &str) -> Result<Option<Held>> {
    match package_versions(raw, id)? {
        Ok(versions) => Ok(held(&versions, want, Some(past))),
        Err(r) if r.status == 404 => Ok(None),
        Err(r) => bail!("core didn't say {id}'s versions: {} {}", r.status, r.text(200)),
    }
}

/// Whether the copy of `id` the node runs from `root` is an agent profile: only a profile's upgrades wait for an OK.
fn is_profile(root: &Path) -> bool {
    Manifest::load(root).is_ok_and(|m| m.agent.is_some())
}

/// Recover refused harnesses before hello. Ordinary extensions and transient harness failures
/// are handed to the running node with any failure reason already known.
pub(crate) fn upgrade_refused_extensions(
    server: &str, token: &str, dir: &Path, state: &Path,
) -> Vec<(String, String, Option<String>)> {
    let ext_state = state.join("extensions");
    let mut pending = Vec::new();
    for id in crate::extensions::turned_on(dir, &ext_state, &[]) {
        let Some((version, harness)) = crate::extensions::refused_release(dir, &ext_state, &id).flatten() else {
            continue;
        };
        if !harness {
            pending.push((id, version, None));
            continue;
        }
        if let Err(e) = upgrade_refused_extension(server, token, dir, state, &id, &version) {
            tracing::warn!("{id}: couldn't upgrade its refused manifest: {e:#}");
            if retryable_upgrade(&e) {
                pending.push((id, version, Some(e.to_string())));
            }
        }
    }
    crate::harnessmanifest::forget();
    pending
}

pub(crate) fn retryable_upgrade(e: &anyhow::Error) -> bool {
    is(e, |f| matches!(f, Fail::StartupUpgradeTimeout | Fail::Unreachable(_) | Fail::Retryable(_)))
}

/// Retry only while the timed-out release is still the enabled candidate. An error keeps the retry pending.
pub(crate) fn retry_refused_extension(
    server: &str, token: &str, dir: &Path, state: &Path, id: &str, previous: &str,
) -> Result<()> {
    if still_refused(dir, state, id, previous)? {
        upgrade_refused_extension(server, token, dir, state, id, previous)?;
    }
    Ok(())
}

fn still_refused(dir: &Path, state: &Path, id: &str, version: &str) -> Result<bool> {
    let ext_state = state.join("extensions");
    if !crate::extensions::turned_on(dir, &ext_state, &[]).iter().any(|name| name == id) {
        return Ok(false);
    }
    let refused = crate::extensions::refused_release(dir, &ext_state, id)
        .ok_or_else(|| Fail::Retryable(format!("{id}'s installed manifests could not be read yet")))?;
    Ok(refused.is_some_and(|(v, _)| v == version))
}

fn upgrade_refused_extension(server: &str, token: &str, dir: &Path, state: &Path, id: &str, previous: &str) -> Result<()> {
    let mut raw = Raw::new(server, token)?;
    // One budget for version lookup, every page, and the download, with a fresh budget for each extension.
    raw.deadline = Some(Instant::now() + Duration::from_secs(30));
    let wanted = requirements(state);
    let pick = resolve(&raw, id, wanted.get(id).map(String::as_str))?;
    let (got, _) = from_core_checked(&raw, id, dir, state, pick.as_deref(), |_, version| {
        if !version::cmp(version, previous).is_gt() {
            bail!("core has no newer release");
        }
        if !still_refused(dir, state, id, previous)? {
            bail!("{id}'s selected release changed during recovery");
        }
        Ok(())
    })?;
    crate::harnessmanifest::forget();
    crate::harnesses::changed();
    tracing::info!("{id}: upgraded extension {previous} → {}", got.version());
    Ok(())
}

/// The one way an extension is installed or upgraded on a node (MB-230; extensions.py's `from_core`): core's
/// package (its newest, or `version`), fetched with the node's token, its hash checked, and unpacked into
/// `<extensions_dir>/<id>/<version>` beside any version already there, which goes on running until the node
/// has started this one. Nothing is turned on here. A version that didn't start here before is
/// tried again: installing it is asking for that.
fn from_core(
    raw: &Raw,
    id: &str,
    extensions_dir: &Path,
    state_dir: &Path,
    version: Option<&str>,
) -> Result<(Manifest, PathBuf)> {
    from_core_checked(raw, id, extensions_dir, state_dir, version, |_, _| Ok(()))
}

fn from_core_checked(
    raw: &Raw,
    id: &str,
    extensions_dir: &Path,
    state_dir: &Path,
    version: Option<&str>,
    check: impl FnOnce(&Path, &str) -> Result<()>,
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
        let why = format!("core didn't give the package: {} {}", r.status, r.text(200));
        return Err(if raw.deadline.is_some() && (500..600).contains(&r.status) {
            Fail::Retryable(why).into()
        } else {
            anyhow::anyhow!(why)
        });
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
    // Recovery can run alongside an explicit install. Stage each download separately and serialize publication.
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT_STAGE: AtomicU64 = AtomicU64::new(0);
    static PUBLISH: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let base = extensions_dir.join(id);
    let dest = base.join(&got_version);
    let stage = NEXT_STAGE.fetch_add(1, Ordering::Relaxed);
    let tmp = base.join(format!(".{got_version}.{}.{stage}.partial", std::process::id()));
    std::fs::create_dir_all(&base).with_context(|| format!("making {}", base.display()))?;
    std::fs::create_dir(&tmp).with_context(|| format!("making {}", tmp.display()))?;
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
        let _publish = PUBLISH.lock().unwrap();
        check(&tmp, &got_version)?;
        let _ = std::fs::remove_dir_all(&dest);
        std::fs::rename(&tmp, &dest).with_context(|| format!("moving it to {}", dest.display()))?;
        clear_failed(state_dir, id, &got_version)?;
        Ok(got)
    })();
    let got = checked.inspect_err(|_| {
        let _ = std::fs::remove_dir_all(&tmp);
    })?;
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
                crate::compat::set_mode(&path, (mode & 0o755) | 0o600)?;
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
/// machine (thread 2484 [2512]). Its manifest is read, the folder copied to `<extensions_dir>/<id>/<version>`,
/// and it's turned on. Nothing is fetched.
fn add_local(here: &Here, folder: &Path) -> Result<(Manifest, PathBuf)> {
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
    turn(&here.state_dir, &id, true)?;
    Ok((got, dest))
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

/// `pointman add`'s line once it's done (James, thread 649 [12177]): the nodes that took it, people-first.
fn added_line(name: &str, version: &str, nodes: &[String]) -> String {
    format!("{name} {version} added on {}", and(nodes))
}

/// What this machine says of the copy just added here, after that line: a development copy that's used instead,
/// and its settings' file (written, every key commented out at its default: MB-383).
fn notes_here(got: &Manifest, dest: &Path) -> Result<Vec<String>> {
    let mut lines = vec![];
    let base = dest.parent().unwrap_or(dest);
    if base.join("extension.toml").exists() {
        lines.push(format!("a development copy at {} is used instead", base.display()));
    }
    if got.runs_here() && !crate::extensions::settings::properties(got).is_empty() {
        let root = crate::extensions::settings::default_root();
        let file = crate::extensions::settings::ensure(&root, got).map_err(anyhow::Error::msg)?;
        lines.push(format!("its settings: {}", crate::extensions::settings::tilde(&file)));
    }
    Ok(lines)
}

/// The manifest this machine's node runs `id` from (a development copy, else the newest version it may
/// run): `pointman config`'s node.extensions.<id> keys (MB-383).
pub(crate) fn installed_manifest(id: &str) -> Result<Manifest> {
    let (dir, state) = (config::extensions_dir(None), crate::extensions::default_state_dir());
    if !crate::behaviors::valid_id(id) {
        bail!("{id:?} isn't an extension's id");
    }
    Manifest::load(&find(&dir, id, &outside(&dir, &state, id))?)
}

/// The extensions installed on this machine that run here, by id.
pub(crate) fn installed_ids() -> Vec<String> {
    let mut ids: Vec<String> = std::fs::read_dir(config::extensions_dir(None))
        .map(|d| d.filter_map(Result::ok).filter_map(|e| e.file_name().into_string().ok()).collect())
        .unwrap_or_default();
    ids.retain(|id| installed_manifest(id).is_ok_and(|m| m.runs_here()));
    ids.sort();
    ids
}

/// When what was just installed takes effect, by its kind (as the apps' install says it). The node starts
/// every kind with a process the same way, Resolve's and MCP servers too (there's no built-in bridge since
/// the Python node went, MB-283).
pub(crate) fn when_it_runs(got: &Manifest, upgrade: bool) -> &'static str {
    if got.configuration() {
        "its page is in Settings now"
    } else if got.guidance_only() {
        "every agent on this node gets it from its next wake"
    } else if got.agent.is_some() {
        "agents spawned from it here get its persona: /spawn <name> --profile <profile> in a channel"
    } else if upgrade {
        "the node starts it within 10 s, and stops the old version once it's running"
    } else {
        "the node starts it within 10 s (`pointman nodes list` says when it's running)"
    }
}

/// What an extension needs from you (MB-154): filled in in the apps, where it's sealed for your machines.
fn needs_you(got: &Manifest) {
    for c in got.credentials.iter().filter(|c| c.needed > 0) {
        let help = if c.help.is_empty() { String::new() } else { format!(" {}", c.help) };
        println!(
            "It needs a {}: in the apps, /{} add in any channel (or the alert on Machines).{help}",
            c.title,
            got.id()
        );
    }
}

// ------------------------------------------------------------------------------- the apps' install, on the node

/// The apps' install (`extension.install`, MB-351) as the running node does it, up to starting it: the newest
/// within `want` (None: the range it kept to before; "": any), core's package fetched with the node's token,
/// checked and unpacked as `pointman add` does, the range kept from then on, and turned on (extensions.py's
/// `install`). Blocking: the node runs it off its runtime.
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
/// yet: its pointman-<name> repo comes in through the GitHub App first. One that runs on nodes is installed on
/// this one, or on each `--nodes` names (`all`: every one; a job each), and one line says where it went; a node
/// that didn't take it says why on its own. It's this machine's node that asks core, so there's nothing to
/// approve, and no machine has a list of extensions to edit (James, thread 649 [12177]). One that runs in core
/// (GitHub) has no node: its sign-in starts, and `--nodes` is ignored. Versions are uv's
/// ([3342]): `rota==0.3.0`, `rota>=0.4,<1`, `rota@latest`; the node keeps to the range from then on. For
/// development, a folder you have is copied in as it is.
pub fn add(a: AddArgs) -> Result<()> {
    let here = Here::load()?;
    let said = |e: anyhow::Error| match e.downcast_ref::<Fail>() {
        Some(Fail::Said(m)) => m.clone(),
        Some(Fail::Unreachable(m)) => format!("pointman add: couldn't reach core: {m}"),
        _ => format!("pointman add: {e:#}"),
    };
    let asked = nodes::pick(&a.nodes.nodes).unwrap_or_else(|e| exit(format!("pointman add: {e}")));
    if a.mcp.given() {
        // an MCP server, an extension of kind `mcp` (thread 10562 [10785]): no --nodes keeps where it is
        let nodes = match asked {
            Pick::Here => None,
            Pick::All => Some(vec![]),
            Pick::Named(n) => Some(n),
        };
        mcp_servers::precheck(&a.mcp).unwrap_or_else(|e| exit(format!("pointman add: {e:#}")));
        return mcp_servers::add(&here.board, &a.spec, &a.mcp, nodes).or_else(|e| exit(said(e)));
    }
    // no --nodes: every node (James, thread 10562 [10776]), but a folder of yours goes on this one
    let pick = match asked {
        Pick::Here if config::expand(Path::new(&a.spec)).is_dir() => Pick::Here,
        Pick::Here => Pick::All,
        p => p,
    };
    match add_here(&here, &a.spec, &pick, a.unverified) {
        Ok(false) => {
            let name = a.spec.split(['=', '@', '<', '>', '!', '~']).next().unwrap_or(&a.spec);
            if crate::harnessspec::named(name).is_some_and(|h| h.sign_in().args.is_some()) {
                println!("To sign it in on a machine: pointman {name} add there, or /{name} add in the app");
            }
            Ok(())
        }
        Ok(true) => std::process::exit(1),
        Err(e) => exit(said(e)),
    }
}

/// True when a node named didn't take it (each has said why, on its own line).
fn add_here(here: &Here, spec: &str, pick: &Pick, unverified: bool) -> Result<bool> {
    let folder = config::expand(Path::new(spec));
    if folder.is_dir() {
        if !here.only_here(pick) {
            return Err(said("pointman add: a folder is added on this machine only: run it on that one"));
        }
        let (got, dest) = add_local(here, &folder)?;
        println!("{}", added_line(&got.extension.name, got.version(), &[here.board.name.clone()]));
        for line in notes_here(&got, &dest)? {
            println!("{line}");
        }
        needs_you(&got);
        return Ok(false);
    }
    let node = Node::new(&here.board).unverified(unverified);
    let (name, want) = match github(spec) {
        Some((o, r)) => (text(&node.install_extension(&format!("{o}/{r}"), None)?["extension"]["id"]).to_string(), None),
        None => parse_spec(spec)?,
    };
    // a harness an extension adds takes the extension's way below: core's package, then its program (AGC-86)
    if crate::harnesses::built_in(&name) {
        return add_harness(here, &node, &name, want.as_deref(), pick);
    }
    // one version asked for: its release, if core hasn't kept it yet (core keeps what it's given)
    let exact = want.as_deref().filter(|w| w.starts_with("==") && !w.contains(',')).map(|w| format!("v{}", &w[2..]));
    let raw = here.raw()?;
    let mut listed = catalogue(&raw)?;
    if !listed.contains_key(&name) {
        let known = node.extensions()?;
        let entry = known.get(&name);
        if let Some(e) = entry.filter(|e| e["runsIn"] == "RUNS_IN_CORE") {
            sign_in_in_core(&here.board, e)?;
            return Ok(false);
        }
        if entry.is_none() {
            node.install_extension(&name, exact.as_deref())?;
            listed = catalogue(&raw)?;
        }
    }
    // this one here, the others by core's jobs, each followed to how it went (James, thread 6914 [9855]; thread
    // 10562 [10804])
    let r = if here.only_here(pick) { Reach { here: true, send: None, bad: 0 } } else { reach(here, pick)? };
    let (mut bad, mut took, mut local, mut needs) = (r.bad, vec![], None, vec![]);
    if r.here {
        match add_on_this_node(here, &raw, &node, &name, want.clone(), exact.as_deref()) {
            Ok(got) => {
                took.push(here.board.name.clone());
                if crate::harnessmanifest::is_harness(&got.1) {
                    crate::harnessmanifest::forget();
                    // a harness that isn't built in (AGC-76): its manifest is in, so it's known now; its program next
                    let search = crate::harnesses::Search::here(None);
                    match crate::harnesses::install(&search, &name, &here.board.name) {
                        Ok(line) => println!("{line}\n{HARNESS_HEARD}"),
                        Err(e) => {
                            println!("{}: {e}", here.board.name);
                            bad += 1;
                        }
                    }
                }
                local = Some(got);
            }
            Err(e) if here.only_here(pick) => return Err(e),
            Err(e) => {
                println!("{}: {e:#}", here.board.name);
                bad += 1;
            }
        }
    }
    if let Some(nodes) = &r.send {
        let w = want.as_deref().filter(|w| !w.is_empty()).map(|w| format!(" {w}")).unwrap_or_default();
        match node.install_answer(&name, nodes, want.as_deref()) {
            Ok(answer) => {
                let sent = node.sent(jobs_of(&answer), &here.board.name, &format!("adding {name}{w}"));
                bad += node.follow(sent, Some(&mut took))?;
                needs = items(&answer["needs"]).to_vec();
            }
            Err(e) => {
                println!("{e}");
                bad += 1;
            }
        }
    } else if let Some((got, _)) = local.as_ref().filter(|(got, _)| !got.dependencies.is_empty()) {
        // on this node alone, and it's here now: core says what its dependencies need here, and sees to the required
        // ones (AP4, MB-402). Its needs are its dependencies', so one with none isn't asked about.
        match node.install_answer(got.id(), std::slice::from_ref(&here.board.name), want.as_deref()) {
            Ok(answer) => needs = items(&answer["needs"]).to_vec(),
            Err(e) => {
                println!("{e}");
                bad += 1;
            }
        }
    }
    if !took.is_empty() {
        // this node's copy says what it is; else core's newest within the range, as the others fetch it
        let (title, version) = match &local {
            Some((got, _)) => (got.extension.name.clone(), got.version().to_string()),
            None => {
                let (title, newest) = listed.get(&name).cloned().unwrap_or_else(|| (name.clone(), "?".into()));
                (title, resolve(&raw, &name, want.as_deref()).ok().flatten().unwrap_or(newest))
            }
        };
        println!("{}", added_line(&title, &version, &took));
    }
    if let Some((got, dest)) = &local {
        for line in notes_here(got, dest)? {
            println!("{line}");
        }
    }
    if let Some((got, _)) = &local {
        if let Some(w) = want.as_deref().filter(|w| !w.is_empty()) {
            println!("Kept to {name}{w}: pointman upgrade moves it within that, pointman add {name}@latest lets it go");
        }
        needs_you(got);
    }
    if !needs.is_empty() {
        let title = local.as_ref().map(|(got, _)| got.extension.name.clone()).filter(|t| !t.is_empty());
        let title = title.or_else(|| listed.get(&name).map(|(t, _)| t.clone())).unwrap_or_else(|| name.clone());
        bad += dependencies(&node, &title, &needs)?;
    }
    Ok(bad > 0)
}

/// What `title` depends on, as core's answer to its install says (AP4, MB-402; thread 7431 [13370], [13381]): each
/// need is one dependency in one state, on the `machines` it's in that state on. Lines for what that call added and
/// installed too (its `jobs` followed to the nodes that took it; a community publisher's with the marketplace's
/// warning), what's optional and not installed, and what needs a person: a service that isn't signed in. How many of
/// its jobs didn't go well.
fn dependencies(node: &Node, title: &str, needs: &[Value]) -> Result<usize> {
    let mut bad = 0;
    let (mut also, mut optional, mut you) = (vec![], vec![], vec![]);
    for n in needs {
        let (id, state) = (text(&n["id"]), word(&n["state"], "STATE_"));
        let name = n["name"].as_str().filter(|x| !x.is_empty()).unwrap_or(id);
        let why = n["why"].as_str().filter(|x| !x.is_empty()).map(|w| format!(" ({w})")).unwrap_or_default();
        let machines: Vec<String> = items(&n["machines"]).iter().map(|m| text(m).to_string()).collect();
        // what `pointman add` takes for it: the marketplace's repo when core found one there, as its install line has
        let add = n["repo"].as_str().filter(|r| !r.is_empty()).unwrap_or(id);
        // a community publisher's that this call added says the marketplace's warning after its line (EXT-88)
        let warning = (n["added"] == true && n["tier"] == "community")
            .then(|| unverified_warning(add.split_once('/').map_or("its publisher", |(owner, _)| owner), add));
        let jobs = jobs_of(n);
        if !jobs.is_empty() {
            // sent with the extension's: every node's to follow, this one's too, since it wasn't done here
            let sent = jobs.into_iter().map(|(node, job)| Sent { node, doing: format!("adding {id}"), job }).collect();
            let mut took = vec![];
            bad += node.follow(sent, Some(&mut took))?;
            if !took.is_empty() {
                also.push(format!("Also added on {}: {name}, which {title} needs{why}", and(&took)));
            }
            also.extend(warning);
            continue;
        }
        if n["added"] == true {
            also.push(format!("Also added to the workspace: {name}, which {title} needs{why}"));
            also.extend(warning);
        }
        let on = if machines.is_empty() { String::new() } else { format!(" on {}", and(&machines)) };
        match state.as_str() {
            "ok" | "" => {}
            "unsupported" if n["required"] != true => optional.push(format!("Optional: {name}{why} doesn't run{on}")),
            _ if n["required"] != true => {
                optional.push(format!("Optional, not installed{on}: {name}{why}: pointman add {add}"))
            }
            "not_in_catalogue" if n["tier"] == "community" => you.push(format!(
                "{name}, which {title} needs{why}, is from a community publisher Pointman hasn't checked: pointman add \
                 {add} --unverified adds it, once a person has asked for it"
            )),
            "unconnected" => you.push(format!(
                "Needs you: {name}, which {title} needs{why}, isn't signed in for the workspace: pointman sign-in {id}"
            )),
            "unsupported" => you.push(format!("{name}, which {title} needs{why}, doesn't run{on}")),
            // core tried to add it and couldn't: why, as it says
            "not_in_catalogue" if n["error"].as_str().is_some_and(|e| !e.is_empty()) => {
                you.push(format!("{name}, which {title} needs{why}, couldn't be added: {}", s(&n["error"])))
            }
            "not_in_catalogue" => you.push(format!(
                "{name}, which {title} needs{why}, isn't in the workspace's catalogue: pointman add {add}"
            )),
            other => you.push(format!(
                "{name}, which {title} needs{why}, is {}{on}: pointman add {id}{}",
                other.replace('_', " "),
                if machines.is_empty() { String::new() } else { format!(" --nodes {}", machines.join(",")) }
            )),
        }
    }
    for line in also.iter().chain(&optional).chain(&you) {
        println!("{line}");
    }
    Ok(bad)
}

/// Names as a line says them: `a`, `a and b`, `a, b and c`.
fn and(names: &[String]) -> String {
    match names {
        [rest @ .., last] if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        _ => names.join(""),
    }
}

/// `pointman add <name>` on this machine's node: core's package, the newest within `want`, checked and
/// unpacked here, kept to `want` from then on, and turned on.
fn add_on_this_node(
    here: &Here,
    raw: &Raw,
    node: &Node,
    name: &str,
    mut want: Option<String>,
    exact: Option<&str>,
) -> Result<(Manifest, PathBuf)> {
    if want.is_none() {
        // added again: it keeps the range it had
        want = requirements(&here.state_dir).remove(name);
    }
    let pick = match resolve(raw, name, want.as_deref()) {
        Ok(p) => p,
        Err(e) if is(&e, |f| matches!(f, Fail::Unreachable(_) | Fail::Said(_))) => return Err(e),
        Err(e) => {
            let Some(tag) = exact else { return Err(e) };
            node.install_extension(name, Some(tag))?; // kept from now on
            resolve(raw, name, want.as_deref())?
        }
    };
    let (got, dest) = from_core(raw, name, &here.extensions_dir, &here.state_dir, pick.as_deref())?;
    set_requirement(&here.state_dir, name, want.as_deref())?;
    turn(&here.state_dir, name, true)?;
    Ok((got, dest))
}

// ------------------------------------------------------------------------------- harnesses

/// What a harness added or removed here says after its line: the running node tells core itself.
const HARNESS_HEARD: &str = "this node tells core within 10 s, and agents on it can run on it from then on";

/// `pointman add codex` (James, thread 10399 [10869]): a harness, its newest (harnesses.rs), on every node or each `--nodes`
/// names. Every node: core sends each one a job, this one too, and remembers it for a node that joins later. One
/// named here is installed by this command; the others by core's jobs. A node where the person installed it
/// themselves keeps theirs. True when a node didn't take it.
fn add_harness(here: &Here, node: &Node, name: &str, want: Option<&str>, pick: &Pick) -> Result<bool> {
    if want.is_some_and(|w| !w.is_empty()) {
        return Err(said(format!(
            "pointman add: {} is installed at its newest, so it takes no version: pointman add {name}",
            crate::harnesses::label(name)
        )));
    }
    // not in the workspace's catalogue (taken out, or never put in): its pointman-<name> repo's release first, as
    // `pointman add rota` adds rota's (thread 9921 [12842])
    if !catalogue(&here.raw()?)?.contains_key(name) {
        node.install_extension(name, None)?;
    }
    let search = crate::harnesses::Search::here(None);
    if here.only_here(pick) {
        println!("{}", crate::harnesses::install(&search, name, &here.board.name).map_err(said)?);
        println!("{HARNESS_HEARD}");
        return Ok(false);
    }
    let r = reach(here, pick)?;
    let mut bad = r.bad;
    let every = matches!(pick, Pick::All);
    if r.here && !every {
        match crate::harnesses::install(&search, name, &here.board.name) {
            Ok(line) => println!("{line}"),
            Err(e) => {
                println!("{}: {e}", here.board.name);
                bad += 1;
            }
        }
    }
    let Some(nodes) = &r.send else { return Ok(bad > 0) };
    let sent = match node.install(name, nodes, None) {
        // every node's job is followed, this one's among them
        Ok(jobs) => jobs.into_iter().map(|(node, job)| Sent { node, doing: format!("adding {name}"), job }).collect(),
        Err(e) => {
            println!("{e}");
            bad += 1;
            vec![]
        }
    };
    Ok(bad + node.follow(sent, None)? > 0)
}

/// `pointman <harness> add [--again]` in a terminal on a machine it's on (AGC-65; `/<harness> add` in the apps opens
/// one running it): its own sign-in, there and then, as its `[harness.sign_in] args` say. Signed in already: it says
/// so, and `--again` signs in again. None: not a harness with a sign-in, for the extension's own verbs.
pub fn sign_in_here(name: &str, rest: &[String]) -> Option<Result<()>> {
    let spec = crate::harnessspec::named(name)?;
    let s = spec.sign_in();
    let args = s.args?;
    let again = match rest {
        [] => false,
        [a] if a == "--again" => true,
        _ => return Some(Err(anyhow!("usage: pointman {name} add [--again]"))),
    };
    Some((|| {
        use std::io::IsTerminal;
        let m = super::board()?.name;
        if !std::io::stdin().is_terminal() {
            bail!("pointman {name} add signs in in a terminal on {m}: or /{name} add {m} in the app")
        }
        let (search, label) = (crate::harnesses::Search::here(None), crate::harnesses::label(name));
        let Some(bin) = search.find(name) else {
            bail!("{label} isn't on {m}: pointman add {name} --nodes {m} first")
        };
        let before = s.signed_in(&bin, &search.home);
        if before == Some(true) && !again {
            println!("{label} is signed in on {m} already. To sign in again: pointman {name} add --again");
            return Ok(());
        }
        let how = s.again.filter(|_| before == Some(true)).map(|a| format!(": {a}")).unwrap_or_default();
        println!("Signing {label} in on {m}{how}");
        let ran = Command::new(&bin).args(args).status().with_context(|| format!("couldn't run {}", bin.display()))?;
        match s.signed_in(&bin, &search.home) {
            Some(true) if spec.shared_sign_in().is_some() => {
                println!("{label} is signed in on {m}; its other machines take this sign-in on their next run")
            }
            Some(true) => println!("{label} is signed in on {m}"),
            Some(false) => bail!("{label} isn't signed in on {m} yet: pointman {name} add tries again"),
            None if ran.success() => println!("{label}'s sign-in finished on {m}"),
            None => bail!("{label}'s sign-in stopped ({ran}): pointman {name} add tries again"),
        }
        Ok(())
    })())
}

/// `pointman remove codex`: the copy `pointman add` installed, off every node or each `--nodes` names, as
/// [`add_harness`] adds it. One the person installed stays. True when a node didn't take it.
fn remove_harness(here: &Here, name: &str, pick: &Pick) -> Result<bool> {
    let search = crate::harnesses::Search::here(None);
    if here.only_here(pick) {
        println!("{}", crate::harnesses::remove(&search, name, &here.board.name).map_err(said)?);
        return Ok(false);
    }
    let r = reach(here, pick)?;
    let mut bad = r.bad;
    let every = matches!(pick, Pick::All);
    if r.here && !every {
        match crate::harnesses::remove(&search, name, &here.board.name) {
            Ok(line) => println!("{line}"),
            Err(e) => {
                println!("{}: {e}", here.board.name);
                bad += 1;
            }
        }
    }
    let Some(nodes) = &r.send else { return Ok(bad > 0) };
    let node = Node::new(&here.board);
    let sent = match node.uninstall(name, nodes) {
        Ok(jobs) => jobs.into_iter().map(|(node, job)| Sent { node, doing: format!("removing {name}"), job }).collect(),
        Err(e) => {
            println!("{e}");
            bad += 1;
            vec![]
        }
    };
    Ok(bad + node.follow(sent, None)? > 0)
}

/// `pointman add github`: it runs in core for the whole workspace, so adding it is signing it in (CreateSignIn), as
/// you: that one asks on your device.
fn sign_in_in_core(board: &Board, ext: &Value) -> Result<()> {
    let name = py(&ext["name"]);
    if ext["state"] == "STATE_READY" {
        println!("{name} runs in core, for the whole workspace, and it's ready");
        return Ok(());
    }
    let card = Card::new(format!("Sign {name} in, for the whole workspace"), 1).route("POST", mcp_servers::SIGN_IN);
    let (core, ws) = as_you(board, card, "signing it in")?;
    let req = mcp_servers::sign_in_request(&ws, text(&ext["id"]), &[]);
    let got = typed::call(&core, "ExtensionSignInService.CreateSignIn", req).map_err(|e| said(format!("{e:#}")))?;
    let got = &got["signIn"];
    match got["url"].as_str().filter(|u| !u.is_empty()) {
        Some(url) => println!("{name} runs in core, for the whole workspace. Sign it in: {url}"),
        None => {
            let (state, error) = (word(&got["state"], "STATE_"), got["error"].as_str().unwrap_or_default());
            println!("{}", format!("{name} runs in core: its sign-in is {state} {error}").trim_end())
        }
    }
    Ok(())
}

// ------------------------------------------------------------------------------- pointman sign-in

/// `pointman sign-in <name> [--nodes a,b]` (thread 10562 [10781]): once for you, for an MCP server that signs in
/// with OAuth or an extension that runs in core (GitHub); core seals the token to every node in scope, and to one
/// that joins later. No `--nodes`: every node.
pub fn sign_in(name: &str, nodes_given: &[String]) -> Result<()> {
    let nodes = match nodes::pick_all(nodes_given).unwrap_or_else(|e| exit(format!("pointman sign-in: {e}"))) {
        Pick::Named(n) => n,
        _ => vec![],
    };
    let board = super::board()?;
    let card = mcp_servers::sign_in_card(name, &nodes);
    let (core, ws) = as_you(&board, card, "`pointman sign-in`").unwrap_or_else(|e| exit(e));
    mcp_servers::sign_in(&core, &ws, name, &nodes).or_else(|e| exit(format!("pointman sign-in: {e:#}")))
}

// ------------------------------------------------------------------------------- pointman upgrade

/// `pointman upgrade [<name>…]` (MB-230; James, thread 2255 [3342]): each extension, or every one
/// installed here, moved to the newest version core has within its range (`pointman add rota==0.3.0` set
/// it; none: core's newest), as `uv tool upgrade` does. Where that's newer than the one the node runs,
/// its package is fetched, checked and unpacked beside it; the running node starts it and stops the old
/// version once it's running, or keeps the old one if it doesn't start. A development copy is left as it
/// is. With no names it's the node too, after the extensions (James, thread 4555 [4564]): when core runs
/// another build, it's installed over this one and the node restarts. Then each agent session an earlier build
/// of the node started restarts when it's next idle, so it has this build's settings (James, thread 7940 [9457];
/// restarts.rs), unless `--keep-sessions`. With `--nodes`, each node named (or every one) does the same, by
/// jobs, and this one last if it's among them.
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
    let pick = nodes::pick(&a.nodes.nodes).unwrap_or_else(|e| exit(format!("pointman upgrade: {e}")));
    let mut trouble = false;
    if !here.only_here(&pick) {
        // the other nodes, by jobs followed to how each went; this one, if named, after them
        let node = Node::new(&here.board);
        let (mut bad, mut sent, mut local) = (0, Vec::new(), false);
        for n in nodes::targets(&pick, &here.board.name, &workspace_nodes(&here).unwrap_or_else(|e| exit(e))) {
            if let Some(line) = n.unreachable() {
                println!("{line}");
                bad += 1;
            } else if n.here {
                local = true;
            } else {
                match upgrade_there(&node, &n.name, &a.names) {
                    Ok(mut jobs) => sent.append(&mut jobs),
                    Err(e) => {
                        println!("{}: {e}", n.name);
                        bad += 1;
                    }
                }
            }
        }
        trouble = bad + node.follow(sent, None)? > 0;
        if !local {
            if trouble {
                std::process::exit(1);
            }
            return Ok(());
        }
    }
    // a token of the person's kept here, from before what acts as you was approved on your device, goes (James,
    // thread 10562 [11200])
    for line in super::drop_kept_tokens(&config::default_config_path()) {
        println!("{line}");
    }
    trouble = upgrade_extensions(&here, &a.names)? || trouble;
    // the node last: installing it replaces the program this command runs from
    if a.names.is_empty() {
        // a node running now has sessions an earlier build may have started; with none, nothing's asked of it
        let node_runs = crate::ipc::blocking::UnixStream::connect(config::default_socket()).is_ok();
        // the node's own uv, which comes with it (uv.rs): this build's pin. The app's node has the app's
        let (p, exe) = (super::setup::Places::here(), std::env::current_exe().ok());
        if !super::setup::app_runs_node(&p, &mut super::setup::Real) {
            match crate::uv::place(&p.uv, &p.home, exe.as_deref()) {
                Ok(line) => println!("{line}"),
                Err(line) => {
                    println!("{line}");
                    trouble = true;
                }
            }
        }
        let (bad, restarted) = upgrade_node(&here);
        trouble = bad || trouble;
        // then agents' sessions an earlier build started, each when it's next idle (James, thread 7940 [9457])
        if node_runs && !bad && !a.keep_sessions {
            let installed = restarted.then(|| crate::wakes::build_of(&bin_dir().join("pointman-node"))).flatten();
            let node = super::agents::Socket(config::default_socket());
            let wait = Duration::from_secs(60);
            if let Err(e) = super::agents::restart_after_upgrade(
                &node,
                installed.as_deref(),
                wait,
                Duration::from_secs(1),
                &mut std::io::stdout(),
            ) {
                println!("  Agents' sessions weren't restarted: {e:#}");
            }
        }
    }
    if trouble {
        std::process::exit(1);
    }
    Ok(())
}

/// `pointman upgrade`'s extensions (each named, else every one installed here): a line each, the harnesses built into
/// the node that `pointman add` installed first (to their newest; one you installed is yours to update), then the
/// packages, then the programs of the harnesses a package adds. Returns whether one went wrong.
fn upgrade_extensions(here: &Here, asked: &[String]) -> Result<bool> {
    let search = crate::harnesses::Search::here(None);
    let ours = |built_in: bool| -> Vec<&'static str> {
        search.ours_here().into_iter().filter(|n| crate::harnesses::built_in(n) == built_in).collect()
    };
    let built_in: Vec<&str> = if asked.is_empty() {
        ours(true)
    } else {
        asked.iter().map(String::as_str).filter(|n| crate::harnesses::built_in(n)).collect()
    };
    let mut trouble = upgrade_programs(&search, &built_in, &here.board.name);
    let others: Vec<&String> = asked.iter().filter(|n| !crate::harnesses::built_in(n)).collect();
    if !asked.is_empty() && others.is_empty() {
        return Ok(trouble); // only built-in harnesses were named
    }
    trouble = upgrade_packages(here, &others, built_in.is_empty())? || trouble;
    // a harness an extension adds (zcode, grok…) is its package and its program: the program comes after, from the
    // manifest now installed, whose [harness.install] may name a new source; before, it came from the old one (AGC-86)
    crate::harnessmanifest::forget();
    let added: Vec<&str> = if asked.is_empty() {
        ours(false)
    } else {
        others.iter().map(|n| n.as_str()).filter(|n| crate::harnesses::named(n).is_some()).collect()
    };
    Ok(upgrade_programs(&search, &added, &here.board.name) || trouble)
}

/// Each harness's program upgraded, as [`crate::harnesses::upgrade`] does it: a line each. Whether one went wrong.
fn upgrade_programs(search: &crate::harnesses::Search, names: &[&str], machine: &str) -> bool {
    let mut trouble = false;
    for name in names {
        match crate::harnesses::upgrade(search, name, machine) {
            Ok(line) => println!("{line}"),
            Err(e) => {
                println!("{e}");
                trouble = true;
            }
        }
    }
    trouble
}

/// [`upgrade_extensions`]'s packages from core: those named, else every one installed here (saying there are none
/// only when `none_said`). Whether one went wrong.
fn upgrade_packages(here: &Here, others: &[&String], none_said: bool) -> Result<bool> {
    let base = &here.extensions_dir;
    let names: Vec<String> = if !others.is_empty() {
        others.iter().copied().cloned().collect()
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
            if none_said {
                println!("No extensions here yet: pointman add <name>");
            }
            return Ok(false);
        }
        found
    };
    let (failed, want) = (failed_versions(&here.state_dir), requirements(&here.state_dir));
    let raw = here.raw()?;
    let node = Node::new(&here.board);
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
        let root = find(base, id, &outside(base, &here.state_dir, id)).ok();
        let now = root.as_ref().and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()));
        let shown = now.as_deref().unwrap_or("?");
        let Some((_, newest)) = latest.get(id) else {
            println!("{id} {shown}: not in core's catalogue");
            trouble = trouble || !others.is_empty();
            continue;
        };
        let mut core = match resolve(&raw, id, kept.map(String::as_str)) {
            Ok(v) => v.unwrap_or_else(|| newest.clone()),
            Err(e) => {
                println!("{id} {shown}: {e}");
                trouble = true;
                continue;
            }
        };
        let within = kept.map(|k| format!(" (kept to {k})")).unwrap_or_default();
        // a profile's newer version that waits for an OK (AP6, MB-404) is approved here, as this node, and said with
        // what it asks for: agents upgrade with nothing to approve (James, thread 21796 [21894], EXT-88)
        let mut approved = None;
        if root.as_deref().is_some_and(|r| is_profile(r)) {
            let past = now.as_deref().filter(|n| version::cmp(&core, n).is_le()).unwrap_or(&core).to_string();
            match held_now(&raw, id, kept.map(String::as_str), &past) {
                Ok(Some(h)) => match node.approve(id, &h.version) {
                    Ok(_) => {
                        core = h.version.clone();
                        approved = Some(h);
                    }
                    Err(e) => {
                        println!("{id} {}: not approved: {e:#}", h.said());
                        trouble = true;
                    }
                },
                Ok(None) => {}
                Err(e) => println!("  ({id}'s versions waiting for approval weren't read: {e:#})"),
            }
        }
        let ahead = now.as_deref().filter(|n| version::cmp(&core, n).is_le());
        if let Some(now) = ahead {
            if core == now {
                println!("{id} {now}: up to date{within}");
            } else {
                println!("{id} {now}: newer than core's {core}; left as it is");
            }
        } else {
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
        if let Some(h) = approved {
            println!("  {}", h.approved());
        }
    }
    Ok(trouble)
}

/// `pointman upgrade --nodes studio`: a job for each extension that node runs (or those named), and its node
/// fetches the newest within the range it keeps to. With no names, the node too, last: an update job (as
/// Machines' Update button) when its health says it's behind core. The jobs sent, to follow.
fn upgrade_there(core: &Node, node: &str, asked: &[String]) -> Result<Vec<Sent>> {
    let names: Vec<String> = if !asked.is_empty() {
        asked.to_vec()
    } else {
        let mut runs: Vec<String> = core
            .extensions()?
            .extensions
            .iter()
            .filter(|e| items(&e["nodes"]).iter().any(|n| text(&n["machine"]) == node))
            .map(|e| text(&e["id"]).to_string())
            .collect();
        runs.sort();
        runs
    };
    let mut sent = Vec::new();
    for name in &names {
        let jobs = core.install(name, &[node.to_string()], None)?;
        sent.extend(jobs.into_iter().map(|(n, job)| Sent { node: n, doing: format!("upgrading {name}"), job }));
    }
    if !asked.is_empty() {
        return Ok(sent);
    }
    // whether its node is behind is the node's own call, so it's asked again now
    let fresh = core.check(node);
    let health = core.call("HealthService.ListHealth", json!({"machine": {"name": node}}))?;
    let health: Vec<&Value> = items(&health["health"]).iter().filter(|n| text(&n["machine"]) == node).collect();
    let part = health.iter().flat_map(|n| items(&n["parts"])).find(|p| p["id"] == "node");
    if health.is_empty() {
        println!("{node}: its node hasn't reported its health, so it isn't updated from here: pointman upgrade on it");
        return Ok(sent);
    }
    let Some(part) = part.filter(|p| items(&p["needs"]).iter().any(|n| n == "ACTION_UPDATE")) else {
        match fresh {
            Ok(()) => println!("{node}: its node is up to date (it checked just now)"),
            Err(why) => println!(
                "{node}: its node was up to date when it reported, at {} UTC, but {why}: pointman upgrade on it to be sure",
                reported(&health[0]["reportedAt"])
            ),
        }
        return Ok(sent);
    };
    let fix = json!({"machine": {"name": node}, "part": "node", "action": "ACTION_UPDATE", "force": false});
    let jobs = core.call("HealthService.FixHealth", json!({"fixes": [fix]}))?;
    let [job] = items(&jobs["jobs"]) else { bail!("core answered {} jobs for one fix", items(&jobs["jobs"]).len()) };
    let doing = format!("updating its node {} → {}", first7(or_q(&part["version"])), first7(or_q(&part["latest"])));
    sent.push(Sent { node: node.to_string(), doing, job: text(&job["job"]).to_string() });
    Ok(sent)
}

// ------------------------------------------------------------------------------- pointman remove

/// `pointman remove <name>` (James, thread 2255 [3341]): off every node, or each `--nodes` names (thread 10562
/// [10776]): this one here, the others by core's jobs, each followed to how it went, with nothing to approve (James,
/// thread 649 [12177]). It's turned off; its files and the workspace's catalogue stay, for a quick add back. An MCP
/// server it had moved goes back to its harness's config. An MCP server of the catalogue's (kind `mcp`) goes from
/// every node.
pub fn remove(a: RemoveArgs) -> Result<()> {
    let here = Here::load()?;
    let name = &a.name;
    let core = here.board.core(None)?;
    let ws = here.board.workspace()?;
    let catalogue = mcp_servers::catalogue(&core, &ws).unwrap_or_else(|e| exit(format!("pointman remove: {e:#}")));
    if catalogue.get(name).is_some_and(mcp_servers::is_mcp) {
        if !a.nodes.nodes.is_empty() {
            exit(format!(
                "pointman remove {name}: an MCP server goes from every node. To narrow where it runs: pm add {name} \
                 --nodes a,b"
            ));
        }
        return mcp_servers::remove(&core, &ws, name).or_else(|e| exit(format!("pointman remove: {e:#}")));
    }
    let pick = nodes::pick_all(&a.nodes.nodes).unwrap_or_else(|e| exit(format!("pointman remove: {e}")));
    if crate::harnesses::named(name).is_some() {
        match remove_harness(&here, name, &pick) {
            Ok(false) => return Ok(()),
            Ok(true) => std::process::exit(1),
            Err(e) => exit(e),
        }
    }
    if here.only_here(&pick) {
        return remove_on_this_node(&here, name);
    }
    let node = Node::new(&here.board);
    let r = reach(&here, &pick).unwrap_or_else(|e| exit(e));
    let mut bad = r.bad;
    if r.here {
        if let Err(e) = remove_on_this_node(&here, name) {
            println!("{}: {e:#}", here.board.name);
            bad += 1;
        }
    }
    let mut sent = vec![];
    if let Some(nodes) = &r.send {
        match node.uninstall(name, nodes) {
            Ok(jobs) => sent = node.sent(jobs, &here.board.name, &format!("turning {name} off")),
            Err(e) => {
                println!("{e}");
                bad += 1;
            }
        }
    }
    if bad + node.follow(sent, None)? > 0 {
        std::process::exit(1);
    }
    Ok(())
}

/// `pointman remove <name>` on this machine's node.
fn remove_on_this_node(here: &Here, name: &str) -> Result<()> {
    let claude = crate::wakes::find_claude().unwrap_or_else(|| PathBuf::from("claude"));
    let back = put_back(&here.state_dir, name, &claude, &|argv: &[String], cwd: &Path| {
        run(argv, Some(cwd), Duration::from_secs(60))
    })
    .unwrap_or_else(|e| exit(format!("couldn't put {name}'s server back in its harness's config: {e:#}")));
    let line = remove_local(here, name)?;
    println!("{line}{}", back.map(|b| format!("\n{b}")).unwrap_or_default());
    set_requirement(&here.state_dir, name, None)
}

/// Turned off (the node stops it within 10 s), so neither the owner's copy nor core's package runs here until it's
/// added again. Its files stay, for a quick add back.
fn remove_local(here: &Here, id: &str) -> Result<String> {
    let was_on = wanted(here).iter().any(|e| e == id);
    turn(&here.state_dir, id, false)?;
    let name = &here.board.name;
    Ok(if !was_on {
        format!("{id} isn't on {name}'s node")
    } else if here.configured.iter().any(|e| e == id) {
        format!(
            "{id} is off on {name}. agent.toml's extensions still names it: take it out there too, then `pointman \
             restart`"
        )
    } else {
        format!("{id} is off on {name}: the node stops it within 10 s")
    })
}

// ------------------------------------------------------------------------------- pointman list

/// `pointman list` (thread 10562 [10776]): the workspace's catalogue, every node's (MB-238): each extension, where
/// it runs, whether it's ready or needs signing in, and the nodes running it, then its MCP servers (kind `mcp`).
/// `--nodes a,b`: each node's, as core last heard them, and this one's in full, with core's newest beside each.
/// Read with the node's own token.
pub fn list(a: ListArgs) -> Result<()> {
    let here = Here::load()?;
    let pick = nodes::pick_all(&a.nodes.nodes).unwrap_or_else(|e| exit(format!("pointman list: {e}")));
    if here.only_here(&pick) {
        return list_here(&here);
    }
    let core = here.board.core(None)?;
    let ws = here.board.workspace()?;
    let every = mcp_servers::catalogue(&core, &ws)?;
    if pick == Pick::All {
        let (mcp, rest): (Vec<&Value>, Vec<&Value>) = every.extensions.iter().partition(|e| mcp_servers::is_mcp(e));
        let rest: Vec<Value> = rest.into_iter().cloned().collect();
        let mut lines = super::admin::integration_lines(&rest, &|ids| every.agents(ids));
        lines.extend(mcp_servers::list_lines(&mcp, &every));
        println!(
            "{}",
            if lines.is_empty() { "no extensions yet: pointman add <name>".to_string() } else { lines.join("\n") }
        );
        return Ok(());
    }
    let listed = typed::every(&core, "NodeService.ListNodes", json!({"workspace": {"id": ws}}), "nodes")?;
    for n in nodes::targets(&pick, &here.board.name, &listed) {
        if n.here {
            println!("{}:", n.name);
            list_here(&here)?;
            continue;
        }
        match n.reach {
            nodes::Reach::Unknown => {
                println!("{}", n.unreachable().unwrap_or_default());
                continue;
            }
            nodes::Reach::Offline => println!("{}: offline; as it last reported", n.name),
            nodes::Reach::Online => println!("{}:", n.name),
        }
        for line in node_rows(&every.extensions, &n.name) {
            println!("{line}");
        }
    }
    Ok(())
}

/// A node's extensions, as core last heard them: a row each.
fn node_rows(every: &[Value], node: &str) -> Vec<String> {
    let mut rows = vec![];
    for e in every {
        for n in items(&e["nodes"]).iter().filter(|n| text(&n["machine"]) == node) {
            let version = if mcp_servers::is_mcp(e) { "mcp" } else { or_q(&n["version"]) };
            rows.push(format!("  {:<14} {:<10} {}", text(&e["id"]), version, or_q(&n["state"])));
        }
    }
    if rows.is_empty() {
        rows.push(format!("  nothing core knows of on {node}"));
    }
    rows
}

/// One extension installed here, as `pointman list` shows it (extensions.py's installed_list).
struct Row {
    id: String,
    version: String,
    kind: &'static str,
    on: bool,
    dev: bool,
    failed: BTreeMap<String, String>,
    want: Option<String>,
}

/// What's in the extensions folder. `version` is the one the node runs: the newest within its range that
/// didn't fail to start here, or the development copy; a copy that can't be read is listed as broken.
fn installed_list(here: &Here) -> Vec<Row> {
    let base = &here.extensions_dir;
    let (on, failed, want) = (wanted(here), failed_versions(&here.state_dir), requirements(&here.state_dir));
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
                dev,
                failed: bad,
                want: want.get(&d).cloned(),
                id: d,
            });
            continue;
        };
        let kind = if m.configuration() {
            "configuration"
        } else if m.guidance_only() {
            "behavior"
        } else if m.agent.is_some() {
            "agent"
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
    let (mut core, mut why) = (None, None);
    if !rows.is_empty() {
        match here.raw().and_then(|raw| catalogue(&raw).map(|c| (raw, c))) {
            Ok(got) => core = Some(got),
            Err(e) => why = Some(e.to_string()),
        }
    }
    for r in &rows {
        let state = if r.on { "on" } else { "off" };
        let latest = core.as_ref().map(|(_, c)| c);
        println!("  {:<14} {:<10} {:<9} {state:<12} {}", r.id, r.version, r.kind, latest_column(r, latest));
        for (v, failed) in &r.failed {
            println!("  {:<14} {v} didn't start here: {failed}", "");
        }
        // a profile's newer version that waits for an owner's OK (AP6, MB-404), as `pointman upgrade` says it
        if let Some((raw, latest)) = core.as_ref().filter(|_| r.kind == "agent" && !r.dev) {
            let newest = latest.get(&r.id).map(|(_, v)| v.as_str()).filter(|v| version::cmp(v, &r.version).is_gt());
            match held_now(raw, &r.id, r.want.as_deref(), newest.unwrap_or(&r.version)) {
                Ok(Some(h)) => println!("  {:<14} {}", "", h.said()),
                Ok(None) => {}
                Err(e) => println!("  {:<14} (its versions waiting for approval weren't read: {e:#})", ""),
            }
        }
    }
    if let Some(why) = why {
        println!("  (core couldn't be reached, so its versions aren't shown: {why})");
    }
    // the harnesses agents run on here: those `pointman add` installed, and your own, which it leaves alone
    let harnesses = crate::harnesses::installed(&crate::harnesses::Search::here(None));
    for c in &harnesses {
        let version = if c.version.is_empty() { "?" } else { c.version.as_str() };
        let (state, how) =
            if c.how == "pointman" { ("added", "") } else { ("yours", crate::harnesses::how_said(&c.how)) };
        let line = format!("  {:<14} {version:<10} {:<9} {state:<12} {how}", c.id, "harness");
        println!("{}", line.trim_end());
    }
    if rows.is_empty() && harnesses.is_empty() {
        println!("  nothing added yet: pointman add <name>");
    }
    Ok(())
}

/// `pointman list`'s last column: the installed version against core's latest (and the range it's kept
/// to, which `pointman upgrade` keeps within).
fn latest_column(r: &Row, latest: Option<&BTreeMap<String, (String, String)>>) -> String {
    if r.dev {
        return "development copy".into();
    }
    let kept = r.want.as_deref().map(|w| format!(" (kept to {w})")).unwrap_or_default();
    let Some(latest) = latest else { return kept.trim().to_string() };
    match latest.get(&r.id).map(|(_, v)| v) {
        None => "not in core's catalogue".into(),
        Some(core) if *core == r.version => format!("up to date{kept}"),
        Some(core) => format!("{} → {core}{kept}", r.version),
    }
}

// ------------------------------------------------------------------------------- the node itself

/// Where `pointman-node` and the `pointman` link to it are: $XDG_BIN_HOME, else ~/.local/bin (the
/// installers').
fn bin_dir() -> PathBuf {
    std::env::var_os("XDG_BIN_HOME")
        .map(|p| config::expand(Path::new(&p)))
        .unwrap_or_else(|| config::home().join(".local/bin"))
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

/// Core's build of `pointman-node` for this platform, asked without fetching it (James, thread 4555
/// [4564]): the commit it was built from, and whether it's the one at `binary`. None when core has none
/// for this kind of machine.
fn core_build(raw: &Raw, binary: &Path) -> Result<Option<(String, bool)>> {
    let Some(name) = platform_name() else { return Ok(None) };
    let b = raw.get(&format!("/v1/node/binary/{name}"), Duration::from_secs(60), false)?;
    if b.status == 404 {
        return Ok(None);
    }
    if b.status != 200 {
        bail!("core didn't say which pointman-node it has for {name}: {}", b.status);
    }
    let same = Some(b.header("x-mb-sha256").to_string()) == sha256_of(binary);
    Ok(Some((b.header("x-mb-version").to_string(), same)))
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
    crate::compat::set_mode(&new, 0o755)?;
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
    crate::compat::fs::symlink("pointman", &link)
}

/// This machine's node service: the command that restarts it, and the program it runs where that can be
/// read.
struct Service {
    restart: Vec<String>,
    runs: Option<PathBuf>,
}

/// This machine's node service, where its file is: launchd's job on a Mac, the systemd user unit elsewhere.
#[cfg(unix)]
fn node_service(home: &Path) -> Option<Service> {
    if cfg!(target_os = "macos") {
        let plist = home.join("Library/LaunchAgents").join(format!("{RUST_LABEL}.plist"));
        if !plist.is_file() {
            return None;
        }
        // SAFETY: getuid has no preconditions and can't fail
        let uid = unsafe { libc::getuid() };
        let restart = vec!["launchctl".into(), "kickstart".into(), "-k".into(), format!("gui/{uid}/{RUST_LABEL}")];
        return Some(Service { restart, runs: program_of(&plist) });
    }
    let text = std::fs::read_to_string(home.join(format!(".config/systemd/user/{RUST_UNIT}.service"))).ok()?;
    let runs = text
        .lines()
        .find_map(|l| l.strip_prefix("ExecStart=").and_then(|v| v.split_whitespace().next()))
        .map(|p| PathBuf::from(p.replace("%h", &home.display().to_string())));
    Some(Service { restart: vec!["systemctl".into(), "--user".into(), "restart".into(), RUST_UNIT.into()], runs })
}

/// Windows: no node service yet (MB-362's logon task).
#[cfg(windows)]
fn node_service(_home: &Path) -> Option<Service> {
    None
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

/// `pointman upgrade`'s last line (James, thread 4555 [4564]): when core has another build of
/// `pointman-node` for this machine than the one here, it goes over it and the node restarts; woken runs
/// carry on. Asked by headers, so a node that's level fetches nothing. Returns whether it went wrong, and
/// whether the node restarts.
fn upgrade_node(here: &Here) -> (bool, bool) {
    // the Pointman app's node is the app's own build, and updates with the app (macos/README.md)
    if super::setup::app_runs_node(&super::setup::Places::here(), &mut super::setup::Real) {
        println!("node: the Pointman app runs this Mac's node, and it updates with the app");
        return (false, false);
    }
    let bin_dir = bin_dir();
    let binary = bin_dir.join("pointman-node");
    let was_linked = is_rust_link(&bin_dir.join("pointman"));
    let asked = here.raw().and_then(|raw| Ok((core_build(&raw, &binary)?, raw)));
    let (build, raw) = match asked {
        Ok(got) => got,
        Err(e) => {
            println!("node: couldn't ask core which build it has: {e:#}");
            return (true, false);
        }
    };
    let Some((commit, same)) = build else {
        println!("node: core has no build of pointman-node for this machine");
        return (false, false);
    };
    let commit7 = first7(&commit);
    if same {
        println!("node {commit7}: up to date");
    } else {
        if let Err(e) = install_binary(&raw, &bin_dir) {
            println!("node → {commit7}: {e:#}");
            return (true, false);
        }
        let _ = install_pm(&bin_dir);
        println!("node → {commit7}");
    }
    // MB-329: `pointman` is this build; said only when it's new
    match link_rust_cli(&bin_dir) {
        Ok(true) if !was_linked => println!("  `pointman` is the Rust build now"),
        Ok(_) => {}
        Err(e) => println!("  `pointman` isn't linked to {}: {e}", binary.display()),
    }
    let service = node_service(&config::home());
    // a node systemd runs gets lingering, so it runs on after its user's last session ends (MB-1189)
    if service.is_some() && !cfg!(target_os = "macos") {
        let p = super::setup::Places::here();
        if let Some(said) = super::setup::linger(&p, &mut super::setup::Real, crate::health::linger::nixos()) {
            println!("  {said}");
        }
    }
    let mut restart = !same;
    let mut another_build = false;
    // before MB-286 the Rust node's job ran ~/.local/bin/mb-node: what's installed beside it isn't what runs
    if let Some(runs) = service.as_ref().and_then(|s| s.runs.as_ref()) {
        if *runs != binary && sha256_of(runs) != sha256_of(&binary) {
            restart = false;
            another_build = true;
            println!(
                "  the node's service runs {}, another build than {}: node/packaging/install-macos.sh (or -linux.sh) \
                 moves it over (MB-286)",
                runs.display(),
                binary.display()
            );
        }
    }
    // a service file install would write differently now (an older --kinds list, thread 6653 [7761]) is
    // written again and loaded, which restarts the node with it
    if service.is_some() && !another_build {
        let p = super::setup::Places::here();
        match super::setup::refresh_service(&p, &mut super::setup::Real, &mut std::io::stdout()) {
            Ok(true) => {
                println!("  The node is restarting: it's back in about 10 s, and woken runs carry on.");
                return (false, true);
            }
            Ok(false) => {}
            Err(e) => {
                println!("  the node's service file couldn't be written again and loaded: {e:#}");
                return (true, false);
            }
        }
    }
    if let Some(s) = service.filter(|_| restart) {
        restart_node(&s, "pointman upgrade");
        println!("  The node is restarting: it's back in about 10 s, and woken runs carry on.");
        return (false, true);
    }
    (false, false)
}

pub(crate) fn is_rust_link(path: &Path) -> bool {
    std::fs::read_link(path).is_ok_and(|to| to == Path::new("pointman-node"))
}

/// `pointman` → `pointman-node` in `bin_dir`, as the installers link it. True when it's linked (now or
/// already).
pub(crate) fn link_rust_cli(bin_dir: &Path) -> std::io::Result<bool> {
    let link = bin_dir.join("pointman");
    if !bin_dir.join("pointman-node").is_file() {
        return Ok(false);
    }
    if is_rust_link(&link) {
        return Ok(true);
    }
    // a new link, then a rename over what was there: `pointman` is never missing
    let new = bin_dir.join(".pointman.new");
    std::fs::remove_file(&new).ok();
    crate::compat::fs::symlink("pointman-node", &new)?;
    std::fs::rename(&new, &link)?;
    Ok(true)
}

/// Restart the node: launchd or systemd starts it again, and woken runs carry on through it.
fn restart_node(s: &Service, said: &str) {
    match run(&s.restart, None, Duration::from_secs(60)) {
        Err(e) => exit(format!("{said}: {e:#}")),
        Ok(o) if !o.status.success() => {
            let why = tail(&o, usize::MAX);
            exit(format!("{said}: {}", if why.is_empty() { "it failed".into() } else { why }))
        }
        Ok(_) => {}
    }
}

// ------------------------------------------------------------------------------- moved MCP servers

/// What a harness's config says for a server moved behind the node (mcp_move.py's `entry`): the Python
/// node's own `pointman` in its uv tool, as it wrote it.
fn moved_entry(id: &str) -> Value {
    let beside = config::home().join(".local/share/uv/tools/message-board/bin/pointman");
    let command = if beside.exists() {
        beside
    } else {
        which("pointman").unwrap_or_else(|| config::home().join(".local/bin/pointman"))
    };
    json!({"command": command.display().to_string(), "args": ["mcp", "--server", id]})
}

type Runner<'a> = &'a dyn Fn(&[String], &Path) -> Result<Output>;

/// A harness's own OAuth MCP server that the node had moved behind it (MB-49), put back in its harness's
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

/// Replace the server's entry in its harness's config with `new` (`old`: what's there now, put back if
/// Claude Code takes the one out and not the other in).
fn switch(moved: &Value, new: &Value, claude: &Path, run: Runner, old: &Value) -> Result<()> {
    let m = moved;
    let name = s(&m["name"]);
    let harness = m["client"].as_str().unwrap_or("claude");
    if harness == "claude" {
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
    if harness == "codex" {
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
                ws: Default::default(),
            },
            extensions_dir: dir.join("installed"),
            state_dir: dir.join("state"),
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

    #[cfg(unix)]
    #[test]
    fn a_file_behind_a_link_stays_a_link() {
        let d = scratch("links");
        let (real, link) = (d.join("dotfiles-config.toml"), d.join("config.toml"));
        std::fs::write(&real, "# mine\n").unwrap();
        std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o640)).unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();
        write_keeping(&link, "# mine\nmodel = \"o3\"\n", 0o600).unwrap();
        assert!(std::fs::symlink_metadata(&link).unwrap().file_type().is_symlink());
        assert_eq!(std::fs::read_to_string(&real).unwrap(), "# mine\nmodel = \"o3\"\n");
        assert_eq!(std::fs::metadata(&real).unwrap().permissions().mode() & 0o777, 0o640);
        std::fs::remove_dir_all(d).unwrap();
    }

    #[cfg(unix)]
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
        // what's installed runs, less what's turned off, with no allowlist (James, thread 649 [12181])
        manifest(&h.extensions_dir.join("alpha/1.0.0"), "alpha", "1.0.0", RUNS);
        assert_eq!(wanted(&h), ["rota"]);
        turn(&h.state_dir, "rota", false).unwrap();
        assert!(wanted(&h).is_empty());
        turn(&h.state_dir, "alpha", true).unwrap();
        assert_eq!(wanted(&h), ["alpha"]);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn lists_what_is_installed_and_where_it_stands() {
        let dir = scratch("list");
        let mut h = here(&dir);
        h.configured = vec!["blender".into()];
        manifest(&h.extensions_dir.join("blender/0.1.0"), "blender", "0.1.0", RUNS);
        manifest(&h.extensions_dir.join("karpathy/0.2.0"), "karpathy", "0.2.0", "[behavior]\nskill = \"SKILL.md\"\n");
        // a process that carries guidance is a process (thread 10399 [14550])
        let guided = format!("{RUNS}[behavior]\nskill = \"SKILLS.md\"\nfiles = [\"skills\"]\n");
        manifest(&h.extensions_dir.join("resolve"), "resolve", "0.1.0", &guided);
        crate::profiles::fixture(&h.extensions_dir.join("loupe/0.3.0"), "loupe", "", false);
        std::fs::create_dir_all(h.extensions_dir.join("broken/0.1.0")).unwrap();
        std::fs::write(h.extensions_dir.join("broken/0.1.0/extension.toml"), "not toml [").unwrap();
        turn(&h.state_dir, "karpathy", false).unwrap(); // `pointman remove karpathy`
        write_json(&h.state_dir.join("extensions/failed.json"), &json!({"blender": {"0.2.0": "no answer in 30 s"}}))
            .unwrap();
        let rows = installed_list(&h);
        let shown: Vec<String> =
            rows.iter().map(|r| format!("{} {} {} {} {}", r.id, r.version, r.kind, r.on, r.dev)).collect();
        assert_eq!(
            shown,
            [
                "blender 0.1.0 process true false",
                "broken ? broken false false",
                "karpathy 0.2.0 behavior false false",
                "loupe 0.3.0 agent true false",
                "resolve 0.1.0 process true true"
            ]
        );
        assert_eq!(rows[0].failed["0.2.0"], "no answer in 30 s");
        let resolve = Manifest::load(&h.extensions_dir.join("resolve")).unwrap();
        assert_eq!(
            when_it_runs(&resolve, false),
            "the node starts it within 10 s (`pointman nodes list` says when it's running)"
        );
        let entry = |v: &str| ("Blender".to_string(), v.to_string());
        let latest = BTreeMap::from([("blender".to_string(), entry("0.2.0")), ("karpathy".into(), entry("0.2.0"))]);
        let col: Vec<String> = rows.iter().map(|r| latest_column(r, Some(&latest))).collect();
        assert_eq!(
            col,
            ["0.1.0 → 0.2.0", "not in core's catalogue", "up to date", "not in core's catalogue", "development copy"]
        );
        let kept = Row { want: Some("==0.1.0".into()), ..rows.into_iter().next().unwrap() };
        assert_eq!(latest_column(&kept, None), "(kept to ==0.1.0)");
        // only a profile's upgrades wait for an OK (AP6, MB-404)
        assert!(is_profile(&h.extensions_dir.join("loupe/0.3.0")));
        assert!(!is_profile(&h.extensions_dir.join("blender/0.1.0")) && !is_profile(&dir.join("gone")));
        std::fs::remove_dir_all(dir).ok();
    }

    /// A newer version of a profile core holds for an owner's OK (AP6, MB-404; thread 7431 [13468]): the newest in
    /// `pending` within the range kept to and newer than the one it'd be on, said with what it asks for.
    #[test]
    fn a_held_version_and_what_it_asks_for() {
        // ListPackageVersions' `versions`: the pending ones first, newer than every approved one
        let answer = json!([
            {"version": "0.5.0", "state": "STATE_PENDING", "added": {"capabilities": ["projects"]},
             "personaChanged": true},
            {"version": "0.4.0", "state": "STATE_PENDING",
             "added": {"dependencies": ["penpot", "figma"], "rules": ["Bash(npm:*)"]}},
            {"version": "../x", "state": "STATE_PENDING", "added": {}},
            {"version": "0.3.0", "state": "STATE_APPROVED"}, {"version": "0.2.0", "state": "STATE_APPROVED"}]);
        let answer = answer.as_array().unwrap();
        let h = held(answer, None, Some("0.3.0")).unwrap();
        assert_eq!(
            h.line("loupe"),
            "loupe 0.5.0 waits for approval: it asks for projects (capability), changes to its persona or skills"
        );
        let h = held(answer, Some(">=0.3,<0.5"), Some("0.3.0")).unwrap();
        assert_eq!(
            h.line("loupe"),
            "loupe 0.4.0 waits for approval: it asks for penpot (dependency), figma (dependency), Bash(npm:*) (rule)"
        );
        assert_eq!(h.said(), h.line("loupe").strip_prefix("loupe ").unwrap());
        // a range that leaves them out, one already as new, approved ones: none
        assert_eq!(held(answer, Some("==0.3.0"), Some("0.3.0")), None);
        assert_eq!(held(answer, None, Some("0.5.0")), None);
        assert_eq!(held(&answer[3..], None, Some("0.2.0")), None);
        // @latest is any range; nothing it asks for that's named: the plain line
        let bare = [json!({"version": "0.4.0", "state": "STATE_PENDING"})];
        assert_eq!(held(&bare, Some(""), None).unwrap().line("loupe"), "loupe 0.4.0 waits for approval");
    }

    #[test]
    fn a_development_copy_is_copied_in_and_turned_on() {
        let dir = scratch("dev");
        let h = here(&dir);
        let src = dir.join("src/mine");
        manifest(&src, "mine", "0.3.0", "[behavior]\nskill = \"SKILL.md\"\n");
        std::fs::write(src.join("SKILL.md"), "Be brief.").unwrap();
        std::fs::create_dir_all(src.join(".git")).unwrap();
        std::fs::create_dir_all(src.join("__pycache__")).unwrap();
        let (got, dest) = add_local(&h, &src).unwrap();
        assert_eq!(dest, h.extensions_dir.join("mine/0.3.0"));
        assert_eq!(added_line(&got.extension.name, got.version(), &["studio".into()]), "MINE 0.3.0 added on studio");
        assert!(notes_here(&got, &dest).unwrap().is_empty(), "a behaviour has no settings");
        assert_eq!(wanted(&h), ["mine"]);
        assert!(dest.join("SKILL.md").exists() && !dest.join(".git").exists() && !dest.join("__pycache__").exists());
        let again = add_local(&h, &dest).unwrap_err().to_string();
        assert!(again.ends_with("is already where mine 0.3.0 is installed"), "{again}");

        // a profile (AP1, MB-399): nothing to start, and its agents' wakes read it from where it went
        crate::profiles::fixture(&dir.join("src/loupe"), "loupe", "", true);
        let (got, dest) = add_local(&h, &dir.join("src/loupe")).unwrap();
        assert_eq!(
            when_it_runs(&got, false),
            "agents spawned from it here get its persona: /spawn <name> --profile <profile> in a channel"
        );
        let p = crate::profiles::load(&h.extensions_dir, &h.state_dir.join("extensions"), "loupe").unwrap();
        assert_eq!((p.version.as_str(), p.skills), ("0.3.0", Some(dest.join("skills"))));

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
    fn pointman_links_to_the_rust_build() {
        let bin = scratch("link");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(bin.join("pointman"), "#!python").unwrap();
        // no pointman-node here: `pointman` is left as it is
        assert!(!link_rust_cli(&bin).unwrap());
        assert_eq!(std::fs::read_to_string(bin.join("pointman")).unwrap(), "#!python");
        std::fs::write(bin.join("pointman-node"), "rust").unwrap();
        assert!(link_rust_cli(&bin).unwrap());
        assert!(is_rust_link(&bin.join("pointman")));
        assert_eq!(std::fs::read_to_string(bin.join("pointman")).unwrap(), "rust");
        // already: left as it is
        assert!(link_rust_cli(&bin).unwrap());
        // something else written over the link: it goes back
        std::fs::remove_file(bin.join("pointman")).unwrap();
        std::fs::write(bin.join("pointman"), "#!python").unwrap();
        assert!(!is_rust_link(&bin.join("pointman")));
        assert!(link_rust_cli(&bin).unwrap() && is_rust_link(&bin.join("pointman")));
        assert!(!bin.join(".pointman.new").exists());
        std::fs::remove_dir_all(bin).ok();
    }

    #[test]
    fn the_node_service_here() {
        let home = scratch("services");
        // none installed: nothing to restart
        assert!(node_service(&home).is_none());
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
            let service = node_service(&home).unwrap();
            assert_eq!(service.runs.as_deref(), Some(Path::new("/Users/x/.local/bin/mb-node")));
            assert_eq!(service.restart[..3], ["launchctl", "kickstart", "-k"]);
        } else {
            let units = home.join(".config/systemd/user");
            std::fs::create_dir_all(&units).unwrap();
            std::fs::write(
                units.join("pointman-rust-node.service"),
                "[Service]\nExecStart=%h/.local/bin/pointman-node run\n",
            )
            .unwrap();
            let service = node_service(&home).unwrap();
            assert_eq!(service.restart, ["systemctl", "--user", "restart", "pointman-rust-node"]);
            assert_eq!(service.runs, Some(home.join(".local/bin/pointman-node")));
        }
        std::fs::remove_dir_all(home).ok();
    }

    #[test]
    fn small_things_as_python_says_them() {
        assert_eq!(repr("a'b\"c\\"), "'a\\'b\"c\\\\'");
        assert_eq!(first7("ccccccccccc"), "ccccccc");
        assert_eq!(first7("?"), "?");
        // James, thread 649 [12177]: one line, people-first
        let nodes = |n: &[&str]| n.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert_eq!(
            added_line("Camera", "0.1.0", &nodes(&["mac-m4", "nixos"])),
            "Camera 0.1.0 added on mac-m4 and nixos"
        );
        assert_eq!(added_line("Camera", "0.1.0", &nodes(&["a", "b", "c"])), "Camera 0.1.0 added on a, b and c");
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
