//! Calls on a live board (VEL-109; docs/dev/calls.md, docs/dev/call.md): core's CallsService as Swift's BoardCalls
//! calls it (ios/MessageBoard/Networking/V1/BoardV1+Calls.swift), the `call.*` events into next-board's CallStore, and
//! this device's call pane.
//!
//! - **Acts** go on the writer, in order, as Swift's CallStore chains them. StartCall, then JoinCall once its node
//!   takes it: now if it's live, else when `call.updated` says so. StartCall's 409 (the thread has a live call) joins
//!   that call instead (ListCalls). The call this device was in elsewhere is left once the new one has said yes. A
//!   refusal's line ("Couldn't join the call: …") waits in `take_refused`.
//! - **Mute and hand** show here at once and go back if core says no.
//! - **The pane** opens the first time the call view asks (`feed`), only for a call joined here and live. It's
//!   CreatePane with `call` in place of an extension; its key is sealed to the call's machine with kind `call`, and
//!   the open is signed by this Mac's device (`pane.open` with `call` and `target: {call}`), as a video pane's is
//!   (video.rs). The node's `opened` (its sound's formats and where it listens) makes the call's feed: its direct path
//!   and its sound (call_feed.rs).
//!
//! The pane's key never leaves here but sealed, and nothing logs it.

use std::collections::HashMap;
use std::sync::{Arc, Weak};

use next_board::call_room::{CallFeed, CallPane, Direct, FeedNow, PathState, Sound};
use next_board::calls::{self, Call, CallStore, Start};
use next_board::pb;
use pointman_client::{Client, Error as E};
use rand_core::{OsRng, RngCore};
use serde_json::{Value, json};
use zeroize::Zeroizing;

use crate::locks::Mutex;
use crate::writes::{self, Work, send_work};
use crate::{Shared, open};

/// The calls this app knows, and this device's call's pane.
#[derive(Default)]
pub(crate) struct Calls {
    store: Mutex<CallStore>,
    panes: Mutex<Panes>,
    /// the board itself and its client, for what an event sets going (JoinCall once a call started here goes live)
    this: Mutex<Weak<Shared>>,
    client: Mutex<Option<Client>>,
}

#[derive(Default)]
struct Panes {
    /// by call id: the pane asked for, until its node's `opened` comes; then its feed
    by_call: HashMap<String, Slot>,
    /// `paneCtl opened` for a pane whose CreatePane hasn't answered yet (the node's answer can beat core's), by pane
    early: HashMap<String, Value>,
}

enum Slot {
    /// CreatePane asked, its answer not in yet
    Asking,
    /// CreatePane answered: the pane, its key and its machine, waiting on the node's `opened`
    Opening { pane: String, key: Zeroizing<[u8; 32]>, machine: String },
    /// its node opened it: its feed (one that says why, for a pane that couldn't open: asked again only by joining
    /// again)
    Open { pane: String, feed: Arc<dyn CallFeed> },
}

impl Slot {
    fn pane(&self) -> Option<&str> {
        match self {
            Slot::Opening { pane, .. } | Slot::Open { pane, .. } => Some(pane),
            Slot::Asking => None,
        }
    }
}

/// The board and its client, given once as it's made.
pub(crate) fn init(shared: &Arc<Shared>, client: &Client) {
    *shared.calls.this.lock().unwrap() = Arc::downgrade(shared);
    *shared.calls.client.lock().unwrap() = Some(client.clone());
}

/// The store, for you as core has you now (a sign-in as someone else starts it again).
fn store(shared: &Shared) -> std::sync::MutexGuard<'_, CallStore> {
    let me = shared.state.lock().unwrap().me_id.clone();
    let mut s = shared.calls.store.lock().unwrap();
    if s.me() != me {
        s.reset(&me);
    }
    s
}

/// What the screens draw from.
pub(crate) fn snapshot(shared: &Shared) -> CallStore {
    store(shared).clone()
}

/// Whether you're in a call, here or on another device: nothing is fetched ahead meanwhile (ahead.rs).
pub(crate) fn in_call(shared: &Shared) -> bool {
    store(shared).in_call()
}

pub(crate) fn take_open(shared: &Shared) -> Option<String> {
    store(shared).take_open()
}

pub(crate) fn take_notice(shared: &Shared) -> Option<String> {
    store(shared).take_notice()
}

/// `{"call": {"id": …}}`
fn call_ref(id: &str) -> Value {
    json!({"call": {"id": id}})
}

/// One of the CallsService's calls, its answer's Call. Core's error boxed: it's large (clippy's result_large_err).
fn ask(c: &Client, method: &str, req: Value) -> Result<Call, Box<E>> {
    let v: Value = crate::call_as(c, method, req)?;
    serde_json::from_value(v["call"].clone()).map_err(|e| Box::new(E::Decode(e.to_string())))
}

/// A refusal's line: what didn't go, in core's words.
fn line(what: &str, e: &E) -> String {
    format!("{what}: {}", writes::words(&e.to_string()))
}

/// On the writer, after what's there already; a line from `run` is shown as a refusal.
fn on_writer(shared: &Shared, run: impl FnOnce(&Shared, &Client) -> Result<(), String> + Send + 'static) {
    let (Some(s), Some(c)) = (shared.calls.this.lock().unwrap().upgrade(), shared.calls.client.lock().unwrap().clone()) else { return };
    send_work(&s, &c, Work::Run {
        run: Box::new(move |s, c| run(s, c).map(|()| Value::Null)),
        back: Box::new(|_, line| Some(line.to_string())),
        took: Box::new(|_, _| {}),
    });
}

/// A `call.started`, `call.updated` or `call.ended` event's Call: kept, and a start of this device's that went live is
/// joined.
pub(crate) fn heard(shared: &Shared, call: Option<pb::Call>) {
    let Some(call) = call else { return };
    let join = store(shared).take(call);
    shared.changed();
    if let Some(id) = join {
        on_writer(shared, move |s, c| join_started(s, c, &id));
    }
}

/// JoinCall for the call this device started, now its node has taken it; its panel then comes forward. Turned down,
/// it isn't this device's after all.
fn join_started(s: &Shared, c: &Client, id: &str) -> Result<(), String> {
    let joined = ask(c, "JoinCall", call_ref(id));
    let mut st = store(s);
    let out = match joined {
        Ok(call) => {
            st.joined_started(call);
            Ok(())
        }
        Err(e) => {
            st.join_failed(id);
            Err(line("Couldn't join the call", &e))
        }
    };
    drop(st);
    s.changed();
    out
}

/// JoinCall from the card, the bar or ⇧⌘H: then it's this device's call and its panel comes forward; the call it was in
/// elsewhere is left.
fn join_now(s: &Shared, c: &Client, id: &str) -> Result<(), String> {
    let call = ask(c, "JoinCall", call_ref(id)).map_err(|e| line("Couldn't join the call", &e))?;
    let next = store(s).joined_call(call);
    s.changed();
    if let Some(was) = next.leave {
        left(s, c, &was);
    }
    Ok(())
}

/// LeaveCall for a call this device has let go already: core's answer kept; a refusal said.
fn left(s: &Shared, c: &Client, id: &str) {
    close_pane(s, id);
    match ask(c, "LeaveCall", call_ref(id)) {
        Ok(call) => {
            store(s).take(call);
        }
        Err(e) => s.state.lock().unwrap().refused.push(line("Couldn't leave the call", &e)),
    }
    s.changed();
}

/// The thread's live call as core has it now (ListCalls {thread, live}).
fn live_in(c: &Client, thread: &str) -> Result<Vec<Call>, Box<E>> {
    let v: Value = crate::call_as(c, "ListCalls", json!({"channel": {"id": thread}, "live": true}))?;
    Ok(v["calls"].as_array().into_iter().flatten().filter_map(|c| serde_json::from_value(c.clone()).ok()).collect())
}

/// Start a Call… in `thread` with `agents` (`mem_N`).
pub(crate) fn start(shared: &Shared, thread: &str, agents: &[String]) {
    let plan = store(shared).start_plan(thread);
    match plan {
        Start::Open(_) => {
            store(shared).open();
            shared.changed();
        }
        Start::Join(id) => join(shared, &id),
        Start::Start => {
            let (thread, agents) = (thread.to_string(), agents.to_vec());
            on_writer(shared, move |s, c| {
                let req = json!({"channel": {"id": thread}, "agents": agents.iter().map(|a| json!({"id": a})).collect::<Vec<_>>()});
                let started = match ask(c, "StartCall", req) {
                    Ok(call) => call,
                    // one live call a thread: that one, as core has it now
                    Err(e) if matches!(*e, E::Status { status: 409, .. }) => {
                        let live = live_in(c, &thread).map_err(|e| line("Couldn't start the call", &e))?;
                        let Some(call) = live.into_iter().find(calls::is_live) else { return Err("Couldn't start the call: the channel's call has ended".into()) };
                        let id = call.id.clone();
                        store(s).take(call);
                        return join_now(s, c, &id);
                    }
                    Err(e) => return Err(line("Couldn't start the call", &e)),
                };
                let next = store(s).started(started);
                s.changed();
                if let Some(was) = next.leave {
                    left(s, c, &was);
                }
                match next.join {
                    Some(id) => join_started(s, c, &id),
                    None => Ok(()),
                }
            });
        }
    }
}

/// JoinCall, unless it's this device's call already: then it comes forward.
pub(crate) fn join(shared: &Shared, id: &str) {
    let mine = store(shared).mine().is_some_and(|m| m.id == id);
    if mine {
        store(shared).open();
        shared.changed();
        return;
    }
    // a pane of an earlier join here: a new join opens a new one (one key, one open, ever)
    shared.calls.panes.lock().unwrap().by_call.remove(id);
    let id = id.to_string();
    on_writer(shared, move |s, c| join_now(s, c, &id));
}

/// LeaveCall: gone from here at once, its pane closed.
pub(crate) fn leave(shared: &Shared) {
    let Some(id) = store(shared).leave() else { return };
    shared.changed();
    on_writer(shared, move |s, c| {
        left(s, c, &id);
        Ok(())
    });
}

/// Your mute or hand: here at once, then UpdateCallMember; put back if core says no.
pub(crate) fn update_me(shared: &Shared, muted: Option<bool>, hand: Option<bool>) {
    let Some((id, before)) = store(shared).update_me(muted, hand) else { return };
    shared.changed();
    on_writer(shared, move |s, c| {
        let me = store(s).me().to_string();
        let mut req = call_ref(&id);
        req["member"] = json!({"id": me});
        if let Some(on) = muted {
            req["muted"] = on.into();
        }
        if let Some(up) = hand {
            req["hand"] = up.into();
        }
        let answer = ask(c, "UpdateCallMember", req);
        let out = match answer {
            Ok(call) => {
                store(s).take(call);
                Ok(())
            }
            Err(e) => {
                store(s).put_back(before);
                Err(line("Couldn't change that in the call", &e))
            }
        };
        s.changed();
        out
    });
}

/// The call this device is in, or why not.
fn mine(shared: &Shared) -> Result<String, String> {
    store(shared).mine().map(|m| m.id.clone()).ok_or_else(|| calls::NOT_IN_CALL.into())
}

/// InviteCall: agents into this device's call; with `force`, a busy one's run stops and it's brought in then.
pub(crate) fn invite(shared: &Shared, agents: &[String], force: bool) -> Result<(), String> {
    let id = mine(shared)?;
    if agents.is_empty() {
        return Ok(());
    }
    let agents = agents.to_vec();
    on_writer(shared, move |s, c| {
        let mut req = call_ref(&id);
        req["agents"] = agents.iter().map(|a| json!({"id": a})).collect::<Vec<_>>().into();
        if force {
            req["force"] = true.into();
        }
        let call = ask(c, "InviteCall", req).map_err(|e| line(if force { "Couldn't bring it in" } else { "Couldn't invite them" }, &e))?;
        store(s).invited(call, &agents, force);
        s.changed();
        Ok(())
    });
    Ok(())
}

/// ShowCall: shown in this device's call under your face, and posted in its thread; "Shown in the call" once core has it.
pub(crate) fn show(shared: &Shared, blocks: Vec<pb::Block>, text: Option<&str>) -> Result<(), String> {
    let id = mine(shared)?;
    if blocks.is_empty() {
        return Err("There's nothing to show.".into());
    }
    let blocks = serde_json::to_value(&blocks).map_err(|e| e.to_string())?;
    let text = text.map(str::to_string);
    on_writer(shared, move |s, c| {
        let mut req = call_ref(&id);
        req["blocks"] = blocks;
        if let Some(t) = text {
            req["text"] = t.into();
        }
        let _: Value = crate::call_as(c, "ShowCall", req).map_err(|e| line("Couldn't show it in the call", &e))?;
        store(s).say("Shown in the call");
        s.changed();
        Ok(())
    });
    Ok(())
}

/// EndCall: for everyone in it.
pub(crate) fn end(shared: &Shared) -> Result<(), String> {
    let id = mine(shared)?;
    on_writer(shared, move |s, c| {
        let call = ask(c, "EndCall", call_ref(&id)).map_err(|e| line("Couldn't end the call", &e))?;
        store(s).take(call);
        s.changed();
        Ok(())
    });
    Ok(())
}

/// A thread opened: its live call as core has it (one no event told of, or one that ended meanwhile).
pub(crate) fn refresh_thread(shared: &Shared, thread: &str) {
    let thread = thread.to_string();
    on_writer(shared, move |s, c| {
        let calls = live_in(c, &thread).map_err(|e| line("Couldn't load the channel's call", &e))?;
        let join = store(s).took_thread(&thread, calls);
        s.changed();
        match join {
            Some(id) => join_started(s, c, &id),
            None => Ok(()),
        }
    });
}

/// A card's call from before this run (GetCall), once a run; one that fails is asked again next time.
pub(crate) fn load(shared: &Shared, id: &str) {
    if !store(shared).ask(id) {
        return;
    }
    let id = id.to_string();
    on_writer(shared, move |s, c| {
        match crate::call_as::<Value>(c, "GetCall", call_ref(&id)) {
            Ok(v) => match serde_json::from_value::<Call>(v["call"].clone()) {
                Ok(call) => {
                    store(s).take(call);
                }
                Err(_) => store(s).unask(&id),
            },
            Err(_) => store(s).unask(&id),
        }
        s.changed();
        Ok(())
    });
}

// ---- shares (call-video.md)

/// A share's kind as core's JSON says it.
fn kind_word(kind: pb::call_share::Kind) -> &'static str {
    match kind {
        pb::call_share::Kind::KIND_CAMERA => "KIND_CAMERA",
        pb::call_share::Kind::KIND_SCREEN => "KIND_SCREEN",
        _ => "KIND_PANE",
    }
}

/// StartCallShare: one of yours on in this device's call. A share's source (the camera, the screen: call_share.rs)
/// calls it once it has a title, off the main thread, then sends its frames while `store.sharing(id)` says it's on. A
/// camera or a screen of yours shared already stops first (one of each a person). Left meanwhile, it's stopped at once.
/// Its share, or why not, in Swift's words.
// the share's source (call_share.rs, the capture: dd-calls-media's part of piece 8) calls it
#[allow(dead_code)]
pub(crate) fn start_share(shared: &Shared, client: &Client, kind: pb::call_share::Kind, title: &str, pane: Option<&str>) -> Result<pb::CallShare, String> {
    let call = store(shared).mine().filter(|m| calls::phase(m) == calls::Phase::Live).map(|m| m.id.clone()).ok_or(calls::NOT_IN_CALL)?;
    let same = store(shared).same_kind(kind).map(|s| s.id.clone());
    if let Some(same) = same {
        stop_share(shared, &same);
    }
    let mut req = call_ref(&call);
    req["kind"] = kind_word(kind).into();
    req["title"] = calls::share_title(title, kind).into();
    if let Some(p) = pane {
        req["pane"] = json!({"id": p});
    }
    let v: Value = crate::call_as(client, "StartCallShare", req).map_err(|e| match e {
        E::Status { status: 404 | 405, .. } => calls::SHARE_NOT_HERE.to_string(),
        e => line("Couldn't share it in the call", &e),
    })?;
    let share: pb::CallShare = serde_json::from_value(v["share"].clone()).map_err(|e| e.to_string())?;
    let kept = store(shared).shared(share.clone(), &call);
    if let Ok(c) = serde_json::from_value::<Call>(v["call"].clone()) {
        store(shared).take(c);
    }
    shared.changed();
    if !kept {
        let id = share.id.clone();
        on_writer(shared, move |_, c| {
            let mut req = call_ref(&call);
            req["share"] = json!({"id": id});
            let _: Value = crate::call_as(c, "StopCallShare", req).map_err(|e| line("Couldn't stop sharing", &e))?;
            Ok(())
        });
        return Err(calls::NOT_IN_CALL.into());
    }
    Ok(share)
}

/// The feed of this device's call, if its pane is open.
fn my_feed(shared: &Shared, call: &str) -> Option<Arc<dyn CallFeed>> {
    match shared.calls.panes.lock().unwrap().by_call.get(call) {
        Some(Slot::Open { feed, .. }) => Some(feed.clone()),
        _ => None,
    }
}

/// Stop Sharing one of yours: its source stops here at once (it sends while the store has it), then StopCallShare.
/// Core refusing leaves it stopped here: its node ends it after 15 s without a frame.
pub(crate) fn stop_share(shared: &Shared, share: &str) {
    let Some(call) = store(shared).mine().map(|m| m.id.clone()) else { return };
    let Some(gone) = store(shared).unshare(share) else { return };
    if let Some(f) = my_feed(shared, &call) {
        f.end_share(u16::try_from(gone.no).unwrap_or(0));
    }
    shared.changed();
    on_writer(shared, move |s, c| {
        let mut req = call_ref(&call);
        req["share"] = json!({"id": gone.id});
        let v: Value = crate::call_as(c, "StopCallShare", req).map_err(|e| line("Couldn't stop sharing", &e))?;
        if let Ok(call) = serde_json::from_value::<Call>(v["call"].clone()) {
            store(s).take(call);
            s.changed();
        }
        Ok(())
    });
}

/// Stop Sharing: every one of yours, at once.
pub(crate) fn stop_sharing(shared: &Shared) {
    let all: Vec<String> = store(shared).my_shares().iter().map(|s| s.id.clone()).collect();
    for id in all {
        stop_share(shared, &id);
    }
}

// ---- the pane

/// The signed open's payload (TerminalSigning.callOpenPayload): `call` in place of `extension` and `open`.
pub(crate) fn open_payload(call: &str, machine: &str, ws: &str, sealed: &str, open_id: &str, ts: i64, nonce: &str) -> String {
    let fields = [
        ("op", Value::from("pane.open")),
        ("call", call.into()),
        ("target", json!({"call": call})),
        ("sealed_key_sha256", open::sealed_key_sha256(sealed).into()),
        ("open_id", open_id.into()),
    ];
    next_device::payload(ws, Some(machine), &fields, ts, nonce)
}

/// This device's call's feed, once its node has opened its pane; the pane asked for the first time it's wanted.
pub(crate) fn feed(shared: &Shared, call: &str) -> Option<Arc<dyn CallFeed>> {
    if !store(shared).may_open(call) {
        return None;
    }
    let the_call = store(shared).call(call).cloned()?;
    let s = shared.calls.this.lock().unwrap().upgrade()?;
    let c = shared.calls.client.lock().unwrap().clone()?;
    let mut p = shared.calls.panes.lock().unwrap();
    if let Some(slot) = p.by_call.get(call) {
        return match slot {
            Slot::Open { feed, .. } => Some(feed.clone()),
            _ => None,
        };
    }
    p.by_call.insert(call.to_string(), Slot::Asking);
    drop(p);
    let spawned = std::thread::Builder::new().name("live-call-open".into()).spawn(move || {
        if let Err(why) = open_pane(&s, &c, &the_call) {
            let why = format!("Couldn't open the call: {}", writes::words(&why));
            let feed: Arc<dyn CallFeed> = Arc::new(NoSound::new(&why));
            s.calls.panes.lock().unwrap().by_call.insert(the_call.id.clone(), Slot::Open { pane: String::new(), feed });
            s.changed();
        }
    });
    if spawned.is_err() {
        shared.calls.panes.lock().unwrap().by_call.remove(call);
    }
    None
}

/// CreatePane for `call`, signed and sealed (video.rs's `open`, with `call` for its extension).
fn open_pane(shared: &Arc<Shared>, client: &Client, call: &Call) -> Result<(), String> {
    let device = shared.key.lock().unwrap().clone().ok_or(next_board::APPROVE)?;
    let trust = shared.trust();
    let me: Value = futures::executor::block_on(client.call("GetMe", &json!({}))).map_err(|e| e.to_string())?;
    let ws = me["me"]["workspaces"][0]["id"].as_str().filter(|w| !w.is_empty()).ok_or("You're in no workspace here.")?.to_string();
    let machines = open::list_machines(client, &ws)?;
    let machine = call.machine.as_option().map(|m| if m.id.is_empty() { m.name.clone() } else { m.id.clone() }).unwrap_or_default();
    let (m, machine_key) = open::sealing_key(&machines, &machine, &trust, &mut |n, f| crate::ask(shared, n, f))?;
    let mut key = Zeroizing::new([0u8; 32]);
    OsRng.fill_bytes(key.as_mut());
    let sealed = open::seal_terminal_key(&key, &machine_key, &m.name, "call")?;
    let open_id = open::open_id();
    let payload = open_payload(&call.id, &m.name, &ws, &sealed, &open_id, next_device::now(), &next_device::nonce());
    let signed = device.sign(&payload).map_err(|e| e.to_string())?;
    let mut req = json!({"workspace": {"id": ws}, "call": {"id": call.id}, "machine": {"id": m.id}, "target": {"call": call.id},
                         "sealedKey": sealed, "openId": open_id, "signed": signed.json()});
    let thread = calls::thread_of(call);
    if !thread.is_empty() {
        req["context"] = json!({"channel": {"id": thread}});
    }
    let made: Value = futures::executor::block_on(client.call("CreatePane", &req)).map_err(|e| e.to_string())?;
    let pane = made["pane"]["id"].as_str().filter(|i| !i.is_empty()).ok_or("Core's answer had no pane.")?.to_string();
    let mut p = shared.calls.panes.lock().unwrap();
    // left or ended meanwhile: nothing more to do with it
    if !matches!(p.by_call.get(&call.id), Some(Slot::Asking)) {
        drop(p);
        let _ = shared.up.send(&json!({"paneCtl": {"pane": {"id": pane}, "close": {"reason": "closed"}}}));
        return Ok(());
    }
    let early = p.early.remove(&pane);
    p.by_call.insert(call.id.clone(), Slot::Opening { pane: pane.clone(), key, machine: m.name.clone() });
    drop(p);
    if let Some(opened) = early {
        made_open(shared, &pane, &opened);
    }
    shared.changed();
    Ok(())
}

/// The sound one way, as `opened` gives it.
fn sound_of(v: &Value) -> Option<Sound> {
    Some(Sound {
        codec: v.get("codec")?.as_str()?.to_string(),
        rate: u32::try_from(v.get("rate")?.as_u64()?).ok()?,
        channels: u8::try_from(v.get("channels")?.as_u64()?).ok()?,
    })
}

/// Where the node listens, as `opened` or `paneCtl direct` gives it (TerminalDirect.swift's DirectInfo): at most 8
/// addresses of at most 64 characters, none without a port.
pub(crate) fn direct_of(v: &Value) -> Direct {
    let port = v.get("port").and_then(Value::as_u64).and_then(|p| u16::try_from(p).ok()).filter(|p| *p > 0);
    let addrs = if port.is_some() {
        v.get("addrs").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).filter(|a| !a.is_empty() && a.len() <= 64).take(8).map(String::from).collect()
    } else {
        vec![]
    };
    let word = |k: &str| v.get(k).and_then(Value::as_str).filter(|s| !s.is_empty()).map(String::from);
    Direct { port, addrs, iroh: word("iroh"), relay: word("relay") }
}

/// The node's `opened` for this device's call's pane: its feed made, or why the sound can't be.
fn made_open(shared: &Shared, pane: &str, opened: &Value) {
    let me = shared.state.lock().unwrap().me.clone();
    let mut p = shared.calls.panes.lock().unwrap();
    let Some((call, slot)) = p.by_call.iter_mut().find(|(_, s)| s.pane() == Some(pane)) else { return };
    let call = call.clone();
    let Slot::Opening { key, machine, .. } = &mut *slot else { return };
    let (down, up) = (opened.pointer("/call/down").and_then(sound_of), opened.pointer("/call/up").and_then(sound_of));
    let (Some(down), Some(up)) = (down, up) else {
        *slot = Slot::Open { pane: pane.to_string(), feed: Arc::new(NoSound::new("This call's sound isn't one this app can play.")) };
        drop(p);
        shared.changed();
        return;
    };
    let direct = opened.get("direct").map(direct_of).unwrap_or_default();
    let made = CallPane { pane: pane.to_string(), call: call.clone(), machine: machine.clone(), me, key: **key, down, up, direct };
    let feed = make_feed(made);
    *slot = Slot::Open { pane: pane.to_string(), feed };
    drop(p);
    shared.changed();
}

/// A `paneCtl` from the stream for a call pane opened here: `opened` makes its feed (kept till CreatePane has answered,
/// for one that came first), `direct` says where its node listens now, `closed` stops it. Whether it was one.
pub(crate) fn ctl(shared: &Shared, pane: &str, f: &Value) -> bool {
    let p = shared.calls.panes.lock().unwrap();
    let slot = p.by_call.values().find(|s| s.pane() == Some(pane));
    let known = slot.is_some();
    let open = match slot {
        Some(Slot::Open { feed, .. }) => Some(feed.clone()),
        _ => None,
    };
    let asking = p.by_call.values().any(|s| matches!(s, Slot::Asking));
    drop(p);
    if let Some(o) = f.get("opened").filter(|o| o.get("call").is_some()) {
        if known {
            made_open(shared, pane, o);
        } else if asking {
            let mut p = shared.calls.panes.lock().unwrap();
            if p.early.len() >= 16 {
                p.early.clear();
            }
            p.early.insert(pane.to_string(), o.clone());
        }
        return known || asking;
    }
    if let Some(d) = f.get("direct").map(|d| &d["direct"]).filter(|d| d.is_object()) {
        if let Some(feed) = &open {
            feed.direct(direct_of(d));
        }
    } else if let Some(c) = f.get("closed") {
        shared.calls.panes.lock().unwrap().early.remove(pane);
        if let Some(feed) = &open {
            feed.closed(&next_board::pane_closed(c["reason"].as_str()));
        }
    }
    known
}

/// This device's pane for `call`, closed: its feed stops, and the node is told (`paneCtl close`), as Swift's
/// PaneSession.close.
fn close_pane(shared: &Shared, call: &str) {
    let slot = shared.calls.panes.lock().unwrap().by_call.remove(call);
    if let Some(Slot::Open { feed, .. }) = &slot {
        feed.close();
    }
    if let Some(pane) = slot.as_ref().and_then(Slot::pane) {
        let _ = shared.up.send(&json!({"paneCtl": {"pane": {"id": pane}, "close": {"reason": "closed"}}}));
    }
}

/// The feed of a pane its node has opened: the direct path and the sound (call_feed.rs, dd-calls-media's, takes this
/// place). Until then, one that says this build has no call sound.
fn make_feed(pane: CallPane) -> Arc<dyn CallFeed> {
    crate::call_feed::feed(pane)
}

/// A call pane with no sound: it says why, and keeps your mute and hand.
struct NoSound(Mutex<(FeedNow, u64)>);

/// what a call's pane says where there's no sound card to play it on (a build for another system than a Mac)
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub(crate) const NO_SOUND: &str = "This build of Next has no call sound yet.";

impl NoSound {
    fn new(why: &str) -> NoSound {
        let now = FeedNow { path: PathState::NoPath { problem: None }, sound_problem: Some(why.into()), ..Default::default() };
        NoSound(Mutex::new((now, 1)))
    }
}

impl CallFeed for NoSound {
    fn now(&self) -> FeedNow {
        self.0.lock().unwrap().0.clone()
    }
    fn version(&self) -> u64 {
        self.0.lock().unwrap().1
    }
    fn set_muted(&self, on: bool) {
        let mut s = self.0.lock().unwrap();
        s.0.muted = on;
        s.1 += 1;
    }
    fn set_hand(&self, up: bool) {
        let mut s = self.0.lock().unwrap();
        s.0.hand = up;
        s.1 += 1;
    }
    fn close(&self) {
        let mut s = self.0.lock().unwrap();
        if s.0.closed.is_none() {
            s.0.closed = Some("closed".into());
        }
        s.1 += 1;
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::time::{Duration, Instant};

    use super::*;
    use crate::LiveBoard;
    use next_board::Board;

    fn until(what: &str, mut ok: impl FnMut() -> bool) {
        let end = Instant::now() + Duration::from_secs(10);
        while !ok() {
            assert!(Instant::now() < end, "waited 10 s for {what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn call_json(id: &str, thread: &str, state: &str, members: &[&str]) -> Value {
        json!({"id": id, "channel": {"id": thread}, "machine": {"id": "machine_1", "name": "mac-m4"}, "state": state,
               "startedAt": "2026-11-12T10:00:00Z",
               "members": members.iter().map(|m| json!({"member": {"id": m}})).collect::<Vec<_>>()})
    }

    /// A core with calls: StartCall answers `start` (its status and call), JoinCall answers you in, the rest as asked.
    fn board(start: (u16, Value), refuse: Arc<AtomicU32>) -> (LiveBoard, next_device::stand_in::Seen) {
        let (url, seen) = next_device::stand_in::core(move |method, route, body| {
            let path = route.split('?').next().unwrap_or(route);
            let no = refuse.load(Ordering::SeqCst);
            match (method, path) {
                ("GET", "/v1/me") => (200, json!({"me": {"id": "mem_1", "handle": "james", "workspaces": [{"id": "ws_1"}]}})),
                ("GET", "/v1/workspaces/ws_1/calls") => (200, json!({"calls": [call_json("call_7", "ch_9", "STATE_LIVE", &["mem_5"])]})),
                (_, r) if r.ends_with("calls:start") => {
                    let (status, call) = start.clone();
                    if status == 409 {
                        return (409, json!({"error": {"code": "already_exists", "message": "the thread has a live call"}}));
                    }
                    (status, json!({"call": call}))
                }
                (_, r) if r.ends_with(":join") => {
                    if no & 1 != 0 {
                        return (404, json!({"error": {"code": "not_found", "message": "the call isn't live"}}));
                    }
                    let id = r.trim_end_matches(":join").rsplit('/').next().unwrap_or_default().to_string();
                    (200, json!({"call": call_json(&id, "ch_9", "STATE_LIVE", &["mem_5", "mem_1"])}))
                }
                (_, r) if r.ends_with(":leave") => {
                    let id = r.trim_end_matches(":leave").rsplit('/').next().unwrap_or_default().to_string();
                    (200, json!({"call": call_json(&id, "ch_9", "STATE_LIVE", &["mem_5"])}))
                }
                (_, r) if r.contains("/members/") => {
                    if no & 2 != 0 {
                        return (409, json!({"error": {"code": "failed_precondition", "message": "the call has ended"}}));
                    }
                    let mut c = call_json("call_1", "ch_9", "STATE_LIVE", &["mem_1"]);
                    c["members"][0]["muted"] = body["muted"].clone();
                    (200, json!({"call": c}))
                }
                _ => (200, json!({})),
            }
        });
        let b = LiveBoard::open(&url, "tok");
        until("the first load", || b.loaded());
        (b, seen)
    }

    fn asked(seen: &next_device::stand_in::Seen) -> Vec<String> {
        seen.lock().unwrap().iter().filter(|(_, r, _)| r.contains("/calls")).map(|(m, r, _)| format!("{m} {}", r.split('?').next().unwrap_or(r))).collect()
    }

    #[test]
    fn a_calls_open_is_signed_for_the_call_as_swift_signs_it() {
        use base64::Engine;
        let sealed = base64::engine::general_purpose::STANDARD.encode([1u8; 92]);
        let payload = open_payload("call_4", "mac-m4", "ws_1", &sealed, "AAECAwQFBgcICQoLDA0ODxAR", 1_791_800_000, "000102030405060708090a0b0c0d0e0f");
        assert_eq!(
            payload,
            r#"{"call":"call_4","machine":"mac-m4","nonce":"000102030405060708090a0b0c0d0e0f","op":"pane.open","open_id":"AAECAwQFBgcICQoLDA0ODxAR","sealed_key_sha256":"8681f4a931cc91f7bd66ac8ae2ae8b228782c22a0740bf45890e681f8bb0cef2","target":{"call":"call_4"},"ts":1791800000,"ws":"ws_1"}"#,
            "CallPaneTests.testACallsOpenIsSignedForTheCall's"
        );
    }

    #[test]
    fn where_the_node_listens_is_read_as_swift_reads_it() {
        let d = direct_of(&json!({"port": 7744, "addrs": ["192.168.1.20", "", "x".repeat(65), "::1"], "iroh": "abc", "relay": ""}));
        assert_eq!(d, Direct { port: Some(7744), addrs: vec!["192.168.1.20".into(), "::1".into()], iroh: Some("abc".into()), relay: None });
        assert!(direct_of(&json!({"addrs": ["192.168.1.20"], "iroh": "abc"})).addrs.is_empty(), "no port: no addresses");
        assert_eq!(sound_of(&json!({"codec": "opus", "rate": 48000, "channels": 1})).map(|s| s.playable()), Some(true));
        assert_eq!(sound_of(&json!({"codec": "opus", "rate": 48000})), None);
    }

    #[test]
    fn starting_a_call_live_at_once_joins_it_and_brings_it_forward() {
        let (mut b, seen) = board((200, call_json("call_1", "ch_9", "STATE_LIVE", &[])), Arc::default());
        b.start_call("ch_9", &["mem_5".into()]).unwrap();
        until("the join", || b.calls().is_some_and(|s| s.my_member().is_some()));
        assert_eq!(asked(&seen), ["POST /v1/workspaces/ws_1/calls:start", "POST /v1/workspaces/ws_1/calls/call_1:join"]);
        let start = seen.lock().unwrap().iter().find(|(_, r, _)| r.ends_with("calls:start")).map(|(_, _, b)| b.clone()).unwrap();
        assert_eq!(start["agents"], json!([{"id": "mem_5"}]));
        assert_eq!(b.take_call_open().as_deref(), Some("call_1"));
        assert!(b.call_feed("call_1").is_none(), "its pane is asked for, not open yet");
    }

    #[test]
    fn a_start_that_waits_for_its_node_joins_when_the_event_says_live() {
        let (mut b, seen) = board((200, call_json("call_1", "ch_9", "STATE_STARTING", &[])), Arc::default());
        b.start_call("ch_9", &[]).unwrap();
        until("the start", || b.calls().is_some_and(|s| s.mine().is_some()));
        assert_eq!(asked(&seen), ["POST /v1/workspaces/ws_1/calls:start"], "starting: no join yet");
        let live: pb::Call = serde_json::from_value(call_json("call_1", "ch_9", "STATE_LIVE", &[])).unwrap();
        heard(&b.shared, Some(live));
        until("the join", || asked(&seen).len() == 2);
        assert!(asked(&seen)[1].ends_with("call_1:join"));
    }

    #[test]
    fn a_thread_with_a_live_call_already_joins_that_one() {
        let (mut b, seen) = board((409, Value::Null), Arc::default());
        b.start_call("ch_9", &[]).unwrap();
        until("the join", || b.calls().is_some_and(|s| s.mine().is_some_and(|m| m.id == "call_7")));
        assert_eq!(asked(&seen), ["POST /v1/workspaces/ws_1/calls:start", "GET /v1/workspaces/ws_1/calls", "POST /v1/workspaces/ws_1/calls/call_7:join"]);
        assert!(b.take_refused().is_empty());
    }

    #[test]
    fn a_turned_down_join_says_why_and_a_mute_core_refuses_goes_back() {
        let refuse = Arc::new(AtomicU32::new(1));
        let (mut b, _seen) = board((200, call_json("call_1", "ch_9", "STATE_LIVE", &[])), refuse.clone());
        b.start_call("ch_9", &[]).unwrap();
        let mut lines = vec![];
        until("the refusal", || {
            lines.extend(b.take_refused());
            !lines.is_empty()
        });
        assert_eq!(lines, ["Couldn't join the call: the call isn't live"]);
        assert!(b.calls().unwrap().mine().is_none(), "it isn't this device's after all");
        refuse.store(2, Ordering::SeqCst);
        b.join_call("call_7").unwrap();
        until("in", || b.calls().is_some_and(|s| s.my_member().is_some()));
        b.set_call_muted(true);
        assert!(b.calls().unwrap().my_member().unwrap().muted, "at once");
        until("put back", || !b.calls().unwrap().my_member().unwrap().muted);
        let mut lines = vec![];
        until("the line", || {
            lines.extend(b.take_refused());
            !lines.is_empty()
        });
        assert_eq!(lines, ["Couldn't change that in the call: the call has ended"]);
        b.leave_call();
        assert!(b.calls().unwrap().mine().is_none(), "gone at once");
    }
}
