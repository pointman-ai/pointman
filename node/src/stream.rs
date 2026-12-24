//! The stream: one WebSocket to core, kept open (docs/dev/stream.md, protocol 2).
//!
//! Every frame on it, both ways, is stream.proto's Frame in protobuf's standard JSON (frames.rs).
//! [`Stream`] holds the open connection, if there is one, and the calls waiting for their replies.
//! Any task can [`Stream::call`] core; calls go out as `call` frames with their own ids and run side
//! by side, and each reply finds its call by id, in whatever order core finishes them. [`Stream::run`]
//! keeps the connection up: `hello`, `welcome`, pings, a deadline for silence, and reconnecting with
//! a growing, jittered delay. Terminals' frames (`term`, `term_ctl`) and panes' (`pane`, `pane_ctl`)
//! aren't calls: they go to whoever took them ([`Stream::take_terminal_frames`],
//! [`Stream::take_pane_frames`]) and out with [`Stream::send_frame`], as today's `{"t": …}` objects, which
//! frames.rs turns into Frames and back here.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use futures_util::{SinkExt, StreamExt};
use serde_json::value::RawValue;
use serde_json::{Map, Value};
use tokio::sync::{mpsc, oneshot, watch};
use tokio::time::{interval_at, sleep, timeout, timeout_at, Instant, MissedTickBehavior};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
use tokio_tungstenite::tungstenite::protocol::CloseFrame;
use tokio_tungstenite::tungstenite::{self, Message};
use tracing::{debug, error, info, warn};

use crate::frames;
use crate::proto::{Call, Hello, Offer, OfferChange, Order, SettingsReport, Update, PROTOCOL};
use crate::types::pointman::v1::{self as pb, frame::Kind as K};

/// How long a call waits for the stream to come (back) up before giving up.
pub const WAIT_FOR_STREAM: Duration = Duration::from_secs(30);
/// The longest a call waits for its reply (a tool call can wait on core for five minutes).
pub const CALL_TIMEOUT: Duration = Duration::from_secs(600);
/// Ping every this often, unless `welcome` says otherwise.
pub const DEFAULT_PING: Duration = Duration::from_secs(20);
/// A call to core logged on its own (else counted into the next summary): one this slow, a long poll aside.
const SLOW_CALL: Duration = Duration::from_secs(2);
/// Calls that wait on purpose, never slow: core's session lookups and a session's MCP calls (tools that
/// wait for the inbox).
const LONG_POLLS: [&str; 2] = ["/v1/node/agent/lookups", "/mcp"];
/// How often the routine calls' counts are logged, one line for them all.
const SUMMARY_EVERY: Duration = Duration::from_secs(600);

/// Routine calls by route: how many, their total and longest ms.
type CallCounts = BTreeMap<String, (u64, f64, f64)>;
/// A peer silent for this many ping intervals is gone (60 s at 20 s).
pub const DEAD_AFTER_PINGS: u32 = 3;
/// Connecting, and waiting for `welcome`.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// A dial not through in this long gets another beside it, each keeping its whole [`CONNECT_TIMEOUT`]: on a lossy
/// link a lost packet costs one dial seconds of TCP retries, while a slow but working link still gets through
/// (145 connects of mac-m4's 8–15 Dec: 95% in 2 s, the slowest 13 s, which a shorter timeout would have failed).
pub const REDIAL_AFTER: Duration = if cfg!(test) { Duration::from_millis(200) } else { Duration::from_secs(4) };
/// Dials open at once, at most.
pub const MAX_DIALS: usize = 3;
/// A call safe to make twice ([`Stream::call_resending`]) is sent again each time the stream drops before its answer,
/// waiting for the stream as long as it takes, for this long from its first send (MB-1140: a hotspot's link dropped
/// every 36 s for 20 minutes, and two resends 30 s apart lost agents' posts). Core keeps a request_id's answer a day.
pub const RESEND_FOR: Duration = Duration::from_secs(300);
/// After a network change, how long the node waits to hear anything from core (its pong, or any frame) before it calls
/// the stream dead: any frame counts. Only then: a regular ping waits for `dead` silence, since on a lossy link
/// (a phone's hotspot) answers stall behind lost packets for 30 s and more, then arrive (MB-1140).
pub const PONG_WAIT: Duration = if cfg!(test) { Duration::from_secs(1) } else { Duration::from_secs(15) };
/// A write to core may take this long plus a second for each [`SLOWEST_LINK`] bytes, before the stream is dead.
pub const WRITE_WAIT: Duration = Duration::from_secs(15);
/// Bytes a second of the slowest link the node keeps a stream on (128 kbit/s): a 1 MB frame gets 79 s.
pub const SLOWEST_LINK: usize = 16 << 10;
/// How often this machine's addresses are read, to tell a network change (Wi-Fi, a VPN up or down).
pub const NET_POLL: Duration = Duration::from_secs(2);
/// The biggest frame core takes (stream.py's MAX_FRAME). A bigger one would make core close the
/// whole stream, failing every call on it, so the node refuses it here instead.
pub const MAX_FRAME: usize = 1 << 20;
/// What a core from before the switch says it is: its first frame has a `t` (protocol 1).
pub const OLD_CORE: &str = "core speaks the old stream protocol; update core";

/// Core's answer to one call.
#[derive(Debug)]
pub struct Reply {
    pub status: u16,
    pub body: Option<Box<RawValue>>,
}

/// Why a call has no reply.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallError {
    /// The stream wasn't up, and didn't come up in time. Core never saw the call.
    NotConnected,
    /// The stream dropped after the call was handed to it: core may or may not have done it.
    Lost,
    /// No reply in [`CALL_TIMEOUT`].
    TimedOut,
    /// Over [`MAX_FRAME`]: never sent.
    TooBig,
    /// Sent, lost with the stream, and sent again until [`RESEND_FOR`] (`secs`) was up with no answer: core may or may
    /// not have done it.
    GaveUp { secs: u32 },
}

impl CallError {
    /// The status the local socket answers with.
    pub fn status(self) -> u16 {
        match self {
            CallError::NotConnected => 503,
            CallError::Lost | CallError::GaveUp { .. } => 502,
            CallError::TimedOut => 504,
            CallError::TooBig => 413,
        }
    }

    pub fn message(self) -> String {
        match self {
            CallError::NotConnected => "The node isn't connected to core (it's reconnecting). Try again in a minute.",
            CallError::Lost => {
                "The node lost its connection to core before the answer came. It may or may not have been \
                 done: check before trying again."
            }
            CallError::TimedOut => {
                "Core didn't answer in time. It may or may not have been done: check before trying again."
            }
            CallError::TooBig => {
                "The request is too big for the stream (over 1 MiB), so it wasn't sent. Big files go to the \
                 bucket: share them as files."
            }
            CallError::GaveUp { secs } => {
                return format!(
                    "The node's connection to core kept dropping, and it sent this again for {secs} s without \
                     getting the answer. It may or may not have been done: check before trying again."
                )
            }
        }
        .into()
    }
}

impl std::fmt::Display for CallError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            CallError::NotConnected => "stream not connected",
            CallError::Lost => "stream lost before the reply",
            CallError::TimedOut => "no reply in time",
            CallError::TooBig => "over the stream's frame limit, not sent",
            CallError::GaveUp { secs } => return write!(f, "no answer in {secs} s of sending it again"),
        })
    }
}

#[derive(Default)]
struct State {
    /// The open connection's outgoing frames; None while there's none.
    tx: Option<mpsc::UnboundedSender<String>>,
    /// Its fast lane: sessions' tool calls (/mcp), written before anything waiting in `tx` (run events, otlp, the
    /// journal), so a big frame queued first doesn't hold back an agent's answer.
    urgent: Option<mpsc::UnboundedSender<String>>,
    /// Calls handed to the connection and waiting for their replies.
    pending: HashMap<u64, oneshot::Sender<Reply>>,
    /// What the node takes, said in `hello` and `update`; `offered` counts its changes.
    offer: Offer,
    offered: u64,
    /// Posts being written ([`Stream::send_draft`]): only the newest frame of each, by its run and call.
    drafts: BTreeMap<(String, String), pb::DraftFrame>,
    /// Where `term` and `term_ctl` frames from core go (the terminals), once someone takes them.
    terminals: Option<mpsc::UnboundedSender<Value>>,
    /// Where `pane` and `pane_ctl` frames go (the extensions' panes).
    panes: Option<mpsc::UnboundedSender<Value>>,
    /// Where `config` frames go: the person's app settings changed (appconfig.rs, MB-366).
    config: Option<mpsc::UnboundedSender<Value>>,
    /// Where `themes` frames go: the person's own themes changed (themes.rs, MB-382).
    themes: Option<mpsc::UnboundedSender<Value>>,
    /// Where `call_relay` frames go: agents' live sessions in calls across machines (callrelay.rs, VOICE-23).
    call_relay: Option<mpsc::UnboundedSender<pb::CallRelayFrame>>,
    /// Called as a `vault` frame is read: the vault changed, so what the node keeps of it stops being used at once,
    /// before any other frame is read (vault_cache.rs, MB-730).
    vault: Option<VaultChanged>,
    /// Called when core refuses this node's token ([`Stream::on_refused`]).
    refused: Option<Refused>,
    /// Where `notes` and `syncs` frames go: what the extensions read from core changed (extensions, VEL-9).
    changes: Option<mpsc::UnboundedSender<Changed>>,
}

/// What a `vault` frame does ([`Stream::on_vault_frames`]).
pub type VaultChanged = Arc<dyn Fn() + Send + Sync>;
/// What core refusing this node's token does ([`Stream::on_refused`]).
pub type Refused = Arc<dyn Fn() + Send + Sync>;

/// What core says changed of what the extensions read from it (`notes` and `syncs` frames, VEL-9), so they read it again
/// then rather than polling.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Changed {
    /// Notes on files in the node's workspaces: `GET /v1/node/notes`.
    Notes,
    /// The syncs: `GET /v1/node/syncs`.
    Syncs,
}

/// Whether a close code is core refusing this node's token: 4401 (not a node's, or not known) and 4403 (it speaks for
/// another machine), as core's stream.py closes them.
fn refusal_close(c: &Option<CloseFrame>) -> bool {
    c.as_ref().is_some_and(|c| matches!(u16::from(c.code), 4401 | 4403))
}

/// Who this node is, and where core is.
#[derive(Debug, Clone)]
pub struct Link {
    pub url: String,
    pub token: String,
    pub name: String,
    pub machine: String,
    /// For `wss://`: built once, so a reconnect doesn't read the system's roots again.
    pub tls: Option<Arc<rustls::ClientConfig>>,
    /// The agent.toml that named core, which follows it when it moves (config.rs `file`).
    pub config: Option<PathBuf>,
}

/// Core's Retry-After while the board moves (pg.py `refused`; a reply over the stream carries no headers), and how many
/// times the node sends one of its own calls before it takes the refusal: half an hour.
const MOVING_WAIT: Duration = if cfg!(test) { Duration::from_millis(20) } else { Duration::from_secs(60) };
const MOVING_TRIES: u32 = 30;

/// Core refused a call while the board moves to another core: 409 `moving`.
fn moving(r: &Reply) -> bool {
    let code = |b: &RawValue| serde_json::from_str::<Value>(b.get()).ok().map(|v| v["error"]["code"].clone());
    r.status == 409 && r.body.as_deref().and_then(code).is_some_and(|c| c == "moving")
}

/// Core answered the stream's handshake that the board moved (410, X-MB-Moved-To; MB-1076): agent.toml's `server`
/// follows it (setup.rs `follow`: only where this node's token is taken), and the node starts again there. Only the
/// node's own core is heard: the handshake follows no redirect.
async fn moved(link: &Link, to: &str) {
    let Some(file) = link.config.clone() else {
        return warn!("core says the board moved to {to}; --server names core, so the node stays");
    };
    let (to, token) = (to.to_string(), link.token.clone());
    match tokio::task::spawn_blocking(move || crate::cli::setup::follow(&file, &to, &token)).await {
        Ok(Ok(to)) if crate::health::supervised() => {
            info!("core moved to {to}: agent.toml names it now, and the node starts again there");
            crate::health::restart_soon();
        }
        Ok(Ok(to)) => info!("core moved to {to}: agent.toml names it now; start the node again to connect there"),
        Ok(Err(e)) => warn!("core says the board moved; not followed: {e:#}"),
        Err(e) => warn!("core says the board moved; not followed: {e}"),
    }
}

/// TLS with the system's trusted roots (the keychain on a Mac), and aws-lc-rs for the cryptography: the hybrid post-quantum key exchange first.
/// With agent.toml's pin (`pointman join`), core's host trusts that key alone ([`crate::pinned`]).
pub fn tls_config() -> Result<Arc<rustls::ClientConfig>> {
    tls_config_for(crate::pinned::Pin::here()?.as_ref())
}

pub fn tls_config_for(pin: Option<&crate::pinned::Pin>) -> Result<Arc<rustls::ClientConfig>> {
    let found = rustls_native_certs::load_native_certs();
    for e in &found.errors {
        warn!("reading the system's root certificates: {e}");
    }
    let mut roots = rustls::RootCertStore::empty();
    let (added, _) = roots.add_parsable_certificates(found.certs);
    if added == 0 {
        bail!("no trusted root certificates on this machine");
    }
    crate::pinned::rustls_config(roots, pin)
}

pub struct Stream {
    state: Mutex<State>,
    up: watch::Sender<bool>,
    next_id: AtomicU64,
    wait: Duration,
    /// Counts connections (each `welcome`), so what core must hear again after a reconnect can be.
    generation: AtomicU64,
    /// What the last welcome said of pane resume: how long core holds a dropped node's panes, in ms (0:
    /// it doesn't)
    pane_resume: AtomicU64,
    /// The same for terminals (`term_resume`).
    term_resume: AtomicU64,
    /// Bytes handed to the connection and not yet written: a terminal waits while it's high.
    queued: AtomicUsize,
    /// The routine calls since the last summary, by route (`POST /v1/node/runs/N`): how many, their total
    /// and longest ms ([`Stream::count`]).
    calls: Mutex<(Instant, CallCounts)>,
    /// The calls this node hosts, for each hello (VOICE-16, calls.rs).
    hosted: Mutex<Option<HostedCalls>>,
    /// The run steps it holds, for each hello (FLOW-37, [`Stream::hold_run_step`]).
    run_steps: Mutex<BTreeSet<i64>>,
    /// Counts this machine's network changes ([`Stream::watch_network`]).
    net: watch::Sender<u64>,
    /// A post being written is waiting to go ([`Stream::send_draft`]).
    drafted: tokio::sync::Notify,
    /// True once [`Stream::run`] has stopped (the node is stopping): calls waiting to be sent again end at once.
    stopped: watch::Sender<bool>,
}

/// A run step this node holds: each hello names it until this is dropped.
pub struct RunStepHeld {
    stream: Arc<Stream>,
    id: i64,
}

impl Drop for RunStepHeld {
    fn drop(&mut self) {
        self.stream.run_steps.lock().unwrap().remove(&self.id);
    }
}

/// The calls a node hosts now, by id.
pub type HostedCalls = Arc<dyn Fn() -> Vec<String> + Send + Sync>;

type Ws = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

enum Ended {
    Shutdown,
    Lost,
}

impl Stream {
    pub fn new(offer: Offer) -> Arc<Self> {
        Self::with_wait(WAIT_FOR_STREAM, offer)
    }

    pub fn with_wait(wait: Duration, offer: Offer) -> Arc<Self> {
        let state = State { offer, ..State::default() };
        Arc::new(Stream {
            state: Mutex::new(state),
            up: watch::Sender::new(false),
            next_id: AtomicU64::new(0),
            wait,
            generation: AtomicU64::new(0),
            pane_resume: AtomicU64::new(0),
            term_resume: AtomicU64::new(0),
            calls: Mutex::new((Instant::now(), BTreeMap::new())),
            queued: AtomicUsize::new(0),
            hosted: Mutex::new(None),
            run_steps: Mutex::default(),
            net: watch::Sender::new(0),
            drafted: tokio::sync::Notify::new(),
            stopped: watch::Sender::new(false),
        })
    }

    /// Says a network change to the stream each time this machine's addresses change, until `shutdown`.
    async fn watch_network(self: Arc<Self>, mut shutdown: watch::Receiver<bool>) {
        let mut seen = crate::direct::addresses();
        loop {
            tokio::select! {
                _ = sleep(NET_POLL) => {}
                _ = stop_requested(&mut shutdown) => return,
            }
            let now = crate::direct::addresses();
            if now != seen {
                debug!("the network changed: {seen:?} → {now:?}");
                seen = now;
                self.net.send_modify(|n| *n += 1);
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn network_changed_for_test(&self) {
        self.net.send_modify(|n| *n += 1);
    }

    /// Each hello names the calls these say this node hosts (VOICE-16): core ends its machine's others.
    pub fn set_hosted_calls(&self, calls: HostedCalls) {
        *self.hosted.lock().unwrap() = Some(calls);
    }

    /// A run step taken (workflow.run, FLOW-37), held until its end is reported: each hello names it, so core neither
    /// fails it nor sends it again. One core sends again isn't held, so a node that restarted mid-step (its taken jobs
    /// only in memory) never runs a script twice: core fails it.
    pub fn hold_run_step(self: &Arc<Self>, id: i64) -> RunStepHeld {
        self.run_steps.lock().unwrap().insert(id);
        RunStepHeld { stream: self.clone(), id }
    }

    /// This connection's hello, and which offer it says.
    pub(crate) fn hello(&self, name: &str, machine: &str) -> (String, u64) {
        let hosted = self.hosted.lock().unwrap().clone().map(|f| f()).unwrap_or_default();
        let st = self.state.lock().unwrap();
        let mut hello = Hello::new(name, machine, &st.offer);
        hello.calls = hosted;
        hello.run_steps = self.run_steps.lock().unwrap().iter().copied().collect();
        (encode(pb::NodeHelloFrame::from(&hello)), st.offered)
    }

    pub fn is_up(&self) -> bool {
        *self.up.borrow()
    }

    /// Which connection this is (0 before the first).
    pub fn generation(&self) -> u64 {
        self.generation.load(Ordering::Relaxed)
    }

    /// How long core holds this node's panes when the stream drops, for the node to claim them back, as
    /// its last welcome said: none from a core that doesn't.
    pub fn pane_resume(&self) -> Option<Duration> {
        Some(self.pane_resume.load(Ordering::Relaxed)).filter(|ms| *ms > 0).map(Duration::from_millis)
    }

    /// How long core holds this node's terminals when the stream drops, for the node to claim them back, as
    /// its last welcome said: none from a core that doesn't.
    pub fn term_resume(&self) -> Option<Duration> {
        Some(self.term_resume.load(Ordering::Relaxed)).filter(|ms| *ms > 0).map(Duration::from_millis)
    }

    /// Follows the connection going up and down.
    pub fn watch_up(&self) -> watch::Receiver<bool> {
        self.up.subscribe()
    }

    /// Bytes waiting to be written to core.
    pub fn backlog(&self) -> usize {
        self.queued.load(Ordering::Relaxed)
    }

    /// From now on `term` and `term_ctl` frames from core go to `sink`.
    pub fn take_terminal_frames(&self, sink: mpsc::UnboundedSender<Value>) {
        self.state.lock().unwrap().terminals = Some(sink);
    }

    /// From now on `pane` and `pane_ctl` frames from core go to `sink`.
    pub fn take_pane_frames(&self, sink: mpsc::UnboundedSender<Value>) {
        self.state.lock().unwrap().panes = Some(sink);
    }

    /// From now on `call_relay` frames from core go to `sink` (callrelay.rs, VOICE-23).
    pub fn take_call_relay(&self, sink: mpsc::UnboundedSender<pb::CallRelayFrame>) {
        self.state.lock().unwrap().call_relay = Some(sink);
    }

    /// A `call_relay` frame up to core, when the stream is up; false when it isn't.
    pub fn send_call_relay(&self, f: pb::CallRelayFrame) -> bool {
        let frame = encode(f);
        let st = self.state.lock().unwrap();
        let Some(tx) = st.tx.as_ref() else { return false };
        let n = frame.len();
        let sent = tx.send(frame).is_ok();
        if sent {
            self.queued.fetch_add(n, Ordering::Relaxed);
        }
        sent
    }

    /// A post being written, as it is now (drafts.rs): it takes the place of its last frame if that hasn't gone, and
    /// goes only when nothing else waits to. While the stream is down it waits.
    pub fn send_draft(&self, f: pb::DraftFrame) {
        self.state.lock().unwrap().drafts.insert((f.run.id.clone(), f.call.clone()), f);
        self.drafted.notify_one();
    }

    /// The next of them to go.
    async fn next_draft(&self) -> String {
        loop {
            let next = self.state.lock().unwrap().drafts.pop_first();
            if let Some((_, f)) = next {
                return encode(f);
            }
            self.drafted.notified().await;
        }
    }

    /// From now on `config` frames from core (the person's app settings changed) go to `sink`.
    pub fn take_config_frames(&self, sink: mpsc::UnboundedSender<Value>) {
        self.state.lock().unwrap().config = Some(sink);
    }

    /// From now on `themes` frames from core (the person's own themes changed) go to `sink`.
    pub fn take_theme_frames(&self, sink: mpsc::UnboundedSender<Value>) {
        self.state.lock().unwrap().themes = Some(sink);
    }

    /// From now on each `vault` frame from core calls `changed`, as it's read (MB-730).
    pub fn on_vault_frames(&self, changed: VaultChanged) {
        self.state.lock().unwrap().vault = Some(changed);
    }

    /// From now on `refused` is called whenever core refuses this node's token (MB-730, shipwright's review [28970]):
    /// the stream's handshake answered 401 or 403, core closed it with 4401 or 4403, or a call made with the stream's
    /// own token was answered 401. What it does mustn't wait: it's called where that's found.
    pub fn on_refused(&self, refused: Refused) {
        self.state.lock().unwrap().refused = Some(refused);
    }

    fn refused(&self, why: &str) {
        warn!("core refused this node's token ({why})");
        let f = self.state.lock().unwrap().refused.clone();
        if let Some(f) = f {
            f();
        }
    }

    /// From now on `notes` and `syncs` frames from core go to `sink` (VEL-9).
    pub fn take_changes(&self, sink: mpsc::UnboundedSender<Changed>) {
        self.state.lock().unwrap().changes = Some(sink);
    }

    /// One frame that isn't a call (a terminal's or a pane's), given as today's object: it goes as its Frame when the
    /// stream is up. False when it wasn't sent: no stream, not one of stream.proto's frames, or over [`MAX_FRAME`].
    pub fn send_frame(&self, frame: String) -> bool {
        let Some(frame) = wire(&frame) else { return false };
        if frame.len() > MAX_FRAME {
            warn!("a {}-byte frame, over the stream's {MAX_FRAME}; not sent", frame.len());
            return false;
        }
        let st = self.state.lock().unwrap();
        let Some(tx) = st.tx.as_ref() else { return false };
        let n = frame.len();
        let sent = tx.send(frame).is_ok();
        if sent {
            self.queued.fetch_add(n, Ordering::Relaxed);
        }
        sent
    }

    /// Whether the node takes this kind of job now.
    pub fn takes(&self, kind: &str) -> bool {
        self.state.lock().unwrap().offer.kinds.iter().any(|k| k == kind)
    }

    /// The coding harnesses core last heard this node has (harnesses.rs).
    pub fn harnesses(&self) -> Vec<crate::harnesses::Installed> {
        self.state.lock().unwrap().offer.harnesses.clone()
    }

    /// Changes what the node takes. Core hears at once (`update`) when the stream is up, else in the
    /// next `hello`. Returns the new offer, and whether it went to core now.
    pub fn change_offer(&self, change: OfferChange) -> (Offer, bool) {
        let mut st = self.state.lock().unwrap();
        if let Some(k) = change.kinds {
            st.offer.kinds = clean_kinds(k);
        }
        if let Some(e) = change.extensions {
            st.offer.extensions = e;
        }
        if let Some(c) = change.harnesses {
            st.offer.harnesses = c;
        }
        let sent = self.offer_changed(&mut st);
        info!("now taking {:?}{}", st.offer.kinds, if sent { "" } else { " (core hears at the next connect)" });
        (st.offer.clone(), sent)
    }

    /// What the node says of its machine's settings changed (nodesettings.rs, MB-782): core hears at once, in an
    /// `update` with the whole offer, when the stream is up, else in the next `hello`. Whether it went now.
    pub fn report(&self, report: SettingsReport) -> bool {
        let mut st = self.state.lock().unwrap();
        st.offer.report = Some(report);
        self.offer_changed(&mut st)
    }

    /// The offer changed: counted, so a connection whose hello said an older one hears it, and sent if one is up.
    fn offer_changed(&self, st: &mut State) -> bool {
        st.offered += 1;
        let frame = encode(pb::UpdateFrame::from(&Update::new(&st.offer)));
        let n = frame.len();
        let sent = st.tx.as_ref().is_some_and(|tx| tx.send(frame).is_ok());
        if sent {
            self.queued.fetch_add(n, Ordering::Relaxed);
        }
        sent
    }

    /// One request to core's HTTP API, over the stream. Waits for the stream if it's down. One the node makes itself
    /// (with the stream's own token) that core refuses while the board moves to another core (409 `moving`, MB-1076)
    /// is sent again every [`MOVING_WAIT`], for half an hour; an agent's own call gets the refusal, to tell it.
    pub async fn call(
        &self,
        method: &str,
        path: &str,
        query: &Map<String, Value>,
        headers: &BTreeMap<String, String>,
        body: Option<&RawValue>,
    ) -> Result<Reply, CallError> {
        self.call_waiting(self.wait, method, path, query, headers, body).await
    }

    /// [`Stream::call`], waiting up to `wait` for the stream when it's down.
    async fn call_waiting(
        &self,
        wait: Duration,
        method: &str,
        path: &str,
        query: &Map<String, Value>,
        headers: &BTreeMap<String, String>,
        body: Option<&RawValue>,
    ) -> Result<Reply, CallError> {
        let own_token = !headers.keys().any(|k| k.eq_ignore_ascii_case("authorization"));
        for _ in 1..MOVING_TRIES {
            match self.call_once(wait, method, path, query, headers, body).await {
                Ok(r) if own_token && moving(&r) => {
                    info!("{method} {path}: the board is moving to another core; sent again in {MOVING_WAIT:?}");
                    sleep(MOVING_WAIT).await;
                }
                out => return out,
            }
        }
        self.call_once(wait, method, path, query, headers, body).await
    }

    /// [`Stream::call`], sent again each time the stream drops before its answer, once it's back, for [`RESEND_FOR`]
    /// from the first send; it waits for the stream all that while. Only for a call that's safe to make twice: one that
    /// only reads, or a write core makes once per its request_id, whose resend core answers with the first call's
    /// answer. It ends at once, lost, when `gone` turns true (the session that asked went: its run stopped) or the node
    /// stops.
    pub async fn call_resending(
        &self,
        method: &str,
        path: &str,
        query: &Map<String, Value>,
        headers: &BTreeMap<String, String>,
        body: Option<&RawValue>,
        mut gone: watch::Receiver<bool>,
    ) -> Result<Reply, CallError> {
        let started = Instant::now();
        let until = started + RESEND_FOR;
        let mut stopped = self.stopped.subscribe();
        let mut sent = 0u32;
        loop {
            let wait = until.saturating_duration_since(Instant::now());
            let out = tokio::select! {
                out = self.call_waiting(wait, method, path, query, headers, body) => out,
                _ = turned_true(&mut gone) => {
                    info!("{method} {path}: its session went; not sent again");
                    return Err(CallError::Lost);
                }
                _ = turned_true(&mut stopped) => {
                    info!("{method} {path}: the node is stopping; not sent again");
                    return Err(CallError::Lost);
                }
            };
            let secs = started.elapsed().as_secs_f64();
            match out {
                Err(CallError::Lost) if Instant::now() < until => {
                    sent += 1;
                    info!("{method} {path}: the stream dropped before its answer; sent again once it's back ({sent} so far, {secs:.0} s of {RESEND_FOR:?})");
                }
                // sent at least once, so core may have done it (a call never sent stays NotConnected: core never saw it)
                Err(CallError::Lost) => return Err(self.gave_up(method, path, secs)),
                Err(CallError::NotConnected) if sent > 0 => return Err(self.gave_up(method, path, secs)),
                out => return out,
            }
        }
    }

    fn gave_up(&self, method: &str, path: &str, secs: f64) -> CallError {
        warn!("{method} {path}: no answer in {secs:.0} s of sending it again; given up");
        CallError::GaveUp { secs: secs.round() as u32 }
    }

    async fn call_once(
        &self,
        wait: Duration,
        method: &str,
        path: &str,
        query: &Map<String, Value>,
        headers: &BTreeMap<String, String>,
        body: Option<&RawValue>,
    ) -> Result<Reply, CallError> {
        let started = Instant::now();
        let id = self.next_id.fetch_add(1, Ordering::Relaxed) + 1;
        let mut frame = encode(pb::CallFrame::from(&Call { id, method, path, query, headers, body }));
        if frame.len() > MAX_FRAME {
            warn!("{method} {path}: {} bytes, over the stream's {MAX_FRAME}; not sent", frame.len());
            return Err(CallError::TooBig);
        }
        let deadline = started + wait;
        let rx = loop {
            match self.hand_over(id, frame, path == "/mcp") {
                Ok(rx) => break rx,
                Err(f) => frame = f,
            }
            debug!("{method} {path}: waiting for the stream");
            let mut up = self.up.subscribe();
            if timeout_at(deadline, up.wait_for(|u| *u)).await.is_err() {
                warn!("{method} {path}: the stream didn't come up in {wait:?}");
                return Err(CallError::NotConnected);
            }
        };
        // a call with a session's own token says nothing of the stream's
        let own_token = !headers.keys().any(|k| k.eq_ignore_ascii_case("authorization"));
        let out = match timeout(CALL_TIMEOUT, rx).await {
            // core doesn't know the stream's own token now
            Ok(Ok(reply)) if reply.status == 401 && own_token => {
                self.refused(&format!("{method} {path} answered 401"));
                Ok(reply)
            }
            Ok(Ok(reply)) => Ok(reply),
            Ok(Err(_)) => Err(CallError::Lost),
            Err(_) => {
                self.state.lock().unwrap().pending.remove(&id);
                Err(CallError::TimedOut)
            }
        };
        let ms = started.elapsed().as_secs_f64() * 1000.0;
        match &out {
            Ok(r) if r.status >= 400 => info!("{method} {path} {} {ms:.1} ms", r.status),
            Ok(r) if started.elapsed() >= SLOW_CALL && !LONG_POLLS.iter().any(|p| path.starts_with(p)) => {
                info!("{method} {path} {} {ms:.1} ms (slow)", r.status)
            }
            Ok(r) => {
                debug!("{method} {path} {} {ms:.1} ms", r.status);
                self.count(method, path, ms);
            }
            Err(e) => warn!("{method} {path} failed: {e} ({ms:.1} ms)"),
        }
        out
    }

    /// A routine call, counted rather than logged (thread 6216: 93% of the Mac's node log, ~40,000 lines a
    /// day, was one line a call, and its log export logged itself into the next export); every
    /// [`SUMMARY_EVERY`] one line says the busiest routes' counts and times.
    fn count(&self, method: &str, path: &str, ms: f64) {
        let route = format!(
            "{method} {}",
            path.split('?')
                .next()
                .unwrap_or_default()
                .split('/')
                .map(|s| if !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()) { "N" } else { s })
                .collect::<Vec<_>>()
                .join("/")
        );
        let mut calls = self.calls.lock().unwrap();
        let c = calls.1.entry(route).or_insert((0, 0.0, 0.0));
        *c = (c.0 + 1, c.1 + ms, c.2.max(ms));
        if calls.0.elapsed() < SUMMARY_EVERY {
            return;
        }
        let mut busiest: Vec<(String, (u64, f64, f64))> = std::mem::take(&mut calls.1).into_iter().collect();
        calls.0 = Instant::now();
        drop(calls);
        busiest.sort_by_key(|b| std::cmp::Reverse(b.1 .0));
        let total: u64 = busiest.iter().map(|(_, c)| c.0).sum();
        let top: Vec<String> = busiest
            .iter()
            .take(8)
            .map(|(r, (n, sum, max))| format!("{r} {n}× {:.0} ms avg, {max:.0} max", sum / *n as f64))
            .collect();
        info!("calls to core in the last {} min: {total}; {}", SUMMARY_EVERY.as_secs() / 60, top.join("; "));
    }

    /// Queues a call on the open connection (in its fast lane when `urgent`), or gives the frame back when there's none.
    fn hand_over(&self, id: u64, frame: String, urgent: bool) -> Result<oneshot::Receiver<Reply>, String> {
        let mut st = self.state.lock().unwrap();
        let Some(tx) = st.urgent.as_ref().filter(|_| urgent).or(st.tx.as_ref()) else { return Err(frame) };
        let (otx, orx) = oneshot::channel();
        let n = frame.len();
        tx.send(frame).map_err(|e| e.0)?;
        self.queued.fetch_add(n, Ordering::Relaxed);
        st.pending.insert(id, otx);
        Ok(orx)
    }

    #[cfg(test)]
    fn attach(&self, tx: mpsc::UnboundedSender<String>, said: u64) {
        self.attach_lanes(tx, None, said)
    }

    /// The connection is up, with its fast lane. If what the node takes changed since its `hello`, core hears now.
    fn attach_lanes(
        &self,
        tx: mpsc::UnboundedSender<String>,
        urgent: Option<mpsc::UnboundedSender<String>>,
        said: u64,
    ) {
        let mut st = self.state.lock().unwrap();
        self.queued.store(0, Ordering::Relaxed);
        if st.offered != said {
            let frame = encode(pb::UpdateFrame::from(&Update::new(&st.offer)));
            self.queued.fetch_add(frame.len(), Ordering::Relaxed);
            let _ = tx.send(frame);
        }
        st.tx = Some(tx);
        st.urgent = urgent;
        self.generation.fetch_add(1, Ordering::Relaxed);
        self.up.send_replace(true);
    }

    /// The connection is gone: calls waiting on it fail (their senders drop), new ones wait.
    fn detach(&self) -> usize {
        let mut st = self.state.lock().unwrap();
        st.tx = None;
        st.urgent = None;
        self.queued.store(0, Ordering::Relaxed);
        self.up.send_replace(false);
        let n = st.pending.len();
        st.pending.clear();
        n
    }

    fn deliver(&self, id: u64, reply: Reply) -> bool {
        let tx = self.state.lock().unwrap().pending.remove(&id);
        tx.is_some_and(|tx| tx.send(reply).is_ok())
    }

    /// For other modules' tests: a connection that's up, whose frames come out of the receiver.
    #[cfg(test)]
    pub(crate) fn connect_for_test(&self) -> mpsc::UnboundedReceiver<String> {
        let (tx, rx) = mpsc::unbounded_channel();
        let said = self.state.lock().unwrap().offered;
        self.attach(tx, said);
        rx
    }

    /// For other modules' tests: the stream gone, as when core is unreachable.
    #[cfg(test)]
    pub(crate) fn disconnect_for_test(&self) {
        self.detach();
    }

    /// For other modules' tests: a frame core sent, read as the stream reads it.
    #[cfg(test)]
    pub(crate) fn core_sent_for_test(&self, today: &Value) {
        let (orders, _) = mpsc::unbounded_channel();
        self.on_frame(&serde_json::to_string(&frames::typed(today).expect("one of stream.proto's")).unwrap(), &orders);
    }

    /// For other modules' tests: a frame the node sent, as today's object (`{"t": "call", …}`), as their checks read it.
    #[cfg(test)]
    pub(crate) fn today_for_test(frame: &str) -> Value {
        let f = frames::read(frame).unwrap_or_else(|e| panic!("{frame} isn't a Frame: {e}"));
        frames::today(&f).unwrap_or_else(|| panic!("{frame} isn't one today's frames have"))
    }

    /// For other modules' tests: core's answer to call `id`.
    #[cfg(test)]
    pub(crate) fn answer_for_test(&self, id: u64, status: u16, body: &Value) -> bool {
        self.deliver(id, Reply { status, body: Some(serde_json::value::to_raw_value(body).unwrap()) })
    }

    /// Keeps the stream up until `shutdown` turns true. What core asks (commands, cancels) goes to `orders`.
    pub async fn run(
        self: Arc<Self>,
        link: Link,
        orders: mpsc::UnboundedSender<Order>,
        shutdown: watch::Receiver<bool>,
    ) {
        self.clone().keep_up(link, orders, shutdown).await;
        // calls waiting to be sent again end now, rather than with the process (the stream itself isn't detached:
        // terminals hand their shells on as it stops)
        self.stopped.send_replace(true);
    }

    async fn keep_up(
        self: Arc<Self>,
        link: Link,
        orders: mpsc::UnboundedSender<Order>,
        mut shutdown: watch::Receiver<bool>,
    ) {
        let mut backoff = Backoff::new(Duration::from_millis(500), Duration::from_secs(30));
        tokio::spawn(self.clone().watch_network(shutdown.clone()));
        let mut net = self.net.subscribe();
        loop {
            net.mark_unchanged();
            let mut welcomed = false;
            match self.session(&link, &orders, &mut shutdown, &mut welcomed).await {
                Ok(Ended::Shutdown) => return,
                Ok(Ended::Lost) => {}
                Err(e) if format!("{e:#}").contains(crate::pinned::KEY_CHANGED) => {
                    error!("stream: {e:#}. The node stops connecting there: join the board again (`pointman join`)");
                    self.detach();
                    return;
                }
                Err(e) => warn!("stream: {e:#}"),
            }
            let failed = self.detach();
            if failed > 0 {
                warn!("{failed} call(s) in flight failed with the stream");
            }
            if welcomed {
                backoff.reset();
            }
            let delay = backoff.next_delay();
            info!("reconnecting in {:.1} s", delay.as_secs_f64());
            tokio::select! {
                _ = sleep(delay) => {}
                Ok(()) = net.changed() => {
                    info!("the network changed: reconnecting now");
                    backoff.reset();
                }
                _ = stop_requested(&mut shutdown) => return,
            }
        }
    }

    /// One connection, from connecting until it ends.
    async fn session(
        &self,
        link: &Link,
        orders: &mpsc::UnboundedSender<Order>,
        shutdown: &mut watch::Receiver<bool>,
        welcomed: &mut bool,
    ) -> Result<Ended> {
        let started = Instant::now();
        let mut net = self.net.subscribe();
        // dials overlap (REDIAL_AFTER, and at once when the network changes); the first through says hello, the
        // rest are dropped before theirs, so core only ever hears one
        let mut dials = futures_util::stream::FuturesUnordered::new();
        dials.push(Box::pin(self.dial(link)));
        let mut redial = Instant::now() + REDIAL_AFTER;
        let ws = loop {
            tokio::select! {
                Some(dialed) = dials.next() => match dialed {
                    Ok(ws) => break ws,
                    Err(e) if dials.is_empty() => return Err(e),
                    Err(e) => debug!("stream: a dial failed, {} still dialing: {e:#}", dials.len()),
                },
                _ = tokio::time::sleep_until(redial), if dials.len() < MAX_DIALS => {
                    debug!("stream: not through in {REDIAL_AFTER:?}, dialing again beside it");
                    dials.push(Box::pin(self.dial(link)));
                    redial = Instant::now() + REDIAL_AFTER;
                }
                Ok(()) = net.changed(), if dials.len() < MAX_DIALS => {
                    info!("stream: the network changed while dialing, dialing again now");
                    dials.push(Box::pin(self.dial(link)));
                    redial = Instant::now() + REDIAL_AFTER;
                }
                _ = stop_requested(shutdown) => return Ok(Ended::Shutdown),
            }
        };
        drop(dials);
        let (mut sink, mut source) = ws.split();
        let (hello, said) = self.hello(&link.name, &link.machine);
        timeout(CONNECT_TIMEOUT, sink.send(Message::text(hello))).await.context("sending hello")??;

        // welcome (or core's reason for not)
        let welcome = timeout(CONNECT_TIMEOUT, async {
            loop {
                match source.next().await {
                    Some(Ok(Message::Text(t))) => match first_frame(t.as_str())? {
                        Some(K::NodeWelcome(w)) => return Ok(w),
                        Some(K::Error(e)) => bail!("core refused hello: {}", e.message),
                        _ => debug!("before welcome, ignoring a frame"),
                    },
                    Some(Ok(Message::Close(c))) => {
                        if refusal_close(&c) {
                            self.refused(&format!("closed before welcome, {}", close_text(&c)));
                        }
                        bail!("core closed the stream before welcome ({})", close_text(&c))
                    }
                    Some(Ok(_)) => {}
                    Some(Err(e)) => bail!("before welcome: {e}"),
                    None => bail!("core closed the stream before welcome"),
                }
            }
        })
        .await
        .map_err(|_| anyhow!("no welcome from core in {CONNECT_TIMEOUT:?}"))??;

        let ping = ping_interval(welcome.ping.as_option().map(frames::secs));
        let ms = |s: Option<f64>| s.filter(|s| s.is_finite() && *s > 0.0).map_or(0, |s| (s.min(600.0) * 1000.0) as u64);
        self.pane_resume.store(ms(welcome.pane_resume.as_option().map(frames::secs)), Ordering::Relaxed);
        self.term_resume.store(ms(welcome.term_resume.as_option().map(frames::secs)), Ordering::Relaxed);
        let dead = ping * DEAD_AFTER_PINGS;
        if welcome.protocol != PROTOCOL {
            warn!("core answered with protocol {}; this node speaks {PROTOCOL}", welcome.protocol);
        }
        let (tx, mut rx) = mpsc::unbounded_channel::<String>();
        let (fast, mut urgent) = mpsc::unbounded_channel::<String>();
        self.attach_lanes(tx, Some(fast), said);
        *welcomed = true;
        crate::agent_tools::reconnected(); // a job_ended may have been missed while it was down
        crate::members::welcomed(welcome.machine.as_option());
        info!(
            "connected to core {} as {} (machine {}, core {}, protocol {}, ping {:?}) in {:.0} ms",
            link.url,
            Some(welcome.node.as_str()).filter(|n| !n.is_empty()).unwrap_or(&link.name),
            link.machine,
            Some(welcome.core.as_str()).filter(|c| !c.is_empty()).unwrap_or("?"),
            welcome.protocol,
            ping,
            started.elapsed().as_secs_f64() * 1000.0
        );

        let mut pings = interval_at(Instant::now() + ping, ping);
        pings.set_missed_tick_behavior(MissedTickBehavior::Delay);
        let silence = sleep(dead);
        tokio::pin!(silence);
        // tokio's clock stops while a Mac sleeps, so `silence` alone would keep a stream core dropped meanwhile for
        // another 60 s of awake time; each ping looks at this one too (MB-577)
        let mut heard = Heard::at(asleep_or_awake());
        let mut last = Instant::now();
        // a write can't wait forever: a dead peer's full TCP window would otherwise hold the loop (and the silence
        // deadline); it's given what the slowest link we keep needs for its bytes (write_wait)
        macro_rules! write {
            ($msg:expr, $bytes:expr) => {
                let wait = write_wait($bytes);
                match timeout(wait, sink.send($msg)).await {
                    Ok(Ok(())) => {}
                    Ok(Err(e)) => bail!("writing to core: {e}"),
                    Err(_) => bail!("writing to core: stuck for {wait:?}"),
                }
            };
        }
        macro_rules! send {
            ($frame:expr) => {
                let frame: String = $frame;
                let n = frame.len();
                write!(Message::text(frame), n);
                let less = |q: usize| Some(q.saturating_sub(n));
                let _ = self.queued.fetch_update(Ordering::Relaxed, Ordering::Relaxed, less);
            };
        }
        // a ping after a network change wants an answer: anything from core in PONG_WAIT, else the stream is dead
        // (any frame pushes the deadline back to `dead`); a regular one leaves the deadline at `dead` of silence, so
        // a lossy link whose answers stall behind lost packets isn't hung up on mid-answer (MB-1140)
        macro_rules! ping {
            ($answer_soon:expr) => {
                write!(Message::Ping(Vec::new().into()), 0);
                let by = Instant::now() + PONG_WAIT;
                if $answer_soon && silence.deadline() > by {
                    silence.as_mut().reset(by);
                }
            };
        }
        loop {
            tokio::select! {
                biased;
                _ = stop_requested(shutdown) => {
                    let close = CloseFrame { code: CloseCode::Normal, reason: "node stopping".into() };
                    let _ = timeout(Duration::from_secs(1), sink.send(Message::Close(Some(close)))).await;
                    return Ok(Ended::Shutdown);
                }
                msg = source.next() => {
                    last = Instant::now();
                    silence.as_mut().reset(last + dead);
                    heard = Heard::at(asleep_or_awake());
                    match msg {
                        Some(Ok(Message::Text(t))) => self.on_frame(t.as_str(), orders),
                        Some(Ok(Message::Close(c))) => {
                            info!("core closed the stream ({})", close_text(&c));
                            if refusal_close(&c) {
                                self.refused(&format!("closed, {}", close_text(&c)));
                            }
                            return Ok(Ended::Lost);
                        }
                        Some(Ok(_)) => {}           // pings (answered by tungstenite), pongs
                        Some(Err(e)) => bail!("reading from core: {e}"),
                        None => bail!("core closed the connection"),
                    }
                }
                Some(frame) = urgent.recv() => {
                    send!(frame);
                }
                out = rx.recv() => match out {
                    Some(frame) => {
                        // what's waiting in the fast lane goes first
                        while let Ok(first) = urgent.try_recv() {
                            send!(first);
                        }
                        send!(frame);
                    }
                    None => return Ok(Ended::Lost),
                },
                _ = pings.tick() => {
                    if let Some(quiet) = heard.dead(asleep_or_awake(), dead) {
                        warn!("nothing from core for {:.0} s, this machine's sleep included: the stream is dead",
                              quiet.as_secs_f64());
                        return Ok(Ended::Lost);
                    }
                    ping!(false);
                }
                Ok(()) = net.changed() => {
                    // the connection may have gone with the old network, or not: a ping tells, in PONG_WAIT
                    info!("the network changed: checking the stream");
                    ping!(true);
                }
                _ = &mut silence => {
                    warn!("nothing from core for {:.0} s: the stream is dead", last.elapsed().as_secs_f64());
                    return Ok(Ended::Lost);
                }
                // last: only when nothing above is ready
                frame = self.next_draft() => {
                    let n = frame.len();
                    write!(Message::text(frame), n);
                }
            }
        }
    }

    /// One dial: TCP, TLS and the WebSocket handshake, within [`CONNECT_TIMEOUT`]. No hello yet.
    async fn dial(&self, link: &Link) -> Result<Ws> {
        let mut req = link.url.as_str().into_client_request().context("the stream URL")?;
        let auth = HeaderValue::from_str(&format!("Bearer {}", link.token)).map_err(|_| anyhow!("bad token"))?;
        req.headers_mut().insert("authorization", auth);
        req.headers_mut()
            .insert("user-agent", HeaderValue::from_static(concat!("pointman-node/", env!("CARGO_PKG_VERSION"))));
        let connector = link.tls.clone().map(tokio_tungstenite::Connector::Rustls);
        match timeout(CONNECT_TIMEOUT, tokio_tungstenite::connect_async_tls_with_config(req, None, true, connector))
            .await
        {
            Err(_) => bail!("connecting to {} timed out", link.url),
            Ok(Err(tungstenite::Error::Http(resp))) => {
                if matches!(resp.status().as_u16(), 401 | 403) {
                    self.refused(&format!("the stream's handshake: HTTP {}", resp.status()));
                }
                if let (410, Some(to)) = (resp.status().as_u16(), resp.headers().get("x-mb-moved-to")) {
                    moved(link, to.to_str().unwrap_or_default()).await;
                }
                bail!("core refused the stream: HTTP {}", resp.status())
            }
            Ok(Err(e)) => bail!("can't connect to {}: {e}", link.url),
            Ok(Ok((ws, _))) => Ok(ws),
        }
    }

    fn on_frame(&self, text: &str, orders: &mpsc::UnboundedSender<Order>) {
        let f = match frames::read(text) {
            Ok(f) => f,
            Err(e) => {
                warn!("a frame from core that isn't one ({e})");
                return;
            }
        };
        let Some(kind) = f.kind.as_ref() else {
            debug!("a frame of a kind this node doesn't know");
            return;
        };
        match kind {
            K::Term(_) | K::TermCtl(_) | K::Pane(_) | K::PaneCtl(_) | K::Config(_) | K::Themes(_) => {
                let (sink, what) = {
                    let st = self.state.lock().unwrap();
                    match kind {
                        K::Term(_) | K::TermCtl(_) => (st.terminals.clone(), "terminal's"),
                        K::Pane(_) | K::PaneCtl(_) => (st.panes.clone(), "pane's"),
                        K::Config(_) => (st.config.clone(), "config"),
                        _ => (st.themes.clone(), "themes"),
                    }
                };
                // the terminals, panes, settings and themes read today's objects
                match (sink, frames::today(&f)) {
                    (Some(sink), Some(v)) => {
                        let _ = sink.send(v);
                    }
                    (None, _) => debug!("a {what} frame, but nobody here takes them"),
                    (_, None) => debug!("a {what} frame this node doesn't read"),
                }
            }
            K::Reply(r) => {
                let Ok(status) = u16::try_from(r.status) else {
                    warn!("a reply to call {} with status {}", r.id, r.status);
                    return;
                };
                // the answer's JSON text, byte for byte as core's route gave it
                let body = match r.body.as_ref().map(|b| RawValue::from_string(b.clone())) {
                    None => None,
                    Some(Ok(raw)) => Some(raw),
                    Some(Err(e)) => {
                        warn!("a reply to call {} whose body isn't JSON ({e})", r.id);
                        None
                    }
                };
                if !self.deliver(r.id, Reply { status, body }) {
                    debug!("a reply to call {}, which nobody is waiting for", r.id);
                }
            }
            K::Command(c) => match frames::command_of(c) {
                Some(cmd) => {
                    crate::members::learn(&cmd.params);
                    let _ = orders.send(Order::Run(cmd));
                }
                None => warn!("a command whose id ({}) isn't a job's", c.id),
            },
            K::Cancel(c) => match frames::cancel_of(c) {
                Some(id) => {
                    let _ = orders.send(Order::Cancel(id));
                }
                None => warn!("a cancel whose id ({}) isn't a job's", c.job.id),
            },
            K::CallRelay(r) => {
                let sink = self.state.lock().unwrap().call_relay.clone();
                match sink {
                    Some(sink) => {
                        let _ = sink.send(pb::CallRelayFrame::clone(r));
                    }
                    None => debug!("a call_relay frame, but nobody here takes them"),
                }
            }
            K::Notes(_) | K::Syncs(_) => {
                let what = if matches!(kind, K::Notes(_)) { Changed::Notes } else { Changed::Syncs };
                match self.state.lock().unwrap().changes.as_ref() {
                    Some(sink) => {
                        let _ = sink.send(what);
                    }
                    None => debug!("a {what:?} frame, but nobody here takes them"),
                }
            }
            // a job one of this machine's agents asked for, on another machine, is over: its tool call hears (EXT-238)
            K::JobEnded(e) => match frames::ended_of(e) {
                Some((id, status, message, result)) => crate::agent_tools::ended(id, status, &message, result.as_ref()),
                None => warn!("a job_ended whose job ({}) or state isn't one", e.job.id),
            },
            K::Error(e) => warn!("core: {}", e.message),
            K::Vault(_) => match self.state.lock().unwrap().vault.clone() {
                Some(changed) => changed(),
                None => debug!("a vault frame, but nothing here keeps the vault"),
            },
            K::NodeWelcome(_) => debug!("a second welcome"),
            _ => debug!("ignoring a frame that isn't the node's"),
        }
    }
}

/// A Frame as the wire has it.
fn encode(kind: impl Into<pb::frame::Kind>) -> String {
    serde_json::to_string(&frames::frame(kind)).expect("a frame always encodes")
}

/// One of today's frames (a terminal's or a pane's) as it goes on the wire: its Frame. None, said in the log, when it
/// isn't one.
fn wire(today: &str) -> Option<String> {
    let v: Value = match serde_json::from_str(today) {
        Ok(v) => v,
        Err(e) => {
            warn!("a frame to send that isn't JSON ({e}): not sent");
            return None;
        }
    };
    match frames::typed(&v) {
        Some(f) => Some(serde_json::to_string(&f).expect("a frame always encodes")),
        None => {
            warn!("a {} frame that isn't one of stream.proto's: not sent", v["t"]);
            None
        }
    }
}

/// Core's first frame: a Frame's kind (its welcome, or why not). One with a `t` is protocol 1's, from a core from
/// before the switch, which has no other way to say it.
fn first_frame(text: &str) -> Result<Option<K>> {
    let v: Value = serde_json::from_str(text).context("a frame that isn't JSON")?;
    if v.get("t").is_some() {
        match v.get("error").and_then(Value::as_str) {
            Some(e) => bail!("{OLD_CORE} (it said: {e})"),
            None => bail!("{OLD_CORE}"),
        }
    }
    Ok(frames::read(text).context("a frame that isn't one of stream.proto's")?.kind)
}

/// Kinds as given, trimmed, without blanks or repeats.
pub fn clean_kinds<I: IntoIterator<Item = String>>(kinds: I) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for k in kinds {
        let k = k.trim().to_string();
        if !k.is_empty() && !out.contains(&k) {
            out.push(k);
        }
    }
    out
}

/// The ping interval `welcome` asks for, within 5–120 s (20 when it doesn't say): a core can't make
/// the node flood it, or stop noticing a dead stream.
pub fn ping_interval(asked: Option<f64>) -> Duration {
    asked.filter(|p| p.is_finite()).map(|p| Duration::from_secs_f64(p.clamp(5.0, 120.0))).unwrap_or(DEFAULT_PING)
}

/// A clock that goes on while the machine sleeps (macOS's CLOCK_MONOTONIC, Linux's CLOCK_BOOTTIME), unlike
/// tokio's: on a Mac that stops with the machine (CLOCK_UPTIME_RAW), so a Mac that slept 30 minutes in short dark
/// wakes would never add up a minute of silence (MB-577: James's Air kept a dead stream for 31 minutes).
#[cfg(unix)]
pub fn asleep_or_awake() -> Duration {
    #[cfg(target_os = "linux")]
    const CLOCK: libc::clockid_t = libc::CLOCK_BOOTTIME;
    #[cfg(not(target_os = "linux"))]
    const CLOCK: libc::clockid_t = libc::CLOCK_MONOTONIC;
    let mut ts = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    // SAFETY: a clock every supported system has, and a timespec to fill
    if unsafe { libc::clock_gettime(CLOCK, &mut ts) } != 0 {
        return Duration::ZERO;
    }
    Duration::new(ts.tv_sec.max(0) as u64, ts.tv_nsec.clamp(0, 999_999_999) as u32)
}

/// Windows: GetTickCount64, which goes on while the machine sleeps.
#[cfg(windows)]
pub fn asleep_or_awake() -> Duration {
    // SAFETY: takes nothing and can't fail
    Duration::from_millis(unsafe { windows_sys::Win32::System::SystemInformation::GetTickCount64() })
}

/// When core was last heard, on [`asleep_or_awake`]'s clock.
#[derive(Debug, Clone, Copy)]
struct Heard(Duration);

impl Heard {
    fn at(now: Duration) -> Heard {
        Heard(now)
    }

    /// How long core has been silent at `now`, once that's `dead` or more (a clock that failed, read as zero,
    /// never is).
    fn dead(self, now: Duration, dead: Duration) -> Option<Duration> {
        Some(now.saturating_sub(self.0)).filter(|quiet| *quiet >= dead)
    }
}

/// Returns once `shutdown` turns true (or its sender is gone).
async fn stop_requested(shutdown: &mut watch::Receiver<bool>) {
    let _ = shutdown.wait_for(|s| *s).await;
}

/// Returns once `flag` turns true; never, if its sender goes without saying so.
async fn turned_true(flag: &mut watch::Receiver<bool>) {
    if flag.wait_for(|f| *f).await.is_err() {
        std::future::pending::<()>().await;
    }
}

fn close_text(c: &Option<CloseFrame>) -> String {
    match c {
        Some(c) if c.reason.is_empty() => format!("code {}", u16::from(c.code)),
        Some(c) => format!("code {}: {}", u16::from(c.code), c.reason),
        None => "no close code".into(),
    }
}

/// How long a write of `bytes` may take before the stream is dead: [`WRITE_WAIT`], plus a second for each
/// [`SLOWEST_LINK`] bytes.
pub fn write_wait(bytes: usize) -> Duration {
    WRITE_WAIT + Duration::from_secs_f64(bytes as f64 / SLOWEST_LINK as f64)
}

/// Exponential backoff with "equal jitter": each delay is half the step plus a random part of the
/// other half, so a core restart isn't met by every node at the same instant.
pub struct Backoff {
    base: Duration,
    cap: Duration,
    attempt: u32,
    rng: u64,
}

impl Backoff {
    pub fn new(base: Duration, cap: Duration) -> Self {
        let seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(1)
            ^ ((std::process::id() as u64) << 32);
        Backoff { base, cap, attempt: 0, rng: seed | 1 }
    }

    pub fn reset(&mut self) {
        self.attempt = 0;
    }

    pub fn next_delay(&mut self) -> Duration {
        let step = self.base.saturating_mul(1u32 << self.attempt.min(16)).min(self.cap);
        self.attempt = self.attempt.saturating_add(1);
        // xorshift64*
        self.rng ^= self.rng >> 12;
        self.rng ^= self.rng << 25;
        self.rng ^= self.rng >> 27;
        let r = self.rng.wrapping_mul(0x2545_F491_4F6C_DD1D);
        let frac = (r >> 11) as f64 / (1u64 << 53) as f64;
        step / 2 + step.mul_f64(frac / 2.0)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// A board on your Wi-Fi (MB-1012): with agent.toml's pin, core's host takes that key alone; another key stops the
    /// stream for good, with the line saying why, rather than trying the system's roots. Without a pin, as before.
    #[tokio::test]
    async fn with_a_pin_the_stream_trusts_that_key_alone_and_stops_on_another() {
        use crate::pinned::tests::{board, handshake, KEY_A, KEY_B, OTHER, PIN, PINNED};
        let pin = crate::pinned::Pin::new("https://127.0.0.1:8443", Some(PIN)).unwrap().unwrap();
        let pinned = tls_config_for(Some(&pin)).unwrap();
        assert_eq!(pinned.crypto_provider().kx_groups[0].name(), rustls::NamedGroup::X25519MLKEM768);
        let ours = board(PINNED, KEY_A);
        handshake(pinned.clone(), &ours, "127.0.0.1").unwrap();
        let e = handshake(tls_config_for(None).unwrap(), &ours, "127.0.0.1").unwrap_err(); // no pin: the roots
        assert!(!e.contains(crate::pinned::KEY_CHANGED) && e.contains("invalid peer certificate"), "{e}");

        let theirs = board(OTHER, KEY_B);
        let link = Link {
            url: format!("{}/v1/stream", theirs.replace("https://", "wss://")),
            token: "t".into(),
            name: "nixos".into(),
            machine: "nixos".into(),
            tls: Some(pinned),
            config: None,
        };
        let s = Stream::with_wait(Duration::from_millis(10), Offer::default());
        let (_stop_tx, stop) = watch::channel(false);
        let (orders, _) = mpsc::unbounded_channel();
        // run returns by itself: no reconnecting to a board that answers with another key
        tokio::time::timeout(Duration::from_secs(10), s.run(link, orders, stop)).await.expect("the stream stopped");
    }

    /// The stream offers the hybrid post-quantum key exchange first, so a recorded session can't be opened later.
    #[test]
    fn tls_offers_the_post_quantum_key_exchange_first() {
        let first = tls_config().unwrap().crypto_provider().kx_groups[0].name();
        assert_eq!(first, rustls::NamedGroup::X25519MLKEM768);
    }

    fn raw(s: &str) -> Box<RawValue> {
        RawValue::from_string(s.to_string()).unwrap()
    }

    /// Routine calls are counted by route, ids folded (`/runs/1928` is `/runs/N`), until the summary
    /// line, which starts the count again.
    #[tokio::test]
    async fn routine_calls_are_counted_by_route_and_summed_up_every_ten_minutes() {
        let s = Stream::with_wait(Duration::from_millis(10), Offer::default());
        s.count("PATCH", "/v1/node/runs/1928", 240.0);
        s.count("PATCH", "/v1/node/runs/1929?x=1", 260.0);
        s.count("GET", "/v1/node/vault/linear.work", 300.0);
        {
            let calls = s.calls.lock().unwrap();
            assert_eq!(calls.1.get("PATCH /v1/node/runs/N"), Some(&(2, 500.0, 260.0)));
            assert_eq!(calls.1.get("GET /v1/node/vault/linear.work"), Some(&(1, 300.0, 300.0)));
        }
        s.calls.lock().unwrap().0 = Instant::now() - SUMMARY_EVERY;
        s.count("POST", "/v1/node/agent/heartbeat", 250.0); // the summary: counting starts again
        let calls = s.calls.lock().unwrap();
        assert!(calls.1.is_empty() && calls.0.elapsed() < Duration::from_secs(1), "{:?}", calls.1);
    }

    #[test]
    fn silence_counts_the_time_asleep() {
        let dead = DEFAULT_PING * DEAD_AFTER_PINGS;
        let t = Duration::from_secs(5_000);
        let heard = Heard::at(t);
        assert_eq!(heard.dead(t + Duration::from_secs(59), dead), None);
        assert_eq!(heard.dead(t + dead, dead), Some(dead));
        // a Mac that slept 30 minutes: its first ping after waking finds the stream dead, whatever tokio's clock says
        assert_eq!(heard.dead(t + Duration::from_secs(1_800), dead), Some(Duration::from_secs(1_800)));
        assert_eq!(heard.dead(Duration::ZERO, dead), None, "a clock that failed never kills the stream");
        // the clock itself keeps up with tokio's while awake
        let (a, i) = (asleep_or_awake(), std::time::Instant::now());
        std::thread::sleep(Duration::from_millis(30));
        let (b, j) = (asleep_or_awake(), std::time::Instant::now());
        assert!(a > Duration::ZERO && b >= a + Duration::from_millis(25), "{a:?} {b:?}");
        assert!((b - a).abs_diff(j - i) < Duration::from_millis(20), "{:?} vs {:?}", b - a, j - i);
    }

    /// A stream core refuses at its handshake (a revoked token: core's stream.py closes before accepting, which is
    /// HTTP 403) says so to whoever asked (MB-730: the vault cache empties).
    #[tokio::test]
    async fn a_handshake_core_refuses_is_said_as_a_refusal() {
        use tokio_tungstenite::tungstenite::handshake::server::{ErrorResponse, Request, Response};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            while let Ok((tcp, _)) = listener.accept().await {
                #[allow(clippy::result_large_err)]
                let refuse = |_: &Request, _: Response| {
                    let mut e = ErrorResponse::new(Some("no".into()));
                    *e.status_mut() = tungstenite::http::StatusCode::FORBIDDEN;
                    Err(e)
                };
                let _ = tokio_tungstenite::accept_hdr_async(tcp, refuse).await;
            }
        });
        let s = Stream::with_wait(Duration::from_millis(10), Offer::default());
        let (tx, mut said) = mpsc::unbounded_channel();
        s.on_refused(Arc::new(move || {
            let _ = tx.send(());
        }));
        let link = Link {
            url: format!("ws://{addr}/v1/stream"),
            token: "revoked".into(),
            name: "studio".into(),
            machine: "studio".into(),
            tls: None,
            config: None,
        };
        let (stop_tx, stop) = watch::channel(false);
        let (orders, _) = mpsc::unbounded_channel();
        let running = tokio::spawn(s.clone().run(link, orders, stop));
        tokio::time::timeout(Duration::from_secs(5), said.recv()).await.expect("said as a refusal").unwrap();
        let _ = stop_tx.send(true);
        let _ = tokio::time::timeout(Duration::from_secs(5), running).await;
        // a close core makes for that reason is one too, and an ordinary one isn't
        let close = |code: u16| Some(CloseFrame { code: CloseCode::from(code), reason: "".into() });
        assert!(refusal_close(&close(4401)) && refusal_close(&close(4403)));
        assert!(!refusal_close(&close(1000)) && !refusal_close(&close(4429)) && !refusal_close(&None));
    }

    /// Core answering the handshake that the board moved (410, X-MB-Moved-To): agent.toml follows it, the rest kept.
    #[tokio::test]
    async fn a_handshake_saying_the_board_moved_is_followed() {
        use tokio_tungstenite::tungstenite::handshake::server::{ErrorResponse, Request, Response};
        let (new, _) = crate::cli::setup::core_answering(200);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let to = new.clone();
        tokio::spawn(async move {
            while let Ok((tcp, _)) = listener.accept().await {
                let to = to.clone();
                #[allow(clippy::result_large_err)]
                let moved = move |_: &Request, _: Response| {
                    let mut e = ErrorResponse::new(Some("moved".into()));
                    *e.status_mut() = tungstenite::http::StatusCode::GONE;
                    e.headers_mut().insert("x-mb-moved-to", to.parse().unwrap());
                    Err(e)
                };
                let _ = tokio_tungstenite::accept_hdr_async(tcp, moved).await;
            }
        });
        let toml = std::env::temp_dir().join(format!("pointman-moved-{}.toml", std::process::id()));
        std::fs::write(&toml, format!("server = \"http://{addr}\"\ntoken = \"t\"\n")).unwrap();
        let link = Link {
            url: format!("ws://{addr}/v1/stream"),
            token: "t".into(),
            name: "studio".into(),
            machine: "studio".into(),
            tls: None,
            config: Some(toml.clone()),
        };
        let s = Stream::with_wait(Duration::from_millis(10), Offer::default());
        let (stop_tx, stop) = watch::channel(false);
        let (orders, _) = mpsc::unbounded_channel();
        let running = tokio::spawn(s.run(link, orders, stop));
        let followed = format!("server = \"{new}\"\ntoken = \"t\"\n");
        for _ in 0..100 {
            if std::fs::read_to_string(&toml).unwrap() == followed {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let _ = stop_tx.send(true);
        let _ = tokio::time::timeout(Duration::from_secs(5), running).await;
        assert_eq!(std::fs::read_to_string(&toml).unwrap(), followed);
    }

    /// A call of the node's own that core refuses while the board moves (409 `moving`) is sent again until it's taken;
    /// one with an agent's own token, or any other 409, is answered at once.
    #[tokio::test]
    async fn the_nodes_own_calls_are_sent_again_while_the_board_moves() {
        let s = Stream::with_wait(Duration::from_millis(200), Offer::default());
        let mut rx = s.connect_for_test();
        let (agents, query) = (BTreeMap::from([("Authorization".to_string(), "Bearer x".to_string())]), Map::new());
        for (headers, code, sent) in [(BTreeMap::new(), "moving", 2), (agents, "moving", 1), (BTreeMap::new(), "conflict", 1)] {
            let call = s.call("PUT", "/v1/node/needs", &query, &headers, None);
            let answer = async {
                for n in 1..=sent {
                    let raw = tokio::time::timeout(Duration::from_secs(2), rx.recv()).await.unwrap().unwrap();
                    let id = Stream::today_for_test(&raw)["id"].as_u64().unwrap();
                    let (status, body) = if n == 1 { (409, json!({"error": {"code": code}})) } else { (200, json!({})) };
                    assert!(s.answer_for_test(id, status, &body));
                }
            };
            let (got, ()) = tokio::join!(call, answer);
            assert_eq!(got.unwrap().status, if sent == 2 { 200 } else { 409 }, "{code}");
        }
    }

    /// A call core answers 401 is a refusal of the stream's own token; one made with a session's own token isn't.
    #[tokio::test]
    async fn a_call_answered_401_with_the_streams_token_is_a_refusal() {
        let s = Stream::with_wait(Duration::from_millis(200), Offer::default());
        let refusals = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let n = refusals.clone();
        s.on_refused(Arc::new(move || {
            n.fetch_add(1, Ordering::Relaxed);
        }));
        let mut rx = s.connect_for_test();
        let session = BTreeMap::from([("Authorization".to_string(), "Bearer x".to_string())]);
        let query = Map::new();
        for (headers, refused) in [(BTreeMap::new(), 1), (session, 1)] {
            let call = s.call("GET", "/v1/node/vault/rota.work", &query, &headers, None);
            let answer = async {
                let raw = tokio::time::timeout(Duration::from_secs(2), rx.recv()).await.unwrap().unwrap();
                let f = Stream::today_for_test(&raw);
                assert!(s.answer_for_test(f["id"].as_u64().unwrap(), 401, &json!({"detail": "revoked?"})));
            };
            let (got, ()) = tokio::join!(call, answer);
            assert_eq!(got.unwrap().status, 401);
            assert_eq!(refusals.load(Ordering::Relaxed), refused);
        }
    }

    #[test]
    fn ping_is_kept_within_bounds() {
        assert_eq!(ping_interval(None), Duration::from_secs(20));
        assert_eq!(ping_interval(Some(20.0)), Duration::from_secs(20));
        assert_eq!(ping_interval(Some(0.01)), Duration::from_secs(5));
        assert_eq!(ping_interval(Some(-3.0)), Duration::from_secs(5));
        assert_eq!(ping_interval(Some(1e9)), Duration::from_secs(120));
        assert_eq!(ping_interval(Some(f64::NAN)), Duration::from_secs(20));
        assert_eq!(ping_interval(Some(f64::INFINITY)), Duration::from_secs(20));
    }

    #[test]
    fn backoff_grows_jitters_and_caps() {
        let mut b = Backoff::new(Duration::from_millis(500), Duration::from_secs(30));
        let d: Vec<Duration> = (0..12).map(|_| b.next_delay()).collect();
        assert!(d[0] >= Duration::from_millis(250) && d[0] <= Duration::from_millis(500), "{:?}", d[0]);
        assert!(d[3] >= Duration::from_secs(2) && d[3] <= Duration::from_secs(4), "{:?}", d[3]);
        for x in &d {
            assert!(*x <= Duration::from_secs(30));
        }
        assert!(d[11] >= Duration::from_secs(15));
        b.reset();
        assert!(b.next_delay() <= Duration::from_millis(500));
    }

    /// Calls in flight at once, answered out of order, each find their own reply.
    #[tokio::test]
    async fn replies_match_calls_out_of_order() {
        let s = Stream::with_wait(Duration::from_secs(1), Offer::default());
        let (tx, mut rx) = mpsc::unbounded_channel();
        s.attach(tx, 0);
        let h = BTreeMap::new();
        let mut calls = Vec::new();
        for n in 0..3 {
            let s = s.clone();
            let h = h.clone();
            calls.push(tokio::spawn(async move {
                let body = raw(&format!("{{\"n\":{n}}}"));
                s.call("POST", "/mcp", &Map::new(), &h, Some(&body)).await
            }));
        }
        // read the three frames, then answer them last-first, echoing each body
        let mut frames = Vec::new();
        for _ in 0..3 {
            let f = Stream::today_for_test(&rx.recv().await.unwrap());
            assert_eq!(f["t"], "call");
            frames.push(f);
        }
        for f in frames.iter().rev() {
            let id = f["id"].as_u64().unwrap();
            assert!(s.deliver(id, Reply { status: 200, body: Some(raw(&f["body"].to_string())) }));
        }
        for (n, c) in calls.into_iter().enumerate() {
            let r = c.await.unwrap().unwrap();
            let body: Value = serde_json::from_str(r.body.unwrap().get()).unwrap();
            assert_eq!(body["n"], n);
        }
        // a reply nobody waits for is dropped
        assert!(!s.deliver(999, Reply { status: 200, body: None }));
    }

    #[test]
    fn each_hello_names_the_run_steps_held_then() {
        let s = Stream::with_wait(Duration::from_secs(1), Offer::default());
        let steps = |s: &Stream| -> Value { serde_json::from_str::<Value>(&s.hello("studio", "studio").0).unwrap() };
        assert!(steps(&s)["nodeHello"].get("runSteps").is_none());
        let (a, b) = (s.hold_run_step(812), s.hold_run_step(815));
        assert_eq!(steps(&s)["nodeHello"]["runSteps"], json!([{"id": "job_812"}, {"id": "job_815"}]));
        // reported: not held
        drop(a);
        assert_eq!(steps(&s)["nodeHello"]["runSteps"], json!([{"id": "job_815"}]));
        drop(b);
        assert!(steps(&s)["nodeHello"].get("runSteps").is_none());
    }

    #[test]
    fn offer_changes_go_to_core_now_or_at_the_next_hello() {
        let s =
            Stream::with_wait(Duration::from_secs(1), Offer { kinds: vec!["node_ping".into()], ..Default::default() });
        // not connected: kept for the next hello
        let (offer, sent) = s.change_offer(OfferChange {
            kinds: Some(vec![" node_ping".into(), "rescan".into(), "".into(), "rescan".into()]),
            ..Default::default()
        });
        assert_eq!((offer.kinds.as_slice(), sent), (&["node_ping".to_string(), "rescan".to_string()][..], false));
        // a connection whose hello said the old offer hears the new one first thing
        let (tx, mut rx) = mpsc::unbounded_channel();
        s.attach(tx, 0);
        assert_eq!(rx.try_recv().unwrap(), r#"{"update":{"offer":{"kinds":["node_ping","rescan"]}}}"#);
        // connected: at once
        let (_, sent) = s.change_offer(OfferChange { kinds: Some(vec![]), ..Default::default() });
        assert!(sent);
        assert_eq!(rx.try_recv().unwrap(), r#"{"update":{"offer":{}}}"#);
    }

    #[tokio::test]
    async fn oversized_calls_are_refused_before_they_go() {
        let s = Stream::with_wait(Duration::from_secs(1), Offer::default());
        let (tx, mut rx) = mpsc::unbounded_channel();
        s.attach(tx, 0);
        let big = raw(&format!("\"{}\"", "x".repeat(MAX_FRAME)));
        assert_eq!(
            s.call("POST", "/mcp", &Map::new(), &BTreeMap::new(), Some(&big)).await.unwrap_err(),
            CallError::TooBig
        );
        assert!(rx.try_recv().is_err(), "nothing went out");
    }

    #[tokio::test]
    async fn calls_fail_when_the_stream_drops() {
        let s = Stream::with_wait(Duration::from_secs(1), Offer::default());
        let (tx, mut rx) = mpsc::unbounded_channel();
        s.attach(tx, 0);
        let c = {
            let s = s.clone();
            tokio::spawn(async move { s.call("GET", "/x", &Map::new(), &BTreeMap::new(), None).await })
        };
        rx.recv().await.unwrap();
        assert_eq!(s.detach(), 1);
        assert_eq!(c.await.unwrap().unwrap_err(), CallError::Lost);
    }

    #[tokio::test]
    async fn calls_wait_for_the_stream_then_give_up() {
        let s = Stream::with_wait(Duration::from_millis(300), Offer::default());
        let t = Instant::now();
        assert_eq!(
            s.call("GET", "/x", &Map::new(), &BTreeMap::new(), None).await.unwrap_err(),
            CallError::NotConnected
        );
        assert!(t.elapsed() >= Duration::from_millis(300));

        // and one that's waiting goes out as soon as the stream is up
        let s = Stream::with_wait(Duration::from_secs(5), Offer::default());
        let c = {
            let s = s.clone();
            tokio::spawn(async move { s.call("GET", "/x", &Map::new(), &BTreeMap::new(), None).await })
        };
        tokio::time::sleep(Duration::from_millis(50)).await;
        let (tx, mut rx) = mpsc::unbounded_channel();
        s.attach(tx, 0);
        let f = Stream::today_for_test(&rx.recv().await.unwrap());
        s.deliver(f["id"].as_u64().unwrap(), Reply { status: 204, body: None });
        assert_eq!(c.await.unwrap().unwrap().status, 204);
    }

    #[test]
    fn frames_route_replies_and_commands() {
        let s = Stream::with_wait(Duration::from_secs(1), Offer::default());
        let (ctx, mut crx) = mpsc::unbounded_channel();
        s.on_frame(
            r#"{"command": {"id": "job_412", "kind": "node_ping", "params": {"nodePing": {"delayMs": "1.500s"}},
                "machine": {"name": "studio"}, "createdAt": "2026-10-24T05:02:00.250Z", "createdBy": {"id": "mem_3", "name": "scene"}}}"#,
            &ctx,
        );
        let Ok(Order::Run(c)) = crx.try_recv() else { panic!("a command") };
        assert_eq!((c.id, c.kind.as_str(), c.machine.as_deref()), (412, "node_ping", Some("studio")));
        assert_eq!((c.created_at, c.created_by.as_deref()), (Some(1_792_818_120.25), Some("scene")));
        assert_eq!(c.params, serde_json::json!({"delayMs": "1.500s"}), "its kind's member");
        // an extension's own kind: its object, whole numbers as integers
        s.on_frame(
            r#"{"command": {"id": "job_5", "kind": "rota.status", "params": {"extension": {"week": 43}}}}"#,
            &ctx,
        );
        let Ok(Order::Run(c)) = crx.try_recv() else { panic!("a command") };
        assert_eq!(c.params, serde_json::json!({"week": 43}));
        s.on_frame(r#"{"cancel": {"job": {"id": "job_412"}}}"#, &ctx);
        assert!(matches!(crx.try_recv(), Ok(Order::Cancel(412))));
        s.on_frame(r#"{"command": {"id": "job_x", "kind": "node_ping"}}"#, &ctx); // not a job's id: dropped
        s.on_frame(r#"{"t": "command", "id": 413, "kind": "node_ping", "params": {}}"#, &ctx); // protocol 1's: not a Frame's kind
        s.on_frame(r#"{"hologram": {"id": "h_1"}}"#, &ctx); // a kind from a later core: skipped
        s.on_frame("not json", &ctx);
        assert!(crx.try_recv().is_err());
        // a reply's body: its JSON text, byte for byte
        let (tx, _rx) = mpsc::unbounded_channel();
        s.attach(tx, 0);
        let (otx, orx) = oneshot::channel();
        s.state.lock().unwrap().pending.insert(7, otx);
        s.on_frame(r#"{"reply": {"id": "7", "status": 200, "body": "{\"ok\": true,  \"n\": 3}"}}"#, &ctx);
        let reply = orx.blocking_recv().unwrap();
        assert_eq!((reply.status, reply.body.unwrap().get()), (200, r#"{"ok": true,  "n": 3}"#));
    }

    #[test]
    fn core_from_before_the_switch_is_told_apart() {
        let e = first_frame(r#"{"t": "error", "error": "core speaks protocol [1]; say hello with one of them"}"#)
            .unwrap_err()
            .to_string();
        assert_eq!(e, "core speaks the old stream protocol; update core (it said: core speaks protocol [1]; say hello with one of them)");
        let e = first_frame(r#"{"t": "welcome", "protocol": 1, "core": "0.1.0", "node": "studio", "ping": 20}"#);
        assert_eq!(e.unwrap_err().to_string(), OLD_CORE);
        let w = first_frame(r#"{"nodeWelcome": {"protocol": 2, "core": "0.1.0", "node": "studio", "ping": "20s"}}"#);
        let Some(K::NodeWelcome(w)) = w.unwrap() else { panic!("a welcome") };
        assert_eq!((w.protocol, ping_interval(w.ping.as_option().map(frames::secs))), (2, Duration::from_secs(20)));
        let Some(K::Error(e)) = first_frame(r#"{"error": {"message": "no such machine"}}"#).unwrap() else {
            panic!("an error")
        };
        assert_eq!(e.message, "no such machine");
    }

    #[test]
    fn terminal_frames_go_to_the_terminals_as_todays_and_out_as_frames() {
        let s = Stream::with_wait(Duration::from_secs(1), Offer::default());
        let (ctx, mut crx) = mpsc::unbounded_channel();
        let term = r#"{"term": {"terminal": {"id": "term_1"}, "seq": "3", "data": "AA=="}}"#;
        // nobody takes them yet: dropped, never read as a command
        s.on_frame(term, &ctx);
        let (ttx, mut trx) = mpsc::unbounded_channel();
        s.take_terminal_frames(ttx);
        s.on_frame(term, &ctx);
        s.on_frame(r#"{"termCtl": {"terminal": {"id": "term_1"}, "keys": {"on": true}}}"#, &ctx);
        assert_eq!(trx.try_recv().unwrap(), serde_json::json!({"t": "term", "id": "term_1", "seq": 3, "data": "AA=="}));
        assert_eq!(
            trx.try_recv().unwrap(),
            serde_json::json!({"t": "term_ctl", "id": "term_1", "op": "keys", "on": true})
        );
        assert!(trx.try_recv().is_err() && crx.try_recv().is_err());
        // out: only while the stream is up, as its Frame, and counted until written
        let today = r#"{"t":"term","id":"term_1","seq":3,"data":"AA=="}"#;
        assert!(!s.send_frame(today.into()));
        let (tx, mut rx) = mpsc::unbounded_channel();
        s.attach(tx, 0);
        assert!(s.send_frame(today.into()));
        let sent = rx.try_recv().unwrap();
        assert_eq!(sent, r#"{"term":{"terminal":{"id":"term_1"},"seq":"3","data":"AA=="}}"#);
        assert_eq!(s.backlog(), sent.len());
        // one that isn't a frame (no data), or is too big, isn't sent
        assert!(!s.send_frame(r#"{"t":"term","id":"term_1","seq":4}"#.into()));
        let big = format!(r#"{{"t":"term","id":"term_1","seq":5,"data":"{}"}}"#, "AAAA".repeat(MAX_FRAME / 4));
        assert!(!s.send_frame(big));
        assert!(rx.try_recv().is_err());
    }

    /// What a fake core does with each connection, in the order they come.
    #[derive(Clone, Copy, PartialEq)]
    enum Conn {
        /// Takes the TCP connection and says nothing: a dial whose packets were lost.
        Hang,
        /// Closes it at once: a dial that fails fast.
        Drop,
        /// Welcomes the node (pings every 5 s), then reads on: pongs go back, as from a working core.
        Welcome,
        /// Welcomes it, then never reads again (no pongs) but sends a frame every 300 ms: a slow, busy link.
        Busy,
        /// Welcomes it, then neither reads nor sends: a link gone dead under an open connection.
        Silent,
        /// Welcomes it, says nothing for [`STALL`] (past a ping and its PONG_WAIT, short of `dead`), then is [`Conn::Busy`]:
        /// a lossy link whose answers stalled behind lost packets, then came (MB-1140).
        Stall,
        /// Welcomes it, then keeps the text frames it reads, in order, in [`RECORDED`].
        Record,
    }

    static RECORDED: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

    /// The fake core's ping interval (its welcome says 5 s), and so its `dead`: three of them.
    const FAKE_PING: Duration = Duration::from_secs(5);
    const FAKE_DEAD: Duration = Duration::from_secs(15);
    /// How long [`Conn::Stall`] says nothing: past the first ping and its PONG_WAIT (6 s), short of FAKE_DEAD.
    const STALL: Duration = Duration::from_secs(11);

    /// A fake core on a local port, each connection as `plan` says (the last one for the rest). It counts the
    /// connections it took and the hellos it heard.
    async fn fake_core(plan: Vec<Conn>) -> (Link, Arc<AtomicUsize>, Arc<AtomicUsize>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (took, hellos) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let (t, h) = (took.clone(), hellos.clone());
        tokio::spawn(async move {
            let mut held = Vec::new();
            while let Ok((tcp, _)) = listener.accept().await {
                let n = t.fetch_add(1, Ordering::SeqCst);
                let how = *plan.get(n).or(plan.last()).unwrap();
                match how {
                    Conn::Hang => held.push(tcp),
                    Conn::Drop => drop(tcp),
                    _ => {
                        let h = h.clone();
                        tokio::spawn(async move {
                            let mut ws = tokio_tungstenite::accept_async(tcp).await.unwrap();
                            ws.next().await; // the hello
                            h.fetch_add(1, Ordering::SeqCst);
                            let welcome = r#"{"nodeWelcome":{"protocol":2,"core":"fake","node":"studio","ping":"5s"}}"#;
                            ws.send(Message::text(welcome)).await.unwrap();
                            match how {
                                Conn::Welcome => while let Some(Ok(_)) = ws.next().await {},
                                Conn::Record => {
                                    while let Some(Ok(m)) = ws.next().await {
                                        if let Message::Text(t) = m {
                                            RECORDED.lock().unwrap().push(t.to_string());
                                        }
                                    }
                                }
                                Conn::Busy | Conn::Stall => {
                                    if how == Conn::Stall {
                                        sleep(STALL).await;
                                    }
                                    loop {
                                        if ws.send(Message::Binary(vec![0; 1000].into())).await.is_err() {
                                            return;
                                        }
                                        sleep(Duration::from_millis(300)).await;
                                    }
                                }
                                _ => sleep(Duration::from_secs(60)).await,
                            }
                        });
                    }
                }
            }
        });
        let link = Link {
            url: format!("ws://{addr}/v1/stream"),
            token: "t".into(),
            name: "studio".into(),
            machine: "studio".into(),
            tls: None,
            config: None,
        };
        (link, took, hellos)
    }

    /// Runs a stream on `link` until the returned sender says stop.
    fn running(link: Link) -> (Arc<Stream>, watch::Sender<bool>) {
        let s = Stream::with_wait(Duration::from_millis(10), Offer::default());
        let (stop, shutdown) = watch::channel(false);
        let (orders, _) = mpsc::unbounded_channel();
        tokio::spawn(s.clone().run(link, orders, shutdown));
        (s, stop)
    }

    /// Waits up to `limit` for the stream to be up (or down), answering how long it took.
    async fn until_up(s: &Stream, up: bool, limit: Duration) -> Option<Duration> {
        let t = Instant::now();
        let mut w = s.watch_up();
        tokio::time::timeout(limit, w.wait_for(|u| *u == up)).await.ok().map(|_| t.elapsed())
    }

    /// REDIAL_AFTER: a dial whose packets were lost doesn't hold the stream for CONNECT_TIMEOUT: another starts beside
    /// it, and the first through says the only hello.
    #[tokio::test]
    async fn a_dial_that_hangs_gets_another_beside_it_and_core_hears_one_hello() {
        let (link, took, hellos) = fake_core(vec![Conn::Hang, Conn::Welcome]).await;
        let (s, stop) = running(link);
        let took_ms = until_up(&s, true, Duration::from_secs(5)).await.expect("up before CONNECT_TIMEOUT");
        assert!(took_ms >= REDIAL_AFTER && took_ms < CONNECT_TIMEOUT / 3, "{took_ms:?}");
        sleep(REDIAL_AFTER * 3).await; // no more dials once one is through
        assert_eq!((took.load(Ordering::SeqCst), hellos.load(Ordering::SeqCst)), (2, 1));
        let _ = stop.send(true);
    }

    /// MAX_DIALS: dials that all hang stop at three open at once.
    #[tokio::test]
    async fn dials_that_all_hang_stop_at_three() {
        let (link, took, _) = fake_core(vec![Conn::Hang]).await;
        let (s, stop) = running(link);
        sleep(REDIAL_AFTER * 10).await;
        assert_eq!(took.load(Ordering::SeqCst), MAX_DIALS);
        assert!(!s.is_up());
        let _ = stop.send(true);
    }

    /// A network change: the node, waiting out its backoff after failed dials, dials again at once.
    #[tokio::test]
    async fn a_network_change_ends_the_backoff_wait() {
        let (link, took, _) = fake_core(vec![Conn::Drop, Conn::Drop, Conn::Drop, Conn::Drop, Conn::Welcome]).await;
        let (s, stop) = running(link);
        let mut waited = Instant::now();
        while took.load(Ordering::SeqCst) < 4 {
            assert!(waited.elapsed() < Duration::from_secs(10), "four dials");
            sleep(Duration::from_millis(10)).await;
        }
        sleep(Duration::from_millis(300)).await; // the fourth failed: its backoff is 2–4 s
        waited = Instant::now();
        s.network_changed_for_test();
        let took_ms = until_up(&s, true, Duration::from_secs(5)).await.expect("up");
        assert!(waited.elapsed() < Duration::from_secs(1), "{took_ms:?} after the change");
        let _ = stop.send(true);
    }

    /// A link gone dead under an open connection, with no network change, is dropped after `dead` of silence (60 s
    /// at core's 20 s ping), not at the first ping's PONG_WAIT (MB-1140: that hung up on a hotspot's late answers).
    #[tokio::test]
    async fn a_regular_ping_waits_for_dead_silence() {
        let (link, _, _) = fake_core(vec![Conn::Silent]).await;
        let (s, stop) = running(link);
        until_up(&s, true, Duration::from_secs(5)).await.expect("up");
        let gone = until_up(&s, false, FAKE_DEAD + FAKE_PING).await.expect("down once `dead` is up");
        assert!(gone >= FAKE_DEAD - Duration::from_millis(100), "hung up before `dead`: {gone:?}");
        let _ = stop.send(true);
    }

    /// A ping after a network change still wants an answer in PONG_WAIT, as before MB-1140.
    #[tokio::test]
    async fn a_network_change_ping_wants_an_answer_in_pong_wait() {
        let (link, _, _) = fake_core(vec![Conn::Silent]).await;
        let (s, stop) = running(link);
        until_up(&s, true, Duration::from_secs(5)).await.expect("up");
        s.network_changed_for_test();
        let gone = until_up(&s, false, Duration::from_secs(4)).await.expect("down before the first ping");
        assert!(gone < PONG_WAIT * 2, "{gone:?}");
        let _ = stop.send(true);
    }

    /// A lossy link whose answers stall past a ping and its PONG_WAIT, then come, keeps its stream (MB-1140), as do a
    /// slow link that keeps delivering and a working one, past several pings and a network change.
    #[tokio::test]
    async fn a_stalled_slow_or_working_link_stays_up() {
        let (link, took, _) = fake_core(vec![Conn::Stall]).await;
        let (s, stop) = running(link);
        until_up(&s, true, Duration::from_secs(5)).await.expect("up");
        assert!(until_up(&s, false, STALL + FAKE_PING * 2).await.is_none(), "hung up on a stalled link");
        assert_eq!(took.load(Ordering::SeqCst), 1);
        let _ = stop.send(true);
        for how in [Conn::Busy, Conn::Welcome] {
            let (link, took, _) = fake_core(vec![how]).await;
            let (s, stop) = running(link);
            until_up(&s, true, Duration::from_secs(5)).await.expect("up");
            s.network_changed_for_test();
            assert!(until_up(&s, false, Duration::from_secs(12)).await.is_none(), "flapped");
            assert_eq!(took.load(Ordering::SeqCst), 1);
            let _ = stop.send(true);
        }
    }

    /// WRITE_WAIT: a write may take 15 s, plus a second per 16 KiB (a full 1 MB frame at 128 kbit/s: 79 s).
    #[test]
    fn writes_wait_for_the_slowest_link_we_keep() {
        assert_eq!(write_wait(0), Duration::from_secs(15));
        assert_eq!(write_wait(MAX_FRAME), Duration::from_secs(79));
    }

    /// A session's write (keyed by its request_id) handed to the stream when it drops is sent again, with the same
    /// request_id, once the stream is back, and its answer comes from that resend. Core answers the resend with the
    /// first call's answer, so the write is made once (core's half: tests/test_keyed_posts.py).
    #[tokio::test]
    async fn a_write_in_flight_at_a_drop_is_made_once_and_answered_after_reconnect() {
        let s = Stream::with_wait(Duration::from_secs(5), Offer::default());
        let (tx, mut rx) = mpsc::unbounded_channel();
        s.attach(tx, 0);
        let body = raw(
            r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"create_post","arguments":{"request_id":"node-7"}}}"#,
        );
        let c = {
            let (s, body) = (s.clone(), body.clone());
            tokio::spawn(async move {
                s.call_resending("POST", "/mcp", &Map::new(), &BTreeMap::new(), Some(&body), open()).await
            })
        };
        let first = Stream::today_for_test(&rx.recv().await.unwrap());
        assert_eq!(s.detach(), 1, "lost with the stream, maybe made");
        let (tx, mut rx) = mpsc::unbounded_channel();
        s.attach(tx, 0);
        let again = Stream::today_for_test(&rx.recv().await.unwrap());
        assert_eq!((&again["path"], &again["body"]), (&first["path"], &first["body"]), "the same request_id");
        assert!(s.answer_for_test(again["id"].as_u64().unwrap(), 200, &json!({"post": {"id": "post_9"}})));
        assert_eq!(c.await.unwrap().unwrap().body.unwrap().get(), r#"{"post":{"id":"post_9"}}"#);
        assert!(rx.try_recv().is_err(), "sent once a connection");
    }

    /// A connection that never closes, for [`Stream::call_resending`].
    fn open() -> watch::Receiver<bool> {
        watch::channel(false).1
    }

    /// A keyed post (create_post with a request_id) handed to the stream, as a session's resending call.
    fn keyed_post(s: &Arc<Stream>, gone: watch::Receiver<bool>) -> tokio::task::JoinHandle<Result<Reply, CallError>> {
        let s = s.clone();
        let body = raw(
            r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"create_post","arguments":{"request_id":"node-7"}}}"#,
        );
        tokio::spawn(
            async move { s.call_resending("POST", "/mcp", &Map::new(), &BTreeMap::new(), Some(&body), gone).await },
        )
    }

    /// RESEND_FOR (MB-1140): a keyed post lost with the stream lands once, the same request_id sent again, after a 90 s
    /// outage (past WAIT_FOR_STREAM's 30 s, where it used to give up) and after three outages in a row.
    #[tokio::test(start_paused = true)]
    async fn a_keyed_post_lands_after_a_long_outage_and_after_three_in_a_row() {
        for outages in [vec![Duration::from_secs(90)], vec![Duration::from_secs(40); 3]] {
            let s = Stream::new(Offer::default());
            let c = keyed_post(&s, open());
            let mut first = None;
            for outage in &outages {
                let (tx, mut rx) = mpsc::unbounded_channel();
                s.attach(tx, 0);
                let sent = Stream::today_for_test(&rx.recv().await.unwrap());
                assert_eq!(&sent["body"], &first.get_or_insert_with(|| sent.clone())["body"], "the same request_id");
                assert_eq!(s.detach(), 1);
                sleep(*outage).await;
                assert!(!c.is_finished(), "given up after {outage:?}");
            }
            let (tx, mut rx) = mpsc::unbounded_channel();
            s.attach(tx, 0);
            let again = Stream::today_for_test(&rx.recv().await.unwrap());
            assert!(s.answer_for_test(again["id"].as_u64().unwrap(), 200, &json!({"post": {"id": "post_9"}})));
            assert_eq!(c.await.unwrap().unwrap().body.unwrap().get(), r#"{"post":{"id":"post_9"}}"#);
        }
    }

    /// Past RESEND_FOR a lost call gives up, saying how long it tried and that it may have been done; a call that was
    /// never sent is NotConnected, as before. A read is sent again as a keyed write is.
    #[tokio::test(start_paused = true)]
    async fn a_lost_call_gives_up_after_resend_for_saying_it_may_have_been_done() {
        let s = Stream::new(Offer::default());
        let c = keyed_post(&s, open());
        let (tx, mut rx) = mpsc::unbounded_channel();
        s.attach(tx, 0);
        rx.recv().await.unwrap();
        s.detach();
        let err = c.await.unwrap().unwrap_err();
        assert_eq!(err, CallError::GaveUp { secs: RESEND_FOR.as_secs() as u32 });
        assert!(err.message().contains("for 300 s") && err.message().contains("may or may not have been done"));

        let s = Stream::new(Offer::default());
        assert_eq!(keyed_post(&s, open()).await.unwrap().unwrap_err(), CallError::NotConnected, "never sent");

        let c = {
            let s = s.clone();
            tokio::spawn(
                async move { s.call_resending("GET", "/x", &Map::new(), &BTreeMap::new(), None, open()).await },
            )
        };
        let (tx, mut rx) = mpsc::unbounded_channel();
        s.attach(tx, 0);
        rx.recv().await.unwrap();
        s.detach();
        let (tx, mut rx) = mpsc::unbounded_channel();
        s.attach(tx, 0);
        let again = Stream::today_for_test(&rx.recv().await.unwrap());
        s.answer_for_test(again["id"].as_u64().unwrap(), 200, &json!({"ok": true}));
        assert_eq!(c.await.unwrap().unwrap().status, 200);
    }

    /// A call waiting to be sent again ends at once, lost, when its session goes (agent.stop ends the run, and its
    /// socket connection with it) or the node stops.
    #[tokio::test]
    async fn a_resend_wait_ends_when_its_session_goes_or_the_node_stops() {
        let s = Stream::new(Offer::default());
        let (gone_tx, gone) = watch::channel(false);
        let c = keyed_post(&s, gone);
        let (tx, mut rx) = mpsc::unbounded_channel();
        s.attach(tx, 0);
        rx.recv().await.unwrap();
        s.detach();
        sleep(Duration::from_millis(100)).await;
        let t = Instant::now();
        gone_tx.send_replace(true);
        assert_eq!(c.await.unwrap().unwrap_err(), CallError::Lost);
        assert!(t.elapsed() < Duration::from_millis(100), "{:?}", t.elapsed());

        let (link, _, _) = fake_core(vec![Conn::Drop]).await;
        let s = Stream::new(Offer::default());
        let (stop, shutdown) = watch::channel(false);
        let (orders, _) = mpsc::unbounded_channel();
        tokio::spawn(s.clone().run(link, orders, shutdown));
        let c = keyed_post(&s, open());
        sleep(Duration::from_millis(300)).await;
        let t = Instant::now();
        let _ = stop.send(true);
        assert_eq!(c.await.unwrap().unwrap_err(), CallError::Lost);
        assert!(t.elapsed() < Duration::from_millis(500), "{:?}", t.elapsed());
    }

    /// Big frames queued first (run events, otlp, the journal) don't hold back a session's tool call: /mcp goes in
    /// the fast lane, written before them.
    #[tokio::test]
    async fn an_upload_queue_doesnt_hold_back_a_tool_call() {
        let (link, ..) = fake_core(vec![Conn::Record]).await;
        let (s, stop) = running(link);
        until_up(&s, true, Duration::from_secs(5)).await.expect("up");
        let bulk = "x".repeat(MAX_FRAME / 2);
        let mut answers = Vec::new();
        for id in 1..=4 {
            answers.push(s.hand_over(id, format!("bulk {id} {bulk}"), false).unwrap());
        }
        answers.push(s.hand_over(5, "mcp".into(), true).unwrap());
        for _ in 0..100 {
            if RECORDED.lock().unwrap().len() >= 5 {
                break;
            }
            sleep(Duration::from_millis(20)).await;
        }
        let order: Vec<String> =
            RECORDED.lock().unwrap().iter().map(|f| f.split(' ').take(2).collect::<Vec<_>>().join(" ")).collect();
        assert_eq!(order, ["mcp", "bulk 1", "bulk 2", "bulk 3", "bulk 4"]);
        stop.send_replace(true);
    }
}
