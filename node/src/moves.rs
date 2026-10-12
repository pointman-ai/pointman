//! Moving a Claude Code session into the node (MB-418; loupe, thread 8162): the node's half of `pointman
//! agents move <name>`. Pointman detects only the agents the node runs in its own herdr session (`board`); a
//! session anywhere else (James's own herdr session, `nvim`) comes in this way, its name and conversation kept.
//!
//! The CLI (cli/agents.rs) registers the agent with core first, as the person, and hands the node the
//! registry's settings for it on the socket (`agent.move`), so it starts as core's later wakes start it. Then
//! the node, ending nothing until the new session can start:
//!
//! 1. **Finds it:** herdr's agent in that pane (`agent.get` in the pane's own herdr session) is Claude Code,
//!    with the conversation id herdr's Claude integration reported, a transcript Claude Code has saved, and
//!    the folder it was started in (a conversation resumes only there).
//! 2. **Checks it can start here,** as a wake's would ([`Waker::plan_move`]): the allowlist, `claude`, its
//!    board token and MCP config, and no session or run of the agent's in the node already.
//! 3. **Waits until it's idle,** never mid-turn: herdr says idle or done and its prompt box is empty
//!    (nobody's typing in it), twice in a row a second apart. The checks of 2 run again just before 4.
//! 4. **Ends it there:** `/exit` through herdr's `agent.prompt` (a paste, so Claude Code's vim mode doesn't
//!    matter), then waits for the pane's shell to be back.
//! 5. **Resumes it in the node** ([`Waker::start_moved`]): `claude --resume <id>` in its own tab of `board`,
//!    as resident sessions start, so core reaches it, wakes it and opens its terminal. If that doesn't take,
//!    `claude --resume <id>` is typed back into its old pane, where its shell is, so nobody's cut off.
//!
//! The CLI asks core which conversation the agent is (James and loupe, thread 8162 [8210], [8211]), and the node
//! finds it from that alone: running in a pane of any herdr session on this machine (as above), running
//! outside herdr (refused: end it there first), or closed (no Claude Code process has it open, by Claude
//! Code's session registry), when its transcript gives its folder and step 5 starts it, as shipwright's was
//! on 12 Oct. An agent core knows no conversation of starts fresh (`fresh`) in the folder core registered.
//!
//! Each step is kept (`agent.move.status`) and logged; `agent.move.cancel` stops a move still waiting. The ops
//! come only from the node's socket (this user's, 0600): core can't move a session.

use std::collections::HashMap;
use std::io::BufRead;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use pointman_herdr::{AgentInfo, AgentPrompt, AgentStatus, Client, PaneRead, ReadSource, SocketTarget};
use serde::Deserialize;
use serde_json::{json, Value};
use tracing::{info, warn};

use crate::claude_logs::folder_name as project_dir_name;
use crate::sessions::{self, Sessions};
use crate::wakes::{MoveSpec, Waker};

/// The socket ops this module answers.
pub const OPS: [&str; 4] = ["agent.move.check", "agent.move", "agent.move.status", "agent.move.cancel"];

/// How long a move waits for the session to be idle, unless it's told: a long turn finishes first.
const IDLE_WAIT: Duration = Duration::from_secs(4 * 3600);
/// How long `/exit` has to end it.
const EXIT_WAIT: Duration = Duration::from_secs(30);
/// Polls while waiting.
const POLL: Duration = Duration::from_secs(1);

fn now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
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
    #[serde(default)]
    pub mcp_servers: Vec<String>,
    #[serde(default)]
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

pub struct Moves {
    waker: Arc<Waker>,
    sessions: Arc<Sessions>,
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
    pub fn new(waker: Arc<Waker>, sessions: Arc<Sessions>, machine: String, claude_dir: PathBuf) -> Arc<Moves> {
        Arc::new(Moves { waker, sessions, machine, claude_dir, moves: Mutex::default() })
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

    fn status(&self, handle: &str) -> Value {
        match self.moves.lock().unwrap().get(handle) {
            Some(m) => m.view(handle),
            None => json!({"ok": true, "handle": handle, "state": "none", "steps": []}),
        }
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
            });
        }
        let dir = self.claude_dir.clone();
        let open = crate::runs::off_runtime(|| running(&dir, &id));
        if let Some(pid) = open {
            let own = self.sessions.herdr_session().to_string();
            return match self.locate(&id).await {
                Some((s, _)) if s == own => {
                    Err(format!("its conversation runs in the node's own herdr session ({own})"))
                }
                Some((s, p)) => self.find_in_pane(ask, &s, &p).await,
                None => Err(format!("it runs outside herdr (pid {pid}): end it there, then move it again")),
            };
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

    /// The session in a pane: Claude Code, its conversation saved, in a herdr session other than the node's.
    async fn find_in_pane(&self, ask: &Ask, herdr_session: &str, pane: &str) -> Result<Found, String> {
        let own = self.sessions.herdr_session();
        if herdr_session.is_empty() || pane.is_empty() {
            return Err("herdr_session and pane: where the session runs now".into());
        }
        if herdr_session == own {
            return Err(format!("pane {pane} is in the node's own herdr session ({own}) already"));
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
            permissions: ask.permissions.clone(),
            fresh: found.fresh,
        }
    }

    /// The pane of the agent's session in the node's own herdr session, if it has one open there.
    async fn in_node(&self, handle: &str) -> Option<String> {
        let req = sessions::Request { op: "session.status".into(), handle: Some(handle.into()), ..Default::default() };
        let status = self.sessions.handle(req).await.ok()?;
        status["state"].as_str().filter(|s| !matches!(*s, "missing" | "exited"))?;
        Some(status["pane"].as_str().unwrap_or_default().to_string())
    }

    /// Whether it would move, changing nothing: what's there, and that it can start here. `state` is `in_node`
    /// when the agent's session is open in the node already: nothing to move.
    async fn check(&self, ask: &Ask) -> Answer {
        if let Some(pane) = self.in_node(&ask.handle).await {
            return Ok(json!({"ok": true, "machine": self.machine, "herdr_session": self.sessions.herdr_session(),
                             "state": "in_node", "pane": pane}));
        }
        let found = self.find(ask).await?;
        let plan = self.waker.plan_move(&Self::spec(ask, &found)).await?;
        let state = match found.status {
            Some(s) => sessions::map_status(s).as_str(),
            None if found.fresh => "new",
            None => "closed",
        };
        Ok(json!({"ok": true, "machine": self.machine, "herdr_session": self.sessions.herdr_session(),
                  "session_id": found.session_id, "folder": plan.folder, "state": state,
                  "from_herdr_session": found.herdr_session, "from_pane": found.pane,
                  "servers": plan.servers, "left_out": plan.left_out}))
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
        } else {
            format!("found conversation {}, open nowhere, in {}", found.session_id, found.folder)
        };
        self.step(&handle, found_it);
        let without = if plan.left_out.is_empty() {
            String::new()
        } else {
            format!(" (not {}: core hasn't granted it those)", plan.left_out.join(", "))
        };
        self.step(
            &handle,
            format!(
                "it can start in the node's herdr session {} with {}{without}",
                self.sessions.herdr_session(),
                plan.servers.join(", ")
            ),
        );
        let me = self.clone();
        let first = self.status(&handle);
        // core's wakes and prompts for it wait until it's moved (its session elsewhere is open until then)
        self.waker.hold(&handle);
        tokio::spawn(async move {
            let wait = ask.wait_secs.map(Duration::from_secs).unwrap_or(IDLE_WAIT);
            let out = match found.herdr.is_some() {
                true => me.clone().run(&ask, found, spec, cancel, wait).await,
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
        self.step(handle, format!("starting it in the node's herdr session {}", self.sessions.herdr_session()));
        if spec.fresh {
            info!("move @{handle}: starting afresh, as core knows no conversation of it");
        }
        let (new_pane, state) =
            self.waker.start_moved(&spec).await.map_err(|e| ("failed", format!("it didn't start in the node: {e}")))?;
        if let Some(m) = self.moves.lock().unwrap().get_mut(handle) {
            m.new_pane = Some(new_pane.clone());
        }
        self.step(
            handle,
            format!(
                "@{handle} lives in the node now: pane {new_pane} of herdr session {} ({state}), where core wakes it",
                self.sessions.herdr_session()
            ),
        );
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
        if let Err(e) = self.waker.plan_move(&spec).await {
            return Err(failed(format!("nothing was moved: {e}")));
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
        self.step(handle, format!("resuming it in the node's herdr session {}", self.sessions.herdr_session()));
        match self.waker.start_moved(&spec).await {
            Ok((new_pane, state)) => {
                if let Some(m) = self.moves.lock().unwrap().get_mut(handle) {
                    m.new_pane = Some(new_pane.clone());
                }
                self.step(
                    handle,
                    format!(
                        "@{handle} lives in the node now: pane {new_pane} of herdr session {} ({state}), where core wakes it",
                        self.sessions.herdr_session()
                    ),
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

    /// What's typed in the pane's prompt box ("" for nothing); None when its screen can't be read or shows none.
    async fn typed(&self, herdr: &Client, pane: &str) -> Option<String> {
        let screen = herdr.pane_read(&PaneRead::new(pane, ReadSource::Visible)).await.ok()?.text;
        prompt_box(&screen)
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
    }
}
