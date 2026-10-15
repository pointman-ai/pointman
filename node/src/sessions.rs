//! Resident sessions: agents living in interactive Claude Code sessions inside herdr, which the
//! node owns (docs/dev/sessions.md, PRD step 3). The node's local socket takes `session.start`,
//! `session.status`, `session.prompt`, `session.stop` and `session.list`.
//!
//! - **Where:** a herdr session of the node's own (`board`, never the default one people use),
//!   started headless when the first session starts. One session per agent (James, thread 1018
//!   [5655]): its own workspace and one tab, both `@scene`. The tab's label is how the node finds a
//!   session again, so a restarted node rebuilds its map from `session.snapshot`.
//! - **Starting:** the node writes `{argv, env, folder}` to an owner-only launch file and types
//!   `pointman-node session-exec <file>` into the tab's shell; that reads and deletes the file and execs
//!   `argv` in `folder` with `env` added. So the prompt and any token never sit on a command line,
//!   in the shell's history or in a log, and the pane's process is the agent itself (herdr
//!   recognises `claude` by it). Of what Claude Code asks once at start, the node answers only what
//!   it asked for itself (loading the board's channel); a new folder's trust question it never does.
//! - **State:** `exited` when the pane's shell is back in the foreground; otherwise what the session's
//!   Claude Code hooks said last (status.rs): working, idle, or blocked on a permission, a question or a
//!   sign-in. The node starts every session with them (wakes.rs). Only a session that has never reported
//!   (one started before its hooks were) takes herdr's state (its screen detection): working, idle (idle or
//!   done), blocked; before herdr has classified a running agent (a first turn can end before it does),
//!   `working`. Its hooks reporting is also how `session.start` knows Claude Code is past starting up.
//! - **Prompting:** herdr's `agent.prompt` (one submission, bracketed paste, queued by Claude Code
//!   while it works); for a pane herdr doesn't treat as an agent, the text typed and Enter.
//! - **Logs** say the handle, pane and state; never argv, env or a prompt's text.

use std::collections::{BTreeMap, HashMap};
use std::io::Write as _;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use pointman_herdr::{
    server, AgentPrompt, AgentStatus, Client, OutputMatch, PaneInfo, PaneRead, PaneWaitForOutput, ReadFormat,
    ReadSource, SessionSnapshot, SocketTarget, TabCreate, WorkspaceCreate,
};
use serde::Deserialize;
use serde_json::{json, Value};
use tracing::{debug, info, warn};

/// The node's own herdr session.
pub const DEFAULT_SESSION: &str = "board";

/// A session as `views` sees it.
#[derive(Debug, Clone, PartialEq)]
pub struct View {
    pub handle: String,
    pub pane: String,
    pub state: State,
    pub since: Option<f64>,
    /// Claude Code's session id, when herdr's Claude integration reported it.
    pub session_id: Option<String>,
}

/// Text to type into a session, without control characters (but newlines and tabs): an escape
/// in it could end herdr's bracketed paste and press keys.
pub fn typed_text(text: &str) -> String {
    text.chars().filter(|c| !c.is_control() || *c == '\n' || *c == '\t').collect()
}

/// Why some text isn't typed into a session at all: Claude Code reads a line that starts with `!`
/// as a shell command, `/` as a slash command and `#` as something to remember.
pub fn prompt_refusal(text: &str) -> Option<String> {
    match text.trim_start().chars().next() {
        Some(c @ ('!' | '/' | '#')) => Some(format!(
            "a prompt can't start with {c:?}: Claude Code would read it as a shell command, a slash command or a memory"
        )),
        _ => None,
    }
}

/// A session's state, as the waker sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Working,
    Idle,
    Blocked,
    Exited,
    Missing,
}

impl State {
    pub fn as_str(self) -> &'static str {
        match self {
            State::Working => "working",
            State::Idle => "idle",
            State::Blocked => "blocked",
            State::Exited => "exited",
            State::Missing => "missing",
        }
    }
}

/// herdr's agent status, as a state: `idle` and `done` are both waiting for input; `unknown` is a
/// running program herdr hasn't classified yet (a first turn can end before it does).
pub fn map_status(status: AgentStatus) -> State {
    match status {
        AgentStatus::Working | AgentStatus::Unknown | AgentStatus::Unrecognized => State::Working,
        AgentStatus::Idle | AgentStatus::Done => State::Idle,
        AgentStatus::Blocked => State::Blocked,
    }
}

/// herdr's agent names, and so the board's handles here: `[a-z][a-z0-9_-]{0,31}`.
pub fn valid_handle(h: &str) -> bool {
    let mut chars = h.chars();
    matches!(chars.next(), Some('a'..='z'))
        && h.len() <= 32
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
}

pub fn workspace_label(handle: &str) -> String {
    format!("@{handle}")
}

/// An agent's one session's tab: `@handle`, as its workspace.
pub fn tab_label(handle: &str) -> String {
    format!("@{handle}")
}

/// A tab label the node made: `@handle`.
pub fn parse_tab_label(label: &str) -> Option<String> {
    let handle = label.strip_prefix('@')?;
    valid_handle(handle).then(|| handle.to_string())
}

/// A tab from before one session per agent (`@handle · #thread`): put away when the node starts.
pub fn per_thread_tab(label: &str) -> bool {
    label
        .strip_prefix('@')
        .and_then(|r| r.split_once(" · #"))
        .is_some_and(|(h, t)| valid_handle(h) && !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit()))
}

/// `'...'` for the shell.
pub fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// A process's age from `ps -o etime=`: `[[dd-]hh:]mm:ss`.
pub fn parse_etime(s: &str) -> Option<u64> {
    let s = s.trim();
    let (days, rest) = match s.split_once('-') {
        Some((d, r)) => (d.parse::<u64>().ok()?, r),
        None => (0, s),
    };
    let parts: Vec<u64> = rest.split(':').map(|p| p.parse().ok()).collect::<Option<_>>()?;
    let (h, m, sec) = match parts.as_slice() {
        [m, s] => (0, *m, *s),
        [h, m, s] => (*h, *m, *s),
        _ => return None,
    };
    Some(((days * 24 + h) * 60 + m) * 60 + sec)
}

fn now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

/// When a process started, from its age (for sessions a restarted node finds).
fn started_at(pid: u32) -> Option<f64> {
    let out = std::process::Command::new("ps").args(["-o", "etime=", "-p", &pid.to_string()]).output().ok()?;
    let age = parse_etime(&String::from_utf8_lossy(&out.stdout))?;
    Some((now() - age as f64).floor())
}

/// Every process here: its id, its parent's and its process group's.
fn processes() -> Result<Vec<(u32, u32, u32)>, String> {
    if cfg!(target_os = "linux") {
        let mut out = Vec::new();
        for d in std::fs::read_dir("/proc").map_err(|e| format!("/proc: {e}"))?.flatten() {
            let Some(pid) = d.file_name().to_str().and_then(|n| n.parse::<u32>().ok()) else { continue };
            // pid (comm) state ppid pgrp …, where comm can hold anything but the last ')'
            let Ok(stat) = std::fs::read_to_string(d.path().join("stat")) else { continue };
            let mut rest = stat.rsplit_once(')').map_or("", |(_, r)| r).split_whitespace().skip(1);
            if let (Some(Ok(ppid)), Some(Ok(pgid))) = (rest.next().map(str::parse), rest.next().map(str::parse)) {
                out.push((pid, ppid, pgid));
            }
        }
        return Ok(out);
    }
    let out = std::process::Command::new("/bin/ps")
        .args(["-A", "-o", "pid=,ppid=,pgid="])
        .stderr(std::process::Stdio::null())
        .output()
        .map_err(|e| format!("ps: {e}"))?;
    Ok(String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| {
            let mut f = l.split_whitespace().map(|x| x.parse::<u32>().ok());
            Some((f.next()??, f.next()??, f.next()??))
        })
        .collect())
}

/// How many commands a program in process group `group` runs: Claude Code starts each Bash call in a process
/// group of its own, under one of its processes (its MCP servers stay in its group). One left running while
/// its session is idle runs in the background.
fn commands_of(group: u32, table: &[(u32, u32, u32)]) -> usize {
    let ours: std::collections::HashSet<u32> = table.iter().filter(|p| p.2 == group).map(|p| p.0).collect();
    table.iter().filter(|p| ours.contains(&p.1) && p.2 != group).count()
}

/// A question Claude Code asks at start, known by its exact words. A session that asks one the node
/// doesn't answer is `blocked`, and says which question it is.
pub struct Question {
    pub name: &'static str,
    /// Its title and question, word for word.
    pub lines: &'static [&'static str],
    /// Its options: the first, and one of the rest.
    pub yes: &'static str,
    pub no: &'static [&'static str],
    /// The node chooses `yes` itself: only for what it asked for on the command line.
    pub answered: bool,
}

/// Claude Code 2.1.284's questions at start, in its own words (from its binary):
/// - **Trust:** "Accessing workspace:", the question, and "Yes, I trust this folder" / "No, exit" (or
///   "No, continue without these permissions"). Its focus starts on "No", and it can say the folder
///   pre-approves tools: never answered by the node.
/// - **The board's channel:** "WARNING: Loading development channels", for the
///   `--dangerously-load-development-channels` the node starts a resident session with, and "I am
///   using this for local development" / "Exit". The node answers it (James, thread 1018 [5638]).
pub const QUESTIONS: &[Question] = &[
    Question {
        name: "trust this folder",
        lines: &["Accessing workspace:", "Quick safety check: Is this a project you created or one you trust?"],
        yes: "Yes, I trust this folder",
        no: &["No, exit", "No, continue without these permissions"],
        answered: false,
    },
    Question {
        name: "loading development channels",
        lines: &["WARNING: Loading development channels"],
        yes: "I am using this for local development",
        no: &["Exit"],
        answered: true,
    },
];

/// How long a starting session that will be asked the question the node answers is watched for it, even once
/// herdr calls it working (at most the node's settle time), when the question doesn't come.
const STARTUP_LOOK: Duration = Duration::from_secs(8);
/// How long after the node answers a start-up question herdr's word is the session's own (Claude Code has gone on).
const ANSWERED_SETTLES: Duration = Duration::from_millis(1500);

/// The key that chooses `yes` in a dialog on screen: `enter` when its cursor (`❯`) is on that line,
/// else `up` or `down` toward it. None when the screen shows no cursor or no such line.
pub fn key_toward(screen: &str, yes: &str) -> Option<&'static str> {
    let lines: Vec<&str> = screen.lines().collect();
    // the dialog's own lines: the last "yes" on screen, and the cursor nearest it. A pane a restart reuses still
    // shows the old session's prompt box (`❯ …`) above the dialog, and taking that for the cursor pressed "down"
    // past "yes" and never Enter (thread 10873 [11300]: rtx-render, after a81c03b's idle restart)
    let want = lines.iter().rposition(|l| l.contains(yes))?;
    let at = (0..lines.len())
        .filter(|&i| lines[i].trim_start().starts_with('❯'))
        .min_by_key(|&i| i.abs_diff(want))?;
    Some(match want.cmp(&at) {
        std::cmp::Ordering::Equal => "enter",
        std::cmp::Ordering::Less => "up",
        std::cmp::Ordering::Greater => "down",
    })
}

/// The question on screen, if it's one of Claude Code's known ones, matched word for word (lines
/// joined, so wrapping doesn't matter).
pub fn startup_question(screen: &str) -> Option<&'static Question> {
    let flat = screen.split_whitespace().collect::<Vec<_>>().join(" ");
    QUESTIONS.iter().find(|q| {
        q.lines.iter().all(|l| flat.contains(l)) && flat.contains(q.yes) && q.no.iter().any(|n| flat.contains(n))
    })
}

/// A line on the node's socket with an `op`.
#[derive(Deserialize, Debug, Default)]
pub struct Request {
    pub op: String,
    #[serde(default)]
    pub handle: Option<String>,
    #[serde(default)]
    pub folder: Option<String>,
    #[serde(default)]
    pub argv: Option<Vec<String>>,
    #[serde(default)]
    pub env: Option<BTreeMap<String, String>>,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub text: Option<String>,
}

/// What `session.start` needs, checked.
struct Launch {
    folder: PathBuf,
    argv: Vec<String>,
    env: BTreeMap<String, String>,
    label: Option<String>,
}

/// Never the prompt or env values, even in a debug print: only how many there are.
impl std::fmt::Debug for Launch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Launch {{ folder: {:?}, argv: [{} args], env: [{} vars] }}",
            self.folder,
            self.argv.len(),
            self.env.len()
        )
    }
}

pub struct Options {
    /// The herdr session (`board`).
    pub session: String,
    pub herdr_bin: PathBuf,
    /// herdr's config for the session's server, when the node starts it (else herdr's own).
    pub herdr_config: Option<PathBuf>,
    /// Where launch files go (owner-only), and herdr's output when the node starts it.
    pub state_dir: PathBuf,
    /// This program, for `session-exec`.
    pub exe: PathBuf,
    /// How long `session.start` waits for the agent to get past starting up.
    pub settle: Duration,
}

/// The herdr binary: `$MB_HERDR_BIN`, else `~/.local/bin/herdr` if it's there, else `herdr`.
pub fn default_herdr_bin() -> PathBuf {
    if let Some(b) = std::env::var_os("MB_HERDR_BIN") {
        return b.into();
    }
    let local = crate::config::home().join(".local/bin/herdr");
    if local.exists() {
        local
    } else {
        "herdr".into()
    }
}

#[derive(Debug, Clone)]
struct Entry {
    pane: String,
    since: Option<f64>,
}

/// A session found in herdr: its tab and the pane it runs in.
struct Found {
    pane: PaneInfo,
    tab_id: String,
}

pub struct Sessions {
    opts: Options,
    herdr: tokio::sync::Mutex<Option<Client>>,
    map: Mutex<HashMap<String, Entry>>,
    locks: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    launches: AtomicU64,
    /// What sessions' hooks say (none in tests that don't give it).
    status: OnceLock<Arc<crate::status::Status>>,
}

type Answer = Result<Value, String>;

/// herdr's error without its message (which could echo what was sent).
fn herr(e: &pointman_herdr::Error) -> String {
    match e {
        pointman_herdr::Error::Server { method, code, .. } => format!("herdr {method}: {code}"),
        other => other.to_string(),
    }
}

impl Sessions {
    pub fn new(opts: Options) -> Result<Arc<Self>, String> {
        if opts.session == "default" {
            return Err("the node never uses herdr's default session: name one of its own (--herdr-session)".into());
        }
        SocketTarget::session(&opts.session).map_err(|e| e.to_string())?;
        Ok(Arc::new(Sessions {
            opts,
            herdr: tokio::sync::Mutex::new(None),
            map: Mutex::default(),
            locks: Mutex::default(),
            launches: AtomicU64::new(0),
            status: OnceLock::new(),
        }))
    }

    /// Sessions' hooks, from now on the word on what each is doing.
    pub fn set_status(&self, status: Arc<crate::status::Status>) {
        let _ = self.status.set(status);
    }

    /// The node's herdr session's socket, as herdr gives it to its panes (`HERDR_SOCKET_PATH`).
    pub fn herdr_socket(&self) -> Option<PathBuf> {
        SocketTarget::session(&self.opts.session).ok()?.resolve().ok()
    }

    /// A pane's state as its session's hooks said, and that session's id (None: it has never reported).
    fn hooked(&self, pane: &str) -> Option<(State, String)> {
        self.status.get()?.state_of_pane(pane)
    }

    /// The herdr session's client: connected if its server is running, or started (headless, in
    /// its own process group so it outlives the node) when `start` says so.
    async fn herdr(&self, start: bool) -> Result<Client, String> {
        let mut slot = self.herdr.lock().await;
        if let Some(c) = slot.as_ref() {
            return Ok(c.clone());
        }
        let target = SocketTarget::session(&self.opts.session).map_err(|e| e.to_string())?;
        let client = match Client::connect(target.clone()).await {
            Ok(c) => c,
            Err(e) if e.is_disconnect() && start => {
                self.start_server()?;
                let c = Client::connect_when_ready(target, Default::default(), Duration::from_secs(15))
                    .await
                    .map_err(|e| format!("herdr session {} didn't come up: {e}", self.opts.session))?;
                // what herdr restored of before one session per agent
                if let Ok(snap) = c.session_snapshot().await {
                    self.put_away_per_thread(&c, &snap).await;
                }
                c
            }
            Err(e) if e.is_disconnect() => return Err(format!("herdr session {} isn't running", self.opts.session)),
            Err(e) => return Err(e.to_string()),
        };
        *slot = Some(client.clone());
        Ok(client)
    }

    /// Forgets the client after herdr went away (stopped, restarted, handed off), so the next op
    /// connects again.
    async fn lost(&self, e: &pointman_herdr::Error) {
        if e.is_disconnect() {
            *self.herdr.lock().await = None;
        }
    }

    fn start_server(&self) -> Result<(), String> {
        use std::os::unix::process::CommandExt;
        let log_path = self.opts.state_dir.join(format!("herdr-{}.log", self.opts.session));
        std::fs::create_dir_all(&self.opts.state_dir).map_err(|e| e.to_string())?;
        let log = std::fs::OpenOptions::new().create(true).append(true).open(&log_path).map_err(|e| e.to_string())?;
        let mut cmd =
            server::headless_command(&self.opts.herdr_bin, &self.opts.session, self.opts.herdr_config.as_deref())
                .map_err(|e| e.to_string())?;
        cmd.stdin(std::process::Stdio::null())
            .stdout(log.try_clone().map_err(|e| e.to_string())?)
            .stderr(log)
            .current_dir(crate::config::home())
            .process_group(0); // not the node's: stopping the node (or its launchd job) leaves it running
        let mut child = cmd.spawn().map_err(|e| format!("starting herdr ({}): {e}", self.opts.herdr_bin.display()))?;
        info!("started herdr session {} (pid {}), headless", self.opts.session, child.id());
        std::thread::spawn(move || {
            let _ = child.wait();
        });
        Ok(())
    }

    /// The herdr this node runs sessions with (node health, MB-50).
    pub fn herdr_bin(&self) -> &Path {
        &self.opts.herdr_bin
    }

    /// The node's own herdr session (`board`): a session moved in comes here from any other (MB-418).
    pub fn herdr_session(&self) -> &str {
        &self.opts.session
    }

    /// Whether the node's herdr session is running now (it isn't started to find out).
    pub async fn running(&self) -> bool {
        self.herdr(false).await.is_ok()
    }

    fn lock_for(&self, handle: &str) -> Arc<tokio::sync::Mutex<()>> {
        self.locks.lock().unwrap().entry(handle.to_string()).or_default().clone()
    }

    /// The node starts: if its herdr session is running, find the sessions in it. Tabs from before one
    /// session per agent (`@handle · #thread`) are put away, here and when the node starts herdr: each
    /// agent starts one session afresh, and core resumes none of those (James, thread 1018 [5655]).
    pub async fn rebuild(&self) {
        let Ok(herdr) = self.herdr(false).await else {
            debug!("herdr session {} isn't running: no resident sessions yet", self.opts.session);
            return;
        };
        match herdr.session_snapshot().await {
            Ok(snap) => {
                self.put_away_per_thread(&herdr, &snap).await;
                let found = self.list_found(&snap);
                let mut map = self.map.lock().unwrap();
                for (handle, pane) in &found {
                    // merged: an op answered meanwhile may have put a session in already
                    map.entry(handle.clone()).or_insert(Entry { pane: pane.pane_id.clone(), since: None });
                }
                info!("found {} resident session(s) in herdr session {}", found.len(), self.opts.session);
            }
            Err(e) => warn!("herdr session {}: {}", self.opts.session, herr(&e)),
        }
    }

    /// Tabs from before one session per agent (`@handle · #thread`), closed with whatever runs in them.
    async fn put_away_per_thread(&self, herdr: &Client, snap: &SessionSnapshot) {
        for tab in snap.tabs.iter().filter(|t| per_thread_tab(&t.label)) {
            let Some(pane) = snap.panes.iter().find(|p| p.tab_id == tab.tab_id) else { continue };
            let found = Found { pane: pane.clone(), tab_id: tab.tab_id.clone() };
            match self.put_away(herdr, &found).await {
                Ok(_) => info!("put away {}, a session from before one session per agent", tab.label),
                Err(e) => warn!("putting away {}: {e}", tab.label),
            }
        }
    }

    /// Every session the node made, in the snapshot: tabs labelled `@handle`.
    fn list_found(&self, snap: &SessionSnapshot) -> Vec<(String, PaneInfo)> {
        let mut out = Vec::new();
        for tab in &snap.tabs {
            let Some(handle) = parse_tab_label(&tab.label) else { continue };
            if let Some(p) = self.pane_in(snap, &handle, &tab.tab_id) {
                out.push((handle, p.clone()));
            }
        }
        out.sort_by(|a, b| a.0.cmp(&b.0));
        out
    }

    /// The pane a session runs in: the one the node knows, else the tab's agent pane, else its first.
    fn pane_in<'a>(&self, snap: &'a SessionSnapshot, handle: &str, tab_id: &str) -> Option<&'a PaneInfo> {
        let known = self.map.lock().unwrap().get(handle).map(|e| e.pane.clone());
        let panes: Vec<&PaneInfo> = snap.panes.iter().filter(|p| p.tab_id == tab_id).collect();
        panes
            .iter()
            .find(|p| Some(&p.pane_id) == known.as_ref())
            .or_else(|| panes.iter().find(|p| p.agent.is_some()))
            .or_else(|| panes.first())
            .copied()
    }

    fn find(&self, snap: &SessionSnapshot, handle: &str) -> Option<Found> {
        let label = tab_label(handle);
        snap.tabs.iter().filter(|t| t.label == label).find_map(|t| {
            self.pane_in(snap, handle, &t.tab_id).map(|p| Found { pane: p.clone(), tab_id: t.tab_id.clone() })
        })
    }

    /// A pane's state: `exited` when its shell is back in the foreground, else what its session's hooks said, or
    /// herdr's for a session that has never reported.
    async fn state_of(&self, herdr: &Client, pane: &PaneInfo) -> State {
        let said = || self.hooked(&pane.pane_id).map(|(s, _)| s).unwrap_or_else(|| map_status(pane.agent_status));
        match herdr.pane_process_info(&pane.pane_id).await {
            Ok(pi) if pi.shell_pid.is_some() && pi.foreground_process_group_id == pi.shell_pid => State::Exited,
            Ok(_) => said(),
            Err(e) if e.code().is_some_and(|c| c.contains("not_found")) => State::Missing,
            Err(_) => said(),
        }
    }

    /// The pane's current record (agent status changes), and its state.
    async fn current(&self, herdr: &Client, pane_id: &str) -> (Option<PaneInfo>, State) {
        match herdr.pane_get(pane_id).await {
            Ok(p) => {
                let s = self.state_of(herdr, &p).await;
                (Some(p), s)
            }
            Err(_) => (None, State::Missing),
        }
    }

    /// One op from the socket; the answer's fields (without `id`), or why not.
    pub async fn handle(&self, req: Request) -> Answer {
        match req.op.as_str() {
            "session.list" => self.list().await,
            "session.start" | "session.status" | "session.prompt" | "session.stop" => {
                let handle = req.handle.clone().unwrap_or_default();
                if !valid_handle(&handle) {
                    return Err(
                        "handle: lowercase letters, digits, '-' and '_', starting with a letter (at most 32)".into()
                    );
                }
                match req.op.as_str() {
                    "session.start" => {
                        let launch = check_launch(req)?;
                        self.start(&handle, launch).await
                    }
                    "session.status" => self.status(&handle).await,
                    "session.prompt" => {
                        let text = req.text.filter(|t| !t.is_empty()).ok_or("text: what to type")?;
                        self.prompt(&handle, &text).await
                    }
                    _ => self.stop(&handle).await,
                }
            }
            other => Err(format!("no op {other:?}")),
        }
    }

    async fn status(&self, handle: &str) -> Answer {
        let Ok(herdr) = self.herdr(false).await else {
            return Ok(json!({"ok": true, "pane": null, "state": "missing"}));
        };
        let snap = match herdr.session_snapshot().await {
            Ok(s) => s,
            Err(e) => {
                self.lost(&e).await;
                return Err(herr(&e));
            }
        };
        match self.find(&snap, handle) {
            Some(f) => {
                let state = self.state_of(&herdr, &f.pane).await;
                Ok(json!({"ok": true, "pane": f.pane.pane_id, "state": state.as_str()}))
            }
            None => {
                self.map.lock().unwrap().remove(handle);
                Ok(json!({"ok": true, "pane": null, "state": "missing"}))
            }
        }
    }

    async fn list(&self) -> Answer {
        let sessions: Vec<Value> = self
            .views()
            .await?
            .into_iter()
            .map(|v| json!({"handle": v.handle, "pane": v.pane, "state": v.state.as_str(), "since": v.since}))
            .collect();
        Ok(json!({"ok": true, "sessions": sessions}))
    }

    /// Every session the node has in herdr, as it is now. Empty when herdr's session isn't running
    /// (it isn't started to find out).
    pub async fn views(&self) -> Result<Vec<View>, String> {
        let Ok(herdr) = self.herdr(false).await else { return Ok(Vec::new()) };
        let snap = match herdr.session_snapshot().await {
            Ok(s) => s,
            Err(e) => {
                self.lost(&e).await;
                return Err(herr(&e));
            }
        };
        let mut out = Vec::new();
        for (handle, pane) in self.list_found(&snap) {
            let state = self.state_of(&herdr, &pane).await;
            let since = self.since(&herdr, &handle, &pane).await;
            // the conversation's id as Claude Code reported it: its hooks, else herdr's Claude integration
            let session_id = self.hooked(&pane.pane_id).map(|(_, id)| id).or_else(|| {
                pane.agent_session.as_ref().filter(|s| s.source == "herdr:claude").map(|s| s.value.clone())
            });
            out.push(View { handle, pane: pane.pane_id, state, since, session_id });
        }
        Ok(out)
    }

    /// When a session started: known if this node started it, else its program's age.
    async fn since(&self, herdr: &Client, handle: &str, pane: &PaneInfo) -> Option<f64> {
        if let Some(s) = self.map.lock().unwrap().get(handle).and_then(|e| e.since) {
            return Some(s);
        }
        let pi = herdr.pane_process_info(&pane.pane_id).await.ok()?;
        let pid = pi.foreground_processes.first().map(|p| p.pid).filter(|p| Some(*p) != pi.shell_pid)?;
        let since = tokio::task::spawn_blocking(move || started_at(pid)).await.ok().flatten()?;
        self.map
            .lock()
            .unwrap()
            .entry(handle.to_string())
            .or_insert(Entry { pane: pane.pane_id.clone(), since: None })
            .since = Some(since);
        Some(since)
    }

    async fn start(&self, handle: &str, launch: Launch) -> Answer {
        let lock = self.lock_for(handle);
        let _guard = lock.lock().await;
        let started = Instant::now();
        let herdr = self.herdr(true).await?;
        let snap = match herdr.session_snapshot().await {
            Ok(s) => s,
            Err(e) => {
                self.lost(&e).await;
                return Err(herr(&e));
            }
        };
        // already open: nothing new starts; exited: started again in its pane
        let pane = match self.find(&snap, handle) {
            Some(f) => {
                let state = self.state_of(&herdr, &f.pane).await;
                if state != State::Exited {
                    info!("session @{handle} is already open in pane {} ({})", f.pane.pane_id, state.as_str());
                    return Ok(json!({"ok": true, "pane": f.pane.pane_id, "state": state.as_str(), "existing": true}));
                }
                debug!("session @{handle} had exited in tab {}: starting it again there", f.tab_id);
                f.pane.pane_id
            }
            None => self.make_tab(&herdr, &snap, handle, &launch.folder).await?,
        };
        let label = launch.label.clone().unwrap_or_else(|| tab_label(handle));
        if let Err(e) = herdr.pane_rename(&pane, Some(&label)).await {
            debug!("labelling pane {pane}: {}", herr(&e));
        }
        // what an earlier session in this pane said is no longer so
        if let Some(status) = self.status.get() {
            status.forget_pane(&pane);
        }
        self.launch(&herdr, &pane, &launch).await?;
        self.map.lock().unwrap().insert(handle.to_string(), Entry { pane: pane.clone(), since: Some(now()) });
        let asks = launch.argv.iter().any(|a| a == crate::wakes::DEV_CHANNELS);
        let (state, question, hooked) = self.settle(&herdr, handle, &pane, asks).await;
        info!(
            "session @{handle} started in pane {pane}: {}{} ({:.1} s)",
            state.as_str(),
            if hooked { ", as its hooks say" } else { "" },
            started.elapsed().as_secs_f64()
        );
        let mut answer = json!({"ok": true, "pane": pane, "state": state.as_str()});
        if let Some(q) = question {
            answer["question"] = json!(q);
        }
        if hooked {
            answer["hooked"] = json!(true);
        }
        Ok(answer)
    }

    /// The agent's tab in its workspace (made if needed); its pane.
    async fn make_tab(
        &self,
        herdr: &Client,
        snap: &SessionSnapshot,
        handle: &str,
        folder: &Path,
    ) -> Result<String, String> {
        let cwd = folder.to_string_lossy().into_owned();
        let label = tab_label(handle);
        let ws = snap.workspaces.iter().find(|w| w.label == workspace_label(handle));
        let pane = match ws {
            Some(ws) => {
                let tab = herdr
                    .tab_create(&TabCreate {
                        workspace_id: Some(ws.workspace_id.clone()),
                        label: Some(label),
                        cwd: Some(cwd),
                        env: BTreeMap::new(),
                        focus: false,
                    })
                    .await
                    .map_err(|e| herr(&e))?;
                tab.root_pane.pane_id
            }
            None => {
                let made = herdr
                    .workspace_create(&WorkspaceCreate {
                        label: Some(workspace_label(handle)),
                        cwd: Some(cwd),
                        env: BTreeMap::new(),
                        focus: false,
                    })
                    .await
                    .map_err(|e| herr(&e))?;
                herdr
                    .call("tab.rename", json!({"tab_id": made.tab.tab_id, "label": label}))
                    .await
                    .map_err(|e| herr(&e))?;
                made.root_pane.pane_id
            }
        };
        debug!("session @{handle}: new tab, pane {pane}");
        Ok(pane)
    }

    /// Types `pointman-node session-exec <launch file>` into the pane's shell, and waits for the program
    /// to be running (the shell no longer in the foreground).
    async fn launch(&self, herdr: &Client, pane: &str, launch: &Launch) -> Result<(), String> {
        let file = self.write_launch(launch)?;
        // the shell's first prompt (typing earlier works, but echoes before it)
        let _ = herdr
            .pane_wait_for_output(&PaneWaitForOutput::new(
                pane.to_string(),
                OutputMatch::Regex(r"\S".into()),
                Some(3000),
            ))
            .await;
        let line = format!(" {} session-exec {}", shell_quote(&self.opts.exe.to_string_lossy()), shell_quote(&file));
        let typed = match herdr.pane_send_text(pane, &line).await {
            Ok(()) => herdr.pane_send_keys(pane, &["enter"]).await,
            Err(e) => Err(e),
        };
        if let Err(e) = typed {
            let _ = std::fs::remove_file(&file);
            return Err(herr(&e));
        }
        // a launch file nobody read (the line never ran) doesn't stay
        let stale = file.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(60)).await;
            let _ = std::fs::remove_file(stale);
        });
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if let Ok(pi) = herdr.pane_process_info(pane).await {
                if pi.shell_pid.is_some() && pi.foreground_process_group_id != pi.shell_pid {
                    return Ok(());
                }
            }
            if Instant::now() > deadline {
                // our own message is the only line that may say why (it names argv[0], nothing more)
                let screen = herdr.pane_read(&PaneRead::new(pane, ReadSource::Recent).lines(20)).await;
                let why = screen
                    .ok()
                    .and_then(|r| r.text.lines().rev().find(|l| l.starts_with("pointman-node: ")).map(str::to_string));
                return Err(why.unwrap_or_else(|| "the session's program didn't start".into()));
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    fn write_launch(&self, launch: &Launch) -> Result<String, String> {
        let dir = self.opts.state_dir.join("launch");
        std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&dir).map_err(|e| e.to_string())?;
        let n = self.launches.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(0);
        let path = dir.join(format!("{}-{n}-{nanos}.json", std::process::id()));
        let body = json!({"argv": launch.argv, "env": launch.env, "folder": launch.folder});
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
            .map_err(|e| format!("writing the launch file: {e}"))?;
        f.write_all(body.to_string().as_bytes()).map_err(|e| format!("writing the launch file: {e}"))?;
        Ok(path.to_string_lossy().into_owned())
    }

    /// Past starting up: answers the questions the node answers, names the agent in herdr, and stops once the
    /// session's hooks report (Claude Code is past its questions at start then, and says what it's doing:
    /// `true`); else, for a session without them, once herdr says working, idle or done, or has seen the agent
    /// with no question for two seconds (a first turn under way); or it's blocked on a question the node
    /// doesn't answer. For a session that will be asked the question the node answers (`asks`: its launch loads
    /// the board's channel), herdr's word ends it only once that's answered, or after [`STARTUP_LOOK`]: herdr
    /// can call the pane working before the question is on screen, or still from the session before it in a
    /// reused pane, and a question nobody answers leaves the session refusing every prompt (thread 7940 [9786]:
    /// shipwright, loupe and nodemove, for up to 31 hours). Working once herdr has said so since the answer,
    /// though its first turn may be over by then.
    async fn settle(
        &self,
        herdr: &Client,
        handle: &str,
        pane: &str,
        asks: bool,
    ) -> (State, Option<&'static str>, bool) {
        let began = Instant::now();
        // only a session that will be asked the question the node answers (its launch loads the board's channel)
        // is watched for it: the others are past start-up when herdr says so
        let look = if asks { STARTUP_LOOK.min(self.opts.settle) } else { Duration::ZERO };
        // herdr said working once the node had answered that question (a wake's prompt goes in next)
        let mut worked = false;
        let deadline = began + self.opts.settle;
        let mut named = false;
        let mut pressed = 0;
        let mut entered: Option<Instant> = None;
        let mut quiet_since: Option<Instant> = None;
        let mut blocked_since: Option<Instant> = None;
        let mut hooked_since: Option<Instant> = None;
        loop {
            let (info, state) = self.current(herdr, pane).await;
            let Some(info) = info else { return (State::Missing, None, false) };
            if state == State::Exited {
                return (State::Exited, None, false);
            }
            let screen =
                herdr.pane_read(&PaneRead::new(pane, ReadSource::Visible)).await.map(|r| r.text).unwrap_or_default();
            if let Some(q) = startup_question(&screen) {
                // one the node asked for (the board's channel): its cursor to "yes", then Enter, a few keys
                // at most, and not again while Claude Code takes the Enter; any other, nothing is pressed: a
                // person answers it, or the session is put away
                let key = key_toward(&screen, q.yes).filter(|_| q.answered && pressed < 6);
                match key {
                    _ if entered.is_some_and(|t| t.elapsed() < Duration::from_secs(3)) => {}
                    Some(key) => {
                        pressed += 1;
                        if key == "enter" {
                            entered = Some(Instant::now());
                            info!("session @{handle}: answered \"{}\" at start", q.name);
                        }
                        if let Err(e) = herdr.pane_send_keys(pane, &[key]).await {
                            warn!("session @{handle}: answering \"{}\": {}", q.name, herr(&e));
                        }
                    }
                    None => {
                        warn!(
                            "session @{handle}: Claude Code asks \"{}\" at start; the node doesn't answer it",
                            q.name
                        );
                        return (State::Blocked, Some(q.name), false);
                    }
                }
                if Instant::now() > deadline {
                    return (State::Blocked, Some(q.name), false);
                }
                tokio::time::sleep(Duration::from_millis(200)).await;
                continue;
            }
            if info.agent.is_some() && !named {
                named = true;
                if let Err(e) = herdr.agent_rename(pane, Some(handle)).await {
                    debug!("naming the agent in pane {pane}: {}", herr(&e));
                }
            }
            if let Some((hooked, _)) = self.hooked(pane) {
                // its hooks report: past starting up, and what it says it's doing (once herdr has it named, or
                // a moment on)
                if named || hooked_since.get_or_insert_with(Instant::now).elapsed() > Duration::from_secs(2) {
                    return (hooked, None, true);
                }
            } else if hooked_since.is_some() {
                // (it reported, then its pane started afresh: from the top)
                hooked_since = None;
            }
            match info.agent_status {
                _ if hooked_since.is_some() => {}
                AgentStatus::Working | AgentStatus::Idle | AgentStatus::Done => {
                    let answered = entered.is_some_and(|t| t.elapsed() >= ANSWERED_SETTLES);
                    worked |= entered.is_some() && info.agent_status == AgentStatus::Working;
                    if answered || began.elapsed() >= look {
                        // a first turn over before this looked again (a short reply) still worked: its run is
                        // done once it's idle, not after the grace
                        let state = if worked { State::Working } else { map_status(info.agent_status) };
                        return (state, None, false);
                    }
                }
                AgentStatus::Blocked => {
                    if blocked_since.get_or_insert_with(Instant::now).elapsed() > Duration::from_secs(2) {
                        warn!("session @{handle}: blocked at start on a question the node doesn't answer");
                        return (State::Blocked, None, false);
                    }
                }
                _ if info.agent.is_some() => {
                    let quiet = quiet_since.get_or_insert_with(Instant::now).elapsed();
                    let answered = entered.is_some_and(|t| t.elapsed() >= ANSWERED_SETTLES);
                    if quiet > Duration::from_secs(2) && (answered || began.elapsed() >= look) {
                        return (State::Working, None, false);
                    }
                }
                _ => {}
            }
            if Instant::now() > deadline {
                return (state, None, false);
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }

    /// A session blocked on a start-up question the node answers (one `settle` missed): answered now, as
    /// `settle` would have, within a few seconds. Whether it's past it.
    async fn answer_startup(&self, herdr: &Client, handle: &str, pane: &str) -> bool {
        let until = Instant::now() + Duration::from_secs(6);
        let mut entered: Option<Instant> = None;
        loop {
            let screen =
                herdr.pane_read(&PaneRead::new(pane, ReadSource::Visible)).await.map(|r| r.text).unwrap_or_default();
            let Some(q) = startup_question(&screen) else { return entered.is_some() };
            if !q.answered || Instant::now() > until {
                return false;
            }
            if !entered.is_some_and(|t| t.elapsed() < Duration::from_secs(2)) {
                if let Some(key) = key_toward(&screen, q.yes) {
                    if key == "enter" {
                        entered = Some(Instant::now());
                        warn!("session @{handle}: was still asked \"{}\" at start; answered it now", q.name);
                    }
                    if let Err(e) = herdr.pane_send_keys(pane, &[key]).await {
                        warn!("session @{handle}: answering \"{}\": {}", q.name, herr(&e));
                        return false;
                    }
                }
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }

    async fn prompt(&self, handle: &str, text: &str) -> Answer {
        let text = &typed_text(text);
        if text.trim().is_empty() {
            return Err("text: what to type".into());
        }
        if let Some(why) = prompt_refusal(text) {
            return Err(why);
        }
        // with start and stop held off: the session can't change under it
        let lock = self.lock_for(handle);
        let _guard = lock.lock().await;
        let herdr = self.herdr(false).await?;
        let snap = herdr.session_snapshot().await.map_err(|e| herr(&e))?;
        let Some(found) = self.find(&snap, handle) else {
            return Err(format!("no session for @{handle}"));
        };
        let pane = found.pane.pane_id.clone();
        match self.state_of(&herdr, &found.pane).await {
            State::Exited => return Err(format!("@{handle}'s session has exited")),
            State::Blocked => {
                if !self.answer_startup(&herdr, handle, &pane).await {
                    return Err(format!("@{handle}'s session is asking a question (blocked)"));
                }
                // herdr can still say blocked a moment after the question has gone, and its agent.prompt refuses
                // then: the prompt would be given back and the thread told it's stuck when it no longer is
                let until = Instant::now() + Duration::from_secs(5);
                while self.current(&herdr, &pane).await.1 == State::Blocked && Instant::now() < until {
                    tokio::time::sleep(Duration::from_millis(200)).await;
                }
            }
            _ => {}
        }
        // right before it goes in: the pane's foreground is still the agent, not its shell
        match herdr.pane_process_info(&pane).await {
            Ok(pi) if pi.shell_pid.is_some() && pi.foreground_process_group_id != pi.shell_pid => {}
            Ok(_) => return Err(format!("@{handle}'s session has exited")),
            Err(e) => return Err(herr(&e)),
        }
        // herdr's agent.prompt only: it knows the agent, refuses one that's asking something, and
        // pastes as the agent expects. Nothing is typed into a pane herdr won't prompt.
        match herdr.agent_prompt(&AgentPrompt { target: pane.clone(), text: text.to_string(), wait: None }).await {
            Ok(_) => {}
            Err(e) if e.code() == Some("agent_blocked") => {
                return Err(format!("@{handle}'s session is asking a question (blocked)"))
            }
            Err(e) => {
                self.lost(&e).await;
                return Err(format!(
                    "herdr won't prompt the agent in @{handle}'s pane ({}); nothing was typed",
                    herr(&e)
                ));
            }
        }
        // the state once it's taken: working (or still idle if it hasn't started yet)
        let deadline = Instant::now() + Duration::from_secs(3);
        let state = loop {
            let (_, s) = self.current(&herdr, &pane).await;
            if s != State::Idle || Instant::now() > deadline {
                break s;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        };
        info!("prompt for @{handle} ({} characters) into pane {pane}: {}", text.chars().count(), state.as_str());
        Ok(json!({"ok": true, "state": state.as_str()}))
    }

    // ------------------------------------------------------------ for terminals and questions (MB-259)

    /// The pane the agent's open session runs in, if there is one.
    pub async fn pane_of(&self, handle: &str) -> Result<Option<String>, String> {
        let herdr = self.herdr(false).await?;
        let snap = match herdr.session_snapshot().await {
            Ok(s) => s,
            Err(e) => {
                self.lost(&e).await;
                return Err(herr(&e));
            }
        };
        Ok(self.find(&snap, handle).map(|f| f.pane.pane_id))
    }

    /// What a pane shows now, row by row from the top: plain text, or with its colours (`ansi`).
    pub async fn screen(&self, pane: &str, ansi: bool) -> Result<String, String> {
        let herdr = self.herdr(false).await?;
        let mut read = PaneRead::new(pane, ReadSource::Visible);
        if ansi {
            read.format = Some(ReadFormat::Ansi);
            read.strip_ansi = Some(false);
        }
        match herdr.pane_read(&read).await {
            Ok(r) => Ok(r.text),
            Err(e) => {
                self.lost(&e).await;
                Err(herr(&e))
            }
        }
    }

    /// A pane's state now (`missing` once it's gone).
    pub async fn pane_state(&self, pane: &str) -> State {
        match self.herdr(false).await {
            Ok(herdr) => self.current(&herdr, pane).await.1,
            Err(_) => State::Missing,
        }
    }

    /// Bytes as a person's keyboard sends them, into a pane: control keys and escapes included.
    pub async fn send_raw(&self, pane: &str, text: &str) -> Result<(), String> {
        let herdr = self.herdr(false).await?;
        herdr.pane_send_text(pane, text).await.map_err(|e| herr(&e))
    }

    /// Named keys into a pane (`down`, `enter`).
    pub async fn send_keys(&self, pane: &str, keys: &[&str]) -> Result<(), String> {
        let herdr = self.herdr(false).await?;
        herdr.pane_send_keys(pane, keys).await.map_err(|e| herr(&e))
    }

    /// A pane's size in cells (columns, rows), from herdr's layout.
    pub async fn pane_size(&self, pane: &str) -> Option<(u16, u16)> {
        let herdr = self.herdr(false).await.ok()?;
        let layout = herdr.call("pane.layout", json!({"pane_id": pane})).await.ok()?;
        let rect = layout["layout"]["panes"].as_array()?.iter().find(|p| p["pane_id"] == pane)?["rect"].clone();
        let (w, h) = (rect["width"].as_u64()?, rect["height"].as_u64()?);
        Some((u16::try_from(w).ok()?, u16::try_from(h).ok()?))
    }

    async fn stop(&self, handle: &str) -> Answer {
        let lock = self.lock_for(handle);
        let _guard = lock.lock().await;
        let Ok(herdr) = self.herdr(false).await else {
            self.map.lock().unwrap().remove(handle);
            return Ok(json!({"ok": true}));
        };
        let snap = herdr.session_snapshot().await.map_err(|e| herr(&e))?;
        let Some(found) = self.find(&snap, handle) else {
            self.map.lock().unwrap().remove(handle);
            return Ok(json!({"ok": true}));
        };
        let exited = self.put_away(&herdr, &found).await?;
        self.map.lock().unwrap().remove(handle);
        info!(
            "session @{handle} stopped (pane {}{})",
            found.pane.pane_id,
            if exited { "" } else { "; closed with its tab" }
        );
        Ok(json!({"ok": true, "stopped": true}))
    }

    /// How many commands the program in the pane runs ([`commands_of`]): while its session is idle, those it
    /// left running in the background, which ending it would end.
    pub async fn commands(&self, pane: &str) -> Result<usize, String> {
        let herdr = self.herdr(false).await?;
        let pi = herdr.pane_process_info(pane).await.map_err(|e| herr(&e))?;
        match pi.foreground_process_group_id.filter(|g| Some(*g) != pi.shell_pid) {
            Some(group) => {
                Ok(commands_of(group, &tokio::task::spawn_blocking(processes).await.map_err(|e| e.to_string())??))
            }
            None => Ok(0),
        }
    }

    /// Ends the agent's program and keeps its pane, so it can start again there (a restart, wakes.rs): `/exit`
    /// through herdr's `agent.prompt` (a paste, so Claude Code's vim mode doesn't matter), then the pane's shell
    /// back within `wait`. Its pane. Nothing is sent to one that has exited already.
    pub async fn end(&self, handle: &str, wait: Duration) -> Result<String, String> {
        let lock = self.lock_for(handle);
        let _guard = lock.lock().await;
        let herdr = self.herdr(false).await?;
        let snap = herdr.session_snapshot().await.map_err(|e| herr(&e))?;
        let found = self.find(&snap, handle).ok_or_else(|| format!("no session for @{handle}"))?;
        let pane = found.pane.pane_id.clone();
        if self.state_of(&herdr, &found.pane).await == State::Exited {
            return Ok(pane);
        }
        let exit = AgentPrompt { target: pane.clone(), text: "/exit".into(), wait: None };
        if let Err(e) = herdr.agent_prompt(&exit).await {
            self.lost(&e).await;
            return Err(format!("herdr wouldn't send @{handle}'s session /exit ({})", herr(&e)));
        }
        let until = Instant::now() + wait;
        loop {
            match herdr.pane_process_info(&pane).await {
                Ok(pi) if pi.shell_pid.is_some() && pi.foreground_process_group_id == pi.shell_pid => break,
                Err(e) if e.code().is_some_and(|c| c.contains("not_found")) => {
                    self.map.lock().unwrap().remove(handle);
                    return Err(format!("@{handle}'s pane closed as it ended"));
                }
                _ => {}
            }
            if Instant::now() >= until {
                return Err(format!("@{handle}'s session was sent /exit but still runs in pane {pane}"));
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        info!("session @{handle} ended in pane {pane}, which stays");
        Ok(pane)
    }

    /// Ends a session and closes its tab. Ctrl-C ends a turn, then Claude Code itself ("Press Ctrl-C
    /// again to exit"); the conversation is saved as it goes, so it stays resumable. True when the
    /// program exited before its tab closed.
    async fn put_away(&self, herdr: &Client, found: &Found) -> Result<bool, String> {
        let pane = &found.pane.pane_id;
        let mut exited = false;
        for _ in 0..3 {
            if self.state_of(herdr, &found.pane).await == State::Exited {
                exited = true;
                break;
            }
            let _ = herdr.pane_send_keys(pane, &["ctrl+c"]).await;
            let until = Instant::now() + Duration::from_millis(700);
            while Instant::now() < until {
                tokio::time::sleep(Duration::from_millis(100)).await;
                if self.state_of(herdr, &found.pane).await == State::Exited {
                    exited = true;
                    break;
                }
            }
            if exited {
                break;
            }
        }
        if let Err(e) = herdr.tab_close(&found.tab_id).await {
            if !e.code().is_some_and(|c| c.contains("not_found")) {
                return Err(herr(&e));
            }
        }
        Ok(exited)
    }
}

fn check_launch(req: Request) -> Result<Launch, String> {
    let folder = PathBuf::from(req.folder.unwrap_or_default());
    if !folder.is_absolute() || !folder.is_dir() {
        return Err("folder: an absolute path to a folder that exists".into());
    }
    let argv = req.argv.unwrap_or_default();
    if argv.is_empty() || argv[0].is_empty() {
        return Err("argv: the command to run, as a list".into());
    }
    let env = req.env.unwrap_or_default();
    for k in env.keys() {
        let ok = k.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
            && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
        if !ok {
            return Err("env: names of letters, digits and '_'".into());
        }
    }
    let label = req.label.filter(|l| !l.trim().is_empty()).map(|l| l.chars().take(120).collect());
    Ok(Launch { folder, argv, env, label })
}

/// `pointman-node session-exec <file>`: in the session's pane, reads and deletes the launch file and
/// becomes `argv` (in `folder`, with `env` added). Only returns if that fails.
pub fn exec_launch(file: &Path) -> i32 {
    use std::os::unix::process::CommandExt;
    let text = std::fs::read_to_string(file);
    let _ = std::fs::remove_file(file);
    let Ok(text) = text else {
        eprintln!("pointman-node: this session's launch is gone (already used, or expired)");
        return 1;
    };
    #[derive(Deserialize)]
    struct L {
        argv: Vec<String>,
        #[serde(default)]
        env: BTreeMap<String, String>,
        folder: PathBuf,
    }
    let Ok(l) = serde_json::from_str::<L>(&text) else {
        eprintln!("pointman-node: a launch file that isn't one");
        return 1;
    };
    let Some((program, args)) = l.argv.split_first() else {
        eprintln!("pointman-node: nothing to run");
        return 1;
    };
    let err = std::process::Command::new(program).args(args).envs(&l.env).current_dir(&l.folder).exec();
    eprintln!("pointman-node: couldn't start {program}: {err}");
    127
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_programs_commands_are_its_childrens_own_process_groups() {
        // claude 100 (its group), its MCP servers 101 and 102 in it, a Bash call 103 in its own group, and that
        // call's child 104 in that one; elsewhere, a shell 200 and its job 201
        let table = [
            (100, 50, 100),
            (101, 100, 100),
            (102, 100, 100),
            (103, 100, 103),
            (104, 103, 103),
            (200, 1, 200),
            (201, 200, 201),
        ];
        assert_eq!(commands_of(100, &table), 1);
        assert_eq!(commands_of(100, &table[..3]), 0, "its MCP servers aren't commands");
        assert_eq!(commands_of(100, &[(100, 50, 100), (103, 100, 103), (105, 100, 105)]), 2);
        // this test's own process is in the table, under its parent
        let me = std::process::id();
        let all = processes().unwrap();
        assert!(all.iter().any(|p| p.0 == me && p.1 == std::os::unix::process::parent_id()), "{}", all.len());
    }

    #[test]
    fn handles_labels_and_names() {
        assert!(valid_handle("scene") && valid_handle("a") && valid_handle("ab_c-9"));
        assert!(!valid_handle("Scene") && !valid_handle("9a") && !valid_handle("") && !valid_handle("a b"));
        assert!(!valid_handle(&"a".repeat(33)) && valid_handle(&"a".repeat(32)));
        // one tab per agent, named for it
        assert_eq!(tab_label("scene"), "@scene");
        assert_eq!(parse_tab_label("@scene"), Some("scene".to_string()));
        assert_eq!(parse_tab_label("@Scene"), None);
        assert_eq!(parse_tab_label("scene"), None);
        assert_eq!(parse_tab_label("@scene · #1229"), None, "a tab from before is no agent's session");
        // those are put away when the node starts; nothing else is
        assert!(per_thread_tab("@scene · #1229"));
        for not in ["@scene", "@scene · #", "@scene · #x", "@Scene · #1", "scene · #1", "notes"] {
            assert!(!per_thread_tab(not), "{not}");
        }
    }

    #[test]
    fn herdr_states() {
        assert_eq!(map_status(AgentStatus::Working), State::Working);
        assert_eq!(map_status(AgentStatus::Idle), State::Idle);
        assert_eq!(map_status(AgentStatus::Done), State::Idle);
        assert_eq!(map_status(AgentStatus::Blocked), State::Blocked);
        assert_eq!(map_status(AgentStatus::Unknown), State::Working);
        assert_eq!(map_status(AgentStatus::Unrecognized), State::Working);
    }

    #[test]
    fn process_ages() {
        assert_eq!(parse_etime("00:05"), Some(5));
        assert_eq!(parse_etime(" 01:02:03\n"), Some(3723));
        assert_eq!(parse_etime("2-03:04:05"), Some(2 * 86400 + 3 * 3600 + 4 * 60 + 5));
        assert_eq!(parse_etime(""), None);
        assert_eq!(parse_etime("x"), None);
    }

    #[test]
    fn some_prompts_are_never_typed() {
        for bad in ["!rm -rf ~", "/exit", "#remember this", "  !ls", "\n/clear"] {
            assert!(prompt_refusal(bad).is_some(), "{bad:?}");
        }
        for ok in ["New on the Message Board for you: [7]", "a / b", "fix #12", "say hi!"] {
            assert!(prompt_refusal(ok).is_none(), "{ok:?}");
        }
    }

    #[test]
    fn typed_text_has_no_escapes() {
        assert_eq!(typed_text("hi\x1b[201~\x1b:q!\r\nthere\tx\u{7f}"), "hi[201~:q!\nthere\tx");
        assert_eq!(typed_text("New on the Message Board for you: [7]"), "New on the Message Board for you: [7]");
    }

    #[test]
    fn quoting() {
        assert_eq!(shell_quote("/a b/c"), "'/a b/c'");
        assert_eq!(shell_quote("it's"), r"'it'\''s'");
    }

    #[test]
    fn questions_at_start() {
        // Claude Code 2.1.284's trust dialog, as it renders (wrapped), word for word
        let trust = "Accessing workspace:\n\n /private/tmp/x\n\n Quick safety check: Is this a project you created or one\n you trust? (Like your own code, a well-known open source project, or work from your team).\n If not, take a moment to review what's in this folder first.\n\n Claude Code'll be able to read, edit, and execute files here.\n\n Security guide\n\n ❯ No, exit\n   Yes, I trust this folder\n\n Enter to confirm · Esc to cancel";
        assert_eq!(startup_question(trust).map(|q| q.name), Some("trust this folder"));
        let gated = trust.replace("No, exit", "No, continue without these permissions");
        assert!(startup_question(&gated).is_some());
        // loose words, an older wording, or the question without its options: not it
        let older = "Do you trust the files in this folder?\n\n /tmp/x\n\n❯ 1. Yes, proceed\n  2. No, exit\n\n Enter to confirm · Esc to exit";
        assert!(startup_question(older).is_none());
        assert!(startup_question("trust this folder? enter to confirm").is_none());
        assert!(startup_question(&trust.replace("Yes, I trust this folder", "Yes")).is_none());
        assert!(startup_question("❯ reply with the word ok\n⏺ ok\n  -- INSERT -- ⏵⏵ auto mode on").is_none());
        // the node never answers it: nothing to press
        assert!(!startup_question(trust).unwrap().answered);
    }

    #[test]
    fn the_dev_channels_question_is_answered() {
        // Claude Code 2.1.284's dialog for --dangerously-load-development-channels, in its own words
        let dialog = |cursor_on_yes: bool| {
            let (yes, exit) = if cursor_on_yes { ("❯", " ") } else { (" ", "❯") };
            format!(
                " WARNING: Loading development channels\n\n --dangerously-load-development-channels is for local channel development only. Do not use this option to run channels you have downloaded off the internet.\n\n Please use --channels to run a list of approved channels.\n\n Channels: server:pointman-agent-channel\n\n {yes} 1. I am using this for local development\n {exit} 2. Exit\n\n Enter to confirm · Esc to cancel"
            )
        };
        let q = startup_question(&dialog(true)).expect("the dialog");
        assert_eq!((q.name, q.answered), ("loading development channels", true));
        // Enter only with the cursor on "I am using this for local development"; else toward it
        assert_eq!(key_toward(&dialog(true), q.yes), Some("enter"));
        assert_eq!(key_toward(&dialog(false), q.yes), Some("up"));
        let below = "❯ 1. Exit\n  2. I am using this for local development";
        assert_eq!(key_toward(below, q.yes), Some("down"));
        // no cursor, or no such line: nothing is pressed
        assert_eq!(key_toward(&dialog(true).replace('❯', " "), q.yes), None);
        assert_eq!(key_toward("❯ 1. Exit", q.yes), None);
        // a pane a restart reused: the old session's prompt box above the dialog isn't its cursor
        let reused = format!("❯ /exit\n  ⎿  Bye!\n$ claude …\n{}", dialog(true));
        assert_eq!(key_toward(&reused, q.yes), Some("enter"));
        let reused = format!("❯ /exit\n  ⎿  Bye!\n$ claude …\n{}", dialog(false));
        assert_eq!(key_toward(&reused, q.yes), Some("up"));
        // the words without the warning aren't it
        assert!(startup_question("I am using this for local development\nExit").is_none());
    }

    #[test]
    fn launches_are_checked() {
        let dir = std::env::temp_dir();
        let ok = Request {
            op: "session.start".into(),
            folder: Some(dir.to_string_lossy().into_owned()),
            argv: Some(vec!["claude".into(), "hi".into()]),
            env: Some(BTreeMap::from([("MB_RUN_ID".to_string(), "5".to_string())])),
            ..Request::default()
        };
        assert!(check_launch(ok).is_ok());
        let relative = Request { folder: Some("x".into()), argv: Some(vec!["a".into()]), ..Request::default() };
        assert!(check_launch(relative).unwrap_err().starts_with("folder"));
        let empty = Request { folder: Some(dir.to_string_lossy().into_owned()), ..Request::default() };
        assert!(check_launch(empty).unwrap_err().starts_with("argv"));
        let bad_env = Request {
            folder: Some(dir.to_string_lossy().into_owned()),
            argv: Some(vec!["a".into()]),
            env: Some(BTreeMap::from([("A=B".to_string(), "x".to_string())])),
            ..Request::default()
        };
        assert!(check_launch(bad_env).unwrap_err().starts_with("env"));
    }

    #[test]
    fn never_the_default_session() {
        let opts = |s: &str| Options {
            session: s.into(),
            herdr_bin: "herdr".into(),
            herdr_config: None,
            state_dir: std::env::temp_dir(),
            exe: "pointman-node".into(),
            settle: Duration::from_secs(1),
        };
        assert!(Sessions::new(opts("default")).is_err());
        assert!(Sessions::new(opts("../x")).is_err());
        assert!(Sessions::new(opts("board")).is_ok());
    }

    #[test]
    fn exec_launch_reads_and_removes_its_file() {
        let dir = std::env::temp_dir().join(format!("pointman-node-exec-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("l.json");
        // a program that doesn't exist: exec fails, and the file is gone either way
        std::fs::write(&file, json!({"argv": ["/nonexistent/x"], "env": {}, "folder": dir}).to_string()).unwrap();
        assert_eq!(exec_launch(&file), 127);
        assert!(!file.exists());
        assert_eq!(exec_launch(&file), 1);
        std::fs::remove_dir_all(dir).ok();
    }
}
