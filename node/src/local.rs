//! The node's local API (MB-730; docs/dev/node-local.md): what an app on this machine asks of its node without
//! core in the path. A WebSocket at `/local` on the direct listener, which is up whenever the node is (on the
//! loopback only unless a pane needs every interface), and which only a connection from this machine reaches
//! ([`crate::direct::accept_ws`]).
//!
//! - **Attach, no clock and no core:** the node says `hello` with a 16-byte challenge; the app answers
//!   `{"t": "local_attach", "device", "challenge", "signature"}`: its device key's signature (the apps' usual
//!   `pointman-sig-v1\n` + payload, ECDSA P-256, raw r‖s) over [`attach_payload`], which names this machine, its
//!   workspace and both challenges, so no signed request made for anything else attaches, and no attach is
//!   replayed (the node's challenge is fresh). The device is trusted here when it's pinned (node-allow.toml, no
//!   core), or has joined (joined.rs: a chain core gave, checked here, kept for a minute, and for an hour while
//!   core can't be asked).
//! - **The connection is the session:** no signature per call. It ends at [`MAX_SESSION`], on close, after 15 s
//!   of silence (the app pings every 5 s), when the device is no longer trusted here, or when this node's own
//!   identity changes (its machine key's file: a re-approved key). The node says `local_closed {why}` first.
//! - **Requests** `{"t": "req", "id", "op"}` are answered `{"t": "res", "id", "ok": true, …}` or
//!   `{"t": "res", "id", "ok": false, "error": {"code", "message"}}`:
//!   `node.state` (this node, as it is now), `node.watch` (then a `{"t": "event", "op": "node.state", "state"}`
//!   whenever it changes) and `node.unwatch`.
//!
//! Read-only: nothing here changes anything, so nothing is journalled yet.

use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use serde_json::{json, Value};
use tokio::sync::watch;
use tracing::{debug, info};

use crate::direct::{self, Conn, Heard, Wire};
use crate::joined::Joined;
use crate::signed;
use crate::stream::Stream;
use crate::wakes::Allow;

/// What a payload signed to attach starts with.
pub const ATTACH_DOMAIN: &str = "pointman-local-attach-v1";
/// A session lasts at most this long; the app attaches again.
pub const MAX_SESSION: Duration = Duration::from_secs(8 * 60 * 60);
/// How often a session checks it may go on.
pub const RECHECK: Duration = Duration::from_secs(15);
/// A session that hears nothing, not a request or a ping, for this long is dropped.
pub const SILENT: Duration = Duration::from_secs(15);
/// How often a watcher looks for a change.
pub const WATCH_EVERY: Duration = Duration::from_secs(2);
/// Sessions at once.
pub const MOST: usize = 8;
/// This many failed attaches within [`FAIL_WINDOW`], and a connection is closed without a word until it passes.
pub const FAILS: usize = 10;
pub const FAIL_WINDOW: Duration = Duration::from_secs(60);

/// This node's state, as the app shows This Mac: the closure the node builds in main.rs (its sessions, extensions
/// and health), which [`Local`] adds the core link, machine and version to.
pub type StateFn = Arc<dyn Fn() -> Pin<Box<dyn Future<Output = Value> + Send>> + Send + Sync>;

/// A value that changes when this node's own identity does (its machine key file's size and time).
pub type IdentityFn = Arc<dyn Fn() -> String + Send + Sync>;

pub struct Local {
    pub machine: String,
    pub allow_file: PathBuf,
    pub joined: Arc<Joined>,
    pub stream: Arc<Stream>,
    pub state: StateFn,
    pub identity: IdentityFn,
    /// How often a session checks it may go on ([`RECHECK`]; tests shorten it).
    pub recheck: Duration,
    live: AtomicUsize,
    /// When attaches failed lately: [`FAILS`] in [`FAIL_WINDOW`] and the next is turned away unanswered.
    failed: std::sync::Mutex<std::collections::VecDeque<Instant>>,
}

/// What the app signs to attach.
pub fn attach_payload(machine: &str, workspace: &str, node_challenge: &str, app_challenge: &str) -> String {
    format!("{ATTACH_DOMAIN}\n{machine}\n{workspace}\n{node_challenge}\n{app_challenge}")
}

fn error(id: &Value, code: &str, message: &str) -> String {
    json!({"t": "res", "id": id, "ok": false, "error": {"code": code, "message": message}}).to_string()
}

impl Local {
    pub fn new(
        machine: String,
        allow_file: PathBuf,
        joined: Arc<Joined>,
        stream: Arc<Stream>,
        state: StateFn,
        identity: IdentityFn,
    ) -> Arc<Self> {
        Arc::new(Local {
            machine,
            allow_file,
            joined,
            stream,
            state,
            identity,
            recheck: RECHECK,
            live: AtomicUsize::new(0),
            failed: Default::default(),
        })
    }

    fn too_many_fails(&self) -> bool {
        let mut f = self.failed.lock().unwrap();
        while f.front().is_some_and(|t| t.elapsed() > FAIL_WINDOW) {
            f.pop_front();
        }
        f.len() >= FAILS
    }

    /// This node as it is: the closure's parts, and the link to core, machine and version.
    pub async fn node_state(&self) -> Value {
        let mut state = (self.state)().await;
        if let Value::Object(m) = &mut state {
            m.insert("machine".into(), json!(self.machine));
            m.insert("version".into(), json!(env!("CARGO_PKG_VERSION")));
            m.insert("core".into(), json!({"up": self.stream.is_up()}));
        }
        state
    }

    /// Whether the device is trusted here now: pinned, or joined (see [`Joined::trusts`]).
    async fn trusted(&self, fp: &str) -> Result<signed::Device, &'static str> {
        let allow = Allow::load(&self.allow_file).map_err(|_| "this node's allow file can't be read")?;
        let devices = self.joined.devices(&json!({"device": fp}), &allow).await;
        let fp = signed::normalize(fp);
        devices.into_iter().find(|d| signed::normalize(&d.fingerprint) == fp).ok_or("untrusted")
    }

    /// One connection: attach, then requests until it ends.
    pub async fn serve(self: Arc<Self>, mut wire: Wire, peer: String, _conn: Conn) {
        let Some(_slot) = Slot::take(&self.live) else {
            let _ = wire.tx.send(json!({"t": "local_refused", "why": "busy"}).to_string().into());
            debug!("local API: {peer} turned away, {MOST} sessions open");
            return;
        };
        if self.too_many_fails() {
            return debug!("local API: {peer} turned away unanswered, {FAILS} failed attaches lately");
        }
        let Some((device, identity)) = self.attach(&mut wire, &peer).await else {
            self.failed.lock().unwrap().push_back(Instant::now());
            tokio::time::sleep(Duration::from_millis(100)).await; // the writer takes its refusal before the wire drops
            return;
        };
        info!("local API: {} ({}) attached from {peer}", device.name, device.fingerprint);
        let started = Instant::now();
        let mut heard = Instant::now();
        let mut recheck = tokio::time::interval(self.recheck);
        recheck.tick().await;
        let mut watching = false;
        let mut watch_tick = tokio::time::interval(WATCH_EVERY);
        let mut up: watch::Receiver<bool> = self.stream.watch_up();
        let mut last: Option<String> = None;
        let why = loop {
            tokio::select! {
                h = wire.rx.recv() => {
                    heard = Instant::now();
                    let text = match h {
                        None => break "closed",
                        Some(Heard::Alive) => continue,
                        Some(Heard::Binary(_)) => break "binary",
                        Some(Heard::Text(t)) => t,
                    };
                    let Ok(req) = serde_json::from_str::<Value>(&text) else { break "not json" };
                    let id = req.get("id").cloned().unwrap_or(Value::Null);
                    if req["t"] != "req" {
                        let _ = wire.tx.send(error(&id, "invalid", "not a request").into());
                        continue;
                    }
                    let out = match req["op"].as_str().unwrap_or_default() {
                        "node.state" => {
                            let state = self.node_state().await;
                            json!({"t": "res", "id": id, "ok": true, "state": state}).to_string()
                        }
                        "node.watch" => {
                            watching = true;
                            let state = self.node_state().await;
                            last = Some(comparable(&state));
                            json!({"t": "res", "id": id, "ok": true, "state": state}).to_string()
                        }
                        "node.unwatch" => {
                            watching = false;
                            json!({"t": "res", "id": id, "ok": true}).to_string()
                        }
                        other => error(&id, "unknown_op", &format!("this node has no {other:?}")),
                    };
                    let _ = wire.tx.send(out.into());
                }
                _ = watch_tick.tick(), if watching => {
                    self.push_if_changed(&wire.tx, &mut last).await;
                }
                _ = up.changed(), if watching => {
                    self.push_if_changed(&wire.tx, &mut last).await;
                }
                _ = recheck.tick() => {
                    if started.elapsed() > MAX_SESSION {
                        break "session over (8 h)";
                    }
                    if wire.pings && heard.elapsed() > SILENT {
                        break "silent";
                    }
                    if (self.identity)() != identity {
                        break "this node's identity changed";
                    }
                    if self.trusted(&device.fingerprint).await.is_err() {
                        break "this device is no longer trusted here";
                    }
                }
            }
        };
        debug!("local API: {} ended: {why}", device.fingerprint);
        if !matches!(why, "closed" | "silent") {
            let _ = wire.tx.send(json!({"t": "local_closed", "why": why}).to_string().into());
            tokio::time::sleep(Duration::from_millis(50)).await; // the writer takes it before the wire drops
        }
    }

    async fn push_if_changed(&self, tx: &tokio::sync::mpsc::UnboundedSender<Arc<str>>, last: &mut Option<String>) {
        let state = self.node_state().await;
        let now = comparable(&state);
        if last.as_deref() != Some(now.as_str()) {
            *last = Some(now);
            let _ = tx.send(json!({"t": "event", "op": "node.state", "state": state}).to_string().into());
        }
    }

    /// The hello, the app's answer, and whether it proves a trusted device. The device and this node's identity
    /// as it was; none when it didn't (the app is told why in a word, never which devices are trusted).
    async fn attach(&self, wire: &mut Wire, peer: &str) -> Option<(signed::Device, String)> {
        let ours = direct::challenge();
        let ours64 = B64.encode(ours);
        let hello = json!({"t": "hello", "v": 1, "machine": self.machine, "challenge": ours64});
        wire.tx.send(hello.to_string().into()).ok()?;
        let refuse = |wire: &Wire, why: &str| {
            let _ = wire.tx.send(json!({"t": "local_refused", "why": why}).to_string().into());
        };
        let text = loop {
            let heard = tokio::time::timeout(direct::ATTACH_WITHIN, wire.rx.recv()).await;
            match heard {
                Ok(Some(Heard::Text(t))) if t.trim().is_empty() => continue,
                Ok(Some(Heard::Text(t))) => break t,
                Ok(Some(Heard::Alive)) => continue,
                _ => {
                    debug!("local API: {peer} closed without attaching");
                    return None;
                }
            }
        };
        let v: Value = serde_json::from_str(&text).ok()?;
        if v["t"] != "local_attach" {
            refuse(wire, "expected local_attach");
            return None;
        }
        let field = |k: &str| v[k].as_str().map(str::trim).filter(|s| !s.is_empty());
        let (Some(fp), Some(theirs), Some(sig)) = (field("device"), field("challenge"), field("signature")) else {
            refuse(wire, "invalid");
            return None;
        };
        if B64.decode(theirs).map(|c| c.len()) != Ok(16) {
            refuse(wire, "invalid");
            return None;
        }
        let device = match self.trusted(fp).await {
            Ok(d) => d,
            Err(why) => {
                debug!("local API: {peer} wasn't let in: {why}");
                refuse(wire, "untrusted");
                return None;
            }
        };
        let workspace = Allow::load(&self.allow_file).ok().and_then(|a| a.workspace).unwrap_or_default();
        let payload = attach_payload(&self.machine, &workspace, &ours64, theirs);
        if !signed::signature_checks(&device.key, &payload, sig) {
            debug!("local API: {peer}'s signature for {fp} doesn't verify");
            refuse(wire, "bad_signature");
            return None;
        }
        let reply = json!({"t": "local_attached", "machine": self.machine, "version": env!("CARGO_PKG_VERSION"),
                           "device": device.name});
        wire.tx.send(reply.to_string().into()).ok()?;
        Some((device, (self.identity)()))
    }
}

/// A state without what changes every time it's asked (its time), to tell whether anything else did.
fn comparable(state: &Value) -> String {
    let mut s = state.clone();
    if let Value::Object(m) = &mut s {
        m.remove("at");
    }
    s.to_string()
}

/// One session, counted while it lasts.
struct Slot<'a>(&'a AtomicUsize);

impl<'a> Slot<'a> {
    fn take(live: &'a AtomicUsize) -> Option<Slot<'a>> {
        live.fetch_update(Ordering::SeqCst, Ordering::SeqCst, |n| (n < MOST).then_some(n + 1)).ok().map(|_| Slot(live))
    }
}

impl Drop for Slot<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::signed::tests::device;
    use futures_util::{SinkExt, StreamExt};
    use p256::ecdsa::signature::Signer;
    use p256::ecdsa::{Signature, SigningKey};
    use std::sync::atomic::AtomicU64;
    use tokio::net::TcpListener;
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;
    use tokio_tungstenite::tungstenite::Message;

    type Client = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

    struct Rig {
        local: Arc<Local>,
        addr: std::net::SocketAddr,
        allow: PathBuf,
        ticks: Arc<AtomicU64>,
        ident: Arc<AtomicU64>,
    }

    fn allow_file(tag: &str, devices: &[signed::Device]) -> PathBuf {
        let d = std::env::temp_dir().join(format!("pointman-node-local-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let f = d.join("node-allow.toml");
        write_allow(&f, devices);
        f
    }

    fn write_allow(f: &std::path::Path, devices: &[signed::Device]) {
        let mut t = String::from("workspace = \"ws_1\"\n");
        for d in devices {
            t += &format!(
                "[[devices]]\nname = {:?}\nkey = {:?}\nfingerprint = {:?}\nhandle = \"james\"\nadded = 0\n",
                d.name, d.key, d.fingerprint
            );
        }
        std::fs::write(f, t).unwrap();
    }

    /// A local API on a real loopback socket, as the node's listener serves it.
    async fn rig(tag: &str, devices: &[signed::Device], recheck: Duration) -> Rig {
        let allow = allow_file(tag, devices);
        let (ticks, ident) = (Arc::new(AtomicU64::new(0)), Arc::new(AtomicU64::new(0)));
        let t = ticks.clone();
        let state: StateFn = Arc::new(move || {
            let n = t.load(Ordering::SeqCst);
            Box::pin(async move { json!({"sessions": [], "extensions": [], "tick": n, "at": 1}) })
        });
        let i = ident.clone();
        let identity: IdentityFn = Arc::new(move || format!("key-{}", i.load(Ordering::SeqCst)));
        let stream = Stream::new(crate::proto::Offer::default());
        let mut local = Local::new("studio".into(), allow.clone(), Joined::none(), stream, state, identity);
        Arc::get_mut(&mut local).unwrap().recheck = recheck;
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (serving, live) = (local.clone(), Arc::new(AtomicUsize::new(0)));
        tokio::spawn(async move {
            loop {
                let Ok((tcp, peer)) = listener.accept().await else { return };
                let (serving, conn) = (serving.clone(), Conn::take(&live).unwrap());
                tokio::spawn(async move {
                    if let Some((ws, direct::Route::Local)) = direct::accept_ws(tcp).await {
                        serving.serve(direct::ws_wire(ws), peer.to_string(), conn).await;
                    }
                });
            }
        });
        Rig { local, addr, allow, ticks, ident }
    }

    async fn connect(addr: std::net::SocketAddr) -> Client {
        tokio_tungstenite::connect_async(format!("ws://{addr}/local")).await.unwrap().0
    }

    async fn say(c: &mut Client, v: Value) {
        c.send(Message::text(v.to_string())).await.unwrap();
    }

    /// The next JSON line, None when the node closed the connection or said nothing in `wait`.
    async fn hear(c: &mut Client, wait: Duration) -> Option<Value> {
        loop {
            match tokio::time::timeout(wait, c.next()).await {
                Ok(Some(Ok(Message::Text(t)))) => return serde_json::from_str(t.as_str()).ok(),
                Ok(Some(Ok(_))) => continue,
                _ => return None,
            }
        }
    }

    const WAIT: Duration = Duration::from_secs(5);

    fn attach_line(sk: &SigningKey, fp: &str, machine: &str, hello: &Value, app: [u8; 16]) -> Value {
        let (node, app64) = (hello["challenge"].as_str().unwrap(), B64.encode(app));
        let payload = attach_payload(machine, "ws_1", node, &app64);
        let sig: Signature = sk.sign(format!("{}{payload}", signed::PREFIX).as_bytes());
        json!({"t": "local_attach", "device": fp, "challenge": app64, "signature": B64.encode(sig.to_bytes())})
    }

    async fn attached(r: &Rig, sk: &SigningKey, d: &signed::Device) -> Client {
        let mut c = connect(r.addr).await;
        let hello = hear(&mut c, WAIT).await.unwrap();
        assert_eq!(hello["t"], "hello");
        say(&mut c, attach_line(sk, &d.fingerprint, "studio", &hello, [7; 16])).await;
        let got = hear(&mut c, WAIT).await.unwrap();
        assert_eq!(got["t"], "local_attached", "{got}");
        c
    }

    #[tokio::test]
    async fn a_pinned_device_attaches_and_asks_for_the_nodes_state() {
        let (sk, d) = device(1);
        let r = rig("ok", &[d.clone()], RECHECK).await;
        let mut c = attached(&r, &sk, &d).await;
        say(&mut c, json!({"t": "req", "id": 1, "op": "node.state"})).await;
        let got = hear(&mut c, WAIT).await.unwrap();
        assert_eq!((got["t"].as_str(), got["id"].as_i64(), got["ok"].as_bool()), (Some("res"), Some(1), Some(true)));
        assert_eq!(got["state"]["machine"], "studio");
        assert_eq!(got["state"]["core"]["up"], false, "no stream in the test: the app is told so, not hidden");
        say(&mut c, json!({"t": "req", "id": 2, "op": "nope"})).await;
        let got = hear(&mut c, WAIT).await.unwrap();
        assert_eq!((got["ok"].as_bool(), got["error"]["code"].as_str()), (Some(false), Some("unknown_op")));
    }

    #[tokio::test]
    async fn it_needs_no_core_to_attach() {
        // the rig's stream is never connected: a pinned device attached above. A joined one isn't trusted without core.
        let (_, pinned) = device(1);
        let (sk2, other) = device(2);
        let r = rig("nocore", &[pinned], RECHECK).await;
        let mut c = connect(r.addr).await;
        let hello = hear(&mut c, WAIT).await.unwrap();
        say(&mut c, attach_line(&sk2, &other.fingerprint, "studio", &hello, [1; 16])).await;
        let got = hear(&mut c, WAIT).await.unwrap();
        assert_eq!((got["t"].as_str(), got["why"].as_str()), (Some("local_refused"), Some("untrusted")));
    }

    #[tokio::test]
    async fn a_wrong_signature_a_replay_and_another_machines_attach_are_refused() {
        let (sk, d) = device(1);
        let (other_sk, _) = device(2);
        let r = rig("sig", &[d.clone()], RECHECK).await;
        // another device's key signing as this one
        let mut c = connect(r.addr).await;
        let hello = hear(&mut c, WAIT).await.unwrap();
        say(&mut c, attach_line(&other_sk, &d.fingerprint, "studio", &hello, [1; 16])).await;
        assert_eq!(hear(&mut c, WAIT).await.unwrap()["why"], "bad_signature");
        // an attach made for another machine
        let mut c = connect(r.addr).await;
        let hello = hear(&mut c, WAIT).await.unwrap();
        say(&mut c, attach_line(&sk, &d.fingerprint, "laptop", &hello, [1; 16])).await;
        assert_eq!(hear(&mut c, WAIT).await.unwrap()["why"], "bad_signature");
        // an attach recorded on one connection, replayed on the next: the node's challenge is new each time
        let mut first = connect(r.addr).await;
        let hello1 = hear(&mut first, WAIT).await.unwrap();
        let recorded = attach_line(&sk, &d.fingerprint, "studio", &hello1, [3; 16]);
        let mut second = connect(r.addr).await;
        let hello2 = hear(&mut second, WAIT).await.unwrap();
        assert_ne!(hello1["challenge"], hello2["challenge"]);
        say(&mut second, recorded).await;
        assert_eq!(hear(&mut second, WAIT).await.unwrap()["why"], "bad_signature");
        // a request signed the apps' usual way (a JSON payload for something else) doesn't attach either
        let mut c = connect(r.addr).await;
        let _ = hear(&mut c, WAIT).await.unwrap();
        let sig: Signature = sk.sign(format!("{}{{\"op\":\"terminal.open\"}}", signed::PREFIX).as_bytes());
        let line = json!({"t": "local_attach", "device": d.fingerprint, "challenge": B64.encode([1u8; 16]),
                          "signature": B64.encode(sig.to_bytes())});
        say(&mut c, line).await;
        assert_eq!(hear(&mut c, WAIT).await.unwrap()["why"], "bad_signature");
    }

    #[tokio::test]
    async fn nothing_is_answered_before_the_attach() {
        let (_, d) = device(1);
        let r = rig("early", &[d], RECHECK).await;
        let mut c = connect(r.addr).await;
        assert_eq!(hear(&mut c, WAIT).await.unwrap()["t"], "hello");
        say(&mut c, json!({"t": "req", "id": 1, "op": "node.state"})).await;
        let got = hear(&mut c, WAIT).await.unwrap();
        assert_eq!(got["t"], "local_refused");
        assert!(got.get("state").is_none() && got.get("machine").is_none(), "no state before the attach: {got}");
        assert!(hear(&mut c, Duration::from_millis(300)).await.is_none(), "and the connection is closed");
    }

    #[tokio::test]
    async fn a_browser_origin_is_refused() {
        let (_, d) = device(1);
        let r = rig("origin", &[d], RECHECK).await;
        let mut req = format!("ws://{}/local", r.addr).into_client_request().unwrap();
        req.headers_mut().insert("origin", "https://evil.example".parse().unwrap());
        assert!(tokio_tungstenite::connect_async(req).await.is_err(), "a web page can't reach /local");
        // and no other path is the local API's
        assert!(tokio_tungstenite::connect_async(format!("ws://{}/other", r.addr)).await.is_err());
    }

    #[test]
    fn the_local_api_is_this_machines_alone() {
        assert_eq!(direct::route("/local", true), Some(direct::Route::Local));
        assert_eq!(direct::route("/local", false), None, "not from a LAN address");
        assert_eq!(direct::route("/term", false), Some(direct::Route::Pane(direct::Proto::Term)), "panes are unchanged");
        assert_eq!(direct::route("/localx", true), None);
    }

    #[tokio::test]
    async fn the_loopback_listener_binds_loopback_only() {
        let (sockets, port) = direct::bind_loopback(0).unwrap();
        assert!(port > 0);
        for l in &sockets {
            assert!(l.local_addr().unwrap().ip().is_loopback(), "{:?}", l.local_addr());
        }
    }

    #[tokio::test]
    async fn failed_attaches_are_capped() {
        let (_, d) = device(1);
        let (sk2, other) = device(2);
        let r = rig("cap", &[d], RECHECK).await;
        for _ in 0..FAILS {
            let mut c = connect(r.addr).await;
            let hello = hear(&mut c, WAIT).await.unwrap();
            say(&mut c, attach_line(&sk2, &other.fingerprint, "studio", &hello, [1; 16])).await;
            assert_eq!(hear(&mut c, WAIT).await.unwrap()["why"], "untrusted");
            tokio::time::sleep(Duration::from_millis(150)).await; // a refused attach's slot frees after its refusal
        }
        // the next is closed with not a word, not even the hello
        let mut c = connect(r.addr).await;
        assert!(hear(&mut c, Duration::from_millis(500)).await.is_none());
        assert!(r.local.too_many_fails());
    }

    #[tokio::test]
    async fn a_session_ends_when_its_device_is_no_longer_trusted() {
        let (sk, d) = device(1);
        let r = rig("revoked", &[d.clone()], Duration::from_millis(100)).await;
        let mut c = attached(&r, &sk, &d).await;
        write_allow(&r.allow, &[]); // unpinned on this machine
        let got = hear(&mut c, WAIT).await.unwrap();
        assert_eq!((got["t"].as_str(), got["why"].as_str()), (Some("local_closed"), Some("this device is no longer trusted here")));
    }

    #[tokio::test]
    async fn a_session_ends_when_the_nodes_identity_changes() {
        let (sk, d) = device(1);
        let r = rig("identity", &[d.clone()], Duration::from_millis(100)).await;
        let mut c = attached(&r, &sk, &d).await;
        r.ident.fetch_add(1, Ordering::SeqCst); // the machine key was re-approved
        let got = hear(&mut c, WAIT).await.unwrap();
        assert_eq!((got["t"].as_str(), got["why"].as_str()), (Some("local_closed"), Some("this node's identity changed")));
    }

    #[tokio::test]
    async fn a_watcher_hears_each_change_once() {
        let (sk, d) = device(1);
        let r = rig("watch", &[d.clone()], RECHECK).await;
        let mut c = attached(&r, &sk, &d).await;
        say(&mut c, json!({"t": "req", "id": 1, "op": "node.watch"})).await;
        let first = hear(&mut c, WAIT).await.unwrap();
        assert_eq!((first["ok"].as_bool(), first["state"]["tick"].as_i64()), (Some(true), Some(0)));
        assert!(hear(&mut c, Duration::from_millis(2500)).await.is_none(), "nothing changed: nothing pushed");
        r.ticks.fetch_add(1, Ordering::SeqCst);
        let pushed = hear(&mut c, Duration::from_secs(5)).await.unwrap();
        assert_eq!((pushed["t"].as_str(), pushed["op"].as_str(), pushed["state"]["tick"].as_i64()), (Some("event"), Some("node.state"), Some(1)));
        say(&mut c, json!({"t": "req", "id": 2, "op": "node.unwatch"})).await;
        assert_eq!(hear(&mut c, WAIT).await.unwrap()["ok"], true);
        r.ticks.fetch_add(1, Ordering::SeqCst);
        assert!(hear(&mut c, Duration::from_millis(2500)).await.is_none(), "unwatched: nothing pushed");
    }

    #[test]
    fn the_attach_payload_names_everything_it_covers() {
        let p = attach_payload("studio", "ws_1", "Tm9kZQ==", "QXBw");
        assert_eq!(p, "pointman-local-attach-v1\nstudio\nws_1\nTm9kZQ==\nQXBw");
        assert!(!p.starts_with('{'), "never a JSON payload, so no signed request is one");
    }
}
