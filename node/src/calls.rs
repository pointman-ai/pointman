//! Calls, built in (docs/dev/calls.md, "The node"; VOICE-16): the calls this node hosts for core, in place of the voice
//! extension. Core starts, ends and changes them with five jobs; each person's device opens a call pane for one
//! (`pane.open` with `call`), which the node answers itself; the calls' engine (extensions/engine.rs, voicelab's) does
//! the sound; and the node reports who's in, the final captions and the end to core, on the typed API.
//!
//! - **Jobs:** `call.start {call, channel, agents, started_by, workspace}` takes the call (the engine readies it; the
//!   first report makes it live), `call.invite {call, agents}` brings more agents in, `call.show {call, post, blocks,
//!   by}` shows blocks on every device (the `block` event, under `by`), `call.member {call, member, muted, hand, left}`
//!   is a person's mute, hand or leaving, and `call.end {call, by}` ends it for everyone.
//! - **Shares** (docs/dev/call-video.md, VOICE-33): `call.share {call, share, no, member, kind, title}` takes that
//!   person's frames for it, from their pane's paths (call.rs), into its store (call_shares.rs) and on to every other
//!   device, sealed again for each; never to core. Its first frame sends the `share {on}` event to everyone and
//!   reports it live (ReportCallShare); none within [`SHARE_WITHIN`] reports it ended. `call.unshare {call, share}`,
//!   or its person leaving, ends it: `share {on: false}`, and its frames go.
//! - **Who's in** is the node's (cairn [21465]): a person once a pane of theirs has attached, an agent once its live
//!   session has joined (the engine's `agents.join`). A person has one pane in a call: a second device's pane takes
//!   over and the first closes ("Switch here", [21491]). Agents stay in when the pane they joined on goes; they leave
//!   when the call ends.
//! - **The devices** hear the node's events (call.md): `joined` and `left`, `floor`, `block` and `ended`, and on each
//!   pane's first path (and every path after none) a replay: `members`, each `block` showing and each agent's
//!   newest `step`s (what its tools do, in a few words) in the order they first came, `floor`, then `speaking` for
//!   anyone talking. Captions and `speaking` are the engine's.
//! - **To core**, in order, one call at a time: ReportCall with everyone in at each change (the first, with nobody,
//!   makes the call live), CaptionCall with each final caption once (the engine sends one to every seat), and
//!   CloseCall with EMPTY when its last person goes or none has come by call.start's `wait_for_people` (60 s unset;
//!   [21524], VOICE-25), ERROR when the
//!   engine can't host it, and SHUTDOWN when the node stops. Members are MemberIds, each handle's looked up once
//!   (GetMember). The hello names the calls hosted here; core ends the rest.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime};

use serde_json::{json, Value};
use tokio::sync::{mpsc, oneshot};
use tracing::{debug, error, info, warn};

use crate::call::{Call as CallPane, Shared};
use crate::call_shares::{self, Asked, Frame, Put, ShareStore};
use crate::extensions::{engine, wire};
use crate::extensions::BoxFuture;
use crate::jobparams;
use crate::jobs::Outcome;
use crate::nodetoml::CallsWarm;
use crate::proto::Command;
use crate::types::pointman::v1 as pb;
use buffa_types::google::protobuf::Timestamp;

/// The jobs core sends a call's node.
pub const KINDS: [&str; 7] =
    ["call.start", "call.invite", "call.show", "call.member", "call.end", "call.share", "call.unshare"];

pub fn is_call_kind(kind: &str) -> bool {
    KINDS.contains(&kind)
}

/// A call with no person come this long after its start ends EMPTY.
pub const ALONE: Duration = Duration::from_secs(60);
/// A share with no frame this long after its call.share ends (ReportCallShare `ended`: core's NO_FRAMES).
pub const SHARE_WITHIN: Duration = Duration::from_secs(15);
/// How long the engine has to answer its requests.
const ENGINE_WAIT: Duration = Duration::from_secs(30);
/// Blocks kept for a replay, the newest (each replaces one with its id).
const SHOWN_KEPT: usize = 32;
/// Each agent's steps kept for a replay, the newest.
const STEPS_KEPT: usize = 20;
/// A call pane's sound (call.md): the voices down at 24 kHz, the mic up at 16 kHz, Opus, mono.
pub fn shape() -> Value {
    json!({"down": {"codec": "opus", "rate": 24000, "channels": 1}, "up": {"codec": "opus", "rate": 16000, "channels": 1}})
}

/// The engine's side of the seam (node/engine's README): its `engine.*` requests.
pub trait Engine: Send + Sync {
    fn ask<'a>(&'a self, method: &'a str, params: Value) -> BoxFuture<'a, Result<Value, String>>;
}

/// One call of core's typed API, by its method's full name (`CallService.ReportCall`), its request in protobuf's
/// standard JSON: core's status and its answer.
pub trait Core: Send + Sync {
    fn call<'a>(&'a self, method: &'static str, req: Value) -> BoxFuture<'a, Result<(u16, Value), String>>;
}

/// Closes one of the node's panes, with why (panes.rs's close, which tells the app and core).
pub type ClosePane = Arc<dyn Fn(&str, &str) + Send + Sync>;

/// The engine on its host (host.rs, engine.rs), kept running once started: with the node ([`HostEngine::start_with_node`]),
/// else at the first call it hosts, so a node that hosts none never downloads its packages and models (MB-1211).
pub struct HostEngine {
    host: Arc<crate::extensions::host::Host>,
    started: std::sync::atomic::AtomicBool,
    /// GB free where a folder is ([`crate::reports::disk_free_gb`]).
    free: fn(&std::path::Path) -> Option<f64>,
}

impl HostEngine {
    pub fn new(host: Arc<crate::extensions::host::Host>) -> HostEngine {
        HostEngine { host, started: std::sync::atomic::AtomicBool::new(false), free: crate::reports::disk_free_gb }
    }

    /// As the node starts: started now when `warm` (node.toml's `calls_warm`) says so, by default when its
    /// packages have been here before: a release's new ones are a small download, a first install's are GBs.
    pub async fn start_with_node(&self, warm: CallsWarm) {
        let now = match warm {
            CallsWarm::Installed => !self.host.fetches_packages(),
            CallsWarm::Always => true,
            CallsWarm::Never => false,
        };
        if !now {
            return info!("the calls' engine starts at the first call here");
        }
        if let Err(why) = self.start().await {
            warn!("the calls' engine isn't started: {why}");
        }
    }

    /// Started now, if it isn't: so its environment is synced and its models loaded before the first call
    /// (callprobe, 21420 [21656]: a cold engine took 47 s to its voices, and the agent's hello was lost).
    /// Err, and not started, when what it downloads first hasn't room on the disk: the next call looks again.
    pub async fn start(&self) -> Result<(), String> {
        if self.started.load(std::sync::atomic::Ordering::Relaxed) {
            return Ok(());
        }
        let packages = self.host.fetches_packages();
        // no answer, on a machine that has its packages, isn't "not here": no call is refused for that (MB-1217)
        let models = self.host.module_says(engine::MODELS).await.map_or(packages, |here| !here);
        if packages || models {
            let _ = std::fs::create_dir_all(&self.host.state_dir); // there to be measured
            let fetching = engine::room(packages, models, (self.free)(&self.host.state_dir))?;
            info!("the calls' engine: {fetching}");
        }
        if !self.started.swap(true, std::sync::atomic::Ordering::Relaxed) {
            self.host.start();
        }
        Ok(())
    }
}

/// How long a call waits for the engine to start: its first start syncs its environment from uv.lock (minutes, once
/// a release), and each loads the models (about 6 s on mac-m4).
const ENGINE_START: Duration = Duration::from_secs(300);

impl Engine for HostEngine {
    fn ask<'a>(&'a self, method: &'a str, params: Value) -> BoxFuture<'a, Result<Value, String>> {
        Box::pin(async move {
            if !self.started.load(std::sync::atomic::Ordering::Relaxed) {
                info!("the calls' engine starts, for the first call here");
            }
            self.start().await?;
            if !self.host.wait_ready(ENGINE_START).await {
                let why = self.host.error().unwrap_or_else(|| match self.host.fetches_packages() {
                    true => "its packages are still downloading: call again in a few minutes".into(),
                    false => "starting".into(),
                });
                return Err(format!("the calls' engine isn't running: {why}"));
            }
            // engine.start may wait for the models to warm (voicelab, 21420 [21659])
            let wait = if method == "engine.start" { ENGINE_START } else { ENGINE_WAIT };
            self.host.raw(method, params, wait).await.map_err(|e| e.message)
        })
    }
}

/// Core over the node's stream: each method's route from its doors (cli/doors.rs), as the CLI's typed calls.
pub struct StreamCore(pub Arc<crate::stream::Stream>);

impl Core for StreamCore {
    fn call<'a>(&'a self, method: &'static str, req: Value) -> BoxFuture<'a, Result<(u16, Value), String>> {
        Box::pin(async move {
            let d = crate::cli::typed::door_of(method).map_err(|e| format!("{e:#}"))?;
            let (path, query) = crate::cli::typed::route(d, &req, &[]).map_err(|e| format!("{e:#}"))?;
            let body = match d.place.as_str() {
                "body" => Some(serde_json::value::to_raw_value(&req).map_err(|e| e.to_string())?),
                _ => None,
            };
            let reply = self
                .0
                .call(&d.http, &format!("{path}{query}"), &Default::default(), &Default::default(), body.as_deref())
                .await
                .map_err(|e| e.to_string())?;
            let out = reply.body.and_then(|b| serde_json::from_str(b.get()).ok()).unwrap_or(Value::Null);
            Ok((reply.status, out))
        })
    }
}

/// Why a call ended, as the node says it to core and the devices.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum End {
    /// A person ended it for everyone (call.end): core knows.
    Ended,
    Empty,
    Error,
    Shutdown,
}

impl End {
    fn word(self) -> &'static str {
        match self {
            End::Ended => "ended",
            End::Empty => "empty",
            End::Error => "error",
            End::Shutdown => "shutdown",
        }
    }
}

/// What goes to core about one call, in order.
enum Report {
    /// Everyone in, as it is when it's sent.
    State,
    Caption {
        speaker: String,
        text: String,
        at: SystemTime,
    },
    Close {
        reason: End,
        detail: Option<String>,
    },
    /// A share's first frame came (live, then), or none did in time (ended).
    Share {
        share: String,
        live_at: Option<SystemTime>,
    },
}

/// One device's pane in a call.
struct Seat {
    person: String,
    sound: Arc<CallPane>,
    /// engine.seat has been asked (its first path attached)
    seated: bool,
    /// paths attached now
    viewers: usize,
    /// another device of the person's took over: its close isn't the person leaving
    replaced: bool,
}

/// A person in the call: their pane has attached.
struct Person {
    pane: String,
    joined_at: SystemTime,
    muted: bool,
    hand: bool,
}

struct Agent {
    live: i64,
    joined_at: SystemTime,
}

struct Hosting {
    channel: u64,
    workspace: String,
    seats: HashMap<String, Seat>,
    people: BTreeMap<String, Person>,
    agents: BTreeMap<String, Agent>,
    /// raised hands, in the order they went up
    hands: Vec<String>,
    /// the blocks showing: (when it first came, by `came`; its id; its `block` event)
    shown: Vec<(u64, String, Value)>,
    /// each agent's newest steps, oldest first: (when it came, by `came`; its `step` event). In memory only
    steps: Vec<(u64, Value)>,
    /// counts the blocks and steps, so a replay has them in the order they came
    came: u64,
    speaking: BTreeSet<String>,
    /// final captions sent to core, by id
    captioned: HashSet<String>,
    /// a person has been in it
    ever: bool,
    /// its shares and their recent frames (call_shares.rs)
    shares: Arc<ShareStore>,
    reports: mpsc::UnboundedSender<Report>,
    asks: mpsc::UnboundedSender<Ask>,
}

/// One of a call's requests to the engine. Each goes once the one before it is answered: the engine answers each on
/// a thread of its own, so only the node can keep a seat before its unseat, and both before the end (cairn [21549]).
struct Ask {
    method: &'static str,
    params: Value,
    answer: Option<oneshot::Sender<Result<Value, String>>>,
}

impl Ask {
    fn told(method: &'static str, params: Value) -> Ask {
        Ask { method, params, answer: None }
    }
}

/// One call's requests to the engine, in order, until the call's gone.
async fn asker(engine: Arc<dyn Engine>, call: String, mut rx: mpsc::UnboundedReceiver<Ask>) {
    while let Some(a) = rx.recv().await {
        let got = engine.ask(a.method, a.params).await;
        match a.answer {
            Some(tx) => {
                let _ = tx.send(got);
            }
            None => {
                if let Err(why) = got {
                    warn!("call {call}: the engine's {}: {why}", a.method);
                }
            }
        }
    }
}

impl Hosting {
    fn members_event(&self) -> Value {
        let mut members: Vec<Value> = self.people.keys().map(|h| json!({"handle": h, "role": "person"})).collect();
        members.extend(self.agents.keys().map(|h| json!({"handle": h, "role": "agent"})));
        json!({"kind": "members", "members": members})
    }

    fn floor_event(&self) -> Value {
        json!({"kind": "floor", "hands": self.hands})
    }

    /// The place of the next block or step.
    fn next(&mut self) -> u64 {
        self.came += 1;
        self.came
    }

    /// An agent's steps still going (one, by its id, or all) end: their `step` events.
    fn end_steps(&mut self, handle: &str, id: Option<&str>) -> Vec<Value> {
        let going =
            |e: &&mut Value| e["handle"] == handle && e["state"] == "start" && id.is_none_or(|id| e["id"] == id);
        let ended = self.steps.iter_mut().map(|(_, e)| e).filter(going);
        ended
            .map(|e| {
                e["state"] = json!("end");
                e.clone()
            })
            .collect()
    }

    /// The agent whose live session is `live`.
    fn agent_of(&self, live: i64) -> Option<String> {
        self.agents.iter().find(|(_, a)| a.live == live).map(|(h, _)| h.clone())
    }

    /// Every seat's sound, for an event to all of them.
    fn sounds(&self) -> Vec<Arc<CallPane>> {
        self.seats.values().map(|s| s.sound.clone()).collect()
    }
}

/// The calls hosted here.
pub struct Hosted {
    engine: Arc<dyn Engine>,
    core: Arc<dyn Core>,
    close_pane: OnceLock<ClosePane>,
    calls: Mutex<HashMap<String, Hosting>>,
    /// each pane's call
    panes: Mutex<HashMap<String, String>>,
    /// handles' member ids, looked up once
    ids: Arc<Mutex<HashMap<String, String>>>,
    alone: Duration,
    /// where a live call's marker goes, touched while it's hosted, so mac-m4's heavy jobs wait (VOICE-9)
    markers: OnceLock<std::path::PathBuf>,
    /// a share's first frame comes within this, or it ends ([`SHARE_WITHIN`]; a test's is shorter)
    share_within: Mutex<Duration>,
}

/// While a call is hosted here, its marker is touched this often; mac-m4's heavy-job lock (loupe-heavy.sh) starts
/// nothing new while one is under a minute old, as it did for the voice extension's (VOICE-9).
const MARK_EVERY: Duration = Duration::from_secs(10);

/// The markers' folder, as the voice extension kept it: `~/.local/state/pointman/voice/calls`.
pub fn markers_dir() -> std::path::PathBuf {
    crate::config::home().join(".local/state/pointman/voice/calls")
}

fn ts(t: SystemTime) -> Timestamp {
    let d = t.duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default();
    Timestamp { seconds: d.as_secs() as i64, nanos: d.subsec_nanos() as i32, ..Default::default() }
}

fn call_id(id: &str) -> pb::CallRef {
    pb::CallRef { id: id.to_string(), ..Default::default() }
}

fn workspace_id(ws: &str) -> pb::WorkspaceRef {
    pb::WorkspaceRef { id: ws.to_string(), ..Default::default() }
}

fn event(pane: &str, e: &Value) -> wire::PaneEventRequest {
    wire::PaneEventRequest { pane: wire::pane_id(pane).into(), event: wire::to_struct(e).into(), ..Default::default() }
}

/// The `share` event: a share on the stage (its first frame), or off it.
fn share_event(a: &Asked, on: bool) -> Value {
    json!({"kind": "share", "id": a.id, "no": a.no, "handle": a.handle, "share": a.kind.word(), "title": a.title,
           "on": on})
}

/// An event to each of these panes, sealed onto its paths (or held for its next, call.rs).
fn tell(sounds: &[Arc<CallPane>], e: &Value) {
    for s in sounds {
        // as its JSON is: through a Struct a share's `no` would be 7.0, and a step's `at` a double (call.rs, send_as_is)
        let sent = match e["kind"].as_str() {
            Some("share" | "step") => s.send_as_is(e),
            _ => s.send_event(&event(&s.id, e)),
        };
        if let Err(why) = sent {
            debug!("call pane {}: an event not sent: {why}", s.id);
        }
    }
}

fn failed(message: String) -> Outcome {
    warn!("{message}");
    Outcome { status: "failed", message, result: None }
}

fn done(message: String) -> Outcome {
    Outcome { status: "done", message, result: None }
}

impl Hosted {
    pub fn new(engine: Arc<dyn Engine>, core: Arc<dyn Core>) -> Arc<Hosted> {
        Self::with_alone(engine, core, ALONE)
    }

    pub fn with_alone(engine: Arc<dyn Engine>, core: Arc<dyn Core>, alone: Duration) -> Arc<Hosted> {
        Arc::new(Hosted {
            engine,
            core,
            close_pane: OnceLock::new(),
            calls: Mutex::default(),
            panes: Mutex::default(),
            ids: Arc::default(),
            alone,
            markers: OnceLock::new(),
            share_within: Mutex::new(SHARE_WITHIN),
        })
    }

    /// Each call hosted here keeps a marker in `dir` (VOICE-9): never in a test's.
    pub fn mark_calls_in(&self, dir: std::path::PathBuf) {
        let _ = self.markers.set(dir);
    }

    /// The call's marker, touched while it's hosted here and gone after.
    fn mark(self: &Arc<Self>, call: &str) {
        let Some(dir) = self.markers.get().cloned() else { return };
        let me = Arc::downgrade(self);
        let call = call.to_string();
        tokio::spawn(async move {
            let path = dir.join(&call);
            let _ = std::fs::create_dir_all(&dir);
            while me.upgrade().is_some_and(|h| h.calls.lock().unwrap().contains_key(&call)) {
                if let Err(e) = std::fs::write(&path, b"") {
                    debug!("call {call}: its marker {}: {e}", path.display());
                }
                tokio::time::sleep(MARK_EVERY).await;
            }
            let _ = std::fs::remove_file(&path);
        });
    }

    /// How the node closes a pane (panes.rs).
    pub fn on_close_pane(&self, f: ClosePane) {
        let _ = self.close_pane.set(f);
    }

    fn close_pane(&self, pane: &str, why: &str) {
        if let Some(f) = self.close_pane.get() {
            f(pane, why);
        }
    }

    /// The calls hosted here now, for the hello.
    pub fn ids(&self) -> Vec<String> {
        let mut ids: Vec<String> = self.calls.lock().unwrap().keys().cloned().collect();
        ids.sort();
        ids
    }

    // ------------------------------------------------------------------ jobs

    pub async fn perform(self: &Arc<Self>, cmd: &Command) -> Outcome {
        match cmd.kind.as_str() {
            "call.start" => match jobparams::params::<pb::CallStartParams>(&cmd.params) {
                Ok(p) => self.start(p).await,
                Err(why) => failed(format!("call.start refused: {why}")),
            },
            "call.invite" => match jobparams::params::<pb::CallInviteParams>(&cmd.params) {
                Ok(p) => self.invite(p).await,
                Err(why) => failed(format!("call.invite refused: {why}")),
            },
            "call.show" => match jobparams::params::<pb::CallShowParams>(&cmd.params) {
                Ok(p) => self.show(p),
                Err(why) => failed(format!("call.show refused: {why}")),
            },
            "call.member" => match jobparams::params::<pb::CallMemberParams>(&cmd.params) {
                Ok(p) => self.member(p),
                Err(why) => failed(format!("call.member refused: {why}")),
            },
            "call.end" => match jobparams::params::<pb::CallEndParams>(&cmd.params) {
                Ok(p) => self.end_job(p).await,
                Err(why) => failed(format!("call.end refused: {why}")),
            },
            "call.share" => match jobparams::params::<pb::CallShareParams>(&cmd.params) {
                Ok(p) => self.share(p),
                Err(why) => failed(format!("call.share refused: {why}")),
            },
            "call.unshare" => match jobparams::params::<pb::CallUnshareParams>(&cmd.params) {
                Ok(p) => self.unshare(p),
                Err(why) => failed(format!("call.unshare refused: {why}")),
            },
            other => failed(format!("{other} isn't a call's job")),
        }
    }

    async fn start(self: &Arc<Self>, p: pb::CallStartParams) -> Outcome {
        let id = p.call.id.clone();
        let Some(channel) = wire::channel_number(&p.channel).map(|c| c as u64) else {
            return failed(format!("call.start {id}: no channel"));
        };
        let workspace = p.workspace.id.clone();
        if workspace.is_empty() {
            return failed(format!("call.start {id}: no workspace"));
        }
        let agents: Vec<String> =
            p.agents.iter().map(|a| a.name.trim_start_matches('@').to_string()).filter(|a| !a.is_empty()).collect();
        let (tx, rx) = mpsc::unbounded_channel();
        let (asks, asked) = mpsc::unbounded_channel();
        {
            let mut calls = self.calls.lock().unwrap();
            if calls.contains_key(&id) {
                return done(format!("{id} is hosted here already"));
            }
            calls.insert(
                id.clone(),
                Hosting {
                    channel,
                    workspace: workspace.clone(),
                    seats: HashMap::new(),
                    people: BTreeMap::new(),
                    agents: BTreeMap::new(),
                    hands: vec![],
                    shown: vec![],
                    steps: vec![],
                    came: 0,
                    speaking: BTreeSet::new(),
                    captioned: HashSet::new(),
                    ever: false,
                    shares: Arc::default(),
                    reports: tx.clone(),
                    asks: asks.clone(),
                },
            );
        }
        tokio::spawn(self.clone().reporter(id.clone(), workspace, rx));
        tokio::spawn(asker(self.engine.clone(), id.clone(), asked));
        let (answer, answered) = oneshot::channel();
        let params = json!({"call": id, "channel": format!("ch_{channel}"), "agents": agents});
        let _ = asks.send(Ask { method: "engine.start", params, answer: Some(answer) });
        drop(asks);
        let started = answered.await.unwrap_or_else(|_| Err("the call ended first".into()));
        if let Err(why) = started {
            self.end(&id, End::Error, Some(format!("the engine couldn't start it: {why}")), None);
            return failed(format!("call.start {id}: the engine couldn't start it: {why}"));
        }
        let _ = tx.send(Report::State); // live
        self.mark(&id);
        let me = self.clone();
        // how long it waits for a person: core's say (10 minutes for an agent's call, VOICE-25), else 60 s
        let alone = p
            .wait_for_people
            .as_option()
            .map(|d| Duration::from_secs_f64(crate::frames::secs(d).clamp(0.0, 86_400.0)))
            .filter(|d| !d.is_zero())
            .unwrap_or(self.alone);
        let waiting = id.clone();
        tokio::spawn(async move {
            tokio::time::sleep(alone).await;
            let nobody = me.calls.lock().unwrap().get(&waiting).is_some_and(|c| !c.ever);
            if nobody {
                info!("call {waiting}: nobody came in {} s", alone.as_secs());
                me.end(&waiting, End::Empty, None, None);
            }
        });
        info!(
            "call {id} hosted here, in channel {channel}, started by {}, with {}",
            p.started_by.name,
            if agents.is_empty() { "no agents".to_string() } else { agents.join(", ") }
        );
        done(format!("hosting {id}"))
    }

    async fn invite(&self, p: pb::CallInviteParams) -> Outcome {
        let id = p.call.id.clone();
        let agents: Vec<String> =
            p.agents.iter().map(|a| a.name.trim_start_matches('@').to_string()).filter(|a| !a.is_empty()).collect();
        let (answer, answered) = oneshot::channel();
        {
            let calls = self.calls.lock().unwrap();
            let Some(c) = calls.get(&id) else { return failed(format!("call.invite: {id} isn't hosted here")) };
            if agents.is_empty() {
                return done(format!("{id}: nobody to invite"));
            }
            let params = json!({"call": id, "agents": agents});
            let _ = c.asks.send(Ask { method: "engine.invite", params, answer: Some(answer) });
        }
        match answered.await.unwrap_or_else(|_| Err("the call ended first".into())) {
            Ok(_) => done(format!("{id}: inviting {}", agents.join(", "))),
            Err(why) => failed(format!("call.invite {id}: {why}")),
        }
    }

    fn show(&self, p: pb::CallShowParams) -> Outcome {
        let id = p.call.id.clone();
        let post = p.post.id.clone();
        let by = p.by.name.trim_start_matches('@').to_string();
        let mut calls = self.calls.lock().unwrap();
        let Some(c) = calls.get_mut(&id) else { return failed(format!("call.show: {id} isn't hosted here")) };
        let mut events = vec![];
        for (i, block) in p.blocks.iter().enumerate() {
            let mut block = serde_json::to_value(block).unwrap_or_else(|_| json!({}));
            // the same id replaces it on the devices: a post's block's own, else the post's place for it
            let bid = match block["id"].as_str() {
                Some(b) if !b.is_empty() => b.to_string(),
                _ => {
                    let b = format!("{post}.{i}");
                    block["id"] = json!(b);
                    b
                }
            };
            let e = json!({"kind": "block", "handle": by, "block": block, "post": post});
            match c.shown.iter_mut().find(|(_, b, _)| *b == bid) {
                Some(was) => was.2 = e.clone(),
                None => {
                    let n = c.next();
                    c.shown.push((n, bid, e.clone()));
                }
            }
            events.push(e);
        }
        let over = c.shown.len().saturating_sub(SHOWN_KEPT);
        c.shown.drain(..over);
        let sounds = c.sounds();
        drop(calls);
        for e in &events {
            tell(&sounds, e);
        }
        done(format!("{id}: {} shown by {by}", events.len()))
    }

    fn member(self: &Arc<Self>, p: pb::CallMemberParams) -> Outcome {
        let id = p.call.id.clone();
        let who = p.member.name.trim_start_matches('@').to_string();
        if !self.calls.lock().unwrap().contains_key(&id) {
            return failed(format!("call.member: {id} isn't hosted here"));
        }
        if p.left {
            let panes: Vec<String> = self
                .calls
                .lock()
                .unwrap()
                .get(&id)
                .map(|c| c.seats.iter().filter(|(_, s)| s.person == who).map(|(p, _)| p.clone()).collect())
                .unwrap_or_default();
            for pane in &panes {
                self.close_pane(pane, "left");
            }
            return done(format!("{id}: {who} left ({} pane(s) closed)", panes.len()));
        }
        self.change(&id, &who, p.muted, p.hand);
        done(format!("{id}: {who}'s mute or hand"))
    }

    async fn end_job(self: &Arc<Self>, p: pb::CallEndParams) -> Outcome {
        let id = p.call.id.clone();
        let by = Some(p.by.name.trim_start_matches('@').to_string()).filter(|b| !b.is_empty());
        if !self.calls.lock().unwrap().contains_key(&id) {
            return done(format!("{id} isn't hosted here (ended already)"));
        }
        self.end(&id, End::Ended, None, by.as_deref());
        done(format!("{id} ended"))
    }

    /// A person shares (StartCallShare): their panes' frames for it are taken from now on. With no frame within
    /// [`SHARE_WITHIN`], it ends, and core hears.
    fn share(self: &Arc<Self>, p: pb::CallShareParams) -> Outcome {
        use pb::call_share::Kind as K;
        let (id, share) = (p.call.id.clone(), p.share.id.clone());
        let Some(no) = u16::try_from(p.no).ok().filter(|n| *n > 0) else {
            return failed(format!("call.share {id}: {share}'s no {} isn't 1..65535", p.no));
        };
        let kind = match p.kind.as_known() {
            Some(K::KIND_CAMERA) => call_shares::Kind::Camera,
            Some(K::KIND_SCREEN) => call_shares::Kind::Screen,
            Some(K::KIND_PANE) => call_shares::Kind::Pane,
            _ => return failed(format!("call.share {id}: {share} has no kind")),
        };
        let who = p.member.name.trim_start_matches('@').to_string();
        let store = {
            let calls = self.calls.lock().unwrap();
            let Some(c) = calls.get(&id) else { return failed(format!("call.share: {id} isn't hosted here")) };
            c.shares.clone()
        };
        if store.about(no).is_some_and(|a| a.id == share) {
            return done(format!("{id}: {share} is on already"));
        }
        if !store.add(&share, no, &who, kind, &p.title) {
            return failed(format!("call.share {id}: {share} or its no {no} is another share's"));
        }
        let (me, call, within) = (Arc::downgrade(self), id.clone(), *self.share_within.lock().unwrap());
        let waited = share.clone();
        tokio::spawn(async move {
            tokio::time::sleep(within).await;
            let Some(me) = me.upgrade() else { return };
            if store.remove_unlive(&waited).is_none() {
                return;
            }
            info!("call {call}: {waited} had no frame in {} s: ended", within.as_secs());
            let calls = me.calls.lock().unwrap();
            if let Some(c) = calls.get(&call) {
                let _ = c.reports.send(Report::Share { share: waited, live_at: None });
            }
        });
        info!("call {id}: {who} shares {share} (no {no}, {}, {:?})", kind.word(), p.title);
        done(format!("{id}: {share} waits for its first frame"))
    }

    /// A share ended (StopCallShare, or core ended it): it's off every device, and its frames go.
    fn unshare(&self, p: pb::CallUnshareParams) -> Outcome {
        let (id, share) = (p.call.id.clone(), p.share.id.clone());
        let calls = self.calls.lock().unwrap();
        let Some(c) = calls.get(&id) else { return done(format!("{id} isn't hosted here (ended already)")) };
        let Some(gone) = c.shares.remove(&share) else { return done(format!("{id}: {share} isn't on")) };
        let sounds = c.sounds();
        drop(calls);
        info!("call {id}: {share} ended");
        off_stage(&sounds, &gone);
        done(format!("{id}: {share} ended"))
    }

    /// A share frame up a call pane, from its person's device: kept for the agents, then sent to every other device
    /// in the call, sealed again for each; never back to the sharer's, never to core. Its first sends everyone the
    /// `share {on}` event (the sharer's device resends its newest frame until it does) and reports it live. False
    /// when it isn't one of that person's shares.
    fn shared(&self, call: &str, pane: &str, person: &str, f: Shared) -> bool {
        let calls = self.calls.lock().unwrap();
        let Some(c) = calls.get(call) else { return false };
        let frame = Frame {
            at_ms: f.at_ms,
            captured_ms: f.captured_ms,
            width: f.width,
            height: f.height,
            jpeg: f.jpeg.clone(),
        };
        let put = c.shares.put(f.no, person, frame);
        if put == Put::NotTheirs {
            return false;
        }
        let others: Vec<Arc<CallPane>> =
            c.seats.iter().filter(|(p, s)| p.as_str() != pane && !s.replaced).map(|(_, s)| s.sound.clone()).collect();
        let mut on = None;
        if put == Put::First {
            if let Some(a) = c.shares.about(f.no) {
                let _ = c.reports.send(Report::Share { share: a.id.clone(), live_at: Some(SystemTime::now()) });
                info!("call {call}: {} is live, from {pane}", a.id);
                on = Some((c.sounds(), share_event(&a, true)));
            }
        }
        drop(calls);
        if let Some((sounds, e)) = on {
            tell(&sounds, &e);
        }
        for o in &others {
            o.send_share(&f);
        }
        true
    }

    /// A person's mute or hand, from core (call.member) or their device (a control): told to everyone when the hand
    /// changes, and to core when either does.
    fn change(&self, call: &str, who: &str, muted: Option<bool>, hand: Option<bool>) {
        let mut calls = self.calls.lock().unwrap();
        let Some(c) = calls.get_mut(call) else { return };
        let Some(person) = c.people.get_mut(who) else {
            debug!("call {call}: a mute or hand for {who}, who isn't in it");
            return;
        };
        let mut changed = false;
        if let Some(m) = muted.filter(|m| *m != person.muted) {
            person.muted = m;
            changed = true;
        }
        let mut floor = None;
        if let Some(h) = hand.filter(|h| *h != person.hand) {
            person.hand = h;
            changed = true;
            c.hands.retain(|x| x != who);
            if h {
                c.hands.push(who.to_string());
            }
            floor = Some((c.sounds(), c.floor_event()));
        }
        if changed {
            let _ = c.reports.send(Report::State);
        }
        drop(calls);
        if let Some((sounds, e)) = floor {
            tell(&sounds, &e);
        }
    }

    // ------------------------------------------------------------------ panes

    /// A call pane may open here for this person: the call is hosted here. Its channel (the agents join in it).
    pub fn check_open(&self, call: &str, person: &str) -> Result<u64, String> {
        if person.is_empty() {
            return Err("a call's pane opens for a person (viewer.person)".into());
        }
        let calls = self.calls.lock().unwrap();
        let c = calls.get(call).ok_or_else(|| format!("{call} isn't hosted on this machine"))?;
        Ok(c.channel)
    }

    /// A call pane opened, its key checked: from now on its events go to `sound`. A person's earlier pane in the
    /// call closes: this device takes over (they stay in it).
    pub fn opened(self: &Arc<Self>, call: &str, pane: &str, person: &str, sound: Arc<CallPane>) -> Result<(), String> {
        let me = Arc::downgrade(self);
        let (c, p, who) = (call.to_string(), pane.to_string(), person.to_string());
        sound.share_to(Arc::new(move |f: Shared| me.upgrade().is_some_and(|h| h.shared(&c, &p, &who, f))));
        let mut calls = self.calls.lock().unwrap();
        let c = calls.get_mut(call).ok_or_else(|| format!("{call} isn't hosted on this machine"))?;
        let earlier: Vec<String> = c
            .seats
            .iter()
            .filter(|(p, s)| s.person == person && *p != pane && !s.replaced)
            .map(|(p, _)| p.clone())
            .collect();
        for p in &earlier {
            if let Some(s) = c.seats.get_mut(p) {
                s.replaced = true;
            }
        }
        if let Some(you) = c.people.get_mut(person) {
            you.pane = pane.to_string();
        }
        c.seats.insert(
            pane.to_string(),
            Seat { person: person.to_string(), sound, seated: false, viewers: 0, replaced: false },
        );
        drop(calls);
        self.panes.lock().unwrap().insert(pane.to_string(), call.to_string());
        for p in &earlier {
            info!("call {call}: {person} moved to pane {pane}; {p} closes");
            self.close_pane(p, "switched to another device");
        }
        Ok(())
    }

    /// How many paths a call pane has attached now. Its first: the engine seats it and the person's in. Each time
    /// from none: the replay.
    pub fn viewers(self: &Arc<Self>, pane: &str, n: usize) {
        let Some(call) = self.panes.lock().unwrap().get(pane).cloned() else { return };
        let mut calls = self.calls.lock().unwrap();
        let Some(c) = calls.get_mut(&call) else { return };
        let Some(seat) = c.seats.get_mut(pane) else { return };
        let was = std::mem::replace(&mut seat.viewers, n);
        if n == 0 || was > 0 {
            return;
        }
        let person = seat.person.clone();
        let seat_now = !std::mem::replace(&mut seat.seated, true);
        let sound = seat.sound.clone();
        let mut joined = false;
        if !seat.replaced {
            match c.people.get_mut(&person) {
                Some(you) => you.pane = pane.to_string(),
                None => {
                    c.people.insert(
                        person.clone(),
                        Person { pane: pane.to_string(), joined_at: SystemTime::now(), muted: false, hand: false },
                    );
                    c.ever = true;
                    joined = true;
                    let _ = c.reports.send(Report::State);
                }
            }
        }
        if seat_now {
            let params = json!({"call": call, "pane": pane, "person": person});
            let _ = c.asks.send(Ask::told("engine.seat", params));
        }
        let others: Vec<Arc<CallPane>> =
            c.seats.iter().filter(|(p, _)| p.as_str() != pane).map(|(_, s)| s.sound.clone()).collect();
        // each live share after who's in, then its newest frame (but the person's own), so the stage isn't blank
        let shown = c.shares.newest_of_each();
        let mut replay = vec![c.members_event()];
        replay.extend(shown.iter().map(|(a, _)| share_event(a, true)));
        let mut came: Vec<(u64, &Value)> = c.shown.iter().map(|(n, _, e)| (*n, e)).collect();
        came.extend(c.steps.iter().map(|(n, e)| (*n, e)));
        came.sort_by_key(|(n, _)| *n);
        replay.extend(came.into_iter().map(|(_, e)| e.clone()));
        replay.push(c.floor_event());
        replay.extend(c.speaking.iter().map(|h| json!({"kind": "speaking", "handle": h, "on": true})));
        drop(calls);
        if joined {
            tell(&others, &json!({"kind": "joined", "handle": person, "role": "person"}));
        }
        for e in &replay {
            tell(std::slice::from_ref(&sound), e);
        }
        for (a, f) in shown.into_iter().filter(|(a, _)| a.handle != person) {
            let (at_ms, captured_ms, width, height, jpeg) = (f.at_ms, f.captured_ms, f.width, f.height, f.jpeg);
            sound.send_share(&Shared { no: a.no, captured_ms, at_ms, width, height, jpeg });
        }
    }

    /// A control from a call pane's device (call.md: `{kind: "mute", on}`, `{kind: "hand", up}`): a hand with no
    /// `up` is lowered (VOICE-15's fourth).
    pub fn control(&self, pane: &str, e: &Value) {
        let Some(call) = self.panes.lock().unwrap().get(pane).cloned() else { return };
        let who = self.calls.lock().unwrap().get(&call).and_then(|c| c.seats.get(pane).map(|s| s.person.clone()));
        let Some(who) = who else { return };
        match e["kind"].as_str() {
            Some("mute") => self.change(&call, &who, Some(e["on"].as_bool().unwrap_or(false)), None),
            Some("hand") => self.change(&call, &who, None, Some(e["up"].as_bool().unwrap_or(false))),
            _ => {}
        }
    }

    /// A call pane closed, whatever closed it: the engine unseats it, and unless another device took over, its person
    /// has left. The last person gone ends the call EMPTY.
    pub fn closed(self: &Arc<Self>, pane: &str, reason: &str) {
        let Some(call) = self.panes.lock().unwrap().remove(pane) else { return };
        let mut calls = self.calls.lock().unwrap();
        let Some(c) = calls.get_mut(&call) else { return };
        let Some(seat) = c.seats.remove(pane) else { return };
        let mut left = None;
        let mut unshared = vec![];
        if c.people.get(&seat.person).is_some_and(|p| p.pane == pane) {
            c.people.remove(&seat.person);
            if c.hands.contains(&seat.person) {
                c.hands.retain(|h| *h != seat.person);
            }
            // their shares end with them (core ends them too, from the report)
            unshared = c.shares.of(&seat.person).iter().filter_map(|s| c.shares.remove(s)).collect();
            left = Some((c.sounds(), seat.person.clone(), c.floor_event()));
            let _ = c.reports.send(Report::State);
        }
        if seat.seated {
            let _ = c.asks.send(Ask::told("engine.unseat", json!({"call": call, "pane": pane})));
        }
        let empty = c.people.is_empty() && c.ever && !c.seats.values().any(|s| !s.replaced);
        drop(calls);
        debug!("call {call}: pane {pane} closed ({reason})");
        if let Some((sounds, who, floor)) = left {
            info!("call {call}: {who} left");
            for gone in &unshared {
                off_stage(&sounds, gone);
            }
            tell(&sounds, &json!({"kind": "left", "handle": who, "role": "person"}));
            tell(&sounds, &floor);
        }
        if empty {
            info!("call {call}: its last person left");
            self.end(&call, End::Empty, None, None);
        }
    }

    // ------------------------------------------------------------------ agents and the engine

    /// The hosted call a pane is a seat of.
    pub fn call_of(&self, pane: &str) -> Option<String> {
        self.panes.lock().unwrap().get(pane).cloned()
    }

    /// A hosted call's shares and their recent frames (call_shares.rs), for its agents.
    pub fn shares(&self, call: &str) -> Option<Arc<ShareStore>> {
        self.calls.lock().unwrap().get(call).map(|c| c.shares.clone())
    }

    /// The shares of the hosted call a pane is a seat of (a live session's pane).
    pub fn shares_of_pane(&self, pane: &str) -> Option<Arc<ShareStore>> {
        self.shares(&self.call_of(pane)?)
    }

    /// An agent's live session joined, on a hosted call's pane (the engine's `agents.join`).
    pub fn agent_joined(&self, pane: &str, handle: &str, live: i64) {
        let Some(call) = self.panes.lock().unwrap().get(pane).cloned() else { return };
        let mut calls = self.calls.lock().unwrap();
        let Some(c) = calls.get_mut(&call) else { return };
        c.agents.insert(handle.to_string(), Agent { live, joined_at: SystemTime::now() });
        let _ = c.reports.send(Report::State);
        let sounds = c.sounds();
        drop(calls);
        info!("call {call}: @{handle} joined (live {live})");
        tell(&sounds, &json!({"kind": "joined", "handle": handle, "role": "agent"}));
    }

    /// An agent's live session left: out of whichever call it was in.
    pub fn agent_left(&self, live: i64) {
        let mut calls = self.calls.lock().unwrap();
        let Some((call, c)) = calls.iter_mut().find(|(_, c)| c.agents.values().any(|a| a.live == live)) else {
            return;
        };
        let Some(handle) = c.agent_of(live) else { return };
        c.agents.remove(&handle);
        let ended = c.end_steps(&handle, None);
        let _ = c.reports.send(Report::State);
        let (call, sounds) = (call.clone(), c.sounds());
        drop(calls);
        info!("call {call}: @{handle} left (live {live})");
        for e in &ended {
            tell(&sounds, e);
        }
        tell(&sounds, &json!({"kind": "left", "handle": handle, "role": "agent"}));
    }

    /// An agent's tool runs: every device hears its `step`. A call still being written has no `text` yet, and isn't one.
    pub fn agent_steps(&self, live: i64, id: &str, text: &str) {
        if id.is_empty() || text.is_empty() {
            return;
        }
        let mut calls = self.calls.lock().unwrap();
        let Some((c, handle)) = calls.values_mut().find_map(|c| c.agent_of(live).map(|h| (c, h))) else { return };
        let at = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
        let e = json!({"kind": "step", "id": id, "handle": handle, "text": text, "state": "start", "at": at});
        let n = c.next();
        c.steps.push((n, e.clone()));
        if c.steps.iter().filter(|(_, s)| s["handle"] == handle).count() > STEPS_KEPT {
            if let Some(oldest) = c.steps.iter().position(|(_, s)| s["handle"] == handle) {
                c.steps.remove(oldest);
            }
        }
        let sounds = c.sounds();
        drop(calls);
        tell(&sounds, &e);
    }

    /// An agent's tool is done (`id`), or its turn is, so any of its still going are: each `step` again, ended.
    pub fn agent_stepped(&self, live: i64, id: Option<&str>) {
        let mut calls = self.calls.lock().unwrap();
        let Some((c, handle)) = calls.values_mut().find_map(|c| c.agent_of(live).map(|h| (c, h))) else { return };
        let ended = c.end_steps(&handle, id);
        let sounds = c.sounds();
        drop(calls);
        for e in &ended {
            tell(&sounds, e);
        }
    }

    /// One of the engine's events on a hosted call's pane, after its paths: a final caption goes to core once (the
    /// engine sends it to every seat), and who's speaking is kept for the replay.
    pub fn engine_event(&self, pane: &str, e: &Value) {
        let Some(call) = self.panes.lock().unwrap().get(pane).cloned() else { return };
        let mut calls = self.calls.lock().unwrap();
        let Some(c) = calls.get_mut(&call) else { return };
        let handle = e["handle"].as_str().unwrap_or_default().trim_start_matches('@').to_string();
        match e["kind"].as_str() {
            Some("speaking") if !handle.is_empty() => {
                if e["on"].as_bool() == Some(true) {
                    c.speaking.insert(handle);
                } else {
                    c.speaking.remove(&handle);
                }
            }
            Some("caption") if e["final"].as_bool() == Some(true) => {
                let text = e["text"].as_str().unwrap_or_default().trim();
                let cid = e["id"].as_str().unwrap_or_default();
                if text.is_empty() || handle.is_empty() || cid.is_empty() || !c.captioned.insert(cid.to_string()) {
                    return;
                }
                let text: String = text.chars().take(4000).collect();
                let _ = c.reports.send(Report::Caption { speaker: handle, text, at: SystemTime::now() });
            }
            _ => {}
        }
    }

    // ------------------------------------------------------------------ the end

    /// Ends a call here: every device hears why (but for EMPTY, which has none), its panes close, the engine ends it
    /// (its agents leave), and core hears (but for ENDED, core's own).
    pub fn end(self: &Arc<Self>, call: &str, reason: End, detail: Option<String>, by: Option<&str>) {
        let Some(c) = self.calls.lock().unwrap().remove(call) else { return };
        let panes: Vec<String> = c.seats.keys().cloned().collect();
        {
            let mut map = self.panes.lock().unwrap();
            for p in &panes {
                map.remove(p);
            }
        }
        if reason != End::Empty {
            let mut e = json!({"kind": "ended", "reason": reason.word()});
            if let Some(by) = by {
                e["by"] = json!(by);
            }
            tell(&c.sounds(), &e);
        }
        if reason != End::Ended {
            let _ = c.reports.send(Report::Close { reason, detail: detail.clone() });
        }
        // the engine ends it after what's asked of it before (its agents leave); its unseats don't follow
        let _ = c.asks.send(Ask::told("engine.end", json!({"call": call, "reason": reason.word()})));
        drop(c); // the reporter and the asker end after what's queued
        for p in &panes {
            self.close_pane(p, reason.word());
        }
        info!("call {call} ended here: {}{}", reason.word(), detail.map(|d| format!(" ({d})")).unwrap_or_default());
    }

    /// The node is stopping: every call here ends SHUTDOWN, and core hears before it goes (within `wait`).
    pub async fn shutdown(self: &Arc<Self>, wait: Duration) {
        let ids = self.ids();
        if ids.is_empty() {
            return;
        }
        let closes: Vec<_> = ids
            .iter()
            .filter_map(|id| {
                let ws = self.calls.lock().unwrap().get(id).map(|c| c.workspace.clone())?;
                Some((id.clone(), ws))
            })
            .collect();
        for id in &ids {
            let Some(c) = self.calls.lock().unwrap().remove(id) else { continue };
            tell(&c.sounds(), &json!({"kind": "ended", "reason": "shutdown"}));
            let mut map = self.panes.lock().unwrap();
            for p in c.seats.keys() {
                map.remove(p);
            }
            drop(map);
            for p in c.seats.keys() {
                self.close_pane(p, "shutdown");
            }
        }
        let core = self.core.clone();
        let sent = tokio::time::timeout(wait, async move {
            for (id, ws) in closes {
                let req = close_request(&ws, &id, End::Shutdown, None);
                match core.call("CallService.CloseCall", req).await {
                    Ok((s, _)) if s < 300 || s == 409 => info!("call {id}: core told it ended (shutdown)"),
                    Ok((s, out)) => warn!("call {id}: CloseCall {s}: {out}"),
                    Err(why) => warn!("call {id}: CloseCall: {why}"),
                }
            }
        })
        .await;
        if sent.is_err() {
            warn!("the node stopped before core heard its calls end; core ends them when it's gone 60 s");
        }
    }

    // ------------------------------------------------------------------ to core

    /// One call's reports, in order, until its close (or the call's gone and nothing waits).
    async fn reporter(self: Arc<Self>, call: String, ws: String, mut rx: mpsc::UnboundedReceiver<Report>) {
        while let Some(first) = rx.recv().await {
            // what's waiting too: states taken as one, captions in one CaptionCall (at most 200)
            let mut batch = vec![first];
            while let Ok(more) = rx.try_recv() {
                batch.push(more);
            }
            let mut captions = vec![];
            let mut state = false;
            let mut shares = vec![];
            for r in batch {
                match r {
                    Report::State => state = true,
                    Report::Caption { speaker, text, at } => captions.push((speaker, text, at)),
                    Report::Share { share, live_at } => shares.push((share, live_at)),
                    Report::Close { reason, detail } => {
                        self.send_captions(&call, &ws, &mut captions).await;
                        for (share, live_at) in std::mem::take(&mut shares) {
                            self.send_share(&call, &ws, &share, live_at).await;
                        }
                        self.send_close(&call, &ws, reason, detail).await;
                        return;
                    }
                }
            }
            self.send_captions(&call, &ws, &mut captions).await;
            if state {
                self.send_state(&call, &ws).await;
            }
            for (share, live_at) in shares {
                self.send_share(&call, &ws, &share, live_at).await;
            }
        }
    }

    async fn send_state(&self, call: &str, ws: &str) {
        let members: Option<Vec<(String, bool, SystemTime, bool, bool)>> =
            self.calls.lock().unwrap().get(call).map(|c| {
                let mut m: Vec<_> =
                    c.people.iter().map(|(h, p)| (h.clone(), false, p.joined_at, p.muted, p.hand)).collect();
                m.extend(c.agents.iter().map(|(h, a)| (h.clone(), true, a.joined_at, false, false)));
                m
            });
        let Some(members) = members else { return }; // ended: its close says the rest
        // never a report that leaves someone out (shipwright, 24392 [24857]): every member's id, or no report
        let handles: Vec<String> = members.iter().map(|m| m.0.clone()).collect();
        let ids = match self.member_ids(ws, &handles).await {
            Ok(ids) => ids,
            Err(why) => return error!("call {call}: not reported, as it would leave someone out: {why}"),
        };
        let mut out = vec![];
        for (handle, agent, at, muted, hand) in members {
            out.push(pb::CallMember {
                member: pb::MemberRef { id: ids[&handle].clone(), name: handle, ..Default::default() }.into(),
                agent,
                joined_at: ts(at).into(),
                muted,
                hand,
                ..Default::default()
            });
        }
        let n = out.len();
        let req = pb::ReportCallRequest {
            workspace: workspace_id(ws).into(),
            call: call_id(call).into(),
            members: out,
            ..Default::default()
        };
        match self.core.call("CallService.ReportCall", wire::to_json(&req)).await {
            Ok((s, _)) if s < 300 => debug!("call {call}: reported, {n} in"),
            Ok((s, out)) => warn!("call {call}: ReportCall {s}: {out}"),
            Err(why) => warn!("call {call}: ReportCall: {why}"),
        }
    }

    async fn send_captions(&self, call: &str, ws: &str, captions: &mut Vec<(String, String, SystemTime)>) {
        for chunk in std::mem::take(captions).chunks(200) {
            // every speaker's id, or not these captions (said, never left out quietly)
            let speakers: Vec<String> = chunk.iter().map(|c| c.0.clone()).collect();
            let ids = match self.member_ids(ws, &speakers).await {
                Ok(ids) => ids,
                Err(why) => {
                    error!("call {call}: {} captions not sent: {why}", chunk.len());
                    continue;
                }
            };
            let mut out = vec![];
            for (speaker, text, at) in chunk {
                out.push(pb::Caption {
                    speaker: pb::MemberRef { id: ids[speaker].clone(), name: speaker.clone(), ..Default::default() }
                        .into(),
                    text: text.clone(),
                    at: ts(*at).into(),
                    ..Default::default()
                });
            }
            if out.is_empty() {
                continue;
            }
            let req = pb::CaptionCallRequest {
                workspace: workspace_id(ws).into(),
                call: call_id(call).into(),
                captions: out,
                ..Default::default()
            };
            match self.core.call("CallService.CaptionCall", wire::to_json(&req)).await {
                Ok((s, _)) if s < 300 => {}
                Ok((s, out)) => warn!("call {call}: CaptionCall {s}: {out}"),
                Err(why) => warn!("call {call}: CaptionCall: {why}"),
            }
        }
    }

    /// A share live (its first frame's time), or ended with no frame.
    async fn send_share(&self, call: &str, ws: &str, share: &str, live_at: Option<SystemTime>) {
        let req = pb::ReportCallShareRequest {
            workspace: workspace_id(ws).into(),
            call: call_id(call).into(),
            share: pb::CallShareRef { id: share.to_string(), ..Default::default() }.into(),
            live_at: live_at.map(ts).into(),
            ended: live_at.is_none(),
            ..Default::default()
        };
        match self.core.call("CallService.ReportCallShare", wire::to_json(&req)).await {
            Ok((s, _)) if s < 300 => {
                debug!("call {call}: {share} reported {}", if req.ended { "ended" } else { "live" })
            }
            Ok((s, out)) => warn!("call {call}: ReportCallShare {s}: {out}"),
            Err(why) => warn!("call {call}: ReportCallShare: {why}"),
        }
    }

    async fn send_close(&self, call: &str, ws: &str, reason: End, detail: Option<String>) {
        let req = close_request(ws, call, reason, detail);
        match self.core.call("CallService.CloseCall", req).await {
            // 409: core ended it already
            Ok((s, _)) if s < 300 || s == 409 => info!("call {call}: core told it ended ({})", reason.word()),
            Ok((s, out)) => warn!("call {call}: CloseCall {s}: {out}"),
            Err(why) => warn!("call {call}: CloseCall: {why}"),
        }
    }

    /// Each handle's member id: as core gave it in the call's commands (both halves of a Ref, members.rs), else
    /// looked up (GetMember), tried three times a second apart before it's an error.
    async fn member_ids(&self, ws: &str, handles: &[String]) -> Result<HashMap<String, String>, String> {
        let mut out = HashMap::new();
        for h in handles {
            let mut tries = 0;
            let id = loop {
                match self.member_id(ws, h).await {
                    Ok(id) => break id,
                    Err(why) if tries >= 2 => return Err(format!("@{h}'s id: {why}")),
                    Err(_) => {
                        tries += 1;
                        tokio::time::sleep(Duration::from_secs(1)).await;
                    }
                }
            };
            out.insert(h.clone(), id);
        }
        Ok(out)
    }

    /// A handle's member id: from what core has sent the node (members.rs), else looked up once (GetMember).
    async fn member_id(&self, ws: &str, handle: &str) -> Result<String, String> {
        if let Some(m) = crate::members::member(handle) {
            return Ok(m.id);
        }
        if let Some(id) = self.ids.lock().unwrap().get(handle) {
            return Ok(id.clone());
        }
        let req = json!({"workspace": {"id": ws}, "member": {"name": handle}});
        let (status, out) = self.core.call("MemberService.GetMember", req).await?;
        let id = out["member"]["id"].as_str().filter(|_| status < 300).map(str::to_string);
        let id = id.ok_or_else(|| format!("GetMember {status}: {out}"))?;
        self.ids.lock().unwrap().insert(handle.to_string(), id.clone());
        Ok(id)
    }
}

/// A share off every device: the `share {on: false}` event (when it was on), and its frames still waiting go.
fn off_stage(sounds: &[Arc<CallPane>], gone: &Asked) {
    if gone.live {
        tell(sounds, &share_event(gone, false));
    }
    for s in sounds {
        s.unshare(gone.no);
    }
}

fn close_request(ws: &str, call: &str, reason: End, detail: Option<String>) -> Value {
    use pb::call::EndReason;
    let reason = match reason {
        End::Empty => EndReason::END_REASON_EMPTY,
        End::Shutdown => EndReason::END_REASON_SHUTDOWN,
        End::Error | End::Ended => EndReason::END_REASON_ERROR,
    };
    let req = pb::CloseCallRequest {
        workspace: workspace_id(ws).into(),
        call: call_id(call).into(),
        reason: reason.into(),
        detail: detail.map(|d| d.chars().take(300).collect()),
        ..Default::default()
    };
    wire::to_json(&req)
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::engine::general_purpose::STANDARD as B64;
    use base64::Engine as _;

    /// The engine on a real host, from a stand-in folder: `models` is what its models module exits with, `python` its
    /// Python (None: an environment to sync from its uv.lock, by a uv this node hasn't), `free` the disk's room.
    fn host_engine(
        name: &str,
        models: u8,
        python: Option<&str>,
        free: fn(&std::path::Path) -> Option<f64>,
    ) -> HostEngine {
        use crate::extensions::host::{Host, Launch, NodeMethods, Refusal};
        use crate::extensions::wire::{Call, Reply};
        struct Nothing;
        impl NodeMethods for Nothing {
            fn answer<'a>(
                &'a self,
                _: &'a crate::extensions::manifest::Manifest,
                _: Call,
            ) -> BoxFuture<'a, Result<Reply, Refusal>> {
                Box::pin(async { Err("nothing here".into()) })
            }
        }
        let dir = std::env::temp_dir().join(format!("mbn-warm-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let package = dir.join("engine/pointman_voice_engine");
        std::fs::create_dir_all(&package).unwrap();
        std::fs::write(dir.join("engine/uv.lock"), "").unwrap();
        std::fs::write(dir.join("engine/pyproject.toml"), "").unwrap();
        std::fs::write(package.join("__init__.py"), "").unwrap();
        std::fs::write(package.join("models.py"), format!("raise SystemExit({models})")).unwrap();
        let main = "import json, sys\nfor line in sys.stdin:\n    m = json.loads(line)\n    \
                    print(json.dumps({'jsonrpc': '2.0', 'id': m.get('id'), 'result': {'protocol': 1}}), flush=True)\n";
        std::fs::write(package.join("__main__.py"), main).unwrap();
        let launch = Launch {
            node: "studio".into(),
            machine: "studio".into(),
            settings: json!({}),
            config_dir: dir.join("config"),
            roots: vec![],
            env: vec![],
            python: python.map(Into::into),
            sdk: None,
            uv: crate::uv::Uv::none("none in tests"),
        };
        let host =
            Host::new(dir.join("engine"), engine::manifest(), &dir.join("state"), launch, Arc::new(Nothing), None);
        host.set_engine();
        HostEngine { free, ..HostEngine::new(host) }
    }

    fn python3() -> Option<&'static str> {
        [
            "/usr/bin/python3",
            "/opt/homebrew/bin/python3",
            "/usr/local/bin/python3",
            "/run/current-system/sw/bin/python3",
        ]
        .into_iter()
        .find(|p| std::path::Path::new(p).exists())
    }

    fn started(e: &HostEngine) -> bool {
        e.started.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// MB-1211: `installed`, the default, downloads nothing as the node starts.
    #[tokio::test]
    async fn a_fresh_node_starts_no_engine_until_a_call() {
        let fresh = host_engine("fresh", 0, None, |_| Some(500.0));
        fresh.start_with_node(CallsWarm::default()).await;
        assert!(!started(&fresh), "its packages aren't here");
        fresh.start_with_node(CallsWarm::Always).await;
        assert!(started(&fresh), "always downloads them");
        fresh.host.stop();
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn an_installed_engine_starts_with_the_node() {
        let Some(python) = python3() else { return };
        // no room needed when there's nothing to download
        let e = host_engine("installed", 0, Some(python), |_| Some(0.1));
        e.start_with_node(CallsWarm::Never).await;
        assert!(!started(&e));
        e.start_with_node(CallsWarm::default()).await;
        assert!(started(&e) && e.host.wait_ready(Duration::from_secs(20)).await, "{:?}", e.host.error());
        e.host.stop();

        // its environment made from an older release's uv.lock: started too, and updated as it starts
        let old = host_engine("oldlock", 0, None, |_| Some(0.1));
        let venv = old.host.state_dir.join("venv");
        std::fs::create_dir_all(venv.join("bin")).unwrap();
        std::os::unix::fs::symlink(python, venv.join("bin/python")).unwrap();
        std::fs::write(venv.join(".pointman-synced"), "0123456789abcdef").unwrap();
        old.start_with_node(CallsWarm::default()).await;
        assert!(started(&old));
        old.host.stop();
    }

    #[tokio::test]
    async fn a_call_is_refused_at_once_when_the_disk_hasnt_room_for_the_engine() {
        let e = Arc::new(host_engine("lowdisk", 1, None, |_| Some(3.0)));
        let core = Arc::new(Core0::default());
        let hosted = Hosted::with_alone(e.clone(), core.clone(), ALONE);
        let out = tokio::time::timeout(Duration::from_secs(10), hosted.perform(&start_job())).await.expect("no hang");
        assert_eq!(out.status, "failed");
        assert!(out.message.contains("which has 3.0 GB: free some space, then call again"), "{}", out.message);
        assert!(!started(&e), "nothing is fetched");
        until("error", || core.of("CallService.CloseCall").len() == 1).await;
        let close = &core.of("CallService.CloseCall")[0];
        assert!(close["detail"].as_str().is_some_and(|d| d.contains("free some space")), "{close}");
    }

    /// MB-1217: a busy machine's models check can time out, which says nothing about what's on its disk.
    #[tokio::test(start_paused = true)] // the check's minute passes at once
    async fn a_models_check_with_no_answer_refuses_no_call() {
        let Some(python) = python3() else { return };
        let slow = host_engine("slowcheck", 0, Some(python), |_| Some(0.1));
        let models = slow.host.root.join("pointman_voice_engine/models.py");
        std::fs::write(models, "import time\ntime.sleep(600)").unwrap();
        assert_eq!(slow.start().await, Ok(()));
        assert!(started(&slow));
        slow.host.stop();
    }

    #[tokio::test]
    async fn models_that_arent_here_need_room() {
        let Some(python) = python3() else { return };
        let e = host_engine("nomodels", 3, Some(python), |_| Some(0.1));
        let why = e.start().await.unwrap_err();
        assert!(why.starts_with("its voice models need"), "{why}");
        assert!(!started(&e));
    }

    /// The engine's stand-in: what it was asked, in order; it answers {} (or refuses `fail`'s method).
    #[derive(Default)]
    struct Engine0 {
        asked: Mutex<Vec<(String, Value)>>,
        fail: Mutex<Option<String>>,
    }

    impl Engine for Engine0 {
        fn ask<'a>(&'a self, method: &'a str, params: Value) -> BoxFuture<'a, Result<Value, String>> {
            Box::pin(async move {
                self.asked.lock().unwrap().push((method.to_string(), params));
                match self.fail.lock().unwrap().as_deref() {
                    Some(m) if m == method => Err("no models".into()),
                    _ => Ok(json!({})),
                }
            })
        }
    }

    impl Engine0 {
        fn methods(&self) -> Vec<String> {
            self.asked.lock().unwrap().iter().map(|(m, _)| m.clone()).collect()
        }
    }

    /// Core's stand-in: each call it took; GetMember answers mem_<n> by handle (james 2, scout 3), the rest {}.
    #[derive(Default)]
    struct Core0 {
        calls: Mutex<Vec<(String, Value)>>,
    }

    impl Core for Core0 {
        fn call<'a>(&'a self, method: &'static str, req: Value) -> BoxFuture<'a, Result<(u16, Value), String>> {
            Box::pin(async move {
                if method == "MemberService.GetMember" {
                    let id = match req["member"]["name"].as_str() {
                        Some("james") => "mem_2",
                        Some("scout") => "mem_3",
                        Some("cairn") => "mem_4",
                        _ => return Ok((404, json!({"code": "not_found"}))),
                    };
                    return Ok((200, json!({"member": {"id": id}})));
                }
                self.calls.lock().unwrap().push((method.to_string(), req));
                Ok((200, json!({})))
            })
        }
    }

    impl Core0 {
        fn of(&self, method: &str) -> Vec<Value> {
            self.calls.lock().unwrap().iter().filter(|(m, _)| m == method).map(|(_, r)| r.clone()).collect()
        }

        /// The members of the last ReportCall, by id, with their mute and hand.
        fn members(&self) -> Vec<(String, bool, bool, bool)> {
            let last = self.of("CallService.ReportCall").pop().unwrap_or(json!({}));
            last["members"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|m| {
                    (
                        m["member"]["id"].as_str().unwrap().to_string(),
                        m["agent"].as_bool().unwrap_or(false),
                        m["muted"].as_bool().unwrap_or(false),
                        m["hand"].as_bool().unwrap_or(false),
                    )
                })
                .collect()
        }
    }

    struct Rig {
        hosted: Arc<Hosted>,
        engine: Arc<Engine0>,
        core: Arc<Core0>,
        closed: Arc<Mutex<Vec<(String, String)>>>,
    }

    fn rig(alone: Duration) -> Rig {
        let (engine, core) = (Arc::new(Engine0::default()), Arc::new(Core0::default()));
        let hosted = Hosted::with_alone(engine.clone(), core.clone(), alone);
        let closed: Arc<Mutex<Vec<(String, String)>>> = Arc::default();
        let (c, h) = (closed.clone(), Arc::downgrade(&hosted));
        // as panes.rs closes one: the hosted calls hear it
        hosted.on_close_pane(Arc::new(move |pane: &str, why: &str| {
            c.lock().unwrap().push((pane.to_string(), why.to_string()));
            if let Some(h) = h.upgrade() {
                h.closed(pane, why);
            }
        }));
        Rig { hosted, engine, core, closed }
    }

    fn job(kind: &str, params: Value) -> Command {
        Command { id: 1, kind: kind.into(), params, machine: None, created_at: None, created_by: None }
    }

    fn start_job() -> Command {
        job(
            "call.start",
            json!({"call": {"id": "call_7"}, "channel": {"id": "ch_4159"}, "agents": [{"name": "scout"}],
                   "startedBy": {"name": "james"}, "workspace": {"id": "ws_1"}}),
        )
    }

    fn pane(id: &str) -> Arc<CallPane> {
        CallPane::new(id, &[7; 32]).0
    }

    /// What a pane's device has heard, by kind.
    fn kinds(p: &CallPane) -> Vec<String> {
        p.held_for_test().iter().map(|e| e["kind"].as_str().unwrap_or_default().to_string()).collect()
    }

    /// Waits (a second at most) for the reporter and the engine's tasks to catch up.
    async fn until(what: &str, f: impl Fn() -> bool) {
        for _ in 0..200 {
            if f() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        panic!("never: {what}");
    }

    #[tokio::test]
    async fn a_call_goes_live_takes_its_people_in_and_ends_empty_when_the_last_goes() {
        let r = rig(ALONE);
        let out = r.hosted.perform(&start_job()).await;
        assert_eq!(out.status, "done", "{}", out.message);
        assert_eq!(r.hosted.ids(), ["call_7"], "the hello names it");
        // the engine readies it with its agents, and the first report (nobody in) makes it live
        assert_eq!(
            r.engine.asked.lock().unwrap()[0],
            ("engine.start".into(), json!({"call": "call_7", "channel": "ch_4159", "agents": ["scout"]}))
        );
        until("live", || r.core.of("CallService.ReportCall").len() == 1).await;
        let live = &r.core.of("CallService.ReportCall")[0];
        assert_eq!(
            (live["workspace"]["id"].as_str(), live["call"]["id"].as_str()),
            (Some("ws_1"), Some("call_7"))
        );
        assert!(r.core.members().is_empty());

        // a pane opens for someone it doesn't host: refused
        assert!(r.hosted.check_open("call_8", "james").is_err());
        assert_eq!(r.hosted.check_open("call_7", "james").unwrap(), 4159, "its agents join in its channel");
        let p1 = pane("pane_1");
        r.hosted.opened("call_7", "pane_1", "james", p1.clone()).unwrap();
        assert!(r.engine.methods().iter().all(|m| m != "engine.seat"), "seated once a path attaches");
        r.hosted.viewers("pane_1", 1);
        until("seated", || r.engine.methods().contains(&"engine.seat".to_string())).await;
        assert_eq!(
            r.engine.asked.lock().unwrap().last().unwrap().1,
            json!({"call": "call_7", "pane": "pane_1", "person": "james"})
        );
        until("james in", || r.core.members().len() == 1).await;
        assert_eq!(r.core.members(), [("mem_2".to_string(), false, false, false)]);
        // the replay: who's in, the floor
        assert_eq!(kinds(&p1), ["members", "floor"]);
        assert_eq!(p1.held_for_test()[0]["members"], json!([{"handle": "james", "role": "person"}]));

        // the last person goes: the engine unseats, core hears nobody's in, and the node ends it EMPTY
        r.hosted.closed("pane_1", "closed");
        until("closed", || r.core.of("CallService.CloseCall").len() == 1).await;
        let close = &r.core.of("CallService.CloseCall")[0];
        assert_eq!(close["reason"], json!("END_REASON_EMPTY"));
        until("ended", || r.engine.methods().contains(&"engine.end".to_string())).await;
        assert!(r.engine.methods().contains(&"engine.unseat".to_string()));
        assert!(r.hosted.ids().is_empty(), "the hello names it no more");
    }

    #[tokio::test]
    async fn a_second_device_takes_over_and_the_first_closes() {
        let r = rig(ALONE);
        r.hosted.perform(&start_job()).await;
        let (p1, p2) = (pane("pane_1"), pane("pane_2"));
        r.hosted.opened("call_7", "pane_1", "james", p1.clone()).unwrap();
        r.hosted.viewers("pane_1", 1);
        until("james in", || r.core.members().len() == 1).await;
        let reports = r.core.of("CallService.ReportCall").len();

        // the iPhone joins too: the Mac's pane closes, and James stays in
        r.hosted.opened("call_7", "pane_2", "james", p2.clone()).unwrap();
        assert_eq!(*r.closed.lock().unwrap(), [("pane_1".to_string(), "switched to another device".to_string())]);
        r.hosted.viewers("pane_2", 1);
        until("seated twice", || r.engine.methods().iter().filter(|m| *m == "engine.seat").count() == 2).await;
        until("unseated", || r.engine.methods().contains(&"engine.unseat".to_string())).await;
        tokio::time::sleep(Duration::from_millis(30)).await;
        assert!(r.core.of("CallService.CloseCall").is_empty(), "a switch isn't the call emptying");
        assert_eq!(r.core.members(), [("mem_2".to_string(), false, false, false)]);
        assert_eq!(r.core.of("CallService.ReportCall").len(), reports, "nobody left or came");
        assert_eq!(kinds(&p2), ["members", "floor"]);
        assert!(!kinds(&p1).contains(&"left".to_string()));

        // then the iPhone goes: that's James leaving
        r.hosted.closed("pane_2", "closed");
        until("empty", || r.core.of("CallService.CloseCall").len() == 1).await;
    }

    #[tokio::test]
    async fn each_job_does_its_part() {
        let r = rig(ALONE);
        r.hosted.perform(&start_job()).await;
        let (p1, p2) = (pane("pane_1"), pane("pane_2"));
        r.hosted.opened("call_7", "pane_1", "james", p1.clone()).unwrap();
        r.hosted.viewers("pane_1", 1);
        r.hosted.opened("call_7", "pane_2", "cairn", p2.clone()).unwrap();
        r.hosted.viewers("pane_2", 1);
        until("both in", || r.core.members().len() == 2).await;
        assert!(kinds(&p1).contains(&"joined".to_string()), "James hears cairn come in");

        // call.invite: the engine brings the agents in
        let out =
            r.hosted.perform(&job("call.invite", json!({"call": {"id": "call_7"}, "agents": [{"name": "design"}]}))).await;
        assert_eq!(out.status, "done", "{}", out.message);
        assert_eq!(
            r.engine.asked.lock().unwrap().last().unwrap(),
            &("engine.invite".to_string(), json!({"call": "call_7", "agents": ["design"]}))
        );

        // call.show: every device shows it under whoever showed it
        let block = json!({"id": "block_9", "text": {"markdown": "the plan"}});
        let out = r
            .hosted
            .perform(&job(
                "call.show",
                json!({"call": {"id": "call_7"}, "post": {"id": "post_12"}, "blocks": [block], "by": {"name": "cairn"}}),
            ))
            .await;
        assert_eq!(out.status, "done", "{}", out.message);
        for p in [&p1, &p2] {
            let shown = p.held_for_test().into_iter().find(|e| e["kind"] == "block").expect("shown");
            assert_eq!(
                (shown["handle"].as_str(), shown["block"]["id"].as_str()),
                (Some("cairn"), Some("block_9"))
            );
        }

        // call.member: a hand goes up for everyone, and core hears; a mute too
        let out = r
            .hosted
            .perform(&job("call.member", json!({"call": {"id": "call_7"}, "member": {"name": "james"}, "hand": true})))
            .await;
        assert_eq!(out.status, "done", "{}", out.message);
        assert_eq!(p2.held_for_test().last().unwrap(), &json!({"kind": "floor", "hands": ["james"]}));
        until("hand up", || r.core.members().iter().any(|m| m.0 == "mem_2" && m.3)).await;
        // the same from James's device: a mute, and a hand with no `up` is lowered
        r.hosted.control("pane_1", &json!({"kind": "mute", "on": true}));
        r.hosted.control("pane_1", &json!({"kind": "hand"}));
        until("muted, hand down", || r.core.members().iter().any(|m| m.0 == "mem_2" && m.2 && !m.3)).await;
        assert_eq!(p2.held_for_test().last().unwrap(), &json!({"kind": "floor", "hands": []}));

        // a device joining late hears the replay: who's in, what's shown, the floor, who's speaking
        r.hosted.engine_event("pane_1", &json!({"kind": "speaking", "handle": "cairn", "on": true}));
        let p3 = pane("pane_3");
        r.hosted.opened("call_7", "pane_3", "james", p3.clone()).unwrap();
        r.hosted.viewers("pane_3", 1);
        assert_eq!(kinds(&p3), ["members", "block", "floor", "speaking"]);

        // call.member left: their panes go
        let out = r
            .hosted
            .perform(&job("call.member", json!({"call": {"id": "call_7"}, "member": {"name": "cairn"}, "left": true})))
            .await;
        assert_eq!(out.status, "done", "{}", out.message);
        assert!(r.closed.lock().unwrap().contains(&("pane_2".to_string(), "left".to_string())));
        until("cairn out", || r.core.members().iter().all(|m| m.0 != "mem_4")).await;

        // call.end: everyone hears who ended it, its panes close, the engine ends it; core ended it, so no CloseCall
        let out = r.hosted.perform(&job("call.end", json!({"call": {"id": "call_7"}, "by": {"name": "james"}}))).await;
        assert_eq!(out.status, "done", "{}", out.message);
        assert_eq!(p3.held_for_test().last().unwrap(), &json!({"kind": "ended", "reason": "ended", "by": "james"}));
        assert!(r.closed.lock().unwrap().iter().any(|(p, why)| p == "pane_3" && why == "ended"));
        until("ended", || r.engine.methods().contains(&"engine.end".to_string())).await;
        tokio::time::sleep(Duration::from_millis(30)).await;
        assert!(r.core.of("CallService.CloseCall").is_empty());
        // and a job for a call it no longer hosts
        let out = r.hosted.perform(&job("call.show", json!({"call": {"id": "call_7"}, "blocks": []}))).await;
        assert_eq!(out.status, "failed");
    }

    /// An agent's tools show on every device as they run and end; one that joins late gets the newest 20 of each
    /// agent's among the blocks, in the order they came.
    #[tokio::test]
    async fn an_agents_steps_show_as_they_go_and_replay_among_the_blocks() {
        let r = rig(ALONE);
        r.hosted.perform(&start_job()).await;
        let (p1, p2) = (pane("pane_1"), pane("pane_2"));
        r.hosted.opened("call_7", "pane_1", "james", p1.clone()).unwrap();
        r.hosted.viewers("pane_1", 1);
        r.hosted.opened("call_7", "pane_2", "cairn", p2.clone()).unwrap();
        r.hosted.viewers("pane_2", 1);
        r.hosted.agent_joined("pane_1", "scout", 41);
        r.hosted.agent_joined("pane_1", "design", 42);
        let steps = |p: &Arc<CallPane>| -> Vec<Value> {
            p.held_for_test().into_iter().filter(|e| e["kind"] == "step").collect()
        };

        r.hosted.agent_steps(41, "t1", ""); // still being written
        r.hosted.agent_steps(99, "t1", "Read a file"); // nobody's here
        assert!(steps(&p1).is_empty());
        r.hosted.agent_steps(41, "t1", "Read build.log");
        r.hosted.agent_stepped(41, Some("t1"));
        r.hosted.agent_stepped(41, Some("t1")); // ended already: said once
        for p in [&p1, &p2] {
            let got = steps(p);
            assert_eq!(got.len(), 2, "{got:?}");
            let at = got[0]["at"].as_u64().unwrap();
            assert!(at > 1_700_000_000_000, "Unix time in ms: {at}");
            let step = |state: &str| json!({"kind": "step", "id": "t1", "handle": "scout", "text": "Read build.log", "state": state, "at": at});
            assert_eq!(got, [step("start"), step("end")], "its end has its start's time");
        }

        let show = |id: &str| {
            job(
                "call.show",
                json!({"call": {"id": "call_7"}, "post": {"id": "post_12"}, "by": {"name": "scout"},
                "blocks": [{"id": id, "text": {"markdown": "the plan"}}]}),
            )
        };
        r.hosted.perform(&show("block_1")).await;
        r.hosted.agent_steps(42, "d1", "Ran a command");
        r.hosted.perform(&show("block_2")).await;
        r.hosted.perform(&show("block_1")).await; // replaced where it was

        // a turn cut off ends what the agent had going, and only that agent's
        r.hosted.agent_steps(41, "t2", "Searched the code");
        r.hosted.agent_stepped(41, None);
        let last = steps(&p1).pop().unwrap();
        assert_eq!((&last["id"], &last["state"]), (&json!("t2"), &json!("end")));

        let late = |name: &str| {
            let p = pane(name);
            r.hosted.opened("call_7", name, "james", p.clone()).unwrap();
            r.hosted.viewers(name, 1);
            let ids = |e: &Value| e["block"]["id"].as_str().or(e["id"].as_str()).map(str::to_string);
            let kept: Vec<Value> =
                p.held_for_test().into_iter().filter(|e| e["kind"] == "step" || e["kind"] == "block").collect();
            (kept.iter().filter_map(ids).collect::<Vec<_>>(), kept)
        };
        let (ids, kept) = late("pane_3");
        assert_eq!(ids, ["t1", "block_1", "d1", "block_2", "t2"]);
        let states: Vec<&str> = kept.iter().filter_map(|e| e["state"].as_str()).collect();
        assert_eq!(states, ["end", "start", "end"], "each once, as it is now");

        for n in 0..25 {
            r.hosted.agent_steps(41, &format!("m{n}"), "Ran a command");
        }
        let (ids, _) = late("pane_4");
        assert_eq!(ids.iter().filter(|i| i.starts_with('m')).count(), 20);
        assert!(
            ids.contains(&"d1".to_string()) && !ids.contains(&"t1".to_string()) && !ids.contains(&"m4".to_string()),
            "{ids:?}"
        );

        // an agent that leaves mid-tool has nothing still going
        r.hosted.agent_left(42);
        let (_, kept) = late("pane_5");
        assert!(kept.iter().any(|e| e["id"] == "d1" && e["state"] == "end"), "{kept:?}");
    }

    #[tokio::test]
    async fn agents_are_members_and_each_final_caption_goes_to_core_once() {
        let r = rig(ALONE);
        r.hosted.perform(&start_job()).await;
        let (p1, p2) = (pane("pane_1"), pane("pane_2"));
        r.hosted.opened("call_7", "pane_1", "james", p1.clone()).unwrap();
        r.hosted.viewers("pane_1", 1);
        r.hosted.opened("call_7", "pane_2", "cairn", p2.clone()).unwrap();
        r.hosted.viewers("pane_2", 1);
        // the engine's agents.join on pane_1
        r.hosted.agent_joined("pane_1", "scout", 41);
        until("scout in", || r.core.members().iter().any(|m| m.0 == "mem_3" && m.1)).await;
        assert!(kinds(&p2).contains(&"joined".to_string()));
        // the engine sends each caption to every seat: core takes it once; partials and empty ones never
        for p in ["pane_1", "pane_2"] {
            r.hosted.engine_event(
                p,
                &json!({"kind": "caption", "id": "scout-1", "handle": "scout", "text": "Hello both", "final": false}),
            );
            r.hosted.engine_event(
                p,
                &json!({"kind": "caption", "id": "scout-1", "handle": "scout", "text": "Hello both.", "final": true}),
            );
            r.hosted.engine_event(
                p,
                &json!({"kind": "caption", "id": "james-2", "handle": "james", "text": " ", "final": true}),
            );
        }
        until("captioned", || !r.core.of("CallService.CaptionCall").is_empty()).await;
        tokio::time::sleep(Duration::from_millis(30)).await;
        let sent = r.core.of("CallService.CaptionCall");
        let lines: Vec<(String, String)> = sent
            .iter()
            .flat_map(|c| c["captions"].as_array().cloned().unwrap_or_default())
            .map(|c| (c["speaker"]["id"].as_str().unwrap().into(), c["text"].as_str().unwrap().into()))
            .collect();
        assert_eq!(lines, [("mem_3".to_string(), "Hello both.".to_string())]);
        assert!(sent[0]["captions"][0]["at"].as_str().is_some_and(|t| t.ends_with('Z')), "{}", sent[0]);
        // the pane it joined on goes (James switches, or leaves): it stays in; its session leaving takes it out
        r.hosted.closed("pane_1", "closed");
        until("james out", || r.core.members().iter().all(|m| m.0 != "mem_2")).await;
        assert!(r.core.members().iter().any(|m| m.0 == "mem_3"), "{:?}", r.core.members());
        r.hosted.agent_left(41);
        until("scout out", || r.core.members().iter().all(|m| m.0 != "mem_3")).await;
        assert!(kinds(&p2).contains(&"left".to_string()));
    }

    #[tokio::test]
    async fn a_call_nobody_comes_to_ends_empty_and_one_the_engine_cant_start_ends_error() {
        let r = rig(Duration::from_millis(50));
        r.hosted.perform(&start_job()).await;
        until("empty", || r.core.of("CallService.CloseCall").len() == 1).await;
        assert_eq!(r.core.of("CallService.CloseCall")[0]["reason"], json!("END_REASON_EMPTY"));
        assert!(r.hosted.ids().is_empty());

        let r = rig(ALONE);
        *r.engine.fail.lock().unwrap() = Some("engine.start".into());
        let out = r.hosted.perform(&start_job()).await;
        assert_eq!(out.status, "failed");
        assert!(out.message.contains("no models"), "{}", out.message);
        until("error", || r.core.of("CallService.CloseCall").len() == 1).await;
        let close = &r.core.of("CallService.CloseCall")[0];
        assert_eq!(close["reason"], json!("END_REASON_ERROR"));
        assert!(close["detail"].as_str().is_some_and(|d| d.contains("no models")), "{close}");
        assert!(r.core.of("CallService.ReportCall").is_empty(), "never live");
    }

    /// VOICE-25: call.start's wait_for_people is how long a call waits for a person (an agent's call, 10 minutes),
    /// over the node's own 60 s.
    #[tokio::test]
    async fn a_call_waits_for_people_as_long_as_its_start_says() {
        let r = rig(ALONE);
        let mut start = start_job();
        start.params["waitForPeople"] = json!("0.200s");
        let t = std::time::Instant::now();
        r.hosted.perform(&start).await;
        until("empty", || r.core.of("CallService.CloseCall").len() == 1).await;
        assert!(t.elapsed() >= Duration::from_millis(200), "{:?}", t.elapsed());
        assert_eq!(r.core.of("CallService.CloseCall")[0]["reason"], json!("END_REASON_EMPTY"));

        let r = rig(Duration::from_millis(50));
        let mut start = start_job();
        start.params["waitForPeople"] = json!("600s");
        r.hosted.perform(&start).await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(r.core.of("CallService.CloseCall").is_empty(), "still waiting for a person");
        assert_eq!(r.hosted.ids(), ["call_7"]);
    }

    #[tokio::test]
    async fn the_node_stopping_ends_every_call_shutdown() {
        let r = rig(ALONE);
        r.hosted.perform(&start_job()).await;
        let mut second = start_job();
        second.params["call"] = json!({"id": "call_8"});
        second.params["channel"] = json!({"id": "ch_12"});
        r.hosted.perform(&second).await;
        let p1 = pane("pane_1");
        r.hosted.opened("call_7", "pane_1", "james", p1.clone()).unwrap();
        r.hosted.viewers("pane_1", 1);
        r.hosted.shutdown(Duration::from_secs(1)).await;
        let closes = r.core.of("CallService.CloseCall");
        let mut ids: Vec<&str> = closes.iter().map(|c| c["call"]["id"].as_str().unwrap()).collect();
        ids.sort();
        assert_eq!(ids, ["call_7", "call_8"]);
        assert!(closes.iter().all(|c| c["reason"] == "END_REASON_SHUTDOWN"));
        assert_eq!(p1.held_for_test().last().unwrap(), &json!({"kind": "ended", "reason": "shutdown"}));
        assert!(r.closed.lock().unwrap().iter().any(|(p, _)| p == "pane_1"));
        assert!(r.hosted.ids().is_empty());
    }

    #[tokio::test]
    async fn a_live_call_keeps_its_marker_for_the_heavy_lock() {
        let dir = std::env::temp_dir().join(format!("mbn-callmarks-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let r = rig(ALONE);
        r.hosted.mark_calls_in(dir.clone());
        r.hosted.perform(&start_job()).await;
        until("marked", || dir.join("call_7").exists()).await;
        r.hosted.perform(&job("call.end", json!({"call": {"id": "call_7"}, "by": {"name": "james"}}))).await;
        // gone at its next touch (10 s): not waited for here
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn share_job(share: &str, no: u32, member: &str, kind: &str) -> Command {
        job(
            "call.share",
            json!({"call": {"id": "call_7"}, "share": {"id": share}, "no": no, "member": {"name": member}, "kind": kind,
                   "title": "Display 1"}),
        )
    }

    /// A device's pane in the call with a path attached, as a device reads it.
    fn device(r: &Rig, pane_id: &str, person: &str) -> (Arc<CallPane>, crate::call::TestPath) {
        let p = pane(pane_id);
        r.hosted.opened("call_7", pane_id, person, p.clone()).unwrap();
        let path = p.path_for_test();
        r.hosted.viewers(pane_id, 1);
        (p, path)
    }

    fn kinds_of(events: &[Value]) -> Vec<&str> {
        events.iter().map(|e| e["kind"].as_str().unwrap_or_default()).collect()
    }

    /// A share's frames go from its person's device to every other device in the call, sealed again for each, never
    /// back to the sharer's and never to core; each path keeps the newest; its first frame puts it on every stage and
    /// reports it live; a device that comes late gets it and its newest frame; a frame for someone else's share, or
    /// for one that has ended, is dropped.
    #[tokio::test]
    async fn a_shares_frames_go_to_every_other_device_and_never_to_core() {
        let r = rig(ALONE);
        r.hosted.perform(&start_job()).await;
        let (p1, t1) = device(&r, "pane_1", "james");
        let (p2, t2) = device(&r, "pane_2", "cairn");
        t1.events();
        t2.events();
        let out = r.hosted.perform(&share_job("share_7", 7, "@james", "KIND_SCREEN")).await;
        assert_eq!(out.status, "done", "{}", out.message);
        let out = r.hosted.perform(&share_job("share_7", 7, "james", "KIND_SCREEN")).await;
        assert_eq!(out.status, "done", "the same again: {}", out.message);
        assert_eq!(r.hosted.perform(&share_job("share_8", 7, "cairn", "KIND_CAMERA")).await.status, "failed");
        assert!(r.hosted.shares("call_7").unwrap().live().is_empty(), "not live before its first frame");

        let picture = b"\xff\xd8 a secret picture \xff\xd9";
        p1.share_up_for_test(0, 7, 1_000, picture).unwrap();
        // on every stage, the sharer's too (its device stops resending then), and reported live
        let on = json!({"kind": "share", "id": "share_7", "no": 7, "handle": "james", "share": "screen",
                        "title": "Display 1", "on": true});
        assert_eq!(t1.events(), [on.clone()]);
        assert_eq!(t2.events(), [on.clone()]);
        assert_eq!(t2.shares(), [(0, 7, picture.to_vec())]);
        assert!(t1.shares().is_empty(), "never back to the sharer");
        until("live", || !r.core.of("CallService.ReportCallShare").is_empty()).await;
        let live = &r.core.of("CallService.ReportCallShare")[0];
        assert_eq!(live["share"]["id"], "share_7");
        assert!(live["liveAt"].as_str().is_some_and(|t| t.ends_with('Z')) && live.get("ended").is_none(), "{live}");
        let store = r.hosted.shares_of_pane("pane_2").unwrap();
        assert_eq!(store.live().iter().map(|l| l.id.as_str()).collect::<Vec<_>>(), ["share_7"]);

        // newest wins on a path the device hasn't read; the store keeps the newest for agents
        for seq in 1..4u64 {
            p1.share_up_for_test(seq, 7, 1_000 + seq * 200, format!("frame {seq}").as_bytes()).unwrap();
        }
        assert_eq!(t2.shares(), [(3, 7, b"frame 3".to_vec())]);
        assert_eq!(&store.newest("share_7").unwrap().jpeg[..], b"frame 3");
        assert!(t2.events().is_empty(), "one share event, at its first frame");

        // a device that comes late: who's in, the share, the floor, then its newest frame
        let (_, t3) = device(&r, "pane_3", "scout");
        t2.events();
        let late = t3.events();
        assert_eq!(kinds_of(&late), ["members", "share", "floor"]);
        assert_eq!(late[1], on);
        assert_eq!(t3.shares(), [(0, 7, b"frame 3".to_vec())]);
        // the sharer's own device back from no path: the share, never its own frame
        r.hosted.viewers("pane_1", 0);
        r.hosted.viewers("pane_1", 1);
        assert!(kinds_of(&t1.events()).contains(&"share"));
        assert!(t1.shares().is_empty());

        // cairn can't send into James's share
        p2.share_up_for_test(0, 7, 2_000, b"cairn's").unwrap();
        assert_eq!(p2.shares_dropped().0, 1);
        assert!(t1.shares().is_empty() && t3.shares().is_empty());

        // it ends: off every stage; frames after it are dropped
        let unshare = job("call.unshare", json!({"call": {"id": "call_7"}, "share": {"id": "share_7"}}));
        assert_eq!(r.hosted.perform(&unshare).await.status, "done");
        let mut off = on.clone();
        off["on"] = json!(false);
        assert_eq!(t2.events(), [off.clone()]);
        assert_eq!(t3.events(), [off]);
        p1.share_up_for_test(4, 7, 3_000, b"after").unwrap();
        assert_eq!(p1.shares_dropped().0, 1);
        assert!(t2.shares().is_empty() && store.live().is_empty());

        // never to core: nothing it was sent holds a frame
        tokio::time::sleep(Duration::from_millis(30)).await;
        let sent = serde_json::to_string(&*r.core.calls.lock().unwrap()).unwrap();
        assert!(!sent.contains("secret picture") && !sent.contains(&B64.encode(picture)) && !sent.contains("frame 3"));
        let methods: BTreeSet<String> = r.core.calls.lock().unwrap().iter().map(|(m, _)| m.clone()).collect();
        let want = ["CallService.ReportCall", "CallService.ReportCallShare"].map(String::from);
        assert_eq!(methods, BTreeSet::from(want));
    }

    /// A share whose first frame doesn't come in time ends, and core hears; one whose person leaves goes off every
    /// stage with them; a share that's live is never ended for want of frames (James, 22556 [22723]).
    #[tokio::test]
    async fn a_share_ends_with_no_first_frame_in_time_and_when_its_person_leaves() {
        let r = rig(ALONE);
        *r.hosted.share_within.lock().unwrap() = Duration::from_millis(100);
        r.hosted.perform(&start_job()).await;
        let (p1, _t1) = device(&r, "pane_1", "james");
        let (p2, t2) = device(&r, "pane_2", "cairn");
        r.hosted.perform(&share_job("share_8", 8, "cairn", "KIND_CAMERA")).await;
        r.hosted.perform(&share_job("share_9", 9, "james", "KIND_SCREEN")).await;
        p1.share_up_for_test(0, 9, 1_000, b"x").unwrap();
        until("ended", || r.core.of("CallService.ReportCallShare").iter().any(|q| q["ended"] == true)).await;
        let reports = r.core.of("CallService.ReportCallShare");
        let ended: Vec<&Value> = reports.iter().filter(|q| q["ended"] == true).collect();
        assert_eq!(ended.len(), 1);
        assert_eq!(ended[0]["share"]["id"], "share_8");
        assert!(ended[0].get("liveAt").is_none(), "{}", ended[0]);
        p2.share_up_for_test(0, 8, 2_000, b"too late").unwrap();
        assert_eq!(p2.shares_dropped().0, 1, "it ended");
        tokio::time::sleep(Duration::from_millis(150)).await;
        let store = r.hosted.shares("call_7").unwrap();
        assert_eq!(store.live().len(), 1, "a live share stays, frames or not");

        // James leaves: his share goes off the stage before he does, and its frames with it
        t2.events();
        r.hosted.closed("pane_1", "closed");
        let heard = t2.events();
        assert_eq!(kinds_of(&heard), ["share", "left", "floor"]);
        assert_eq!((heard[0]["id"].as_str(), heard[0]["on"].as_bool()), (Some("share_9"), Some(false)));
        assert!(store.live().is_empty());
    }

    #[test]
    fn its_kinds_and_its_panes_sound() {
        assert!(KINDS.iter().all(|k| is_call_kind(k)) && !is_call_kind("pane.open"));
        for k in KINDS {
            assert!(jobparams::built_in(k), "{k} has its message in JobParams");
        }
        assert!(is_call_kind("call.share") && is_call_kind("call.unshare"));
        assert_eq!(shape()["down"]["rate"], 24000);
        assert_eq!(shape()["up"]["rate"], 16000);
    }
}
