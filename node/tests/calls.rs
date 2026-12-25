//! Calls hosted by the node (docs/dev/calls.md, "The node"; VOICE-16), end to end against the mock core: core's
//! call.start, a person's device opening the call's pane (`call` in place of an extension, the open signed) and
//! attaching on the listener, a second device taking over, and the node's reports on the typed API. The engine is a
//! stand-in (a small Python package speaking node/engine's seam), never Silero, Parakeet or Kokoro.

// Unix only for now: these drive the node through its Unix socket, signals and sh stand-ins (MB-359).
#![cfg(unix)]

mod mock;

use std::path::Path;
use std::time::Duration;

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
use futures_util::{SinkExt, StreamExt};
use mock::{Ctl, Event, Mock, Node, Opts, Scratch, TOKEN};
use serde_json::{json, Value};
use tokio::sync::mpsc::UnboundedSender;
use tokio_tungstenite::tungstenite::Message;

const MACHINE: &str = "testbox";

/// The stand-in engine: answers engine.hello as protocol 1 and every engine.* with {}, logging each; on a seat it
/// says a final caption for that pane's person and sends one packet of sound; it logs the mic it hears.
const ENGINE: &str = r#"
import base64, json, sys, threading

out = threading.Lock()
def send(o):
    with out:
        sys.stdout.write(json.dumps(o) + "\n")
        sys.stdout.flush()

def log(line):
    with open("log.txt", "a") as f:
        f.write(line + "\n")

def ident(v):
    return v.get("id") if isinstance(v, dict) else v

for line in sys.stdin:
    m = json.loads(line)
    meth, i, p = m.get("method"), m.get("id"), m.get("params") or {}
    if meth is None:
        continue
    if meth == "engine.hello":
        send({"jsonrpc": "2.0", "id": i, "result": {"protocol": 1, "version": "stand-in"}})
    elif meth == "shutdown":
        send({"jsonrpc": "2.0", "id": i, "result": {}})
        break
    elif meth.startswith("engine."):
        call, pane = ident(p.get("call")), ident(p.get("pane"))
        log(" ".join(str(x) for x in [meth, call, pane, ident(p.get("person")), p.get("agents"), p.get("reason")] if x))
        send({"jsonrpc": "2.0", "id": i, "result": {}})
        if meth == "engine.seat":
            who = ident(p["person"])
            send({"jsonrpc": "2.0", "method": "pane.event", "params": {"pane": {"id": pane}, "event":
                  {"kind": "caption", "id": who + "-1", "handle": who, "text": "hello there", "final": True}}})
            send({"jsonrpc": "2.0", "method": "pane.audio", "params": {"pane": {"id": pane}, "capturedMs": "1",
                  "opus": base64.b64encode(b"\xfc\x00\x00\x00\x07").decode()}})
    elif meth == "pane.mic":
        log("mic %s %s" % (ident(p.get("pane")), p.get("seq", 0)))
    elif i is not None:
        send({"jsonrpc": "2.0", "id": i, "error": {"code": -32601, "message": "no " + meth}})
"#;

fn python() -> &'static str {
    [
        "/nix/store/xahxrjs30p3mw0a42bqg9ikgkikskw8m-python3-3.14.8/bin/python3",
        "/usr/bin/python3",
        "/opt/homebrew/bin/python3",
        "/usr/local/bin/python3",
    ]
    .into_iter()
    .find(|p| Path::new(p).exists())
    .expect("a python3 for the stand-in engine")
}

/// A person's device: a P-256 key (as the Secure Enclave's), its fingerprint, and what it signs.
struct Phone {
    sk: p256::ecdsa::SigningKey,
    key: String,
    fp: String,
}

impl Phone {
    fn new(seed: u8) -> Phone {
        use sha2::Digest;
        let sk = p256::ecdsa::SigningKey::from_slice(&[seed; 32]).unwrap();
        let raw = sk.verifying_key().to_sec1_point(false).as_bytes().to_vec();
        let hex: String = sha2::Sha256::digest(&raw)[..8].iter().map(|b| format!("{b:02X}")).collect();
        let fp = format!("{}-{}-{}-{}", &hex[..4], &hex[4..8], &hex[8..12], &hex[12..]);
        Phone { sk, key: B64.encode(raw), fp }
    }

    fn sign(&self, payload: &Value) -> Value {
        use p256::ecdsa::signature::Signer;
        let text = serde_json::to_string(payload).unwrap();
        let sig: p256::ecdsa::Signature = self.sk.sign(format!("pointman-sig-v1\n{text}").as_bytes());
        json!({"device": self.fp, "payload": text, "signature": B64.encode(sig.to_bytes())})
    }
}

fn setup(dir: &Scratch, phone: &Phone) {
    let engine = dir.path("engine/pointman_voice_engine");
    std::fs::create_dir_all(&engine).unwrap();
    std::fs::write(engine.join("__init__.py"), "").unwrap();
    std::fs::write(engine.join("__main__.py"), ENGINE).unwrap();
    std::fs::write(engine.join("models.py"), "").unwrap(); // its models are here: nothing to fetch
    std::fs::write(
        dir.path("agent.toml"),
        format!("extensions = []\nextensions_dir = \"{}\"\n", dir.path("ext").display()),
    )
    .unwrap();
    // the person's devices pinned for ws_1: call opens they sign are the only ones taken
    std::fs::write(
        dir.path("allow.toml"),
        format!(
            "workspace = \"ws_1\"\n[[devices]]\nname = \"phone\"\nkey = \"{}\"\nfingerprint = \"{}\"\n\
             handle = \"james\"\n",
            phone.key, phone.fp
        ),
    )
    .unwrap();
    std::fs::create_dir_all(dir.path("state")).unwrap();
    std::fs::create_dir_all(dir.path("marks")).unwrap();
}

async fn boot(dir: &Scratch) -> (Mock, Node, UnboundedSender<Ctl>) {
    boot_with(dir, &dir.path("engine"), Path::new(python())).await
}

/// The node up on what's set up in `dir`, hosting calls with the engine in `engine`, run by `python`.
async fn boot_with(dir: &Scratch, engine: &Path, python: &Path) -> (Mock, Node, UnboundedSender<Ctl>) {
    boot_opts(dir, engine, python, Opts::default(), &[]).await
}

/// The same, with the mock core's `opts` and more arguments for the node.
async fn boot_opts(
    dir: &Scratch,
    engine: &Path,
    python: &Path,
    opts: Opts,
    more: &[&str],
) -> (Mock, Node, UnboundedSender<Ctl>) {
    let mut core = Mock::start(opts).await;
    let (config, allow, key) = (dir.path("agent.toml"), dir.path("allow.toml"), dir.path("secret.key"));
    let mut args = vec![
        "--extensions",
        "--config",
        config.to_str().unwrap(),
        "--allow-file",
        allow.to_str().unwrap(),
        "--machine",
        MACHINE,
        "--key-file",
        key.to_str().unwrap(),
    ];
    args.extend_from_slice(more);
    let (state, marks) = (dir.path("state"), dir.path("marks"));
    let node = Node::start_with_env(
        dir,
        &core.url(),
        TOKEN,
        &args,
        &[
            ("POINTMAN_AGENT_STATE", &state),
            ("POINTMAN_CALL_ENGINE", engine),
            ("POINTMAN_CALL_ENGINE_PYTHON", python),
            ("POINTMAN_CALL_MARKS", &marks),
        ],
    );
    let (_, hello, _, ctl) = core.hello(5.0).await.expect("hello");
    let takes = |f: &Value| f["kinds"].as_array().is_some_and(|k| k.iter().any(|k| k == "call.start"));
    if !takes(&hello) {
        let update = frame(&mut core, 15.0, |f| f["t"] == "update" && takes(f)).await;
        update.unwrap_or_else(|| panic!("it doesn't take call.start:\n{}", node.log_text()));
    }
    (core, node, ctl)
}

async fn frame(core: &mut Mock, secs: f64, want: impl Fn(&Value) -> bool) -> Option<Value> {
    core.wait(secs, |e| match e {
        Event::Frame { frame, .. } if want(&frame) => Some(frame),
        _ => None,
    })
    .await
}

async fn ctl_frame(core: &mut Mock, node: &Node, pane: &str, op: &str, secs: f64) -> Value {
    let f = frame(core, secs, |f| f["t"] == "pane_ctl" && f["id"] == pane && f["op"] == op).await;
    f.unwrap_or_else(|| panic!("no {op} for {pane}:\n{}", node.log_text()))
}

/// The node's call to core at this route (`:report`, `:caption`, `:close` on call_7) whose body `want` takes.
async fn to_core(core: &Mock, node: &Node, verb: &str, want: impl Fn(&Value) -> bool) -> Value {
    let path = format!("/v1/workspaces/ws_1/calls/call_7:{verb}");
    core.seen(0, 10.0, |f| f["path"] == path.as_str() && want(&f["body"]))
        .await
        .unwrap_or_else(|| panic!("no {verb} like that:\n{}", node.log_text()))["body"]
        .clone()
}

async fn report(core: &Mock, job: i64) -> Value {
    let path = format!("/v1/node/requests/{job}");
    core.seen(0, 10.0, |f| f["path"] == path.as_str() && f["body"]["status"].is_string())
        .await
        .expect("the job's report")["body"]
        .clone()
}

fn engine_log(dir: &Scratch) -> String {
    std::fs::read_to_string(dir.path("engine/log.txt")).unwrap_or_default()
}

async fn heard(dir: &Scratch, line: &str) -> bool {
    for _ in 0..200 {
        if engine_log(dir).lines().any(|l| l == line) {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    false
}

fn unix_now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64
}

fn sha256_hex(b: &[u8]) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(b).iter().map(|x| format!("{x:02x}")).collect()
}

/// A device's call pane: a fresh key sealed to the machine as kind `call`.
struct App {
    key: [u8; 32],
    cipher: ChaCha20Poly1305,
    sealed: String,
}

impl App {
    fn new(dir: &Scratch, byte: u8) -> App {
        let file = dir.path("secret.key");
        for _ in 0..100 {
            if file.exists() {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let public = pointman_vault::MachineKey::load(&file).unwrap().public_key();
        let key = [byte; 32];
        App {
            key,
            cipher: ChaCha20Poly1305::new(Key::from_slice(&key)),
            sealed: pointman_vault::seal_terminal_key(&key, &public, MACHINE, "call").unwrap(),
        }
    }

    /// The call's pane.open as core sends it (shipwright, 21420 [21519]): `call`, no extension or open, signed.
    fn open(&self, phone: &Phone, job: i64, pane: &str, nonce: u32) -> Value {
        let open_id = format!("open_{job}");
        let target = json!({"call": "call_7"});
        let payload = json!({"op": "pane.open", "ws": "ws_1", "machine": MACHINE, "ts": unix_now(),
            "nonce": format!("{nonce:032x}"), "call": "call_7", "target": target, "open_id": open_id,
            "sealed_key_sha256": sha256_hex(&B64.decode(&self.sealed).unwrap())});
        json!({"t": "command", "id": job, "kind": "pane.open", "params": {
            "pane": pane, "call": "call_7", "target": target, "viewer": {"person": "james"}, "open_id": open_id,
            "sealed_key": self.sealed, "signed": phone.sign(&payload)}})
    }

    fn seal(&self, direction: u32, seq: u64, plain: &[u8]) -> Vec<u8> {
        let mut n = direction.to_be_bytes().to_vec();
        n.extend_from_slice(&seq.to_be_bytes());
        let mut wire = n.clone();
        wire.extend(self.cipher.encrypt(Nonce::from_slice(&n), plain).unwrap());
        wire
    }

    fn mic(&self, seq: u64, at: u64, packet: &[u8]) -> Vec<u8> {
        let mut plain = at.to_be_bytes().to_vec();
        plain.extend_from_slice(&seq.to_be_bytes());
        plain.extend_from_slice(packet);
        self.seal(3, seq, &plain)
    }

    /// A frame from the node: an event (direction 4) as JSON, or None for sound (2).
    fn event(&self, wire: &[u8]) -> Option<Value> {
        let plain = self.cipher.decrypt(Nonce::from_slice(&wire[..12]), &wire[12..]).expect("it opens with the key");
        match u32::from_be_bytes(wire[..4].try_into().unwrap()) {
            4 => Some(serde_json::from_slice(&plain).unwrap()),
            2 => None,
            d => panic!("direction {d} from the node"),
        }
    }
}

fn attach_key(key: &[u8; 32]) -> [u8; 32] {
    let mut out = [0u8; 32];
    hkdf::Hkdf::<sha2::Sha256>::new(None, key).expand(b"pointman-call-attach-v1", &mut out).unwrap();
    out
}

fn proof(attach: &[u8; 32], side: &str, challenge: &[u8], id: &str) -> Vec<u8> {
    use hmac::Mac;
    let mut m = <hmac::Hmac<sha2::Sha256> as Mac>::new_from_slice(attach).unwrap();
    m.update(side.as_bytes());
    m.update(challenge);
    m.update(id.as_bytes());
    m.finalize().into_bytes().to_vec()
}

type Ws = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

struct WsPath {
    ws: Ws,
}

impl WsPath {
    async fn text(&mut self, secs: f64) -> Option<Value> {
        let until = tokio::time::Instant::now() + Duration::from_secs_f64(secs);
        loop {
            match tokio::time::timeout_at(until, self.ws.next()).await {
                Ok(Some(Ok(Message::Text(t)))) => return Some(serde_json::from_str(t.as_str()).unwrap()),
                Ok(Some(Ok(Message::Ping(_) | Message::Pong(_)))) => continue,
                _ => return None,
            }
        }
    }

    async fn binary(&mut self, secs: f64) -> Option<Vec<u8>> {
        let until = tokio::time::Instant::now() + Duration::from_secs_f64(secs);
        loop {
            match tokio::time::timeout_at(until, self.ws.next()).await {
                Ok(Some(Ok(Message::Binary(b)))) => return Some(b.to_vec()),
                Ok(Some(Ok(Message::Ping(_) | Message::Pong(_)))) => continue,
                _ => return None,
            }
        }
    }

    async fn send(&mut self, b: Vec<u8>) {
        self.ws.send(Message::Binary(b.into())).await.unwrap();
    }

    async fn closes(&mut self, secs: f64) -> bool {
        let until = tokio::time::Instant::now() + Duration::from_secs_f64(secs);
        loop {
            match tokio::time::timeout_at(until, self.ws.next()).await {
                Ok(None | Some(Err(_)) | Some(Ok(Message::Close(_)))) => return true,
                Ok(Some(Ok(_))) => continue,
                Err(_) => return false,
            }
        }
    }

    async fn attach(port: u16, app: &App, id: &str) -> WsPath {
        let ws = tokio_tungstenite::connect_async(format!("ws://127.0.0.1:{port}/call")).await.expect("the listener").0;
        let mut p = WsPath { ws };
        let hello = p.text(5.0).await.expect("hello");
        let theirs = B64.decode(hello["challenge"].as_str().unwrap()).unwrap();
        let ours = [0x5a; 16];
        let line = json!({"t": "call_attach", "id": id, "challenge": B64.encode(ours),
                          "proof": B64.encode(proof(&attach_key(&app.key), "app", &theirs, id))});
        p.ws.send(Message::text(line.to_string())).await.unwrap();
        let a = p.text(5.0).await.expect("call_attached");
        assert_eq!((a["t"].as_str(), a["id"].as_str()), (Some("call_attached"), Some(id)), "{a}");
        p
    }

    /// The events that come within `secs`, sound skipped, until `last` has come.
    async fn events_until(&mut self, app: &App, secs: f64, last: impl Fn(&Value) -> bool) -> Vec<Value> {
        let mut out = vec![];
        while let Some(wire) = self.binary(secs).await {
            if wire.is_empty() {
                continue;
            }
            if let Some(e) = app.event(&wire) {
                let done = last(&e);
                out.push(e);
                if done {
                    break;
                }
            }
        }
        out
    }
}

/// call.start makes the call live (a report with nobody in); a device's signed open for it is answered by the node
/// (the engine never sees an open), its first path seats it with the engine and puts James in; the engine's caption
/// goes to core once, as James's; the mic goes to the engine; a second device takes over (the first pane closes,
/// James stays in); and its close ends the call EMPTY.
#[tokio::test]
async fn a_hosted_call_from_start_to_empty() {
    let dir = Scratch::new("calls");
    let phone = Phone::new(7);
    setup(&dir, &phone);
    let (mut core, node, ctl) = boot(&dir).await;

    // who started it with both halves, as core fills a command's references (TYPES-20): the report takes james's id
    // from it, with no lookup
    let start = json!({"t": "command", "id": 71, "kind": "call.start", "params": {"call": "call_7", "channel": "ch_1",
                       "agents": [], "started_by": {"id": "mem_2", "name": "james"}, "workspace": "ws_1"}});
    ctl.send(Ctl::Send(start)).unwrap();
    let done = report(&core, 71).await;
    assert_eq!(done["status"], "done", "{done}\n{}", node.log_text());
    assert!(heard(&dir, "engine.start call_7").await, "{}", engine_log(&dir));
    let live = to_core(&core, &node, "report", |b| b["members"].as_array().is_none_or(|m| m.is_empty())).await;
    assert_eq!(live["workspace"]["id"], "ws_1", "{live}");
    assert!(dir.path("marks/call_7").exists(), "the heavy lock's marker");

    // a device's open: the node answers it, with the call's sound
    let app = App::new(&dir, 40);
    ctl.send(Ctl::Send(app.open(&phone, 72, "pane_40", 1))).unwrap();
    let opened = ctl_frame(&mut core, &node, "pane_40", "opened", 10.0).await;
    assert_eq!((opened["format"].as_str(), opened["title"].as_str()), (Some("call"), Some("Call")), "{opened}");
    assert_eq!(opened["call"]["down"]["rate"], 24000, "{opened}");
    assert_eq!(opened["call"]["up"]["rate"], 16000, "{opened}");
    let port = opened["direct"]["port"].as_u64().expect("a port") as u16;

    let mut path = WsPath::attach(port, &app, "pane_40").await;
    assert!(heard(&dir, "engine.seat call_7 pane_40 james").await, "{}", engine_log(&dir));
    let heard_here = path.events_until(&app, 5.0, |e| e["kind"] == "caption").await;
    let kinds: Vec<&str> = heard_here.iter().map(|e| e["kind"].as_str().unwrap()).collect();
    assert_eq!(kinds, ["members", "floor", "caption"], "{heard_here:?}");
    assert_eq!(heard_here[0]["members"], json!([{"handle": "james", "role": "person"}]));
    let report_in = to_core(&core, &node, "report", |b| b["members"][0]["member"]["id"] == "mem_2").await;
    assert_eq!(report_in["members"][0]["agent"], Value::Null, "a person: {report_in}");
    let caption = to_core(&core, &node, "caption", |_| true).await;
    assert_eq!(caption["captions"][0]["speaker"]["id"], "mem_2", "{caption}");
    assert_eq!(caption["captions"][0]["text"], "hello there", "{caption}");

    // the mic goes to the engine; mute and hand are the node's (core hears)
    path.send(app.mic(0, 1_000, &[0xfc, 1])).await;
    assert!(heard(&dir, "mic pane_40 0").await, "{}", engine_log(&dir));
    path.send(app.seal(5, 0, br#"{"kind":"hand","up":true}"#)).await;
    let floor = path.events_until(&app, 5.0, |e| e["kind"] == "floor").await;
    assert_eq!(floor.last().unwrap()["hands"], json!(["james"]));
    to_core(&core, &node, "report", |b| b["members"][0]["hand"] == true).await;

    // James's iPhone joins: the Mac's pane closes, and he stays in
    let iphone = App::new(&dir, 41);
    ctl.send(Ctl::Send(iphone.open(&phone, 73, "pane_41", 2))).unwrap();
    // the Mac's pane closes as the iPhone's is answered, before its `opened`
    let closed = ctl_frame(&mut core, &node, "pane_40", "closed", 10.0).await;
    let opened = ctl_frame(&mut core, &node, "pane_41", "opened", 10.0).await;
    assert_eq!(closed["reason"], "switched to another device", "{closed}");
    assert!(path.closes(5.0).await, "the Mac's path goes with its pane");
    let port = opened["direct"]["port"].as_u64().expect("a port") as u16;
    let mut second = WsPath::attach(port, &iphone, "pane_41").await;
    assert!(heard(&dir, "engine.unseat call_7 pane_40").await, "{}", engine_log(&dir));
    assert!(heard(&dir, "engine.seat call_7 pane_41 james").await, "{}", engine_log(&dir));
    let replay = second.events_until(&iphone, 5.0, |e| e["kind"] == "caption").await;
    let kinds: Vec<&str> = replay.iter().map(|e| e["kind"].as_str().unwrap()).collect();
    assert_eq!(kinds, ["members", "floor", "caption"], "the replay, then the engine's: {replay:?}");
    assert_eq!(replay[1]["hands"], json!(["james"]), "his hand is still up");
    assert!(
        core.seen(0, 0.5, |f| f["path"] == "/v1/workspaces/ws_1/calls/call_7:close").await.is_none(),
        "a switch isn't the call emptying"
    );

    // the iPhone's pane closes: the last person's gone, so the call ends EMPTY
    ctl.send(Ctl::Send(json!({"t": "pane_ctl", "id": "pane_41", "op": "close", "reason": "left the call"}))).unwrap();
    let close = to_core(&core, &node, "close", |_| true).await;
    assert_eq!(close["reason"], "END_REASON_EMPTY", "{close}");
    assert!(heard(&dir, "engine.end call_7 empty").await, "{}", engine_log(&dir));
}

/// An open for a call the node doesn't host is refused; an extension's signed open isn't a call's; and the node
/// stopping ends its calls SHUTDOWN, core told.
#[tokio::test]
async fn opens_for_calls_it_doesnt_host_are_refused_and_stopping_ends_its_calls() {
    let dir = Scratch::new("calls-refused");
    let phone = Phone::new(7);
    setup(&dir, &phone);
    let (mut core, mut node, ctl) = boot(&dir).await;
    let app = App::new(&dir, 50);
    // no call.start yet: not hosted here
    ctl.send(Ctl::Send(app.open(&phone, 81, "pane_50", 1))).unwrap();
    let closed = ctl_frame(&mut core, &node, "pane_50", "closed", 10.0).await;
    assert!(closed["reason"].as_str().unwrap().contains("isn't hosted"), "{closed}");
    assert_eq!(report(&core, 81).await["status"], "failed");

    let start = json!({"t": "command", "id": 82, "kind": "call.start", "params": {"call": "call_7", "channel": "ch_1",
                       "agents": [], "started_by": "james", "workspace": "ws_1"}});
    ctl.send(Ctl::Send(start)).unwrap();
    assert_eq!(report(&core, 82).await["status"], "done");
    // the same open, signed as an extension's pane: refused
    let mut open = app.open(&phone, 83, "pane_51", 2);
    let payload = json!({"op": "pane.open", "ws": "ws_1", "machine": MACHINE, "ts": unix_now(),
        "nonce": format!("{:032x}", 3), "extension": "voice", "open": "call", "target": {"call": "call_7"},
        "open_id": "open_83", "sealed_key_sha256": sha256_hex(&B64.decode(&app.sealed).unwrap())});
    open["params"]["signed"] = phone.sign(&payload);
    ctl.send(Ctl::Send(open)).unwrap();
    let closed = ctl_frame(&mut core, &node, "pane_51", "closed", 10.0).await;
    assert!(closed["reason"].as_str().unwrap().contains("not a call's"), "{closed}");

    // the node stops: core hears the call ended SHUTDOWN
    unsafe { libc::kill(node.child.id() as i32, libc::SIGTERM) };
    let close = to_core(&core, &node, "close", |_| true).await;
    assert_eq!(close["reason"], "END_REASON_SHUTDOWN", "{close}");
    node.exited(10.0).await;
}

/// The real engine (node/engine) run by the node, opted into with `MBN_REAL_ENGINE_PYTHON` (a Python in an
/// environment synced from node/engine's uv.lock): it says hello, readies the call with its models, seats a device's
/// pane and unseats it, ends the call, and stops with the node. Its mic here is made-up bytes, never speech.
#[tokio::test]
#[ignore = "loads the real models: MBN_REAL_ENGINE_PYTHON=<node/engine's .venv/bin/python>"]
async fn the_real_engine_hosts_a_call() {
    let Some(python) = std::env::var_os("MBN_REAL_ENGINE_PYTHON") else {
        panic!("MBN_REAL_ENGINE_PYTHON: node/engine's Python");
    };
    let dir = Scratch::new("calls-real");
    let phone = Phone::new(7);
    setup(&dir, &phone);
    let engine = Path::new(env!("CARGO_MANIFEST_DIR")).join("engine");
    let (mut core, mut node, ctl) = boot_with(&dir, &engine, Path::new(&python)).await;
    let start = json!({"t": "command", "id": 91, "kind": "call.start", "params": {"call": "call_7", "channel": "ch_1",
                       "agents": [], "started_by": "james", "workspace": "ws_1"}});
    ctl.send(Ctl::Send(start)).unwrap();
    let path = "/v1/node/requests/91";
    let done = core.seen(0, 120.0, |f| f["path"] == path && f["body"]["status"].is_string()).await;
    let done = done.unwrap_or_else(|| panic!("call.start never finished:\n{}", node.log_text()))["body"].clone();
    assert_eq!(done["status"], "done", "{done}\n{}", node.log_text());
    assert!(node.log_text().contains("the calls' engine"), "{}", node.log_text());
    to_core(&core, &node, "report", |b| b["members"].as_array().is_none_or(|m| m.is_empty())).await;

    let app = App::new(&dir, 60);
    ctl.send(Ctl::Send(app.open(&phone, 92, "pane_60", 1))).unwrap();
    let opened = ctl_frame(&mut core, &node, "pane_60", "opened", 10.0).await;
    let port = opened["direct"]["port"].as_u64().expect("a port") as u16;
    let mut p = WsPath::attach(port, &app, "pane_60").await;
    let first = p.events_until(&app, 5.0, |e| e["kind"] == "floor").await;
    let kinds: Vec<&str> = first.iter().map(|e| e["kind"].as_str().unwrap()).collect();
    assert_eq!(kinds, ["members", "floor"], "{first:?}");
    to_core(&core, &node, "report", |b| b["members"][0]["member"]["id"] == "mem_2").await;
    for seq in 0..5u64 {
        p.send(app.mic(seq, 1_000 + seq * 20, &[0xfc, 0xff, 0xfe])).await;
    }
    tokio::time::sleep(Duration::from_secs(1)).await;
    ctl.send(Ctl::Send(json!({"t": "pane_ctl", "id": "pane_60", "op": "close", "reason": "left the call"}))).unwrap();
    let close = to_core(&core, &node, "close", |_| true).await;
    assert_eq!(close["reason"], "END_REASON_EMPTY", "{close}");
    let log = std::fs::read_to_string(dir.path("state/extensions/calls/extension.log")).unwrap_or_default();
    unsafe { libc::kill(node.child.id() as i32, libc::SIGTERM) };
    let stopped = node.exited(15.0).await;
    assert!(stopped.success(), "{stopped:?}\n{}", node.log_text());
    assert!(!node.log_text().contains("the engine's engine."), "an engine request failed:\n{}\n{log}", node.log_text());
}

/// The agent's session for the share test: notes each line it's given in `input`, and answers each turn "Okay.".
const LISTENER: &str = r#"#!/bin/sh
here="$(dirname "$0")"
while IFS= read -r line; do
  printf '%s\n' "$line" >> "$here/input"
  case "$line" in
    *control_request*)
      echo '{"type":"control_response","response":{"subtype":"success","request_id":"x","response":{}}}' ;;
    *)
      echo '{"type":"system","subtype":"init","session_id":"3b64a1c2-0d4e-4f5a-8b6c-7d8e9f0a1b2c"}'
      echo '{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Okay."}},"parent_tool_use_id":null}'
      echo '{"type":"result","is_error":false,"result":"Okay.","total_cost_usd":0.01}' ;;
  esac
done
"#;

/// Speech for the share test, made by the engine's own voice: 16 kHz Opus packets of the words, then of quiet, base64.
/// Its stdout is the JSON alone: fd 1 points at stderr while the voice runs, as the engine's does (Kokoro under MLX
/// prints as its pipeline loads).
const SPEECH: &str = r#"
import base64, json, os, sys
out = os.fdopen(os.dup(1), "w")
os.dup2(2, 1)
sys.stdout = sys.stderr
import av, numpy as np
from pointman_voice_engine import tts
tts.load()
pcm, rate = tts.speak_now(sys.argv[1], "am_michael", 1.0)
frame = av.AudioFrame.from_ndarray(np.frombuffer(pcm, "<i2").reshape(1, -1), format="s16", layout="mono")
frame.sample_rate = rate
down = av.AudioResampler(format="s16", layout="mono", rate=16000)
pcm16 = np.concatenate([f.to_ndarray().reshape(-1) for f in down.resample(frame) + down.resample(None)])
def packets(x):
    enc = av.CodecContext.create("libopus", "w")
    enc.sample_rate, enc.layout, enc.format, enc.bit_rate = 16000, "mono", "s16", 24000
    enc.options = {"application": "voip", "frame_duration": "20"}
    enc.open()
    out = []
    for i in range(0, len(x) - 319, 320):
        f = av.AudioFrame.from_ndarray(x[i:i + 320].reshape(1, -1), format="s16", layout="mono")
        f.sample_rate = 16000
        out += [base64.b64encode(bytes(p)).decode() for p in enc.encode(f)]
    return out
out.write(json.dumps({"speech": packets(pcm16), "quiet": packets(np.zeros(16000 * 2, np.int16))}))
out.flush()
"#;

/// A plain JPEG of one grey level, as a device's screen share.
fn screen(level: u8) -> Vec<u8> {
    let (w, h) = (64u16, 40u16);
    let rgb = vec![level; usize::from(w) * usize::from(h) * 3];
    let mut out = Vec::new();
    jpeg_encoder::Encoder::new(&mut out, 90).encode(&rgb, w, h, jpeg_encoder::ColorType::Rgb).unwrap();
    out
}

/// A JPEG's mean grey level.
fn level(jpeg: &[u8]) -> f64 {
    let mut d = zune_jpeg::JpegDecoder::new(zune_jpeg::zune_core::bytestream::ZCursor::new(jpeg));
    let px = d.decode().expect("a JPEG");
    px.iter().map(|&b| f64::from(b)).sum::<f64>() / px.len() as f64
}

/// The whole path a shared screen takes to an agent (VOICE-30, docs/dev/call-video.md), with the real engine
/// (`MBN_REAL_ENGINE_PYTHON`, as above) and the node's own live session for the agent (a stand-in `claude`): core
/// shares James's screen; his device, its clock 5 s behind, sends a white frame, speaks a question, and turns its
/// screen black 0.4 s after the words end, before his turn's end is heard. The agent's turn is the white frame (the
/// one showing as he finished), with its caption, then his words; and neither the frame nor the words went to core.
#[tokio::test]
#[ignore = "loads the real models: MBN_REAL_ENGINE_PYTHON=<node/engine's .venv/bin/python>"]
async fn a_shared_screen_reaches_the_agent_as_it_was_when_the_person_finished_speaking() {
    use std::os::unix::fs::PermissionsExt;
    let Some(python) = std::env::var_os("MBN_REAL_ENGINE_PYTHON") else {
        panic!("MBN_REAL_ENGINE_PYTHON: node/engine's Python");
    };
    let engine = Path::new(env!("CARGO_MANIFEST_DIR")).join("engine");
    let spoken = std::process::Command::new(&python)
        .args(["-c", SPEECH, "What's wrong with the test on my screen?"])
        .current_dir(&engine)
        .output()
        .unwrap();
    assert!(spoken.status.success(), "{}", String::from_utf8_lossy(&spoken.stderr));
    let spoken: Value = serde_json::from_slice(&spoken.stdout).unwrap();
    let packets = |k: &str| -> Vec<Vec<u8>> {
        spoken[k].as_array().unwrap().iter().map(|p| B64.decode(p.as_str().unwrap()).unwrap()).collect()
    };
    let (speech, quiet) = (packets("speech"), packets("quiet"));

    let dir = Scratch::new("calls-share");
    let phone = Phone::new(7);
    setup(&dir, &phone);
    for d in ["agents", "bin", "scene"] {
        std::fs::create_dir_all(dir.path(d)).unwrap();
    }
    let claude = dir.path("bin/claude");
    std::fs::write(&claude, LISTENER).unwrap();
    std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::write(dir.path("agents/scene.token"), "scene-token\n").unwrap();
    std::fs::write(dir.path("claude.json"), "{}").unwrap();
    let opts = Opts::default();
    opts.here.lock().unwrap().push("scene".into()); // its session runs here, on the call's node
    opts.live.lock().unwrap().push_back((
        201,
        json!({"run_id": 501, "handle": "scene", "channel": 1, "folder": dir.path("scene").to_string_lossy(),
               "harness": "claude", "model": null, "mcp": "board",
               "session": {"id": "3b64a1c2-0d4e-4f5a-8b6c-7d8e9f0a1b2c", "how": "resume"},
               "behaviors": [], "mcp_servers": [], "mcp_records": [], "permissions": [], "profile": null,
               "notes": null, "missing": [], "voice": "am_michael", "voice_speed": 1.0}),
    ));
    let (claude_json, agents) = (dir.path("claude.json"), dir.path("agents"));
    let more = [
        "--claude-bin",
        claude.to_str().unwrap(),
        "--claude-json",
        claude_json.to_str().unwrap(),
        "--agents-dir",
        agents.to_str().unwrap(),
    ];
    let (mut core, mut node, ctl) = boot_opts(&dir, &engine, Path::new(&python), opts, &more).await;
    let start = json!({"t": "command", "id": 91, "kind": "call.start", "params": {"call": "call_7", "channel": "ch_1",
                       "agents": ["scene"], "started_by": "james", "workspace": "ws_1"}});
    ctl.send(Ctl::Send(start)).unwrap();
    let path = "/v1/node/requests/91";
    let done = core.seen(0, 180.0, |f| f["path"] == path && f["body"]["status"].is_string()).await;
    let done = done.unwrap_or_else(|| panic!("call.start never finished:\n{}", node.log_text()))["body"].clone();
    assert_eq!(done["status"], "done", "{done}\n{}", node.log_text());

    let app = App::new(&dir, 60);
    ctl.send(Ctl::Send(app.open(&phone, 92, "pane_60", 1))).unwrap();
    let opened = ctl_frame(&mut core, &node, "pane_60", "opened", 10.0).await;
    let port = opened["direct"]["port"].as_u64().expect("a port") as u16;
    let mut p = WsPath::attach(port, &app, "pane_60").await;
    let input = dir.path("bin/input");
    let lines = || std::fs::read_to_string(&input).unwrap_or_default().lines().map(String::from).collect::<Vec<_>>();
    let until = |n: usize, secs: u64| {
        let lines = &lines;
        async move {
            for _ in 0..secs * 10 {
                if lines().len() >= n {
                    return true;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            false
        }
    };
    assert!(until(1, 120).await, "the agent was never greeted:\n{}", node.log_text());

    // core shares James's screen; his device's clock is 5 s behind the node's
    let share = json!({"t": "command", "id": 93, "kind": "call.share", "params": {"call": "call_7", "share": "share_1",
                       "no": 1, "member": "james", "kind": "screen", "title": "Display 1"}});
    ctl.send(Ctl::Send(share)).unwrap();
    assert_eq!(report(&core, 93).await["status"], "done", "{}", node.log_text());
    let device = || {
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as u64 - 5_000
    };
    let (white, black) = (screen(250), screen(5));
    let share_frame = |seq: u64, at: u64, jpeg: &[u8]| {
        let mut plain = at.to_be_bytes().to_vec();
        plain.extend_from_slice(&seq.to_be_bytes());
        plain.extend_from_slice(&1u16.to_be_bytes());
        plain.extend_from_slice(&64u16.to_be_bytes());
        plain.extend_from_slice(&40u16.to_be_bytes());
        plain.extend_from_slice(jpeg);
        app.seal(6, seq, &plain)
    };
    p.send(share_frame(0, device(), &white)).await;
    tokio::time::sleep(Duration::from_millis(300)).await;

    // the question, paced as a device sends it; 0.4 s into the quiet after it, the screen turns black
    let t0 = tokio::time::Instant::now();
    let at0 = device();
    for (i, packet) in speech.iter().chain(quiet.iter()).enumerate() {
        if i == speech.len() + 20 {
            p.send(share_frame(1, device(), &black)).await;
        }
        p.send(app.mic(i as u64, at0 + 20 * i as u64, packet)).await;
        tokio::time::sleep_until(t0 + Duration::from_millis(20 * (i as u64 + 1))).await;
    }
    assert!(until(2, 60).await, "the question never reached the agent:\n{}", node.log_text());

    let turn: Value = serde_json::from_str(&lines()[1]).unwrap();
    let content = turn["message"]["content"].as_array().unwrap_or_else(|| panic!("no frames with it: {turn}"));
    let caption = content[0]["text"].as_str().unwrap();
    assert!(caption.contains("james's screen") && caption.contains("\"Display 1\" (share_1)"), "{caption}");
    assert!(caption.contains("as they spoke at"), "{caption}");
    assert_eq!(content[1]["type"], "image", "{caption}");
    let jpeg = B64.decode(content[1]["source"]["data"].as_str().unwrap()).unwrap();
    let grey = level(&jpeg);
    assert!(grey > 200.0, "the agent got the screen as it was after the words ({grey:.0}), not as he finished");
    let words = content.last().unwrap()["text"].as_str().unwrap().to_lowercase();
    assert!(words.contains("wrong") && words.contains("screen"), "{words}");
    let engine_log = std::fs::read_to_string(dir.path("state/extensions/calls/extension.log")).unwrap_or_default();
    // a JPEG in base64 starts "/9j/": none went to core
    assert!(core.seen(0, 0.5, |f| f.to_string().contains("/9j/")).await.is_none(), "a frame went to core");

    ctl.send(Ctl::Send(json!({"t": "pane_ctl", "id": "pane_60", "op": "close", "reason": "left the call"}))).unwrap();
    let close = to_core(&core, &node, "close", |_| true).await;
    assert_eq!(close["reason"], "END_REASON_EMPTY", "{close}");
    unsafe { libc::kill(node.child.id() as i32, libc::SIGTERM) };
    let stopped = node.exited(15.0).await;
    assert!(stopped.success(), "{stopped:?}\n{}\n{engine_log}", node.log_text());
}
