//! Moving a Claude Code session into the node (MB-418; loupe, thread 8162): the node's half of `pointman
//! agents move <name>`. Pointman detects only the agents the node runs itself, each in a terminal of its own
//! (sessions.rs); a conversation from anywhere else comes in this way, its name and conversation kept.
//!
//! The CLI (cli/agents.rs) asks core which conversation the agent is (James and loupe, thread 8162 [8210],
//! [8211]), or is given one (`--session`), and hands the node the registry's settings for it on the socket
//! (`agent.move`), so it starts as core's later wakes start it; then it registers the agent with core, as the
//! person. The node, ending nothing until the new session can start:
//!
//! 1. **Finds it** from its id alone: closed (no Claude Code process has it open, by Claude Code's session
//!    registry), with a transcript Claude Code has saved, which gives the folder it was started in (a
//!    conversation resumes only there). One open in a terminal is refused: end it there first.
//! 2. **Checks it can start here,** as a wake's would ([`Waker::plan_move`]): its folder, `claude`, its
//!    board token and MCP config, and no session or run of the agent's in the node already.
//! 3. **Resumes it in the node** ([`Waker::start_moved`]): `claude --resume <id>` in a terminal of its own, as
//!    resident sessions start, so core reaches it, wakes it and opens its terminal. It's started only if
//!    nothing opened it meanwhile.
//!
//! An agent core knows no conversation of starts fresh (`fresh`) in the folder core registered.
//!
//! A session suspended (^Z), as rtx-render was in a Ghostty tab on nixos (James, #board-eng 7940 [9476]), can't
//! be mid-turn and has its conversation saved: the node ends it (SIGTERM, then SIGCONT so it takes it) and
//! moves it as a closed one.
//!
//! Each step is kept (`agent.move.status`) and logged; `agent.move.cancel` stops a move still waiting. The ops
//! come from the node's socket (this user's, 0600), or as an `agents.move` job a person asked core for from
//! another machine ([`Moves::perform`]; James, #board-eng 7940 [9479]): the node does the same steps and
//! registers the agent with core through that job.

use std::collections::HashMap;
use std::io::BufRead;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};
use tracing::{info, warn};

use crate::claude_logs::folder_name as project_dir_name;
use crate::jobparams;
use crate::jobs::Outcome;
use crate::proto::Command;
use crate::sessions::{self, Sessions};
use crate::socketwire::{self, Line};
use crate::types::pointman::node::v1::{
    SocketAgentMoveCancelAnswer, SocketAgentMoveCheckAnswer, SocketAgentMoveInNodeAnswer, SocketAgentMoveRequest,
    SocketAgentMoveStatusAnswer, SocketHandleRequest, SocketMoveStep,
};
use crate::types::pointman::v1::{agent, AgentsMoveParams, AgentsMoveResult, Conversation, MachineRef};
use crate::wakes::{MoveSpec, Waker};

/// The socket ops this module answers.
pub const OPS: [&str; 4] = ["agent.move.check", "agent.move", "agent.move.status", "agent.move.cancel"];

/// The job core sends for a move a person asked for from another machine.
pub const JOB_KIND: &str = "agents.move";

pub fn is_move_kind(kind: &str) -> bool {
    kind == JOB_KIND
}

/// How long a move out waits for the agent's session in the node to be idle: a long turn finishes first.
const IDLE_WAIT: Duration = Duration::from_secs(4 * 3600);
/// How long a suspended session has to end once it's told.
const EXIT_WAIT: Duration = Duration::from_secs(30);
/// How long a suspended session has, once told to end and go on, before being stopped again means its
/// terminal stopped it.
const STOPPED_AGAIN: Duration = Duration::from_secs(2);
/// Polls while waiting.
const POLL: Duration = Duration::from_secs(1);

fn now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

/// Core's records in a move's ask, those that check; each other one is left out, with a warning.
fn records(ask: &Ask) -> Vec<crate::mcp_records::Record> {
    match crate::mcp_records::parse(ask.mcp_records.as_ref()) {
        Ok((records, left_out)) => {
            for why in left_out {
                warn!("moving @{}: its {why}: left out", ask.handle);
            }
            records
        }
        Err(e) => {
            warn!("moving @{}: {e}: none of them", ask.handle);
            vec![]
        }
    }
}

/// An `agents.move` job's params as the socket's ask has them: its records written as today's JSON, as the CLI
/// sends them.
fn ask_of(p: &AgentsMoveParams) -> Ask {
    let text = |s: &Option<String>| s.clone().filter(|s| !s.is_empty());
    let mcp = p.mcp.and_then(|m| m.as_known()).map(|m| match m {
        agent::Tools::TOOLS_ALL => "all".to_string(),
        _ => "board".to_string(),
    });
    Ask {
        handle: p.agent.name.clone(),
        session_id: text(&p.session_id),
        model: text(&p.model),
        mcp,
        mcp_servers: p.mcp_servers.clone(),
        mcp_records: Some(Value::Array(p.mcp_records.iter().map(jobparams::value).collect())),
        permissions: p.permissions.clone(),
        fresh: false,
        folder: text(&p.folder),
    }
}

/// A move as the CLI asks for it: the agent, its conversation, and the registry's settings for it.
#[derive(Debug, Default, Clone)]
pub struct Ask {
    pub handle: String,
    /// The conversation to move.
    pub session_id: Option<String>,
    pub model: Option<String>,
    pub mcp: Option<String>,
    pub mcp_servers: Vec<String>,
    /// The workspace's MCP servers for it on this machine, as core's registry gives them (mcp_records.rs).
    pub mcp_records: Option<Value>,
    pub permissions: Vec<String>,
    /// A conversation that's never been (core knows none of the agent's): `session_id` is its new id, started
    /// in `folder`.
    pub fresh: bool,
    pub folder: Option<String>,
}

impl Ask {
    /// The socket's line: a left-out text, or an empty one, is none; a `null` list is empty (an agent that isn't
    /// registered has no settings to give: James, thread 1018 [9775]).
    fn from_socket(req: SocketAgentMoveRequest) -> Ask {
        let text = |t: Option<String>| t.filter(|t| !t.is_empty());
        Ask {
            handle: req.agent.name.clone(),
            session_id: req.session_id,
            model: req.model,
            mcp: req.mcp,
            mcp_servers: req.mcp_servers,
            mcp_records: req.mcp_records.as_option().map(socketwire::list_json),
            permissions: req.permissions,
            fresh: req.fresh.unwrap_or(false),
            folder: text(req.folder),
        }
    }
}

/// A conversation's transcript, `<claude dir>/projects/<project>/<id>.jsonl`: under `folder`'s name first,
/// else whichever project has it. None: Claude Code hasn't saved it (no turn has finished).
pub fn transcript(claude_dir: &Path, folder: Option<&str>, session_id: &str) -> Option<PathBuf> {
    let projects = claude_dir.join("projects");
    let file = format!("{session_id}.jsonl");
    if let Some(f) = folder {
        let p = projects.join(project_dir_name(f)).join(&file);
        if p.is_file() {
            return Some(p);
        }
    }
    std::fs::read_dir(&projects).ok()?.flatten().map(|e| e.path().join(&file)).find(|p| p.is_file())
}

/// The folder a conversation resumes in: Claude Code keeps it under its project's name, so the first `cwd` in
/// the transcript that's the name.
pub fn resume_folder(transcript: &Path) -> Result<String, String> {
    let project = transcript.parent().and_then(Path::file_name).map(|n| n.to_string_lossy().into_owned());
    let project = project.unwrap_or_default();
    let f = std::fs::File::open(transcript).map_err(|e| format!("reading its transcript: {e}"))?;
    for line in std::io::BufReader::new(f).lines().take(2000).map_while(Result::ok) {
        if !line.contains("\"cwd\"") {
            continue;
        }
        if let Some(cwd) = serde_json::from_str::<Value>(&line).ok().and_then(|v| v["cwd"].as_str().map(str::to_string))
        {
            if project_dir_name(&cwd) == project {
                return Ok(cwd);
            }
        }
    }
    Err(format!("can't tell which folder its conversation resumes in (Claude Code keeps it under {project})"))
}

/// Claude Code's own folder: `$CLAUDE_CONFIG_DIR`, else `~/.claude`.
pub fn claude_dir() -> PathBuf {
    std::env::var_os("CLAUDE_CONFIG_DIR").map(PathBuf::from).unwrap_or_else(|| crate::config::home().join(".claude"))
}

/// The process that has a conversation open, if one does: Claude Code's session registry
/// (`<claude dir>/sessions/<pid>.json`, `sessionId`), for a process that's still there.
pub fn running(claude_dir: &Path, session_id: &str) -> Option<i64> {
    std::fs::read_dir(claude_dir.join("sessions")).ok()?.flatten().find_map(|e| {
        let name = e.file_name().to_string_lossy().into_owned();
        let pid: i64 = name.strip_suffix(".json")?.parse().ok()?;
        let v: Value = serde_json::from_slice(&std::fs::read(e.path()).ok()?).ok()?;
        (v["sessionId"].as_str() == Some(session_id) && alive(pid)).then_some(pid)
    })
}

/// Whether a process is suspended (stopped by job control: `ps`'s state `T`).
fn suspended(pid: i64) -> bool {
    std::process::Command::new("ps")
        .args(["-o", "stat=", "-p", &pid.to_string()])
        .output()
        .ok()
        .is_some_and(|o| String::from_utf8_lossy(&o.stdout).trim_start().starts_with('T'))
}

/// Ends a stopped process: SIGTERM, then SIGCONT so it takes it; true once it's gone or `open` says it no
/// longer has its conversation, within EXIT_WAIT. Suspended with ^Z, it's a background job of its shell once
/// it goes on, so the terminal stops it again (SIGTTOU) as its SIGTERM handler puts the screen back: stopped
/// again, it gets SIGKILL. Stopped, it was doing nothing, and its transcript is written as it goes.
#[cfg(unix)]
async fn end_stopped(pid: i64, open: impl Fn() -> bool, said: impl Fn(String)) -> bool {
    let Ok(p) = libc::pid_t::try_from(pid) else { return false };
    // SAFETY: plain signals to one process of this user's, which it handles as any other
    unsafe {
        libc::kill(p, libc::SIGTERM);
        libc::kill(p, libc::SIGCONT);
    }
    let (sent, until) = (Instant::now(), Instant::now() + EXIT_WAIT);
    let mut killed = false;
    while Instant::now() < until {
        tokio::time::sleep(Duration::from_millis(250)).await;
        if !alive(pid) || !crate::runs::off_runtime(&open) {
            return true;
        }
        if !killed && sent.elapsed() >= STOPPED_AGAIN && crate::runs::off_runtime(move || suspended(pid)) {
            said(format!("stopped again as it ended (pid {pid}): killing it"));
            // SAFETY: as above; a stopped process takes no other
            unsafe { libc::kill(p, libc::SIGKILL) };
            killed = true;
        }
    }
    false
}

/// Windows: a stopped process (^Z) is a Unix thing, and asking one to stop isn't there yet (MB-358).
#[cfg(windows)]
async fn end_stopped(_pid: i64, _open: impl Fn() -> bool, said: impl Fn(String)) -> bool {
    said(crate::compat::not_yet("ending a stopped session").to_string());
    false
}

/// Whether a process is there (one of another user's still is).
#[cfg(unix)]
fn alive(pid: i64) -> bool {
    let Ok(pid) = libc::pid_t::try_from(pid) else { return false };
    // SAFETY: signal 0 only checks the process exists; nothing is sent
    pid > 0
        && (unsafe { libc::kill(pid, 0) } == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM))
}

#[cfg(windows)]
fn alive(pid: i64) -> bool {
    u32::try_from(pid).is_ok_and(crate::compat::alive)
}

/// A rule across the screen, as Claude Code draws above and below its prompt box: the one above carries the
/// session's name when it has one (`──── board @scene ─`).
fn is_rule(line: &str) -> bool {
    let l = line.trim();
    l.starts_with('─') && l.ends_with('─') && l.chars().filter(|c| *c == '─').count() >= 10
}

/// What's typed in Claude Code's prompt box on a screen (between the last two rules; `❯ ` and its
/// continuation lines), trimmed: "" when it's empty. None when the screen shows no prompt box.
pub fn prompt_box(screen: &str) -> Option<String> {
    let lines: Vec<&str> = screen.lines().collect();
    let rules: Vec<usize> = (0..lines.len()).filter(|&i| is_rule(lines[i])).collect();
    let [.., top, bottom] = rules.as_slice() else { return None };
    let inside = &lines[top + 1..*bottom];
    let first = inside.first()?.trim_start();
    let first = first.strip_prefix('❯').or_else(|| first.strip_prefix('>'))?;
    let mut typed = vec![first.trim()];
    typed.extend(inside[1..].iter().map(|l| l.trim()));
    Some(typed.join("\n").trim().to_string())
}

/// A screen read with its colours (as ANSI), as plain text without what's drawn faint or grey: the
/// next prompt Claude Code suggests in an idle box is drawn that way and isn't typed, so [`prompt_box`] read
/// it as text and an idle session's restart waited for good (James, thread 9927 [10528]). Typed text is in
/// the terminal's own colour.
pub fn without_ghosts(ansi: &str) -> String {
    let mut out = String::with_capacity(ansi.len());
    let (mut faint, mut grey) = (false, false);
    let mut chars = ansi.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            // the box itself (its rules, its ❯) is kept whatever its colour: Claude Code may draw it grey too
            if !(faint || grey) || matches!(c, '\n' | '─' | '❯') {
                out.push(c);
            }
            continue;
        }
        match chars.next() {
            Some('[') => {
                let mut params = String::new();
                let mut fin = None;
                for p in chars.by_ref() {
                    if ('\u{40}'..='\u{7e}').contains(&p) {
                        fin = Some(p);
                        break;
                    }
                    params.push(p);
                }
                if fin == Some('m') {
                    sgr(&params, &mut faint, &mut grey);
                }
            }
            // OSC (a title, a link): up to BEL or ESC \
            Some(']') => {
                while let Some(p) = chars.next() {
                    if p == '\u{7}' || (p == '\u{1b}' && chars.next_if_eq(&'\\').is_some()) {
                        break;
                    }
                }
            }
            _ => {}
        }
    }
    out
}

/// One SGR's change to whether what follows is faint or grey.
fn sgr(params: &str, faint: &mut bool, grey: &mut bool) {
    let n: Vec<u32> = params.split([';', ':']).map(|x| x.parse().unwrap_or(0)).collect();
    let mut i = 0;
    while i < n.len() {
        match n[i] {
            0 => (*faint, *grey) = (false, false),
            2 => *faint = true,
            22 => *faint = false,
            30..=37 | 39 | 91..=97 => *grey = false,
            90 => *grey = true,
            38 if n.get(i + 1) == Some(&5) => {
                let c = n.get(i + 2).copied().unwrap_or(0);
                *grey = c == 8 || (232..=250).contains(&c);
                i += 2;
            }
            38 if n.get(i + 1) == Some(&2) => {
                let rgb = [n.get(i + 2), n.get(i + 3), n.get(i + 4)].map(|v| v.copied().unwrap_or(0));
                let (lo, hi) = (rgb.iter().min().copied().unwrap_or(0), rgb.iter().max().copied().unwrap_or(0));
                *grey = hi - lo <= 16 && (64..=192).contains(&rgb[0]);
                i += 4;
            }
            // a background's colour changes nothing here
            48 if n.get(i + 1) == Some(&5) => i += 2,
            48 if n.get(i + 1) == Some(&2) => i += 4,
            _ => {}
        }
        i += 1;
    }
}

/// A step of a move, as `agent.move.status` says it.
#[derive(Debug, Clone, PartialEq)]
struct Step {
    at: f64,
    text: String,
}

/// A move: waiting (for the agent's session in the node to be idle, as a move out does), moving (ended there,
/// starting here), done, failed or cancelled; and its steps.
struct Move {
    state: &'static str,
    steps: Vec<Step>,
    cancel: Arc<AtomicBool>,
    error: Option<String>,
    new_pane: Option<String>,
}

impl Move {
    fn new(cancel: Arc<AtomicBool>) -> Move {
        Move { state: "waiting", steps: Vec::new(), cancel, error: None, new_pane: None }
    }

    fn view(&self, handle: &str) -> SocketAgentMoveStatusAnswer {
        SocketAgentMoveStatusAnswer {
            ok: true,
            agent: crate::members::member(handle).into(),
            state: self.state.into(),
            new_pane: self.new_pane.clone(),
            why: self.error.clone(),
            steps: self.steps.iter().map(|s| SocketMoveStep { at: s.at, text: s.text.clone(), ..Default::default() }).collect(),
            ..Default::default()
        }
    }
}

/// A move's status as the socket says it: `new_pane` and `why` are null until there is one, and left out
/// when there's no move.
fn status_line(v: &SocketAgentMoveStatusAnswer) -> Line {
    let nulls: &[&str] = if v.state == "none" { &[] } else { &["new_pane", "why"] };
    socketwire::answer(v, nulls)
}

/// What `agent.move.check` found.
pub enum Checked {
    /// Its session is open in the node already.
    InNode(SocketAgentMoveInNodeAnswer),
    Plan(SocketAgentMoveCheckAnswer),
}

impl Checked {
    fn line(&self) -> Line {
        match self {
            Checked::InNode(a) => socketwire::answer(a, &[]),
            Checked::Plan(a) => socketwire::answer(a, &["pid"]),
        }
    }

    /// As the socket says it, for a job's result.
    fn value(&self) -> Value {
        self.line().to_value()
    }
}

/// The conversation a move found, and its folder.
struct Found {
    session_id: String,
    folder: String,
    fresh: bool,
    /// A process that has it open, suspended: the node ends it, then moves it as a closed one.
    suspended: Option<i64>,
}

impl Found {
    fn closed(session_id: String, folder: String) -> Found {
        Found { session_id, folder, fresh: false, suspended: None }
    }
}

/// What [`Moves`] works with.
pub struct MovesOptions {
    pub waker: Arc<Waker>,
    pub sessions: Arc<Sessions>,
    pub stream: Arc<crate::stream::Stream>,
    pub offers: Arc<crate::moveoffer::Offers>,
    pub terminals: Arc<crate::terminals::Terminals>,
    pub vault: Arc<crate::secrets::Vault>,
    pub agents_dir: PathBuf,
    pub machine: String,
    pub claude_dir: PathBuf,
}

pub struct Moves {
    waker: Arc<Waker>,
    sessions: Arc<Sessions>,
    /// Core: an `agents.move` job's progress, and the agent's registration through it.
    stream: Arc<crate::stream::Stream>,
    /// A conversation carried to another machine's node, sealed to its key: offered here over iroh, or
    /// fetched from there (moveoffer.rs).
    offers: Arc<crate::moveoffer::Offers>,
    /// The node's iroh endpoint is the terminals' (irohpaths.rs).
    terminals: Arc<crate::terminals::Terminals>,
    /// This machine's key, which opens a conversation sealed to it.
    vault: Arc<crate::secrets::Vault>,
    /// Agents' token files (the waker's `agents_dir`).
    agents_dir: PathBuf,
    machine: String,
    /// Claude Code's own folder (`~/.claude`), where its conversations are.
    claude_dir: PathBuf,
    moves: Mutex<HashMap<String, Move>>,
}

type Answer<T> = Result<T, String>;

impl Moves {
    pub fn new(opts: MovesOptions) -> Arc<Moves> {
        let MovesOptions { waker, sessions, stream, offers, terminals, vault, agents_dir, machine, claude_dir } = opts;
        Arc::new(Moves {
            waker,
            sessions,
            stream,
            offers,
            terminals,
            vault,
            agents_dir,
            machine,
            claude_dir,
            moves: Mutex::default(),
        })
    }

    /// One socket line whose op is one of [`OPS`]: its answer, in the socket's shape.
    pub async fn answer(self: &Arc<Self>, op: &str, line: &str) -> Answer<Line> {
        let bad = |e: String| format!("not a move: {e}");
        let (handle, ask) = match op {
            "agent.move.check" | "agent.move" => {
                let req = socketwire::read::<SocketAgentMoveRequest>(line).map_err(bad)?;
                let ask = Ask::from_socket(req);
                (ask.handle.clone(), Some(ask))
            }
            _ => (socketwire::read::<SocketHandleRequest>(line).map_err(bad)?.agent.name.clone(), None),
        };
        if !sessions::valid_handle(&handle) {
            return Err("handle: the agent's name on the board, lowercase letters, digits, '-' and '_'".into());
        }
        // the answer names the agent with both halves: its id asked for first when the node hasn't it (TYPES-20)
        crate::members::settle(&[handle.as_str()]).await;
        match (op, ask) {
            ("agent.move.check", Some(ask)) => Ok(self.check(&ask).await?.line()),
            ("agent.move", Some(ask)) => Ok(status_line(&self.start(ask).await?)),
            ("agent.move.status", _) => Ok(status_line(&self.status(&handle))),
            _ => Ok(socketwire::answer(&self.cancel(&handle), &[])),
        }
    }

    /// A move's state and steps, and this node's machine (the CLI's way to tell where it is).
    fn status(&self, handle: &str) -> SocketAgentMoveStatusAnswer {
        let mut v = match self.moves.lock().unwrap().get(handle) {
            Some(m) => m.view(handle),
            None => SocketAgentMoveStatusAnswer {
                ok: true,
                agent: crate::members::member(handle).into(),
                state: "none".into(),
                ..Default::default()
            },
        };
        v.machine = crate::members::machine().into();
        v
    }

    fn cancel(&self, handle: &str) -> SocketAgentMoveCancelAnswer {
        let moves = self.moves.lock().unwrap();
        let (cancelled, state) = match moves.get(handle) {
            Some(m) if m.state == "waiting" => {
                m.cancel.store(true, Ordering::SeqCst);
                (true, m.state)
            }
            Some(m) => (false, m.state),
            None => (false, "none"),
        };
        SocketAgentMoveCancelAnswer { ok: true, cancelled, state: state.into(), ..Default::default() }
    }

    fn step(&self, handle: &str, text: String) {
        info!("move @{handle}: {text}");
        if let Some(m) = self.moves.lock().unwrap().get_mut(handle) {
            m.steps.push(Step { at: now(), text });
        }
    }

    fn end(&self, handle: &str, state: &'static str, error: Option<String>) {
        if let Some(m) = self.moves.lock().unwrap().get_mut(handle) {
            m.state = state;
            m.error = error;
        }
    }

    /// The conversation to move, by its id: closed, or suspended in a terminal; else (`fresh`) a new one in core's
    /// folder for it. One open in a terminal is refused.
    async fn find(&self, ask: &Ask) -> Result<Found, String> {
        let id = ask
            .session_id
            .clone()
            .filter(|s| crate::wakes::valid_uuid(s))
            .ok_or("session_id: the agent's conversation (a UUID)")?;
        if ask.fresh {
            let folder = ask.folder.clone().filter(|f| !f.is_empty()).ok_or("folder: where it starts")?;
            return Ok(Found { session_id: id, folder, fresh: true, suspended: None });
        }
        let dir = self.claude_dir.clone();
        let open = crate::runs::off_runtime(|| running(&dir, &id));
        let mut stopped = None;
        if let Some(pid) = open {
            // suspended (^Z): not mid-turn, its conversation saved, so the node may end it
            if !crate::runs::off_runtime(|| suspended(pid)) {
                return Err(format!("it's open in a terminal (pid {pid}): end it there, then move it again"));
            }
            stopped = Some(pid);
        }
        let folder = crate::runs::off_runtime(|| {
            let t = transcript(&dir, None, &id)
                .ok_or_else(|| format!("Claude Code has no conversation {id} on this machine"))?;
            resume_folder(&t)
        })?;
        Ok(Found { suspended: stopped, ..Found::closed(id, folder) })
    }

    fn spec(ask: &Ask, found: &Found) -> MoveSpec {
        MoveSpec {
            handle: ask.handle.clone(),
            folder: found.folder.clone(),
            session_id: found.session_id.clone(),
            model: ask.model.clone().filter(|m| !m.is_empty()),
            mcp: ask.mcp.clone().unwrap_or_default(),
            mcp_servers: ask.mcp_servers.clone(),
            mcp_records: records(ask),
            permissions: ask.permissions.clone(),
            fresh: found.fresh,
            token_later: false,
        }
    }

    /// The pane of the agent's session in the node, if it has one open there.
    async fn in_node(&self, handle: &str) -> Option<String> {
        let status = self.sessions.session_status(handle).ok()?;
        Some(status.state.as_str()).filter(|s| !matches!(*s, "missing" | "exited"))?;
        Some(status.pane.unwrap_or_default())
    }

    /// Whether it would move, changing nothing: what's there, and that it can start here. `state` is `in_node`
    /// when the agent's session is open in the node already: nothing to move.
    async fn check(&self, ask: &Ask) -> Answer<Checked> {
        if let Some(pane) = self.in_node(&ask.handle).await {
            return Ok(Checked::InNode(SocketAgentMoveInNodeAnswer {
                ok: true,
                machine: crate::members::machine().into(),
                state: "in_node".into(),
                pane,
                ..Default::default()
            }));
        }
        let found = self.find(ask).await?;
        let plan = self.waker.plan_move(&Self::spec(ask, &found)).await?;
        let state = match found.suspended {
            _ if found.fresh => "new",
            Some(_) => "suspended",
            None => "closed",
        };
        Ok(Checked::Plan(SocketAgentMoveCheckAnswer {
            ok: true,
            machine: crate::members::machine().into(),
            session_id: found.session_id,
            folder: plan.folder.to_string_lossy().into_owned(),
            state: state.into(),
            pid: found.suspended.map(|p| p as i32),
            servers: plan.servers,
            left_out: plan.left_out,
            ..Default::default()
        }))
    }

    /// Checks, then moves it in the background: the answer is its first steps.
    async fn start(self: &Arc<Self>, ask: Ask) -> Answer<SocketAgentMoveStatusAnswer> {
        {
            let moves = self.moves.lock().unwrap();
            if let Some(m) = moves.get(&ask.handle).filter(|m| matches!(m.state, "waiting" | "moving")) {
                return Err(format!(
                    "@{} is being moved already ({}): agent.move.status says how far",
                    ask.handle, m.state
                ));
            }
        }
        let found = self.find(&ask).await?;
        self.start_with(ask, found).await
    }

    /// [`Moves::start`] for what's been found.
    async fn start_with(self: &Arc<Self>, ask: Ask, found: Found) -> Answer<SocketAgentMoveStatusAnswer> {
        let spec = Self::spec(&ask, &found);
        let plan = self.waker.plan_move(&spec).await?;
        let handle = ask.handle.clone();
        self.moves.lock().unwrap().insert(handle.clone(), Move::new(Arc::new(AtomicBool::new(false))));
        let found_it = if found.fresh {
            format!("no conversation of its own yet: a new one, {}, in {}", found.session_id, found.folder)
        } else if let Some(pid) = found.suspended {
            format!("found session {}, suspended (pid {pid}), in {}", found.session_id, found.folder)
        } else {
            format!("found conversation {}, open nowhere, in {}", found.session_id, found.folder)
        };
        self.step(&handle, found_it);
        let without = if plan.left_out.is_empty() {
            String::new()
        } else {
            format!(" (not {}: core hasn't granted it those)", plan.left_out.join(", "))
        };
        self.step(&handle, format!("it can start in the node with {}{without}", plan.servers.join(", ")));
        let me = self.clone();
        // core's wakes and prompts for it wait until it's moved (its session elsewhere is open until then)
        self.waker.hold(&handle);
        if let Some(pid) = found.suspended {
            // ended before anyone registers it here, so a move that can't end it changes nothing
            if let Err(why) = self.end_suspended(&handle, pid, &spec.session_id).await {
                self.waker.release(&handle, false).await;
                self.step(&handle, why.clone());
                self.end(&handle, "failed", Some(why.clone()));
                return Err(why);
            }
        }
        let first = self.status(&handle);
        tokio::spawn(async move {
            let out = me.clone().run_closed(&ask, spec).await;
            me.waker.release(&ask.handle, out.is_ok()).await;
            match out {
                Ok(()) => me.end(&ask.handle, "done", None),
                Err((state, why)) => {
                    warn!("move @{}: {state}: {why}", ask.handle);
                    me.step(&ask.handle, why.clone());
                    me.end(&ask.handle, state, Some(why));
                }
            }
        });
        Ok(first)
    }

    /// Ends a suspended session (`end_stopped`), and waits for it to go.
    async fn end_suspended(&self, handle: &str, pid: i64, session_id: &str) -> Result<(), String> {
        if !crate::runs::off_runtime(|| suspended(pid)) {
            return Err(format!("it runs again (pid {pid}): end it there, then move it again"));
        }
        if let Some(m) = self.moves.lock().unwrap().get_mut(handle) {
            m.state = "moving"; // no cancelling from here
        }
        self.step(handle, format!("ending it where it's suspended (pid {pid})"));
        let (dir, id) = (self.claude_dir.clone(), session_id.to_string());
        let open = move || running(&dir, &id).is_some();
        if end_stopped(pid, open, |said| self.step(handle, said)).await {
            self.step(handle, format!("ended (pid {pid})"));
            return Ok(());
        }
        Err(format!(
            "it was told to end but still runs (pid {pid}): nothing was moved (end it there, then move it again)"
        ))
    }

    /// A closed conversation's move once it's checked: started here, if nothing opened it meanwhile.
    async fn run_closed(self: Arc<Self>, ask: &Ask, spec: MoveSpec) -> Result<(), (&'static str, String)> {
        let handle = ask.handle.as_str();
        let dir = self.claude_dir.clone();
        let id = spec.session_id.clone();
        if let Some(pid) = crate::runs::off_runtime(|| running(&dir, &id)) {
            return Err(("failed", format!("conversation {id} was opened meanwhile (pid {pid}): nothing was moved")));
        }
        if let Some(m) = self.moves.lock().unwrap().get_mut(handle) {
            m.state = "moving";
        }
        self.step(handle, "starting it in the node".into());
        if spec.fresh {
            info!("move @{handle}: starting afresh, as core knows no conversation of it");
        }
        let (new_pane, state) =
            self.waker.start_moved(&spec).await.map_err(|e| ("failed", format!("it didn't start in the node: {e}")))?;
        if let Some(m) = self.moves.lock().unwrap().get_mut(handle) {
            m.new_pane = Some(new_pane.clone());
        }
        self.step(handle, format!("@{handle} lives in the node now: in {new_pane} ({state}), where core wakes it"));
        Ok(())
    }

    // ------------------------------------------------------------ a move asked for from another machine

    /// An `agents.move` job: a person asked core, from any machine, to move an agent (James, #board-eng 7940
    /// [9479], [9504]). Its params are core's conversation and folder for the agent (null when it knows none)
    /// and the agent's registry settings: `{handle, session_id, folder, dry_run, model, mcp, mcp_servers,
    /// permissions}`, and for a move between nodes either `to` and `to_key` (this node is where it is: it ends
    /// it here and hands over its conversation sealed to `to`'s key, [`Moves::move_out`]) or `conversation`,
    /// `from_folder` and `from_home` (this node is where it goes, [`Moves::move_in`]). Otherwise it does what
    /// the socket's `agent.move` does. Where it found it is the job's message; it registers it through the job
    /// as the person who asked, and follows the move to its end. Its result: `{state, machine, pid, lives}` (a
    /// move out's: `{sealed, size, offer, folder, home, session_id}`).
    pub async fn perform(self: &Arc<Self>, cmd: &Command) -> Outcome {
        let p: AgentsMoveParams = match jobparams::params(&cmd.params) {
            Ok(p) => p,
            Err(e) => return failed(format!("{JOB_KIND}'s params: {e}")),
        };
        let text = |s: &Option<String>| s.clone().filter(|s| !s.is_empty());
        let machine = |m: Option<&MachineRef>| m.map(|m| m.name.clone()).filter(|m| !m.is_empty());
        let handle = p.agent.name.clone();
        if !sessions::valid_handle(&handle) {
            return failed("handle: the agent's name on the board".into());
        }
        let dry = p.dry_run.unwrap_or(false);
        if let Some(to) = machine(p.to.as_option()).filter(|t| *t != self.machine) {
            let ask = Ask { folder: None, ..ask_of(&p) };
            return self.move_out(cmd, ask, &to, text(&p.to_key), dry).await;
        }
        let ask = ask_of(&p);
        let fresh = ask.session_id.is_none();
        let incoming = p.conversation.as_option();
        if fresh && ask.folder.is_none() && incoming.is_none() {
            return failed(format!("@{handle} not moved: core knows no conversation or folder of it"));
        }
        let ask = Ask {
            session_id: ask.session_id.or_else(|| Some(crate::cli::setup::uuid4())),
            fresh: fresh && incoming.is_none(),
            ..ask
        };
        // the second job of a move between nodes, as a dry run: core sends no conversation; whether it could
        // start here, in its folder here
        if let (Some(from), None) = (machine(p.from_machine.as_option()).filter(|f| *f != self.machine), incoming) {
            if !dry {
                return failed(format!("@{handle} not moved: core sent no conversation from {from}"));
            }
            let home = crate::config::home().to_string_lossy().into_owned();
            let folder = ask.folder.clone().unwrap_or_else(|| {
                here_folder(&text(&p.from_folder).unwrap_or_default(), &text(&p.from_home).unwrap_or_default(), &home)
            });
            let found = Found::closed(ask.session_id.clone().unwrap_or_default(), folder);
            // a token of its own comes with the move itself, never with a dry run
            let spec = MoveSpec { token_later: true, ..Self::spec(&ask, &found) };
            return match self.waker.plan_move(&spec).await {
                Ok(_) => {
                    let r = AgentsMoveResult { machine: self.machine_id().into(), ..Default::default() };
                    done("Dry run: nothing changed.".into(), &r)
                }
                Err(e) => failed(format!("@{handle} can't move to {}: {e}", self.machine)),
            };
        }
        if let Some(conversation) = incoming {
            let from = (text(&p.from_folder).unwrap_or_default(), text(&p.from_home).unwrap_or_default());
            return match self.move_in(cmd, &ask, conversation, from).await {
                Ok((found, checked, fetched)) => self.finish(cmd, ask, found, checked, None, fetched).await,
                Err(e) => failed(format!("@{handle} not moved: {e}")),
            };
        }
        let checked = match self.check(&ask).await {
            Ok(c) => c.value(),
            Err(e) => return failed(format!("@{handle} not moved: {e}")),
        };
        if checked["state"] == "in_node" {
            let result = AgentsMoveResult {
                state: Some("in_node".into()),
                machine: self.machine_id().into(),
                lives: Some(true),
                ..Default::default()
            };
            return done(format!("@{handle} already lives in the node on {}.", self.machine), &result);
        }
        let said = where_line(&handle, &self.machine, &checked);
        if dry {
            return done(format!("{said}\nDry run: nothing changed."), &self.result(&checked));
        }
        let found = match self.find(&ask).await {
            Ok(f) => f,
            Err(e) => return failed(format!("@{handle} not moved: {e}")),
        };
        self.finish(cmd, ask, found, checked, Some(said), None).await
    }

    /// This machine, as a move's result names it.
    fn machine_id(&self) -> MachineRef {
        MachineRef { name: self.machine.clone(), ..Default::default() }
    }

    fn result(&self, checked: &Value) -> AgentsMoveResult {
        AgentsMoveResult {
            state: checked["state"].as_str().map(str::to_string),
            machine: self.machine_id().into(),
            lives: Some(false),
            pid: checked["pid"].as_i64(),
            ..Default::default()
        }
    }

    /// A job's move once it's found: said (where it is, at once, as the move may wait long for it to be idle),
    /// started (core wakes it nowhere while its job runs), followed to its end, and registered as the person who
    /// asked only once it has started here: a move that fails leaves core's record where it was (thread 7940
    /// [9757]: a start that failed on nixos still registered nodemove there). `fetched`: a token file
    /// this job wrote, removed if the move fails, as core revokes that token then.
    async fn finish(
        self: &Arc<Self>,
        cmd: &Command,
        ask: Ask,
        found: Found,
        checked: Value,
        said: Option<String>,
        fetched: Option<PathBuf>,
    ) -> Outcome {
        let handle = ask.handle.clone();
        let not = |why: String| {
            if let Some(f) = &fetched {
                let _ = std::fs::remove_file(f);
            }
            failed(format!("@{handle} not moved: {why}"))
        };
        let mut result = self.result(&checked);
        if let Some(said) = &said {
            let path = format!("/v1/node/requests/{}", cmd.id);
            crate::jobs::patch(
                &self.stream,
                &path,
                &json!({"status": "running", "message": said}),
                "a move's progress",
            )
            .await;
        }
        if let Err(e) = self.start_with(ask, found).await {
            return not(e.to_string());
        }
        let mut guard = CancelOnDrop { moves: self.clone(), handle: handle.clone(), armed: true };
        loop {
            tokio::time::sleep(POLL).await;
            let st = self.status(&handle);
            match st.state.as_str() {
                "done" => {
                    guard.armed = false;
                    result.lives = Some(true);
                    result.new_pane = st.new_pane.clone();
                    break;
                }
                "failed" | "cancelled" => {
                    guard.armed = false;
                    return not(st.why.clone().unwrap_or_else(|| "it stopped".into()));
                }
                _ => {}
            }
        }
        // it runs here now: registered as the person who asked, through this job
        if let Err(e) = self.register(cmd.id, &handle, &checked).await {
            return failed(format!(
                "@{handle} runs in the node on {} now, but registering it with core failed ({e}): core still \
                 wakes it where it was until it's registered (`pointman agents move {handle}` here again)",
                self.machine
            ));
        }
        done(format!("@{handle} lives in the node on {} now.", self.machine), &result)
    }

    /// A move to another machine's node, from here: once it's idle it's ended here (put away, if it's in this
    /// node), and its conversation's file is offered on this node's iroh endpoint, compressed and sealed to
    /// that machine's key, for that node to fetch (job 2, moveoffer.rs). Its session here isn't started again;
    /// registration is the other node's.
    async fn move_out(
        self: &Arc<Self>,
        cmd: &Command,
        ask: Ask,
        to: &str,
        to_key: Option<String>,
        dry: bool,
    ) -> Outcome {
        let handle = ask.handle.as_str();
        let not = |e: String| failed(format!("@{handle} not moved: {e}"));
        let Some(id) = ask.session_id.clone() else {
            return not("core knows no conversation of it to carry".into());
        };
        let Some(to_key) = to_key else { return not(format!("core gave no key of {to}'s to seal it to")) };
        // the other node fetches it over iroh, so it's up before anything's ended
        let Some(endpoint) = self.terminals.iroh_endpoint().await else {
            return not(format!(
                "iroh is off on {} (agent.toml's [terminals] iroh), and its conversation goes to {to} over it",
                self.machine
            ));
        };
        let here = self.in_node(handle).await.is_some();
        let found = if here {
            None
        } else {
            match self.find(&ask).await {
                Ok(f) => Some(f),
                Err(e) => return not(e),
            }
        };
        let said = match &found {
            None => format!("@{handle} is in the node on {}.", self.machine),
            Some(f) => {
                let state = if f.suspended.is_some() { "suspended" } else { "closed" };
                where_line(handle, &self.machine, &json!({"state": state}))
            }
        };
        if dry {
            // where it is, for core to tell the node it'd go to: that one's dry run checks it could start there
            let folder = match &found {
                Some(f) => Ok(f.folder.clone()),
                None => {
                    let (dir, sid) = (self.claude_dir.clone(), id.clone());
                    crate::runs::off_runtime(move || {
                        let t = transcript(&dir, None, &sid).ok_or("its conversation's file isn't here")?;
                        resume_folder(&t)
                    })
                }
            };
            let folder = match folder {
                Ok(f) => f,
                Err(e) => return not(e),
            };
            let result = AgentsMoveResult {
                machine: self.machine_id().into(),
                folder: Some(folder),
                home: Some(crate::config::home().to_string_lossy().into_owned()),
                session_id: Some(id),
                ..Default::default()
            };
            return done(format!("{said}\nDry run: nothing changed."), &result);
        }
        let path = format!("/v1/node/requests/{}", cmd.id);
        crate::jobs::patch(&self.stream, &path, &json!({"status": "running", "message": said}), "a move's progress")
            .await;
        // ended here, holding this node's wakes for it meanwhile (core wakes it nowhere while it moves)
        let cancel = Arc::new(AtomicBool::new(false));
        self.moves.lock().unwrap().insert(handle.to_string(), Move::new(cancel.clone()));
        let mut guard = CancelOnDrop { moves: self.clone(), handle: handle.to_string(), armed: true };
        self.waker.hold(handle);
        let ended = self.end_here(&ask, found, cancel).await;
        guard.armed = false;
        self.waker.release(handle, false).await;
        let folder = match ended {
            Ok(folder) => folder,
            Err(e) => {
                self.end(handle, "failed", Some(e.clone()));
                return not(e);
            }
        };
        // its conversation, compressed and sealed to the machine it goes to, offered here for that one to fetch
        let (dir, sid, h, key) = (self.claude_dir.clone(), id.clone(), handle.to_string(), to_key.clone());
        let (offers, there) = (self.offers.clone(), folder.clone());
        let sealed = crate::runs::off_runtime(move || -> Result<(String, usize), String> {
            let t = transcript(&dir, Some(&there), &sid).ok_or("its conversation's file isn't here any more")?;
            let bytes = std::fs::read(&t).map_err(|e| format!("reading its conversation: {e}"))?;
            let sealed = pointman_vault::seal_conversation(&bytes, &key, &h, &sid).map_err(|e| e.0)?;
            let sha = crate::moveoffer::sha256_hex(&sealed);
            write_private(&offers.file(&sha), &sealed)?;
            Ok((sha, sealed.len()))
        });
        let (sha, size) = match sealed {
            Ok(s) => s,
            Err(e) => {
                let back = self.resume_here(&ask, &folder).await;
                self.end(handle, "failed", Some(e.clone()));
                return not(format!("{e}; {back}"));
            }
        };
        self.offers.offer(&sha, self.offers.file(&sha), crate::moveoffer::KEPT);
        self.step(handle, format!("ended here, its conversation sealed for {to} and offered over iroh"));
        self.end(handle, "done", None);
        let result = AgentsMoveResult {
            sealed: Some(sha),
            size: Some(size as u64),
            offer: crate::moveoffer::offer(&endpoint).into(),
            folder: Some(folder),
            home: Some(crate::config::home().to_string_lossy().into_owned()),
            session_id: Some(id),
            machine: self.machine_id().into(),
            ..Default::default()
        };
        done(said, &result)
    }

    /// A move out that ended the agent's session here, then couldn't hand its conversation on: it's resumed in
    /// this node again, so a failed move leaves it running where it was (James, thread 7940 [9753]). Its
    /// registration never left this machine. What happened, as the end of the job's message.
    async fn resume_here(&self, ask: &Ask, folder: &str) -> String {
        let found = Found::closed(ask.session_id.clone().unwrap_or_default(), folder.to_string());
        match self.waker.start_moved(&Self::spec(ask, &found)).await {
            Ok((pane, _)) => format!("it's running here again, in its terminal {pane} in the node"),
            Err(e) => format!("and it didn't start here again ({e}): core resumes it here at its next post"),
        }
    }

    /// Ends the agent's session here for a move out: its folder. In this node, once it's idle, put away;
    /// suspended, ended; closed, nothing to end.
    async fn end_here(
        self: &Arc<Self>,
        ask: &Ask,
        found: Option<Found>,
        cancel: Arc<AtomicBool>,
    ) -> Result<String, String> {
        let handle = ask.handle.as_str();
        let Some(f) = found else {
            let until = Instant::now() + IDLE_WAIT;
            let mut ready = 0;
            while ready < 2 {
                if cancel.load(Ordering::SeqCst) {
                    return Err("cancelled while it waited: nothing was moved".into());
                }
                if Instant::now() >= until {
                    return Err("it wasn't idle within 4 hours: nothing was moved".into());
                }
                let state = self.sessions.session_status(handle).ok().map(|s| s.state);
                ready = if state.as_deref() == Some("idle") { ready + 1 } else { 0 };
                tokio::time::sleep(POLL).await;
            }
            self.waker.close(handle).await?;
            let (dir, id) = (self.claude_dir.clone(), ask.session_id.clone().unwrap_or_default());
            return crate::runs::off_runtime(move || {
                let t = transcript(&dir, None, &id).ok_or("its conversation's file isn't here")?;
                resume_folder(&t)
            });
        };
        if let Some(pid) = f.suspended {
            self.end_suspended(handle, pid, &f.session_id).await?;
        }
        Ok(f.folder)
    }

    /// A move into this node from another machine's: its conversation, opened with this machine's key, into
    /// Claude Code's folder for where it runs here (`folder`, else its folder there with that machine's home
    /// swapped for this one's); a token of its own when it has one (an agent that isn't a session's member).
    /// What was found, the check's answer for registering it, and the token file it wrote (if it did), which
    /// goes again if the move fails from here on.
    async fn move_in(
        &self,
        cmd: &Command,
        ask: &Ask,
        conversation: &Conversation,
        (from_folder, from_home): (String, String),
    ) -> Result<(Found, Value, Option<PathBuf>), String> {
        let handle = ask.handle.as_str();
        let id = ask.session_id.clone().unwrap_or_default();
        // fetched from that node over iroh (moveoffer.rs)
        let endpoint = self.terminals.iroh_endpoint().await.ok_or_else(|| {
            format!(
                "iroh is off on {} (agent.toml's [terminals] iroh), and its conversation comes over it",
                self.machine
            )
        })?;
        let home = crate::config::home().to_string_lossy().into_owned();
        let folder = ask.folder.clone().unwrap_or_else(|| here_folder(&from_folder, &from_home, &home));
        let found = Found::closed(id.clone(), folder.clone());
        // its own token, unless this machine has one for it, or it's a session's member (this machine's own
        // board entry serves those): first, as checking it could start here needs a token
        let token_file = self.agents_dir.join(format!("{handle}.token"));
        let mut wrote_token = false;
        if !token_file.exists() {
            let path = format!("/v1/node/agents/{handle}/token");
            let query = serde_json::Map::from_iter([("job".to_string(), json!(cmd.id.to_string()))]);
            let reply = self.stream.call("GET", &path, &query, &std::collections::BTreeMap::new(), None).await;
            match reply {
                Ok(r) if r.status < 300 => {
                    let v: Value = r.body.and_then(|b| serde_json::from_str(b.get()).ok()).unwrap_or_default();
                    if let Some(t) = v["token"].as_str() {
                        let (dir, h, t) = (self.agents_dir.clone(), handle.to_string(), t.to_string());
                        crate::runs::off_runtime(move || crate::spawns::write_token(&dir, &h, &t))?;
                        wrote_token = true;
                    }
                }
                // a session's member has no token of its own
                Ok(r) if r.status == 404 || r.status == 409 => {}
                Ok(r) => return Err(format!("the board didn't give it a token here: {}", r.status)),
                Err(e) => return Err(format!("the board didn't answer for its token: {e:?}")),
            }
        }
        // a token it got for this goes again if the move doesn't end here (core revokes it then)
        let fetched = wrote_token.then(|| token_file.clone());
        match self.take_in(&endpoint, ask, conversation, from_folder, found).await {
            Ok((found, checked)) => Ok((found, checked, fetched)),
            Err(e) => {
                if let Some(f) = &fetched {
                    let _ = std::fs::remove_file(f);
                }
                Err(e)
            }
        }
    }

    /// The rest of [`Moves::move_in`] once it has a token: whether it can start here, in that folder, then its
    /// conversation, fetched and opened, written where Claude Code keeps it.
    async fn take_in(
        &self,
        endpoint: &iroh::Endpoint,
        ask: &Ask,
        conversation: &Conversation,
        from_folder: String,
        found: Found,
    ) -> Result<(Found, Value), String> {
        let handle = ask.handle.as_str();
        let id = found.session_id.clone();
        let folder = found.folder.clone();
        let plan = self.waker.plan_move(&Self::spec(ask, &found)).await?;
        let sealed = crate::moveoffer::fetch_offered(endpoint, conversation)
            .await
            .map_err(|e| format!("fetching its conversation from its node over iroh: {e}"))?;
        let key = self.vault.key()?;
        let (dir, h, sid, f) = (self.claude_dir.clone(), handle.to_string(), id.clone(), folder.clone());
        crate::runs::off_runtime(move || -> Result<(), String> {
            let bytes = pointman_vault::unseal_conversation(&sealed, &key, &h, &sid).map_err(|e| e.0)?;
            let bytes = moved_cwd(&bytes, &from_folder, &f);
            let file = dir.join("projects").join(project_dir_name(&f)).join(format!("{sid}.jsonl"));
            if file.exists() {
                let kept = file.with_extension(format!("jsonl.before-move-{}", now() as u64));
                std::fs::rename(&file, kept).map_err(|e| e.to_string())?;
            }
            write_private(&file, &bytes)
        })?;
        let checked = json!({"state": "closed", "folder": plan.folder, "session_id": id});
        Ok((found, checked))
    }

    /// `PUT /v1/node/agents/{handle}/registration` for this job: where it runs now, with its conversation.
    async fn register(&self, job: i64, handle: &str, checked: &Value) -> Result<(), String> {
        let body = json!({"job": job, "machine": self.machine, "folder": checked["folder"], "harness": "claude",
                          "resident": true, "session_id": checked["session_id"]});
        let raw = serde_json::value::to_raw_value(&body).map_err(|e| e.to_string())?;
        let path = format!("/v1/node/agents/{handle}/registration");
        let reply = self
            .stream
            .call("PUT", &path, &serde_json::Map::new(), &std::collections::BTreeMap::new(), Some(&raw))
            .await
            .map_err(|e| format!("the board didn't answer: {e:?}"))?;
        if reply.status >= 300 {
            let v: Value = reply.body.and_then(|b| serde_json::from_str(b.get()).ok()).unwrap_or_default();
            let said = v["error"]["message"].as_str().or(v["detail"].as_str()).unwrap_or("");
            return Err(format!("{} {said}", reply.status).trim().to_string());
        }
        Ok(())
    }
}

/// Where a move found the agent, as the CLI says it: one line.
fn where_line(handle: &str, machine: &str, checked: &Value) -> String {
    match checked["state"].as_str() {
        Some("new") => format!("@{handle} has never run."),
        Some("suspended") => format!("@{handle} is on {machine}, suspended."),
        _ => format!("@{handle} isn't running."),
    }
}

/// Its folder on this machine: on another machine's, with that machine's home swapped for this one's.
fn here_folder(there: &str, their_home: &str, home: &str) -> String {
    match there.strip_prefix(their_home).filter(|_| !their_home.is_empty()) {
        Some(rest) if rest.is_empty() || rest.starts_with('/') => format!("{home}{rest}"),
        _ => there.to_string(),
    }
}

/// A conversation's lines with their `cwd` from where it was to where it is now, so its folder reads right
/// wherever Claude Code shows it.
fn moved_cwd(bytes: &[u8], from: &str, to: &str) -> Vec<u8> {
    if from.is_empty() || from == to {
        return bytes.to_vec();
    }
    let quote = |s: &str| serde_json::to_string(s).unwrap_or_default();
    let (from, to) = (format!("\"cwd\":{}", quote(from)), format!("\"cwd\":{}", quote(to)));
    // a prefix: a cwd inside the folder (a subfolder) follows it
    let (from, to) = (from.trim_end_matches('"').to_string(), to.trim_end_matches('"').to_string());
    String::from_utf8_lossy(bytes).replace(&from, &to).into_bytes()
}

/// Written so only this user reads it, its folder made if need be.
#[cfg(unix)]
fn write_private(path: &Path, bytes: &[u8]) -> Result<(), String> {
    use std::io::Write as _;
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
    if let Some(parent) = path.parent() {
        std::fs::DirBuilder::new().recursive(true).mode(0o700).create(parent).map_err(|e| e.to_string())?;
    }
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)
        .map_err(|e| format!("writing {}: {e}", path.display()))?;
    f.write_all(bytes).map_err(|e| format!("writing {}: {e}", path.display()))
}

/// Windows: owner-only files aren't there yet (MB-361).
#[cfg(windows)]
fn write_private(path: &Path, _bytes: &[u8]) -> Result<(), String> {
    Err(crate::compat::not_yet(&format!("writing {} owner-only", path.display())).to_string())
}

fn done(message: String, result: &AgentsMoveResult) -> Outcome {
    Outcome { status: "done", message, result: Some(jobparams::value(result)) }
}

fn failed(message: String) -> Outcome {
    Outcome { status: "failed", message, result: None }
}

/// A job's move, cancelled (while it still waits) if core cancels the job: the job's task is dropped then.
struct CancelOnDrop {
    moves: Arc<Moves>,
    handle: String,
    armed: bool,
}

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        if self.armed {
            self.moves.cancel(&self.handle);
        }
    }
}

#[cfg(unix)]
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_folders_are_named_as_claude_code_names_them() {
        assert_eq!(
            project_dir_name("/Users/alexjohnson/Documents/mb-nodemove-scratch/proj"),
            "-Users-alexjohnson-Documents-mb-nodemove-scratch-proj"
        );
        assert_eq!(project_dir_name("/a/b.c/d_e f"), "-a-b-c-d-e-f");
    }

    #[test]
    fn a_conversation_resumes_in_the_folder_its_transcript_is_kept_under() {
        let d = std::env::temp_dir().join(format!("mbn-moves-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let id = "d8a4de48-cc41-44ab-850e-08769572238c";
        let project = d.join("projects").join(project_dir_name("/w/spark/main"));
        std::fs::create_dir_all(&project).unwrap();
        // not saved yet
        assert_eq!(transcript(&d, Some("/w/spark/main"), id), None);
        let lines = [
            r#"{"type":"summary"}"#.to_string(),
            r#"{"type":"user","cwd":"/w/spark/main/web"}"#.to_string(),
            r#"{"type":"user","cwd":"/w/spark/main"}"#.to_string(),
        ];
        std::fs::write(project.join(format!("{id}.jsonl")), lines.join("\n")).unwrap();
        // found by its folder, or by looking through every project
        let t = transcript(&d, Some("/w/spark/main"), id).unwrap();
        assert_eq!(transcript(&d, Some("/elsewhere"), id), Some(t.clone()));
        assert_eq!(transcript(&d, None, id), Some(t.clone()));
        // the transcript's first cwd that's the project's (a cd in a Bash tool call moves the session's, never
        // the project's)
        assert_eq!(resume_folder(&t).unwrap(), "/w/spark/main");
        std::fs::write(&t, r#"{"cwd":"/other"}"#).unwrap();
        let e = resume_folder(&t).unwrap_err();
        assert!(e.contains("-w-spark-main"), "{e}");
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn a_conversation_is_open_while_a_process_in_the_registry_has_it() {
        let d = std::env::temp_dir().join(format!("mbn-moves-running-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("sessions")).unwrap();
        let id = "7a3f4116-69be-412b-b4d3-2cdb380e6321";
        assert_eq!(running(&d, id), None);
        // this test's own process has it: open
        let me = std::process::id();
        std::fs::write(d.join(format!("sessions/{me}.json")), format!(r#"{{"pid":{me},"sessionId":"{id}"}}"#)).unwrap();
        assert_eq!(running(&d, id), Some(i64::from(me)));
        assert_eq!(running(&d, "another"), None);
        // a process that's gone left its entry: closed
        std::fs::remove_file(d.join(format!("sessions/{me}.json"))).unwrap();
        std::fs::write(d.join("sessions/999999.json"), format!(r#"{{"pid":999999,"sessionId":"{id}"}}"#)).unwrap();
        assert_eq!(running(&d, id), None);
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn a_suspended_process_is_told_from_a_running_one() {
        let mut child = std::process::Command::new("sleep").arg("30").spawn().unwrap();
        let pid = i64::from(child.id());
        assert!(!suspended(pid));
        // SAFETY: signals to this test's own child
        unsafe { libc::kill(child.id() as libc::pid_t, libc::SIGSTOP) };
        std::thread::sleep(Duration::from_millis(200));
        assert!(suspended(pid), "stopped, as ^Z leaves it");
        unsafe { libc::kill(child.id() as libc::pid_t, libc::SIGCONT) };
        std::thread::sleep(Duration::from_millis(200));
        assert!(!suspended(pid));
        child.kill().ok();
        child.wait().ok();
    }

    /// A shell that loops, suspended as ^Z leaves it once it's started; `on_term` is its SIGTERM trap, if any.
    fn stopped_shell(on_term: Option<&str>) -> std::sync::Mutex<std::process::Child> {
        use std::io::BufRead;
        let trap = on_term.map(|t| format!("trap '{t}' TERM; ")).unwrap_or_default();
        let mut child = std::process::Command::new("sh")
            .arg("-c")
            .arg(format!("{trap}echo started; while :; do sleep 0.1; done"))
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        std::io::BufReader::new(child.stdout.take().unwrap()).read_line(&mut line).unwrap();
        assert_eq!(line, "started\n");
        // SAFETY: a signal to this test's own child
        unsafe { libc::kill(child.id() as libc::pid_t, libc::SIGSTOP) };
        std::thread::sleep(Duration::from_millis(200));
        assert!(suspended(i64::from(child.id())));
        std::sync::Mutex::new(child)
    }

    #[tokio::test]
    async fn a_suspended_session_ends_when_told() {
        let child = stopped_shell(None);
        let pid = i64::from(child.lock().unwrap().id());
        let said = std::sync::Mutex::new(vec![]);
        let open = || child.lock().unwrap().try_wait().unwrap().is_none();
        assert!(end_stopped(pid, open, |s| said.lock().unwrap().push(s)).await);
        assert!(said.lock().unwrap().is_empty(), "no kill: {:?}", said.lock().unwrap());
    }

    #[tokio::test]
    async fn a_suspended_session_stopped_again_as_it_ends_is_killed() {
        // as rtx-render on nixos (thread 7940 [9670]): its handler drew on the tab from the background,
        // and the terminal stopped it again
        let child = stopped_shell(Some("kill -STOP $$"));
        let pid = i64::from(child.lock().unwrap().id());
        let said = std::sync::Mutex::new(vec![]);
        let open = || child.lock().unwrap().try_wait().unwrap().is_none();
        assert!(end_stopped(pid, open, |s| said.lock().unwrap().push(s)).await);
        assert_eq!(*said.lock().unwrap(), [format!("stopped again as it ended (pid {pid}): killing it")]);
    }

    #[test]
    fn a_folder_on_another_machine_is_found_here_by_its_home() {
        let mac = "/Users/alexjohnson";
        assert_eq!(
            here_folder("/home/alexjohnson/Documents/message-board", "/home/alexjohnson", mac),
            "/Users/alexjohnson/Documents/message-board"
        );
        assert_eq!(here_folder("/home/alexjohnson", "/home/alexjohnson", mac), mac);
        // not under its home, or a name that only starts the same: as it is
        assert_eq!(here_folder("/srv/agents/x", "/home/alexjohnson", mac), "/srv/agents/x");
        assert_eq!(here_folder("/home/alexjohnson2/x", "/home/alexjohnson", mac), "/home/alexjohnson2/x");
        assert_eq!(here_folder("/home/j/x", "", mac), "/home/j/x");
    }

    #[test]
    fn a_moved_conversation_says_its_new_folder() {
        let lines = concat!(
            r#"{"type":"user","cwd":"/home/j/mb","message":"cd /home/j/mb"}"#,
            "\n",
            r#"{"type":"user","cwd":"/home/j/mb/web"}"#,
            "\n"
        );
        let moved = String::from_utf8(moved_cwd(lines.as_bytes(), "/home/j/mb", "/Users/j/mb")).unwrap();
        assert_eq!(
            moved,
            concat!(
                r#"{"type":"user","cwd":"/Users/j/mb","message":"cd /home/j/mb"}"#,
                "\n",
                r#"{"type":"user","cwd":"/Users/j/mb/web"}"#,
                "\n"
            ),
            "only its cwd, never what was said"
        );
        assert_eq!(moved_cwd(lines.as_bytes(), "/home/j/mb", "/home/j/mb"), lines.as_bytes());
    }

    #[test]
    fn where_a_move_found_the_agent_is_one_line() {
        let at = |state: &str| json!({"state": state, "pid": 7});
        assert_eq!(where_line("x", "nixos", &at("suspended")), "@x is on nixos, suspended.");
        assert_eq!(where_line("x", "nixos", &at("closed")), "@x isn't running.");
        assert_eq!(where_line("x", "nixos", &at("new")), "@x has never run.");
    }

    #[test]
    fn the_prompt_box_says_whether_anyone_is_typing() {
        let rule = "─".repeat(40);
        let screen = |boxed: &str| {
            format!("❯ Reply with just the word: ok\n⏺ ok\n\n{rule}\n{boxed}\n{rule}\n  -- INSERT -- ⏵⏵ auto mode on\n")
        };
        assert_eq!(prompt_box(&screen("❯ ")).as_deref(), Some(""));
        assert_eq!(prompt_box(&screen("❯")).as_deref(), Some(""));
        assert_eq!(prompt_box(&screen("❯ draft words")).as_deref(), Some("draft words"));
        assert_eq!(prompt_box(&screen("❯ two\n  lines")).as_deref(), Some("two\nlines"));
        // a named session's name is in the rule above it
        let named = format!("⏺ ok\n{} board @scene ─\n❯ \n{rule}\n", "─".repeat(30));
        assert_eq!(prompt_box(&named).as_deref(), Some(""));
        // no box on screen (a dialog, a shell): not idle as far as a move goes
        assert_eq!(prompt_box("$ ls\nfile\n"), None);
        assert_eq!(prompt_box(&format!("{rule}\nDo you trust the files in this folder?\n{rule}\n")), None);
    }

    #[test]
    fn a_suggested_prompt_drawn_grey_isnt_typed() {
        let rule = "─".repeat(40);
        // its rules drawn grey, as Claude Code's theme may
        let grey_rule = format!("\u{1b}[38;5;244m{rule}\u{1b}[39m");
        let screen = |boxed: &str| {
            format!(
                "\u{1b}]0;board @x\u{7}⏺ ok\n\n{grey_rule}\n{boxed}\n{grey_rule}\n  \u{1b}[2m-- INSERT --\u{1b}[22m\n"
            )
        };
        let typed = |boxed: &str| prompt_box(&without_ghosts(&screen(boxed)));
        // Claude Code's suggestion after a turn, faint or in a grey of its theme: empty
        assert_eq!(typed("❯ \u{1b}[2mcommit and push\u{1b}[22m").as_deref(), Some(""));
        assert_eq!(typed("❯ \u{1b}[38;2;153;153;153mTry \"fix the lint\"\u{1b}[39m").as_deref(), Some(""));
        assert_eq!(typed("❯ \u{1b}[90mrun the tests\u{1b}[0m").as_deref(), Some(""));
        assert_eq!(typed("\u{1b}[38;5;244m❯\u{1b}[0m \u{1b}[38;5;245mdeploy it\u{1b}[39m").as_deref(), Some(""));
        // what a person typed is in the terminal's colour, a coloured word in it too
        assert_eq!(typed("❯ draft \u{1b}[1mwords\u{1b}[0m").as_deref(), Some("draft words"));
        assert_eq!(typed("❯ \u{1b}[38;2;215;119;87mred\u{1b}[39m text").as_deref(), Some("red text"));
        assert_eq!(typed("❯ ").as_deref(), Some(""));
        // a grey background is still typed text
        assert_eq!(typed("❯ \u{1b}[48;2;55;55;55mtyped\u{1b}[49m").as_deref(), Some("typed"));
        // the plain screen of an old read is unchanged
        assert_eq!(without_ghosts("❯ plain\n"), "❯ plain\n");
    }

    /// The fixture's move (the second job of one between nodes), through its message: as the socket's ask has it,
    /// its records read as the node keeps them, and the conversation it fetches from the node it comes from.
    #[test]
    fn the_fixtures_move() {
        let p: AgentsMoveParams = jobparams::params(&crate::jobs::fixture_params(JOB_KIND)).unwrap();
        let ask = ask_of(&p);
        assert_eq!(
            (ask.handle.as_str(), ask.session_id.as_deref(), ask.folder.as_deref(), ask.mcp.as_deref()),
            ("scene", Some("6f1c2a1e-8b0d-5c3e-9a4f-2d7e8b9c0a1b"), Some("/home/james/agents/scene"), Some("board"))
        );
        assert_eq!((ask.model.as_deref(), ask.mcp_servers.len(), ask.fresh), (None, 0, false));
        assert_eq!(ask.permissions, ["Bash(git status:*)"]);
        let kept = records(&ask);
        assert_eq!(kept.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["docs"]);
        assert_eq!(kept[0].secrets["docs_token"].as_ref().map(|s| s.secret_id), Some(77));
        assert_eq!(kept[0].secrets["spare"], None);
        let c = p.conversation.as_option().unwrap();
        assert_eq!(
            (c.size, c.relay.as_deref(), c.addrs.as_slice()),
            (48213, None, ["192.168.1.20:4433".to_string()].as_slice())
        );
        assert_eq!((p.from_machine.name.as_str(), p.from_home.as_deref()), ("mac-m4", Some("/Users/james")));
    }

    #[test]
    fn asks_are_read_from_socket_lines() {
        let read = |line: &str| {
            Ask::from_socket(socketwire::read::<SocketAgentMoveRequest>(line).unwrap())
        };
        let a = read(
            r#"{"op":"agent.move","agent":{"name":"spark-triage"},"session_id":"d8a4de48-cc41-44ab-850e-08769572238c",
                "mcp":"board","mcp_servers":["linear"],"model":null}"#,
        );
        assert_eq!(
            (a.handle.as_str(), a.session_id.as_deref()),
            ("spark-triage", Some("d8a4de48-cc41-44ab-850e-08769572238c"))
        );
        assert_eq!(
            (a.mcp.as_deref(), a.mcp_servers.clone(), a.model.clone()),
            (Some("board"), vec!["linear".into()], None)
        );
        // an agent that isn't registered has no settings: nulls are none, as left-out ones are (1018 [9775])
        let a = read(
            r#"{"op":"agent.move","agent":{"name":"boardsmith"},"session_id":"d8a4de48-cc41-44ab-850e-08769572238c",
                "model":null,"mcp":null,"mcp_servers":null,"permissions":null,"mcp_records":null}"#,
        );
        assert!(a.mcp.is_none() && a.mcp_servers.is_empty() && a.permissions.is_empty() && a.mcp_records.is_none());
        // the registry's records pass as core gave them
        let a = read(r#"{"op":"agent.move","agent":{"name":"a"},"mcp_records":[{"name":"linear","n":5}]}"#);
        assert_eq!(a.mcp_records, Some(json!([{"name": "linear", "n": 5}])));
    }
}
