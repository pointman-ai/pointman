//! Codex's headless runs. `codex exec` takes a plain prompt and emits JSONL; unlike Claude it
//! doesn't accept more prompts on stdin. The keeper queues those posts on disk and resumes the
//! same Codex thread for each batch before ending the Pointman run.

use std::io::{BufRead, Read, Seek, SeekFrom, Write};
#[cfg(unix)]
use std::os::fd::AsRawFd;
#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

use serde_json::{json, Map, Value};

use crate::harnesses::{Harness, Helper, Source};
use crate::harnessspec::{Check, HarnessSpec, CommandLine, Event, McpVia, Outcome, Protocol, Session, SignIn};
use crate::wakes::{self, Wake};

pub static HARNESS: Harness = Harness {
    name: "codex",
    npm: "@openai/codex",
    label: "Codex CLI",
    source: Source::Release {
        repo: "openai/codex",
        asset: "codex-{triple}.tar.gz",
        helpers: &[
            // code mode, image generation and file edits run in it
            Helper { asset: "codex-code-mode-host-{triple}.tar.gz", to: "codex-code-mode-host", linux: false },
            // the sandbox, where the machine has no bwrap of its own
            Helper { asset: "bwrap-{triple}.tar.gz", to: "codex-resources/bwrap", linux: true },
        ],
        maker: "OpenAI",
    },
    binaries: &["codex"],
};

/// Codex CLI, as a harness the node runs agents on (harnessspec.rs): OpenAI's release binary, a run per wake as
/// `codex exec --json` with its own home per agent ([`setup`]), posts queued for the same thread resumed ([`keep`]).
pub struct Codex;

/// The env a Codex run carries for its keeper: the Pointman session its thread is kept under.
const SESSION: &str = "POINTMAN_CODEX_SESSION";

impl HarnessSpec for Codex {
    fn harness(&self) -> &'static Harness {
        &HARNESS
    }

    fn sign_in(&self) -> SignIn {
        // a device code, not a browser on the machine: nodes are mostly remote (James [98420], AGC-104)
        const DEVICE: &[&str] = &["login", "--device-auth"];
        let check = Check::Exit(&["login", "status"]);
        SignIn { how: "codex login --device-auth", check, args: Some(DEVICE), device: Some(DEVICE), again: None }
    }

    fn not_inherited(&self) -> &'static [&'static str] {
        &["OPENAI_API_KEY", "CODEX_API_KEY", SESSION]
    }

    fn mcp(&self) -> McpVia {
        McpVia::Home
    }

    fn protocol(&self) -> Protocol {
        Protocol::CodexExec
    }

    fn command(&self, s: &Session<'_>) -> Result<CommandLine, String> {
        let (argv, env) = setup(s.bin, s.state_dir, s.wake, s.servers)?;
        Ok(CommandLine { argv, env, prompt: None })
    }

    fn ready(&self, logs: &Path, run: i64) -> Result<(), String> {
        initialize(logs, run)
    }

    fn queue(&self, logs: &Path, run: i64, text: &str) -> Option<Result<(), String>> {
        Some(enqueue(logs, run, text))
    }

    fn keep(&self, logs: &Path, run: i64, argv: &[String]) -> i32 {
        keep(logs, run, argv)
    }

    /// `codex exec --json`'s events, and the result its keeper writes after them.
    fn events(&self, line: &str) -> Vec<Event> {
        let Ok(v) = serde_json::from_str::<Value>(line) else { return Vec::new() };
        let item = &v["item"];
        let event = match (v["type"].as_str(), item["type"].as_str()) {
            (Some("thread.started"), _) => Event::Started { session: v["thread_id"].as_str().map(str::to_string) },
            (Some("item.started"), Some("command_execution")) => {
                step(item["command"].as_str().unwrap_or("Running a command"))
            }
            (Some("item.started"), Some("mcp_tool_call")) => {
                let server = item["server"].as_str().unwrap_or_default();
                let tool = item["tool"].as_str().unwrap_or_default();
                step(&crate::runs::step_text(&json!({"name": format!("mcp__{server}__{tool}"), "input": {}})))
            }
            (Some("item.started"), Some("web_search")) => step("Looking something up online"),
            (Some("item.completed"), Some("file_change")) => step("Editing files"),
            (Some("item.completed"), Some("agent_message")) => {
                Event::Message { text: item["text"].as_str().unwrap_or_default().into() }
            }
            (Some("turn.completed"), _) => Event::Turn { failed: None },
            (Some("turn.failed"), _) => {
                Event::Turn { failed: Some(v["error"]["message"].as_str().unwrap_or("Codex turn failed").to_string()) }
            }
            (Some("result"), _) => Event::Result(Outcome::of(&v)),
            // `error` also reports transient retries; only turn.failed or an unsuccessful exit fails a turn
            _ => return Vec::new(),
        };
        vec![event]
    }

    fn agent_home(&self, state: &Path, handle: &str) -> Option<PathBuf> {
        Some(state.join("codex").join(handle))
    }

    fn home_secrets(&self) -> &'static [&'static str] {
        &["config.toml"]
    }
}

/// A step in Codex's words, as many of them as core takes.
fn step(what: &str) -> Event {
    Event::ToolUse { activity: Some(what.chars().take(300).collect()) }
}

#[cfg(unix)]
fn private_write(path: &Path, text: &str) -> Result<(), String> {
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    f.set_permissions(std::fs::Permissions::from_mode(0o600)).map_err(|e| e.to_string())?;
    f.write_all(text.as_bytes()).map_err(|e| e.to_string())
}

/// Windows: owner-only files aren't there yet (MB-361).
#[cfg(windows)]
fn private_write(path: &Path, _text: &str) -> Result<(), String> {
    Err(crate::compat::not_yet(&format!("writing {} owner-only", path.display())).to_string())
}

/// How Codex runs for an agent: its command line, and the environment it runs with.
pub type Run = (Vec<String>, Vec<(String, String)>);

/// A separate Codex home per agent: its own board identity and sessions, using this machine's
/// subscription login. Tokens stay in an owner-only config, never in the command line. User-wide
/// MCP servers are imported only for `mcp = all`; the agent's Pointman server always replaces them. `bin`: the
/// codex its wake found (harnesses.rs).
#[cfg(unix)]
pub fn setup(bin: &Path, state: &Path, wake: &Wake, servers: &Value) -> Result<Run, String> {
    let home = Codex.agent_home(state, &wake.handle).ok_or("no Codex home")?;
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&home).map_err(|e| e.to_string())?;
    std::fs::set_permissions(&home, std::fs::Permissions::from_mode(0o700)).map_err(|e| e.to_string())?;
    let source =
        std::env::var_os("CODEX_HOME").map(PathBuf::from).unwrap_or_else(|| crate::config::home().join(".codex"));
    let auth = home.join("auth.json");
    // Codex may atomically replace auth.json when refreshing its credentials. Keep that refreshed
    // file for this agent; only create the initial link when it has no credentials of its own.
    if std::fs::symlink_metadata(&auth).is_err() && source.join("auth.json").is_file() {
        std::os::unix::fs::symlink(source.join("auth.json"), &auth).map_err(|e| e.to_string())?;
    }
    let mut mcp = Map::new();
    if wake.mcp == wakes::Mcp::All {
        if let Ok(text) = std::fs::read_to_string(source.join("config.toml")) {
            let d: toml::Value = toml::from_str(&text).map_err(|e| format!("Codex config: {e}"))?;
            if let Some(user) = d.get("mcp_servers") {
                mcp = serde_json::to_value(user).ok().and_then(|v| v.as_object().cloned()).unwrap_or_default();
            }
        }
    }
    mcp.remove("message-board");
    mcp.remove("pointman");
    for (name, entry) in servers.as_object().ok_or("no MCP servers for Codex")? {
        let mut server = entry.as_object().ok_or("invalid Codex MCP server")?.clone();
        server.remove("type");
        if name == "pointman" || name == "message-board" {
            server.insert("required".into(), json!(true));
            server.insert("default_tools_approval_mode".into(), json!("approve"));
        }
        if let Some(headers) = server.remove("headers") {
            server.insert("http_headers".into(), headers);
        }
        mcp.insert(name.clone(), Value::Object(server));
    }
    let sandbox = if wake.permission_mode == "plan" { "read-only" } else { "workspace-write" };
    let config = json!({"mcp_servers": mcp, "approval_policy": "never", "sandbox_mode": sandbox,
        "cli_auth_credentials_store": "file", "sandbox_workspace_write": {"network_access": false}});
    let toml = toml::Value::try_from(config).map_err(|e| e.to_string())?;
    private_write(&home.join("config.toml"), &toml::to_string(&toml).map_err(|e| e.to_string())?)?;
    let mut argv =
        vec![bin.to_string_lossy().into_owned(), "exec".into(), "--json".into(), "--skip-git-repo-check".into()];
    // Set policy again on the command line so a repository's config cannot widen it.
    for setting in [
        format!("sandbox_mode=\"{sandbox}\""),
        "approval_policy=\"never\"".into(),
        "sandbox_workspace_write.network_access=false".into(),
    ] {
        argv.extend(["-c".into(), setting]);
    }
    for path in &wake.add_dirs {
        argv.extend(["--add-dir".into(), path.to_string_lossy().into_owned()]);
    }
    if let Some(model) = &wake.model {
        argv.extend(["-m".into(), full_model(&source, model)]);
    }
    argv.push("-".into());
    Ok((
        argv,
        vec![("CODEX_HOME".into(), home.to_string_lossy().into_owned()), (SESSION.into(), wake.session_id.clone())],
    ))
}

/// A model family's short name (`astra`) as Codex's first listed model of that family for this sign-in
/// (`gpt-6.3-astra`), in the order of its own model picker (`models_cache.json`): `codex exec -m` takes only full
/// ids. A full id, a name no listed model ends with, or no list: as it is.
#[cfg(unix)]
fn full_model(codex_home: &Path, model: &str) -> String {
    let list = std::fs::read_to_string(codex_home.join("models_cache.json")).ok();
    let list: Value = list.and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    let family = format!("-{model}");
    let listed = list["models"].as_array().into_iter().flatten().filter(|m| m["visibility"] == "list");
    let found = listed
        .filter(|m| !model.contains('-') && m["slug"].as_str().is_some_and(|s| s.ends_with(&family)))
        .min_by_key(|m| m["priority"].as_i64().unwrap_or(i64::MAX));
    found.and_then(|m| m["slug"].as_str()).unwrap_or(model).to_string()
}

/// Windows: an agent's Codex home is owner-only, which isn't there yet (MB-361).
#[cfg(windows)]
pub fn setup(_bin: &Path, _state: &Path, _wake: &Wake, _servers: &Value) -> Result<Run, String> {
    Err(crate::compat::not_yet("Codex agents").to_string())
}

fn file(logs: &Path, run: i64, ext: &str) -> PathBuf {
    logs.join(format!("run-{run}.{ext}"))
}

/// Serializes accepting a new post with the keeper deciding that it has no more turns. An accepted
/// post is flushed to disk before its request is acknowledged, including while the node restarts.
struct Lock(std::fs::File);
#[cfg(unix)]
impl Lock {
    fn take(path: &Path) -> Result<Self, String> {
        let f = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .open(path)
            .map_err(|e| e.to_string())?;
        if unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX) } != 0 {
            return Err(std::io::Error::last_os_error().to_string());
        }
        Ok(Self(f))
    }
}

#[cfg(windows)]
impl Lock {
    fn take(path: &Path) -> Result<Self, String> {
        Err(crate::compat::not_yet(&format!("locking {}", path.display())).to_string())
    }
}
#[cfg(unix)]
impl Drop for Lock {
    fn drop(&mut self) {
        unsafe { libc::flock(self.0.as_raw_fd(), libc::LOCK_UN) };
    }
}

pub fn initialize(logs: &Path, run: i64) -> Result<(), String> {
    let _lock = Lock::take(&file(logs, run, "queue-lock"))?;
    private_write(&file(logs, run, "queue"), "")?;
    if file(logs, run, "closed").exists() {
        std::fs::remove_file(file(logs, run, "closed")).map_err(|e| e.to_string())?;
    }
    Ok(())
}

pub fn enqueue(logs: &Path, run: i64, text: &str) -> Result<(), String> {
    let _lock = Lock::take(&file(logs, run, "queue-lock"))?;
    if file(logs, run, "closed").exists() {
        return Err(format!("Codex run {run} has finished its turn"));
    }
    let mut f = std::fs::OpenOptions::new()
        .append(true)
        .open(file(logs, run, "queue"))
        .map_err(|e| format!("Codex run {run}'s queue: {e}"))?;
    writeln!(f, "{}", json!(text)).and_then(|_| f.sync_data()).map_err(|e| e.to_string())
}

fn next(logs: &Path, run: i64, pos: &mut u64) -> Result<Option<String>, String> {
    let _lock = Lock::take(&file(logs, run, "queue-lock"))?;
    let mut f = std::fs::File::open(file(logs, run, "queue")).map_err(|e| e.to_string())?;
    f.seek(SeekFrom::Start(*pos)).map_err(|e| e.to_string())?;
    let mut text = String::new();
    f.read_to_string(&mut text).map_err(|e| e.to_string())?;
    *pos += text.len() as u64;
    let prompts =
        text.lines().map(serde_json::from_str::<String>).collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())?;
    if prompts.is_empty() {
        private_write(&file(logs, run, "closed"), "")?;
        Ok(None)
    } else {
        Ok(Some(prompts.join("\n\n")))
    }
}

pub fn resume(argv: &[String], id: &str) -> Vec<String> {
    // --add-dir isn't an exec-resume flag: the writable roots are already in its saved session.
    let mut a = vec![argv[0].clone(), "exec".into(), "resume".into()];
    let mut i = 2;
    while i < argv.len() - 1 {
        if argv[i] == "--add-dir" {
            i += 2;
            continue;
        }
        a.push(argv[i].clone());
        i += 1;
    }
    a.extend([id.into(), "-".into()]);
    a
}

/// Keeper-side Codex loop. Only the final result is normalized to the existing Runs protocol;
/// raw Codex events stay in the log and are read by Seen for progress. All accepted prompts run
/// before the final result; Codex thread IDs are mapped to core's session IDs on disk.
pub fn keep(logs: &Path, run: i64, argv: &[String]) -> i32 {
    let result = run_turns(logs, run, argv);
    let (code, message, error) = match result {
        Ok(message) => (0, message, None),
        Err(e) => (1, String::new(), Some(e)),
    };
    let _ = private_write(&file(logs, run, "closed"), "");
    if let Ok(mut out) = std::fs::OpenOptions::new().create(true).append(true).open(file(logs, run, "json")) {
        let _ = writeln!(
            out,
            "{}",
            json!({"type": "result", "is_error": error.is_some(),
            "result": error.unwrap_or(message)})
        );
    }
    let _ = std::fs::write(file(logs, run, "exit"), code.to_string());
    code
}

#[cfg(unix)]
fn run_turns(logs: &Path, run: i64, argv: &[String]) -> Result<String, String> {
    let initial: Value = serde_json::from_slice(&std::fs::read(file(logs, run, "prompt")).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    let mut prompt = initial["message"]["content"].as_str().ok_or("no Codex prompt")?.to_string();
    let home = std::env::var_os("CODEX_HOME").map(PathBuf::from).ok_or("no Codex home")?;
    let session = std::env::var("POINTMAN_CODEX_SESSION").map_err(|_| "no Pointman session")?;
    if !wakes::valid_uuid(&session) {
        return Err("invalid Pointman session".into());
    }
    let saved = home.join(format!("pointman-{session}.thread"));
    let mut thread = std::fs::read_to_string(&saved).ok().filter(|s| wakes::valid_uuid(s.trim()));
    let mut pos = 0;
    let mut out = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(file(logs, run, "json"))
        .map_err(|e| e.to_string())?;
    loop {
        let args = thread.as_deref().map(|id| resume(argv, id.trim())).unwrap_or_else(|| argv.to_vec());
        let err = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .mode(0o600)
            .open(file(logs, run, "log"))
            .map_err(|e| e.to_string())?;
        let mut child = std::process::Command::new(&args[0])
            .args(&args[1..])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::from(err))
            .spawn()
            .map_err(|e| format!("starting Codex: {e}"))?;
        let spoke = Arc::new(AtomicBool::new(false));
        let done = Arc::new(AtomicBool::new(false));
        {
            let (spoke, done, pid) = (spoke.clone(), done.clone(), child.id() as i32);
            std::thread::spawn(move || {
                std::thread::sleep(crate::runs::start_grace());
                if !done.load(Ordering::Relaxed) && !spoke.load(Ordering::Relaxed) {
                    unsafe { libc::kill(pid, libc::SIGKILL) };
                }
            });
        }
        let mut stdin = child.stdin.take().ok_or("no Codex input")?;
        // Write on a separate thread while stdout is drained, so a large prompt can't deadlock
        // behind startup output. Closing stdin is essential: exec waits for EOF before starting.
        let first = prompt.clone();
        let writer = std::thread::spawn(move || stdin.write_all(first.as_bytes()));
        let mut summary = String::new();
        let mut failure = None;
        let mut completed = false;
        for line in std::io::BufReader::new(child.stdout.take().ok_or("no Codex output")?).lines() {
            let line = line.map_err(|e| e.to_string())?;
            spoke.store(true, Ordering::Relaxed);
            writeln!(out, "{line}").map_err(|e| e.to_string())?;
            for event in Codex.events(&line) {
                match event {
                    Event::Started { session: Some(id) } if wakes::valid_uuid(&id) => {
                        private_write(&saved, &id)?;
                        thread = Some(id);
                    }
                    Event::Message { text } => summary = text,
                    Event::Turn { failed: None } => completed = true,
                    Event::Turn { failed } => failure = failed,
                    _ => {}
                }
            }
        }
        let status = child.wait().map_err(|e| e.to_string())?;
        done.store(true, Ordering::Relaxed);
        writer.join().map_err(|_| "Codex prompt writer failed")?.map_err(|e| e.to_string())?;
        if let Some(why) = failure {
            return Err(why);
        }
        if !status.success() || !completed {
            return Err(format!(
                "Codex exited {} without completing its turn; see run-{run}.log",
                status.code().unwrap_or(-1)
            ));
        }
        match next(logs, run, &mut pos)? {
            Some(next) if thread.is_some() => prompt = next,
            Some(_) => return Err("Codex didn't report a thread ID; queued posts could not be resumed".into()),
            None => return Ok(summary),
        }
    }
}

/// Windows: Codex's run files are owner-only, which isn't there yet (MB-361).
#[cfg(windows)]
fn run_turns(_logs: &Path, _run: i64, _argv: &[String]) -> Result<String, String> {
    Err(crate::compat::not_yet("Codex runs").to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `codex:astra` runs the newest Astra this sign-in lists, as Codex's picker orders them (AGC-103).
    #[cfg(unix)]
    #[test]
    fn a_short_model_name_as_its_newest_listed_id() {
        let home = std::env::temp_dir().join(format!("pointman-node-codex-models-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).unwrap();
        let full = |m: &str| full_model(&home, m);
        assert_eq!(full("astra"), "astra", "no list: as it is");
        let models = json!({"models": [
            {"slug": "gpt-6.2-astra", "priority": 3, "visibility": "list"},
            {"slug": "gpt-6.3-astra", "priority": 2, "visibility": "list"},
            {"slug": "gpt-7-astra", "priority": 1, "visibility": "hide"},
            {"slug": "gpt-6.2-sol", "priority": 1, "visibility": "list"},
        ]});
        std::fs::write(home.join("models_cache.json"), models.to_string()).unwrap();
        assert_eq!(full("astra"), "gpt-6.3-astra");
        assert_eq!(full("sol"), "gpt-6.2-sol");
        assert_eq!(full("gpt-6.2-astra"), "gpt-6.2-astra", "a full id as it is");
        assert_eq!(full("o3"), "o3", "a name no listed model ends with");
    }

    #[test]
    fn its_stream_as_events() {
        let e = |line: &str| Codex.events(line);
        assert_eq!(
            e(r#"{"type":"thread.started","thread_id":"11111111-2222-3333-4444-555555555555"}"#),
            [Event::Started { session: Some("11111111-2222-3333-4444-555555555555".into()) }]
        );
        assert_eq!(
            e(r#"{"type":"item.started","item":{"type":"command_execution","command":"ls"}}"#),
            [Event::ToolUse { activity: Some("ls".into()) }]
        );
        assert_eq!(
            e(r#"{"type":"item.started","item":{"type":"mcp_tool_call","server":"pointman","tool":"create_reaction"}}"#),
            [Event::ToolUse { activity: Some("Reacting to a post".into()) }]
        );
        let long = format!(
            r#"{{"type":"item.started","item":{{"type":"command_execution","command":"{}"}}}}"#,
            "x".repeat(400)
        );
        assert_eq!(e(&long), [Event::ToolUse { activity: Some("x".repeat(300)) }]);
        assert_eq!(e(r#"{"type":"item.started","item":{"type":"todo_list"}}"#), []);
        assert_eq!(
            e(r#"{"type":"item.completed","item":{"type":"agent_message","text":"Done."}}"#),
            [Event::Message { text: "Done.".into() }]
        );
        assert_eq!(e(r#"{"type":"turn.completed"}"#), [Event::Turn { failed: None }]);
        assert_eq!(
            e(r#"{"type":"turn.failed","error":{}}"#),
            [Event::Turn { failed: Some("Codex turn failed".into()) }]
        );
        assert_eq!(e(r#"{"type":"error","message":"Reconnecting... 1/5"}"#), []);
        assert_eq!(
            e(r#"{"type":"result","is_error":true,"result":"no thread"}"#),
            [Event::Result(Outcome { error: true, text: "no thread".into(), cost: None, session: None })]
        );
    }
}
