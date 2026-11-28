//! The MCP servers this machine's agents use (health.py's `mcp_parts` and `_fix_server`): Claude Code's
//! (user scope, and the agents' folders'), Codex's and Gemini CLI's, and the person's claude.ai
//! connectors (connectors.py's `states`).
//!
//! - **Parts:** each server as its harness starts it, the board's own left out (the node reports itself
//!   and its extensions). Claude Code holds its OAuth servers' sign-ins, so `claude mcp get` says whether
//!   one is signed in, run from the folder it's set for; Codex says so in `codex mcp list --json`; Gemini
//!   CLI can't without connecting, so its are `unknown`. One pinned to a version (`npx pkg@1.2`,
//!   `uvx pkg==1.2`) needs an update when its registry has a newer one.
//! - **Fixes:** auth says how to sign in on this machine; update moves the pin where the harness keeps it
//!   (Claude Code's through `claude mcp`, since every session rewrites ~/.claude.json; Codex's
//!   config.toml and Gemini's settings.json edited in place, the rest of each kept). A connector is
//!   connected again on claude.ai.
//! - **Not here yet:** a sign-in from the apps, by moving a server behind the node or pointing it at an
//!   extension that serves it (mcp_move, MB-49), a follow-up now the Rust host runs MCP extensions
//!   (MB-352); until then auth says how to sign in on the machine.

use std::collections::HashSet;
use std::io::Write;
#[cfg(unix)]
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::LazyLock;
use std::time::Duration;

use regex::Regex;
use serde_json::{json, Map, Value};

use super::common::{argv, newer, Env, Fixed, Part, Ran, RunError, ACTIONS};
use crate::connectors::{is_connector, PREFIX};

/// `claude mcp get`s at once: each starts its server, or connects to it.
const AT_ONCE: usize = 4;
/// Where a person connects a claude.ai connector again (core's mcp_access.CONNECT_URL).
const CONNECT_URL: &str = "https://claude.ai/settings/connectors";

static NPM_PIN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(@?[^@\s]+)(@)(\d[\w.+-]*)$").unwrap());
static PYPI_PIN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^([A-Za-z0-9_.-]+)(==|@)(\d[\w.+-]*)$").unwrap());

/// One server in a harness's config (health.py's dicts).
#[derive(Clone, Debug)]
struct Server {
    id: String,
    name: String,
    /// As Claude Code's config has it: `{command, args}` or `{url}`.
    server: Value,
    /// claude, codex or gemini.
    harness: &'static str,
    /// Where its harness starts it from: home, or the agent folder it's set for.
    cwd: PathBuf,
    /// The file it's set in, as people read it (`~/.claude.json`).
    file: String,
    /// That file (Codex's and Gemini's are edited here).
    path: PathBuf,
    /// Claude Code's scope: user, local or project.
    scope: &'static str,
    /// Codex's: whether it's turned on, why not, and its sign-in (`auth_status`).
    enabled: bool,
    off_why: Option<String>,
    auth: Option<String>,
}

impl Server {
    fn new(
        id: String,
        name: &str,
        server: &Value,
        harness: &'static str,
        cwd: PathBuf,
        path: PathBuf,
        file: String,
    ) -> Server {
        Server {
            id,
            name: name.into(),
            server: server.clone(),
            harness,
            cwd,
            file,
            path,
            scope: "user",
            enabled: true,
            off_why: None,
            auth: None,
        }
    }
}

fn harness_name(harness: &str) -> &'static str {
    match harness {
        "codex" => "Codex",
        "gemini" => "Gemini CLI",
        _ => "Claude Code",
    }
}

// ------------------------------------------------------------------------------- reading configs

/// A config file, read with a limit: agents' folders can be ones macOS guards (~/Documents), and one that doesn't
/// answer is left out of this check rather than holding it up (guarded.rs, MB-612; patchbay, thread 1018 [18801]).
fn read_json(path: &Path) -> Option<Value> {
    let p = path.to_path_buf();
    let read = move || serde_json::from_str(&std::fs::read_to_string(&p).ok()?).ok();
    crate::guarded::look(&format!("file {}", path.display()), path.parent().unwrap_or(path), crate::guarded::WAIT, read)
        .flatten()
}

/// A config's `mcpServers`, each `(name, server)`.
fn servers_in(d: Option<&Value>) -> impl Iterator<Item = (&String, &Value)> {
    d.and_then(|d| d.get("mcpServers")).and_then(Value::as_object).into_iter().flatten()
}

fn word(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        v => v.to_string(),
    }
}

/// The program a server starts, by its file name.
fn command(server: &Value) -> String {
    let c = word(&server["command"]);
    Path::new(&c).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

fn args_of(server: &Value) -> Vec<String> {
    server["args"].as_array().map(|a| a.iter().map(word).collect()).unwrap_or_default()
}

/// The board's own servers (`pointman mcp`, `pointman channel`, or `mb …` before it moved) and an
/// extension's (`pointman mcp --server x`): the node reports those as itself and its extensions.
fn ours(server: &Value) -> bool {
    matches!(command(server).as_str(), "pointman" | "pointman-node" | "mb" | "mb-node")
        && matches!(args_of(server).first().map(String::as_str), Some("mcp" | "channel"))
}

/// Where a server's version is pinned (health.py's `_pin`).
#[derive(Debug, PartialEq)]
struct Pin {
    /// Its argument's index.
    at: usize,
    /// npm or pypi.
    registry: &'static str,
    package: String,
    /// `@`, or `==` for PyPI's.
    sep: String,
    version: String,
}

/// A stdio server started by npx or uvx at a fixed version. One started without a version runs the
/// newest each time, so there's nothing to update.
fn pin(server: &Value) -> Option<Pin> {
    let cmd = command(server);
    let args = args_of(server);
    let found = |at: usize, registry: &'static str, re: &Regex, arg: &str| {
        re.captures(arg).map(|c| Pin { at, registry, package: c[1].into(), sep: c[2].into(), version: c[3].into() })
    };
    match cmd.as_str() {
        "npx" | "bunx" | "pnpx" => {
            let i = args.iter().position(|a| !a.starts_with('-'))?;
            found(i, "npm", &NPM_PIN, &args[i])
        }
        "uvx" | "pipx" => {
            let skip = usize::from(cmd == "pipx" && args.first().is_some_and(|a| a == "run"));
            let rest = &args[skip..];
            let i = rest[..rest.len().saturating_sub(1)]
                .iter()
                .position(|a| a == "--from")
                .map(|i| i + 1)
                .or_else(|| rest.iter().position(|a| !a.starts_with('-')))?;
            found(skip + i, "pypi", &PYPI_PIN, &rest[i])
        }
        _ => None,
    }
}

/// The same server, pinned to another version (only its package's argument changes).
fn repinned(server: &Value, pin: &Pin, version: &str) -> Value {
    let mut s = server.clone();
    if let Some(a) = s.get_mut("args").and_then(Value::as_array_mut).and_then(|a| a.get_mut(pin.at)) {
        *a = Value::String(format!("{}{}{version}", pin.package, pin.sep));
    }
    s
}

/// `claude mcp get`'s "Status:" line, as (state, needs, why).
fn read_status(text: &str) -> (&'static str, Vec<&'static str>, Option<String>) {
    let line = text
        .lines()
        .find(|l| l.trim().starts_with("Status:"))
        .and_then(|l| l.split_once(':'))
        .map(|(_, rest)| rest.trim())
        .unwrap_or("");
    let words = line.trim_start_matches(|c: char| "✔✓✗✘!⚠⏸ \u{fe0f}".contains(c)).trim().to_string();
    let low = line.to_lowercase();
    if line.is_empty() {
        ("unknown", vec![], Some("Claude Code didn't say".into()))
    } else if low.contains("auth") {
        ("failing", vec!["auth"], Some(words))
    } else if low.contains("pending approval") {
        ("unknown", vec![], Some("waiting to be approved in that folder".into()))
    } else if line.starts_with(['✔', '✓']) || low == "connected" {
        ("ok", vec![], None)
    } else {
        ("failing", vec![], Some(words))
    }
}

/// The connectors in `claude mcp list`'s output and whether each is connected (connectors.py's
/// `read_states`): `claude.ai Google Drive: https://… - ✓ Connected`, or `! Needs authentication`.
fn read_connectors(text: &str) -> Vec<(String, bool)> {
    let mut out: Vec<(String, bool)> = vec![];
    for line in text.lines() {
        let name = line.split(':').next().unwrap_or_default().trim();
        if is_connector(name) && !out.iter().any(|(n, _)| n == name) {
            out.push((name.to_string(), line.contains(['✓', '✔'])));
        }
    }
    out
}

/// `codex mcp list --json`: each server as Claude Code's config would have it (`{command, args}` or
/// `{url}`), whether it's on, and whether its sign-in is there.
fn read_codex(text: &str, env: &Env) -> Vec<Server> {
    let got: Value = serde_json::from_str(text).unwrap_or(Value::Null);
    let mut out = vec![];
    for s in got.as_array().into_iter().flatten() {
        let (Some(t), Some(name)) = (s["transport"].as_object(), s["name"].as_str()) else { continue };
        let server = match t.get("url").filter(|u| u.as_str().is_some_and(|u| !u.is_empty())) {
            Some(url) => json!({"url": url}),
            None => json!({"command": t.get("command"),
                           "args": t.get("args").filter(|a| a.is_array()).cloned().unwrap_or_else(|| json!([]))}),
        };
        if ours(&server) {
            continue;
        }
        let (id, file) = (format!("mcp/codex/{name}"), env.tilde(&env.codex_config));
        let mut got = Server::new(id, name, &server, "codex", env.home.clone(), env.codex_config.clone(), file);
        got.enabled = s["enabled"] != false;
        got.off_why = s["disabled_reason"].as_str().filter(|w| !w.is_empty()).map(str::to_string);
        got.auth = s["auth_status"].as_str().map(str::to_string);
        out.push(got);
    }
    out
}

// ------------------------------------------------------------------------------- each harness's servers

/// The agents' folders that are there, each once.
fn folders(env: &Env) -> Vec<PathBuf> {
    let mut seen = HashSet::new();
    let mut out = vec![];
    for f in &env.folders {
        let f = match f.strip_prefix("~") {
            Ok(rest) => env.home.join(rest),
            Err(_) => f.clone(),
        };
        if f.is_dir() && seen.insert(f.canonicalize().unwrap_or_else(|_| f.clone())) {
            out.push(f);
        }
    }
    out
}

/// Claude Code's servers this machine's agents start: user scope, and each agent folder's own (`claude
/// mcp add --scope local`, kept in ~/.claude.json, or the folder's .mcp.json; local wins).
fn claude_servers(env: &Env) -> Vec<Server> {
    let Some(d) = read_json(&env.claude_json) else { return vec![] };
    let user = d.get("mcpServers").and_then(Value::as_object);
    let mut out: Vec<Server> = servers_in(Some(&d))
        .filter(|(_, s)| s.is_object() && !ours(s))
        .map(|(n, s)| {
            let file = "~/.claude.json".to_string();
            Server::new(format!("mcp/{n}"), n, s, "claude", env.home.clone(), env.claude_json.clone(), file)
        })
        .collect();
    let projects = d.get("projects").and_then(Value::as_object);
    for folder in folders(env) {
        let real = folder.canonicalize().unwrap_or_else(|_| folder.clone());
        let keys = [real.to_string_lossy().into_owned(), folder.to_string_lossy().into_owned()];
        let local = keys.iter().find_map(|k| projects?.get(k).filter(|v| v.as_object().is_some_and(|o| !o.is_empty())));
        let project = read_json(&folder.join(".mcp.json"));
        let project_file = format!("{}/.mcp.json", env.tilde(&folder));
        // each name once, in the order first set: the folder's .mcp.json, then its local scope over it
        let mut here: Vec<(&String, &Value, String, PathBuf)> = vec![];
        let set = servers_in(project.as_ref()).map(|(n, s)| (n, s, project_file.clone(), folder.join(".mcp.json")));
        let locals = servers_in(local).map(|(n, s)| (n, s, "~/.claude.json".to_string(), env.claude_json.clone()));
        for h in set.chain(locals) {
            match here.iter_mut().find(|x| x.0 == h.0) {
                Some(x) => *x = h,
                None => here.push(h),
            }
        }
        for (n, s, file, path) in here {
            if !s.is_object() || ours(s) || user.and_then(|u| u.get(n)) == Some(s) {
                continue;
            }
            let id = format!("mcp/{n}@{}", env.tilde(&folder));
            let mut got = Server::new(id, n, s, "claude", folder.clone(), path, file);
            got.scope = if got.file.ends_with(".mcp.json") { "project" } else { "local" };
            out.push(got);
        }
    }
    out
}

/// Codex's servers as it reads its own config, with whether each OAuth one is signed in: Codex keeps
/// those sign-ins, so only it can say.
fn codex_servers(env: &Env) -> Vec<Server> {
    let Some(codex) = env.find("codex").filter(|c| c.exists()) else { return vec![] };
    match env.run(&argv(&codex, &["mcp", "list", "--json"]), Some(&env.home), Duration::from_secs(30)) {
        Ok(r) => read_codex(if r.ok() { &r.stdout } else { "" }, env),
        Err(e) => {
            tracing::warn!("health: listing codex's MCP servers failed: {e}");
            vec![]
        }
    }
}

/// Gemini CLI's servers: its user settings' and each agent folder's .gemini/settings.json. Only their
/// config: Gemini can't say whether one is signed in without connecting to it.
fn gemini_servers(env: &Env) -> Vec<Server> {
    let mut out = vec![];
    let mut user = Map::new();
    let files = std::iter::once((None, env.gemini_settings.clone()))
        .chain(folders(env).into_iter().map(|f| (Some(f.clone()), f.join(".gemini/settings.json"))));
    for (folder, path) in files {
        let Some(d) = read_json(&path) else { continue };
        for (n, s) in servers_in(Some(&d)) {
            if !s.is_object() || ours(s) || (folder.is_some() && user.get(n) == Some(s)) {
                continue;
            }
            if folder.is_none() {
                user.insert(n.clone(), s.clone());
            }
            let id = match &folder {
                Some(f) => format!("mcp/gemini/{n}@{}", env.tilde(f)),
                None => format!("mcp/gemini/{n}"),
            };
            let cwd = folder.clone().unwrap_or_else(|| env.home.clone());
            out.push(Server::new(id, n, s, "gemini", cwd, path.clone(), env.tilde(&path)));
        }
    }
    out
}

// ------------------------------------------------------------------------------- parts

/// `mcp/<name>`, `mcp/<name>@<folder>`, `mcp/codex/<name>`, `mcp/gemini/<name>[@<folder>]`, and
/// `mcp/claude.ai <Connector>`.
pub fn parts(env: &Env) -> Vec<Part> {
    let mut out = vec![];
    let claude = env.claude.as_ref().filter(|c| c.exists());
    if let Some(claude) = claude {
        out.extend(each(&claude_servers(env), |s| server_part(env, claude, s)));
    }
    out.extend(codex_servers(env).iter().map(|s| codex_part(env, s)));
    out.extend(gemini_servers(env).iter().map(|s| config_part(env, s, "unknown", vec![], None)));
    if let Some(claude) = claude {
        out.extend(connector_parts(env, claude));
    }
    out
}

/// f on each item, AT_ONCE at a time, the answers in the items' order.
fn each<T: Sync, R: Send>(items: &[T], f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let next = AtomicUsize::new(0);
    let mut got: Vec<(usize, R)> = std::thread::scope(|scope| {
        let threads: Vec<_> = (0..AT_ONCE.min(items.len()))
            .map(|_| {
                scope.spawn(|| {
                    let mut mine = vec![];
                    loop {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        let Some(item) = items.get(i) else { break mine };
                        mine.push((i, f(item)));
                    }
                })
            })
            .collect();
        threads.into_iter().flat_map(|t| t.join().unwrap_or_default()).collect()
    });
    got.sort_by_key(|g| g.0);
    got.into_iter().map(|g| g.1).collect()
}

/// A server's part, and whether its pinned version is behind its registry's newest.
fn part(env: &Env, s: &Server, name: String, state: &str, mut needs: Vec<&str>, mut why: Option<String>) -> Part {
    let (mut version, mut latest) = (None, None);
    if let Some(p) = pin(&s.server) {
        latest = env.registry.latest(p.registry, &p.package);
        if newer(latest.as_deref(), Some(&p.version)) {
            needs.push("update");
            let out = latest.as_deref().unwrap_or_default();
            let behind = format!("pinned to {}@{} in {}; {out} is out", p.package, p.version, s.file);
            why = Some(match why.filter(|w| !w.is_empty()) {
                Some(w) => format!("{w}; {behind}"),
                None => behind,
            });
        }
        version = Some(p.version);
    }
    Part::new(&s.id, "mcp").name(name).version(version).latest(latest).state(state).needs(&needs).why(why)
}

/// ` in <folder>` for a server set for an agent folder, so it's signed in where it's used.
fn where_(env: &Env, s: &Server) -> String {
    if s.cwd == env.home {
        String::new()
    } else {
        format!(" in {}", env.tilde(&s.cwd))
    }
}

/// Claude Code holds the sign-ins for its OAuth servers, so only it can say whether one is signed in:
/// `claude mcp get` checks one the way a session would connect.
fn server_part(env: &Env, claude: &Path, s: &Server) -> Part {
    let ran = env.run(&argv(claude, &["mcp", "get", &s.name]), Some(&s.cwd), Duration::from_secs(90));
    let (state, needs, mut why) = match ran {
        Ok(r) => read_status(&r.stdout),
        Err(RunError::TimedOut) => ("failing", vec![], Some("no answer in 90 s".into())),
        Err(e) => ("unknown", vec![], Some(e.to_string())),
    };
    if needs.contains(&"auth") {
        why =
            Some(format!("sign in on {}: run /mcp in Claude Code{} and pick {}", env.machine, where_(env, s), s.name));
    }
    part(env, s, s.name.clone(), state, needs, why)
}

fn codex_part(env: &Env, s: &Server) -> Part {
    if !s.enabled {
        let why = s.off_why.clone().unwrap_or_else(|| "turned off in Codex's config".into());
        return config_part(env, s, "stopped", vec![], Some(why));
    }
    match s.auth.as_deref() {
        Some("not_logged_in") => {
            let why = format!("sign in on {}: run `codex mcp login {}`", env.machine, s.name);
            config_part(env, s, "failing", vec!["auth"], Some(why))
        }
        // signed in (OAuth or a bearer token), or a stdio server Codex doesn't check without starting it
        Some("o_auth" | "bearer_token") => config_part(env, s, "ok", vec![], None),
        _ => config_part(env, s, "unknown", vec![], None),
    }
}

/// A Codex or Gemini server's part: what its harness says, named for it.
fn config_part(env: &Env, s: &Server, state: &str, needs: Vec<&str>, why: Option<String>) -> Part {
    let title = if s.harness == "codex" { "Codex" } else { "Gemini" };
    part(env, s, format!("{} ({title})", s.name), state, needs, why)
}

/// The person's claude.ai connectors, as Claude Code lists them here: core then knows them when an
/// agent asks for one, and the apps show one that needs connecting again.
fn connector_parts(env: &Env, claude: &Path) -> Vec<Part> {
    let text = match env.run(&argv(claude, &["mcp", "list"]), Some(&env.home), Duration::from_secs(90)) {
        Ok(r) if r.ok() => r.stdout,
        Ok(r) => {
            tracing::warn!("health: `claude mcp list` exited {:?}", r.code);
            return vec![];
        }
        Err(e) => {
            tracing::warn!("health: `claude mcp list` failed: {e}");
            return vec![];
        }
    };
    read_connectors(&text)
        .into_iter()
        .map(|(name, ok)| {
            let needs: &[&str] = if ok { &[] } else { &["auth"] };
            Part::new(format!("mcp/{name}"), "mcp")
                .name(name)
                .state(if ok { "ok" } else { "failing" })
                .needs(needs)
                .why((!ok).then(|| "connect it again on claude.ai: Settings › Connectors".to_string()))
        })
        .collect()
}

// ------------------------------------------------------------------------------- fixes

/// `health.fix` for an `mcp/…` part: auth (how to sign in) or update (its pinned version).
/// `person`: who asked, for a sign-in from the apps once MB-49's move is here.
pub fn fix(env: &Env, pid: &str, action: &str, _person: Option<&str>) -> Fixed {
    if !ACTIONS.contains(&action) {
        return Err(format!("no action '{action}': update, auth or restart"));
    }
    let harness = if pid.starts_with("mcp/codex/") {
        "codex"
    } else if pid.starts_with("mcp/gemini/") {
        "gemini"
    } else {
        "claude"
    };
    let found = match harness {
        "codex" => codex_servers(env),
        "gemini" => gemini_servers(env),
        _ => claude_servers(env),
    };
    let name = pid.strip_prefix("mcp/").unwrap_or(pid);
    let Some(s) = found.into_iter().find(|s| s.id == pid) else {
        if harness == "claude" && is_connector(name) {
            return connector_fix(env, name, action);
        }
        return Err(format!("no MCP server '{name}' in {}'s config on {}", harness_name(harness), env.machine));
    };
    match action {
        "auth" => {
            let (w, n) = (where_(env, &s), &s.name);
            let how = match harness {
                "codex" => format!("run `codex mcp login {n}`"),
                "gemini" => format!("run /mcp auth {n} in Gemini CLI{w}"),
                _ => format!("run /mcp in Claude Code{w} and pick {n}"),
            };
            Ok((format!("Sign in on {}: {how}", env.machine), Some(json!({"on_machine": env.machine}))))
        }
        "restart" => Err(format!(
            "nothing to restart: each session starts its own {}, so a fix counts from the next session",
            s.name
        )),
        _ => update(env, &s),
    }
}

/// A claude.ai connector is the person's, connected on claude.ai: nothing on this machine to change.
fn connector_fix(env: &Env, name: &str, action: &str) -> Fixed {
    if action != "auth" {
        return Err(format!("{name} is a claude.ai connector: nothing to {action} on {}", env.machine));
    }
    let short = name.strip_prefix(PREFIX).unwrap_or(name);
    Ok((format!("Connect {short} again on claude.ai: Settings › Connectors"), Some(json!({"url": CONNECT_URL}))))
}

fn update(env: &Env, s: &Server) -> Fixed {
    let Some(p) = pin(&s.server) else {
        return Err(format!("{} isn't pinned to a version: each session starts the newest", s.name));
    };
    let Some(latest) = env.registry.latest(p.registry, &p.package).filter(|l| newer(Some(l), Some(&p.version))) else {
        return Ok((format!("{} stays at {}@{}: nothing newer is out", s.name, p.package, p.version), None));
    };
    let server = repinned(&s.server, &p, &latest);
    match s.harness {
        "codex" => repin_codex(env, s, &p, &server)?,
        "gemini" => repin_gemini(s, &server)?,
        _ => repin_claude(env, s, &server)?,
    }
    Ok((
        format!("{}: {} {} → {latest} in {}, from each session that starts now", s.name, p.package, p.version, s.file),
        Some(json!({"version": latest})),
    ))
}

/// Through Claude Code itself: every session rewrites ~/.claude.json, so only Claude Code's own writer is
/// safe to change it with. Removed, then added back with the new version (or as it was, if that fails).
fn repin_claude(env: &Env, s: &Server, server: &Value) -> Result<(), String> {
    let Some(claude) = env.claude.as_ref().filter(|c| c.exists()) else {
        return Err(format!("claude isn't installed on {}", env.machine));
    };
    let mcp = |rest: &[&str]| env.run(&argv(claude, rest), Some(&s.cwd), Duration::from_secs(60));
    let said = |r: Result<Ran, RunError>| match r {
        Ok(r) => r.tail(300),
        Err(e) => e.to_string(),
    };
    match mcp(&["mcp", "remove", &s.name, "-s", s.scope]) {
        Ok(r) if r.ok() => {}
        r => return Err(format!("`claude mcp remove` failed: {}", said(r))),
    }
    let add = |v: &Value| mcp(&["mcp", "add-json", &s.name, &v.to_string(), "-s", s.scope]);
    match add(server) {
        Ok(r) if r.ok() => Ok(()),
        r => {
            let _ = add(&s.server); // as it was
            Err(format!("`claude mcp add-json` failed: {}", said(r)))
        }
    }
}

/// Codex's config.toml with only the pinned argument changed: its comments and the rest stay as they were.
fn repin_codex(env: &Env, s: &Server, p: &Pin, server: &Value) -> Result<(), String> {
    let path = &env.codex_config;
    let by_hand =
        || format!("{} isn't set in {} as Codex lists it: change its version by hand", s.name, env.tilde(path));
    let text = std::fs::read_to_string(path).map_err(|_| by_hand())?;
    let mut doc: toml_edit::DocumentMut = text.parse().map_err(|_| by_hand())?;
    let args = doc
        .get_mut("mcp_servers")
        .and_then(|t| t.as_table_like_mut())
        .and_then(|t| t.get_mut(&s.name))
        .and_then(|t| t.as_table_like_mut())
        .and_then(|t| t.get_mut("args"))
        .and_then(|a| a.as_array_mut())
        .ok_or_else(by_hand)?;
    let set: Vec<String> =
        args.iter().map(|a| a.as_str().map(str::to_string).unwrap_or_else(|| a.to_string())).collect();
    if set != args_of(&s.server) {
        return Err(by_hand());
    }
    args.replace(p.at, word(&server["args"][p.at]));
    write(path, &doc.to_string())
}

/// A Gemini settings.json, its keys kept in order; only while the server is as it was read.
fn repin_gemini(s: &Server, server: &Value) -> Result<(), String> {
    let changed = || format!("{} changed in {} since it was read: check again", s.name, s.file);
    let mut doc = read_json(&s.path).ok_or_else(changed)?;
    let entry =
        doc.get_mut("mcpServers").and_then(|m| m.get_mut(&s.name)).filter(|e| **e == s.server).ok_or_else(changed)?;
    *entry = server.clone();
    let text = serde_json::to_string_pretty(&doc).map_err(|e| e.to_string())? + "\n";
    write(&s.path, &text)
}

/// Replace a config file in one step, keeping its mode (health.py's `_write`). A symlink (dotfiles)
/// stays one: the file it points to is the one replaced.
#[cfg(unix)]
fn write(path: &Path, text: &str) -> Result<(), String> {
    let real = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let name = real.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let tmp = real.with_file_name(format!(".{name}.{}.tmp", std::process::id()));
    let mode = std::fs::metadata(&real).map(|m| m.permissions().mode() & 0o777).unwrap_or(0o600);
    let wrote = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&tmp)
        .and_then(|mut f| {
            f.write_all(text.as_bytes())?;
            f.sync_all()
        })
        .and_then(|_| std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(mode)))
        .and_then(|_| std::fs::rename(&tmp, &real));
    if let Err(e) = wrote {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("writing {}: {e}", real.display()));
    }
    Ok(())
}

/// Windows: the file keeps its mode, and owner-only files aren't there yet (MB-361).
#[cfg(windows)]
fn write(path: &Path, _text: &str) -> Result<(), String> {
    Err(crate::compat::not_yet(&format!("writing {} owner-only", path.display())).to_string())
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};

    use super::super::common::{test_env, Fake, Runner};
    use super::*;

    const GITHUB_6: &str = "@modelcontextprotocol/server-github@0.6.2";

    fn latest() -> Value {
        json!({"https://registry.npmjs.org/@modelcontextprotocol/server-github/latest": {"version": "0.7.0"},
               "https://pypi.org/pypi/mcp-server-time/json": {"info": {"version": "2.0.1"}}})
    }

    /// Fake, with where each call ran from (`claude mcp get <name>` only: the checks run side by side).
    struct Here(Fake, Mutex<Vec<(String, Option<PathBuf>)>>);

    impl Runner for Here {
        fn run(&self, argv: &[String], cwd: Option<&Path>, timeout: Duration) -> Result<Ran, RunError> {
            if argv[1..].starts_with(&["mcp".to_string(), "get".to_string()]) {
                let line = format!("claude mcp get {}", argv[3..].join(" "));
                self.1.lock().unwrap().push((line, cwd.map(Path::to_path_buf)));
            }
            self.0.run(argv, cwd, timeout)
        }
    }

    fn get(name: &str, status: &str) -> (String, i32, String) {
        (
            format!("claude mcp get {name}"),
            0,
            format!("{name}:\n  Scope: User config\n  Status: {status}\n  Type: http\n"),
        )
    }

    /// A machine as health.py's tests have it: github pinned in user scope, notion local and spark in
    /// .mcp.json for the folder ~/spark (listed twice, and one that's missing), and the board's own.
    fn machine(tag: &str, more: &[(&str, i32, &str)]) -> (Env, Arc<Here>, PathBuf) {
        let mut answers: Vec<(String, i32, String)> = vec![
            get("github", "✔ Connected"),
            get("notion", "! Needs authentication"),
            get("spark", "✗ Failed to connect"),
            (
                "claude mcp list".into(),
                0,
                "Checking MCP server health…\n\nclaude.ai Google Drive: https://x/mcp - ✓ Connected\n\
                 claude.ai Notion: https://x/mcp - ! Needs authentication\ngithub: npx -y x - ✓ Connected\n"
                    .into(),
            ),
            ("claude mcp".into(), 0, String::new()),
        ];
        answers.extend(more.iter().map(|(k, c, o)| (k.to_string(), *c, o.to_string())));
        let refs: Vec<(&str, i32, &str)> = answers.iter().map(|(k, c, o)| (k.as_str(), *c, o.as_str())).collect();
        let runner = Arc::new(Here(Fake::new(&refs), Mutex::new(vec![])));
        let mut env = test_env(tag, runner.clone(), &["claude", "codex"], latest());
        let project = env.home.join("spark");
        std::fs::create_dir_all(&project).unwrap();
        let mcp_json = json!({"mcpServers": {"spark": {"type": "http", "url": "https://spark.example/mcp"},
                                             "message-board": {"command": "/x/mb", "args": ["mcp"]}}});
        std::fs::write(project.join(".mcp.json"), mcp_json.to_string()).unwrap();
        let key = project.canonicalize().unwrap().to_string_lossy().into_owned();
        let claude_json = json!({
            "mcpServers": {"github": {"command": "npx", "args": ["-y", GITHUB_6]},
                           "message-board": {"command": "/Users/x/.local/bin/mb", "args": ["mcp"]},
                           "board-channel": {"command": "/Users/x/.local/bin/pointman", "args": ["channel"]}},
            "projects": {key: {"mcpServers": {"notion": {"type": "http", "url": "https://n.example"}}}}});
        std::fs::write(&env.claude_json, claude_json.to_string()).unwrap();
        env.folders = vec![project.clone(), project.clone(), env.home.join("missing")];
        (env, runner, project)
    }

    fn by_id(parts: &[Part]) -> HashMap<String, Part> {
        parts.iter().map(|p| (p.id.clone(), p.clone())).collect()
    }

    fn ids<'a>(got: &'a HashMap<String, Part>, only: &str) -> Vec<&'a str> {
        let mut ids: Vec<&str> = got.keys().map(String::as_str).filter(|i| i.starts_with(only)).collect();
        ids.sort();
        ids
    }

    #[test]
    fn helpers() {
        let p = pin(&json!({"command": "npx", "args": ["-y", "@a/b@1.2.0"]})).unwrap();
        assert_eq!((p.registry, p.package.as_str(), p.version.as_str()), ("npm", "@a/b", "1.2.0"));
        let p = pin(&json!({"command": "/usr/bin/uvx", "args": ["--from", "mcp-x==0.3", "mcp-x"]})).unwrap();
        assert_eq!((p.at, p.registry, p.package.as_str(), p.version.as_str()), (1, "pypi", "mcp-x", "0.3"));
        assert_eq!(pin(&json!({"command": "npx", "args": ["-y", "@a/b"]})), None);
        assert_eq!(pin(&json!({"url": "https://x"})), None);
        let s = json!({"command": "npx", "args": ["-y", "@a/b@1.2.0", "--x"]});
        assert_eq!(repinned(&s, &pin(&s).unwrap(), "1.3.0")["args"], json!(["-y", "@a/b@1.3.0", "--x"]));
        let s = json!({"command": "pipx", "args": ["run", "--from", "mcp-x==0.3", "mcp-x"]});
        assert_eq!(repinned(&s, &pin(&s).unwrap(), "0.4")["args"], json!(["run", "--from", "mcp-x==0.4", "mcp-x"]));
        let env = test_env("mcp-helpers", Arc::new(Fake::new(&[])), &[], json!({}));
        assert!(read_codex("not json", &env).is_empty());
        assert_eq!(read_status("x:\n  Status: ✔ Connected\n"), ("ok", vec![], None));
        assert_eq!(
            read_status("  Status: ! Needs authentication"),
            ("failing", vec!["auth"], Some("Needs authentication".into()))
        );
        assert_eq!(read_status("  Status: ⏸ Pending approval").0, "unknown");
        assert_eq!(read_status("  Status: ✗ Failed to connect"), ("failing", vec![], Some("Failed to connect".into())));
        assert_eq!(read_status("nothing"), ("unknown", vec![], Some("Claude Code didn't say".into())));
        assert!(ours(&json!({"command": "/a/mb", "args": ["mcp", "--server", "spacesheep"]})));
        assert!(ours(&json!({"command": "/a/pointman-node", "args": ["channel"]})));
        assert!(!ours(&json!({"command": "npx", "args": ["mb"]})));
        assert_eq!(
            read_connectors(
                "claude.ai Docs: https://d - ✓ Connected\nclaude.ai Drive: https://g - ! Needs authentication\n\
                 claude.ai Docs: again - ✗\nspacesheep: https://s - ✓ Connected\n"
            ),
            vec![("claude.ai Docs".into(), true), ("claude.ai Drive".into(), false)]
        );
    }

    #[test]
    fn a_check_lists_every_server_and_what_it_needs() {
        let (env, runner, project) = machine("mcp-check", &[]);
        let got = by_id(&parts(&env));
        assert_eq!(
            ids(&got, ""),
            [
                "mcp/claude.ai Google Drive",
                "mcp/claude.ai Notion",
                "mcp/github",
                "mcp/notion@~/spark",
                "mcp/spark@~/spark"
            ]
        );
        let github = &got["mcp/github"];
        assert_eq!((github.version.as_deref(), github.latest.as_deref()), (Some("0.6.2"), Some("0.7.0")));
        assert_eq!(github.needs, ["update"]);
        assert!(github
            .why
            .as_ref()
            .unwrap()
            .contains(&format!("pinned to {GITHUB_6} in ~/.claude.json; 0.7.0 is out")));
        let notion = &got["mcp/notion@~/spark"];
        assert_eq!(notion.needs, ["auth"]);
        assert_eq!(
            notion.why.as_deref(),
            Some("sign in on studio: run /mcp in Claude Code in ~/spark and pick notion")
        );
        let spark = &got["mcp/spark@~/spark"];
        assert_eq!((spark.state.as_str(), spark.why.as_deref()), ("failing", Some("Failed to connect")));
        assert_eq!(got["mcp/claude.ai Google Drive"].state, "ok");
        let lapsed = &got["mcp/claude.ai Notion"];
        assert_eq!(lapsed.needs, ["auth"]);
        assert_eq!(
            (lapsed.name.as_deref(), lapsed.why.as_deref()),
            (Some("claude.ai Notion"), Some("connect it again on claude.ai: Settings › Connectors"))
        );
        // each server checked once, from where it's set: a folder's from the folder
        let mut gets: Vec<(String, Option<PathBuf>)> = runner.1.lock().unwrap().clone();
        gets.sort();
        assert_eq!(
            gets,
            [
                ("claude mcp get github".to_string(), Some(env.home.clone())),
                ("claude mcp get notion".to_string(), Some(project.clone())),
                ("claude mcp get spark".to_string(), Some(project.clone())),
            ]
        );
        assert!(runner.0.calls().iter().any(|c| c == "codex mcp list --json"));
    }

    #[test]
    fn a_server_that_doesnt_answer_and_a_machine_without_claude() {
        let (mut env, _, _) = machine("mcp-slow", &[]);
        let mut fake = Fake::new(&[("claude mcp list", 1, ""), ("claude mcp get", 0, "  Status: ✔ Connected")]);
        fake.answers.push(("claude mcp get github".into(), Err(RunError::TimedOut)));
        env.runner = Arc::new(fake);
        let got = by_id(&parts(&env));
        let github = &got["mcp/github"];
        assert_eq!((github.state.as_str(), github.needs.clone()), ("failing", vec!["update".to_string()]));
        assert!(github.why.as_ref().unwrap().starts_with("no answer in 90 s; pinned to"));
        assert_eq!(got["mcp/spark@~/spark"].state, "ok");
        assert!(ids(&got, "mcp/claude.ai").is_empty(), "no connectors when claude can't list them");

        env.claude = None;
        assert!(parts(&env).is_empty());
    }

    #[test]
    fn fixes_say_what_to_do() {
        let (env, _, _) = machine("mcp-fixes", &[]);
        let (msg, result) = fix(&env, "mcp/notion@~/spark", "auth", Some("james")).unwrap();
        assert_eq!(msg, "Sign in on studio: run /mcp in Claude Code in ~/spark and pick notion");
        assert_eq!(result, Some(json!({"on_machine": "studio"})));
        assert!(fix(&env, "mcp/github", "restart", None).unwrap_err().contains("each session starts its own github"));
        assert_eq!(
            fix(&env, "mcp/nope", "auth", None).unwrap_err(),
            "no MCP server 'nope' in Claude Code's config on studio"
        );
        assert!(fix(&env, "mcp/spark@~/spark", "update", None).unwrap_err().contains("isn't pinned"));
        assert!(fix(&env, "mcp/github", "reboot", None).unwrap_err().starts_with("no action"));
        assert_eq!(
            fix(&env, "mcp/claude.ai Notion", "auth", None).unwrap(),
            (
                "Connect Notion again on claude.ai: Settings › Connectors".to_string(),
                Some(json!({"url": "https://claude.ai/settings/connectors"}))
            )
        );
        assert!(fix(&env, "mcp/claude.ai Notion", "update", None).unwrap_err().contains("claude.ai connector"));
    }

    #[test]
    fn a_pinned_claude_server_moves_on_through_claude_code() {
        let new = json!({"command": "npx", "args": ["-y", "@modelcontextprotocol/server-github@0.7.0"]}).to_string();
        let (env, runner, _) = machine("mcp-repin", &[]);
        let (msg, result) = fix(&env, "mcp/github", "update", None).unwrap();
        assert!(
            msg.starts_with("github: @modelcontextprotocol/server-github 0.6.2 → 0.7.0 in ~/.claude.json"),
            "{msg}"
        );
        assert_eq!(result, Some(json!({"version": "0.7.0"})));
        assert_eq!(
            runner.0.calls(),
            ["claude mcp remove github -s user".to_string(), format!("claude mcp add-json github {new} -s user")]
        );

        // Claude Code refuses the new one: the old one goes back, and the job says why
        let refused = format!("claude mcp add-json github {new}");
        let (env, runner, _) = machine("mcp-repin-fails", &[(&refused, 1, "no")]);
        assert_eq!(fix(&env, "mcp/github", "update", None).unwrap_err(), "`claude mcp add-json` failed: no");
        let calls = runner.0.calls();
        assert_eq!(calls.len(), 3);
        assert!(calls[2].starts_with("claude mcp add-json github") && calls[2].contains(GITHUB_6));
    }

    #[cfg(unix)]
    #[test]
    fn codex_and_gemini_servers_are_parts_too() {
        let codex = json!([
            {"name": "time", "enabled": true, "auth_status": "unsupported",
             "transport": {"type": "stdio", "command": "uvx", "args": ["mcp-server-time==1.9.0"]}},
            {"name": "linear", "enabled": true, "auth_status": "not_logged_in",
             "transport": {"type": "streamable_http", "url": "https://mcp.linear.app/mcp"}},
            {"name": "web", "enabled": true, "auth_status": "o_auth",
             "transport": {"type": "streamable_http", "url": "https://web.example/mcp"}},
            {"name": "old", "enabled": false, "disabled_reason": null, "auth_status": "unsupported",
             "transport": {"type": "stdio", "command": "old-mcp", "args": []}},
            {"name": "message-board", "enabled": true, "auth_status": "unsupported",
             "transport": {"type": "stdio", "command": "/x/mb", "args": ["mcp"]}}])
        .to_string();
        let (env, runner, project) = machine("mcp-codex", &[("codex mcp list --json", 0, &codex)]);
        let toml = "model = \"o3\"\n\n# the time server\n[mcp_servers.time]\ncommand = \"uvx\"\nargs = [\"mcp-server-time==1.9.0\"]\n";
        std::fs::create_dir_all(env.codex_config.parent().unwrap()).unwrap();
        std::fs::write(&env.codex_config, toml).unwrap();
        std::fs::set_permissions(&env.codex_config, std::fs::Permissions::from_mode(0o640)).unwrap();
        let github7 = json!({"command": "npx", "args": ["-y", "@modelcontextprotocol/server-github@0.7.0"]});
        std::fs::create_dir_all(env.gemini_settings.parent().unwrap()).unwrap();
        std::fs::write(&env.gemini_settings, json!({"theme": "x", "mcpServers": {"github": github7}}).to_string())
            .unwrap();
        let in_folder = project.join(".gemini/settings.json");
        std::fs::create_dir_all(in_folder.parent().unwrap()).unwrap();
        // the user's github again isn't a part again
        let folder_settings = json!({"zeta": 1, "mcpServers": {"github": github7,
                                     "spark": {"command": "npx", "args": ["-y", GITHUB_6]}}, "alpha": 2});
        std::fs::write(&in_folder, folder_settings.to_string()).unwrap();

        let got = by_id(&parts(&env));
        assert_eq!(ids(&got, "mcp/codex/"), ["mcp/codex/linear", "mcp/codex/old", "mcp/codex/time", "mcp/codex/web"]);
        assert_eq!(ids(&got, "mcp/gemini/"), ["mcp/gemini/github", "mcp/gemini/spark@~/spark"]);
        let time = &got["mcp/codex/time"];
        assert_eq!(
            (time.name.as_deref(), time.state.as_str(), time.version.as_deref(), time.latest.as_deref()),
            (Some("time (Codex)"), "unknown", Some("1.9.0"), Some("2.0.1"))
        );
        assert_eq!(time.needs, ["update"]);
        assert!(time.why.as_ref().unwrap().contains("pinned to mcp-server-time@1.9.0 in ~/.codex/config.toml"));
        let linear = &got["mcp/codex/linear"];
        assert_eq!((linear.state.as_str(), linear.needs.clone()), ("failing", vec!["auth".to_string()]));
        assert!(linear.why.as_ref().unwrap().contains("`codex mcp login linear`"));
        assert_eq!((got["mcp/codex/web"].state.as_str(), got["mcp/codex/old"].state.as_str()), ("ok", "stopped"));
        assert_eq!(got["mcp/codex/old"].why.as_deref(), Some("turned off in Codex's config"));
        assert_eq!(got["mcp/gemini/github"].name.as_deref(), Some("github (Gemini)"));
        assert!(got["mcp/gemini/github"].needs.is_empty());
        assert_eq!(got["mcp/gemini/spark@~/spark"].needs, ["update"]);

        assert_eq!(
            fix(&env, "mcp/codex/linear", "auth", None).unwrap(),
            ("Sign in on studio: run `codex mcp login linear`".to_string(), Some(json!({"on_machine": "studio"})))
        );
        assert_eq!(
            fix(&env, "mcp/gemini/spark@~/spark", "auth", None).unwrap().0,
            "Sign in on studio: run /mcp auth spark in Gemini CLI in ~/spark"
        );

        // an update changes only the version, where the harness keeps it, and the file keeps its mode
        let (msg, _) = fix(&env, "mcp/codex/time", "update", None).unwrap();
        assert!(msg.starts_with("time: mcp-server-time 1.9.0 → 2.0.1 in ~/.codex/config.toml"), "{msg}");
        assert_eq!(std::fs::read_to_string(&env.codex_config).unwrap(), toml.replace("1.9.0", "2.0.1"));
        assert_eq!(std::fs::metadata(&env.codex_config).unwrap().permissions().mode() & 0o777, 0o640);
        fix(&env, "mcp/gemini/spark@~/spark", "update", None).unwrap();
        let saved = read_json(&in_folder).unwrap();
        assert_eq!(saved["mcpServers"]["spark"]["args"], json!(["-y", "@modelcontextprotocol/server-github@0.7.0"]));
        assert_eq!(saved.as_object().unwrap().keys().collect::<Vec<_>>(), ["zeta", "mcpServers", "alpha"]);
        assert!(fix(&env, "mcp/gemini/spark@~/spark", "update", None).unwrap().0.starts_with("spark stays at"));
        assert!(!runner.0.calls().iter().any(|c| c.starts_with("claude mcp remove")), "Claude Code's config untouched");

        // a server Codex lists from somewhere else isn't edited blind, nor a Gemini one changed since
        std::fs::write(&env.codex_config, "").unwrap();
        assert!(fix(&env, "mcp/codex/time", "update", None).unwrap_err().contains("change its version by hand"));
        let stale = gemini_servers(&env).into_iter().find(|s| s.id == "mcp/gemini/spark@~/spark").unwrap();
        std::fs::write(&in_folder, json!({"mcpServers": {"spark": {"command": "npx"}}}).to_string()).unwrap();
        assert_eq!(
            repin_gemini(&stale, &json!({})).unwrap_err(),
            "spark changed in ~/spark/.gemini/settings.json since it was read: check again"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_symlinked_config_stays_a_symlink() {
        let env = test_env("mcp-link", Arc::new(Fake::new(&[])), &[], json!({}));
        let real = env.home.join("dotfiles/settings.json");
        std::fs::create_dir_all(real.parent().unwrap()).unwrap();
        std::fs::write(&real, "{}").unwrap();
        let link = env.home.join("settings.json");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        write(&link, "{\"a\": 1}\n").unwrap();
        assert!(std::fs::symlink_metadata(&link).unwrap().file_type().is_symlink());
        assert_eq!(std::fs::read_to_string(&real).unwrap(), "{\"a\": 1}\n");
    }
}
