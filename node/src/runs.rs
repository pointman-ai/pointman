//! Runs for agents that aren't resident: one woken for a post runs as `claude -p` and ends with its turn
//! (James, thread 649 [4328]: "lets get to rust-only today"). The Python node's waker did these; core
//! now sends them as `agent.wake` with `resident: false` to a node that takes `agent.run`
//! (waking.py's RUNS), and this does what wake.py's live runs did:
//!
//! - **Start:** the command line [`crate::wakes`] builds, as `-p` with stream-json in and out; the prompt
//!   goes in as the first user message, so posts that come while it works can follow (`agent.prompt`).
//! - **While it works:** each tool call is a step; what it's doing goes to core when it changes
//!   (`PATCH /v1/node/runs/{id}` with `activity` and `steps`). Everything it says is kept in its log.
//! - **End:** at its `result` the node closes its input, so the session ends; the run is done with the
//!   result's text and cost, or failed with why. `agent.stop` ends it early, as cancelled.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{ChildStdin, Command};
use tracing::{info, warn};

use crate::jobs;
use crate::stream::Stream;

/// Keys a run never gets from the node's own environment: runs are on the CLI's own login (wake.py's
/// API_KEY_VARS).
pub const API_KEY_VARS: [&str; 7] = [
    "ANTHROPIC_API_KEY",
    "ANTHROPIC_AUTH_TOKEN",
    "OPENAI_API_KEY",
    "CODEX_API_KEY",
    "GEMINI_API_KEY",
    "GOOGLE_API_KEY",
    "GOOGLE_GENAI_USE_VERTEXAI",
];

/// The board's tools in a few words (wake.py's BOARD_STEPS).
fn board_step(tool: &str) -> &'static str {
    match tool {
        "post_message" => "Posting on the board",
        "read_thread" => "Reading the thread",
        "check_inbox" => "Checking its inbox",
        "wait_for_inbox" => "Waiting for an answer",
        "share_file" => "Sharing a file",
        "get_asset" => "Looking at a file",
        "get_message" => "Reading a message",
        "who_is_available" => "Seeing who's around",
        "react" => "Reacting to a post",
        _ => "Using the board",
    }
}

/// A tool call in a few words: the model's own description when it gave one (wake.py's `step_text`).
pub fn step_text(block: &Value) -> String {
    let name = block["name"].as_str().unwrap_or_default();
    let input = &block["input"];
    if let Some(d) = input["description"].as_str().map(str::trim).filter(|d| !d.is_empty()) {
        return d.to_string();
    }
    let file = input["file_path"]
        .as_str()
        .or(input["notebook_path"].as_str())
        .and_then(|f| Path::new(f).file_name())
        .map(|f| f.to_string_lossy().into_owned())
        .unwrap_or_default();
    if !file.is_empty() && ["Edit", "MultiEdit", "Write", "NotebookEdit"].contains(&name) {
        return format!("Editing {file}");
    }
    if !file.is_empty() && name == "Read" {
        return format!("Reading {file}");
    }
    if name == "Grep" || name == "Glob" {
        return "Searching the code".into();
    }
    if let Some(tool) = name.strip_prefix("mcp__pointman__").or(name.strip_prefix("mcp__message-board__")) {
        return board_step(tool).into();
    }
    if name == "ToolSearch" {
        return "Loading tools".into();
    }
    if name.starts_with("Web") {
        return "Looking something up online".into();
    }
    if let Some(rest) = name.strip_prefix("mcp__") {
        return format!("Using {}", rest.split("__").next().unwrap_or(rest));
    }
    name.to_string()
}

/// One user message, as stream-json takes it.
pub fn user_line(text: &str) -> String {
    let mut line = json!({"type": "user", "message": {"role": "user", "content": text}}).to_string();
    line.push('\n');
    line
}

/// The `-p` command line from a resident one (`wakes::argv`, prompt first): stream-json in and out.
pub fn print_argv(resident: &[String]) -> Vec<String> {
    let mut a = vec![resident[0].clone()];
    a.extend(["-p", "--input-format", "stream-json", "--output-format", "stream-json", "--verbose"].map(String::from));
    a.extend(resident.iter().skip(2).cloned());
    a
}

/// What a run's stream says so far: steps, what it's doing now, and its result once it has one.
#[derive(Default, Debug, Clone)]
pub struct Seen {
    pub steps: u64,
    pub activity: Option<String>,
    pub result: Option<Value>,
}

impl Seen {
    /// One line of the stream. True when what it's doing changed (worth telling core).
    pub fn take(&mut self, line: &str) -> bool {
        let Ok(v) = serde_json::from_str::<Value>(line) else { return false };
        match v["type"].as_str() {
            Some("assistant") => {
                let mut changed = false;
                for block in v["message"]["content"].as_array().map(Vec::as_slice).unwrap_or_default() {
                    if block["type"] == "tool_use" {
                        self.steps += 1;
                        let now = step_text(block);
                        if !now.is_empty() {
                            self.activity = Some(now);
                            changed = true;
                        }
                    }
                }
                changed
            }
            Some("result") => {
                self.result = Some(v);
                false
            }
            _ => false,
        }
    }

    /// How it ended: (status, summary, error, cost).
    pub fn ending(
        &self,
        stopped: bool,
        stderr_tail: &str,
    ) -> (&'static str, Option<String>, Option<String>, Option<f64>) {
        if stopped {
            return ("cancelled", None, Some("stopped from the app".into()), None);
        }
        let Some(r) = &self.result else {
            let why =
                if stderr_tail.trim().is_empty() { "the session ended without a result" } else { stderr_tail.trim() };
            return ("failed", None, Some(why.chars().take(1000).collect()), None);
        };
        let cost = r["total_cost_usd"].as_f64();
        let text = r["result"].as_str().unwrap_or_default().to_string();
        if r["is_error"] == true {
            let why = if text.is_empty() { "the session ended with an error".to_string() } else { text };
            return ("failed", None, Some(why.chars().take(1000).collect()), cost);
        }
        ("done", Some(text.chars().take(2000).collect()), None, cost)
    }
}

/// What the session hooks (the extension host: rota) say before a run: its env and the account it's on.
#[derive(Default, Debug, Clone)]
pub struct Prepared {
    pub env: Vec<(String, String)>,
    pub account: Option<String>,
}

/// The session hooks (patchbay's extension host, as the Python node's RunHooks): before each run, and after.
/// info is the Python waker's: `{run, handle, client, folder, model, connectors}` before, and
/// `{run, handle, client, account, status, error, limits}` after.
pub trait Hooks: Send + Sync {
    fn prepare(&self, info: Value) -> std::pin::Pin<Box<dyn std::future::Future<Output = Prepared> + Send + '_>>;
    fn ended(&self, info: Value) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send + '_>>;
}

/// The account's limits as the run last reported them (its last `rate_limit_event`: wake.py's last_limits).
pub fn last_limits(log: &Path) -> Option<Value> {
    let text = std::fs::read_to_string(log).ok()?;
    let line = text.lines().rev().find(|l| l.contains("\"rate_limit_event\""))?;
    serde_json::from_str::<Value>(line).ok().map(|v| v["rate_limit_info"].clone()).filter(|v| !v.is_null())
}

struct Live {
    handle: String,
    thread: u64,
    pid: Option<u32>,
    stdin: Arc<tokio::sync::Mutex<Option<ChildStdin>>>,
    stopped: Arc<std::sync::atomic::AtomicBool>,
}

/// The node's `claude -p` runs, by run id.
pub struct Runs {
    stream: Arc<Stream>,
    logs: PathBuf,
    live: Mutex<HashMap<i64, Live>>,
    hooks: Mutex<Option<Arc<dyn Hooks>>>,
}

pub struct Start<'a> {
    pub run_id: i64,
    pub handle: &'a str,
    pub thread: u64,
    /// The claude.ai connectors it was granted: the hooks keep it on the machine's own login for them.
    pub connectors: Vec<String>,
    pub model: Option<String>,
    pub argv: Vec<String>,
    pub env: Vec<(String, String)>,
    pub folder: &'a Path,
    pub prompt: &'a str,
}

impl Runs {
    pub fn new(stream: Arc<Stream>, logs: PathBuf) -> Arc<Runs> {
        Arc::new(Runs { stream, logs, live: Mutex::default(), hooks: Mutex::default() })
    }

    /// The session hooks (the extension host), once it's running.
    #[allow(dead_code)] // patchbay's extension host sets them (thread 649 [4341])
    pub fn set_hooks(&self, hooks: Arc<dyn Hooks>) {
        *self.hooks.lock().unwrap() = Some(hooks);
    }

    /// The runs going on, for the heartbeat: `[{handle, run_id, thread}]`.
    pub fn running(&self) -> Value {
        let live = self.live.lock().unwrap();
        Value::Array(live.iter().map(|(id, l)| json!({"handle": l.handle, "run_id": id, "thread": l.thread})).collect())
    }

    /// Whether this agent has a run going for this thread.
    pub fn has(&self, handle: &str, thread: u64) -> Option<i64> {
        self.live.lock().unwrap().iter().find(|(_, l)| l.handle == handle && l.thread == thread).map(|(id, _)| *id)
    }

    /// Starts one; it reports its own progress and end to core.
    pub async fn start(self: &Arc<Self>, s: Start<'_>) -> Result<u32, String> {
        std::fs::create_dir_all(&self.logs).map_err(|e| format!("the runs' logs: {e}"))?;
        // the account it runs on (rota): the hooks say, before it starts
        let hooks = self.hooks.lock().unwrap().clone();
        let prepared = match &hooks {
            Some(h) => {
                h.prepare(json!({"run": s.run_id, "handle": s.handle, "client": "claude",
                                 "folder": s.folder.to_string_lossy(), "model": s.model, "connectors": s.connectors}))
                    .await
            }
            None => Prepared::default(),
        };
        let out_path = self.logs.join(format!("run-{}.json", s.run_id));
        let err_path = self.logs.join(format!("run-{}.log", s.run_id));
        let err_file = std::fs::File::create(&err_path).map_err(|e| format!("the run's log: {e}"))?;
        let mut cmd = Command::new(&s.argv[0]);
        cmd.args(&s.argv[1..])
            .current_dir(s.folder)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::from(err_file))
            .process_group(0);
        for k in API_KEY_VARS {
            cmd.env_remove(k);
        }
        cmd.envs(s.env.iter().map(|(k, v)| (k.as_str(), v.as_str())));
        cmd.envs(prepared.env.iter().map(|(k, v)| (k.as_str(), v.as_str())));
        let account = prepared.account.clone();
        let handle = s.handle.to_string();
        let mut child = cmd.spawn().map_err(|e| format!("starting {}: {e}", s.argv[0]))?;
        let pid = child.id();
        let mut stdin = child.stdin.take().ok_or("the run has no input")?;
        stdin.write_all(user_line(s.prompt).as_bytes()).await.map_err(|e| format!("giving the run its prompt: {e}"))?;
        stdin.flush().await.ok();
        let stdin = Arc::new(tokio::sync::Mutex::new(Some(stdin)));
        let stopped = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stdout = child.stdout.take().ok_or("the run has no output")?;
        self.live.lock().unwrap().insert(
            s.run_id,
            Live { handle: s.handle.into(), thread: s.thread, pid, stdin: stdin.clone(), stopped: stopped.clone() },
        );
        let me = self.clone();
        let run_id = s.run_id;
        tokio::spawn(async move {
            let mut log = std::fs::File::create(&out_path).ok(); // small writes: fine in this task
            let mut lines = BufReader::new(stdout).lines();
            let mut seen = Seen::default();
            let mut told: Option<(String, u64)> = None;
            while let Ok(Some(line)) = lines.next_line().await {
                if let Some(f) = log.as_mut() {
                    let _ = std::io::Write::write_all(f, format!("{line}\n").as_bytes());
                }
                if seen.take(&line) {
                    let now = (seen.activity.clone().unwrap_or_default(), seen.steps);
                    if told.as_ref() != Some(&now) {
                        let body = json!({"activity": now.0, "steps": now.1});
                        let stream = me.stream.clone();
                        tokio::spawn(async move {
                            jobs::patch(&stream, &format!("/v1/node/runs/{run_id}"), &body, &format!("run {run_id}"))
                                .await
                        });
                        told = Some(now);
                    }
                }
                if seen.result.is_some() {
                    stdin.lock().await.take(); // its turn is over: closing its input ends the session
                }
            }
            let _ = child.wait().await;
            let tail = std::fs::read_to_string(&err_path).unwrap_or_default();
            let tail: Vec<&str> = tail.lines().rev().take(3).collect::<Vec<_>>().into_iter().rev().collect();
            let (status, summary, error, cost) =
                seen.ending(stopped.load(std::sync::atomic::Ordering::Relaxed), &tail.join(" | "));
            me.live.lock().unwrap().remove(&run_id);
            match &error {
                Some(e) => info!("run {run_id} {status}: {e}"),
                None => info!("run {run_id} {status}"),
            }
            let body = json!({"status": status, "summary": summary, "error": error, "cost_usd": cost});
            jobs::patch(&me.stream, &format!("/v1/node/runs/{run_id}"), &body, &format!("run {run_id}")).await;
            if let Some(h) = hooks {
                h.ended(json!({"run": run_id, "handle": handle, "client": "claude", "account": account,
                               "status": status, "error": error, "limits": last_limits(&out_path)}))
                    .await;
            }
        });
        Ok(pid.unwrap_or_default())
    }

    /// New posts for a run going on: they reach the session at its next step.
    pub async fn prompt(&self, handle: &str, thread: u64, text: &str) -> Result<i64, String> {
        let (run_id, stdin) = {
            let live = self.live.lock().unwrap();
            let Some((id, l)) = live.iter().find(|(_, l)| l.handle == handle && l.thread == thread) else {
                return Err(format!("@{handle} has no run going for thread {thread}"));
            };
            (*id, l.stdin.clone())
        };
        let mut guard = stdin.lock().await;
        let Some(input) = guard.as_mut() else {
            return Err(format!("@{handle}'s run {run_id} has finished its turn"));
        };
        input.write_all(user_line(text).as_bytes()).await.map_err(|e| format!("giving run {run_id} the posts: {e}"))?;
        input.flush().await.ok();
        Ok(run_id)
    }

    /// Ends this agent's run for the thread, if one is going: it's cancelled.
    pub fn stop(&self, handle: &str, thread: u64) -> Option<i64> {
        let live = self.live.lock().unwrap();
        let (id, l) = live.iter().find(|(_, l)| l.handle == handle && l.thread == thread)?;
        l.stopped.store(true, std::sync::atomic::Ordering::Relaxed);
        if let Some(pid) = l.pid {
            // the whole group: the session and what it started
            unsafe { libc::killpg(pid as i32, libc::SIGTERM) };
            let pid = pid as i32;
            tokio::spawn(async move {
                tokio::time::sleep(std::time::Duration::from_secs(5)).await;
                unsafe { libc::killpg(pid, libc::SIGKILL) };
            });
        }
        warn!("run {id}: stopped");
        Some(*id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_runs_stream_gives_its_steps_and_how_it_ended() {
        let mut seen = Seen::default();
        assert!(!seen.take(r#"{"type":"system","subtype":"init"}"#));
        assert!(seen.take(
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"Read","input":{"file_path":"/x/wake.py"}}]}}"#
        ));
        assert_eq!((seen.activity.as_deref(), seen.steps), (Some("Reading wake.py"), 1));
        seen.take(r#"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"mcp__pointman__post_message","input":{}}]}}"#);
        assert_eq!((seen.activity.as_deref(), seen.steps), (Some("Posting on the board"), 2));
        assert_eq!(seen.ending(false, "").0, "failed"); // no result yet
        seen.take(r#"{"type":"result","is_error":false,"result":"Posted the plan.","total_cost_usd":0.42}"#);
        assert_eq!(seen.ending(false, ""), ("done", Some("Posted the plan.".into()), None, Some(0.42)));
        assert_eq!(seen.ending(true, "").0, "cancelled");
        let mut bad = Seen::default();
        bad.take(r#"{"type":"result","is_error":true,"result":"API Error: 529"}"#);
        assert_eq!(bad.ending(false, "").2.as_deref(), Some("API Error: 529"));
        assert_eq!(Seen::default().ending(false, "boom").2.as_deref(), Some("boom"));
    }

    #[test]
    fn steps_read_as_the_python_waker_wrote_them() {
        assert_eq!(step_text(&json!({"name": "Bash", "input": {"description": "Run the suite"}})), "Run the suite");
        assert_eq!(step_text(&json!({"name": "Grep", "input": {}})), "Searching the code");
        assert_eq!(
            step_text(&json!({"name": "mcp__claude_ai_Google_Drive__create_file", "input": {}})),
            "Using claude_ai_Google_Drive"
        );
        assert_eq!(step_text(&json!({"name": "WebFetch", "input": {}})), "Looking something up online");
    }

    #[test]
    fn the_print_command_line_is_the_residents_without_its_prompt() {
        let resident: Vec<String> =
            ["/c/claude", "You are @scene", "--permission-mode", "auto", "--mcp-config", "/m.json", "--resume", "id"]
                .map(String::from)
                .to_vec();
        assert_eq!(
            print_argv(&resident),
            [
                "/c/claude",
                "-p",
                "--input-format",
                "stream-json",
                "--output-format",
                "stream-json",
                "--verbose",
                "--permission-mode",
                "auto",
                "--mcp-config",
                "/m.json",
                "--resume",
                "id"
            ]
        );
        let line = user_line("hi\nthere");
        assert!(line.ends_with('\n') && !line.trim_end().contains('\n'), "one line, its newline escaped");
        let v: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(v, json!({"type": "user", "message": {"role": "user", "content": "hi\nthere"}}));
    }
}
