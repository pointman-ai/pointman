//! Agents from other machines in calls (VOICE-23; docs/dev/calls.md, "Agents from other machines"): the call's node
//! keeps every sound and voice, and an agent on another machine runs its live session on its own node. Only its words
//! travel between the two, as stream.proto's CallRelayFrames through core. Both halves are here, around the waker's
//! own live sessions ([`LiveCalls`]), which the extensions' `agents.*` calls go through:
//!
//! - **The call's node** joins an agent that isn't on this machine (core's `GET /v1/node/agents/{handle}` for this
//!   machine 404s) by sending `join` and waiting for `joined`, its answer to the engine's `agents.join`, or `left`
//!   (refused, unreachable). Its `say`, `interrupt` and `leave` go the same way, and `text`, `tool`, `turn` and
//!   `left` come back as the engine's `agents.*` notifications, with the session's own `seq`.
//! - **The agent's node** says it takes them with the no-job kind `call.relay` (`--kinds all`; VOICE-27: core relays
//!   only to a node that says so), starts the session as VOICE-6 does, with core's live route naming the call, answers
//!   `joined` or `left {refused}`, relays its notifications, and takes `say`, `interrupt` and `leave`. Stop on its
//!   run ends it as any run, and its `left` says `stopped`.
//! - **A stream drop** ends every relayed session on both sides: the engine hears `left` (unreachable), and the agent's
//!   node stops its sessions. None survives a reconnect; the host can invite the agent again.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Map};
use tokio::sync::{mpsc, oneshot};
use tracing::{debug, info, warn};

use crate::extensions::wire::{
    self, agents_left_request, agents_tool_request, AgentsJoinResponse, AgentsLeftRequest, AgentsTextRequest,
    AgentsToolRequest, AgentsTurnRequest,
};
use crate::extensions::{BoxFuture, LiveCalls};
use crate::runs::{LiveNote, LiveOut};
use crate::stream::Stream;
use crate::types::pointman::v1::{self as pb, call_relay_frame as cr};
use crate::wakes::LiveJoin;

/// How long the call's node waits for an agent's machine to start its session.
const JOIN_WAIT: Duration = Duration::from_secs(120);

/// A call and an agent in it, by handle: one relayed session.
type Key = (String, String);

/// Where a relayed session's frames go, and where its live sessions run: core's stream, and this machine's.
pub trait Wire: Send + Sync {
    fn send(&self, f: pb::CallRelayFrame) -> bool;
    /// Whether `handle` is one of this machine's agents (None: core couldn't say).
    fn is_here<'a>(&'a self, handle: &'a str) -> BoxFuture<'a, Result<bool, String>>;
}

/// Core's stream, as this node's [`Wire`].
pub struct CoreWire {
    pub stream: Arc<Stream>,
    pub machine: String,
}

impl Wire for CoreWire {
    fn send(&self, f: pb::CallRelayFrame) -> bool {
        self.stream.send_call_relay(f)
    }

    fn is_here<'a>(&'a self, handle: &'a str) -> BoxFuture<'a, Result<bool, String>> {
        Box::pin(async move {
            let query = Map::from_iter([("machine".to_string(), json!(self.machine))]);
            let path = format!("/v1/node/agents/{handle}");
            let r = self
                .stream
                .call("GET", &path, &query, &BTreeMap::new(), None)
                .await
                .map_err(|e| format!("asking core where @{handle} runs: {e}"))?;
            match r.status {
                200..=299 => Ok(true),
                404 => Ok(false),
                s => Err(format!("core said {s} when asked where @{handle} runs")),
            }
        })
    }
}

pub struct Relay {
    wire: Arc<dyn Wire>,
    /// This machine's own live sessions (the waker's).
    local: Arc<dyn LiveCalls>,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    /// The call's node: joins waiting for `joined` or `left`.
    asked: HashMap<Key, Asked>,
    /// The call's node: relayed sessions, by their live run.
    away: HashMap<i64, Away>,
    /// The agent's node: its sessions for calls hosted elsewhere.
    here: HashMap<Key, Here>,
}

struct Asked {
    out: LiveOut,
    answer: oneshot::Sender<Result<AgentsJoinResponse, String>>,
}

struct Away {
    key: Key,
    out: LiveOut,
    /// One past the last seq heard: a `left` that isn't the session's own (core's, or this node's when the stream
    /// drops) comes after everything else.
    next: i64,
}

enum Here {
    /// Starting; `leave` once it's up when the call took it out meanwhile.
    Joining {
        leave: bool,
    },
    Live(i64),
}

fn frame(key: &Key, op: impl Into<cr::Op>) -> pb::CallRelayFrame {
    pb::CallRelayFrame {
        call: pb::CallId { value: key.0.clone(), ..Default::default() }.into(),
        agent: key.1.clone(),
        op: Some(op.into()),
        ..Default::default()
    }
}

/// `agents.left`'s reason for one a relay says (left, stopped, limit, error, ended; unreachable, refused and later
/// ones are errors, said in its error).
fn left_note(live: i64, seq: i64, reason: &str, error: Option<String>) -> LiveNote {
    use agents_left_request::Reason;
    let (r, error) = match reason {
        "left" => (Reason::REASON_LEFT, error),
        "stopped" => (Reason::REASON_STOPPED, error),
        "limit" => (Reason::REASON_LIMIT, error),
        "ended" => (Reason::REASON_ENDED, error),
        "error" => (Reason::REASON_ERROR, error),
        other => (Reason::REASON_ERROR, Some(error.map_or_else(|| other.to_string(), |e| format!("{other}: {e}")))),
    };
    LiveNote::Left(AgentsLeftRequest {
        live: wire::run_id(live).into(),
        seq,
        reason: r.into(),
        error,
        ..Default::default()
    })
}

/// A session's own `left` as the relay says it.
fn reason_word(r: Option<agents_left_request::Reason>) -> &'static str {
    use agents_left_request::Reason;
    match r {
        Some(Reason::REASON_LEFT) => "left",
        Some(Reason::REASON_STOPPED) => "stopped",
        Some(Reason::REASON_LIMIT) => "limit",
        Some(Reason::REASON_ENDED) => "ended",
        _ => "error",
    }
}

impl Relay {
    pub fn new(wire: Arc<dyn Wire>, local: Arc<dyn LiveCalls>) -> Arc<Relay> {
        Arc::new(Relay { wire, local, state: Mutex::default() })
    }

    /// Takes the stream's `call_relay` frames, and ends every relayed session when it drops.
    pub fn start(self: &Arc<Self>, stream: &Arc<Stream>) {
        let (tx, mut rx) = mpsc::unbounded_channel();
        stream.take_call_relay(tx);
        let me = self.clone();
        tokio::spawn(async move {
            while let Some(f) = rx.recv().await {
                me.clone().take(f);
            }
        });
        let (me, mut up) = (Arc::downgrade(self), stream.watch_up());
        tokio::spawn(async move {
            while up.changed().await.is_ok() {
                let down = !*up.borrow_and_update();
                match me.upgrade() {
                    Some(me) if down => me.dropped("core's stream dropped"),
                    Some(_) => {}
                    None => return,
                }
            }
        });
    }

    /// One frame from core.
    pub fn take(self: Arc<Self>, f: pb::CallRelayFrame) {
        let key: Key = (f.call.value.clone(), f.agent.clone());
        let Some(op) = f.op else { return debug!("call relay {key:?}: a frame with no op") };
        match op {
            // the agent's node
            cr::Op::Join(j) => {
                tokio::spawn(async move { self.join_here(key, j.instructions.clone(), j.effort.clone()).await });
            }
            cr::Op::Say(s) => self.here_do(&key, "say", move |local, live| {
                Box::pin(async move { local.say(live, s.text.clone()).await })
            }),
            cr::Op::Interrupt(_) => {
                self.here_do(&key, "interrupt", |local, live| Box::pin(async move { local.interrupt(live).await }))
            }
            cr::Op::Leave(_) => self.leave_here(&key),
            // the call's node
            cr::Op::Joined(j) => self.joined(key, &j),
            cr::Op::Left(l) => self.left(key, l.seq, &l.reason, l.error.clone()),
            cr::Op::Text(t) => self.note(&key, t.seq, |live| {
                LiveNote::Text(AgentsTextRequest {
                    live: wire::run_id(live).into(),
                    seq: t.seq,
                    text: t.text.clone(),
                    ..Default::default()
                })
            }),
            cr::Op::Tool(t) => self.note(&key, t.seq, |live| {
                use agents_tool_request::State;
                let state = if t.state == "end" { State::STATE_END } else { State::STATE_START };
                LiveNote::Tool(AgentsToolRequest {
                    live: wire::run_id(live).into(),
                    seq: t.seq,
                    name: t.name.clone(),
                    state: state.into(),
                    ..Default::default()
                })
            }),
            cr::Op::Turn(t) => self.note(&key, t.seq, |live| {
                LiveNote::Turn(AgentsTurnRequest {
                    live: wire::run_id(live).into(),
                    seq: t.seq,
                    text: t.text.clone(),
                    interrupted: t.interrupted,
                    ..Default::default()
                })
            }),
        }
    }

    // ------------------------------------------------------------------ the call's node

    async fn join_away(&self, j: LiveJoin, call: String, out: LiveOut) -> Result<AgentsJoinResponse, String> {
        let agent = j.agent.trim_start_matches('@').to_lowercase();
        let key: Key = (call, agent);
        let (answer, answered) = oneshot::channel();
        {
            let mut st = self.state.lock().unwrap();
            if st.asked.contains_key(&key) || st.away.values().any(|a| a.key == key) {
                return Err(format!("@{} is in {} already, or joining it", key.1, key.0));
            }
            st.asked.insert(key.clone(), Asked { out, answer });
        }
        let join = cr::Join { instructions: j.instructions.clone(), effort: j.effort.clone(), ..Default::default() };
        if !self.wire.send(frame(&key, join)) {
            self.state.lock().unwrap().asked.remove(&key);
            return Err(format!("@{} runs on another machine, and this node isn't connected to core", key.1));
        }
        info!("call {}: asking @{}'s machine to join it, through core", key.0, key.1);
        match tokio::time::timeout(JOIN_WAIT, answered).await {
            Ok(Ok(answer)) => answer,
            Ok(Err(_)) => Err(format!("@{}'s join ended before its machine answered", key.1)),
            Err(_) => {
                self.state.lock().unwrap().asked.remove(&key);
                self.wire.send(frame(&key, cr::Leave::default()));
                Err(format!("@{}'s machine didn't start its session in {} s", key.1, JOIN_WAIT.as_secs()))
            }
        }
    }

    fn joined(&self, key: Key, j: &cr::Joined) {
        let live = wire::run_number(&j.live);
        let asked = self.state.lock().unwrap().asked.remove(&key);
        let (Some(asked), Some(live)) = (asked, live) else {
            // nobody's waiting (the join timed out, or the call ended): its session goes
            debug!("call relay {key:?}: joined, but no join is waiting for it");
            self.wire.send(frame(&key, cr::Leave::default()));
            return;
        };
        let answer = AgentsJoinResponse {
            live: wire::run_id(live).into(),
            voice: j.voice.clone(),
            voice_speed: j.voice_speed,
            ..Default::default()
        };
        self.state.lock().unwrap().away.insert(live, Away { key: key.clone(), out: asked.out, next: 0 });
        info!("call {}: @{} joined from its own machine (live {live})", key.0, key.1);
        if asked.answer.send(Ok(answer)).is_err() {
            self.state.lock().unwrap().away.remove(&live);
            self.wire.send(frame(&key, cr::Leave::default()));
        }
    }

    /// One of a relayed session's notifications, to the engine.
    fn note(&self, key: &Key, seq: i64, make: impl FnOnce(i64) -> LiveNote) {
        let found = {
            let mut st = self.state.lock().unwrap();
            st.away.iter_mut().find(|(_, a)| &a.key == key).map(|(live, a)| {
                a.next = a.next.max(seq + 1);
                (*live, a.out.clone())
            })
        };
        match found {
            Some((live, out)) => {
                out(make(live));
            }
            None => debug!("call relay {key:?}: a notification for no session here"),
        }
    }

    /// Its session's gone (or its join refused): always the last for it.
    fn left(&self, key: Key, seq: i64, reason: &str, error: Option<String>) {
        let (asked, away) = {
            let mut st = self.state.lock().unwrap();
            let asked = st.asked.remove(&key);
            let live = st.away.iter().find(|(_, a)| a.key == key).map(|(l, _)| *l);
            (asked, live.and_then(|l| st.away.remove(&l).map(|a| (l, a))))
        };
        if let Some(asked) = asked {
            let why = error.as_deref().map_or_else(|| reason.to_string(), |e| format!("{reason}: {e}"));
            info!("call {}: @{}'s machine didn't join it ({why})", key.0, key.1);
            let _ = asked.answer.send(Err(format!("@{} couldn't join from its machine: {why}", key.1)));
        }
        if let Some((live, a)) = away {
            info!("call {}: @{} left from its own machine ({reason})", key.0, key.1);
            (a.out)(left_note(live, seq.max(a.next), reason, error));
        }
    }

    fn away(&self, live: i64) -> Option<Key> {
        self.state.lock().unwrap().away.get(&live).map(|a| a.key.clone())
    }

    /// One of the host's ops to a relayed session.
    fn relayed(&self, key: &Key, op: impl Into<cr::Op>) -> Result<(), String> {
        if self.wire.send(frame(key, op)) {
            Ok(())
        } else {
            Err(format!("@{}'s machine is reached through core, and this node isn't connected to it", key.1))
        }
    }

    // ------------------------------------------------------------------ the agent's node

    async fn join_here(self: Arc<Self>, key: Key, instructions: Option<String>, effort: Option<String>) {
        {
            let mut st = self.state.lock().unwrap();
            if st.here.contains_key(&key) {
                drop(st);
                debug!("call relay {key:?}: a second join, while it's in");
                return;
            }
            st.here.insert(key.clone(), Here::Joining { leave: false });
        }
        info!("call {}: @{} joins it from here, for its machine's call", key.0, key.1);
        let (me, k) = (Arc::downgrade(&self), key.clone());
        let out: LiveOut = Arc::new(move |note: LiveNote| {
            let Some(me) = me.upgrade() else { return false };
            let op: cr::Op = match note {
                LiveNote::Text(n) => cr::Text { seq: n.seq, text: n.text, ..Default::default() }.into(),
                LiveNote::Tool(n) => {
                    let end = n.state.as_known() == Some(agents_tool_request::State::STATE_END);
                    let state = if end { "end" } else { "start" };
                    cr::Tool { seq: n.seq, name: n.name, state: state.into(), ..Default::default() }.into()
                }
                LiveNote::Turn(n) => {
                    cr::Turn { seq: n.seq, text: n.text, interrupted: n.interrupted, ..Default::default() }.into()
                }
                LiveNote::Left(n) => {
                    me.state.lock().unwrap().here.remove(&k);
                    let reason = reason_word(n.reason.as_known());
                    cr::Left { seq: n.seq, reason: reason.into(), error: n.error, ..Default::default() }.into()
                }
            };
            me.wire.send(frame(&k, op))
        });
        let j = LiveJoin {
            agent: key.1.clone(),
            pane: String::new(),
            thread: 0,
            call: Some(key.0.clone()),
            instructions,
            effort,
        };
        match self.local.join(j, out).await {
            Ok(joined) => {
                let Some(live) = wire::run_number(&joined.live) else { return };
                // taken out while it joined, or the stream dropped meanwhile (None): it goes at once
                let leave = {
                    let mut st = self.state.lock().unwrap();
                    match st.here.get_mut(&key) {
                        Some(h @ Here::Joining { leave: false }) => {
                            *h = Here::Live(live);
                            false
                        }
                        Some(h) => {
                            *h = Here::Live(live);
                            true
                        }
                        None => true,
                    }
                };
                let j = cr::Joined {
                    live: joined.live.clone(),
                    voice: joined.voice.clone(),
                    voice_speed: joined.voice_speed,
                    ..Default::default()
                };
                self.wire.send(frame(&key, j));
                if leave {
                    let _ = self.local.leave(live, "the call took it out as it joined".into()).await;
                }
            }
            Err(why) => {
                self.state.lock().unwrap().here.remove(&key);
                info!("call {}: @{} couldn't join from here: {why}", key.0, key.1);
                let left = cr::Left { reason: "refused".into(), error: Some(why), ..Default::default() };
                self.wire.send(frame(&key, left));
            }
        }
    }

    fn live_here(&self, key: &Key) -> Option<i64> {
        match self.state.lock().unwrap().here.get(key) {
            Some(Here::Live(live)) => Some(*live),
            _ => None,
        }
    }

    fn here_do(
        &self,
        key: &Key,
        what: &'static str,
        f: impl FnOnce(Arc<dyn LiveCalls>, i64) -> BoxFuture<'static, Result<(), String>>,
    ) {
        let Some(live) = self.live_here(key) else { return debug!("call relay {key:?}: {what} for no session here") };
        let call = f(self.local.clone(), live);
        let key = key.clone();
        tokio::spawn(async move {
            if let Err(e) = call.await {
                debug!("call relay {key:?}: {what}: {e}");
            }
        });
    }

    fn leave_here(&self, key: &Key) {
        let live = {
            let mut st = self.state.lock().unwrap();
            match st.here.get_mut(key) {
                Some(Here::Live(live)) => Some(*live),
                Some(Here::Joining { leave }) => {
                    *leave = true;
                    None
                }
                None => None,
            }
        };
        if let Some(live) = live {
            let (local, key) = (self.local.clone(), key.clone());
            tokio::spawn(async move {
                if let Err(e) = local.leave(live, "its call took it out".into()).await {
                    debug!("call relay {key:?}: leave: {e}");
                }
            });
        }
    }

    // ------------------------------------------------------------------ both

    /// The stream dropped: every relayed session ends, here and there.
    pub fn dropped(&self, why: &str) {
        let (asked, away, here) = {
            let mut st = self.state.lock().unwrap();
            (std::mem::take(&mut st.asked), std::mem::take(&mut st.away), std::mem::take(&mut st.here))
        };
        if asked.is_empty() && away.is_empty() && here.is_empty() {
            return;
        }
        warn!("call relay: {why}; ending {} relayed session(s)", asked.len() + away.len() + here.len());
        for (key, a) in asked {
            let _ = a.answer.send(Err(format!("unreachable: {why} before @{}'s machine answered", key.1)));
        }
        for (live, a) in away {
            (a.out)(left_note(live, a.next, "unreachable", Some(why.to_string())));
        }
        for (_, h) in here {
            if let Here::Live(live) = h {
                let local = self.local.clone();
                let why = format!("the call's relay went away ({why})");
                tokio::spawn(async move {
                    let _ = local.leave(live, why).await;
                });
            }
        }
    }
}

/// The extensions' live sessions: this machine's agents through the waker, the rest through the relay.
impl LiveCalls for Relay {
    fn join(&self, j: LiveJoin, out: LiveOut) -> BoxFuture<'_, Result<AgentsJoinResponse, String>> {
        Box::pin(async move {
            let Some(call) = j.call.clone().filter(|_| !j.pane.is_empty()) else {
                return self.local.join(j, out).await;
            };
            let agent = j.agent.trim_start_matches('@').to_lowercase();
            if self.wire.is_here(&agent).await? {
                return self.local.join(j, out).await;
            }
            self.join_away(j, call, out).await
        })
    }

    fn say(&self, live: i64, text: String) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async move {
            let Some(key) = self.away(live) else { return self.local.say(live, text).await };
            self.relayed(&key, cr::Say { text, ..Default::default() })
        })
    }

    fn interrupt(&self, live: i64) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async move {
            let Some(key) = self.away(live) else { return self.local.interrupt(live).await };
            self.relayed(&key, cr::Interrupt::default())
        })
    }

    fn leave(&self, live: i64, why: String) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async move {
            let Some(key) = self.away(live) else { return self.local.leave(live, why).await };
            if !self.wire.send(frame(&key, cr::Leave::default())) {
                // nobody to say it: it's gone from here now
                let a = self.state.lock().unwrap().away.remove(&live);
                if let Some(a) = a {
                    (a.out)(left_note(live, a.next, "left", Some(format!("{why}; its machine wasn't reached"))));
                }
            }
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests;
