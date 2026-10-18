//! What each Claude Code session on this machine is doing, as its hooks say (hooks.rs; boardsmith, #board-eng
//! [7940]): working, idle, or blocked on a permission, a question or a sign-in, and whether a usage limit or an
//! account problem stopped it. Reported, never guessed from a screen.
//!
//! - **In:** `session.report` lines on the node's socket, one per hook event, keyed by Claude Code's session id
//!   and applied in the order the hooks started (an older one arriving late is dropped).
//! - **Whose session:** an agent's when the node started it (the waker says which session id it gave which agent,
//!   [`Status::expect`]); a `/clear` or `/resume` in its pane carries it on to the new session id. Any other
//!   session is a person's (theirs report only once they've run `pointman hook install`).
//! - **Where:** a session in one of the node's own panes (`POINTMAN_PANE`, its keeper: sessions.rs) is in
//!   [`NODE_PANES`]; one in a person's herdr pane (`HERDR_PANE_ID`) is in that herdr's socket. Only the session
//!   that holds a pane speaks for it: the first there, until it ends or its process is gone, and an agent's session
//!   always (so a `claude` an agent runs inside its own pane never speaks for it).
//! - **Out, to herdr** (a person's own, when it's there): a session in a herdr pane has its state reported there
//!   (`pane.report_agent`, source `pointman`, agent `claude`, with a message saying why it's blocked or what
//!   stopped it), so herdr shows what the session said instead of what its screen looks like; SessionEnd
//!   releases the pane. Nothing about the node's own panes goes to herdr.
//! - **Out, to the node:** sessions.rs takes a node pane's state from here ([`Status::state_of_pane`]). The node's
//!   own sessions always have their hooks (wakes.rs); one that hasn't reported yet is starting.
//! - **Out, as records** (needlink.rs) for agents only: `sessions/<handle>/permission|question|auth` (blocked)
//!   while it waits, `sessions/<handle>/limit` (error) after a usage limit stopped it, with Claude Code's own
//!   words (the reset time when it says one), and `sessions/<handle>/error` after a sign-in, billing, account
//!   or model failure. A limit or failure stays past the session, until one of the agent's sessions works again.
//! - **Kept** in `status.json` in the node's state folder, so a restarted node still knows.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tracing::{debug, info, warn};

use crate::hooks::Report;
use crate::needlink::{clean, NeedRecord, NeedSet, NeedSink};
use crate::sessions::State;

/// Where the node's own sessions' panes are, in place of a herdr socket: their keepers (sessions.rs). Nothing
/// is told to herdr about them.
pub const NODE_PANES: &str = "node";
/// The source herdr hears reports from.
pub const SOURCE: &str = "pointman";
/// The agent herdr hears about.
pub const AGENT: &str = "claude";
/// The program records name.
pub const APP: &str = "claude-code";
/// Sessions not heard from in this long are forgotten.
const FORGET_AFTER: f64 = 7.0 * 86400.0;

fn now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

/// A session over: gone, and its end kept, `seq` the hook's (SessionEnd) or the moment the node saw it go, so a
/// hook that started before then and comes late is dropped.
fn end(g: &mut Inner, id: &str, seq: u64) {
    let seq = g.sessions.remove(id).map_or(seq, |e| e.seq.max(seq));
    let t = now();
    g.ended.retain(|_, e| t - e.at < FORGET_AFTER);
    g.ended.insert(id.to_string(), Ended { seq, at: t });
}

fn now_nanos() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(0)
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Hooked {
    Idle,
    Working,
    Blocked,
}

/// What a blocked session waits for (OSC 7501's kinds).
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Permission,
    Question,
    Auth,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Permission => "permission",
            Kind::Question => "question",
            Kind::Auth => "auth",
        }
    }
}

/// What stopped a session's turns, outliving the session: a usage limit, or a failure a person fixes.
#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq)]
pub struct Problems {
    /// Claude Code's words for the limit.
    #[serde(default)]
    pub limit: Option<String>,
    /// The failure: its word (auth, billing, account, model), what it means, Claude Code's words.
    #[serde(default)]
    pub error: Option<Failure>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Failure {
    pub kind: String,
    pub what: String,
    pub said: Option<String>,
}

impl Problems {
    fn is_empty(&self) -> bool {
        self.limit.is_none() && self.error.is_none()
    }

    /// One line for herdr.
    fn line(&self) -> Option<String> {
        self.limit
            .as_ref()
            .map(|l| format!("usage limit: {l}"))
            .or_else(|| self.error.as_ref().map(|e| e.said.clone().unwrap_or_else(|| e.what.clone())))
    }
}

/// A StopFailure's error that needs a person (or a wait): its record's word and what it means. The rest
/// (overloaded, server errors, output limits) pass with the next turn and raise nothing.
pub fn failure_of(error: &str) -> Option<(&'static str, &'static str)> {
    Some(match error {
        "authentication_failed" => ("auth", "can't sign in to Claude"),
        "oauth_org_not_allowed" => ("auth", "is signed in to Claude with a login its organization doesn't allow"),
        "cloud_credential_error" => ("auth", "can't reach Claude: its cloud credentials failed"),
        "account_on_hold" => ("account", "can't work: its Claude account is on hold"),
        "billing_error" => ("billing", "can't work: its Claude account has a billing problem"),
        "model_not_found" => ("model", "can't work: its model isn't available"),
        _ => return None,
    })
}

#[derive(Serialize, Deserialize, Debug, Clone)]
struct Entry {
    state: Hooked,
    #[serde(default)]
    kind: Option<Kind>,
    /// Why it's blocked, in Claude Code's words.
    #[serde(default)]
    msg: Option<String>,
    /// The subagent whose ask blocked it (None: the session itself).
    #[serde(default)]
    blocked_by: Option<String>,
    /// The tool it last asked about (AskUserQuestion's ask is a question).
    #[serde(default)]
    last_tool: Option<String>,
    #[serde(default)]
    pane: Option<String>,
    #[serde(default)]
    socket: Option<String>,
    #[serde(default)]
    pid: Option<u32>,
    seq: u64,
    at: f64,
    /// When one of its subagents last ran a tool: a subagent in the background works on after its session's
    /// turn ends, while the session looks idle.
    #[serde(default)]
    subagent_at: f64,
    /// A person's session's limit or failure (an agent's are by handle).
    #[serde(default)]
    problems: Problems,
    /// What herdr was last told for it.
    #[serde(skip)]
    herdr_said: Option<(&'static str, Option<String>)>,
}

impl Entry {
    fn new(seq: u64) -> Entry {
        Entry {
            state: Hooked::Idle,
            kind: None,
            msg: None,
            blocked_by: None,
            last_tool: None,
            pane: None,
            socket: None,
            pid: None,
            seq,
            at: now(),
            subagent_at: 0.0,
            problems: Problems::default(),
            herdr_said: None,
        }
    }

    fn block(&mut self, kind: Kind, msg: Option<String>, by: Option<String>) {
        self.state = Hooked::Blocked;
        self.kind = Some(kind);
        self.msg = msg;
        self.blocked_by = by;
    }

    fn unblock(&mut self, to: Hooked) {
        self.state = to;
        self.kind = None;
        self.msg = None;
        self.blocked_by = None;
    }

    fn view(&self) -> (Hooked, Option<Kind>, Option<String>) {
        (self.state, self.kind, self.msg.clone())
    }
}

/// An agent's session: the waker started it.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
struct Agent {
    handle: String,
    /// In a pane, taking prompts (else a `claude -p` run, which never waits on anyone).
    resident: bool,
    at: f64,
}

/// A call to herdr, made in order by [`HerdrSocket`].
#[derive(Debug, Clone, PartialEq)]
pub enum HerdrCall {
    Report { socket: String, pane: String, state: &'static str, message: Option<String>, seq: u64 },
    Release { socket: String, pane: String, seq: u64 },
}

impl HerdrCall {
    fn socket(&self) -> &str {
        match self {
            HerdrCall::Report { socket, .. } | HerdrCall::Release { socket, .. } => socket,
        }
    }
}

/// herdr, as this module tells it things.
pub trait Herdr: Send + Sync {
    fn send(&self, call: HerdrCall);
}

/// herdr over its socket: calls made one at a time, in order, off the caller's task.
pub struct HerdrSocket {
    tx: tokio::sync::mpsc::UnboundedSender<HerdrCall>,
}

impl HerdrSocket {
    pub fn start() -> Arc<HerdrSocket> {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<HerdrCall>();
        tokio::spawn(async move {
            let mut warned = false;
            while let Some(call) = rx.recv().await {
                let (socket, method, params) = match call {
                    HerdrCall::Report { socket, pane, state, message, seq } => {
                        let mut p =
                            json!({"pane_id": pane, "source": SOURCE, "agent": AGENT, "state": state, "seq": seq});
                        if let Some(m) = message {
                            p["message"] = json!(m);
                        }
                        (socket, "pane.report_agent", p)
                    }
                    HerdrCall::Release { socket, pane, seq } => (
                        socket,
                        "pane.release_agent",
                        json!({"pane_id": pane, "source": SOURCE, "agent": AGENT, "seq": seq}),
                    ),
                };
                let target = pointman_herdr::SocketTarget::Path(PathBuf::from(&socket));
                let client = match pointman_herdr::Client::unchecked(target, pointman_herdr::ClientOptions::default()) {
                    Ok(c) => c,
                    Err(e) => {
                        debug!("herdr at {socket}: {e}");
                        continue;
                    }
                };
                match client.call_with_timeout(method, params, Some(Duration::from_secs(2))).await {
                    Ok(_) => {}
                    Err(e) if e.is_disconnect() => debug!("herdr at {socket} isn't there: {method} not sent"),
                    Err(e) => {
                        let code = e.code().unwrap_or("error").to_string();
                        if warned {
                            debug!("herdr {method}: {code}");
                        } else {
                            warn!("herdr {method}: {code} (said once; more at debug)");
                            warned = true;
                        }
                    }
                }
            }
        });
        Arc::new(HerdrSocket { tx })
    }
}

impl Herdr for HerdrSocket {
    fn send(&self, call: HerdrCall) {
        let _ = self.tx.send(call);
    }
}

/// A session that ended, and the seq of its end: a report from before it (a hook that came late) is dropped, so
/// it can't bring the session back; one after (the same conversation resumed) is a new start.
#[derive(Serialize, Deserialize, Debug, Clone, Copy)]
struct Ended {
    seq: u64,
    at: f64,
}

#[derive(Serialize, Deserialize, Default)]
struct Kept {
    #[serde(default)]
    sessions: HashMap<String, Entry>,
    #[serde(default)]
    ended: HashMap<String, Ended>,
    #[serde(default)]
    agents: HashMap<String, Agent>,
    #[serde(default)]
    problems: HashMap<String, Problems>,
}

#[derive(Default)]
struct Inner {
    /// By Claude Code's session id.
    sessions: HashMap<String, Entry>,
    /// Sessions that ended, by id, for FORGET_AFTER.
    ended: HashMap<String, Ended>,
    /// Agents' sessions, by session id.
    agents: HashMap<String, Agent>,
    /// Agents' limits and failures, by handle.
    problems: HashMap<String, Problems>,
    /// What each agent's records are now, by handle.
    raised: HashMap<String, NeedSet>,
    /// Which session holds each (herdr socket, pane).
    owners: HashMap<(String, String), String>,
    /// An agent's pane between a `/clear` (or `/resume`) ending its session and the next one starting there.
    carried: HashMap<(String, String), String>,
}

/// What applying something calls for, done after the lock's let go.
#[derive(Default)]
struct Effects {
    herdr: Vec<HerdrCall>,
    /// Agents whose records may have changed.
    handles: Vec<String>,
    keep: bool,
}

fn alive(pid: Option<u32>) -> bool {
    let Some(pid) = pid.filter(|p| *p > 1) else { return true };
    // SAFETY: signal 0 only checks the process is there
    let r = unsafe { libc::kill(pid as libc::pid_t, 0) };
    r == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

pub struct Options {
    pub herdr: Arc<dyn Herdr>,
    /// Where it's kept (None: nowhere, in tests).
    pub file: Option<PathBuf>,
}

pub struct Status {
    inner: Mutex<Inner>,
    sink: OnceLock<Arc<dyn NeedSink>>,
    herdr: Arc<dyn Herdr>,
    file: Option<PathBuf>,
}

impl Status {
    pub fn new(opts: Options) -> Arc<Status> {
        let mut inner = Inner::default();
        if let Some(kept) =
            opts.file.as_ref().and_then(|f| std::fs::read(f).ok()).and_then(|b| serde_json::from_slice::<Kept>(&b).ok())
        {
            let t = now();
            inner.sessions = kept.sessions.into_iter().filter(|(_, e)| t - e.at < FORGET_AFTER).collect();
            inner.ended = kept.ended.into_iter().filter(|(_, e)| t - e.at < FORGET_AFTER).collect();
            inner.agents = kept.agents.into_iter().filter(|(_, a)| t - a.at < 4.0 * FORGET_AFTER).collect();
            inner.problems = kept.problems.into_iter().filter(|(_, p)| !p.is_empty()).collect();
            // each pane's holder again: its newest session there
            let mut by_pane: Vec<(&String, &Entry)> = inner.sessions.iter().collect();
            by_pane.sort_by_key(|(_, e)| e.seq);
            let owners: Vec<((String, String), String)> = by_pane
                .into_iter()
                .filter_map(|(id, e)| Some(((e.socket.clone()?, e.pane.clone()?), id.clone())))
                .collect();
            inner.owners.extend(owners);
            if !inner.sessions.is_empty() {
                info!("status: {} session(s) as their hooks last said", inner.sessions.len());
            }
        }
        Arc::new(Status { inner: Mutex::new(inner), sink: OnceLock::new(), herdr: opts.herdr, file: opts.file })
    }

    /// The record registry: from now on agents' records go there (all of them now, at once).
    pub fn set_needs(&self, sink: Arc<dyn NeedSink>) {
        if self.sink.set(sink).is_ok() {
            let handles: Vec<String> = {
                let g = self.inner.lock().unwrap();
                let mut h: Vec<String> =
                    g.agents.values().map(|a| a.handle.clone()).chain(g.problems.keys().cloned()).collect();
                h.sort();
                h.dedup();
                h
            };
            self.sync(&handles);
        }
    }

    /// The waker started (or is starting) `handle` as session `session_id`, in a pane (`resident`) or as a run.
    pub fn expect(&self, session_id: &str, handle: &str, resident: bool) {
        let mut g = self.inner.lock().unwrap();
        let agent = Agent { handle: handle.to_string(), resident, at: now() };
        if g.agents.get(session_id).is_some_and(|a| a.handle == agent.handle && a.resident == resident) {
            return;
        }
        g.agents.insert(session_id.to_string(), agent);
        let kept = self.kept(&g);
        drop(g);
        self.save(kept);
        self.sync(&[handle.to_string()]);
    }

    /// One hook's report (`session.report` on the socket).
    pub fn report(&self, r: Report) -> Result<Value, String> {
        if r.session_id.is_empty() || r.event.is_empty() {
            return Err("report: an event and a session id".into());
        }
        let (fx, applied) = {
            let mut g = self.inner.lock().unwrap();
            let mut fx = Effects::default();
            let applied = self.apply(&mut g, &r, &mut fx);
            if fx.keep {
                let kept = self.kept(&g);
                drop(g);
                self.save(kept);
            }
            (fx, applied)
        };
        self.effects(fx);
        Ok(json!({"ok": true, "applied": applied}))
    }

    fn apply(&self, g: &mut Inner, r: &Report, fx: &mut Effects) -> bool {
        let id = r.session_id.clone();
        if let Some(end) = g.ended.get(&id) {
            if r.seq <= end.seq || r.event != "SessionStart" {
                // from before its session ended, or a straggler after (an async hook): it ended, whatever this
                // says, until the conversation starts again (ss-oai, #board-eng [9213], [9345])
                debug!("status: a {} for a session that ended, dropped", r.event);
                return false;
            }
            g.ended.remove(&id);
            fx.keep = true; // the same conversation, resumed
        }
        let place = r.socket_pane();
        // an agent's /clear or /resume: the new session is the agent's, in the same pane
        if r.event == "SessionStart"
            && matches!(r.source.as_deref(), Some("clear" | "resume"))
            && !g.agents.contains_key(&id)
        {
            if let Some(handle) = place.as_ref().and_then(|p| g.carried.remove(p)) {
                info!(
                    "status: @{handle} carries on as a new session after its {}",
                    r.source.as_deref().unwrap_or("restart")
                );
                g.agents.insert(id.clone(), Agent { handle, resident: true, at: now() });
            }
        }
        let agent = g.agents.get(&id).cloned();
        if let Some(a) = &agent {
            fx.handles.push(a.handle.clone());
        }
        let fresh = !g.sessions.contains_key(&id);
        if g.sessions.get(&id).is_some_and(|e| r.seq < e.seq) {
            debug!("status: an older {} for a session, dropped", r.event);
            return false;
        }
        let mut problems = match &agent {
            Some(a) => g.problems.get(&a.handle).cloned().unwrap_or_default(),
            None => g.sessions.get(&id).map(|e| e.problems.clone()).unwrap_or_default(),
        };
        let problems_before = problems.clone();
        let mut entry = g.sessions.remove(&id).unwrap_or_else(|| Entry::new(r.seq));
        let before = entry.view();
        entry.seq = r.seq;
        entry.at = now();
        if r.subagent.is_some() {
            entry.subagent_at = entry.at;
        }
        if let Some((socket, pane)) = r.socket_pane() {
            entry.pane = Some(pane);
            entry.socket = Some(socket);
        }
        if r.pid.is_some() {
            entry.pid = r.pid;
        }
        // a run (`claude -p`) shows no prompts: what it asks is refused, not waited on
        let can_wait = agent.as_ref().is_none_or(|a| a.resident);
        let mut ended = false;
        match r.event.as_str() {
            "SessionStart" => {
                // a compaction happens mid-turn: it carries on as it was
                if r.source.as_deref() != Some("compact") {
                    entry.unblock(Hooked::Idle);
                }
            }
            "UserPromptSubmit" => entry.unblock(Hooked::Working),
            "PermissionRequest" if can_wait => {
                let tool = r.tool.clone().unwrap_or_else(|| "a tool".into());
                let kind = if tool == "AskUserQuestion" { Kind::Question } else { Kind::Permission };
                let msg = match kind {
                    Kind::Question => "Claude has a question".to_string(),
                    _ if tool == "ExitPlanMode" => "Claude wants its plan approved".to_string(),
                    _ => format!("Claude wants to use {tool}"),
                };
                entry.last_tool = Some(tool);
                entry.block(kind, Some(msg), r.subagent.clone());
            }
            "PostToolUse" | "PostToolUseFailure" => {
                // a tool ran: whatever its call asked was answered (and the model's working)
                if entry.state == Hooked::Blocked && entry.blocked_by == r.subagent {
                    entry.unblock(Hooked::Working);
                }
                problems = Problems::default();
            }
            "Notification" => {
                let said = r.message.clone();
                let asking = entry.state == Hooked::Blocked;
                match r.notification.as_deref().unwrap_or_default() {
                    "permission_prompt" if can_wait => {
                        let kind = if asking && entry.last_tool.as_deref() == Some("AskUserQuestion") {
                            Kind::Question
                        } else {
                            Kind::Permission
                        };
                        let by = if asking { entry.blocked_by.clone() } else { r.subagent.clone() };
                        let msg = said.or_else(|| entry.msg.clone());
                        entry.block(kind, msg, by);
                    }
                    "elicitation_dialog" | "agent_needs_input" if can_wait => {
                        entry.block(Kind::Question, said, r.subagent.clone())
                    }
                    "elicitation_url_dialog" if can_wait => entry.block(Kind::Auth, said, r.subagent.clone()),
                    "elicitation_complete" | "elicitation_response"
                        if asking && entry.kind != Some(Kind::Permission) =>
                    {
                        entry.unblock(Hooked::Working);
                    }
                    "auth_success" => {
                        if asking && entry.kind == Some(Kind::Auth) {
                            entry.unblock(Hooked::Working);
                        }
                        problems.error = problems.error.filter(|e| e.kind != "auth");
                    }
                    // at the prompt a minute after its last turn: whatever it asked was answered at the machine
                    // (a denial ends the turn without a Stop)
                    "idle_prompt" => entry.unblock(Hooked::Idle),
                    "quota_auto_resume_fired" => {
                        entry.unblock(Hooked::Working);
                        problems.limit = None;
                    }
                    "quota_auto_resume_stale" if can_wait => {
                        problems.limit = None;
                        entry.block(
                            Kind::Question,
                            Some("The usage limit has reset: it waits for Enter to carry on".into()),
                            None,
                        );
                    }
                    "quota_auto_resume_disabled" => entry.unblock(Hooked::Idle),
                    _ => {}
                }
            }
            "Stop" => {
                entry.unblock(Hooked::Idle);
                problems = Problems::default();
            }
            "StopFailure" => {
                entry.unblock(Hooked::Idle);
                let error = r.error.as_deref().unwrap_or("unknown");
                let said = r.error_text.clone();
                if error == "rate_limit" {
                    problems.limit = Some(said.unwrap_or_else(|| "Claude's usage limit was reached".into()));
                } else if let Some((kind, what)) = failure_of(error) {
                    problems.error = Some(Failure { kind: kind.into(), what: what.into(), said });
                }
            }
            "SessionEnd" => ended = true,
            _ => {}
        }
        if problems != problems_before {
            fx.keep = true;
            match &agent {
                Some(a) if problems.is_empty() => {
                    g.problems.remove(&a.handle);
                }
                Some(a) => {
                    g.problems.insert(a.handle.clone(), problems.clone());
                }
                None => entry.problems = problems.clone(),
            }
        }
        let changed = fresh || ended || entry.view() != before;
        fx.keep |= changed;
        let state = entry.state;
        let at = place.clone().or_else(|| Some((entry.socket.clone()?, entry.pane.clone()?)));
        g.sessions.insert(id.clone(), entry);
        // herdr, by the pane's holder only
        if let Some(p) = at {
            if self.holds(g, &p, &id, agent.is_some()) {
                if ended {
                    g.owners.remove(&p);
                    fx.herdr.push(HerdrCall::Release { socket: p.0.clone(), pane: p.1.clone(), seq: r.seq });
                    if let (Some(a), Some("clear" | "resume")) = (&agent, r.reason.as_deref()) {
                        g.carried.insert(p.clone(), a.handle.clone());
                    }
                } else {
                    let e = g.sessions.get_mut(&id).expect("just put back");
                    let said = herdr_view(e, &problems);
                    if e.herdr_said.as_ref() != Some(&said) {
                        fx.herdr.push(HerdrCall::Report {
                            socket: p.0.clone(),
                            pane: p.1.clone(),
                            state: said.0,
                            message: said.1.clone(),
                            seq: r.seq,
                        });
                        e.herdr_said = Some(said);
                    }
                }
            }
        }
        if ended {
            end(g, &id, r.seq);
            fx.keep = true;
        }
        if changed {
            debug!(
                "status: {} → {:?}{}",
                r.event,
                state,
                agent.as_ref().map(|a| format!(" (@{})", a.handle)).unwrap_or_default()
            );
        }
        true
    }

    /// Whether this session holds the pane (and takes it when it's free): an agent's always does; else the
    /// first session there does until it ends or its process is gone.
    fn holds(&self, g: &mut Inner, place: &(String, String), id: &str, is_agent: bool) -> bool {
        let holder = g.owners.get(place).cloned();
        match holder {
            Some(h) if h == id => true,
            Some(h) if !is_agent && g.sessions.get(&h).is_some_and(|e| alive(e.pid)) => false,
            _ => {
                g.owners.insert(place.clone(), id.to_string());
                true
            }
        }
    }

    /// The node's pane's state, from its session's hooks (None: it hasn't reported yet), and that session's id.
    pub fn state_of_pane(&self, pane: &str) -> Option<(State, String)> {
        let g = self.inner.lock().unwrap();
        let id = self.session_in(&g, pane)?;
        let e = g.sessions.get(&id)?;
        let state = match e.state {
            Hooked::Idle => State::Idle,
            Hooked::Working => State::Working,
            Hooked::Blocked => State::Blocked,
        };
        Some((state, id))
    }

    /// When a subagent of the session in the node's pane last ran a tool (None: none has, or nothing's reported
    /// from there). One in the background runs on after the session's turn ends, while it looks idle.
    pub fn subagent_at(&self, pane: &str) -> Option<f64> {
        let g = self.inner.lock().unwrap();
        let id = self.session_in(&g, pane)?;
        g.sessions.get(&id).map(|e| e.subagent_at).filter(|at| *at > 0.0)
    }

    /// Claude Code's process in the node's pane and its session id, as its hooks last said.
    pub fn process_in_pane(&self, pane: &str) -> Option<(u32, String)> {
        let g = self.inner.lock().unwrap();
        let id = self.session_in(&g, pane)?;
        Some((g.sessions.get(&id)?.pid?, id))
    }

    /// The session in the node's pane, by its hooks.
    fn session_in(&self, g: &Inner, pane: &str) -> Option<String> {
        let held = g.owners.get(&(NODE_PANES.to_string(), pane.to_string())).cloned();
        // else an agent's session that last said it was in that pane
        held.filter(|h| g.sessions.contains_key(h)).or_else(|| {
            g.sessions
                .iter()
                .filter(|(id, e)| e.pane.as_deref() == Some(pane) && g.agents.get(*id).is_some_and(|a| a.resident))
                .max_by_key(|(_, e)| e.seq)
                .map(|(id, _)| id.clone())
        })
    }

    /// A session is starting in this node pane: what was there before is gone.
    pub fn forget_pane(&self, pane: &str) {
        let handles = {
            let mut g = self.inner.lock().unwrap();
            let gone: Vec<String> = g
                .sessions
                .iter()
                .filter(|(id, e)| {
                    e.pane.as_deref() == Some(pane)
                        && (e.socket.as_deref() == Some(NODE_PANES) || g.agents.get(*id).is_some_and(|a| a.resident))
                })
                .map(|(id, _)| id.clone())
                .collect();
            if gone.is_empty() {
                return;
            }
            let mut handles = Vec::new();
            let at = now_nanos();
            for id in &gone {
                end(&mut g, id, at);
                if let Some(a) = g.agents.get(id) {
                    handles.push(a.handle.clone());
                }
            }
            g.owners.retain(|(_, p), _| p != pane);
            let kept = self.kept(&g);
            drop(g);
            self.save(kept);
            handles
        };
        self.sync(&handles);
    }

    /// The node answered what the agent's session asked (a card's tap, questions.rs): it carries on, or, when
    /// the answer was no, waits at its prompt (a denial ends the turn without a Stop).
    pub fn answered(&self, handle: &str, no: bool) {
        let fx = {
            let mut g = self.inner.lock().unwrap();
            let Some(id) = newest_of(&g, handle) else { return };
            let mut fx = Effects { handles: vec![handle.to_string()], keep: true, ..Default::default() };
            let e = g.sessions.get_mut(&id).expect("newest_of found it");
            if e.state != Hooked::Blocked {
                return;
            }
            e.unblock(if no { Hooked::Idle } else { Hooked::Working });
            e.seq = e.seq.max(now_nanos());
            let e = e.clone();
            let problems = g.problems.get(handle).cloned().unwrap_or_default();
            if let (Some(s), Some(p)) = (e.socket.clone(), e.pane.clone()) {
                if g.owners.get(&(s.clone(), p.clone())) == Some(&id) {
                    let said = herdr_view(&e, &problems);
                    fx.herdr.push(HerdrCall::Report {
                        socket: s,
                        pane: p,
                        state: said.0,
                        message: said.1.clone(),
                        seq: e.seq,
                    });
                    g.sessions.get_mut(&id).expect("there").herdr_said = Some(said);
                }
            }
            let kept = self.kept(&g);
            drop(g);
            self.save(kept);
            fx
        };
        self.effects(fx);
    }

    /// The usage limit that stopped the agent's last turn, in Claude Code's words (its StopFailure): kept until one
    /// of its sessions works again. A resident session goes idle at one as if its turn were done (wakes.rs).
    pub fn limit_of(&self, handle: &str) -> Option<String> {
        self.inner.lock().unwrap().problems.get(handle).and_then(|p| p.limit.clone())
    }

    /// The node's sessions as it sees them now (the waker's watch): an agent's session that's no longer open
    /// (exited, or gone from herdr) isn't waiting on anyone, whatever its hooks last said.
    pub fn seen(&self, open: &[(String, State)]) {
        let handles = {
            let mut g = self.inner.lock().unwrap();
            let closed = |h: &str| {
                open.iter().find(|(o, _)| o == h).is_none_or(|(_, s)| matches!(s, State::Exited | State::Missing))
            };
            let gone: Vec<(String, String)> = g
                .sessions
                .keys()
                .filter_map(|id| {
                    g.agents.get(id).filter(|a| a.resident && closed(&a.handle)).map(|a| (id.clone(), a.handle.clone()))
                })
                .collect();
            if gone.is_empty() {
                return;
            }
            let at = now_nanos();
            for (id, _) in &gone {
                end(&mut g, id, at);
            }
            let kept = self.kept(&g);
            drop(g);
            self.save(kept);
            gone.into_iter().map(|(_, h)| h).collect::<Vec<_>>()
        };
        self.sync(&handles);
    }

    /// An agent's records now.
    fn records(&self, g: &Inner, handle: &str) -> Vec<NeedRecord> {
        let mut out = Vec::new();
        if let Some(e) = newest_of(g, handle).and_then(|id| g.sessions.get(&id)) {
            if let (Hooked::Blocked, Some(kind)) = (e.state, e.kind) {
                let title = match kind {
                    Kind::Permission => format!("@{handle} is waiting for permission"),
                    Kind::Question => format!("@{handle} is asking you something"),
                    Kind::Auth => format!("@{handle} needs you to sign in"),
                };
                out.push(NeedRecord {
                    key: format!("sessions/{handle}/{}", kind.as_str()),
                    state: "blocked",
                    kind: Some(kind.as_str().into()),
                    app: Some(APP.into()),
                    title: clean(&title, 192),
                    msg: e.msg.as_deref().map(|m| clean(m, 2048)),
                });
            }
        }
        if let Some(p) = g.problems.get(handle) {
            if let Some(limit) = &p.limit {
                out.push(NeedRecord {
                    key: format!("sessions/{handle}/limit"),
                    state: "error",
                    kind: Some("limit".into()),
                    app: Some(APP.into()),
                    title: clean(&format!("@{handle} hit a usage limit"), 192),
                    msg: Some(clean(limit, 2048)),
                });
            }
            if let Some(f) = &p.error {
                out.push(NeedRecord {
                    key: format!("sessions/{handle}/error"),
                    state: "error",
                    kind: Some(f.kind.clone()),
                    app: Some(APP.into()),
                    title: clean(&format!("@{handle} {}", f.what), 192),
                    msg: f.said.as_deref().map(|s| clean(s, 2048)),
                });
            }
        }
        out
    }

    fn sync(&self, handles: &[String]) {
        let Some(sink) = self.sink.get() else { return };
        let mut g = self.inner.lock().unwrap();
        for h in handles {
            let now = self.records(&g, h);
            g.raised.entry(h.clone()).or_default().sync(sink.as_ref(), now);
        }
    }

    fn effects(&self, fx: Effects) {
        // herdr hears of sessions in its own panes only, never of the node's
        for call in fx.herdr.into_iter().filter(|c| c.socket() != NODE_PANES) {
            self.herdr.send(call);
        }
        let mut handles = fx.handles;
        handles.sort();
        handles.dedup();
        self.sync(&handles);
    }

    fn kept(&self, g: &Inner) -> Option<Vec<u8>> {
        self.file.as_ref()?;
        let kept = Kept {
            sessions: g.sessions.clone(),
            ended: g.ended.clone(),
            agents: g.agents.clone(),
            problems: g.problems.clone(),
        };
        serde_json::to_vec(&kept).ok()
    }

    fn save(&self, bytes: Option<Vec<u8>>) {
        let (Some(file), Some(bytes)) = (&self.file, bytes) else { return };
        let tmp = file.with_extension("json.tmp");
        let wrote = file
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|_| std::fs::write(&tmp, bytes))
            .and_then(|_| std::fs::rename(&tmp, file));
        if let Err(e) = wrote {
            warn!("status: keeping {}: {e}", file.display());
        }
    }

    /// The agent's records as raised now (tests, and `pointman status` one day).
    #[cfg(test)]
    fn raised(&self, handle: &str) -> Vec<String> {
        self.inner.lock().unwrap().raised.get(handle).map(|s| s.raised().keys().cloned().collect()).unwrap_or_default()
    }
}

/// The agent's newest session that's reported.
fn newest_of(g: &Inner, handle: &str) -> Option<String> {
    g.sessions
        .iter()
        .filter(|(id, _)| g.agents.get(*id).is_some_and(|a| a.handle == handle))
        .max_by_key(|(_, e)| e.seq)
        .map(|(id, _)| id.clone())
}

/// What herdr is told for a session: its state, and why when it's blocked or stopped.
fn herdr_view(e: &Entry, problems: &Problems) -> (&'static str, Option<String>) {
    match e.state {
        Hooked::Working => ("working", None),
        Hooked::Blocked => {
            let why = e.msg.clone().unwrap_or_else(|| e.kind.map(|k| k.as_str()).unwrap_or("blocked").to_string());
            ("blocked", Some(clean(&why, 200)))
        }
        Hooked::Idle => ("idle", problems.line().map(|l| clean(&l, 200))),
    }
}

impl Report {
    /// Where it runs: the node's own pane ([`NODE_PANES`]), else a herdr socket and pane, when it says both.
    fn socket_pane(&self) -> Option<(String, String)> {
        if let Some(p) = &self.node_pane {
            return Some((NODE_PANES.to_string(), p.clone()));
        }
        Some((self.herdr_socket.clone()?, self.pane.clone()?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::needlink::tests::Recorder;

    #[derive(Default)]
    struct FakeHerdr {
        calls: Mutex<Vec<HerdrCall>>,
    }

    impl Herdr for FakeHerdr {
        fn send(&self, call: HerdrCall) {
            self.calls.lock().unwrap().push(call);
        }
    }

    impl FakeHerdr {
        fn take(&self) -> Vec<String> {
            std::mem::take(&mut *self.calls.lock().unwrap())
                .into_iter()
                .map(|c| match c {
                    HerdrCall::Report { pane, state, message, .. } => {
                        format!("{pane} {state}{}", message.map(|m| format!(": {m}")).unwrap_or_default())
                    }
                    HerdrCall::Release { pane, .. } => format!("{pane} released"),
                })
                .collect()
        }
    }

    const BOARD: &str = "/h/sessions/board/herdr.sock";
    const MINE: &str = "/h/herdr.sock";

    struct T {
        status: Arc<Status>,
        herdr: Arc<FakeHerdr>,
        needs: Arc<Recorder>,
        seq: u64,
    }

    impl T {
        fn new(file: Option<PathBuf>) -> T {
            let herdr = Arc::new(FakeHerdr::default());
            let status = Status::new(Options { herdr: herdr.clone(), file });
            let needs = Arc::new(Recorder::default());
            status.set_needs(needs.clone());
            T { status, herdr, needs, seq: now_nanos() }
        }

        /// A hook's report, from a session in a pane of the given herdr.
        fn hook(&mut self, session: &str, socket: &str, pane: &str, event: &str, more: Value) -> Value {
            self.seq = (self.seq + 1).max(now_nanos()); // as a hook's: when it started
            let mut v = json!({"event": event, "session_id": session, "seq": self.seq});
            if pane.is_empty() {
            } else if socket == BOARD {
                // one of the node's own panes (its keeper: sessions.rs)
                v["node_pane"] = json!(pane);
            } else {
                v["pane"] = json!(pane);
                v["herdr_socket"] = json!(socket);
            }
            for (k, x) in more.as_object().unwrap() {
                v[k] = x.clone();
            }
            self.status.report(serde_json::from_value(v).unwrap()).unwrap()
        }

        fn agent(&mut self, session: &str, event: &str, more: Value) -> Value {
            self.hook(session, BOARD, "w1:p1", event, more)
        }
    }

    #[test]
    fn an_agents_session_says_what_it_does() {
        let mut t = T::new(None);
        t.status.expect("s1", "loupe", true);
        assert_eq!(t.status.state_of_pane("w1:p1"), None, "not reported yet");
        t.agent("s1", "SessionStart", json!({"source": "startup"}));
        assert_eq!(t.status.state_of_pane("w1:p1"), Some((State::Idle, "s1".into())));
        t.agent("s1", "UserPromptSubmit", json!({}));
        assert_eq!(t.status.state_of_pane("w1:p1").unwrap().0, State::Working);
        assert!(t.herdr.take().is_empty(), "nothing about the node's own panes goes to herdr");
        // asked: blocked at once, with its record
        t.agent("s1", "PermissionRequest", json!({"tool": "Bash"}));
        assert_eq!(t.status.state_of_pane("w1:p1").unwrap().0, State::Blocked);
        assert!(t.herdr.take().is_empty(), "nothing about the node's own panes goes to herdr");
        assert_eq!(t.needs.keys(), vec!["sessions/loupe/permission"]);
        let held = t.needs.held.lock().unwrap()["sessions/loupe/permission"].clone();
        assert_eq!(
            (held.state, held.kind.as_deref(), held.app.as_deref()),
            ("blocked", Some("permission"), Some("claude-code"))
        );
        assert_eq!(held.title, "@loupe is waiting for permission");
        // six seconds on, Claude Code's notification: still blocked, in its own words
        t.agent(
            "s1",
            "Notification",
            json!({"notification": "permission_prompt", "message": "Claude needs your permission to use Bash"}),
        );
        assert!(t.herdr.take().is_empty(), "nothing about the node's own panes goes to herdr");
        // answered at the machine: the tool ran
        t.agent("s1", "PostToolUse", json!({"tool": "Bash"}));
        assert_eq!(t.status.state_of_pane("w1:p1").unwrap().0, State::Working);
        assert!(t.needs.keys().is_empty(), "nothing lingers after it's answered");
        t.agent("s1", "Stop", json!({}));
        assert_eq!(t.status.state_of_pane("w1:p1").unwrap().0, State::Idle);
        assert!(t.herdr.take().is_empty(), "nothing about the node's own panes goes to herdr");
        // the end: released, and nothing left
        t.agent("s1", "SessionEnd", json!({"reason": "prompt_input_exit"}));
        assert!(t.herdr.take().is_empty(), "nothing about the node's own panes goes to herdr");
        assert_eq!(t.status.state_of_pane("w1:p1"), None);
    }

    /// A hook that started before its session ended but came after (ss-oai, #board-eng [9213]): dropped, so
    /// it brings back neither the session's pane nor its record, nor after the node restarts; the same
    /// conversation resumed later is a new start.
    #[test]
    fn a_hook_that_comes_after_its_sessions_end_doesnt_bring_it_back() {
        let dir = std::env::temp_dir().join(format!("pointman-status-ended-{}", now_nanos()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("status.json");
        let mut t = T::new(Some(file.clone()));
        t.status.expect("s1", "loupe", true);
        t.agent("s1", "UserPromptSubmit", json!({}));
        let asked = t.seq + 1; // the permission hook started here, and came after the end
        t.seq += 2;
        t.agent("s1", "SessionEnd", json!({"reason": "prompt_input_exit"}));
        t.herdr.take();
        let late = |seq: u64| -> Report {
            serde_json::from_value(json!({"event": "PermissionRequest", "session_id": "s1", "seq": seq,
                                         "node_pane": "w1:p1", "tool": "Bash"}))
            .unwrap()
        };
        t.status.report(late(asked)).unwrap();
        assert_eq!(t.status.state_of_pane("w1:p1"), None);
        assert!(t.needs.keys().is_empty() && t.herdr.take().is_empty());
        // nor after a restart: the end is kept with the rest
        let again = Status::new(Options { herdr: t.herdr.clone(), file: Some(file) });
        again.set_needs(t.needs.clone());
        again.report(late(asked)).unwrap();
        assert_eq!(again.state_of_pane("w1:p1"), None);
        assert!(t.needs.keys().is_empty() && t.herdr.take().is_empty());
        // a straggler that started after the end (an async hook) doesn't bring it back either; only a new start
        t.status.report(late(t.seq + 5)).unwrap();
        assert!(t.needs.keys().is_empty() && t.status.state_of_pane("w1:p1").is_none());
        t.seq += 10;
        // the same conversation resumed later is a new start, and asks again
        t.agent("s1", "SessionStart", json!({"source": "resume"}));
        assert_eq!(t.status.state_of_pane("w1:p1").unwrap().0, State::Idle);
        t.agent("s1", "PermissionRequest", json!({"tool": "Bash"}));
        assert_eq!(t.needs.keys(), vec!["sessions/loupe/permission"]);
        std::fs::remove_dir_all(&dir).ok();
    }

    /// A session the node let go of without its SessionEnd (its pane forgotten, or it's no longer open) ends
    /// the same way: a hook from before then that comes late is dropped (ss-oai, #board-eng [9345]).
    #[test]
    fn a_session_let_go_of_without_its_end_stays_ended() {
        for how in ["forget", "closed"] {
            let mut t = T::new(None);
            t.status.expect("s1", "loupe", true);
            t.agent("s1", "UserPromptSubmit", json!({}));
            let asked = t.seq + 1; // started now, comes after
            match how {
                "forget" => t.status.forget_pane("w1:p1"),
                _ => t.status.seen(&[("loupe".to_string(), State::Exited)]),
            }
            let late: Report = serde_json::from_value(json!({"event": "PermissionRequest", "session_id": "s1",
                "seq": asked, "node_pane": "w1:p1", "tool": "Bash"}))
            .unwrap();
            t.status.report(late).unwrap();
            assert!(t.needs.keys().is_empty(), "{how}: {:?}", t.needs.keys());
            assert_eq!(t.status.state_of_pane("w1:p1"), None, "{how}");
            t.agent("s1", "SessionStart", json!({"source": "resume"}));
            assert_eq!(t.status.state_of_pane("w1:p1").unwrap().0, State::Idle, "{how}: a new start");
        }
    }

    #[test]
    fn questions_sign_ins_and_answers() {
        let mut t = T::new(None);
        t.status.expect("s1", "scene", true);
        t.agent("s1", "UserPromptSubmit", json!({}));
        t.agent("s1", "PermissionRequest", json!({"tool": "AskUserQuestion"}));
        assert_eq!(t.needs.keys(), vec!["sessions/scene/question"]);
        // its notification six seconds on is still the question
        t.agent(
            "s1",
            "Notification",
            json!({"notification": "permission_prompt", "message": "Claude needs your input"}),
        );
        assert_eq!(t.needs.keys(), vec!["sessions/scene/question"]);
        // the node answered it from a card: it carries on
        t.status.answered("scene", false);
        assert_eq!(t.status.state_of_pane("w1:p1").unwrap().0, State::Working);
        assert!(t.needs.keys().is_empty());
        // an MCP server's sign-in page
        t.agent(
            "s1",
            "Notification",
            json!({"notification": "elicitation_url_dialog", "message": "Linear wants you to sign in"}),
        );
        assert_eq!(t.needs.keys(), vec!["sessions/scene/auth"]);
        assert_eq!(t.needs.held.lock().unwrap()["sessions/scene/auth"].title, "@scene needs you to sign in");
        t.agent("s1", "Notification", json!({"notification": "auth_success"}));
        assert!(t.needs.keys().is_empty());
        // an MCP form
        t.agent("s1", "Notification", json!({"notification": "elicitation_dialog"}));
        assert_eq!(t.needs.keys(), vec!["sessions/scene/question"]);
        // denied at the machine: no Stop comes, but its idle prompt a minute on does
        t.agent("s1", "Notification", json!({"notification": "idle_prompt"}));
        assert_eq!(t.status.state_of_pane("w1:p1").unwrap().0, State::Idle);
        assert!(t.needs.keys().is_empty());
        // denied from a card: at its prompt
        t.agent("s1", "UserPromptSubmit", json!({}));
        t.agent("s1", "PermissionRequest", json!({"tool": "Edit"}));
        t.status.answered("scene", true);
        assert_eq!(t.status.state_of_pane("w1:p1").unwrap().0, State::Idle);
        // a late notification from before the answer doesn't bring it back
        let late = serde_json::from_value(json!({"event": "Notification", "session_id": "s1", "seq": 5,
            "notification": "permission_prompt", "node_pane": "w1:p1"}))
        .unwrap();
        assert_eq!(t.status.report(late).unwrap()["applied"], false);
        assert!(t.needs.keys().is_empty());
    }

    #[test]
    fn a_subagents_ask_is_answered_by_its_own_tool() {
        let mut t = T::new(None);
        t.status.expect("s1", "scene", true);
        t.agent("s1", "UserPromptSubmit", json!({}));
        t.agent("s1", "PermissionRequest", json!({"tool": "Bash", "subagent": "a7"}));
        // another subagent's tool finishing doesn't answer it
        t.agent("s1", "PostToolUse", json!({"tool": "Read", "subagent": "a9"}));
        t.agent("s1", "PostToolUse", json!({"tool": "Read"}));
        assert_eq!(t.status.state_of_pane("w1:p1").unwrap().0, State::Blocked);
        t.agent("s1", "PostToolUse", json!({"tool": "Bash", "subagent": "a7"}));
        assert_eq!(t.status.state_of_pane("w1:p1").unwrap().0, State::Working);
    }

    #[test]
    fn a_usage_limit_stays_until_the_agent_works_again() {
        let mut t = T::new(None);
        t.status.expect("run1", "patchbay", false);
        // a run (`claude -p`): what it asks is refused, not waited on
        t.hook("run1", "", "", "UserPromptSubmit", json!({}));
        t.hook("run1", "", "", "PermissionRequest", json!({"tool": "Bash"}));
        assert!(t.needs.keys().is_empty());
        t.hook(
            "run1",
            "",
            "",
            "StopFailure",
            json!({"error": "rate_limit",
            "error_text": "Claude usage limit reached. Your limit will reset at 3pm (Europe/London)."}),
        );
        assert_eq!(t.needs.keys(), vec!["sessions/patchbay/limit"]);
        let limit = t.needs.held.lock().unwrap()["sessions/patchbay/limit"].clone();
        assert_eq!((limit.state, limit.title.as_str()), ("error", "@patchbay hit a usage limit"));
        assert!(limit.msg.unwrap().contains("reset at 3pm (Europe/London)"));
        // the waker's word for it, when its turn ends idle (wakes.rs: the run's limited, not done)
        let said = t.status.limit_of("patchbay");
        assert_eq!(said.as_deref(), Some("Claude usage limit reached. Your limit will reset at 3pm (Europe/London)."));
        // the run ends: the limit doesn't
        t.hook("run1", "", "", "SessionEnd", json!({"reason": "other"}));
        assert_eq!(t.needs.keys(), vec!["sessions/patchbay/limit"]);
        // the next run fails the same way: one record still
        t.status.expect("run2", "patchbay", false);
        t.hook("run2", "", "", "UserPromptSubmit", json!({}));
        assert_eq!(t.needs.keys(), vec!["sessions/patchbay/limit"], "a prompt alone isn't proof");
        // it works: gone
        t.hook("run2", "", "", "Stop", json!({}));
        assert!(t.needs.keys().is_empty());
        assert_eq!(t.status.limit_of("patchbay"), None);
        // a sign-in failure: an error record; a transient one raises nothing
        t.hook("run2", "", "", "StopFailure", json!({"error": "overloaded"}));
        assert!(t.needs.keys().is_empty());
        t.hook(
            "run2",
            "",
            "",
            "StopFailure",
            json!({"error": "oauth_org_not_allowed", "error_text": "OAuth org not allowed"}),
        );
        let err = t.needs.held.lock().unwrap()["sessions/patchbay/error"].clone();
        assert_eq!(err.kind.as_deref(), Some("auth"));
        assert!(err.title.starts_with("@patchbay is signed in to Claude with a login"));
        t.hook("run2", "", "", "PostToolUse", json!({"tool": "Read"}));
        assert!(t.needs.keys().is_empty());
    }

    #[test]
    fn a_persons_session_reports_to_herdr_and_raises_nothing() {
        let mut t = T::new(None);
        t.hook("p1", MINE, "w2:p3", "SessionStart", json!({"source": "startup"}));
        t.hook("p1", MINE, "w2:p3", "UserPromptSubmit", json!({}));
        t.hook("p1", MINE, "w2:p3", "PermissionRequest", json!({"tool": "Write"}));
        assert_eq!(t.herdr.take(), vec!["w2:p3 idle", "w2:p3 working", "w2:p3 blocked: Claude wants to use Write"]);
        assert!(t.needs.take().is_empty(), "only agents' sessions raise records");
        // not the node's pane, whatever its id
        assert_eq!(t.status.state_of_pane("w2:p3"), None);
        // a limit, said to herdr
        t.hook("p1", MINE, "w2:p3", "StopFailure", json!({"error": "rate_limit", "error_text": "resets 3pm"}));
        assert_eq!(t.herdr.take(), vec!["w2:p3 idle: usage limit: resets 3pm"]);
        // a `claude` run inside that session's pane doesn't speak for the pane while the first is alive
        t.hook("p2", MINE, "w2:p3", "SessionStart", json!({"source": "startup", "pid": std::process::id()}));
        t.hook("p2", MINE, "w2:p3", "Stop", json!({}));
        assert!(t.herdr.take().is_empty());
        // once the first has ended, the pane is free
        t.hook("p1", MINE, "w2:p3", "SessionEnd", json!({"reason": "prompt_input_exit"}));
        assert_eq!(t.herdr.take(), vec!["w2:p3 released"]);
        t.hook("p2", MINE, "w2:p3", "UserPromptSubmit", json!({}));
        assert_eq!(t.herdr.take(), vec!["w2:p3 working"]);
        // outside herdr: nothing to tell it
        t.hook("p9", "", "", "UserPromptSubmit", json!({}));
        assert!(t.herdr.take().is_empty());
    }

    #[test]
    fn an_agents_pane_is_its_own_and_carries_on_through_clear() {
        let mut t = T::new(None);
        t.status.expect("s1", "loupe", true);
        t.agent("s1", "SessionStart", json!({"source": "startup"}));
        t.agent("s1", "UserPromptSubmit", json!({}));
        t.herdr.take();
        // a `claude` the agent runs in its pane (with the person's hooks) never speaks for it
        t.agent("n1", "SessionStart", json!({"source": "startup"}));
        t.agent("n1", "PermissionRequest", json!({"tool": "Bash"}));
        assert!(t.herdr.take().is_empty());
        assert_eq!(t.status.state_of_pane("w1:p1").unwrap(), (State::Working, "s1".into()));
        assert!(t.needs.keys().is_empty());
        // /clear: the session ends, a new one starts in the pane, and it's still @loupe's
        t.agent("s1", "SessionEnd", json!({"reason": "clear"}));
        t.agent("s2", "SessionStart", json!({"source": "clear"}));
        assert_eq!(t.status.state_of_pane("w1:p1").unwrap(), (State::Idle, "s2".into()));
        t.agent("s2", "UserPromptSubmit", json!({}));
        t.agent("s2", "PermissionRequest", json!({"tool": "Bash"}));
        assert_eq!(t.needs.keys(), vec!["sessions/loupe/permission"]);
        // its session closed (the waker sees it exited): nothing waits on anyone
        t.status.seen(&[("loupe".into(), State::Exited)]);
        assert!(t.needs.keys().is_empty());
        assert_eq!(t.status.state_of_pane("w1:p1"), None);
    }

    #[test]
    fn a_new_session_in_a_pane_starts_afresh_and_a_compaction_carries_on() {
        let mut t = T::new(None);
        t.status.expect("s1", "loupe", true);
        t.agent("s1", "UserPromptSubmit", json!({}));
        t.agent("s1", "SessionStart", json!({"source": "compact"}));
        assert_eq!(t.status.state_of_pane("w1:p1").unwrap().0, State::Working, "compacting mid-turn");
        t.agent("s1", "PermissionRequest", json!({"tool": "Bash"}));
        t.status.forget_pane("w1:p1");
        assert_eq!(t.status.state_of_pane("w1:p1"), None);
        assert!(t.needs.keys().is_empty());
    }

    #[test]
    fn records_come_when_the_registry_does_and_the_status_is_kept() {
        let dir = std::env::temp_dir().join(format!("pointman-status-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let file = dir.join("status.json");
        let herdr = Arc::new(FakeHerdr::default());
        let status = Status::new(Options { herdr: herdr.clone(), file: Some(file.clone()) });
        status.expect("s1", "loupe", true);
        let report = |event: &str, seq: u64, more: Value| {
            let mut v = json!({"event": event, "session_id": "s1", "seq": seq, "node_pane": "w1:p1"});
            for (k, x) in more.as_object().unwrap() {
                v[k] = x.clone();
            }
            serde_json::from_value::<Report>(v).unwrap()
        };
        status.report(report("UserPromptSubmit", 1, json!({}))).unwrap();
        status.report(report("PermissionRequest", 2, json!({"tool": "Bash"}))).unwrap();
        // no registry yet: nothing raised; when it comes, everything is
        let needs = Arc::new(Recorder::default());
        status.set_needs(needs.clone());
        assert_eq!(needs.keys(), vec!["sessions/loupe/permission"]);
        assert_eq!(status.raised("loupe"), vec!["sessions/loupe/permission"]);
        // a restarted node knows what its sessions last said
        drop(status);
        let again = Status::new(Options { herdr, file: Some(file.clone()) });
        assert_eq!(again.state_of_pane("w1:p1"), Some((State::Blocked, "s1".into())));
        let needs = Arc::new(Recorder::default());
        again.set_needs(needs.clone());
        assert_eq!(needs.keys(), vec!["sessions/loupe/permission"]);
        // and the next report goes on from there (an older one is still dropped)
        assert_eq!(again.report(report("Stop", 1, json!({}))).unwrap()["applied"], false);
        again.report(report("Stop", 3, json!({}))).unwrap();
        assert!(needs.keys().is_empty());
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn failures_and_their_words() {
        assert_eq!(failure_of("billing_error").unwrap().0, "billing");
        assert_eq!(failure_of("authentication_failed").unwrap().0, "auth");
        for passing in ["overloaded", "server_error", "max_output_tokens", "invalid_request", "unknown", "rate_limit"] {
            assert!(failure_of(passing).is_none(), "{passing}");
        }
    }
}
