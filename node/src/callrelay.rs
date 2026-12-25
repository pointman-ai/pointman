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
//! - **Direct first** (VOICE-28, calls.md "The direct path"): the host's `join` carries its own direct path and a
//!   32-byte secret. After `joined`, the agent's node dials it over iroh (ALPN [`ALPN`], one connection per host node,
//!   one stream per session, [`iroh`]) and says `hello` with the secret; the host takes the stream for that session
//!   only with that secret, and acks. From then on the session's frames go on the stream, each kept until acked.
//!   Every frame is numbered (`n`) on whichever path it goes, and taken once and in order. A stream that isn't up within
//!   [`DIRECT_WITHIN`] of `joined` is let go; one that drops sends what it hadn't had acked through core, and the
//!   session carries on there. Until a stream is up, frames go through core, as before.
//! - **What's shared** (VOICE-33, call-video.md "Agents on another machine"): a say's frames (`shown`) and the agent's
//!   `look` and its answer go on the direct stream only. A say that goes through core, a resend after falling back
//!   included, carries its captions as lines before the words, each frame's as the line that it can't reach the agent
//!   ([`call_sight::for_core`]); a look with no direct stream is answered so at once. Looks go unnumbered, as hello
//!   and ack do, so one lost with a stream leaves no gap.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use rand_core::{OsRng, RngCore};

use serde_json::{json, Map};
use tokio::sync::{mpsc, oneshot};
use tracing::{debug, info, warn};

use crate::extensions::wire::{
    self, agents_left_request, agents_tool_request, AgentsJoinResponse, AgentsLeftRequest, AgentsTextRequest,
    AgentsToolRequest, AgentsTurnRequest,
};
use crate::call_sight::{self, Sight};
use crate::extensions::{BoxFuture, LiveCalls};
use crate::runs::{LiveNote, LiveOut};
use crate::stream::Stream;
use crate::types::pointman::v1::{self as pb, call_relay_frame as cr};
use crate::wakes::LiveJoin;

/// How long the call's node waits for an agent's machine to start its session.
const JOIN_WAIT: Duration = Duration::from_secs(120);
/// The direct stream's ALPN on the node's iroh endpoint (VOICE-28).
pub const ALPN: &[u8] = b"pointman/call-relay/1";
/// How long a direct stream has to come up after `joined`, or after it's dialed: past it, the session stays on core.
pub const DIRECT_WITHIN: Duration = Duration::from_secs(3);
/// How often a node acks what it has taken on a direct stream (at least every 200 ms while frames come).
const ACK_EVERY: Duration = Duration::from_millis(100);
/// A session's secret, in bytes.
const SECRET: usize = 32;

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

/// One direct stream as frames: what goes out on it, and what comes in (None once it's gone).
pub struct Pipe {
    pub tx: mpsc::UnboundedSender<pb::CallRelayFrame>,
    pub rx: mpsc::UnboundedReceiver<pb::CallRelayFrame>,
}

/// The direct path between nodes (VOICE-28): this node's own, for a join, and a stream to another's ([`iroh`]).
pub trait Direct: Send + Sync {
    /// This node's own direct path; none without an iroh endpoint.
    fn path(&self) -> BoxFuture<'_, Option<pb::DirectPath>>;
    /// A new stream to the node at `to`, on the one connection kept to it.
    fn dial<'a>(&'a self, to: &'a pb::DirectPath) -> BoxFuture<'a, Result<Pipe, String>>;
}

pub struct Relay {
    wire: Arc<dyn Wire>,
    /// This machine's own live sessions (the waker's).
    local: Arc<dyn LiveCalls>,
    /// The direct path, once the node's iroh endpoint is there to carry it (VOICE-28).
    direct: OnceLock<Arc<dyn Direct>>,
    /// Each direct stream's number, so one that's gone can't touch the one after it.
    streams: AtomicU64,
    state: Mutex<State>,
    /// What agents see of the calls hosted here, for the looks of agents relayed in (VOICE-33).
    sight: OnceLock<Arc<Sight>>,
    /// The agent's node: its sessions' looks waiting for the call's node's answer, by their id.
    looks: Mutex<HashMap<u64, (Key, oneshot::Sender<cr::Looked>)>>,
    look_ids: AtomicU64,
}

#[derive(Default)]
struct State {
    /// The call's node: joins waiting for `joined` or `left`.
    asked: HashMap<Key, Asked>,
    /// The call's node: relayed sessions, by their live run.
    away: HashMap<i64, Away>,
    /// The agent's node: its sessions for calls hosted elsewhere.
    here: HashMap<Key, Here>,
    /// Both: each session's frames either way, and its direct stream.
    links: HashMap<Key, Link>,
}

/// One relayed session's frames, either way (VOICE-28): numbered, kept until acked while they go on the direct
/// stream, and taken once and in order whichever path they came on.
#[derive(Default)]
struct Link {
    /// The last n this node sent.
    sent: u64,
    /// Frames sent on the direct stream it hasn't acked yet, oldest first.
    unacked: VecDeque<pb::CallRelayFrame>,
    /// The last n taken in order, and frames that came ahead of it.
    taken: u64,
    ahead: BTreeMap<u64, pb::CallRelayFrame>,
    /// The last n this node acked.
    told: u64,
    /// The direct stream while it's up: where frames go, and its number.
    direct: Option<(mpsc::UnboundedSender<pb::CallRelayFrame>, u64)>,
    /// The session's secret: the host's own, or the one its join brought the agent's node.
    secret: Vec<u8>,
    /// The agent's node's: the host's direct path, from the join.
    path: Option<pb::DirectPath>,
}

impl Link {
    /// The direct stream's gone: it's let go, and what it hadn't acked goes again (through core, without frames).
    fn fall_back(&mut self) -> Vec<pb::CallRelayFrame> {
        self.direct = None;
        self.unacked.drain(..).map(for_core).collect()
    }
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

/// A frame as it may go through core, which never carries what's shared (VOICE-33): a say's captions become lines
/// before its words, its frames the line that they can't reach the agent.
fn for_core(mut f: pb::CallRelayFrame) -> pb::CallRelayFrame {
    if let Some(cr::Op::Say(s)) = &mut f.op {
        if !s.shown.is_empty() {
            let shown = std::mem::take(&mut s.shown);
            s.text = call_sight::for_core(std::mem::take(&mut s.text), shown);
        }
    }
    f
}

/// A session's key: its call's id and its agent's handle (the MemberRef's name: both nodes send it, TYPES-20).
fn key_of(f: &pb::CallRelayFrame) -> Key {
    (f.call.id.clone(), f.agent.name.clone())
}

/// Two secrets the same, in time that doesn't depend on where they differ.
fn same_secret(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.len() == SECRET && a.iter().zip(b).fold(0u8, |d, (x, y)| d | (x ^ y)) == 0
}

fn frame(key: &Key, op: impl Into<cr::Op>) -> pb::CallRelayFrame {
    pb::CallRelayFrame {
        call: pb::CallRef { id: key.0.clone(), ..Default::default() }.into(),
        agent: pb::MemberRef { name: key.1.clone(), ..Default::default() }.into(),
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
        Arc::new(Relay {
            wire,
            local,
            direct: OnceLock::new(),
            streams: AtomicU64::new(0),
            state: Mutex::default(),
            sight: OnceLock::new(),
            looks: Mutex::default(),
            look_ids: AtomicU64::new(0),
        })
    }

    /// The calls' shares, for the looks of agents relayed in (VOICE-33).
    pub fn set_sight(&self, sight: Arc<Sight>) {
        let _ = self.sight.set(sight);
    }

    /// Sessions go direct from now on, over `direct` (VOICE-28).
    pub fn set_direct(&self, direct: Arc<dyn Direct>) {
        let _ = self.direct.set(direct);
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
        // a direct stream's own frames, and what's shown in a call (VOICE-30), never go through core
        if matches!(&f.op, Some(cr::Op::Hello(_) | cr::Op::Ack(_) | cr::Op::Look(_) | cr::Op::Looked(_)))
            || matches!(&f.op, Some(cr::Op::Say(s)) if !s.shown.is_empty())
        {
            return debug!("call relay {:?}: a direct stream's frame through core; dropped", key_of(&f));
        }
        for f in self.sequence(f) {
            self.clone().act(f);
        }
    }

    /// A numbered frame, from either path, taken once and in order: those ready now, in order. One that's ahead
    /// waits for the gap to fill; one taken before, or for a session that's over, is dropped. Core's own (n 0) and an
    /// older node's go at once.
    fn sequence(&self, f: pb::CallRelayFrame) -> Vec<pb::CallRelayFrame> {
        if f.n == 0 {
            return vec![f];
        }
        let key = key_of(&f);
        let mut st = self.state.lock().unwrap();
        let link = match f.op {
            // a join starts the session's count on the agent's node
            Some(cr::Op::Join(_)) => Some(st.links.entry(key.clone()).or_default()),
            _ => st.links.get_mut(&key),
        };
        // a numbered frame for a session this node no longer has: dropped, never answered (a late leave would
        // otherwise end, or a late left start, something of a newer session of the same agent)
        let Some(link) = link else {
            debug!("call relay {key:?}: frame {} for a session that's over; dropped", f.n);
            return vec![];
        };
        if f.n <= link.taken {
            debug!("call relay {key:?}: frame {} again; taken already", f.n);
            return vec![];
        }
        if f.n > link.taken + 1 {
            link.ahead.insert(f.n, f);
            return vec![];
        }
        link.taken = f.n;
        let mut ready = vec![f];
        while let Some(next) = link.ahead.remove(&(link.taken + 1)) {
            link.taken += 1;
            ready.push(next);
        }
        ready
    }

    /// One of a session's frames, in its turn.
    fn act(self: Arc<Self>, f: pb::CallRelayFrame) {
        let key = key_of(&f);
        let Some(op) = f.op else { return debug!("call relay {key:?}: a frame with no op") };
        match op {
            // the agent's node
            cr::Op::Join(j) => {
                // the host's direct path and the session's secret, for the stream after joined (VOICE-28)
                if let Some(link) = self.state.lock().unwrap().links.get_mut(&key) {
                    link.path = j.direct.as_option().cloned();
                    link.secret = j.secret.clone().unwrap_or_default();
                }
                tokio::spawn(async move { self.join_here(key, j.instructions.clone(), j.effort.clone()).await });
            }
            cr::Op::Hello(_) | cr::Op::Ack(_) => debug!("call relay {key:?}: a direct stream's frame out of place"),
            cr::Op::Say(s) => self.here_do(&key, "say", move |local, live| {
                Box::pin(async move { local.say(live, s.text, s.shown).await })
            }),
            cr::Op::Look(l) => self.look_here(key, *l),
            cr::Op::Looked(l) => self.looked(&key, *l),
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
                    id: t.id.clone(),
                    text: t.text.clone(),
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
        // this node's direct path and a fresh secret for the session, for the agent's node to dial (VOICE-28)
        let path = match self.direct.get() {
            Some(d) => d.path().await,
            None => None,
        };
        let mut secret = vec![0u8; SECRET];
        OsRng.fill_bytes(&mut secret);
        {
            let mut st = self.state.lock().unwrap();
            if st.asked.contains_key(&key) || st.away.values().any(|a| a.key == key) {
                return Err(format!("@{} is in {} already, or joining it", key.1, key.0));
            }
            st.asked.insert(key.clone(), Asked { out, answer });
            let secret = if path.is_some() { secret.clone() } else { vec![] };
            st.links.insert(key.clone(), Link { secret, ..Default::default() });
        }
        let mut join =
            cr::Join { instructions: j.instructions.clone(), effort: j.effort.clone(), ..Default::default() };
        if let Some(path) = path {
            join.direct = path.into();
            join.secret = Some(secret);
        }
        if !self.send(&key, join) {
            self.end_link(&key);
            self.state.lock().unwrap().asked.remove(&key);
            return Err(format!("@{} runs on another machine, and this node isn't connected to core", key.1));
        }
        info!("call {}: asking @{}'s machine to join it, through core", key.0, key.1);
        match tokio::time::timeout(JOIN_WAIT, answered).await {
            Ok(Ok(answer)) => answer,
            Ok(Err(_)) => Err(format!("@{}'s join ended before its machine answered", key.1)),
            Err(_) => {
                self.state.lock().unwrap().asked.remove(&key);
                self.send(&key, cr::Leave::default());
                self.end_link(&key);
                Err(format!("@{}'s machine didn't start its session in {} s", key.1, JOIN_WAIT.as_secs()))
            }
        }
    }

    fn joined(&self, key: Key, j: &cr::Joined) {
        let live = wire::run_number(&j.live);
        let asked = self.state.lock().unwrap().asked.remove(&key);
        let (Some(asked), Some(live)) = (asked, live) else {
            // nobody's waiting (the join timed out, or the call ended): dropped, never answered. The timeout said
            // leave already, which a session still starting takes as soon as it's up.
            debug!("call relay {key:?}: joined, but no join is waiting for it; dropped");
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
            self.send(&key, cr::Leave::default());
            self.end_link(&key);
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
        self.end_link(&key);
    }

    fn away(&self, live: i64) -> Option<Key> {
        self.state.lock().unwrap().away.get(&live).map(|a| a.key.clone())
    }

    /// One of the host's ops to a relayed session.
    fn relayed(&self, key: &Key, op: impl Into<cr::Op>) -> Result<(), String> {
        if self.send(key, op) {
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
                    let (id, text) = (n.id, n.text);
                    cr::Tool { seq: n.seq, name: n.name, state: state.into(), id, text, ..Default::default() }.into()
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
            let last = matches!(op, cr::Op::Left(_));
            let sent = me.send(&k, op);
            if last {
                me.end_link(&k);
            }
            sent
        });
        let j = LiveJoin {
            agent: key.1.clone(),
            pane: String::new(),
            channel: 0,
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
                self.send(&key, j);
                if leave {
                    let _ = self.local.leave(live, "the call took it out as it joined".into()).await;
                } else {
                    self.go_direct(key.clone());
                }
            }
            Err(why) => {
                self.state.lock().unwrap().here.remove(&key);
                info!("call {}: @{} couldn't join from here: {why}", key.0, key.1);
                let left = cr::Left { reason: "refused".into(), error: Some(why), ..Default::default() };
                self.send(&key, left);
                self.end_link(&key);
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

    /// One of this node's frames in a session: numbered, then on the direct stream while it's up (kept there until
    /// it's acked), else through core. A session with no count (gone, or an older host's) sends through core, unnumbered.
    /// False when nothing took it.
    fn send(&self, key: &Key, op: impl Into<cr::Op>) -> bool {
        let mut f = frame(key, op);
        let again = {
            let mut st = self.state.lock().unwrap();
            match st.links.get_mut(key) {
                None => vec![],
                Some(link) => {
                    link.sent += 1;
                    f.n = link.sent;
                    let went = link.direct.as_ref().map(|(tx, _)| tx.send(f.clone()).is_ok());
                    match went {
                        Some(true) => {
                            link.unacked.push_back(f);
                            return true;
                        }
                        Some(false) => link.fall_back(),
                        None => vec![],
                    }
                }
            }
        };
        let f = for_core(f);
        if !again.is_empty() {
            info!("call {}: @{}'s direct stream is gone; {} frame(s) again through core", key.0, key.1, again.len());
        }
        for g in again {
            self.wire.send(g);
        }
        self.wire.send(f)
    }

    /// One of a session's frames only on its direct stream, unnumbered, never kept or resent (a look and its answer).
    /// False with no stream up.
    fn send_direct(&self, key: &Key, op: impl Into<cr::Op>) -> bool {
        let st = self.state.lock().unwrap();
        match st.links.get(key).and_then(|l| l.direct.as_ref()) {
            Some((tx, _)) => tx.send(frame(key, op)).is_ok(),
            None => false,
        }
    }

    /// The session's over: its count goes, and its direct stream closes with it.
    fn end_link(&self, key: &Key) {
        self.state.lock().unwrap().links.remove(key);
        self.looks.lock().unwrap().retain(|_, (k, _)| k != key);
    }

    // ------------------------------------------------------------------ the direct path (VOICE-28)

    /// The agent's node, after `joined`: the host's path dialed, `hello` said with the session's secret, and the stream
    /// taken once the host acks it, all within DIRECT_WITHIN. Else the session stays on core.
    fn go_direct(self: &Arc<Self>, key: Key) {
        let Some(direct) = self.direct.get().cloned() else { return };
        let (path, secret) = match self.state.lock().unwrap().links.get(&key) {
            Some(l) if l.secret.len() == SECRET => match l.path.clone().filter(|p| p.iroh.is_some()) {
                Some(path) => (path, l.secret.clone()),
                None => return,
            },
            _ => return,
        };
        let me = self.clone();
        tokio::spawn(async move {
            let hello = frame(&key, cr::Hello { secret, ..Default::default() });
            let up = tokio::time::timeout(DIRECT_WITHIN, async {
                let mut pipe = direct.dial(&path).await?;
                pipe.tx.send(hello).map_err(|_| "the stream closed at once".to_string())?;
                match pipe.rx.recv().await {
                    Some(f) => match f.op {
                        Some(cr::Op::Ack(a)) => Ok((pipe, a.n)),
                        _ => Err("the call's node didn't ack its hello".to_string()),
                    },
                    None => Err("the call's node closed it".to_string()),
                }
            })
            .await;
            match up {
                Ok(Ok((pipe, acked))) => {
                    if me.attach(&key, pipe) {
                        me.acked(&key, acked);
                        info!("call {}: @{}'s words go direct to the call's node", key.0, key.1);
                    }
                }
                Ok(Err(why)) => info!("call {}: @{}'s words stay on core: {why}", key.0, key.1),
                Err(_) => info!(
                    "call {}: @{}'s words stay on core: no direct stream within {} s",
                    key.0,
                    key.1,
                    DIRECT_WITHIN.as_secs()
                ),
            }
        });
    }

    /// The call's node: a stream an agent's node opened. Its first frame must come within DIRECT_WITHIN and be `hello`
    /// with the secret of a session this node hosts; then the session's frames go on it (a new hello takes over from a
    /// stream before it), and the host acks at once. Else it's closed.
    pub fn accept(self: &Arc<Self>, mut pipe: Pipe) {
        let me = self.clone();
        tokio::spawn(async move {
            let Ok(Some(f)) = tokio::time::timeout(DIRECT_WITHIN, pipe.rx.recv()).await else {
                return debug!("call relay: a direct stream that said nothing; closed");
            };
            let key = key_of(&f);
            let Some(cr::Op::Hello(h)) = &f.op else {
                return info!("call {}: a direct stream for @{} that didn't start with hello; closed", key.0, key.1);
            };
            let ok = {
                let st = me.state.lock().unwrap();
                let hosted = st.asked.contains_key(&key) || st.away.values().any(|a| a.key == key);
                hosted && st.links.get(&key).is_some_and(|l| same_secret(&l.secret, &h.secret))
            };
            if !ok {
                return info!(
                    "call {}: a direct stream for @{} with no session here or the wrong secret; closed",
                    key.0, key.1
                );
            }
            if me.attach(&key, pipe) {
                me.ack(&key, None);
                info!("call {}: @{}'s words come direct from its machine", key.0, key.1);
            }
        });
    }

    /// The session's frames go on `pipe` from now on: what wasn't acked before goes again on it, and its reader and
    /// acks start. False when the session's gone.
    fn attach(self: &Arc<Self>, key: &Key, pipe: Pipe) -> bool {
        let stream = self.streams.fetch_add(1, Ordering::Relaxed) + 1;
        {
            let mut st = self.state.lock().unwrap();
            let Some(link) = st.links.get_mut(key) else { return false };
            for f in &link.unacked {
                let _ = pipe.tx.send(f.clone());
            }
            link.direct = Some((pipe.tx, stream));
        }
        let (me, k, mut rx) = (self.clone(), key.clone(), pipe.rx);
        tokio::spawn(async move {
            while let Some(f) = rx.recv().await {
                if key_of(&f) != k {
                    debug!("call relay {k:?}: a frame for {:?} on its direct stream; dropped", key_of(&f));
                    continue;
                }
                match f.op {
                    Some(cr::Op::Ack(a)) => me.acked(&k, a.n),
                    Some(cr::Op::Hello(_)) => debug!("call relay {k:?}: hello again on its stream"),
                    _ => {
                        for g in me.sequence(f) {
                            me.clone().act(g);
                        }
                    }
                }
            }
            me.direct_gone(&k, stream);
        });
        let (me, k) = (Arc::downgrade(self), key.clone());
        tokio::spawn(async move {
            let mut every = tokio::time::interval(ACK_EVERY);
            loop {
                every.tick().await;
                match me.upgrade() {
                    Some(me) if me.ack(&k, Some(stream)) => {}
                    _ => return,
                }
            }
        });
        true
    }

    /// Acks on the direct stream what's been taken since the last ack: on stream `only`, or (None) on whichever is up,
    /// even with nothing new. False once that stream's gone.
    fn ack(&self, key: &Key, only: Option<u64>) -> bool {
        let mut st = self.state.lock().unwrap();
        let Some(link) = st.links.get_mut(key) else { return false };
        let Some((tx, stream)) = &link.direct else { return false };
        if only.is_some_and(|o| o != *stream) {
            return false;
        }
        if only.is_none() || link.taken > link.told {
            if tx.send(frame(key, cr::Ack { n: link.taken, ..Default::default() })).is_err() {
                return false;
            }
            link.told = link.taken;
        }
        true
    }

    /// The other side took every frame up to `n`: they're let go.
    fn acked(&self, key: &Key, n: u64) {
        if let Some(link) = self.state.lock().unwrap().links.get_mut(key) {
            while link.unacked.front().is_some_and(|f| f.n <= n) {
                link.unacked.pop_front();
            }
        }
    }

    /// Direct stream `stream` closed: if it's still the session's, what it hadn't acked goes again through core, and
    /// the session carries on there.
    fn direct_gone(&self, key: &Key, stream: u64) {
        let again = {
            let mut st = self.state.lock().unwrap();
            match st.links.get_mut(key) {
                Some(link) if link.direct.as_ref().is_some_and(|(_, s)| *s == stream) => link.fall_back(),
                _ => return,
            }
        };
        info!("call {}: @{}'s direct stream closed; on core now, {} frame(s) again", key.0, key.1, again.len());
        for f in again {
            self.wire.send(f);
        }
    }

    // ------------------------------------------------------------------ looks (VOICE-33)

    /// The call's node: a relayed agent's look, answered on its direct stream from the call's shares.
    fn look_here(self: Arc<Self>, key: Key, l: cr::Look) {
        let live = self.state.lock().unwrap().away.iter().find(|(_, a)| a.key == key).map(|(live, _)| *live);
        let (Some(live), Some(sight)) = (live, self.sight.get().cloned()) else {
            return debug!("call relay {key:?}: a look for no session here");
        };
        let share = l.share.as_option().map(|s| s.id.clone());
        let region = l.region.as_option().map(|r| call_sight::Region::new(r.x, r.y, r.w, r.h));
        tokio::spawn(async move {
            let store = sight.store(&key.0);
            let got = match region.transpose() {
                Err(why) => Err(why),
                Ok(region) => {
                    let now = std::time::Instant::now();
                    let s = sight.clone();
                    let look = move || s.look(live, store.as_deref(), share.as_deref(), region, now);
                    tokio::task::spawn_blocking(look).await.unwrap_or_else(|e| Err(format!("looking: {e}")))
                }
            };
            let looked = match got {
                Ok(shown) => cr::Looked { id: l.id, shown, ..Default::default() },
                Err(why) => cr::Looked { id: l.id, error: Some(why), ..Default::default() },
            };
            if !self.send_direct(&key, looked) {
                debug!("call relay {key:?}: look {}'s answer, with no direct stream to send it on", l.id);
            }
        });
    }

    /// The agent's node: the call's node's answer to one of its sessions' looks.
    fn looked(&self, key: &Key, l: cr::Looked) {
        match self.looks.lock().unwrap().remove(&l.id) {
            Some((k, answer)) if &k == key => {
                let _ = answer.send(l);
            }
            _ => debug!("call relay {key:?}: an answer to look {} nobody's waiting for", l.id),
        }
    }

    /// The agent's node: one of its sessions' looks, asked of its call's node on the direct stream, never through
    /// core.
    async fn look_away(&self, key: Key, mut ask: cr::Look) -> Result<Vec<cr::Shown>, String> {
        let unreachable = || "what's shared in the call can't reach you right now".to_string();
        ask.id = self.look_ids.fetch_add(1, Ordering::Relaxed) + 1;
        let (tx, rx) = oneshot::channel();
        self.looks.lock().unwrap().insert(ask.id, (key.clone(), tx));
        let id = ask.id;
        if !self.send_direct(&key, ask) {
            self.looks.lock().unwrap().remove(&id);
            return Err(unreachable());
        }
        match tokio::time::timeout(call_sight::LOOK_WAIT, rx).await {
            Ok(Ok(l)) => match l.error {
                Some(why) => Err(why),
                None => Ok(l.shown),
            },
            Ok(Err(_)) => Err(unreachable()),
            Err(_) => {
                self.looks.lock().unwrap().remove(&id);
                Err(unreachable())
            }
        }
    }

    /// The stream dropped: every relayed session ends, here and there.
    pub fn dropped(&self, why: &str) {
        self.looks.lock().unwrap().clear();
        let (asked, away, here) = {
            let mut st = self.state.lock().unwrap();
            // their direct streams go with them
            st.links.clear();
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

    fn say(&self, live: i64, text: String, shown: Vec<cr::Shown>) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async move {
            let Some(key) = self.away(live) else { return self.local.say(live, text, shown).await };
            self.relayed(&key, cr::Say { text, shown, ..Default::default() })
        })
    }

    fn sees(&self, live: i64) -> bool {
        match self.away(live) {
            Some(key) => self.state.lock().unwrap().links.get(&key).is_some_and(|l| l.direct.is_some()),
            None => self.local.sees(live),
        }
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
            if !self.send(&key, cr::Leave::default()) {
                // nobody to say it: it's gone from here now
                let a = self.state.lock().unwrap().away.remove(&live);
                self.end_link(&key);
                if let Some(a) = a {
                    (a.out)(left_note(live, a.next, "left", Some(format!("{why}; its machine wasn't reached"))));
                }
            }
            Ok(())
        })
    }
}

/// Looks of this machine's sessions in calls hosted elsewhere go to the call's node (VOICE-33).
impl call_sight::Away for Relay {
    fn look(&self, live: i64, ask: cr::Look) -> Option<BoxFuture<'_, Result<Vec<cr::Shown>, String>>> {
        let key = self.state.lock().unwrap().here.iter().find_map(|(k, h)| match h {
            Here::Live(l) if *l == live => Some(k.clone()),
            _ => None,
        })?;
        Some(Box::pin(self.look_away(key, ask)))
    }
}

pub mod iroh;

#[cfg(test)]
mod tests;
