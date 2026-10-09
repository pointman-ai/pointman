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
//! - **Restarts:** a keeper process holds each run's input and output ([`keep`], in a session of its own),
//!   so a run carries on while the node restarts, and the node started next picks it up ([`Runs::adopt`]):
//!   its steps, posts into it, and its end, even one that came while the node was down. On Linux, systemd
//!   stops the unit's whole cgroup, keepers too: there the next node reports such a run failed rather
//!   than leaving it running in core forever.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};
use tokio::process::Command;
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

/// A run's own files in the logs folder: `run-<id>.<ext>`.
/// Runs `f`, which may wait on the file system (a folder macOS makes wait), without holding up the runtime's
/// other tasks: on the node's runtime (several threads) its thread hands them to another first. On a
/// one-thread runtime (tests) it just runs.
pub fn off_runtime<T>(f: impl FnOnce() -> T) -> T {
    match tokio::runtime::Handle::try_current().map(|h| h.runtime_flavor()) {
        Ok(tokio::runtime::RuntimeFlavor::MultiThread) => tokio::task::block_in_place(f),
        _ => f(),
    }
}

fn file(logs: &Path, run_id: i64, ext: &str) -> PathBuf {
    logs.join(format!("run-{run_id}.{ext}"))
}

/// What a run's keeper is told to end its session with: its input closes, as at a `result`.
const END_INPUT: &str = r#"{"type":"pointman.end_input"}"#;

/// How often a run moves to another account after hitting its account's limit (wake.py's MAX_MOVES, MB-42).
const MAX_MOVES: u32 = 2;
/// How long posts for a run whose turn is over wait for it to end, its session then resumed with them...
const HELD_WAIT: std::time::Duration = std::time::Duration::from_secs(10);
/// ...and, taken as it ended, for the resume to start (the hooks' prepare takes up to 10 s).
const ANSWER_WAIT: std::time::Duration = std::time::Duration::from_secs(30);
/// How long a post into a run's input waits for its first byte to go in (its keeper starting, or the pipe
/// full)...
const SAY_WAIT: std::time::Duration = std::time::Duration::from_secs(5);
/// ...and its turn's end, which mustn't be lost: a run whose input never closes never ends.
const END_WAIT: std::time::Duration = std::time::Duration::from_secs(300);
/// How long a run that ended here is remembered as having ended.
const ENDED_KEPT: std::time::Duration = std::time::Duration::from_secs(120);
/// How long a `claude -p` may say nothing at all before its keeper takes it as stuck at start. It prints its
/// `system` line within seconds of starting; on 8 Oct two runs hung in macOS's getcwd before main (thread
/// 5179 [5299]) and held their agents' wakes for 15 minutes. `POINTMAN_RUN_START_GRACE` (seconds) for tests.
const START_GRACE_SECS: u64 = 120;

fn start_grace() -> std::time::Duration {
    let secs = std::env::var("POINTMAN_RUN_START_GRACE").ok().and_then(|v| v.parse().ok()).unwrap_or(START_GRACE_SECS);
    std::time::Duration::from_secs(secs)
}
/// What a run that moved is told first (wake.py's CARRY_ON).
const CARRY_ON: &str = "Your account hit its usage limit partway through this, so the node has moved this session to \
                        another account. Carry on from where you stopped, then reply in the thread as usual.";

/// Whether a run ended because its account was out of room: its last rate_limit_event said rejected, or
/// its error says so (wake.py's hit_limit).
fn hit_limit(limits: Option<&Value>, error: Option<&str>) -> bool {
    if limits.and_then(|l| l["status"].as_str()) == Some("rejected") {
        return true;
    }
    let e = error.unwrap_or_default().to_lowercase();
    [
        "usage limit",
        "limit reached",
        "out of usage",
        "out of extra usage",
        "rate limit",
        "rate-limit",
        "ratelimit",
        "hit your limit",
        "spend limit",
    ]
    .iter()
    .any(|w| e.contains(w))
}

/// The same command line, resuming its session rather than starting it: `--session-id <id>` becomes
/// `--resume <id>`. None when it names no session to resume.
fn resume_argv(argv: &[String]) -> Option<Vec<String>> {
    let mut a = argv.to_vec();
    if let Some(i) = a.iter().position(|x| x == "--session-id") {
        a[i] = "--resume".into();
    }
    a.windows(2).any(|w| w[0] == "--resume" && !w[1].starts_with('-')).then_some(a)
}

/// The argv for a new session under the same id, where it said `--resume`: a session whose first run never
/// started (stuck, 8 Oct) was never saved, and resuming it fails every time (patchbay, 5179 [5342]).
fn fresh_argv(argv: &[String]) -> Option<Vec<String>> {
    let mut a = argv.to_vec();
    let i = a.iter().position(|x| x == "--resume")?;
    a[i] = "--session-id".into();
    Some(a)
}

/// Claude Code's answer to a `--resume` of a session it never saved.
fn no_conversation(said: &str) -> bool {
    said.contains("No conversation found with session ID")
}

/// What a run was started with, kept in memory (never on disk: its environment can hold tokens) so it can
/// carry on on another account. A run a previous node started has none, and fails at a limit as before.
#[derive(Clone)]
struct Launch {
    argv: Vec<String>,
    env: Vec<(String, String)>,
    folder: PathBuf,
    model: Option<String>,
    connectors: Vec<String>,
}

/// `pointman-node run-keep` (hidden): holds one `claude -p` run's input and output, so the run outlives a
/// restart of the node (an update, a crash). The node starts it in a session of its own with the run's
/// folder and environment; it starts the command after `--`, gives it `run-<id>.prompt` first, then each
/// line written to the `run-<id>.in` pipe (`END_INPUT` closes its input), appends what it says to
/// `run-<id>.json` and its errors to `run-<id>.log`, and writes its exit code to `run-<id>.exit`.
pub fn keep(logs: &Path, run_id: i64, argv: &[String]) -> i32 {
    use std::io::{BufRead, Write};
    let p = |ext: &str| file(logs, run_id, ext);
    let fail = |why: String| {
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(p("log")) {
            let _ = writeln!(f, "pointman: {why}");
        }
        let _ = std::fs::write(p("exit"), "1");
        1
    };
    let Some(program) = argv.first() else { return fail("no command to run".into()) };
    // read and write: the pipe never reads as closed while the node comes and goes
    let input = match std::fs::OpenOptions::new().read(true).write(true).open(p("in")) {
        Ok(f) => f,
        Err(e) => return fail(format!("its input pipe: {e}")),
    };
    let err = match std::fs::OpenOptions::new().create(true).append(true).open(p("log")) {
        Ok(f) => f,
        Err(e) => return fail(format!("its log: {e}")),
    };
    let mut out = match std::fs::File::create(p("json")) {
        Ok(f) => f,
        Err(e) => return fail(format!("its output: {e}")),
    };
    let mut child = match std::process::Command::new(program)
        .args(&argv[1..])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::from(err))
        .spawn()
    {
        Ok(c) => c,
        Err(e) => return fail(format!("starting {program}: {e}")),
    };
    // a session that says nothing at all in its first minutes never started: stopped, so its run ends
    // and the node starts it again (Runs::follow), rather than holding the agent's wakes for good
    let spoke = Arc::new(std::sync::atomic::AtomicBool::new(false));
    {
        let (spoke, pid, log, stuck, exit) = (spoke.clone(), child.id() as i32, p("log"), p("stuck"), p("exit"));
        std::thread::spawn(move || {
            let grace = start_grace();
            std::thread::sleep(grace);
            if !spoke.load(std::sync::atomic::Ordering::Relaxed) {
                let _ = std::fs::write(&stuck, "");
                if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&log) {
                    let _ = writeln!(
                        f,
                        "pointman: it said nothing in its first {} s: stopped, as stuck at start",
                        grace.as_secs()
                    );
                }
                unsafe { libc::kill(pid, libc::SIGKILL) };
                // and the keeper goes now, rather than wait for an output pipe something it started may hold
                let _ = std::fs::write(&exit, "-1");
                std::process::exit(1);
            }
        });
    }
    let stdin = Arc::new(Mutex::new(child.stdin.take()));
    if let (Ok(first), Some(s)) = (std::fs::read(p("prompt")), stdin.lock().unwrap().as_mut()) {
        let _ = s.write_all(&first);
        let _ = s.flush();
    }
    {
        let stdin = stdin.clone();
        std::thread::spawn(move || {
            for line in std::io::BufReader::new(input).lines() {
                let Ok(line) = line else { break };
                let mut s = stdin.lock().unwrap();
                if line == END_INPUT {
                    s.take();
                } else if let Some(s) = s.as_mut() {
                    let _ = s.write_all(format!("{line}\n").as_bytes());
                    let _ = s.flush();
                }
            }
        });
    }
    if let Some(stdout) = child.stdout.take() {
        for line in std::io::BufReader::new(stdout).lines() {
            let Ok(line) = line else { break };
            spoke.store(true, std::sync::atomic::Ordering::Relaxed);
            let _ = out.write_all(format!("{line}\n").as_bytes());
        }
    }
    let code = child.wait().ok().and_then(|s| s.code()).unwrap_or(-1);
    let _ = std::fs::write(p("exit"), code.to_string());
    code
}

/// A run's keeper, as the node watches it: its own child, or one a previous node started.
enum Keeper {
    Child(tokio::process::Child),
    Pid(i32),
}

impl Keeper {
    fn gone(&mut self) -> bool {
        match self {
            Keeper::Child(c) => !matches!(c.try_wait(), Ok(None)),
            Keeper::Pid(pid) => unsafe { libc::kill(*pid, 0) != 0 },
        }
    }
}

struct Live {
    handle: String,
    /// The thread of the post that woke it (for the run's record): posts from any thread go into it.
    thread: u64,
    /// The keeper's: its process group is the run's (the session and what it started).
    pid: Option<u32>,
    /// Until its `result`: posts can still go in.
    open: Arc<std::sync::atomic::AtomicBool>,
    stopped: Arc<std::sync::atomic::AtomicBool>,
    /// Posts that came after its turn was over: its session is resumed with them once it ends.
    held: Arc<Mutex<Vec<Held>>>,
    /// Whether it can be resumed: the node that started it kept its command line.
    resumable: bool,
    input: Input,
}

/// A post held for a run whose turn is over, and how its prompt hears whether the session was resumed with it.
struct Held {
    n: u64,
    text: String,
    answer: tokio::sync::oneshot::Sender<bool>,
}

/// Takes a held post back out, if the run hasn't taken it: its prompt has given up on it (or was dropped).
fn take_back(held: &Mutex<Vec<Held>>, n: u64) -> Option<String> {
    let mut held = held.lock().unwrap();
    let i = held.iter().position(|h| h.n == n)?;
    Some(held.remove(i).text)
}

/// A held post's prompt going away (its job cancelled) takes the post with it.
struct TakeBack {
    n: u64,
    held: Arc<Mutex<Vec<Held>>>,
}

impl Drop for TakeBack {
    fn drop(&mut self) {
        take_back(&self.held, self.n);
    }
}

/// Ends a run's process group: the keeper, the session and what it started.
fn end_group(pid: u32) {
    let pid = pid as i32;
    unsafe { libc::killpg(pid, libc::SIGTERM) };
    tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(5)).await;
        unsafe { libc::killpg(pid, libc::SIGKILL) };
    });
}

/// A run's input pipe: one writer at a time (a post, or its turn's end), and which part of the run it's on,
/// so the end of one part's turn never goes into the next's.
#[derive(Clone, Default)]
struct Input {
    writing: Arc<Mutex<()>>,
    part: Arc<std::sync::atomic::AtomicU64>,
}

/// How a line into a run's input went.
#[derive(Debug, PartialEq)]
enum Said {
    In,
    /// None of it went in: no keeper reading, the pipe full past its wait, or given up.
    NotIn,
    /// Part of it went in and then its keeper went: the line is lost with it.
    Lost,
}

/// One line into a run's input pipe, written whole. Its keeper may not be reading yet (a part just started),
/// or the pipe may be full: waits up to `wait` for the first byte to go in, then for the rest, as the
/// keeper reads; refused only when none went in, so a line is never refused after going in. `still` says
/// whether it's still wanted (the end of a part's turn isn't, once that part has ended).
fn say_whole(fifo: &Path, line: &str, wait: std::time::Duration, still: impl Fn() -> bool) -> Said {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    use std::os::unix::io::AsRawFd;
    let until = std::time::Instant::now() + wait;
    let mut f = loop {
        if !still() {
            return Said::NotIn;
        }
        match std::fs::OpenOptions::new().write(true).custom_flags(libc::O_NONBLOCK).open(fifo) {
            Ok(f) => break f,
            Err(_) if std::time::Instant::now() < until => std::thread::sleep(std::time::Duration::from_millis(50)),
            Err(_) => return Said::NotIn,
        }
    };
    let bytes = format!("{line}\n").into_bytes();
    let mut done = 0;
    while done < bytes.len() {
        match f.write(&bytes[done..]) {
            Ok(n) => done += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                if done == 0 && (std::time::Instant::now() >= until || !still()) {
                    return Said::NotIn;
                }
                let mut ready = libc::pollfd { fd: f.as_raw_fd(), events: libc::POLLOUT, revents: 0 };
                unsafe { libc::poll(&mut ready, 1, 100) };
            }
            Err(_) if done == 0 => return Said::NotIn,
            Err(_) => return Said::Lost,
        }
    }
    Said::In
}

/// What a run's `run-<id>.meta.json` keeps, so a node started later picks it up.
#[derive(serde::Serialize, serde::Deserialize)]
struct Meta {
    run_id: i64,
    handle: String,
    thread: u64,
    account: Option<String>,
    keeper: Option<u32>,
    /// Its session's running cost when it began (none for a new session; None when that isn't known), so
    /// what it cost holds when a node started later reports it.
    #[serde(default)]
    cost_before: Option<f64>,
}

/// The node's `claude -p` runs, by run id.
pub struct Runs {
    stream: Arc<Stream>,
    logs: PathBuf,
    /// This program: each run's keeper is `<keeper> run-keep`.
    keeper: PathBuf,
    live: Mutex<HashMap<i64, Live>>,
    hooks: Mutex<Option<Arc<dyn Hooks>>>,
    /// Runs that ended here lately: a prompt refused for one doesn't fail it again.
    ended: Mutex<std::collections::VecDeque<(i64, std::time::Instant)>>,
    /// Each session's running cost when its last run here ended (`session-costs.json` in the logs).
    costs: Mutex<Option<HashMap<String, f64>>>,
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
        let keeper = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("pointman-node"));
        Arc::new(Runs {
            stream,
            logs,
            keeper,
            live: Mutex::default(),
            hooks: Mutex::default(),
            ended: Mutex::default(),
            costs: Mutex::default(),
        })
    }

    /// The session hooks (the extension host), once it's running.
    #[allow(dead_code)] // patchbay's extension host sets them (thread 649 [4341])
    pub fn set_hooks(&self, hooks: Arc<dyn Hooks>) {
        *self.hooks.lock().unwrap() = Some(hooks);
    }

    /// What the hooks (rota) say for a session the node starts other than a run (a resident one): its env
    /// and account. None while there are no hooks.
    pub async fn prepare(&self, info: Value) -> Option<Prepared> {
        let hooks = self.hooks.lock().unwrap().clone()?;
        Some(hooks.prepare(info).await)
    }

    /// The runs going on, for the heartbeat: `[{handle, run_id, thread}]`.
    pub fn running(&self) -> Value {
        let live = self.live.lock().unwrap();
        Value::Array(live.iter().map(|(id, l)| json!({"handle": l.handle, "run_id": id, "thread": l.thread})).collect())
    }

    /// The agent's run going on, if it has one: at most one per agent (James, thread 1018 [5655]).
    pub fn has(&self, handle: &str) -> Option<i64> {
        self.live.lock().unwrap().iter().find(|(_, l)| l.handle == handle).map(|(id, _)| *id)
    }

    /// Waits up to `wait` for the agent's run to end (one that's finished its turn ends soon after its input
    /// closes). Whether it has.
    pub async fn ended(&self, handle: &str, wait: std::time::Duration) -> bool {
        let until = tokio::time::Instant::now() + wait;
        while self.has(handle).is_some() {
            if tokio::time::Instant::now() >= until {
                return false;
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
        true
    }

    /// Picks up the runs a previous node started and didn't see end (their keepers kept them going); one
    /// that ended meanwhile is reported now.
    pub fn adopt(self: &Arc<Self>) {
        let Ok(entries) = std::fs::read_dir(&self.logs) else { return };
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let Some(id) = name.strip_prefix("run-").and_then(|n| n.strip_suffix(".meta.json")) else { continue };
            let Ok(meta) = std::fs::read(e.path())
                .map_err(|_| ())
                .and_then(|b| serde_json::from_slice::<Meta>(&b).map_err(|_| ()))
            else {
                warn!("run {id}: can't read what the node kept of it");
                continue;
            };
            let Some(pid) = meta.keeper else { continue };
            let stopped = file(&self.logs, meta.run_id, "stopped").exists();
            info!("picking up run {} (@{}), which the node started before it restarted", meta.run_id, meta.handle);
            self.follow(meta, Keeper::Pid(pid as i32), stopped, None);
        }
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
        let p = |ext: &str| file(&self.logs, s.run_id, ext);
        std::fs::write(p("prompt"), user_line(s.prompt)).map_err(|e| format!("the run's prompt: {e}"))?;
        let _ = std::fs::remove_file(p("in"));
        let fifo = std::ffi::CString::new(p("in").as_os_str().as_encoded_bytes()).map_err(|e| e.to_string())?;
        if unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) } != 0 {
            return Err(format!("the run's input pipe: {}", std::io::Error::last_os_error()));
        }
        let launch = Launch {
            argv: s.argv.clone(),
            env: s.env.clone(),
            folder: s.folder.to_path_buf(),
            model: s.model.clone(),
            connectors: s.connectors.clone(),
        };
        // started off the runtime's threads: the child's chdir into the folder can wait on macOS (wakes.rs)
        let child = off_runtime(|| {
            self.spawn_keeper(s.run_id, &launch.argv, &launch.env, &prepared.env, &launch.folder)
        })?;
        let pid = child.id();
        let meta = Meta {
            run_id: s.run_id,
            handle: s.handle.into(),
            thread: s.thread,
            account: prepared.account.clone(),
            keeper: pid,
            cost_before: self.cost_before(&s.argv),
        };
        let _ = std::fs::write(p("meta.json"), serde_json::to_vec(&meta).unwrap_or_default());
        self.follow(meta, Keeper::Child(child), false, Some(launch));
        Ok(pid.unwrap_or_default())
    }

    /// A keeper for one part of a run: `<keeper> run-keep` in a session of its own, with the run's folder
    /// and environment (the node's own API keys taken out, the hooks' added).
    fn spawn_keeper(
        &self,
        run_id: i64,
        argv: &[String],
        env: &[(String, String)],
        prepared: &[(String, String)],
        folder: &Path,
    ) -> Result<tokio::process::Child, String> {
        let mut cmd = Command::new(&self.keeper);
        cmd.arg("run-keep")
            .arg("--logs")
            .arg(&self.logs)
            .arg("--run")
            .arg(run_id.to_string())
            .arg("--")
            .args(argv)
            .current_dir(folder)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        // a session of its own: the run doesn't end with the node (launchd and a terminal stop the node's group)
        unsafe {
            cmd.pre_exec(|| {
                if libc::setsid() == -1 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
        for k in API_KEY_VARS {
            cmd.env_remove(k);
        }
        cmd.envs(env.iter().map(|(k, v)| (k.as_str(), v.as_str())));
        cmd.envs(prepared.iter().map(|(k, v)| (k.as_str(), v.as_str())));
        cmd.spawn().map_err(|e| format!("starting {}: {e}", argv.first().map(String::as_str).unwrap_or("?")))
    }

    /// Follows a run's output to its end: its steps go to core as it works, and its ending when its
    /// keeper is done. A run that hits its account's limit partway carries on in the same session on
    /// the account the hooks (rota) pick next, twice at most (wake.py's `_move_on`, MB-42).
    fn follow(self: &Arc<Self>, mut meta: Meta, mut keeper: Keeper, stopped: bool, launch: Option<Launch>) {
        let open = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(stopped));
        let held: Arc<Mutex<Vec<Held>>> = Arc::default();
        let input = Input::default();
        let run_id = meta.run_id;
        self.live.lock().unwrap().insert(
            run_id,
            Live {
                handle: meta.handle.clone(),
                thread: meta.thread,
                pid: meta.keeper,
                open: open.clone(),
                stopped: stop.clone(),
                held: held.clone(),
                resumable: launch.as_ref().is_some_and(|l| resume_argv(&l.argv).is_some()),
                input: input.clone(),
            },
        );
        let me = self.clone();
        tokio::spawn(async move {
            let p = |ext: &str| file(&me.logs, run_id, ext);
            let mut moves = 0u32;
            let mut later = 0u32;
            // the session's running cost as its last part said, and the session (for what the run cost)
            let (mut total, mut session): (Option<f64>, Option<String>) = (None, None);
            let mut retried = false;
            let mut fresh = false;
            let mut told: Option<(String, u64)> = None;
            let ending = loop {
                let seen = me.part(run_id, &mut keeper, &open, &input, &mut told).await;
                input.part.fetch_add(1, std::sync::atomic::Ordering::SeqCst); // its turn's end no longer goes in
                let tail = std::fs::read_to_string(p("log")).unwrap_or_default();
                let mut tail: Vec<&str> = tail.lines().rev().take(3).collect::<Vec<_>>().into_iter().rev().collect();
                if !p("exit").exists() && seen.result.is_none() && tail.is_empty() {
                    tail.push("its keeper ended without saying how the session did (the machine restarted?)");
                }
                let stopped = stop.load(std::sync::atomic::Ordering::Relaxed);
                let (status, summary, error, _) = seen.ending(stopped, &tail.join(" | "));
                // the session's running total as its result said, stopped or not
                if let Some(r) = &seen.result {
                    total = r["total_cost_usd"].as_f64().or(total);
                    session = r["session_id"].as_str().map(str::to_string).or(session);
                }
                let limits = last_limits(&p("json"));
                let unsaved = !fresh
                    && (no_conversation(&tail.join(" | ")) || error.as_deref().is_some_and(no_conversation));
                if status == "failed" && !stopped && unsaved {
                    // a resume of a session that was never saved: a new one, under the same id, once
                    fresh = true;
                    if let Some(next) = me.start_again(&mut meta, launch.as_ref(), true, false).await {
                        keeper = Keeper::Child(next);
                        open.store(true, std::sync::atomic::Ordering::Relaxed);
                        continue;
                    }
                }
                if status == "failed" && !stopped && !retried && p("stuck").exists() {
                    // it never started (its keeper stopped it): once more, from the top
                    retried = true;
                    if let Some(next) = me.start_again(&mut meta, launch.as_ref(), fresh, moves + later > 0).await {
                        keeper = Keeper::Child(next);
                        open.store(true, std::sync::atomic::Ordering::Relaxed);
                        continue;
                    }
                }
                if status == "failed" && !stopped && moves < MAX_MOVES && hit_limit(limits.as_ref(), error.as_deref()) {
                    if let Some(next) =
                        me.move_on(&mut meta, launch.as_ref(), moves + 1, error.as_deref(), limits).await
                    {
                        moves += 1;
                        keeper = Keeper::Child(next);
                        open.store(true, std::sync::atomic::Ordering::Relaxed);
                        continue;
                    }
                }
                // posts that came after its turn: its session resumed with them, as another part of this run,
                // after a turn that went well and with no stop since. Taken under the runs' lock with the run's
                // end, so a post comes before (and is answered) or finds no run going (and core gives it back)
                let (posts, resume) = {
                    let mut live = me.live.lock().unwrap();
                    let stopped = stop.load(std::sync::atomic::Ordering::Relaxed);
                    let mut posts = std::mem::take(&mut *held.lock().unwrap());
                    posts.retain(|h| !h.answer.is_closed()); // their prompts gave up: core has them back
                    let resume = !posts.is_empty() && !stopped && status == "done";
                    if !resume {
                        live.remove(&run_id);
                        me.ended_now(run_id);
                    }
                    (posts, resume)
                };
                if !posts.is_empty() {
                    let mut posts = posts;
                    let next = if resume {
                        later += 1;
                        me.carry_on_with(&mut meta, launch.as_ref(), &mut posts, later).await
                    } else {
                        None
                    };
                    // their prompts answer now: refused, core gives the posts back to the agent's inbox
                    for h in posts {
                        let _ = h.answer.send(next.is_some());
                    }
                    if let Some(next) = next {
                        keeper = Keeper::Child(next);
                        open.store(true, std::sync::atomic::Ordering::Relaxed);
                        continue;
                    }
                    if resume && stop.load(std::sync::atomic::Ordering::Relaxed) {
                        break ("cancelled", None, Some("stopped from the app".into()), total);
                    }
                }
                break (status, summary, error, total);
            };
            let (status, summary, error, total) = ending;
            {
                me.live.lock().unwrap().remove(&run_id);
                me.ended_now(run_id);
            }
            let cost = me.run_cost(session.as_deref(), total, meta.cost_before);
            match &error {
                Some(e) => info!("run {run_id} {status}: {e}"),
                None => info!("run {run_id} {status}"),
            }
            let body = json!({"status": status, "summary": summary, "error": error, "cost_usd": cost});
            let reported =
                jobs::patch(&me.stream, &format!("/v1/node/runs/{run_id}"), &body, &format!("run {run_id}")).await;
            let hooks = me.hooks.lock().unwrap().clone();
            if let Some(h) = hooks {
                h.ended(json!({"run": run_id, "handle": meta.handle, "client": "claude", "account": meta.account,
                               "status": status, "error": error, "limits": last_limits(&p("json"))}))
                    .await;
            }
            if reported {
                // kept otherwise: the node started next reports it again
                for ext in ["meta.json", "in", "prompt", "exit", "stopped", "stuck"] {
                    let _ = std::fs::remove_file(p(ext));
                }
            }
        });
    }

    /// One part of a run (all of it, unless it moves): its output read as its keeper writes it, steps
    /// told to core, its input closed at its result. Returns what it said once its keeper is done.
    async fn part(
        &self,
        run_id: i64,
        keeper: &mut Keeper,
        open: &std::sync::atomic::AtomicBool,
        input: &Input,
        told: &mut Option<(String, u64)>,
    ) -> Seen {
        let p = |ext: &str| file(&self.logs, run_id, ext);
        let mut pos = 0u64;
        let mut pending: Vec<u8> = Vec::new();
        let mut seen = Seen::default();
        let mut last_look = false;
        loop {
            let more = read_from(&p("json"), pos);
            pos += more.len() as u64;
            pending.extend_from_slice(&more);
            while let Some(i) = pending.iter().position(|b| *b == b'\n') {
                let line: Vec<u8> = pending.drain(..=i).collect();
                let line = String::from_utf8_lossy(&line[..line.len() - 1]).into_owned();
                if seen.take(&line) {
                    let now = (seen.activity.clone().unwrap_or_default(), seen.steps);
                    if told.as_ref() != Some(&now) {
                        let body = json!({"activity": now.0, "steps": now.1});
                        let stream = self.stream.clone();
                        tokio::spawn(async move {
                            jobs::patch(&stream, &format!("/v1/node/runs/{run_id}"), &body, &format!("run {run_id}"))
                                .await
                        });
                        *told = Some(now);
                    }
                }
                if seen.result.is_some() && open.swap(false, std::sync::atomic::Ordering::Relaxed) {
                    // its turn is over: closing its input ends the session. After any post being written, and
                    // whole, on the blocking pool: a full pipe waits for the keeper rather than losing it
                    let (fifo, input) = (p("in"), input.clone());
                    let part = input.part.load(std::sync::atomic::Ordering::SeqCst);
                    tokio::task::spawn_blocking(move || {
                        let _one = input.writing.lock().unwrap();
                        let still = || input.part.load(std::sync::atomic::Ordering::SeqCst) == part;
                        if say_whole(&fifo, END_INPUT, END_WAIT, still) != Said::In && still() {
                            warn!("run {run_id}: couldn't close its input at its turn's end");
                        }
                    });
                }
            }
            if !more.is_empty() {
                continue;
            }
            if last_look {
                break;
            }
            if p("exit").exists() || keeper.gone() {
                last_look = true; // one more read for what it said last
                continue;
            }
            tokio::time::sleep(std::time::Duration::from_millis(150)).await;
        }
        if let Keeper::Child(c) = keeper {
            let _ = c.wait().await;
        }
        seen
    }

    /// A run that hit its account's limit: the hooks hear it ended limited, then pick an account again;
    /// on another one the same session carries on there (`--resume`, told why first). None: it can't
    /// (no hooks, no launch kept, nowhere else to go), and it fails as it would have.
    /// A run whose session never started (stuck at start), or whose `--resume` found nothing to resume
    /// (`fresh`: a new session under the same id): its keeper started again, with the same prompt, on the
    /// account the hooks pick now.
    async fn start_again(
        &self,
        meta: &mut Meta,
        launch: Option<&Launch>,
        fresh: bool,
        resumed: bool,
    ) -> Option<tokio::process::Child> {
        let launch = launch?;
        // a part after the first was its session resumed: so is this one, rather than begun under its id again
        let argv = match (fresh, resumed) {
            (true, _) => fresh_argv(&launch.argv)?,
            (false, true) => resume_argv(&launch.argv)?,
            (false, false) => launch.argv.clone(),
        };
        if fresh {
            meta.cost_before = Some(0.0); // a new session under the same id
        }
        let run_id = meta.run_id;
        let hooks = self.hooks.lock().unwrap().clone();
        let got = match hooks {
            Some(h) => {
                h.prepare(json!({"run": run_id, "handle": meta.handle, "client": "claude",
                                 "folder": launch.folder.to_string_lossy(), "model": launch.model,
                                 "connectors": launch.connectors}))
                    .await
            }
            None => Prepared::default(),
        };
        let p = |ext: &str| file(&self.logs, run_id, ext);
        let _ = std::fs::rename(p("json"), self.logs.join(format!("run-{run_id}-stuck.json")));
        for ext in ["exit", "stuck"] {
            let _ = std::fs::remove_file(p(ext));
        }
        let child = match off_runtime(|| self.spawn_keeper(run_id, &argv, &launch.env, &got.env, &launch.folder)) {
            Ok(c) => c,
            Err(e) => {
                warn!("run {run_id}: couldn't start it again: {e}");
                return None;
            }
        };
        if fresh {
            warn!("run {run_id}: its session was never saved, so it starts as a new one");
        } else {
            warn!("run {run_id}: its session never started; starting it again");
        }
        if got.account.is_some() {
            meta.account = got.account;
        }
        meta.keeper = child.id();
        let _ = std::fs::write(p("meta.json"), serde_json::to_vec(&*meta).unwrap_or_default());
        self.new_keeper(run_id, child.id());
        Some(child)
    }

    async fn move_on(
        &self,
        meta: &mut Meta,
        launch: Option<&Launch>,
        n: u32,
        error: Option<&str>,
        limits: Option<Value>,
    ) -> Option<tokio::process::Child> {
        let launch = launch?;
        let argv = resume_argv(&launch.argv)?;
        let hooks = self.hooks.lock().unwrap().clone()?;
        let run_id = meta.run_id;
        hooks
            .ended(json!({"run": run_id, "handle": meta.handle, "client": "claude", "account": meta.account,
                          "status": "limited", "error": error, "limits": limits}))
            .await;
        let got = hooks
            .prepare(json!({"run": run_id, "handle": meta.handle, "client": "claude",
                            "folder": launch.folder.to_string_lossy(), "model": launch.model,
                            "connectors": launch.connectors}))
            .await;
        if got.account.is_none() || got.account == meta.account {
            return None;
        }
        let p = |ext: &str| file(&self.logs, run_id, ext);
        // the part before keeps its own log beside the new one's
        let _ = std::fs::rename(p("json"), self.logs.join(format!("run-{run_id}-{n}.json")));
        let _ = std::fs::remove_file(p("exit"));
        std::fs::write(p("prompt"), user_line(CARRY_ON)).ok()?;
        let child = match off_runtime(|| {
            self.spawn_keeper(run_id, &argv, &launch.env, &got.env, &launch.folder)
        }) {
            Ok(c) => c,
            Err(e) => {
                warn!("run {run_id}: couldn't carry on on {}: {e}", got.account.as_deref().unwrap_or("?"));
                return None;
            }
        };
        info!(
            "run {run_id} hit {}'s limit: carrying on on {}",
            meta.account.as_deref().unwrap_or("its account"),
            got.account.as_deref().unwrap_or("?")
        );
        meta.account = got.account;
        meta.keeper = child.id();
        let _ = std::fs::write(p("meta.json"), serde_json::to_vec(&*meta).unwrap_or_default());
        self.new_keeper(run_id, child.id());
        Some(child)
    }

    /// A run's next part's keeper: its pid kept, and its process group ended at once if the run was stopped
    /// while it started (a stop meanwhile ended the part before's, which had gone).
    fn new_keeper(&self, run_id: i64, pid: Option<u32>) -> bool {
        let mut live = self.live.lock().unwrap();
        let Some(l) = live.get_mut(&run_id) else { return false };
        l.pid = pid;
        let stopped = l.stopped.load(std::sync::atomic::Ordering::Relaxed);
        if let (true, Some(pid)) = (stopped, pid) {
            end_group(pid);
        }
        stopped
    }

    fn ended_now(&self, run_id: i64) {
        let mut ended = self.ended.lock().unwrap();
        ended.retain(|(_, at)| at.elapsed() < ENDED_KEPT);
        ended.push_back((run_id, std::time::Instant::now()));
    }

    /// Whether the run ended here in the last couple of minutes (its end is reported, or on its way).
    pub fn ended_lately(&self, run_id: i64) -> bool {
        self.ended.lock().unwrap().iter().any(|(id, at)| *id == run_id && at.elapsed() < ENDED_KEPT)
    }

    fn session_costs(&self) -> std::sync::MutexGuard<'_, Option<HashMap<String, f64>>> {
        let mut costs = self.costs.lock().unwrap();
        if costs.is_none() {
            let path = self.logs.join("session-costs.json");
            *costs = Some(std::fs::read(&path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default());
        }
        costs
    }

    /// Its session's running cost as a run begins, from its command line: a new session's (`--session-id`)
    /// is none; a resumed one's is what its last run here left it at; None when that isn't known.
    fn cost_before(&self, argv: &[String]) -> Option<f64> {
        let after = |flag: &str| argv.windows(2).find(|w| w[0] == flag).map(|w| w[1].clone());
        if after("--session-id").is_some() {
            return Some(0.0);
        }
        let session = after("--resume")?;
        self.session_costs().as_ref().and_then(|c| c.get(&session).copied())
    }

    /// What a run cost. Claude Code's `total_cost_usd` is its session's running total, kept on `--resume`
    /// (run 1943: $20.02 when it moved accounts, $23.92 at its end), so a run's own is that less what the
    /// session had when the run began ([`Meta::cost_before`]); its total is kept by session for the next.
    /// None when that isn't known; as said when no session's named. A total below it is a session begun
    /// again: all of it is this run's.
    fn run_cost(&self, session: Option<&str>, total: Option<f64>, before: Option<f64>) -> Option<f64> {
        let total = total?;
        let Some(session) = session else { return Some(total) };
        {
            let mut costs = self.session_costs();
            let kept = costs.get_or_insert_with(HashMap::new);
            kept.insert(session.to_string(), total);
            let path = self.logs.join("session-costs.json");
            let tmp = self.logs.join("session-costs.json.tmp");
            if std::fs::write(&tmp, serde_json::to_vec(&*kept).unwrap_or_default()).is_ok() {
                let _ = std::fs::rename(&tmp, &path);
            }
        }
        let before = before?;
        let own = if total >= before { total - before } else { total };
        Some((own * 1e6).round() / 1e6)
    }

    /// The posts, into the run's input while its turn is open (checked as it's written, after any other
    /// write, so they never follow its turn's end in), whole, on the blocking pool.
    async fn say_to(
        &self,
        run_id: i64,
        text: &str,
        open: Arc<std::sync::atomic::AtomicBool>,
        input: Input,
    ) -> Result<i64, String> {
        let (fifo, line) = (file(&self.logs, run_id, "in"), user_line(text).trim_end().to_string());
        let said = tokio::task::spawn_blocking(move || {
            let _one = input.writing.lock().unwrap();
            if !open.load(std::sync::atomic::Ordering::SeqCst) {
                return None;
            }
            Some(say_whole(&fifo, &line, SAY_WAIT, || true))
        })
        .await
        .map_err(|e| format!("giving run {run_id} the posts: {e}"))?;
        match said {
            Some(Said::In) => Ok(run_id),
            None => Err(format!("run {run_id} has finished its turn")),
            Some(_) => Err(format!("giving run {run_id} the posts: its input pipe is gone")),
        }
    }

    /// A run whose turn ended with posts held for it: the same session resumed (`--resume`) with them, on the
    /// account the hooks pick now, the part before keeping its own log. None: it can't (no launch kept).
    async fn carry_on_with(
        &self,
        meta: &mut Meta,
        launch: Option<&Launch>,
        posts: &mut Vec<Held>,
        n: u32,
    ) -> Option<tokio::process::Child> {
        let launch = launch?;
        let argv = resume_argv(&launch.argv)?;
        let run_id = meta.run_id;
        let hooks = self.hooks.lock().unwrap().clone();
        let got = match hooks {
            Some(h) => {
                h.prepare(json!({"run": run_id, "handle": meta.handle, "client": "claude",
                                 "folder": launch.folder.to_string_lossy(), "model": launch.model,
                                 "connectors": launch.connectors}))
                    .await
            }
            None => Prepared::default(),
        };
        let p = |ext: &str| file(&self.logs, run_id, ext);
        let _ = std::fs::rename(p("json"), self.logs.join(format!("run-{run_id}-posts-{n}.json")));
        let _ = std::fs::remove_file(p("exit"));
        // their prompts that gave up while the hooks prepared it: core has those back
        posts.retain(|h| !h.answer.is_closed());
        if posts.is_empty() {
            return None;
        }
        let text = posts.iter().map(|h| h.text.as_str()).collect::<Vec<_>>().join("\n\n");
        std::fs::write(p("prompt"), user_line(&text)).ok()?;
        let child = match off_runtime(|| self.spawn_keeper(run_id, &argv, &launch.env, &got.env, &launch.folder)) {
            Ok(c) => c,
            Err(e) => {
                warn!("run {run_id}: couldn't resume it with the posts held for it: {e}");
                return None;
            }
        };
        info!("run {run_id}: resumed with the posts that came after its turn");
        if got.account.is_some() {
            meta.account = got.account;
        }
        meta.keeper = child.id();
        let _ = std::fs::write(p("meta.json"), serde_json::to_vec(&*meta).unwrap_or_default());
        if self.new_keeper(run_id, child.id()) {
            return None; // stopped while it started: the posts weren't taken in
        }
        Some(child)
    }

    /// New posts for the agent's run going on, from any thread: they reach the session at its next step. Once
    /// its turn is over they're held for up to HELD_WAIT, and if it ends meanwhile (as `claude -p` does, a
    /// second or two after its turn) its session is resumed with them (thread 6216 [6324]: refused, they
    /// waited for the agent's next wake, since core doesn't wake it for them again). Answered once the resume
    /// has started; one that lives on, or can't be resumed, is refused them, so core gives them back and a
    /// session its own tasks keep going reads them in its inbox.
    pub async fn prompt(&self, handle: &str, text: &str) -> Result<i64, String> {
        let (run_id, open, waiting, flag, input) = {
            let live = self.live.lock().unwrap();
            let Some((id, l)) = live.iter().find(|(_, l)| l.handle == handle) else {
                return Err(format!("@{handle} has no run going"));
            };
            let open = l.open.load(std::sync::atomic::Ordering::Relaxed);
            let mut waiting = None;
            if !open && l.resumable && !l.stopped.load(std::sync::atomic::Ordering::Relaxed) {
                static HELD: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
                let n = HELD.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let (answer, heard) = tokio::sync::oneshot::channel();
                l.held.lock().unwrap().push(Held { n, text: text.to_string(), answer });
                waiting = Some((n, heard, l.held.clone(), l.open.clone()));
            }
            (*id, open, waiting, l.open.clone(), l.input.clone())
        };
        let Some((n, mut heard, held, open_now)) = waiting else {
            if !open {
                return Err(format!("@{handle}'s run {run_id} has finished its turn"));
            }
            return self.say_to(run_id, text, flag, input).await;
        };
        let _gone = TakeBack { n, held: held.clone() };
        let refused = || Err(format!("@{handle}'s run {run_id} couldn't be resumed with the posts"));
        let until = tokio::time::Instant::now() + HELD_WAIT;
        loop {
            match heard.try_recv() {
                Ok(true) => {
                    info!("run {run_id}: resumed with posts for @{handle} that came after its turn");
                    return Ok(run_id);
                }
                Ok(false) | Err(tokio::sync::oneshot::error::TryRecvError::Closed) => return refused(),
                Err(tokio::sync::oneshot::error::TryRecvError::Empty) => {}
            }
            // a part started since (these came while it was starting): straight into it
            if open_now.load(std::sync::atomic::Ordering::Relaxed) {
                if let Some(text) = take_back(&held, n) {
                    return self.say_to(run_id, &text, flag, input).await;
                }
            }
            if tokio::time::Instant::now() >= until {
                if take_back(&held, n).is_some() {
                    return Err(format!("@{handle}'s run {run_id} has finished its turn and is still going"));
                }
                // taken as the run ended: its resume is starting (the hooks' prepare first)
                return match tokio::time::timeout(ANSWER_WAIT, heard).await {
                    Ok(Ok(true)) => Ok(run_id),
                    _ => refused(),
                };
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
    }

    /// Ends the agent's run, if one is going: it's cancelled.
    pub fn stop(&self, handle: &str) -> Option<i64> {
        let live = self.live.lock().unwrap();
        let (id, l) = live.iter().find(|(_, l)| l.handle == handle)?;
        l.stopped.store(true, std::sync::atomic::Ordering::Relaxed);
        let _ = std::fs::write(file(&self.logs, *id, "stopped"), ""); // a node started later knows too
        if let Some(pid) = l.pid {
            end_group(pid);
        }
        warn!("run {id}: stopped");
        Some(*id)
    }
}

/// What a file holds from `pos` on (nothing if it isn't there yet).
fn read_from(path: &Path, pos: u64) -> Vec<u8> {
    use std::io::{Read, Seek, SeekFrom};
    let mut out = Vec::new();
    if let Ok(mut f) = std::fs::File::open(path) {
        if f.seek(SeekFrom::Start(pos)).is_ok() {
            let _ = f.read_to_end(&mut out);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fifo(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("pointman-say-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("in");
        let c = std::ffi::CString::new(path.as_os_str().as_encoded_bytes()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
        path
    }

    #[test]
    fn a_line_longer_than_the_pipe_goes_in_whole_as_its_reader_reads() {
        use std::io::Read;
        let path = fifo("long");
        let reader = {
            let path = path.clone();
            std::thread::spawn(move || {
                let mut f = std::fs::File::open(&path).unwrap();
                let (mut got, mut buf) = (Vec::new(), [0u8; 4096]);
                while let Ok(n) = f.read(&mut buf) {
                    if n == 0 {
                        break;
                    }
                    got.extend_from_slice(&buf[..n]);
                    std::thread::sleep(std::time::Duration::from_millis(1)); // a slow reader
                }
                got
            })
        };
        let line = "y".repeat(300_000);
        assert_eq!(say_whole(&path, &line, std::time::Duration::from_secs(5), || true), Said::In);
        let got = reader.join().unwrap();
        assert_eq!(got.len(), 300_001);
        assert!(got.ends_with(b"y\n"));
    }

    #[test]
    fn a_line_with_no_reader_or_no_longer_wanted_doesnt_go_in() {
        let path = fifo("none");
        let started = std::time::Instant::now();
        assert_eq!(say_whole(&path, "hello", std::time::Duration::from_millis(300), || true), Said::NotIn);
        assert!(started.elapsed() >= std::time::Duration::from_millis(300), "it waited for a reader");
        let started = std::time::Instant::now();
        assert_eq!(say_whole(&path, "hello", std::time::Duration::from_secs(5), || false), Said::NotIn);
        assert!(started.elapsed() < std::time::Duration::from_secs(1), "given up at once");
    }

    #[test]
    fn a_limit_is_its_rejected_event_or_its_words() {
        assert!(hit_limit(Some(&json!({"status": "rejected"})), None));
        assert!(!hit_limit(Some(&json!({"status": "allowed_warning"})), Some("the session ended without a result")));
        assert!(hit_limit(None, Some("You've hit your limit · resets 11:20am (Asia/Makassar)")));
        assert!(hit_limit(None, Some("You've hit your monthly spend limit · raise it at claude.ai")));
        assert!(!hit_limit(None, None));
    }

    #[test]
    fn a_run_carries_on_by_resuming_its_session() {
        let a = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            resume_argv(&a(&["claude", "-p", "--session-id", "3b64", "--model", "opus"])),
            Some(a(&["claude", "-p", "--resume", "3b64", "--model", "opus"]))
        );
        assert_eq!(
            resume_argv(&a(&["claude", "-p", "--resume", "3b64"])),
            Some(a(&["claude", "-p", "--resume", "3b64"]))
        );
        assert_eq!(resume_argv(&a(&["claude", "-p"])), None); // no session to carry on
    }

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
