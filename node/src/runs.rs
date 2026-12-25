//! Runs for agents that aren't resident: one woken for a post runs as `claude -p` and ends with its turn
//! (James, thread 649 [4328]: "lets get to rust-only today"). The Python node's waker did these; core
//! now sends them as `agent.wake` with `resident: false` to a node that takes `agent.run`
//! (waking.py's RUNS), and this does what wake.py's live runs did:
//!
//! - **Start:** the command line [`crate::wakes`] builds, as `-p` with stream-json in and out; the prompt
//!   goes in as the first user message, so posts that come while it works can follow (`agent.prompt`).
//! - **While it works:** each tool call is a step; what it's doing goes to core when it changes
//!   (`PATCH /v1/node/runs/{id}` with `activity` and `steps`): a traced run's first step, its later ones with its
//!   trace's events (traces.rs, VEL-9). Everything it says is kept in its log.
//! - **End:** at its `result` the node closes its input, so the session ends; the run is done with the
//!   result's text and cost, or failed with why. `agent.stop` ends it early, as cancelled.
//! - **Restarts:** a keeper process holds each run's input and output ([`keep`], in a session of its own),
//!   so a run carries on while the node restarts, and the node started next picks it up ([`Runs::adopt`]):
//!   its steps, posts into it, and its end, even one that came while the node was down. On Linux, systemd
//!   stops the unit's whole cgroup, keepers too: there the next node reports such a run failed rather
//!   than leaving it running in core forever.
//! - **Live sessions** (a voice call's, docs/dev/call.md "Live sessions"; VOICE-6): a run whose input stays open
//!   after each turn, given no first message, its output read every 20 ms. What it says as it goes goes to the
//!   extension that joined it ([`LiveOut`]): `agents.text`, `agents.tool`, `agents.turn` and, once, `agents.left`,
//!   numbered by one `seq` from 0. The extension's `say`s go into its input, an interrupt stops its turn, and a
//!   leave closes its input, which ends it. It never carries on elsewhere (another account, after a restart): a
//!   node started later closes one it picks up at its turn's end, as any run.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::AtomicU64;
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};
use tokio::process::Command;
use tracing::{info, warn};

use crate::harnessspec::{HarnessSpec, Event, LiveEvent, Outcome};
use crate::extensions::wire::{
    self, agents_left_request, agents_tool_request, session_ended_request, AgentsLeftRequest, AgentsTextRequest,
    AgentsToolRequest, AgentsTurnRequest, SessionEndedRequest, SessionPrepareRequest,
};
use crate::jobs;
use crate::stream::Stream;

/// The board's tools in a few words (wake.py's BOARD_STEPS).
fn board_step(tool: &str) -> &'static str {
    match tool {
        "create_post" => "Posting on the board",
        "get_channel" | "list_posts" => "Reading the channel",
        "get_thread" => "Reading the thread",
        "take_inbox" | "list_inbox" => "Checking its inbox",
        "share_file" => "Sharing a file",
        "get_file" => "Looking at a file",
        "get_post" => "Reading a message",
        "list_available" => "Seeing who's around",
        "create_reaction" => "Reacting to a post",
        // history, not an alias: run logs from before the switch (TYPES-12) name the tools as they were then
        "post_message" => "Posting on the board",
        "read_thread" => "Reading the thread",
        "check_inbox" => "Checking its inbox",
        "wait_for_inbox" => "Waiting for an answer",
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

/// The most of a tool call's words a call's devices are sent.
const CALLED_MOST: usize = 80;

/// A tool call as everyone in a voice call sees it (the `step` event, docs/dev/call.md): from the tool's name and its
/// target only. Never [`step_text`]'s description, a command, a file's contents, a post's words or a channel's name:
/// not everyone in the call may see those.
pub fn called_text(name: &str, input: &Value) -> String {
    let file = input["file_path"].as_str().or(input["notebook_path"].as_str());
    let file = file.and_then(|f| Path::new(f).file_name()).map(|f| f.to_string_lossy());
    let file = file.as_deref().unwrap_or("a file");
    let board = name.strip_prefix("mcp__pointman__").or(name.strip_prefix("mcp__message-board__"));
    let said = match board.unwrap_or(name) {
        "Read" => format!("Read {file}"),
        "Edit" | "MultiEdit" | "NotebookEdit" => format!("Edited {file}"),
        "Write" => format!("Wrote {file}"),
        "Bash" => "Ran a command".into(),
        "Grep" | "Glob" => "Searched the code".into(),
        "WebSearch" => "Searched the web".into(),
        "WebFetch" => "Read a web page".into(),
        "create_post" if board.is_some() => match input["in_thread"].is_null() && input["reply_to"].is_null() {
            true => "Posted in a channel".into(),
            false => "Replied in a thread".into(),
        },
        "get_channel" if board.is_some() => "Read a channel".into(),
        "get_thread" if board.is_some() => "Read a thread".into(),
        "get_post" if board.is_some() => "Read a post".into(),
        "search_posts" if board.is_some() => "Searched the posts".into(),
        "share_file" if board.is_some() => "Shared a file".into(),
        // an MCP server's tool by its own name, without the server's
        other => {
            format!("Used {}", other.strip_prefix("mcp__").and_then(|o| o.split_once("__")).map_or(other, |(_, t)| t))
        }
    };
    // one line, whatever a file is called
    let said = said
        .split(|c: char| c.is_whitespace() || c.is_control())
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    match said.chars().count() > CALLED_MOST {
        true => said.chars().take(CALLED_MOST - 1).chain(['…']).collect(),
        false => said,
    }
}

/// One user message, as stream-json takes it.
pub fn user_line(text: &str) -> String {
    let mut line = json!({"type": "user", "message": {"role": "user", "content": text}}).to_string();
    line.push('\n');
    line
}

/// A call's turn as one user message (VOICE-33): what's shared first, each caption with its image after it, then the
/// words; the words alone when nothing is.
pub fn user_line_shown(text: &str, shown: &[crate::types::pointman::v1::call_relay_frame::Shown]) -> String {
    if shown.is_empty() {
        return user_line(text);
    }
    let content = crate::call_sight::content(text, shown);
    let mut line = json!({"type": "user", "message": {"role": "user", "content": content}}).to_string();
    line.push('\n');
    line
}

/// What a run's stream says so far, read by its harness's spec ([`HarnessSpec::events`]): steps, what it's doing now,
/// and its result once it has one.
#[derive(Clone)]
pub struct Seen {
    spec: &'static dyn HarnessSpec,
    pub steps: u64,
    pub activity: Option<String>,
    pub result: Option<Outcome>,
    /// the background tasks its session has going (Claude Code's `background_tasks_changed`)
    pub background: usize,
    /// its turn is over: a result since its last step
    pub idle: bool,
    /// the context its last model call read (MB-684), reported at the run's end
    pub context: Option<u64>,
    /// when a background task's end came while it was idle: the turn that starts is waited for, TURN_WAIT at most
    woke: Option<std::time::Instant>,
    /// a task ended during its turn and no tool result of its own has come since to carry it: the session takes it as
    /// a turn of its own after this one's result
    unread: bool,
}

/// How long a background task's end that came while the session was idle holds its input open for the turn it
/// starts. That turn's `init` came 36 to 95 ms after it in @tube-runtime's and @judge-a's runs (MB-1137); one that
/// starts nothing is idle again after this.
const TURN_WAIT: std::time::Duration = std::time::Duration::from_secs(10);

impl Seen {
    pub fn new(spec: &'static dyn HarnessSpec) -> Seen {
        Seen { spec, steps: 0, activity: None, result: None, background: 0, idle: false, context: None, woke: None, unread: false }
    }

    /// One line of the stream. True when what it's doing changed (worth telling core).
    pub fn take(&mut self, line: &str) -> bool {
        let mut changed = false;
        for event in self.spec.events(line) {
            match event {
                Event::Message { .. } => (self.idle, self.woke) = (false, None),
                // the turn a task's end started: its result ends it
                Event::Started { .. } => self.woke = None,
                // an idle session takes a task's end as a turn of its own: its input closed before that turn's
                // result, the session lived on deaf, refusing posts for hours (MB-1137)
                // (or while one is still awaited: no turn is going, so it waits afresh)
                Event::TaskEnded if self.idle || self.woke.is_some() => {
                    (self.idle, self.woke) = (false, Some(std::time::Instant::now()))
                }
                Event::TaskEnded => self.unread = true,
                Event::ToolResult => self.unread = false,
                Event::ToolUse { activity } => {
                    (self.idle, self.woke) = (false, None);
                    self.steps += 1;
                    if let Some(now) = activity {
                        self.activity = Some(now);
                        changed = true;
                    }
                }
                Event::Result(r) => {
                    self.result = Some(r);
                    // a task's end its turn never read starts the next turn: waited for, as one that came while idle
                    let unread = std::mem::take(&mut self.unread);
                    (self.idle, self.woke) = (!unread, unread.then(std::time::Instant::now));
                }
                Event::Background { tasks } => self.background = tasks,
                Event::Context { tokens } => self.context = Some(tokens),
                // the account's limits are read from its log as the run ends ([`HarnessSpec::last_limits`])
                Event::Limit { .. } | Event::Turn { .. } | Event::PermissionRequest { .. } => {}
            }
        }
        changed
    }

    /// Its turn is over and nothing is left going: closing its input now ends its session. A turn that ends
    /// with background tasks going (a watcher on a PR) keeps the session alive until they finish, so its
    /// input stays open meanwhile, and posts for it go in: closed, @resolvedoc's run 3998 lived on for 2 h
    /// refusing every post as "finished its turn", and nothing woke it (PFE-40).
    pub fn done(&self) -> bool {
        self.done_by(std::time::Instant::now())
    }

    /// [`Seen::done`] at `now`: a task's end whose turn never started stops holding it open after TURN_WAIT.
    fn done_by(&self, now: std::time::Instant) -> bool {
        let idle = self.idle || self.woke.is_some_and(|at| now.duration_since(at) >= TURN_WAIT);
        self.result.is_some() && idle && self.background == 0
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
        let (cost, text) = (r.cost, r.text.clone());
        if r.error {
            let why = if text.is_empty() { "the session ended with an error".to_string() } else { text };
            return ("failed", None, Some(why.chars().take(1000).collect()), cost);
        }
        ("done", Some(text.chars().take(2000).collect()), None, cost)
    }
}

/// What the session hooks (the extension host: rota) say before a run: its env and the account it's on.
#[derive(Default, Clone)]
pub struct Prepared {
    /// A required credential could not be delivered: no process may start.
    pub error: Option<String>,
    pub env: Vec<(String, String)>,
    pub account: Option<String>,
}

impl Prepared {
    fn without_hooks(spec: &dyn HarnessSpec) -> Self {
        Self {
            error: spec.harness_key().map(|_| "the harness's vault key delivery is not available".into()),
            ..Default::default()
        }
    }
}

// Prepared env can contain vault values. Debug output must never expose them.
impl std::fmt::Debug for Prepared {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Prepared")
            .field("env", &self.env.iter().map(|(k, _)| k).collect::<Vec<_>>())
            .field("account", &self.account)
            .field("error", &self.error)
            .finish()
    }
}

/// The session hooks (patchbay's extension host, as the Python node's RunHooks): before each run, and after. What
/// they hear is the extensions' `session.prepare` and `session.ended` as they go (TYPES-9).
pub trait Hooks: Send + Sync {
    fn prepare(
        &self,
        info: SessionPrepareRequest,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Prepared> + Send + '_>>;
    fn ended(
        &self,
        info: SessionEndedRequest,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send + '_>>;
}

/// What the hooks hear before a run starts.
fn preparing(
    run_id: i64,
    handle: &str,
    harness: &str,
    folder: &Path,
    model: Option<&str>,
    connectors: &[String],
) -> SessionPrepareRequest {
    SessionPrepareRequest {
        run: wire::run_id(run_id).into(),
        agent: wire::member(handle).into(),
        harness: harness.to_string(),
        folder: folder.to_string_lossy().into_owned(),
        model: model.map(str::to_string),
        connectors: connectors.to_vec(),
        ..Default::default()
    }
}

/// What the hooks hear when a run ends: `status` is done, failed, cancelled or limited (it hit its account's limit).
fn ended_with(
    run_id: i64,
    meta: &Meta,
    status: &str,
    error: Option<&str>,
    limits: Option<Value>,
) -> SessionEndedRequest {
    use session_ended_request::Status;
    SessionEndedRequest {
        run: wire::run_id(run_id).into(),
        agent: wire::member(&meta.handle).into(),
        harness: meta.harness.clone(),
        account: meta.account.clone(),
        status: match status {
            "done" => Status::STATUS_DONE,
            "failed" => Status::STATUS_FAILED,
            "cancelled" => Status::STATUS_CANCELLED,
            "limited" => Status::STATUS_LIMITED,
            _ => Status::STATUS_UNSPECIFIED,
        }
        .into(),
        error: error.map(str::to_string),
        limits: limits.as_ref().map(wire::to_struct).into(),
        ..Default::default()
    }
}

fn tool_note(
    live: &wire::RunRef,
    seq: i64,
    (id, name, text): (String, String, String),
    state: agents_tool_request::State,
) -> AgentsToolRequest {
    AgentsToolRequest { live: live.clone().into(), seq, name, state: state.into(), id, text, ..Default::default() }
}

/// What a live session says to the extension that joined it (`agents.text`, `agents.tool`, `agents.turn` and, last,
/// `agents.left`).
#[derive(Debug)]
pub enum LiveNote {
    Text(AgentsTextRequest),
    Tool(AgentsToolRequest),
    Turn(AgentsTurnRequest),
    Left(AgentsLeftRequest),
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

/// Where a live session's events go (the extension that joined it). False once nothing takes them (the extension
/// stopped), and the session leaves.
pub type LiveOut = Arc<dyn Fn(LiveNote) -> bool + Send + Sync>;
/// How often a live session's output is read (a run's otherwise): its words go on to be spoken.
const LIVE_EVERY: std::time::Duration = std::time::Duration::from_millis(20);
const RUN_EVERY: std::time::Duration = std::time::Duration::from_millis(150);

/// How often a run moves to another account after hitting its account's limit (wake.py's MAX_MOVES, MB-42).
const MAX_MOVES: u32 = 2;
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

pub(crate) fn start_grace() -> std::time::Duration {
    let secs = std::env::var("POINTMAN_RUN_START_GRACE").ok().and_then(|v| v.parse().ok()).unwrap_or(START_GRACE_SECS);
    std::time::Duration::from_secs(secs)
}
/// How long a run's input may have been closed while its session lives on before a post for it ends it, so a new run
/// on its session takes the post (MB-1137). A run ends within 1.3 s of its turn's last result (227 runs, 15-16 Dec):
/// one still going this long after is held up by its background tasks, and can't take a post again.
/// `POINTMAN_DEAF_GRACE` (seconds) for tests.
const DEAF_GRACE_SECS: u64 = 30;

/// What a run that moved is told first (wake.py's CARRY_ON).
const CARRY_ON: &str = "Your account hit its usage limit partway through this, so the node has moved this session to \
                        another account. Carry on from where you stopped, then reply as usual.";

/// What a run the machine's restart ended is told first, when it carries on (thread 7940 [11763]).
const RESTARTED: &str =
    "The machine restarted partway through this. Carry on from where you stopped, then reply as usual.";

/// When this machine last started, for telling a run a restart ended from one whose keeper's pid lives on
/// (after a reboot another process can have it). `POINTMAN_BOOT_TIME` (Unix seconds) stands in for tests.
fn boot_time() -> Option<std::time::SystemTime> {
    let at = |secs: u64| std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs);
    if let Some(secs) = std::env::var("POINTMAN_BOOT_TIME").ok().and_then(|v| v.parse().ok()) {
        return Some(at(secs));
    }
    #[cfg(target_os = "macos")]
    {
        let mut tv = libc::timeval { tv_sec: 0, tv_usec: 0 };
        let mut size = std::mem::size_of::<libc::timeval>();
        // SAFETY: kern.boottime is a struct timeval, written into one of its own size
        let ok = unsafe {
            libc::sysctlbyname(
                c"kern.boottime".as_ptr(),
                (&mut tv as *mut libc::timeval).cast(),
                &mut size,
                std::ptr::null_mut(),
                0,
            )
        } == 0;
        (ok && tv.tv_sec > 0).then(|| at(tv.tv_sec as u64))
    }
    #[cfg(not(target_os = "macos"))]
    {
        let stat = std::fs::read_to_string("/proc/stat").ok()?;
        stat.lines().find_map(|l| l.strip_prefix("btime "))?.trim().parse().ok().map(at)
    }
}

/// Whether a run's keeper ended by a signal, as everything does when the machine shuts down: no exit
/// code at all, one past 128 (a session that caught it, 143 for SIGTERM), or -1 (the keeper's own word
/// for a child a signal ended).
fn ended_by_signal(exit: &Path) -> bool {
    match std::fs::read_to_string(exit) {
        Err(_) => true,
        Ok(code) => code.trim().parse::<i32>().is_ok_and(|c| c >= 128 || c == -1),
    }
}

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

/// What a run was started with, so it can carry on on another account. A Claude Code run's is kept in its
/// meta.json too, so a node started later can move it as well: four runs picked up after restarts failed at
/// the Mac's limit with another account free (James, thread 8028 [10107]). Its environment there is the
/// node's own (MB_RUN_ID, PATH): the hooks' (an account's token) is never in it, and a Codex run's isn't kept.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Launch {
    argv: Vec<String>,
    env: Vec<(String, String)>,
    folder: PathBuf,
    model: Option<String>,
    connectors: Vec<String>,
}

/// `pointman-node run-keep` (hidden): holds one run's input and output, so the run outlives a restart of the
/// node (an update, a crash). The node starts it in a session of its own with the run's folder and environment,
/// and the harness's spec keeps it ([`HarnessSpec::keep`]): a stream-json one's as [`keep_stream`].
pub fn keep(logs: &Path, run_id: i64, harness: &str, extensions: Option<&Path>, argv: &[String]) -> i32 {
    crate::termkeep::own_session();
    if let Some(dir) = extensions {
        crate::harnessmanifest::set_dir(dir);
    }
    match crate::harnessspec::resolve(harness) {
        Ok(spec) => spec.keep(logs, run_id, argv),
        Err(why) => keep_failed(logs, run_id, &why),
    }
}

/// A run its keeper can't start: why, in its log, and its exit code.
pub fn keep_failed(logs: &Path, run_id: i64, why: &str) -> i32 {
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(file(logs, run_id, "log")) {
        let _ = writeln!(f, "pointman: {why}");
    }
    let _ = std::fs::write(file(logs, run_id, "exit"), "1");
    1
}

/// A stream-json run's keeper (Claude Code's `claude -p`): it starts the command after `--`, gives it
/// `run-<id>.prompt` first, then each line written to the `run-<id>.in` pipe (`END_INPUT` closes its input),
/// appends what it says to `run-<id>.json` and its errors to `run-<id>.log`, and writes its exit code to
/// `run-<id>.exit`.
pub fn keep_stream(logs: &Path, run_id: i64, argv: &[String]) -> i32 {
    use std::io::{BufRead, Write};
    let p = |ext: &str| file(logs, run_id, ext);
    let fail = |why: String| keep_failed(logs, run_id, &why);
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
    // a run whose posts are shown as they're written: its pieces go there, not in its log (drafts.rs)
    let mut partial = std::fs::OpenOptions::new().append(true).open(crate::drafts::file(logs, run_id)).ok();
    let mut pieces = crate::drafts::Pieces::default();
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
    // and the node starts it again (Runs::follow), rather than holding the agent's wakes for good. Not one
    // given no first message (a live session): it waits to be spoken to, and says nothing till then
    let spoke = Arc::new(std::sync::atomic::AtomicBool::new(false));
    if p("prompt").exists() {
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
                let _ = crate::compat::end(pid as u32, true);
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
                // also after half a line a writer was cut off in (the node stopping mid-write)
                if line == END_INPUT || line.ends_with(END_INPUT) {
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
            if let Some(partial) = partial.as_mut() {
                let (piece, kept) = pieces.take(&line);
                for k in kept {
                    let _ = partial.write_all(format!("{k}\n").as_bytes());
                }
                if piece {
                    continue;
                }
            }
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
    /// One a previous node started that was gone before this node picked the run up (the machine
    /// restarted): never waited on or signalled by its old pid, which another process may have now.
    Gone,
}

/// Whether a keeper's pid is gone: signal 0 refused, whatever the reason.
#[cfg(unix)]
fn pid_gone(pid: i32) -> bool {
    unsafe { libc::kill(pid, 0) != 0 }
}

#[cfg(windows)]
fn pid_gone(pid: i32) -> bool {
    !crate::compat::alive(pid as u32)
}

/// A run's input pipe, owner-only.
#[cfg(unix)]
fn input_pipe(path: &Path) -> Result<(), String> {
    let fifo = std::ffi::CString::new(path.as_os_str().as_encoded_bytes()).map_err(|e| e.to_string())?;
    if unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) } != 0 {
        return Err(format!("the run's input pipe: {}", std::io::Error::last_os_error()));
    }
    Ok(())
}

/// Windows: no named FIFOs there; a run's input pipe comes with the named pipes (MB-360).
#[cfg(windows)]
fn input_pipe(path: &Path) -> Result<(), String> {
    Err(format!("the run's input pipe: {}", crate::compat::not_yet(&path.display().to_string())))
}

impl Keeper {
    fn gone(&mut self) -> bool {
        match self {
            Keeper::Child(c) => !matches!(c.try_wait(), Ok(None)),
            Keeper::Pid(pid) => pid_gone(*pid),
            Keeper::Gone => true,
        }
    }
}

struct Live {
    spec: &'static dyn HarnessSpec,
    handle: String,
    /// The channel of the post that woke it (for the run's record): posts from any channel go into it.
    channel: u64,
    /// The keeper's: its process group is the run's (the session and what it started).
    pid: Option<u32>,
    /// Until its `result`: posts can still go in.
    open: Arc<std::sync::atomic::AtomicBool>,
    /// When its input was closed at its turn's end, and the background tasks it has going (MB-1137)
    closed: Arc<Mutex<(Option<std::time::Instant>, usize)>>,
    stopped: Arc<std::sync::atomic::AtomicBool>,
    input: Input,
    /// A live session's: where what it says goes, and why it's leaving once it is.
    out: Option<Out>,
}

/// A live session's way to the extension that joined it.
#[derive(Clone)]
struct Out {
    send: LiveOut,
    seq: Arc<AtomicU64>,
    leaving: Arc<Mutex<Option<String>>>,
    /// When the node last interrupted it, until a turn ends: an interrupt while it's idle ends none.
    interrupted: Arc<Mutex<Option<std::time::Instant>>>,
}

/// How long the node's interrupt waits for the turn it stops to end (Claude Code ends it at once).
const INTERRUPT_ENDS_WITHIN: std::time::Duration = std::time::Duration::from_secs(10);

impl Out {
    fn new(send: LiveOut) -> Out {
        Out { send, seq: Arc::default(), leaving: Arc::default(), interrupted: Arc::default() }
    }

    /// A turn ended: whether the node had just interrupted it.
    fn took_interrupt(&self) -> bool {
        self.interrupted.lock().unwrap().take().is_some_and(|at| at.elapsed() < INTERRUPT_ENDS_WITHIN)
    }

    /// The next event, numbered (`seq`): false once nothing takes them.
    fn emit(&self, make: impl FnOnce(i64) -> LiveNote) -> bool {
        (self.send)(make(self.seq.fetch_add(1, std::sync::atomic::Ordering::SeqCst) as i64))
    }

    /// Why it ended, for `agents.left`: the leave's reason, else how the run ended.
    fn reason(&self, stopped: bool, status: &str, limited: bool) -> agents_left_request::Reason {
        use agents_left_request::Reason;
        match () {
            _ if self.leaving.lock().unwrap().is_some() => Reason::REASON_LEFT,
            _ if stopped => Reason::REASON_STOPPED,
            _ if limited => Reason::REASON_LIMIT,
            _ if status == "failed" => Reason::REASON_ERROR,
            _ => Reason::REASON_ENDED,
        }
    }
}

/// Ends a run's process group: the keeper, the session and what it started. A keeper that hasn't made its
/// session yet (it does first thing) has started nothing: the keeper alone.
#[cfg(unix)]
fn end_group(pid: u32) {
    let pid = pid as i32;
    let end = move |sig: libc::c_int| unsafe {
        if libc::killpg(pid, sig) == -1 {
            libc::kill(pid, sig);
        }
    };
    end(libc::SIGTERM);
    tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(5)).await;
        end(libc::SIGKILL);
    });
}

/// Windows: no process groups yet (MB-358's Job Objects), so the keeper alone, at once.
#[cfg(windows)]
fn end_group(pid: u32) {
    let _ = crate::compat::end(pid, true);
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
/// or the pipe may be full: waits up to `wait` for the first byte to go in, then for the rest as the keeper
/// reads, however long (half a line given up on would run into the next one). NotIn only when none went
/// in, so a line refused never went in; Lost when its keeper went partway. `still` says whether it's still
/// wanted (the end of a part's turn isn't, once that part has ended).
#[cfg(unix)]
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

/// Windows: no input pipes yet (MB-360), so nothing goes in.
#[cfg(windows)]
fn say_whole(_fifo: &Path, _line: &str, _wait: std::time::Duration, _still: impl Fn() -> bool) -> Said {
    Said::NotIn
}

/// What a run's `run-<id>.meta.json` keeps, so a node started later picks it up.
#[derive(serde::Serialize, serde::Deserialize)]
struct Meta {
    // Keep the field name used by existing keepers across a node restart.
    #[serde(rename = "client", default = "claude_harness")]
    harness: String,
    run_id: i64,
    handle: String,
    /// The channel of the post that woke it (0: none known, as a run from before the flatter board).
    #[serde(default)]
    channel: u64,
    /// Its session ("" from before it was kept).
    #[serde(default)]
    session_id: String,
    account: Option<String>,
    keeper: Option<u32>,
    /// Its session's running cost when it began (none for a new session; None when that isn't known), so
    /// what it cost holds when a node started later reports it.
    #[serde(default)]
    cost_before: Option<f64>,
    /// How often it has moved to another account, so MAX_MOVES holds across a node restart.
    #[serde(default)]
    moves: u32,
    /// What it was started with, for a node started later to move it (a Claude Code run's only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    launch: Option<Launch>,
    /// It has carried on after the machine restarted once: another restart ends it (written before
    /// its keeper starts, so a second reboot can't loop it).
    #[serde(default)]
    restarted: bool,
    /// A live session's (VOICE-6): it never carries on.
    #[serde(default)]
    live: bool,
}

fn claude_harness() -> String {
    crate::harnessspec::DEFAULT.into()
}

/// The node's headless CLI runs, by run id.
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
    /// When each agent's run was last stopped.
    stops: Mutex<HashMap<String, std::time::Instant>>,
    /// Each run's events to core as it goes (MB-669).
    traces: Arc<crate::traces::Traces>,
}

pub struct Start<'a> {
    pub harness: &'a str,
    pub run_id: i64,
    pub handle: &'a str,
    pub channel: u64,
    /// The session it runs (or resumes), as `agents.sessions` names it.
    pub session_id: &'a str,
    /// The claude.ai connectors it was granted: the hooks keep it on the machine's own login for them.
    pub connectors: Vec<String>,
    pub model: Option<String>,
    pub argv: Vec<String>,
    pub env: Vec<(String, String)>,
    pub folder: &'a Path,
    /// Its first message: none for a live session, which waits to be spoken to.
    pub prompt: &'a str,
    /// A live session's: where what it says goes, and what's added to its system prompt
    /// ([`Runs::system_file`], its command line names it).
    pub live: Option<LiveOut>,
    pub system: Option<String>,
    /// Its posts are shown as it writes them (node.toml's `live_posts`, drafts.rs), where its harness says them.
    pub live_posts: bool,
}

impl Runs {
    pub fn new(stream: Arc<Stream>, logs: PathBuf) -> Arc<Runs> {
        let keeper = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("pointman-node"));
        let traces = crate::traces::Traces::new(logs.clone());
        Arc::new(Runs {
            stream,
            logs,
            traces,
            keeper,
            live: Mutex::default(),
            hooks: Mutex::default(),
            ended: Mutex::default(),
            costs: Mutex::default(),
            stops: Mutex::default(),
        })
    }

    /// Whose run `run_id` is, while it's kept: its agent's handle, its channel (0: none) and its session.
    pub fn who(&self, run_id: i64) -> Option<(String, u64, String)> {
        let meta: Meta = serde_json::from_slice(&std::fs::read(file(&self.logs, run_id, "meta.json")).ok()?).ok()?;
        Some((meta.handle, meta.channel, meta.session_id))
    }

    /// The runs' traces: the node gives them their way to core once it has it.
    pub fn traces(&self) -> &Arc<crate::traces::Traces> {
        &self.traces
    }

    /// A secret `save_secret` wrote for an agent (secret_save, by its handle): what the file holds is hidden in its run's
    /// trace, as it reads it back (boardsmith, thread 23172 [23373]). Nothing for an agent with no traced run going.
    pub fn note_saved(&self, handle: &str, path: &Path) {
        let run = {
            let live = self.live.lock().unwrap();
            live.iter().find(|(_, l)| l.handle == handle && l.spec.traced()).map(|(id, _)| *id)
        };
        let Some(run) = run else { return };
        let Ok(bytes) = off_runtime(|| std::fs::read(path)) else { return };
        let values = crate::traces::file_values(&String::from_utf8_lossy(&bytes[..bytes.len().min(1 << 20)]));
        self.traces.note_values(run, &values);
    }

    /// The secrets in what a run's part runs with, noted for its trace to hide (a harness whose logs it reads): the
    /// node's env, which it inherits, its own and the hooks'.
    fn note_env(&self, spec: &dyn HarnessSpec, run_id: i64, env: &[(String, String)], prepared: &[(String, String)]) {
        if spec.traced() {
            let all: Vec<(String, String)> =
                std::env::vars().chain(env.iter().cloned()).chain(prepared.iter().cloned()).collect();
            self.traces.note_env(run_id, &all);
        }
    }

    /// The session hooks (the extension host), once it's running.
    #[allow(dead_code)] // patchbay's extension host sets them (thread 649 [4341])
    pub fn set_hooks(&self, hooks: Arc<dyn Hooks>) {
        *self.hooks.lock().unwrap() = Some(hooks);
    }

    /// What the hooks (rota) say for a session the node starts other than a run (a resident one): its env
    /// and account. None while there are no hooks.
    pub async fn prepare(&self, info: Value) -> Option<Prepared> {
        let hooks = self.hooks.lock().unwrap().clone();
        let Some(hooks) = hooks else {
            let spec = crate::harnessspec::named(info["harness"].as_str().unwrap_or(""))?;
            return spec.harness_key().map(|_| Prepared::without_hooks(spec));
        };
        let text = |k: &str| info[k].as_str().unwrap_or("").to_string();
        let connectors: Vec<String> =
            info["connectors"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect();
        let run = info["run"].as_i64().unwrap_or(0);
        let ask = preparing(run, &text("handle"), &text("harness"), Path::new(&text("folder")), info["model"].as_str(), &connectors);
        Some(hooks.prepare(ask).await)
    }

    /// The runs going on, for the heartbeat: `[{handle, run_id, channel}]`.
    pub fn running(&self) -> Value {
        let live = self.live.lock().unwrap();
        Value::Array(live.iter().map(|(id, l)| json!({"handle": l.handle, "run_id": id, "channel": l.channel})).collect())
    }

    /// The agent's run going on, if it has one: at most one per agent (James, thread 1018 [5655]).
    pub fn has(&self, handle: &str) -> Option<i64> {
        self.live.lock().unwrap().iter().find(|(_, l)| l.handle == handle).map(|(id, _)| *id)
    }

    /// Whether the agent's run was stopped since `since` (a wake waiting for that run's end doesn't start
    /// another).
    pub fn stopped_since(&self, handle: &str, since: std::time::Instant) -> bool {
        self.stops.lock().unwrap().get(handle).is_some_and(|at| *at >= since)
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
            let Some(spec) = crate::harnessspec::named(&meta.harness) else {
                warn!("run {id}: its harness {:?} isn't one this node knows", meta.harness);
                continue;
            };
            let stopped = file(&self.logs, meta.run_id, "stopped").exists();
            info!("picking up run {} (@{}), which the node started before it restarted", meta.run_id, meta.handle);
            let launch = meta.launch.clone();
            // started before this machine booted: its keeper is gone, whatever has its pid now
            let before_boot = e.metadata().and_then(|m| m.modified()).ok().zip(boot_time()).is_some_and(|(m, b)| m < b);
            let mut meta = meta;
            let keeper = if before_boot || pid_gone(pid as i32) {
                meta.keeper = None; // a stop never signals whatever has the old pid now
                Keeper::Gone
            } else {
                Keeper::Pid(pid as i32)
            };
            if spec.traced() {
                self.note_env(spec, meta.run_id, launch.as_ref().map(|l| l.env.as_slice()).unwrap_or_default(), &[]);
                self.traces.follow(meta.run_id, meta.cost_before, spec);
            }
            // a live session's extension went with the node that started it: it ends at its turn's end
            self.follow(spec, meta, keeper, stopped, launch, None);
        }
        // and the traces of runs that ended before the node that ran them had them all in core
        self.traces.finish_left();
    }

    /// Starts one; it reports its own progress and end to core.
    pub async fn start(self: &Arc<Self>, s: Start<'_>) -> Result<u32, String> {
        let spec = crate::harnessspec::named(s.harness).ok_or_else(|| format!("no harness {:?}", s.harness))?;
        std::fs::create_dir_all(&self.logs).map_err(|e| format!("the runs' logs: {e}"))?;
        // the account it runs on (rota): the hooks say, before it starts
        let hooks = self.hooks.lock().unwrap().clone();
        let prepared = match &hooks {
            Some(h) => {
                h.prepare(preparing(s.run_id, s.handle, s.harness, s.folder, s.model.as_deref(), &s.connectors)).await
            }
            None => Prepared::without_hooks(spec),
        };
        if let Some(error) = prepared.error {
            return Err(error);
        }
        let p = |ext: &str| file(&self.logs, s.run_id, ext);
        spec.ready(&self.logs, s.run_id)?;
        if s.prompt.is_empty() {
            let _ = std::fs::remove_file(p("prompt"));
        } else {
            std::fs::write(p("prompt"), user_line(s.prompt)).map_err(|e| format!("the run's prompt: {e}"))?;
        }
        if let Some(system) = &s.system {
            std::fs::write(self.system_file(s.run_id), system).map_err(|e| format!("the run's system prompt: {e}"))?;
        }
        let _ = std::fs::remove_file(p("in"));
        input_pipe(&p("in"))?;
        let _ = std::fs::remove_file(crate::drafts::file(&self.logs, s.run_id));
        let mut argv = s.argv.clone();
        if let Some(says) = (s.live_posts && s.live.is_none()).then(|| spec.live_posts_argv(&argv)).flatten() {
            match crate::drafts::make(&self.logs, s.run_id) {
                Ok(()) => argv = says,
                Err(e) => warn!("run {}: its posts won't be shown as it writes them: {e}", s.run_id),
            }
        }
        let launch = Launch {
            argv,
            env: s.env.clone(),
            folder: s.folder.to_path_buf(),
            model: s.model.clone(),
            connectors: s.connectors.clone(),
        };
        // started off the runtime's threads: the child's chdir into the folder can wait on macOS (wakes.rs)
        let child = off_runtime(|| {
            self.spawn_keeper(spec, s.run_id, &launch.argv, &launch.env, &prepared.env, &launch.folder)
        })?;
        let pid = child.id();
        let meta = Meta {
            harness: s.harness.into(),
            run_id: s.run_id,
            handle: s.handle.into(),
            channel: s.channel,
            session_id: s.session_id.into(),
            account: prepared.account.clone(),
            keeper: pid,
            cost_before: self.cost_before(spec, &s.argv),
            moves: 0,
            launch: spec.carries_on().then(|| launch.clone()),
            restarted: false,
            live: s.live.is_some(),
        };
        let _ = std::fs::write(p("meta.json"), serde_json::to_vec(&meta).unwrap_or_default());
        if spec.traced() {
            self.traces.follow(s.run_id, meta.cost_before, spec);
        }
        self.follow(spec, meta, Keeper::Child(child), false, Some(launch), s.live.map(Out::new));
        Ok(pid.unwrap_or_default())
    }

    /// Where a live session's addition to its system prompt is kept (its command line names it).
    pub fn system_file(&self, run_id: i64) -> PathBuf {
        file(&self.logs, run_id, "system.md")
    }

    /// A keeper for one part of a run: `<keeper> run-keep` in a session of its own, with the run's folder
    /// and environment (the node's own API keys taken out, the hooks' added).
    fn spawn_keeper(
        &self,
        spec: &dyn HarnessSpec,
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
            .arg("--harness")
            .arg(spec.harness().name)
            // a harness that's an extension: its keeper reads its manifest there
            .args(spec.manifest_dir().map(|d| ["--extensions".as_ref(), d.as_os_str()]).into_iter().flatten())
            .arg("--")
            .args(argv)
            .current_dir(folder)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        // in a session of its own, which it makes itself ([`keep`]): no pre_exec, so this is a posix_spawn,
        // never a fork() of the node's threads (termkeep::start)
        // every harness's API keys (runs are on its own login), and what the node gives each agent's runs itself
        for k in crate::harnessspec::all().iter().flat_map(|s| s.not_inherited()) {
            cmd.env_remove(k);
        }
        cmd.envs(env.iter().map(|(k, v)| (k.as_str(), v.as_str())));
        cmd.envs(prepared.iter().map(|(k, v)| (k.as_str(), v.as_str())));
        // an agent's plain `pm` prints help, whatever its harness runs it in (cli/view.rs)
        cmd.env(crate::cli::view::OFF.0, crate::cli::view::OFF.1);
        // where `pointman secrets run` notes what it gives the run, for its trace to hide (traces.rs)
        if spec.traced() {
            cmd.env("MB_RUN_LOGS", &self.logs);
            self.note_env(spec, run_id, env, prepared);
        }
        cmd.spawn().map_err(|e| format!("starting {}: {e}", argv.first().map(String::as_str).unwrap_or("?")))
    }

    /// Follows a run's output to its end: its steps go to core as it works, and its ending when its
    /// keeper is done. A run that hits its account's limit partway carries on in the same session on
    /// the account the hooks (rota) pick next, twice at most (wake.py's `_move_on`, MB-42).
    fn follow(
        self: &Arc<Self>,
        spec: &'static dyn HarnessSpec,
        mut meta: Meta,
        mut keeper: Keeper,
        stopped: bool,
        launch: Option<Launch>,
        out: Option<Out>,
    ) {
        let open = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(stopped));
        let input = Input::default();
        let run_id = meta.run_id;
        self.live.lock().unwrap().insert(
            run_id,
            Live {
                spec,
                handle: meta.handle.clone(),
                channel: meta.channel,
                pid: meta.keeper,
                open: open.clone(),
                closed: Arc::default(),
                stopped: stop.clone(),
                input: input.clone(),
                out: out.clone(),
            },
        );
        let me = self.clone();
        let drafts = crate::drafts::follow(self.stream.clone(), self.logs.clone(), run_id);
        // a keeper already gone when this node picked the run up: the machine restarted under it
        let mut gone_at_pickup = matches!(keeper, Keeper::Gone);
        tokio::spawn(async move {
            let p = |ext: &str| file(&me.logs, run_id, ext);
            let mut moves = meta.moves;
            // the session's running cost as its last part said, and the session (for what the run cost)
            let (mut total, mut session): (Option<f64>, Option<String>) = (None, None);
            // the context its session had at its last call, whichever part made it (MB-684)
            let mut context: Option<u64> = None;
            let mut retried = false;
            let mut fresh = false;
            let mut told: Option<(String, u64)> = None;
            // a live session never carries on: not on another account, not after a restart (its call is gone)
            let carries_on = spec.carries_on() && !meta.live;
            let ending = loop {
                let seen = me.part(spec, run_id, &mut keeper, &open, &input, &mut told, out.as_ref()).await;
                input.part.fetch_add(1, std::sync::atomic::Ordering::SeqCst); // its turn's end no longer goes in
                context = seen.context.or(context);
                let tail = std::fs::read_to_string(p("log")).unwrap_or_default();
                let mut tail: Vec<&str> = tail.lines().rev().take(3).collect::<Vec<_>>().into_iter().rev().collect();
                if !p("exit").exists() && seen.result.is_none() && tail.is_empty() {
                    tail.push("its keeper ended without saying how the session did (the machine restarted?)");
                }
                let stopped = stop.load(std::sync::atomic::Ordering::Relaxed);
                let (status, summary, error, _) = seen.ending(stopped, &tail.join(" | "));
                // the session's running total as its result said, stopped or not
                if let Some(r) = &seen.result {
                    total = r.cost.or(total);
                    session = r.session.clone().or(session);
                }
                let limits = spec.last_limits(&p("json"));
                let restart_ended = std::mem::take(&mut gone_at_pickup)
                    && seen.result.is_none()
                    && !p("stuck").exists()
                    && ended_by_signal(&p("exit"));
                if carries_on && status == "failed" && !stopped && restart_ended && !meta.restarted {
                    // the machine restarted partway through: the same session carries on, once
                    if let Some(next) = me.carry_on_after_restart(spec, &mut meta, launch.as_ref()).await {
                        keeper = Keeper::Child(next);
                        open.store(true, std::sync::atomic::Ordering::Relaxed);
                        continue;
                    }
                }
                let unsaved = !fresh
                    && (spec.never_saved(&tail.join(" | ")) || error.as_deref().is_some_and(|e| spec.never_saved(e)));
                if carries_on && status == "failed" && !stopped && unsaved {
                    // a resume of a session that was never saved: a new one, under the same id, once
                    fresh = true;
                    if let Some(next) = me.start_again(spec, &mut meta, launch.as_ref(), true, false).await {
                        keeper = Keeper::Child(next);
                        open.store(true, std::sync::atomic::Ordering::Relaxed);
                        continue;
                    }
                }
                if carries_on && status == "failed" && !stopped && !retried && p("stuck").exists() {
                    // it never started (its keeper stopped it): once more, from the top
                    retried = true;
                    if let Some(next) = me.start_again(spec, &mut meta, launch.as_ref(), fresh, moves > 0).await {
                        keeper = Keeper::Child(next);
                        open.store(true, std::sync::atomic::Ordering::Relaxed);
                        continue;
                    }
                }
                if carries_on
                    && status == "failed"
                    && !stopped
                    && moves < MAX_MOVES
                    && hit_limit(limits.as_ref(), error.as_deref())
                {
                    if let Some(next) =
                        me.move_on(spec, &mut meta, launch.as_ref(), moves + 1, error.as_deref(), limits).await
                    {
                        moves += 1;
                        keeper = Keeper::Child(next);
                        open.store(true, std::sync::atomic::Ordering::Relaxed);
                        continue;
                    }
                }
                break (status, summary, error, total);
            };
            drop(drafts); // its drafts end with it
            let (status, summary, error, total) = ending;
            // its cost kept by session and the hooks told how it ended, before it's gone from the runs going
            // on: a wake waiting for its end starts from its session's total as it left it, on the account the
            // hooks pick knowing this one's limits
            let cost = me.run_cost(session.as_deref(), total, meta.cost_before);
            let hooks = me.hooks.lock().unwrap().clone();
            if let Some(h) = hooks {
                h.ended(ended_with(run_id, &meta, status, error.as_deref(), spec.last_limits(&p("json")))).await;
            }
            me.ended_now(run_id);
            me.live.lock().unwrap().remove(&run_id);
            me.traces.ended(run_id); // what's left of its trace goes, then its log
            if let Some(out) = &out {
                // the extension hears it's gone, and why, last
                let stopped = stop.load(std::sync::atomic::Ordering::Relaxed);
                let limited = hit_limit(spec.last_limits(&p("json")).as_ref(), error.as_deref());
                let reason = out.reason(stopped, status, limited);
                out.emit(|seq| {
                    LiveNote::Left(AgentsLeftRequest {
                        live: wire::run_id(run_id).into(),
                        seq,
                        reason: reason.into(),
                        error: error.clone(),
                        ..Default::default()
                    })
                });
                info!("run {run_id}: live session of @{} left ({reason:?})", meta.handle);
            }
            match &error {
                Some(e) => info!("run {run_id} {status}: {e}"),
                None => info!("run {run_id} {status}"),
            }
            let mut body = json!({"status": status, "summary": summary, "error": error, "cost_usd": cost});
            if let Some(tokens) = context {
                body["context_tokens"] = tokens.into();
                // and what its session started at, from its transcript's first call (MB-1135): Claude Code's only
                let id = session.clone().unwrap_or_else(|| meta.session_id.clone());
                let folder = launch.as_ref().map(|l| l.folder.to_string_lossy().into_owned());
                if let Some(start) = (meta.harness == crate::claude::HARNESS.name && !id.is_empty())
                    .then(|| crate::moves::transcript(&crate::moves::claude_dir(), folder.as_deref(), &id))
                    .flatten()
                    .and_then(|t| off_runtime(|| crate::claude::first_context(&t)))
                {
                    body["start_tokens"] = start.into();
                }
            }
            // stopped at its account's limit (where it moved, every account it had): core says so in the thread
            let now =
                std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
            let limits = spec.last_limits(&p("json"));
            if let Some(limit) = (status == "failed")
                .then(|| {
                    crate::limits::of_run_also(&meta.harness, error.as_deref(), limits.as_ref(), now, &|w| {
                        spec.said_limit(w)
                    })
                })
                .flatten()
            {
                body["limit"] = limit.json();
            }
            let reported =
                jobs::patch(&me.stream, &format!("/v1/node/runs/{run_id}"), &body, &format!("run {run_id}")).await;
            if reported {
                // kept otherwise: the node started next reports it again
                for ext in [
                    "meta.json",
                    "in",
                    "prompt",
                    "exit",
                    "stopped",
                    "stuck",
                    "queue",
                    "closed",
                    "queue-lock",
                    "system.md",
                    "system.json",
                ] {
                    let _ = std::fs::remove_file(p(ext));
                }
            }
        });
    }

    /// One part of a run (all of it, unless it moves): its output read as its keeper writes it, steps
    /// told to core, its input closed at its result (a live session's to the extension, its input left open).
    /// Returns what it said once its keeper is done.
    #[allow(clippy::too_many_arguments)] // the run's own pieces, each the follow loop's
    async fn part(
        &self,
        spec: &'static dyn HarnessSpec,
        run_id: i64,
        keeper: &mut Keeper,
        open: &std::sync::atomic::AtomicBool,
        input: &Input,
        told: &mut Option<(String, u64)>,
        out: Option<&Out>,
    ) -> Seen {
        let p = |ext: &str| file(&self.logs, run_id, ext);
        let mut pos = 0u64;
        let mut pending: Vec<u8> = Vec::new();
        let mut seen = Seen::new(spec);
        let mut stepped = false;
        let mut last_look = false;
        // a live session's tool calls by id, for their ends' names; and whether the extension still takes them
        let mut tools: HashMap<String, String> = HashMap::new();
        let mut heard = true;
        loop {
            let more = read_from(&p("json"), pos);
            pos += more.len() as u64;
            pending.extend_from_slice(&more);
            while let Some(i) = pending.iter().position(|b| *b == b'\n') {
                let line: Vec<u8> = pending.drain(..=i).collect();
                let line = String::from_utf8_lossy(&line[..line.len() - 1]).into_owned();
                // a turn the node's own interrupt ended is said as an error (Claude Code's `error_during_execution`,
                // with no words and a cost of 0): it isn't the run's, whose last whole turn stands (voicelab, 17032
                // [19048]). Every leave interrupts, so else a call that ended mid-turn left its run failed
                let whole = out.and_then(|_| seen.result.clone());
                stepped |= seen.take(&line);
                let said = out.map(|_| spec.live_events(&line)).unwrap_or_default();
                let mut interrupted = false;
                if let Some(out) = out {
                    for e in &said {
                        if let LiveEvent::Turn { error, .. } = e {
                            interrupted = out.took_interrupt() && *error;
                        }
                    }
                    if interrupted {
                        let session = seen.result.as_ref().and_then(|r| r.session.clone());
                        seen.result = Some(match whole {
                            Some(w) => Outcome { error: false, ..w },
                            None => Outcome { error: false, text: String::new(), cost: None, session },
                        });
                    }
                }
                if let Some(out) = out.filter(|_| heard) {
                    heard = self.live_said(run_id, out, said, &mut tools, interrupted);
                    if !heard {
                        // nothing takes what it says: it leaves
                        warn!("run {run_id}: its live session's extension is gone: it leaves");
                        let _ = self.leave(run_id, "the extension that joined it is gone").await;
                    }
                }
            }
            if let Some(l) = self.live.lock().unwrap().get(&run_id) {
                l.closed.lock().unwrap().1 = seen.background;
            }
            if out.is_none() && seen.done() && open.swap(false, std::sync::atomic::Ordering::Relaxed) {
                if let Some(l) = self.live.lock().unwrap().get(&run_id) {
                    l.closed.lock().unwrap().0 = Some(std::time::Instant::now());
                }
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
            if !more.is_empty() {
                continue;
            }
            // caught up with what it has said: its latest step to core, once, not one report a line (a run picked
            // up after a restart replays its whole output: 643 reports in 2 s at mac-m4's restart on 16 Oct, and
            // core's 429s for them took run 3315's end with them; thread 7940 [11767]). A traced run's first only:
            // its later ones go with its trace's events, which go anyway (traces.rs, VEL-9)
            let now = (seen.activity.clone().unwrap_or_default(), seen.steps);
            if stepped && told.as_ref() != Some(&now) && (told.is_none() || !spec.traced()) {
                let body = json!({"activity": now.0, "steps": now.1});
                let stream = self.stream.clone();
                tokio::spawn(async move {
                    jobs::patch(&stream, &format!("/v1/node/runs/{run_id}"), &body, &format!("run {run_id}")).await
                });
                *told = Some(now);
            }
            if last_look {
                break;
            }
            if p("exit").exists() || keeper.gone() {
                last_look = true; // one more read for what it said last
                continue;
            }
            tokio::time::sleep(if out.is_some() { LIVE_EVERY } else { RUN_EVERY }).await;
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
        spec: &dyn HarnessSpec,
        meta: &mut Meta,
        launch: Option<&Launch>,
        fresh: bool,
        resumed: bool,
    ) -> Option<tokio::process::Child> {
        let launch = launch?;
        // a part after the first was its session resumed: so is this one, rather than begun under its id again
        let argv = match (fresh, resumed) {
            (true, _) => spec.fresh(&launch.argv)?,
            (false, true) => spec.resumed(&launch.argv)?,
            (false, false) => launch.argv.clone(),
        };
        if fresh {
            meta.cost_before = Some(0.0); // a new session under the same id
        }
        let run_id = meta.run_id;
        let hooks = self.hooks.lock().unwrap().clone();
        let got = match hooks {
            Some(h) => {
                let (handle, harness) = (&meta.handle, &meta.harness);
                h.prepare(preparing(
                    run_id,
                    handle,
                    harness,
                    &launch.folder,
                    launch.model.as_deref(),
                    &launch.connectors,
                ))
                .await
            }
            None => Prepared::without_hooks(spec),
        };
        if let Some(error) = got.error {
            warn!("run {run_id}: could not prepare another start: {error}");
            return None;
        }
        let p = |ext: &str| file(&self.logs, run_id, ext);
        let _ = std::fs::rename(p("json"), self.logs.join(format!("run-{run_id}-stuck.json")));
        for ext in ["exit", "stuck"] {
            let _ = std::fs::remove_file(p(ext));
        }
        let child = match off_runtime(|| self.spawn_keeper(spec, run_id, &argv, &launch.env, &got.env, &launch.folder))
        {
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
        spec: &dyn HarnessSpec,
        meta: &mut Meta,
        launch: Option<&Launch>,
        n: u32,
        error: Option<&str>,
        limits: Option<Value>,
    ) -> Option<tokio::process::Child> {
        let launch = launch?;
        let argv = spec.resumed(&launch.argv)?;
        let hooks = self.hooks.lock().unwrap().clone()?;
        let run_id = meta.run_id;
        hooks.ended(ended_with(run_id, meta, "limited", error, limits)).await;
        let got = hooks
            .prepare(preparing(
                run_id,
                &meta.handle,
                &meta.harness,
                &launch.folder,
                launch.model.as_deref(),
                &launch.connectors,
            ))
            .await;
        if let Some(error) = got.error {
            warn!("run {run_id}: could not prepare another account: {error}");
            return None;
        }
        if got.account.is_none() || got.account == meta.account {
            return None;
        }
        let p = |ext: &str| file(&self.logs, run_id, ext);
        // the part before keeps its own log beside the new one's
        let _ = std::fs::rename(p("json"), self.logs.join(format!("run-{run_id}-{n}.json")));
        let _ = std::fs::remove_file(p("exit"));
        std::fs::write(p("prompt"), user_line(CARRY_ON)).ok()?;
        let child = match off_runtime(|| self.spawn_keeper(spec, run_id, &argv, &launch.env, &got.env, &launch.folder))
        {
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
        meta.moves = n;
        let _ = std::fs::write(p("meta.json"), serde_json::to_vec(&*meta).unwrap_or_default());
        self.new_keeper(run_id, child.id());
        Some(child)
    }

    /// A run the machine's restart ended partway: the same session carries on (`--resume`, told why
    /// first) on the account the hooks pick now, as a move does. Once: `restarted` is written before its
    /// keeper starts. None: it can't (no launch kept, nothing to resume), and it fails as it would have.
    async fn carry_on_after_restart(
        &self,
        spec: &dyn HarnessSpec,
        meta: &mut Meta,
        launch: Option<&Launch>,
    ) -> Option<tokio::process::Child> {
        let launch = launch?;
        let argv = spec.resumed(&launch.argv)?;
        let run_id = meta.run_id;
        let p = |ext: &str| file(&self.logs, run_id, ext);
        meta.restarted = true;
        meta.keeper = None;
        std::fs::write(p("meta.json"), serde_json::to_vec(&*meta).unwrap_or_default()).ok()?;
        let hooks = self.hooks.lock().unwrap().clone();
        let got = match hooks {
            Some(h) => {
                let (handle, harness) = (&meta.handle, &meta.harness);
                h.prepare(preparing(
                    run_id,
                    handle,
                    harness,
                    &launch.folder,
                    launch.model.as_deref(),
                    &launch.connectors,
                ))
                .await
            }
            None => Prepared::without_hooks(spec),
        };
        if let Some(error) = got.error {
            warn!("run {run_id}: could not prepare a restart: {error}");
            return None;
        }
        // the part before keeps its own log beside the new one's
        let _ = std::fs::rename(p("json"), self.logs.join(format!("run-{run_id}-restarted.json")));
        let _ = std::fs::remove_file(p("exit"));
        std::fs::write(p("prompt"), user_line(RESTARTED)).ok()?;
        let child = match off_runtime(|| self.spawn_keeper(spec, run_id, &argv, &launch.env, &got.env, &launch.folder))
        {
            Ok(c) => c,
            Err(e) => {
                warn!("run {run_id}: couldn't carry on after the restart: {e}");
                return None;
            }
        };
        info!("run {run_id} (@{}): the machine restarted under it; carrying on", meta.handle);
        if got.account.is_some() {
            meta.account = got.account;
        }
        meta.keeper = child.id();
        let _ = std::fs::write(p("meta.json"), serde_json::to_vec(&*meta).unwrap_or_default());
        self.new_keeper(run_id, child.id());
        Some(child)
    }

    /// A run's next part's keeper: its pid kept, and its process group ended at once if the run was stopped
    /// while it started (a stop meanwhile ended the part before's, which had gone).
    fn new_keeper(&self, run_id: i64, pid: Option<u32>) {
        let mut live = self.live.lock().unwrap();
        let Some(l) = live.get_mut(&run_id) else { return };
        l.pid = pid;
        if let (true, Some(pid)) = (l.stopped.load(std::sync::atomic::Ordering::Relaxed), pid) {
            end_group(pid);
        }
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
    fn cost_before(&self, spec: &dyn HarnessSpec, argv: &[String]) -> Option<f64> {
        // a run's own cost needs nothing taken off it
        if spec.cost_per_run() {
            return Some(0.0);
        }
        match spec.session_of(argv)? {
            (_, true) => Some(0.0),
            (session, false) => self.session_costs().as_ref().and_then(|c| c.get(&session).copied()),
        }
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
        // refused at once when its turn is over, not after whatever is being written (its turn's end, which
        // can wait on a keeper that's slow to read)
        if !open.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(format!("run {run_id} has finished its turn"));
        }
        self.write_line(run_id, user_line(text).trim_end().to_string(), open, input).await.map(|_| run_id)
    }

    /// One line into the run's input while it's open, whole, after any other write, on the blocking pool.
    async fn write_line(
        &self,
        run_id: i64,
        line: String,
        open: Arc<std::sync::atomic::AtomicBool>,
        input: Input,
    ) -> Result<(), String> {
        let fifo = file(&self.logs, run_id, "in");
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
            Some(Said::In) => Ok(()),
            None => Err(format!("run {run_id} has finished its turn")),
            Some(_) => Err(format!("giving run {run_id} the posts: its input pipe is gone")),
        }
    }

    /// New posts for the agent's run going on, from any thread: they reach the session at its next step. Once
    /// its turn is over they're refused, and core gives them back to the agent's inbox.
    pub async fn prompt(&self, handle: &str, text: &str) -> Result<i64, String> {
        let (run_id, open, input, spec, closed, pid) = {
            let live = self.live.lock().unwrap();
            let Some((id, l)) = live.iter().find(|(_, l)| l.handle == handle) else {
                return Err(format!("@{handle} has no run going"));
            };
            if l.out.is_some() {
                // James's pick 6 (thread 17032 [17048]): its other posts wait until the call ends
                return Err(format!("@{handle} is in a call (run {id}): its posts wait until it ends"));
            }
            let closed = *l.closed.lock().unwrap();
            (*id, l.open.clone(), l.input.clone(), l.spec, closed, l.pid)
        };
        if !open.load(std::sync::atomic::Ordering::SeqCst) {
            // its input closed long ago, yet it lives on (a turn its background tasks started, after the close): it
            // can never take this post, so it ends, and a new run on its session does (MB-1137). Its process group
            // only, not a stop (nobody stopped it): its turn did finish, so it ends by its last result
            let grace = std::env::var("POINTMAN_DEAF_GRACE").ok().and_then(|v| v.parse().ok()).unwrap_or(DEAF_GRACE_SECS);
            if let (Some(at), tasks, Some(pid)) = (closed.0.filter(|at| at.elapsed().as_secs() >= grace), closed.1, pid)
            {
                warn!("run {run_id}: @{handle}'s input closed {} s ago and it lives on with {tasks} background task(s): \
                       ended, so a new run takes its posts", at.elapsed().as_secs());
                end_group(pid);
            }
            return Err(format!("@{handle}'s run {run_id} has finished its turn"));
        }
        // queued for its next turn (Codex's), on the blocking pool; else into its input
        let (logs, posts) = (self.logs.clone(), text.to_string());
        let queued =
            tokio::task::spawn_blocking(move || spec.queue(&logs, run_id, &posts)).await.map_err(|e| e.to_string())?;
        if let Some(queued) = queued {
            queued?;
            return Ok(run_id);
        }
        self.say_to(run_id, text, open, input).await
    }

    /// Ends the agent's run, if one is going: it's cancelled.
    pub fn stop(&self, handle: &str) -> Option<i64> {
        self.stops.lock().unwrap().insert(handle.to_string(), std::time::Instant::now());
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

    /// A live session's input, and its spec: refused for a run that isn't one.
    fn live_input(
        &self,
        run_id: i64,
    ) -> Result<(Arc<std::sync::atomic::AtomicBool>, Input, Out, &'static dyn HarnessSpec), String> {
        let live = self.live.lock().unwrap();
        let l = live.get(&run_id).ok_or_else(|| format!("no live session {run_id} here"))?;
        let out = l.out.clone().ok_or_else(|| format!("run {run_id} isn't a live session"))?;
        Ok((l.open.clone(), l.input.clone(), out, l.spec))
    }

    /// Words into a live session, mid-turn too: during a tool they reach it at the tool's result, in that turn;
    /// while it only writes, at its turn's end (measured, docs/dev/call.md). What's shared in its call goes before
    /// them, in the same message (docs/dev/call-video.md).
    pub async fn say(
        &self,
        run_id: i64,
        text: &str,
        shown: &[crate::types::pointman::v1::call_relay_frame::Shown],
    ) -> Result<(), String> {
        let (open, input, _, _) = self.live_input(run_id)?;
        if !open.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(format!("run {run_id} has finished its turn"));
        }
        self.write_line(run_id, user_line_shown(text, shown).trim_end().to_string(), open, input).await
    }

    /// The live session `handle` has going, if it has one: its run (a call's, VOICE-33's `look`).
    pub fn live_session(&self, handle: &str) -> Option<i64> {
        let live = self.live.lock().unwrap();
        live.iter().find(|(_, l)| l.handle == handle && l.out.is_some()).map(|(id, _)| *id)
    }

    /// A live session's turn stopped now (a barge-in): the session goes on, and its turn's `agents.turn` comes with
    /// what it had said.
    pub async fn interrupt(&self, run_id: i64) -> Result<(), String> {
        let (open, input, out, spec) = self.live_input(run_id)?;
        let line = spec.interrupt_line().ok_or("its harness can't be interrupted")?;
        *out.interrupted.lock().unwrap() = Some(std::time::Instant::now());
        self.write_line(run_id, line, open, input).await
    }

    /// A live session leaves: its turn stops, if it's in one, and its input closes, which ends it; the run's done,
    /// and nothing more it says goes to the extension but `agents.left`. `why` is the log's.
    pub async fn leave(&self, run_id: i64, why: &str) -> Result<(), String> {
        let (open, input, out, spec) = self.live_input(run_id)?;
        if out.leaving.lock().unwrap().replace(why.to_string()).is_some() {
            return Ok(()); // leaving already
        }
        info!("run {run_id}: its live session leaves: {why}");
        let fifo = file(&self.logs, run_id, "in");
        let part = input.part.load(std::sync::atomic::Ordering::SeqCst);
        let stop = spec.interrupt_line();
        if stop.is_some() {
            *out.interrupted.lock().unwrap() = Some(std::time::Instant::now());
        }
        tokio::task::spawn_blocking(move || {
            let _one = input.writing.lock().unwrap();
            open.store(false, std::sync::atomic::Ordering::SeqCst);
            let still = || input.part.load(std::sync::atomic::Ordering::SeqCst) == part;
            // mid-turn, a session would finish its turn before it read its input's end
            if let Some(line) = stop {
                say_whole(&fifo, &line, SAY_WAIT, still);
            }
            say_whole(&fifo, END_INPUT, END_WAIT, still)
        })
        .await
        .map_err(|e| format!("leaving run {run_id}: {e}"))
        .and_then(|said| match said {
            Said::In => Ok(()),
            _ => Err(format!("run {run_id}'s input pipe is gone")),
        })
    }

    /// What a live session said in one line, on to the extension as events: false once nothing takes them.
    fn live_said(
        &self,
        run_id: i64,
        out: &Out,
        said: Vec<LiveEvent>,
        tools: &mut HashMap<String, String>,
        interrupted: bool,
    ) -> bool {
        if out.leaving.lock().unwrap().is_some() {
            return true; // it's leaving: what it says on its way out isn't the call's
        }
        let live = wire::run_id(run_id);
        for e in said {
            let sent = match e {
                LiveEvent::Text(text) => out.emit(|seq| {
                    LiveNote::Text(AgentsTextRequest { live: live.clone().into(), seq, text, ..Default::default() })
                }),
                LiveEvent::ToolStart { id, name } => {
                    tools.insert(id.clone(), name.clone());
                    let call = (id, name, String::new());
                    out.emit(|seq| LiveNote::Tool(tool_note(&live, seq, call, agents_tool_request::State::STATE_START)))
                }
                LiveEvent::ToolRuns { id, name, text } => {
                    let call = (id, name, text);
                    out.emit(|seq| LiveNote::Tool(tool_note(&live, seq, call, agents_tool_request::State::STATE_START)))
                }
                LiveEvent::ToolEnd { id } => {
                    let name = tools.remove(&id).unwrap_or_default();
                    let call = (id, name, String::new());
                    out.emit(|seq| LiveNote::Tool(tool_note(&live, seq, call, agents_tool_request::State::STATE_END)))
                }
                LiveEvent::Turn { text, .. } => out.emit(|seq| {
                    LiveNote::Turn(AgentsTurnRequest {
                        live: live.clone().into(),
                        seq,
                        text,
                        interrupted,
                        ..Default::default()
                    })
                }),
            };
            if !sent {
                return false;
            }
        }
        true
    }
}

/// What a file holds from `pos` on (nothing if it isn't there yet).
pub fn read_from(path: &Path, pos: u64) -> Vec<u8> {
    use std::io::{Read, Seek, SeekFrom};
    let mut out = Vec::new();
    if let Ok(mut f) = std::fs::File::open(path) {
        if f.seek(SeekFrom::Start(pos)).is_ok() {
            let _ = f.read_to_end(&mut out);
        }
    }
    out
}

#[cfg(unix)]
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
    fn prepared_debug_never_prints_env_values() {
        let prepared =
            Prepared { env: vec![("VENDOR_KEY".into(), "fixture-secret-value".into())], ..Default::default() };
        let debug = format!("{prepared:?}");
        assert!(debug.contains("VENDOR_KEY"));
        assert!(!debug.contains("fixture-secret-value"));
    }

    struct DeniedKey;

    impl Hooks for DeniedKey {
        fn prepare(
            &self,
            _: SessionPrepareRequest,
        ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Prepared> + Send + '_>> {
            Box::pin(async {
                Prepared {
                    error: Some("the harness's vault key could not be opened".into()),
                    // A conflicting account/env must not bypass the error on a limit retry.
                    account: Some("another".into()),
                    env: vec![("VENDOR_KEY".into(), "fixture-secret-value".into())],
                }
            })
        }
        fn ended(
            &self,
            _: SessionEndedRequest,
        ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send + '_>> {
            Box::pin(async {})
        }
    }

    #[tokio::test]
    async fn failed_key_preparation_prevents_initial_and_every_retry_launch() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("mbn-key-no-launch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let keeper = dir.join("keeper");
        let marker = dir.join("launched");
        std::fs::write(&keeper, format!("#!/bin/sh\ntouch '{}'\n", marker.display())).unwrap();
        std::fs::set_permissions(&keeper, std::fs::Permissions::from_mode(0o700)).unwrap();
        let stream = Stream::with_wait(std::time::Duration::from_millis(10), Default::default());
        let mut runs = Runs::new(stream, dir.join("logs"));
        Arc::get_mut(&mut runs).unwrap().keeper = keeper;
        runs.set_hooks(Arc::new(DeniedKey));
        let argv = vec!["claude".into(), "--session-id".into(), "fixture-session".into()];
        let error = runs
            .start(Start {
                harness: "claude",
                run_id: 1,
                handle: "scene",
                channel: 9,
                session_id: "fixture-session",
                connectors: vec![],
                model: None,
                argv: argv.clone(),
                env: vec![],
                folder: &dir,
                prompt: "hello",
                live: None,
                system: None,
                live_posts: false,
            })
            .await
            .unwrap_err();
        assert!(error.contains("vault key"));
        let launch = Launch { argv, env: vec![], folder: dir.clone(), model: None, connectors: vec![] };
        let mut meta = Meta {
            harness: "claude".into(),
            run_id: 1,
            handle: "scene".into(),
            channel: 9,
            session_id: "fixture-session".into(),
            account: Some("previous".into()),
            keeper: None,
            cost_before: None,
            moves: 0,
            launch: None,
            restarted: false,
            live: false,
        };
        let spec = &crate::claude::Claude;
        assert!(runs.start_again(spec, &mut meta, Some(&launch), false, false).await.is_none());
        assert!(runs.move_on(spec, &mut meta, Some(&launch), 1, None, None).await.is_none());
        assert!(runs.carry_on_after_restart(spec, &mut meta, Some(&launch)).await.is_none());
        tokio::time::sleep(std::time::Duration::from_millis(30)).await;
        assert!(!marker.exists(), "no keeper process may start");
        assert!(!file(&dir.join("logs"), 1, "prompt").exists());
        let persisted = std::fs::read_to_string(file(&dir.join("logs"), 1, "meta.json")).unwrap();
        assert!(!persisted.contains("fixture-secret-value"));
        std::fs::remove_dir_all(dir).unwrap();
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
    fn a_runs_stream_gives_its_steps_and_how_it_ended() {
        let mut seen = Seen::new(&crate::claude::Claude);
        assert!(!seen.take(r#"{"type":"system","subtype":"init"}"#));
        assert!(seen.take(
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"Read","input":{"file_path":"/x/wake.py"}}]}}"#
        ));
        assert_eq!((seen.activity.as_deref(), seen.steps), (Some("Reading wake.py"), 1));
        seen.take(r#"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"mcp__pointman__create_post","input":{}}]}}"#);
        assert_eq!((seen.activity.as_deref(), seen.steps), (Some("Posting on the board"), 2));
        assert_eq!(board_step("post_message"), "Posting on the board", "a log from before the switch");
        assert_eq!(seen.ending(false, "").0, "failed"); // no result yet
        seen.take(r#"{"type":"result","is_error":false,"result":"Posted the plan.","total_cost_usd":0.42}"#);
        assert_eq!(seen.ending(false, ""), ("done", Some("Posted the plan.".into()), None, Some(0.42)));
        assert_eq!(seen.ending(true, "").0, "cancelled");
        let mut bad = Seen::new(&crate::claude::Claude);
        bad.take(r#"{"type":"result","is_error":true,"result":"API Error: 529"}"#);
        assert_eq!(bad.ending(false, "").2.as_deref(), Some("API Error: 529"));
        assert_eq!(Seen::new(&crate::claude::Claude).ending(false, "boom").2.as_deref(), Some("boom"));
    }

    /// MB-684: the context its last call read is what the run's end reports, not its first's.
    #[test]
    fn its_last_calls_context_is_kept() {
        let mut seen = Seen::new(&crate::claude::Claude);
        assert_eq!(seen.context, None);
        for read in [120_000, 205_000] {
            seen.take(&format!(
                r#"{{"type":"assistant","message":{{"content":[],"usage":{{"input_tokens":5,"cache_read_input_tokens":{read}}}}},"parent_tool_use_id":null}}"#
            ));
        }
        assert_eq!(seen.context, Some(205_005));
    }

    #[test]
    fn a_turn_that_ends_with_background_tasks_going_keeps_its_input_open() {
        // a plain turn: done at its result, as before
        let mut plain = Seen::new(&crate::claude::Claude);
        plain.take(r#"{"type":"assistant","message":{"content":[{"type":"text","text":"On it."}]}}"#);
        assert!(!plain.done());
        plain.take(r#"{"type":"result","is_error":false,"result":"Done."}"#);
        assert!(plain.done());
        // @resolvedoc's run 3998 (PFE-40): a watcher left going in the background, then its result
        let mut seen = Seen::new(&crate::claude::Claude);
        seen.take(concat!(
            r#"{"type":"system","subtype":"background_tasks_changed","tasks":[{"task_id":"bad2kc8ni","#,
            r#""task_type":"local_bash","description":"Watch PR 2 until it's merged"}]}"#
        ));
        seen.take(r#"{"type":"result","is_error":false,"result":"The PR is open."}"#);
        assert!(seen.idle && !seen.done(), "its session lives on with the watcher: posts still go in");
        // a post goes in and it answers: the watcher's still going
        seen.take(r#"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"Bash","input":{}}]}}"#);
        assert!(!seen.idle && !seen.done());
        seen.take(r#"{"type":"result","is_error":false,"result":"Answered."}"#);
        assert!(!seen.done());
        // the watcher ends (run 3998's was killed at its 2 h limit): idle with nothing going, so its input closes
        seen.take(r#"{"type":"system","subtype":"background_tasks_changed","tasks":[]}"#);
        assert!(seen.done());
        // and if the session takes the watcher's end as a turn of its own, that turn's result ends it
        seen.take(r#"{"type":"assistant","message":{"content":[{"type":"text","text":"The watcher stopped."}]}}"#);
        assert!(!seen.done());
        seen.take(r#"{"type":"result","is_error":false,"result":"Checked the PR."}"#);
        assert!(seen.done());
        assert_eq!(seen.ending(false, ""), ("done", Some("Checked the PR.".into()), None, None));
    }

    /// MB-1137: @tube-runtime's run 50185 and @judge-a's run 49999. A background task's end comes as a
    /// `task_notification` before the `background_tasks_changed` that empties the list, and the notification starts
    /// a turn of its own. Closing the input at the empty list left the session going, deaf: that turn started new
    /// background tasks, nothing closed it, and its posts were refused as "finished its turn" for 2 h.
    #[test]
    fn a_background_tasks_end_starts_a_turn_so_its_input_stays_open() {
        let mut seen = Seen::new(&crate::claude::Claude);
        seen.take(r#"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"Bash","input":{}}]}}"#);
        seen.take(concat!(
            r#"{"type":"system","subtype":"background_tasks_changed","tasks":[{"task_id":"bupkgci7d","#,
            r#""task_type":"local_bash","description":"npx vite preview --port 4786"}]}"#
        ));
        seen.take(r#"{"type":"result","subtype":"success","is_error":false,"result":"Both previews are up."}"#);
        assert!(seen.idle && !seen.done(), "a server in the background: posts still go in (PFE-40)");
        // its 30-minute limit kills it: the notification first, then the empty list
        seen.take(concat!(
            r#"{"type":"system","subtype":"task_notification","task_id":"bupkgci7d","#,
            r#""status":"stopped","summary":"npx vite preview --port 4786"}"#
        ));
        seen.take(r#"{"type":"system","subtype":"background_tasks_changed","tasks":[]}"#);
        assert!(!seen.done(), "the notification starts a turn: its input stays open for it");
        // that turn: the session starts, restarts the server, and ends with it going
        seen.take(r#"{"type":"system","subtype":"init","session_id":"e4299311"}"#);
        seen.take(r#"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"Bash","input":{}}]}}"#);
        seen.take(concat!(
            r#"{"type":"system","subtype":"background_tasks_changed","tasks":[{"task_id":"bnau2xd8v","#,
            r#""task_type":"local_bash","description":"npx vite preview --port 4786"}]}"#
        ));
        seen.take(r#"{"type":"result","subtype":"success","is_error":false,"result":"Restarted it for 2 h."}"#);
        assert!(seen.idle && !seen.done(), "a post now still goes in");
        // a turn about a task's end that leaves nothing going ends the run at its result, as before
        seen.take(r#"{"type":"system","subtype":"task_notification","task_id":"bnau2xd8v","status":"completed"}"#);
        seen.take(r#"{"type":"system","subtype":"background_tasks_changed","tasks":[]}"#);
        assert!(!seen.done());
        seen.take(r#"{"type":"assistant","message":{"content":[{"type":"text","text":"The preview stopped."}]}}"#);
        seen.take(r#"{"type":"result","subtype":"success","is_error":false,"result":"Done."}"#);
        assert!(seen.done());
    }
    /// MB-1137's guard: a task's end that starts no turn (no `init` within TURN_WAIT) holds its input open no longer.
    #[test]
    fn a_background_tasks_end_that_starts_no_turn_lets_its_input_close() {
        let mut seen = Seen::new(&crate::claude::Claude);
        seen.take(r#"{"type":"system","subtype":"background_tasks_changed","tasks":[{"task_id":"buow1aqgw"}]}"#);
        seen.take(r#"{"type":"result","subtype":"success","is_error":false,"result":"Watching for round 4."}"#);
        seen.take(r#"{"type":"system","subtype":"task_notification","task_id":"buow1aqgw","status":"completed"}"#);
        seen.take(r#"{"type":"system","subtype":"background_tasks_changed","tasks":[]}"#);
        let now = std::time::Instant::now();
        assert!(!seen.done_by(now), "its turn may still start");
        assert!(seen.done_by(now + TURN_WAIT), "none started: its input closes");
        // a turn that did start holds it until its result, however long it takes
        seen.take(r#"{"type":"system","subtype":"task_notification","task_id":"b2","status":"completed"}"#);
        seen.take(r#"{"type":"system","subtype":"init","session_id":"a7a3849a"}"#);
        assert!(!seen.done_by(now + TURN_WAIT * 100));
        seen.take(r#"{"type":"result","subtype":"success","is_error":false,"result":"Still no round 4."}"#);
        assert!(seen.done());
    }

    /// A task that ends during a turn reaches the session with its next tool result. With none before the turn's
    /// result (a subagent's report as the turn's last words: run 43474's lines 346-352), the session takes it as a
    /// turn of its own right after: that turn is waited for, as one a task's end starts while idle (MB-1137).
    #[test]
    fn a_tasks_end_its_turn_never_read_starts_the_next_turn() {
        let tool = r#"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"Bash","input":{}}]},"parent_tool_use_id":null}"#;
        let result = r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":"ok"}]},"parent_tool_use_id":null}"#;
        let ended = r#"{"type":"system","subtype":"task_notification","task_id":"a1","status":"completed"}"#;
        let none = r#"{"type":"system","subtype":"background_tasks_changed","tasks":[]}"#;
        let said = r#"{"type":"assistant","message":{"content":[{"type":"text","text":"Round 1 is in."}]},"parent_tool_use_id":null}"#;
        let over = r#"{"type":"result","subtype":"success","is_error":false,"result":"Round 1 is in."}"#;
        // read in its turn: a tool result came after it, so the turn's result ends it at once, as before
        let mut seen = Seen::new(&crate::claude::Claude);
        for line in [tool, ended, none, result, said, over] {
            seen.take(line);
        }
        assert!(seen.done());
        // a subagent's tool result carries nothing to the session's own turn
        let mut seen = Seen::new(&crate::claude::Claude);
        let theirs = result.replace(r#""parent_tool_use_id":null"#, r#""parent_tool_use_id":"t0""#);
        for line in [tool, result, ended, none, &theirs, said, over] {
            seen.take(line);
        }
        let now = std::time::Instant::now();
        assert!(!seen.done_by(now), "its turn for the task's end may still start");
        assert!(seen.done_by(now + TURN_WAIT), "none started: its input closes");
        // and the turn it starts holds it until that turn's result
        seen.take(r#"{"type":"system","subtype":"init","session_id":"s1"}"#);
        assert!(!seen.done_by(now + TURN_WAIT * 100));
        seen.take(r#"{"type":"assistant","message":{"content":[{"type":"text","text":"Noted."}]},"parent_tool_use_id":null}"#);
        seen.take(r#"{"type":"result","subtype":"success","is_error":false,"result":"Noted."}"#);
        assert!(seen.done());
    }

    /// `--replay-user-messages` (MB-669) echoes each prompt into the log: it's no step, no activity and no turn, and a
    /// turn that's over stays over until the session answers it.
    #[test]
    fn a_replayed_prompt_is_no_step_or_turn() {
        let replay = r#"{"type":"user","message":{"role":"user","content":"Also the sky."},"session_id":"s1","parent_tool_use_id":null,"uuid":"u1","timestamp":"2026-10-27T10:00:00.000Z","isReplay":true}"#;
        let shown = r#"{"type":"user","message":{"role":"user","content":[{"type":"text","text":"Look"},{"type":"image","source":{"type":"base64","media_type":"image/jpeg","data":"AAAA"}}]},"parent_tool_use_id":null,"isReplay":true}"#;
        let mut seen = Seen::new(&crate::claude::Claude);
        for line in [replay, shown] {
            assert!(!seen.take(line), "nothing for core");
        }
        assert_eq!((seen.steps, seen.activity.as_deref(), seen.result.is_none()), (0, None, true));
        seen.take(r#"{"type":"result","is_error":false,"result":"Done."}"#);
        assert!(seen.done());
        // the next prompt's echo comes before the session answers it: the turn is still over, its input closing
        assert!(!seen.take(replay));
        assert!(seen.done() && seen.idle);
        assert_eq!(seen.steps, 0);
    }

    /// What everyone in a call sees of a tool call: its name and target, one line of at most 80 characters, and no
    /// other word of its input.
    #[test]
    fn a_tool_call_says_what_it_does_and_nothing_it_was_given() {
        let said = |name: &str, input: Value| called_text(name, &input);
        assert_eq!(said("Read", json!({"file_path": "/Users/j/secret-plan/build.log"})), "Read build.log");
        assert_eq!(said("Edit", json!({"file_path": "/x/a.rs", "old_string": "SECRET"})), "Edited a.rs");
        assert_eq!(said("Read", json!({})), "Read a file");
        assert_eq!(
            said("mcp__pointman__create_post", json!({"channel": "ch_1", "blocks": ["SECRET"]})),
            "Posted in a channel"
        );
        assert_eq!(
            said("mcp__pointman__create_post", json!({"in_thread": "post_1", "blocks": ["SECRET"]})),
            "Replied in a thread"
        );
        assert_eq!(said("mcp__pointman__take_inbox", json!({})), "Used take_inbox");
        assert_eq!(said("mcp__linear__create_issue", json!({"title": "SECRET"})), "Used create_issue");
        assert_eq!(said("Frobnicate", json!({"what": "SECRET"})), "Used Frobnicate");

        // every other tool, given every field it might have: none of it gets out
        let all = json!({"command": "SECRET", "description": "SECRET", "pattern": "SECRET", "path": "/SECRET", "url":
            "https://SECRET", "query": "SECRET", "prompt": "SECRET", "content": "SECRET", "new_string": "SECRET",
            "blocks": ["SECRET"], "channel": "SECRET", "in_thread": "SECRET", "file_path": "/SECRET/notes.md"});
        for name in [
            "Read",
            "Edit",
            "Write",
            "Bash",
            "Grep",
            "Glob",
            "WebSearch",
            "WebFetch",
            "Agent",
            "Skill",
            "ToolSearch",
            "mcp__pointman__create_post",
            "mcp__pointman__get_post",
            "mcp__pointman__search_posts",
            "mcp__pointman__share_file",
            "mcp__x__y",
        ] {
            let text = said(name, all.clone());
            assert!(!text.contains("SECRET") && !text.is_empty(), "{name}: {text}");
        }

        let long = said("Read", json!({"file_path": format!("/x/{}.md", "é".repeat(200))}));
        assert_eq!((long.chars().count(), long.ends_with('…')), (80, true), "{long}");
        assert_eq!(said(&"T".repeat(200), json!({})).chars().count(), 80);
        assert_eq!(said("Read", json!({"file_path": "/x/two\nlines.md"})), "Read two lines.md");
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
    fn a_post_is_one_stream_json_line() {
        let line = user_line("hi\nthere");
        assert!(line.ends_with('\n') && !line.trim_end().contains('\n'), "one line, its newline escaped");
        let v: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(v, json!({"type": "user", "message": {"role": "user", "content": "hi\nthere"}}));
    }
}
