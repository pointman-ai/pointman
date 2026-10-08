//! Resident sessions: agents living in interactive Claude Code sessions inside herdr, which the
//! node owns (docs/dev/sessions.md, PRD step 3). The node's local socket takes `session.start`,
//! `session.status`, `session.prompt`, `session.stop` and `session.list`.
//!
//! - **Where:** a herdr session of the node's own (`board`, never the default one people use),
//!   started headless when the first session starts. One workspace per agent (`@scene`), one tab
//!   per thread (`@scene · #1229`): the tab's label is how the node finds a session again, so a
//!   restarted node rebuilds its map from `session.snapshot`.
//! - **Starting:** the node writes `{argv, env, folder}` to an owner-only launch file and types
//!   `pointman-node session-exec <file>` into the tab's shell; that reads and deletes the file and execs
//!   `argv` in `folder` with `env` added. So the prompt and any token never sit on a command line,
//!   in the shell's history or in a log, and the pane's process is the agent itself (herdr
//!   recognises `claude` by it). Anything Claude Code asks once at start that the node knows (a new
//!   folder's trust question) it answers itself.
//! - **State:** `exited` when the pane's shell is back in the foreground; otherwise herdr's
//!   (its Claude integration and screen detection): working, idle (idle or done), blocked. Before
//!   herdr has classified a running agent (a first turn can end before it does), `working`.
//! - **Prompting:** herdr's `agent.prompt` (one submission, bracketed paste, queued by Claude Code
//!   while it works); for a pane herdr doesn't treat as an agent, the text typed and Enter.
//! - **Logs** say the handle, thread, pane and state; never argv, env or a prompt's text.

use std::collections::{BTreeMap, HashMap};
use std::io::Write as _;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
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
    pub thread: u64,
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

pub fn tab_label(handle: &str, thread: u64) -> String {
    format!("@{handle} · #{thread}")
}

/// A tab label the node made: `@handle · #thread`.
pub fn parse_tab_label(label: &str) -> Option<(String, u64)> {
    let rest = label.strip_prefix('@')?;
    let (handle, thread) = rest.split_once(" · #")?;
    let thread: u64 = thread.parse().ok()?;
    valid_handle(handle).then(|| (handle.to_string(), thread))
}

/// The herdr agent name for a session, unique per handle and thread and at most 32 characters.
pub fn agent_name(handle: &str, thread: u64) -> String {
    let suffix = format!("-{thread}");
    let keep = 32usize.saturating_sub(suffix.len()).min(handle.len());
    format!("{}{suffix}", &handle[..keep])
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

/// A question Claude Code asks at start, known by its exact words. The node answers none of them:
/// a session that asks is `blocked`, and says which question it is.
pub struct Question {
    pub name: &'static str,
    /// Its title and question, word for word.
    pub lines: &'static [&'static str],
    /// Its options: the first, and one of the rest.
    pub yes: &'static str,
    pub no: &'static [&'static str],
}

/// Claude Code 2.1.284's trust dialog, in its own words (from its binary): "Accessing workspace:",
/// the question, and "Yes, I trust this folder" / "No, exit" (or "No, continue without these
/// permissions"). Its focus starts on "No", and it can say the folder pre-approves tools: never
/// answered by the node.
pub const QUESTIONS: &[Question] = &[Question {
    name: "trust this folder",
    lines: &["Accessing workspace:", "Quick safety check: Is this a project you created or one you trust?"],
    yes: "Yes, I trust this folder",
    no: &["No, exit", "No, continue without these permissions"],
}];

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
    pub thread: Option<u64>,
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
    map: Mutex<HashMap<(String, u64), Entry>>,
    locks: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    launches: AtomicU64,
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
        }))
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
                Client::connect_when_ready(target, Default::default(), Duration::from_secs(15))
                    .await
                    .map_err(|e| format!("herdr session {} didn't come up: {e}", self.opts.session))?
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

    /// Whether the node's herdr session is running now (it isn't started to find out).
    pub async fn running(&self) -> bool {
        self.herdr(false).await.is_ok()
    }

    fn lock_for(&self, handle: &str) -> Arc<tokio::sync::Mutex<()>> {
        self.locks.lock().unwrap().entry(handle.to_string()).or_default().clone()
    }

    /// The node starts: if its herdr session is running, find the sessions in it.
    pub async fn rebuild(&self) {
        let Ok(herdr) = self.herdr(false).await else {
            debug!("herdr session {} isn't running: no resident sessions yet", self.opts.session);
            return;
        };
        match herdr.session_snapshot().await {
            Ok(snap) => {
                let found = self.list_found(&snap);
                let mut map = self.map.lock().unwrap();
                for ((handle, thread), pane) in &found {
                    // merged: an op answered meanwhile may have put a session in already
                    map.entry((handle.clone(), *thread)).or_insert(Entry { pane: pane.pane_id.clone(), since: None });
                }
                info!("found {} resident session(s) in herdr session {}", found.len(), self.opts.session);
            }
            Err(e) => warn!("herdr session {}: {}", self.opts.session, herr(&e)),
        }
    }

    /// Every session the node made, in the snapshot: tabs labelled `@handle · #thread`.
    fn list_found(&self, snap: &SessionSnapshot) -> Vec<((String, u64), PaneInfo)> {
        let mut out = Vec::new();
        for tab in &snap.tabs {
            let Some(key) = parse_tab_label(&tab.label) else { continue };
            if let Some(p) = self.pane_in(snap, &key, &tab.tab_id) {
                out.push((key, p.clone()));
            }
        }
        out.sort_by(|a, b| a.0.cmp(&b.0));
        out
    }

    /// The pane a session runs in: the one the node knows, else the tab's agent pane, else its first.
    fn pane_in<'a>(&self, snap: &'a SessionSnapshot, key: &(String, u64), tab_id: &str) -> Option<&'a PaneInfo> {
        let known = self.map.lock().unwrap().get(key).map(|e| e.pane.clone());
        let panes: Vec<&PaneInfo> = snap.panes.iter().filter(|p| p.tab_id == tab_id).collect();
        panes
            .iter()
            .find(|p| Some(&p.pane_id) == known.as_ref())
            .or_else(|| panes.iter().find(|p| p.agent.is_some()))
            .or_else(|| panes.first())
            .copied()
    }

    fn find(&self, snap: &SessionSnapshot, handle: &str, thread: u64) -> Option<Found> {
        let label = tab_label(handle, thread);
        let key = (handle.to_string(), thread);
        snap.tabs.iter().filter(|t| t.label == label).find_map(|t| {
            self.pane_in(snap, &key, &t.tab_id).map(|p| Found { pane: p.clone(), tab_id: t.tab_id.clone() })
        })
    }

    /// A pane's state: `exited` when its shell is back in the foreground, else herdr's.
    async fn state_of(&self, herdr: &Client, pane: &PaneInfo) -> State {
        match herdr.pane_process_info(&pane.pane_id).await {
            Ok(pi) if pi.shell_pid.is_some() && pi.foreground_process_group_id == pi.shell_pid => State::Exited,
            Ok(_) => map_status(pane.agent_status),
            Err(e) if e.code().is_some_and(|c| c.contains("not_found")) => State::Missing,
            Err(_) => map_status(pane.agent_status),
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
                let Some(thread) = req.thread else { return Err("thread: a thread id".into()) };
                match req.op.as_str() {
                    "session.start" => {
                        let launch = check_launch(req)?;
                        self.start(&handle, thread, launch).await
                    }
                    "session.status" => self.status(&handle, thread).await,
                    "session.prompt" => {
                        let text = req.text.filter(|t| !t.is_empty()).ok_or("text: what to type")?;
                        self.prompt(&handle, thread, &text).await
                    }
                    _ => self.stop(&handle, thread).await,
                }
            }
            other => Err(format!("no op {other:?}")),
        }
    }

    async fn status(&self, handle: &str, thread: u64) -> Answer {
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
        match self.find(&snap, handle, thread) {
            Some(f) => {
                let state = self.state_of(&herdr, &f.pane).await;
                Ok(json!({"ok": true, "pane": f.pane.pane_id, "state": state.as_str()}))
            }
            None => {
                self.map.lock().unwrap().remove(&(handle.to_string(), thread));
                Ok(json!({"ok": true, "pane": null, "state": "missing"}))
            }
        }
    }

    async fn list(&self) -> Answer {
        let sessions: Vec<Value> = self
            .views()
            .await?
            .into_iter()
            .map(|v| {
                json!({"handle": v.handle, "thread": v.thread, "pane": v.pane, "state": v.state.as_str(),
                       "since": v.since})
            })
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
        for ((handle, thread), pane) in self.list_found(&snap) {
            let state = self.state_of(&herdr, &pane).await;
            let since = self.since(&herdr, &(handle.clone(), thread), &pane).await;
            // the conversation's id as Claude Code reported it (herdr's Claude integration)
            let session_id =
                pane.agent_session.as_ref().filter(|s| s.source == "herdr:claude").map(|s| s.value.clone());
            out.push(View { handle, thread, pane: pane.pane_id, state, since, session_id });
        }
        Ok(out)
    }

    /// When a session started: known if this node started it, else its program's age.
    async fn since(&self, herdr: &Client, key: &(String, u64), pane: &PaneInfo) -> Option<f64> {
        if let Some(s) = self.map.lock().unwrap().get(key).and_then(|e| e.since) {
            return Some(s);
        }
        let pi = herdr.pane_process_info(&pane.pane_id).await.ok()?;
        let pid = pi.foreground_processes.first().map(|p| p.pid).filter(|p| Some(*p) != pi.shell_pid)?;
        let since = tokio::task::spawn_blocking(move || started_at(pid)).await.ok().flatten()?;
        self.map
            .lock()
            .unwrap()
            .entry(key.clone())
            .or_insert(Entry { pane: pane.pane_id.clone(), since: None })
            .since = Some(since);
        Some(since)
    }

    async fn start(&self, handle: &str, thread: u64, launch: Launch) -> Answer {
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
        let key = (handle.to_string(), thread);
        // already open: nothing new starts; exited: started again in its pane
        let pane = match self.find(&snap, handle, thread) {
            Some(f) => {
                let state = self.state_of(&herdr, &f.pane).await;
                if state != State::Exited {
                    info!(
                        "session @{handle} #{thread} is already open in pane {} ({})",
                        f.pane.pane_id,
                        state.as_str()
                    );
                    return Ok(json!({"ok": true, "pane": f.pane.pane_id, "state": state.as_str(), "existing": true}));
                }
                debug!("session @{handle} #{thread} had exited in tab {}: starting it again there", f.tab_id);
                f.pane.pane_id
            }
            None => self.make_tab(&herdr, &snap, handle, thread, &launch.folder).await?,
        };
        let label = launch.label.clone().unwrap_or_else(|| tab_label(handle, thread));
        if let Err(e) = herdr.pane_rename(&pane, Some(&label)).await {
            debug!("labelling pane {pane}: {}", herr(&e));
        }
        self.launch(&herdr, &pane, &launch).await?;
        self.map.lock().unwrap().insert(key, Entry { pane: pane.clone(), since: Some(now()) });
        let (state, question) = self.settle(&herdr, handle, thread, &pane).await;
        info!(
            "session @{handle} #{thread} started in pane {pane}: {} ({:.1} s)",
            state.as_str(),
            started.elapsed().as_secs_f64()
        );
        let mut answer = json!({"ok": true, "pane": pane, "state": state.as_str()});
        if let Some(q) = question {
            answer["question"] = json!(q);
        }
        Ok(answer)
    }

    /// A tab for the thread in the agent's workspace (made if needed); its pane.
    async fn make_tab(
        &self,
        herdr: &Client,
        snap: &SessionSnapshot,
        handle: &str,
        thread: u64,
        folder: &Path,
    ) -> Result<String, String> {
        let cwd = folder.to_string_lossy().into_owned();
        let label = tab_label(handle, thread);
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
        debug!("session @{handle} #{thread}: new tab, pane {pane}");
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

    /// Past starting up: answers the questions the node knows, names the agent in herdr, and
    /// stops once herdr says working, idle or done; or has seen the agent with no question for
    /// two seconds (a first turn under way); or it's blocked on a question the node doesn't know.
    async fn settle(&self, herdr: &Client, handle: &str, thread: u64, pane: &str) -> (State, Option<&'static str>) {
        let deadline = Instant::now() + self.opts.settle;
        let mut named = false;
        let mut quiet_since: Option<Instant> = None;
        let mut blocked_since: Option<Instant> = None;
        loop {
            let (info, state) = self.current(herdr, pane).await;
            let Some(info) = info else { return (State::Missing, None) };
            if state == State::Exited {
                return (State::Exited, None);
            }
            let screen =
                herdr.pane_read(&PaneRead::new(pane, ReadSource::Visible)).await.map(|r| r.text).unwrap_or_default();
            if let Some(q) = startup_question(&screen) {
                // nothing is pressed: a person answers it, or the session is put away
                warn!(
                    "session @{handle} #{thread}: Claude Code asks \"{}\" at start; the node doesn't answer it",
                    q.name
                );
                return (State::Blocked, Some(q.name));
            }
            if info.agent.is_some() && !named {
                named = true;
                if let Err(e) = herdr.agent_rename(pane, Some(&agent_name(handle, thread))).await {
                    debug!("naming the agent in pane {pane}: {}", herr(&e));
                }
            }
            match info.agent_status {
                AgentStatus::Working | AgentStatus::Idle | AgentStatus::Done => {
                    return (map_status(info.agent_status), None)
                }
                AgentStatus::Blocked => {
                    if blocked_since.get_or_insert_with(Instant::now).elapsed() > Duration::from_secs(2) {
                        warn!("session @{handle} #{thread}: blocked at start on a question the node doesn't answer");
                        return (State::Blocked, None);
                    }
                }
                _ if info.agent.is_some() => {
                    if quiet_since.get_or_insert_with(Instant::now).elapsed() > Duration::from_secs(2) {
                        return (State::Working, None);
                    }
                }
                _ => {}
            }
            if Instant::now() > deadline {
                return (state, None);
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }

    async fn prompt(&self, handle: &str, thread: u64, text: &str) -> Answer {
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
        let Some(found) = self.find(&snap, handle, thread) else {
            return Err(format!("no session for @{handle} #{thread}"));
        };
        let pane = found.pane.pane_id.clone();
        match self.state_of(&herdr, &found.pane).await {
            State::Exited => return Err(format!("the session for @{handle} #{thread} has exited")),
            State::Blocked => {
                return Err(format!("the session for @{handle} #{thread} is asking a question (blocked)"))
            }
            _ => {}
        }
        // right before it goes in: the pane's foreground is still the agent, not its shell
        match herdr.pane_process_info(&pane).await {
            Ok(pi) if pi.shell_pid.is_some() && pi.foreground_process_group_id != pi.shell_pid => {}
            Ok(_) => return Err(format!("the session for @{handle} #{thread} has exited")),
            Err(e) => return Err(herr(&e)),
        }
        // herdr's agent.prompt only: it knows the agent, refuses one that's asking something, and
        // pastes as the agent expects. Nothing is typed into a pane herdr won't prompt.
        match herdr.agent_prompt(&AgentPrompt { target: pane.clone(), text: text.to_string(), wait: None }).await {
            Ok(_) => {}
            Err(e) if e.code() == Some("agent_blocked") => {
                return Err(format!("the session for @{handle} #{thread} is asking a question (blocked)"))
            }
            Err(e) => {
                self.lost(&e).await;
                return Err(format!(
                    "herdr won't prompt the agent in @{handle} #{thread}'s pane ({}); nothing was typed",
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
        info!(
            "prompt for @{handle} #{thread} ({} characters) into pane {pane}: {}",
            text.chars().count(),
            state.as_str()
        );
        Ok(json!({"ok": true, "state": state.as_str()}))
    }

    // ------------------------------------------------------------ for terminals and questions (MB-259)

    /// The pane an open session of the node's runs in, if there is one.
    pub async fn pane_of(&self, handle: &str, thread: u64) -> Result<Option<String>, String> {
        let herdr = self.herdr(false).await?;
        let snap = match herdr.session_snapshot().await {
            Ok(s) => s,
            Err(e) => {
                self.lost(&e).await;
                return Err(herr(&e));
            }
        };
        Ok(self.find(&snap, handle, thread).map(|f| f.pane.pane_id))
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

    async fn stop(&self, handle: &str, thread: u64) -> Answer {
        let lock = self.lock_for(handle);
        let _guard = lock.lock().await;
        let key = (handle.to_string(), thread);
        let Ok(herdr) = self.herdr(false).await else {
            self.map.lock().unwrap().remove(&key);
            return Ok(json!({"ok": true}));
        };
        let snap = herdr.session_snapshot().await.map_err(|e| herr(&e))?;
        let Some(found) = self.find(&snap, handle, thread) else {
            self.map.lock().unwrap().remove(&key);
            return Ok(json!({"ok": true}));
        };
        let pane = found.pane.pane_id.clone();
        // Ctrl-C ends a turn, then Claude Code itself ("Press Ctrl-C again to exit"); the
        // conversation is saved as it goes, so it stays resumable
        let mut exited = false;
        for _ in 0..3 {
            if self.state_of(&herdr, &found.pane).await == State::Exited {
                exited = true;
                break;
            }
            let _ = herdr.pane_send_keys(&pane, &["ctrl+c"]).await;
            let until = Instant::now() + Duration::from_millis(700);
            while Instant::now() < until {
                tokio::time::sleep(Duration::from_millis(100)).await;
                if self.state_of(&herdr, &found.pane).await == State::Exited {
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
        self.map.lock().unwrap().remove(&key);
        info!("session @{handle} #{thread} stopped (pane {pane}{})", if exited { "" } else { "; closed with its tab" });
        Ok(json!({"ok": true}))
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
    fn handles_labels_and_names() {
        assert!(valid_handle("scene") && valid_handle("a") && valid_handle("ab_c-9"));
        assert!(!valid_handle("Scene") && !valid_handle("9a") && !valid_handle("") && !valid_handle("a b"));
        assert!(!valid_handle(&"a".repeat(33)) && valid_handle(&"a".repeat(32)));
        assert_eq!(tab_label("scene", 1229), "@scene · #1229");
        assert_eq!(parse_tab_label("@scene · #1229"), Some(("scene".to_string(), 1229)));
        assert_eq!(parse_tab_label("@Scene · #1"), None);
        assert_eq!(parse_tab_label("scene · #1"), None);
        assert_eq!(parse_tab_label("@scene · #x"), None);
        assert_eq!(agent_name("scene", 1229), "scene-1229");
        let long = agent_name(&"a".repeat(32), 123456);
        assert_eq!(long.len(), 32);
        assert!(valid_handle(&long) && long.ends_with("-123456"));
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
