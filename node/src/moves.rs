//! Moving a Claude Code session into the node (MB-418; loupe, thread 8162): the node's half of `pointman
//! agents move <name>`. Pointman detects only the agents the node runs itself, each in a terminal of its own
//! (sessions.rs); a session anywhere else (James's own herdr session, `nvim`) comes in this way, its name and
//! conversation kept. herdr is needed only for a session that's in a herdr pane.
//!
//! The CLI (cli/agents.rs) registers the agent with core first, as the person, and hands the node the
//! registry's settings for it on the socket (`agent.move`), so it starts as core's later wakes start it. Then
//! the node, ending nothing until the new session can start:
//!
//! 1. **Finds it:** herdr's agent in that pane (`agent.get` in the pane's own herdr session) is Claude Code,
//!    with the conversation id herdr's Claude integration reported, a transcript Claude Code has saved, and
//!    the folder it was started in (a conversation resumes only there).
//! 2. **Checks it can start here,** as a wake's would ([`Waker::plan_move`]): its folder, `claude`, its
//!    board token and MCP config, and no session or run of the agent's in the node already.
//! 3. **Waits until it's idle,** never mid-turn: herdr says idle or done and its prompt box is empty
//!    (nobody's typing in it), twice in a row a second apart. The checks of 2 run again just before 4.
//! 4. **Ends it there:** `/exit` through herdr's `agent.prompt` (a paste, so Claude Code's vim mode doesn't
//!    matter), then waits for the pane's shell to be back.
//! 5. **Resumes it in the node** ([`Waker::start_moved`]): `claude --resume <id>` in a terminal of its own, as
//!    resident sessions start, so core reaches it, wakes it and opens its terminal. If that doesn't take,
//!    `claude --resume <id>` is typed back into its old pane, where its shell is, so nobody's cut off.
//!
//! The CLI asks core which conversation the agent is (James and loupe, thread 8162 [8210], [8211]), and the node
//! finds it from that alone: running in a pane of any herdr session on this machine (as above), running
//! outside herdr (refused: end it there first), or closed (no Claude Code process has it open, by Claude
//! Code's session registry), when its transcript gives its folder and step 5 starts it, as shipwright's was
//! on 12 Oct. An agent core knows no conversation of starts fresh (`fresh`) in the folder core registered.
//!
//! A session suspended (^Z) outside herdr, as rtx-render was in a Ghostty tab on nixos (James, #board-eng 7940
//! [9476]), can't be mid-turn and has its conversation saved: the node ends it (SIGTERM, then SIGCONT so it
//! takes it) and moves it as a closed one. One that's running outside herdr is refused: end it there.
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

use pointman_herdr::{AgentInfo, AgentPrompt, AgentStatus, Client, PaneRead, ReadFormat, ReadSource, SocketTarget};
use serde::Deserialize;
use serde_json::{json, Value};
use tracing::{info, warn};

use crate::claude_logs::folder_name as project_dir_name;
use crate::jobs::Outcome;
use crate::proto::Command;
use crate::sessions::{self, Sessions};
use crate::wakes::{MoveSpec, Waker};

/// The socket ops this module answers.
pub const OPS: [&str; 4] = ["agent.move.check", "agent.move", "agent.move.status", "agent.move.cancel"];

/// The job core sends for a move a person asked for from another machine.
pub const JOB_KIND: &str = "agents.move";

pub fn is_move_kind(kind: &str) -> bool {
    kind == JOB_KIND
}

/// How long a move waits for the session to be idle, unless it's told: a long turn finishes first.
const IDLE_WAIT: Duration = Duration::from_secs(4 * 3600);
/// How long `/exit` has to end it.
const EXIT_WAIT: Duration = Duration::from_secs(30);
/// How long a session suspended outside herdr has, once told to end and go on, before being stopped again
/// means its terminal stopped it.
const STOPPED_AGAIN: Duration = Duration::from_secs(2);
/// Polls while waiting.
const POLL: Duration = Duration::from_secs(1);

fn now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

/// A list given as `null` is none, as one left out is: an agent that isn't registered has no settings to give
/// (James, thread 1018 [9775]: "invalid type: null, expected a sequence").
fn none_as_empty<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    Option::<Vec<String>>::deserialize(d).map(Option::unwrap_or_default)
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

/// A move as the CLI asks for it: the agent, the pane its session is in, and the registry's settings for it.
#[derive(Deserialize, Debug, Default, Clone)]
pub struct Ask {
    #[serde(default)]
    pub handle: String,
    #[serde(default)]
    pub herdr_session: String,
    #[serde(default)]
    pub pane: String,
    /// The conversation the CLI expects there (`CLAUDE_CODE_SESSION_ID` in the session itself): a pane that
    /// runs another is refused. With no pane, the closed conversation to move.
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub mcp: Option<String>,
    #[serde(default, deserialize_with = "none_as_empty")]
    pub mcp_servers: Vec<String>,
    /// The workspace's MCP servers for it on this machine, as core's registry gives them (mcp_records.rs).
    #[serde(default)]
    pub mcp_records: Option<Value>,
    #[serde(default, deserialize_with = "none_as_empty")]
    pub permissions: Vec<String>,
    /// How long to wait for it to be idle, in seconds [default: 4 hours].
    #[serde(default)]
    pub wait_secs: Option<u64>,
    /// A conversation that's never been (core knows none of the agent's): `session_id` is its new id, started
    /// in `folder`.
    #[serde(default)]
    pub fresh: bool,
    #[serde(default)]
    pub folder: Option<String>,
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

/// The folder a conversation resumes in: Claude Code keeps it under its project's name, so the pane's
/// folder if that's the name, else the first `cwd` in the transcript that is.
pub fn resume_folder(transcript: &Path, pane_cwd: Option<&str>) -> Result<String, String> {
    let project = transcript.parent().and_then(Path::file_name).map(|n| n.to_string_lossy().into_owned());
    let project = project.unwrap_or_default();
    if let Some(cwd) = pane_cwd.filter(|c| project_dir_name(c) == project) {
        return Ok(cwd.to_string());
    }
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
    Err(format!(
        "can't tell which folder its conversation resumes in (Claude Code keeps it under {project}, and the pane is in {})",
        pane_cwd.unwrap_or("no folder herdr knows")
    ))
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

/// Whether a process is there (one of another user's still is).
fn alive(pid: i64) -> bool {
    let Ok(pid) = libc::pid_t::try_from(pid) else { return false };
    // SAFETY: signal 0 only checks the process exists; nothing is sent
    pid > 0
        && (unsafe { libc::kill(pid, 0) } == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM))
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

/// A screen read with its colours ([`PaneRead`] as ANSI), as plain text without what's drawn faint or grey: the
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

/// A move: waiting (for the session to be idle), moving (ended there, starting here), done, failed or
/// cancelled; and its steps.
struct Move {
    state: &'static str,
    steps: Vec<Step>,
    cancel: Arc<AtomicBool>,
    herdr_session: String,
    pane: String,
    error: Option<String>,
    new_pane: Option<String>,
}

impl Move {
    fn view(&self, handle: &str) -> Value {
        json!({"ok": true, "handle": handle, "state": self.state, "herdr_session": self.herdr_session,
               "pane": self.pane, "new_pane": self.new_pane, "why": self.error,
               "steps": self.steps.iter().map(|s| json!({"at": s.at, "text": s.text})).collect::<Vec<_>>()})
    }
}

/// The session a move found: its herdr session, pane and client and the pane's agent (none for a closed or
/// fresh one), its conversation and folder.
struct Found {
    herdr: Option<Client>,
    herdr_session: String,
    pane: String,
    session_id: String,
    folder: String,
    status: Option<AgentStatus>,
    fresh: bool,
    /// A process outside herdr that has it open, suspended: the node ends it, then moves it as a closed one.
    suspended: Option<i64>,
}

/// herdr's `board` session, where the node ran its agents' sessions before it ran them itself (MB-461): stopped
/// once no agent's left in it, after the node's first start has moved them in ([`Waker::resume_at_start`]). A
/// person's own herdr sessions are never touched, and one that isn't running is left as it is.
pub async fn stop_old_board() {
    let Ok(target) = SocketTarget::session("board") else { return };
    let Ok(herdr) = Client::connect(target).await else { return };
    let Ok(snap) = herdr.session_snapshot().await else { return };
    let left = snap.panes.iter().filter(|p| p.agent.is_some()).count();
    if left > 0 {
        info!("herdr's board still has {left} agent(s) in it: left running");
        return;
    }
    match herdr.call("server.stop", json!({})).await {
        Ok(_) => info!("herdr's board stopped: the node runs its agents' sessions itself now"),
        Err(e) => warn!("herdr's board wasn't stopped: {}", herr(&e)),
    }
}

/// herdr's agent status, as a state: `idle` and `done` are both waiting for input; `unknown` is a running program
/// herdr hasn't classified yet (a first turn can end before it does).
fn map_status(status: AgentStatus) -> sessions::State {
    match status {
        AgentStatus::Working | AgentStatus::Unknown | AgentStatus::Unrecognized => sessions::State::Working,
        AgentStatus::Idle | AgentStatus::Done => sessions::State::Idle,
        AgentStatus::Blocked => sessions::State::Blocked,
    }
}

/// This machine's herdr sessions that are running: (name, socket), the default one too.
fn herdr_sessions() -> Vec<(String, PathBuf)> {
    let Ok(dir) = pointman_herdr::socket::config_dir() else { return Vec::new() };
    let mut out = vec![("default".to_string(), dir.join(pointman_herdr::socket::SOCKET_FILE))];
    if let Ok(entries) = std::fs::read_dir(dir.join("sessions")) {
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            out.push((name, e.path().join(pointman_herdr::socket::SOCKET_FILE)));
        }
    }
    out.retain(|(_, sock)| sock.exists());
    out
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

type Answer = Result<Value, String>;

fn herr(e: &pointman_herdr::Error) -> String {
    match e {
        pointman_herdr::Error::Server { method, code, .. } => format!("herdr {method}: {code}"),
        other => other.to_string(),
    }
}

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

    /// One socket line whose op is one of [`OPS`].
    pub async fn answer(self: &Arc<Self>, op: &str, line: &str) -> Answer {
        let ask: Ask = serde_json::from_str(line).map_err(|e| format!("not a move: {e}"))?;
        if !sessions::valid_handle(&ask.handle) {
            return Err("handle: the agent's name on the board, lowercase letters, digits, '-' and '_'".into());
        }
        match op {
            "agent.move.check" => self.check(&ask).await,
            "agent.move" => self.start(ask).await,
            "agent.move.status" => Ok(self.status(&ask.handle)),
            _ => Ok(self.cancel(&ask.handle)),
        }
    }

    /// A move's state and steps, and this node's machine (the CLI's way to tell where it is).
    fn status(&self, handle: &str) -> Value {
        let mut v = match self.moves.lock().unwrap().get(handle) {
            Some(m) => m.view(handle),
            None => json!({"ok": true, "handle": handle, "state": "none", "steps": []}),
        };
        v["machine"] = json!(self.machine);
        v
    }

    fn cancel(&self, handle: &str) -> Value {
        let moves = self.moves.lock().unwrap();
        match moves.get(handle) {
            Some(m) if m.state == "waiting" => {
                m.cancel.store(true, Ordering::SeqCst);
                json!({"ok": true, "cancelled": true, "state": m.state})
            }
            Some(m) => json!({"ok": true, "cancelled": false, "state": m.state}),
            None => json!({"ok": true, "cancelled": false, "state": "none"}),
        }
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

    /// The session to move: in the pane the ask names; else its conversation wherever it is ([`Moves::locate`]):
    /// a pane of any herdr session here, or closed; else (`fresh`) a new one in core's folder for it.
    async fn find(&self, ask: &Ask) -> Result<Found, String> {
        if !ask.herdr_session.is_empty() || !ask.pane.is_empty() {
            return self.find_in_pane(ask, &ask.herdr_session, &ask.pane).await;
        }
        let id = ask.session_id.clone().filter(|s| crate::wakes::valid_uuid(s)).ok_or(
            "session_id: the agent's conversation (a UUID), or herdr_session and pane: where the session runs now",
        )?;
        if ask.fresh {
            let folder = ask.folder.clone().filter(|f| !f.is_empty()).ok_or("folder: where it starts")?;
            return Ok(Found {
                herdr: None,
                herdr_session: String::new(),
                pane: String::new(),
                session_id: id,
                folder,
                status: None,
                fresh: true,
                suspended: None,
            });
        }
        let dir = self.claude_dir.clone();
        let open = crate::runs::off_runtime(|| running(&dir, &id));
        let mut outside = None;
        if let Some(pid) = open {
            match self.locate(&id).await {
                Some((s, p)) => return self.find_in_pane(ask, &s, &p).await,
                // suspended (^Z): not mid-turn, its conversation saved, so the node may end it
                None if crate::runs::off_runtime(|| suspended(pid)) => outside = Some(pid),
                None => return Err(format!("it runs outside herdr (pid {pid}): end it there, then move it again")),
            }
        }
        let folder = crate::runs::off_runtime(|| {
            let t = transcript(&dir, None, &id)
                .ok_or_else(|| format!("Claude Code has no conversation {id} on this machine"))?;
            resume_folder(&t, None)
        })?;
        Ok(Found {
            herdr: None,
            herdr_session: String::new(),
            pane: String::new(),
            session_id: id,
            folder,
            status: None,
            fresh: false,
            suspended: outside,
        })
    }

    /// The herdr session and pane a conversation runs in, among this machine's herdr sessions.
    async fn locate(&self, session_id: &str) -> Option<(String, String)> {
        for (name, sock) in crate::runs::off_runtime(herdr_sessions) {
            let Ok(Ok(c)) =
                tokio::time::timeout(Duration::from_secs(2), Client::connect(SocketTarget::Path(sock))).await
            else {
                continue;
            };
            let Ok(Ok(agents)) = tokio::time::timeout(Duration::from_secs(5), c.agent_list()).await else { continue };
            if let Some(a) = agents.iter().find(|a| claude_session(a).as_deref() == Some(session_id)) {
                return Some((name, a.pane_id.clone()));
            }
        }
        None
    }

    /// The session in a herdr pane: Claude Code, its conversation saved.
    async fn find_in_pane(&self, ask: &Ask, herdr_session: &str, pane: &str) -> Result<Found, String> {
        if herdr_session.is_empty() || pane.is_empty() {
            return Err("herdr_session and pane: where the session runs now".into());
        }
        let target = SocketTarget::session(herdr_session).map_err(|e| e.to_string())?;
        let herdr = Client::connect(target)
            .await
            .map_err(|e| format!("herdr session {herdr_session} isn't running ({})", herr(&e)))?;
        let agent = herdr.agent_get(pane).await.map_err(|e| match e.code() {
            Some(c) if c.contains("not_found") => format!("herdr session {herdr_session} has no agent in pane {pane}"),
            _ => herr(&e),
        })?;
        let session_id = claude_session(&agent).ok_or_else(|| {
            format!(
                "pane {pane} runs {}, not a Claude Code session herdr knows the id of (Claude Code tells herdr at start)",
                agent.agent.as_deref().unwrap_or("nothing herdr recognises")
            )
        })?;
        if let Some(want) = ask.session_id.as_deref().filter(|w| !w.is_empty() && *w != session_id) {
            return Err(format!("pane {pane} runs session {session_id}, not {want}"));
        }
        let cwd = agent.cwd.clone().or(agent.foreground_cwd.clone());
        let dir = self.claude_dir.clone();
        let id = session_id.clone();
        let folder = crate::runs::off_runtime(move || {
            let t = transcript(&dir, cwd.as_deref(), &id).ok_or(
                "Claude Code hasn't saved its conversation yet (it does once a turn has finished): give it a prompt first",
            )?;
            resume_folder(&t, cwd.as_deref())
        })?;
        Ok(Found {
            herdr: Some(herdr),
            herdr_session: herdr_session.to_string(),
            pane: pane.to_string(),
            session_id,
            folder,
            status: Some(agent.agent_status),
            fresh: false,
            suspended: None,
        })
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
        let req = sessions::Request { op: "session.status".into(), handle: Some(handle.into()), ..Default::default() };
        let status = self.sessions.handle(req).await.ok()?;
        status["state"].as_str().filter(|s| !matches!(*s, "missing" | "exited"))?;
        Some(status["pane"].as_str().unwrap_or_default().to_string())
    }

    /// A conversation the node keeps (wakes.rs's own list) that's open in a herdr pane, as every resident session
    /// was before the node ran them itself (herdr's `board`, MB-461): ended there once it's idle with nothing in
    /// its prompt box, as a move ends it, for the waker to resume in a terminal of the node's own. The waker holds
    /// the agent's wakes meanwhile. Err when it isn't in a herdr pane, or didn't end.
    pub async fn end_in_herdr(self: &Arc<Self>, handle: &str, session_id: &str) -> Result<(), String> {
        let ask = Ask { handle: handle.into(), session_id: Some(session_id.into()), ..Default::default() };
        let found = self.find(&ask).await?;
        if found.herdr.is_none() {
            return Err("it isn't in a herdr pane".into());
        }
        let cancel = Arc::new(AtomicBool::new(false));
        self.moves.lock().unwrap().insert(
            handle.to_string(),
            Move {
                state: "waiting",
                steps: Vec::new(),
                cancel: cancel.clone(),
                herdr_session: found.herdr_session.clone(),
                pane: found.pane.clone(),
                error: None,
                new_pane: None,
            },
        );
        self.step(handle, format!("ending it in pane {} of herdr session {}", found.pane, found.herdr_session));
        // not while it runs a command in the background, which ending it would end without its agent hearing how it
        // went (as a restart waits: shipwright's deploy, thread 7940, 14 Oct)
        let until = Instant::now() + IDLE_WAIT;
        loop {
            let (dir, id) = (self.claude_dir.clone(), session_id.to_string());
            let pid = crate::runs::off_runtime(move || running(&dir, &id));
            let busy = pid
                .and_then(|p| u32::try_from(p).ok())
                .map(|p| crate::runs::off_runtime(move || sessions::background_commands(p)).unwrap_or(0));
            if busy.unwrap_or(0) == 0 {
                break;
            }
            if Instant::now() >= until {
                self.end(handle, "failed", Some("it ran commands in the background for 4 hours".into()));
                return Err("it ran commands in the background for 4 hours: nothing was moved".into());
            }
            tokio::time::sleep(POLL).await;
        }
        let spec = Self::spec(&ask, &found);
        let out = self.clone().run(&ask, found, spec, cancel, IDLE_WAIT, false).await;
        match &out {
            Ok(()) => self.end(handle, "done", None),
            Err((state, why)) => self.end(handle, state, Some(why.clone())),
        }
        out.map_err(|(_, why)| why)
    }

    /// Whether it would move, changing nothing: what's there, and that it can start here. `state` is `in_node`
    /// when the agent's session is open in the node already: nothing to move.
    async fn check(&self, ask: &Ask) -> Answer {
        if let Some(pane) = self.in_node(&ask.handle).await {
            return Ok(json!({"ok": true, "machine": self.machine, "state": "in_node", "pane": pane}));
        }
        let found = self.find(ask).await?;
        let plan = self.waker.plan_move(&Self::spec(ask, &found)).await?;
        let state = match found.status {
            Some(s) => map_status(s).as_str(),
            None if found.fresh => "new",
            None if found.suspended.is_some() => "suspended",
            None => "closed",
        };
        Ok(
            json!({"ok": true, "machine": self.machine, "session_id": found.session_id, "folder": plan.folder, "state": state,
                  "from_herdr_session": found.herdr_session, "from_pane": found.pane, "pid": found.suspended,
                  "servers": plan.servers, "left_out": plan.left_out}),
        )
    }

    /// Checks, then moves it in the background: the answer is its first steps.
    async fn start(self: &Arc<Self>, ask: Ask) -> Answer {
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
    async fn start_with(self: &Arc<Self>, ask: Ask, found: Found) -> Answer {
        let spec = Self::spec(&ask, &found);
        let plan = self.waker.plan_move(&spec).await?;
        let handle = ask.handle.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        self.moves.lock().unwrap().insert(
            handle.clone(),
            Move {
                state: "waiting",
                steps: Vec::new(),
                cancel: cancel.clone(),
                herdr_session: found.herdr_session.clone(),
                pane: found.pane.clone(),
                error: None,
                new_pane: None,
            },
        );
        let found_it = if found.herdr.is_some() {
            format!(
                "found session {} in pane {} of herdr session {}, in {}",
                found.session_id, found.pane, found.herdr_session, found.folder
            )
        } else if found.fresh {
            format!("no conversation of its own yet: a new one, {}, in {}", found.session_id, found.folder)
        } else if let Some(pid) = found.suspended {
            format!("found session {}, suspended outside herdr (pid {pid}), in {}", found.session_id, found.folder)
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
        if let Some(pid) = found.suspended.filter(|_| found.herdr.is_none()) {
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
            let wait = ask.wait_secs.map(Duration::from_secs).unwrap_or(IDLE_WAIT);
            let out = match found.herdr.is_some() {
                true => me.clone().run(&ask, found, spec, cancel, wait, true).await,
                false => me.clone().run_closed(&ask, spec).await,
            };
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

    /// Ends a session suspended outside herdr (`end_stopped`), and waits for it to go.
    async fn end_suspended(&self, handle: &str, pid: i64, session_id: &str) -> Result<(), String> {
        if !crate::runs::off_runtime(|| suspended(pid)) {
            return Err(format!("it runs outside herdr again (pid {pid}): end it there, then move it again"));
        }
        if let Some(m) = self.moves.lock().unwrap().get_mut(handle) {
            m.state = "moving"; // no cancelling from here
        }
        self.step(handle, format!("ending it outside herdr, where it's suspended (pid {pid})"));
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

    /// The move once it's checked: waits, ends it there, resumes it here. Err: how it ended and why.
    async fn run(
        self: Arc<Self>,
        ask: &Ask,
        found: Found,
        spec: MoveSpec,
        cancel: Arc<AtomicBool>,
        wait: Duration,
        resume_here: bool,
    ) -> Result<(), (&'static str, String)> {
        let handle = ask.handle.as_str();
        let (old_session, pane) = (found.herdr_session.clone(), found.pane.clone());
        let (old_session, pane) = (old_session.as_str(), pane.as_str());
        let Some(mut herdr) = found.herdr else { return Err(("failed", "no pane to move it from".into())) };
        let failed = |why: String| ("failed", why);
        self.step(handle, "waiting until it's idle, with nothing in its prompt box".into());
        let until = Instant::now() + wait;
        let mut ready = 0;
        let mut said_typing = false;
        loop {
            if cancel.load(Ordering::SeqCst) {
                return Err(("cancelled", "cancelled while it waited: nothing was moved".into()));
            }
            let agent = match herdr.agent_get(pane).await {
                Ok(a) => Some(a),
                Err(e) if e.is_disconnect() => {
                    // herdr restarted or handed off: connect again, next look
                    if let Ok(t) = SocketTarget::session(old_session) {
                        if let Ok(c) = Client::connect(t).await {
                            herdr = c;
                        }
                    }
                    None
                }
                Err(e) if e.code().is_some_and(|c| c.contains("not_found")) => {
                    return Err(failed("its pane closed while the move waited: nothing was moved".into()));
                }
                Err(_) => None,
            };
            if let Some(a) = agent {
                if claude_session(&a).as_deref() != Some(found.session_id.as_str()) {
                    return Err(failed(format!(
                        "pane {pane} doesn't run session {} any more: nothing was moved",
                        found.session_id
                    )));
                }
                let idle = matches!(a.agent_status, AgentStatus::Idle | AgentStatus::Done);
                let typed = if idle { self.typed(&herdr, pane).await } else { None };
                match typed.as_deref() {
                    Some("") => ready += 1,
                    Some(_) => {
                        ready = 0;
                        if !said_typing {
                            said_typing = true;
                            self.step(
                                handle,
                                "there's text in its prompt box: waiting until it's sent or cleared".into(),
                            );
                        }
                    }
                    None => ready = 0,
                }
            }
            if ready >= 2 {
                break;
            }
            if Instant::now() >= until {
                return Err(failed(format!(
                    "it wasn't idle within {} minutes: nothing was moved",
                    wait.as_secs() / 60
                )));
            }
            tokio::time::sleep(POLL).await;
        }
        // the last check before it ends: anything that would stop it starting here stops it now
        if resume_here {
            if let Err(e) = self.waker.plan_move(&spec).await {
                return Err(failed(format!("nothing was moved: {e}")));
            }
        }
        if let Some(m) = self.moves.lock().unwrap().get_mut(handle) {
            m.state = "moving"; // no cancelling from here
        }
        if cancel.load(Ordering::SeqCst) {
            return Err(("cancelled", "cancelled while it waited: nothing was moved".into()));
        }
        self.step(handle, format!("it's idle: ending it in pane {pane} with /exit"));
        if let Err(e) = herdr.agent_prompt(&AgentPrompt { target: pane.into(), text: "/exit".into(), wait: None }).await
        {
            return Err(failed(format!("herdr wouldn't send it /exit ({}): nothing was moved", herr(&e))));
        }
        let ended = Instant::now() + EXIT_WAIT;
        loop {
            match herdr.pane_process_info(pane).await {
                Ok(pi) if pi.shell_pid.is_some() && pi.foreground_process_group_id == pi.shell_pid => break,
                Err(e) if e.code().is_some_and(|c| c.contains("not_found")) => break,
                _ => {}
            }
            if Instant::now() >= ended {
                return Err(failed(format!(
                    "it was sent /exit but still runs in pane {pane}: nothing was moved (end it there, then move it again)"
                )));
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        self.step(handle, format!("ended in pane {pane} of herdr session {old_session}"));
        if !resume_here {
            return Ok(()); // it goes on on another machine's node
        }
        self.step(handle, "resuming it in the node".into());
        match self.waker.start_moved(&spec).await {
            Ok((new_pane, state)) => {
                if let Some(m) = self.moves.lock().unwrap().get_mut(handle) {
                    m.new_pane = Some(new_pane.clone());
                }
                self.step(
                    handle,
                    format!("@{handle} lives in the node now: in {new_pane} ({state}), where core wakes it"),
                );
                Ok(())
            }
            Err(e) => {
                self.step(handle, format!("it didn't start in the node: {e}"));
                let back = self.restore(&herdr, pane, &spec).await;
                Err(failed(format!("it didn't start in the node ({e}); {back}")))
            }
        }
    }

    // ------------------------------------------------------------ a move asked for from another machine

    /// An `agents.move` job: a person asked core, from any machine, to move an agent (James, #board-eng 7940
    /// [9479], [9504]). Its params are core's conversation and folder for the agent (null when it knows none)
    /// and the agent's registry settings: `{handle, session_id, folder, dry_run, model, mcp, mcp_servers,
    /// permissions}`, and for a move between nodes either `to` and `to_key` (this node is where it is: it ends
    /// it here and hands over its conversation sealed to `to`'s key, [`Moves::move_out`]) or `conversation`,
    /// `from_folder` and `from_home` (this node is where it goes, [`Moves::move_in`]). Otherwise it does what
    /// the socket's `agent.move` does. Where it found it is the job's message; it registers it through the job
    /// as the person who asked, and follows the move to its end. Its result: `{state, machine, herdr_session,
    /// pane, pid, lives}` (a move out's: `{sealed, size, offer, folder, home, session_id}`).
    pub async fn perform(self: &Arc<Self>, cmd: &Command) -> Outcome {
        let p = &cmd.params;
        let text = |k: &str| p.get(k).and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string);
        let strings = |k: &str| -> Vec<String> {
            p.get(k)
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect())
                .unwrap_or_default()
        };
        let handle = text("handle").unwrap_or_default();
        if !sessions::valid_handle(&handle) {
            return failed("handle: the agent's name on the board".into());
        }
        let dry = p.get("dry_run").and_then(Value::as_bool).unwrap_or(false);
        if let Some(to) = text("to").filter(|t| *t != self.machine) {
            let ask = Ask {
                handle: handle.clone(),
                session_id: text("session_id"),
                model: text("model"),
                mcp: text("mcp"),
                mcp_servers: strings("mcp_servers"),
                mcp_records: p.get("mcp_records").cloned(),
                permissions: strings("permissions"),
                ..Default::default()
            };
            return self.move_out(cmd, ask, &to, text("to_key"), dry).await;
        }
        let (session_id, folder) = (text("session_id"), text("folder"));
        let fresh = session_id.is_none();
        let incoming = p.get("conversation").filter(|c| c.is_object());
        if fresh && folder.is_none() && incoming.is_none() {
            return failed(format!("@{handle} not moved: core knows no conversation or folder of it"));
        }
        let ask = Ask {
            handle: handle.clone(),
            session_id: session_id.or_else(|| Some(crate::cli::setup::uuid4())),
            fresh: fresh && incoming.is_none(),
            folder,
            model: text("model"),
            mcp: text("mcp"),
            mcp_servers: strings("mcp_servers"),
            mcp_records: p.get("mcp_records").cloned(),
            permissions: strings("permissions"),
            ..Default::default()
        };
        // the second job of a move between nodes, as a dry run: core sends no conversation; whether it could
        // start here, in its folder here
        if let (Some(from), None) = (text("from").filter(|f| *f != self.machine), incoming) {
            if !dry {
                return failed(format!("@{handle} not moved: core sent no conversation from {from}"));
            }
            let home = crate::config::home().to_string_lossy().into_owned();
            let folder = ask.folder.clone().unwrap_or_else(|| {
                here_folder(&text("from_folder").unwrap_or_default(), &text("from_home").unwrap_or_default(), &home)
            });
            let found = Found {
                herdr: None,
                herdr_session: String::new(),
                pane: String::new(),
                session_id: ask.session_id.clone().unwrap_or_default(),
                folder,
                status: None,
                fresh: false,
                suspended: None,
            };
            // a token of its own comes with the move itself, never with a dry run
            let spec = MoveSpec { token_later: true, ..Self::spec(&ask, &found) };
            return match self.waker.plan_move(&spec).await {
                Ok(_) => done("Dry run: nothing changed.".into(), json!({"machine": self.machine})),
                Err(e) => failed(format!("@{handle} can't move to {}: {e}", self.machine)),
            };
        }
        if let Some(conversation) = incoming {
            let from = (text("from_folder").unwrap_or_default(), text("from_home").unwrap_or_default());
            return match self.move_in(cmd, &ask, conversation, from).await {
                Ok((found, checked, fetched)) => self.finish(cmd, ask, found, checked, None, fetched).await,
                Err(e) => failed(format!("@{handle} not moved: {e}")),
            };
        }
        let checked = match self.check(&ask).await {
            Ok(c) => c,
            Err(e) => return failed(format!("@{handle} not moved: {e}")),
        };
        if checked["state"] == "in_node" {
            let result = json!({"state": "in_node", "machine": self.machine, "lives": true});
            return done(format!("@{handle} already lives in the node on {}.", self.machine), result);
        }
        let said = where_line(&handle, &self.machine, &checked);
        if dry {
            return done(format!("{said}\nDry run: nothing changed."), self.result(&checked));
        }
        let found = match self.find(&ask).await {
            Ok(f) => f,
            Err(e) => return failed(format!("@{handle} not moved: {e}")),
        };
        self.finish(cmd, ask, found, checked, Some(said), None).await
    }

    fn result(&self, checked: &Value) -> Value {
        json!({"state": checked["state"], "machine": self.machine, "lives": false,
               "herdr_session": checked["from_herdr_session"], "pane": checked["from_pane"], "pid": checked["pid"]})
    }

    /// A job's move once it's found: said (where it is, at once, as the move may wait long for it to be idle),
    /// started (core wakes it nowhere while its job runs), followed to its end, and registered as the person who
    /// asked only once it has started here: a move that fails leaves core's record where it was (thread 7940
    /// [9757]: a start that failed on nixos's old herdr still registered nodemove there). `fetched`: a token file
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
            match st["state"].as_str() {
                Some("done") => {
                    guard.armed = false;
                    result["lives"] = json!(true);
                    result["new_pane"] = st["new_pane"].clone();
                    break;
                }
                Some("failed" | "cancelled") => {
                    guard.armed = false;
                    return not(st["why"].as_str().unwrap_or("it stopped").to_string());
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
        done(format!("@{handle} lives in the node on {} now.", self.machine), result)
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
                let state = match (f.herdr.is_some(), f.suspended) {
                    (true, _) => "idle",
                    (false, Some(_)) => "suspended",
                    _ => "closed",
                };
                let at = json!({"state": state, "from_herdr_session": f.herdr_session, "from_pane": f.pane});
                where_line(handle, &self.machine, &at)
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
                        resume_folder(&t, None)
                    })
                }
            };
            let folder = match folder {
                Ok(f) => f,
                Err(e) => return not(e),
            };
            let result = json!({"machine": self.machine, "folder": folder, "home": crate::config::home(),
                                "session_id": id});
            return done(format!("{said}\nDry run: nothing changed."), result);
        }
        let path = format!("/v1/node/requests/{}", cmd.id);
        crate::jobs::patch(&self.stream, &path, &json!({"status": "running", "message": said}), "a move's progress")
            .await;
        // ended here, holding this node's wakes for it meanwhile (core wakes it nowhere while it moves)
        let cancel = Arc::new(AtomicBool::new(false));
        self.moves.lock().unwrap().insert(
            handle.to_string(),
            Move {
                state: "waiting",
                steps: Vec::new(),
                cancel: cancel.clone(),
                herdr_session: found.as_ref().map(|f| f.herdr_session.clone()).unwrap_or_default(),
                pane: found.as_ref().map(|f| f.pane.clone()).unwrap_or_default(),
                error: None,
                new_pane: None,
            },
        );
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
        let result = json!({"sealed": sha, "size": size, "offer": crate::moveoffer::offer_of(&endpoint),
                            "folder": folder, "home": crate::config::home(), "session_id": id,
                            "machine": self.machine});
        done(said, result)
    }

    /// A move out that ended the agent's session here, then couldn't hand its conversation on: it's resumed in
    /// this node again, so a failed move leaves it running where it was (James, thread 7940 [9753]). Its
    /// registration never left this machine. What happened, as the end of the job's message.
    async fn resume_here(&self, ask: &Ask, folder: &str) -> String {
        let found = Found {
            herdr: None,
            herdr_session: String::new(),
            pane: String::new(),
            session_id: ask.session_id.clone().unwrap_or_default(),
            folder: folder.to_string(),
            status: None,
            fresh: false,
            suspended: None,
        };
        match self.waker.start_moved(&Self::spec(ask, &found)).await {
            Ok((pane, _)) => format!("it's running here again, in pane {pane} of the node's herdr session"),
            Err(e) => format!("and it didn't start here again ({e}): core resumes it here at its next post"),
        }
    }

    /// Ends the agent's session here for a move out: its folder. In this node, once it's idle, put away; in a
    /// pane, as a move into this node ends it; suspended outside herdr, ended; closed, nothing to end.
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
                let req = sessions::Request {
                    op: "session.status".into(),
                    handle: Some(handle.into()),
                    ..Default::default()
                };
                let state = self.sessions.handle(req).await.ok().and_then(|s| s["state"].as_str().map(str::to_string));
                ready = if state.as_deref() == Some("idle") { ready + 1 } else { 0 };
                tokio::time::sleep(POLL).await;
            }
            self.waker.close(handle).await?;
            let (dir, id) = (self.claude_dir.clone(), ask.session_id.clone().unwrap_or_default());
            return crate::runs::off_runtime(move || {
                let t = transcript(&dir, None, &id).ok_or("its conversation's file isn't here")?;
                resume_folder(&t, None)
            });
        };
        let folder = f.folder.clone();
        let spec = Self::spec(ask, &f);
        match (f.herdr.is_some(), f.suspended) {
            (true, _) => self.clone().run(ask, f, spec, cancel, IDLE_WAIT, false).await.map_err(|(_, why)| why)?,
            (false, Some(pid)) => self.end_suspended(handle, pid, &spec.session_id).await?,
            (false, None) => {}
        }
        Ok(folder)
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
        conversation: &Value,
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
        let found = Found {
            herdr: None,
            herdr_session: String::new(),
            pane: String::new(),
            session_id: id.clone(),
            folder: folder.clone(),
            status: None,
            fresh: false,
            suspended: None,
        };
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
        conversation: &Value,
        from_folder: String,
        found: Found,
    ) -> Result<(Found, Value), String> {
        let handle = ask.handle.as_str();
        let id = found.session_id.clone();
        let folder = found.folder.clone();
        let plan = self.waker.plan_move(&Self::spec(ask, &found)).await?;
        let sealed = crate::moveoffer::fetch(endpoint, conversation)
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
        let body = json!({"job": job, "machine": self.machine, "folder": checked["folder"], "client": "claude",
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

    /// What's typed in the pane's prompt box ("" for nothing); None when its screen can't be read or shows none.
    async fn typed(&self, herdr: &Client, pane: &str) -> Option<String> {
        let mut read = PaneRead::new(pane, ReadSource::Visible);
        (read.format, read.strip_ansi) = (Some(ReadFormat::Ansi), Some(false));
        let screen = herdr.pane_read(&read).await.ok()?.text;
        prompt_box(&without_ghosts(&screen))
    }

    /// The session started again where it was, in its old pane's shell, after it didn't start in the node.
    async fn restore(&self, herdr: &Client, pane: &str, spec: &MoveSpec) -> String {
        let yourself = format!(
            "start it again yourself: cd {} && claude --resume {}",
            sessions::shell_quote(&spec.folder),
            spec.session_id
        );
        let shell = matches!(herdr.pane_process_info(pane).await,
                             Ok(pi) if pi.shell_pid.is_some() && pi.foreground_process_group_id == pi.shell_pid);
        if !shell {
            return yourself;
        }
        let line = format!("claude --resume {}", spec.session_id);
        let typed = match herdr.pane_send_text(pane, &line).await {
            Ok(()) => herdr.pane_send_keys(pane, &["enter"]).await,
            Err(e) => Err(e),
        };
        if typed.is_err() {
            return yourself;
        }
        let until = Instant::now() + Duration::from_secs(15);
        while Instant::now() < until {
            tokio::time::sleep(Duration::from_millis(500)).await;
            if let Ok(a) = herdr.agent_get(pane).await {
                if claude_session(&a).as_deref() == Some(spec.session_id.as_str()) {
                    return format!("it's running again in pane {pane}, where it was");
                }
            }
        }
        format!("`{line}` was typed into pane {pane}, where it was; if it isn't running there, {yourself}")
    }
}

/// Where a move found the agent, as the CLI says it: one line.
fn where_line(handle: &str, machine: &str, checked: &Value) -> String {
    let field = |k: &str| checked[k].as_str().unwrap_or_default().to_string();
    match checked["state"].as_str() {
        Some("new") => format!("@{handle} has never run."),
        Some("closed") => format!("@{handle} isn't running."),
        Some("suspended") => format!("@{handle} is on {machine}, suspended outside herdr."),
        _ => format!(
            "@{handle} is on {machine}, in herdr session {}, pane {}.",
            field("from_herdr_session"),
            field("from_pane")
        ),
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

fn done(message: String, result: Value) -> Outcome {
    Outcome { status: "done", message, result: Some(result) }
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

/// The Claude Code conversation in an agent pane, as herdr's Claude integration reported it.
fn claude_session(a: &AgentInfo) -> Option<String> {
    if a.agent.as_deref() != Some("claude") {
        return None;
    }
    a.agent_session
        .as_ref()
        .filter(|s| s.agent == "claude" && crate::wakes::valid_uuid(&s.value))
        .map(|s| s.value.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_folders_are_named_as_claude_code_names_them() {
        assert_eq!(
            project_dir_name("/Users/jamesbriggs/Documents/mb-nodemove-scratch/proj"),
            "-Users-jamesbriggs-Documents-mb-nodemove-scratch-proj"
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
        // found by the pane's folder, or by looking through every project
        let t = transcript(&d, Some("/w/spark/main"), id).unwrap();
        assert_eq!(transcript(&d, Some("/elsewhere"), id), Some(t.clone()));
        assert_eq!(transcript(&d, None, id), Some(t.clone()));
        // the pane's folder when it's the project's; else the transcript's first cwd that is (a cd in a
        // Bash tool call moves the pane's, never the project's)
        assert_eq!(resume_folder(&t, Some("/w/spark/main")).unwrap(), "/w/spark/main");
        assert_eq!(resume_folder(&t, Some("/w/spark/main/web")).unwrap(), "/w/spark/main");
        std::fs::write(&t, r#"{"cwd":"/other"}"#).unwrap();
        let e = resume_folder(&t, Some("/w/x")).unwrap_err();
        assert!(e.contains("-w-spark-main") && e.contains("/w/x"), "{e}");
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
        let mac = "/Users/jamesbriggs";
        assert_eq!(
            here_folder("/home/jamesbriggs/Documents/message-board", "/home/jamesbriggs", mac),
            "/Users/jamesbriggs/Documents/message-board"
        );
        assert_eq!(here_folder("/home/jamesbriggs", "/home/jamesbriggs", mac), mac);
        // not under its home, or a name that only starts the same: as it is
        assert_eq!(here_folder("/srv/agents/x", "/home/jamesbriggs", mac), "/srv/agents/x");
        assert_eq!(here_folder("/home/jamesbriggs2/x", "/home/jamesbriggs", mac), "/home/jamesbriggs2/x");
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
        let at = |state: &str| json!({"state": state, "from_herdr_session": "nvim", "from_pane": "w9:p5", "pid": 7});
        assert_eq!(where_line("x", "nixos", &at("idle")), "@x is on nixos, in herdr session nvim, pane w9:p5.");
        assert_eq!(where_line("x", "nixos", &at("suspended")), "@x is on nixos, suspended outside herdr.");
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

    #[test]
    fn asks_are_read_from_socket_lines() {
        let a: Ask = serde_json::from_str(
            r#"{"op":"agent.move","handle":"spark-triage","herdr_session":"nvim","pane":"w9:p5","mcp":"board",
                "mcp_servers":["linear"],"model":null}"#,
        )
        .unwrap();
        assert_eq!((a.handle.as_str(), a.herdr_session.as_str(), a.pane.as_str()), ("spark-triage", "nvim", "w9:p5"));
        assert_eq!(
            (a.mcp.as_deref(), a.mcp_servers.clone(), a.model.clone()),
            (Some("board"), vec!["linear".into()], None)
        );
        assert_eq!(a.wait_secs, None);
        // an agent that isn't registered has no settings: nulls are none, as left-out ones are (1018 [9775])
        let a: Ask = serde_json::from_str(
            r#"{"op":"agent.move","handle":"boardsmith","herdr_session":"nvim","pane":"wH:p1","model":null,
                "mcp":null,"mcp_servers":null,"permissions":null}"#,
        )
        .unwrap();
        assert!(a.mcp.is_none() && a.mcp_servers.is_empty() && a.permissions.is_empty());
    }
}
