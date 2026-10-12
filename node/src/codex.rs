//! Codex's headless runs. `codex exec` takes a plain prompt and emits JSONL; unlike Claude it
//! doesn't accept more prompts on stdin. The keeper queues those posts on disk and resumes the
//! same Codex thread for each batch before ending the Pointman run.

use std::io::{BufRead, Read, Seek, SeekFrom, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

use serde_json::{json, Map, Value};

use crate::wakes::{self, Wake};

pub fn find() -> Option<PathBuf> {
    let path =
        std::env::var_os("PATH").and_then(|p| std::env::split_paths(&p).map(|d| d.join("codex")).find(|p| p.is_file()));
    path.into_iter()
        .chain([
            crate::config::home().join(".local/bin/codex"),
            PathBuf::from("/opt/homebrew/bin/codex"),
            PathBuf::from("/usr/local/bin/codex"),
        ])
        .find(|p| p.is_file())
}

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

/// How Codex runs for an agent: its command line, and the environment it runs with.
pub type Run = (Vec<String>, Vec<(String, String)>);

/// A separate Codex home per agent: its own board identity and sessions, using this machine's
/// subscription login. Tokens stay in an owner-only config, never in the command line. User-wide
/// MCP servers are imported only for `mcp = all`; the agent's Pointman server always replaces them.
pub fn setup(state: &Path, wake: &Wake, servers: &Value) -> Result<Run, String> {
    let bin = find().ok_or("Codex CLI isn't installed on this machine")?;
    let home = state.join("codex").join(&wake.handle);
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
        argv.extend(["-m".into(), model.clone()]);
    }
    argv.push("-".into());
    Ok((
        argv,
        vec![
            ("CODEX_HOME".into(), home.to_string_lossy().into_owned()),
            ("POINTMAN_CODEX_SESSION".into(), wake.session_id.clone()),
        ],
    ))
}

fn file(logs: &Path, run: i64, ext: &str) -> PathBuf {
    logs.join(format!("run-{run}.{ext}"))
}

/// Serializes accepting a new post with the keeper deciding that it has no more turns. An accepted
/// post is flushed to disk before its request is acknowledged, including while the node restarts.
struct Lock(std::fs::File);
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
            let Ok(event) = serde_json::from_str::<Value>(&line) else { continue };
            match event["type"].as_str() {
                Some("thread.started") => {
                    if let Some(id) = event["thread_id"].as_str().filter(|id| wakes::valid_uuid(id)) {
                        private_write(&saved, id)?;
                        thread = Some(id.into());
                    }
                }
                Some("item.completed") if event["item"]["type"] == "agent_message" => {
                    summary = event["item"]["text"].as_str().unwrap_or_default().into();
                }
                Some("turn.completed") => completed = true,
                Some("turn.failed") => {
                    failure = Some(event["error"]["message"].as_str().unwrap_or("Codex turn failed").to_string())
                }
                // `error` also reports transient retries; only turn.failed or an unsuccessful exit
                // makes the run fail.
                _ => {}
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
