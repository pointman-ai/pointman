//! Call panes on the node (docs/dev/call.md; VOICE-5, thread 17032), end to end against the mock core: a
//! stand-in voice extension (a small Python script speaking the pane RPC) with a `call` pane that talks while
//! it's watched, and the app's side here, which opens it as a device does (a fresh key sealed to the machine as
//! kind `call`, the open signed), attaches on the listener or over iroh, and sends its mic and controls back.
//! Never a microphone or Opus: the packets are a few made-up bytes.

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
use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
use tokio::sync::mpsc::UnboundedSender;
use tokio_tungstenite::tungstenite::Message;

const MACHINE: &str = "testbox";

const MANIFEST: &str = r#"
[extension]
id = "voice"
name = "Voice"
version = "0.1.0"

[run]
command = ["python", "voice.py"]
runtime = "python3.12"

[[panes]]
id = "call"
title = "Call"
format = "call"
opens = ["menu", "command"]
"#;

/// The stand-in: its answer says the call's sound (its target's `rate` for the voices, else 48 kHz), and it says
/// who's in at once, before any path is attached. While watched (unless its target says `quiet`) it speaks: one
/// packet every 20 ms, its count in bytes 1–4, and after `flush_at` of them a barge-in (`pane.flush`), then a
/// caption. What it hears goes to log.txt in its state folder.
const SCRIPT: &str = r#"
import base64, json, os, struct, sys, threading, time

out = threading.Lock()
def send(o):
    with out:
        sys.stdout.write(json.dumps(o) + "\n")
        sys.stdout.flush()

def note(method, **params):
    send({"jsonrpc": "2.0", "method": method, "params": params})

def P(pid):
    return {"value": pid}

def flat(ev):
    o = dict(ev.get("fields") or {})
    o["kind"] = ev["kind"]
    return o

state_dir, targets, watched, started = ".", {}, {}, set()

def log(line):
    with open(os.path.join(state_dir, "log.txt"), "a") as f:
        f.write(line + "\n")

def speak(pid):
    k, t = 0, targets[pid]
    while pid in targets:
        if watched.get(pid, 0) > 0:
            note("pane.audio", pane=P(pid), capturedMs=str(int(time.time() * 1000)),
                 opus=base64.b64encode(b"\xfc" + struct.pack(">I", k)).decode())
            k += 1
            if k == t.get("flush_at"):
                note("pane.flush", pane=P(pid))
                note("pane.event", pane=P(pid), event={"kind": "caption", "id": "c1", "handle": "cairn", "text": "cut",
                                                    "final": True})
                log("flushed %s %d" % (pid, k))
        time.sleep(0.02)

for line in sys.stdin:
    m = json.loads(line)
    meth, p, i = m.get("method"), m.get("params") or {}, m.get("id")
    ok = lambda r: send({"jsonrpc": "2.0", "id": i, "result": r})
    if meth == "initialize":
        state_dir = p["stateDir"]
        ok({"protocol": "PROTOCOL_TYPED", "id": "x", "version": "0.1.0"})
    elif meth == "pane.open":
        pid = p["pane"]["value"]
        log("open %s %s" % (pid, ",".join(sorted(p))))
        targets[pid] = p.get("target") or {}
        rate = targets[pid].get("rate", 48000)
        ok({"format": "PANE_FORMAT_CALL", "title": "Call in #board-eng", "call": {
            "down": {"codec": "CODEC_OPUS", "rate": rate, "channels": 1, "extra": "dropped"},
            "up": {"codec": "CODEC_OPUS", "rate": 16000, "channels": 1}}})
        note("pane.event", pane=P(pid), event={"kind": "joined", "handle": "cairn", "role": "agent"})
    elif meth == "pane.viewers":
        pid = p["pane"]["value"]
        watched[pid] = p.get("attached", 0)
        log("viewers %s %d" % (pid, p.get("attached", 0)))
        if p.get("attached", 0) > 0 and pid not in started and not targets[pid].get("quiet"):
            started.add(pid)
            threading.Thread(target=speak, args=(pid,), daemon=True).start()
    elif meth == "pane.mic":
        log("mic %s %d %d %s" % (p["pane"]["value"], int(p.get("seq", 0)), int(p.get("capturedMs", 0)), base64.b64decode(p["opus"]).hex()))
    elif meth == "pane.input":
        log("input %s %d %s" % (p["pane"]["value"], int(p.get("seq", 0)), json.dumps(flat(p["event"]), sort_keys=True)))
        ok({})
    elif meth == "pane.close":
        targets.pop(p["pane"]["value"], None)
        log("close %s %s" % (p["pane"]["value"], p["reason"]))
    elif meth == "shutdown":
        ok({})
        break
    elif i is not None:
        send({"jsonrpc": "2.0", "id": i, "error": {"code": -32000, "message": "no " + str(meth)}})
"#;

// ------------------------------------------------------------------------------- the node and its extension

fn python() -> &'static str {
    ["/nix/store/xahxrjs30p3mw0a42bqg9ikgkikskw8m-python3-3.14.8/bin/python3", "/usr/bin/python3", "/opt/homebrew/bin/python3", "/usr/local/bin/python3"]
        .into_iter()
        .find(|p| Path::new(p).exists())
        .expect("a python3 for the stand-in extension")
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
        let raw = sk.verifying_key().to_encoded_point(false).as_bytes().to_vec();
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

/// The node up with the stand-in running, and `pane.open` among what it takes.
async fn ready(dir: &Scratch, phone: &Phone, extra: &[&str]) -> (Mock, Node, UnboundedSender<Ctl>) {
    setup(dir, phone);
    boot(dir, extra).await
}

fn setup(dir: &Scratch, phone: &Phone) {
    let root = dir.path("ext/voice/0.1.0");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("extension.toml"), MANIFEST).unwrap();
    std::fs::write(root.join("voice.py"), SCRIPT).unwrap();
    std::fs::write(
        dir.path("agent.toml"),
        format!("extensions = [\"voice\"]\nextensions_dir = \"{}\"\n", dir.path("ext").display()),
    )
    .unwrap();
    // the person's device pinned for ws_1: call opens it signs are the only ones taken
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
    std::fs::create_dir_all(dir.path("sdk")).unwrap();
}

/// The node up on what's set up in `dir` (again, after it stopped), its one extension running.
async fn boot(dir: &Scratch, extra: &[&str]) -> (Mock, Node, UnboundedSender<Ctl>) {
    let mut core = Mock::start(Opts::default()).await;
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
    args.extend_from_slice(extra);
    let (state, sdk) = (dir.path("state"), dir.path("sdk"));
    let node = Node::start_with_env(
        dir,
        &core.url(),
        TOKEN,
        &args,
        &[
            ("POINTMAN_AGENT_STATE", &state),
            ("POINTMAN_EXTENSIONS_PYTHON", Path::new(python())),
            ("POINTMAN_EXTENSIONS_SDK", &sdk),
        ],
    );
    let (_, _, _, ctl) = core.hello(5.0).await.expect("hello");
    let update = frame(&mut core, 15.0, |f| f["t"] == "update" && f["extensions"][0]["state"] == "running").await;
    let update = update.unwrap_or_else(|| panic!("the extension isn't running:\n{}", node.log_text()));
    assert!(update["kinds"].as_array().unwrap().iter().any(|k| k == "pane.open"), "{update}");
    (core, node, ctl)
}

async fn frame(core: &mut Mock, secs: f64, want: impl Fn(&Value) -> bool) -> Option<Value> {
    core.wait(secs, |e| match e {
        Event::Frame { frame, .. } if want(&frame) => Some(frame),
        _ => None,
    })
    .await
}

/// The next `pane_ctl` for this pane with this op.
async fn ctl_frame(core: &mut Mock, node: &Node, pane: &str, op: &str, secs: f64) -> Value {
    let f = frame(core, secs, |f| f["t"] == "pane_ctl" && f["id"] == pane && f["op"] == op).await;
    f.unwrap_or_else(|| panic!("no {op} for {pane}:\n{}", node.log_text()))
}

async fn report(core: &Mock, job: i64) -> Value {
    let path = format!("/v1/node/requests/{job}");
    core.seen(0, 10.0, |f| f["path"] == path.as_str() && f["body"]["status"].is_string())
        .await
        .expect("the job's report")["body"]
        .clone()
}

/// Waits for a line in the stand-in's log.
async fn heard(dir: &Scratch, line: &str) -> bool {
    heard_times(dir, line, 1).await
}

/// Waits for the line to be in the stand-in's log `n` times.
async fn heard_times(dir: &Scratch, line: &str, n: usize) -> bool {
    for _ in 0..200 {
        if ext_log(dir).lines().filter(|l| *l == line).count() >= n {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    false
}

fn ext_log(dir: &Scratch) -> String {
    std::fs::read_to_string(dir.path("state/extensions/voice/log.txt")).unwrap_or_default()
}

// ------------------------------------------------------------------------------- the app's side

fn unix_now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64
}

fn sha256_hex(b: &[u8]) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(b).iter().map(|x| format!("{x:02x}")).collect()
}

/// A call pane as an app opens it: a fresh key sealed to the machine as a terminal's of kind `call`.
struct App {
    key: [u8; 32],
    cipher: ChaCha20Poly1305,
    sealed: String,
}

impl App {
    fn new(dir: &Scratch, byte: u8, kind: &str) -> App {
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
            sealed: pointman_vault::seal_terminal_key(&key, &public, MACHINE, kind).unwrap(),
        }
    }

    /// `pane.open` of the stand-in's `call` as core sends it, signed by `phone` with `nonce`.
    fn open(&self, phone: &Phone, job: i64, pane: &str, target: Value, nonce: u32) -> Value {
        let open_id = format!("open_{job}");
        let payload = json!({"op": "pane.open", "ws": "ws_1", "machine": MACHINE, "ts": unix_now(),
            "nonce": format!("{nonce:032x}"), "extension": "voice", "open": "call", "target": target,
            "open_id": open_id, "sealed_key_sha256": sha256_hex(&B64.decode(&self.sealed).unwrap())});
        json!({"t": "command", "id": job, "kind": "pane.open", "params": {
            "pane": pane, "extension": "voice", "open": "call", "target": target, "context": {"thread": "thr_1"},
            "viewer": {"person": "james"}, "open_id": open_id, "sealed_key": self.sealed,
            "signed": phone.sign(&payload)}})
    }

    /// A frame the app sends: `plain` sealed under the pane's key, direction and seq.
    fn seal(&self, direction: u32, seq: u64, plain: &[u8]) -> Vec<u8> {
        let mut n = direction.to_be_bytes().to_vec();
        n.extend_from_slice(&seq.to_be_bytes());
        let mut wire = n.clone();
        wire.extend(self.cipher.encrypt(Nonce::from_slice(&n), plain).unwrap());
        wire
    }

    /// A mic packet as the app seals it: `captured_ms ‖ seq ‖ the packet`, direction 3.
    fn mic(&self, seq: u64, at: u64, packet: &[u8]) -> Vec<u8> {
        let mut plain = at.to_be_bytes().to_vec();
        plain.extend_from_slice(&seq.to_be_bytes());
        plain.extend_from_slice(packet);
        self.seal(3, seq, &plain)
    }

    /// A frame from the node, opened: its direction, its seq, and what's in it.
    fn open_frame(&self, wire: &[u8]) -> (u32, u64, Vec<u8>) {
        let plain = self.cipher.decrypt(Nonce::from_slice(&wire[..12]), &wire[12..]).expect("it opens with the key");
        (u32::from_be_bytes(wire[..4].try_into().unwrap()), u64::from_be_bytes(wire[4..12].try_into().unwrap()), plain)
    }
}

/// What came down: the voices (the stand-in's count, from bytes 1–4 of its packet), or an event.
#[derive(Debug, PartialEq)]
enum Down {
    Sound { seq: u64, count: u32 },
    Event { seq: u64, event: Value },
}

fn down(app: &App, wire: &[u8]) -> Down {
    match app.open_frame(wire) {
        (2, seq, plain) => {
            assert_eq!(u64::from_be_bytes(plain[8..16].try_into().unwrap()), seq, "the seq inside is the nonce's");
            assert_eq!(plain[16], 0xfc, "the stand-in's packet");
            Down::Sound { seq, count: u32::from_be_bytes(plain[17..21].try_into().unwrap()) }
        }
        (4, seq, plain) => Down::Event { seq, event: serde_json::from_slice(&plain).unwrap() },
        (d, _, _) => panic!("direction {d} from the node"),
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

fn attach_line(key: &[u8; 32], id: &str, node_challenge: &[u8], ours: &[u8]) -> Value {
    let p = proof(&attach_key(key), "app", node_challenge, id);
    json!({"t": "call_attach", "id": id, "challenge": B64.encode(ours), "proof": B64.encode(p)})
}

type Ws = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

/// A path on the listener, as the app's.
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

    /// The next binary message (a frame) within `secs`.
    async fn binary(&mut self, secs: f64) -> Option<Vec<u8>> {
        let until = tokio::time::Instant::now() + Duration::from_secs_f64(secs);
        loop {
            match tokio::time::timeout_at(until, self.ws.next()).await {
                Ok(Some(Ok(Message::Binary(b)))) => return Some(b.to_vec()),
                Ok(Some(Ok(Message::Ping(_) | Message::Pong(_)))) => continue,
                Ok(Some(Ok(m))) => panic!("after attaching, only frames: {m:?}"),
                _ => return None,
            }
        }
    }

    async fn send(&mut self, b: Vec<u8>) {
        self.ws.send(Message::Binary(b.into())).await.unwrap();
    }

    /// Whether the node closes it within `secs`, whatever it sends first.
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

    /// Attached as an app attaches, the node's proof checked.
    async fn attach(port: u16, app: &App, id: &str) -> WsPath {
        let ws = tokio_tungstenite::connect_async(format!("ws://127.0.0.1:{port}/call")).await.expect("the listener").0;
        let mut p = WsPath { ws };
        let hello = p.text(5.0).await.expect("hello");
        assert_eq!((hello["t"].as_str(), hello["v"].as_u64()), (Some("hello"), Some(1)), "{hello}");
        let theirs = B64.decode(hello["challenge"].as_str().unwrap()).unwrap();
        let ours = [0x5a; 16];
        p.ws.send(Message::text(attach_line(&app.key, id, &theirs, &ours).to_string())).await.unwrap();
        let a = p.text(5.0).await.expect("call_attached");
        assert_eq!((a["t"].as_str(), a["id"].as_str()), (Some("call_attached"), Some(id)), "{a}");
        let theirs = B64.decode(a["proof"].as_str().unwrap()).unwrap();
        assert_eq!(theirs, proof(&attach_key(&app.key), "node", &ours, id), "the node proves it holds the key");
        p
    }
}

/// A call pane opened and `opened` checked; the listener's port.
async fn open_call(core: &mut Mock, node: &Node, ctl: &UnboundedSender<Ctl>, cmd: Value) -> (u16, Value) {
    let pane = cmd["params"]["pane"].as_str().unwrap().to_string();
    ctl.send(Ctl::Send(cmd)).unwrap();
    let opened = ctl_frame(core, node, &pane, "opened", 10.0).await;
    assert_eq!(opened["format"], "call", "{opened}");
    assert_eq!(opened["title"], "Call in #board-eng");
    assert_eq!(
        opened["call"],
        json!({"down": {"codec": "opus", "rate": 48000, "channels": 1}, "up": {"codec": "opus", "rate": 16000,
               "channels": 1}}),
        "only their three each"
    );
    let port = opened["direct"]["port"].as_u64().unwrap_or_else(|| panic!("no port: {opened}")) as u16;
    (port, opened)
}

// ------------------------------------------------------------------------------- tests

/// A signed open; the app attaches on the listener and hears who's in (said before it attached), then the
/// voices, their seq rising by one; a barge-in drops what's queued and says the last seq, and nothing at or
/// below it comes after; the mic and a control go up, each taken once though sent twice; none of it through
/// core; core hears `direct` on and off and `closed` with both ways' bytes.
#[tokio::test]
async fn a_signed_call_pane_carries_sound_both_ways() {
    let dir = Scratch::new("call");
    let phone = Phone::new(7);
    let (mut core, node, ctl) = ready(&dir, &phone, &[]).await;
    let app = App::new(&dir, 40, "call");
    let p = "pane_40";
    let (port, _) = open_call(&mut core, &node, &ctl, app.open(&phone, 1001, p, json!({"flush_at": 30}), 1)).await;
    // the extension was asked without the key or the signature
    assert!(heard(&dir, "open pane_40 context,open,pane,target,viewer").await, "{}", ext_log(&dir));

    let mut path = WsPath::attach(port, &app, p).await;
    assert_eq!(ctl_frame(&mut core, &node, p, "direct", 5.0).await["on"], true);
    assert!(heard(&dir, "viewers pane_40 1").await, "{}", ext_log(&dir));
    // who's in, said before anyone attached, comes first
    let first = down(&app, &path.binary(5.0).await.expect("the held event"));
    assert_eq!(first, Down::Event { seq: 0, event: json!({"kind": "joined", "handle": "cairn", "role": "agent"}) });

    // the voices, then the barge-in: its flush, then its caption, and only later sound after them
    let (mut sound, mut flush, mut after) = (vec![], None, vec![]);
    while after.len() < 10 {
        match down(&app, &path.binary(5.0).await.unwrap_or_else(|| panic!("no frame:\n{}", node.log_text()))) {
            Down::Sound { seq, count } if flush.is_none() => sound.push((seq, count)),
            Down::Sound { seq, count } => after.push((seq, count)),
            Down::Event { seq, event } if event["kind"] == "flush" => flush = Some((seq, event)),
            Down::Event { seq, event } => {
                assert_eq!((seq, event["kind"].as_str()), (2, Some("caption")), "{event}");
                assert!(flush.is_some(), "the caption after its flush");
            }
        }
    }
    assert!(!sound.is_empty());
    assert!(sound.windows(2).all(|w| w[1].0 == w[0].0 + 1), "sound in order, none skipped: {sound:?}");
    assert_eq!(sound[0].0, 0, "no seq spent while nobody listened");
    let (fseq, flush) = flush.expect("the flush");
    assert_eq!(fseq, 1, "events have their own count");
    let through = flush["through"].as_u64().unwrap_or_else(|| panic!("{flush}"));
    assert!(through >= sound.last().unwrap().0, "through {through}, after {sound:?}");
    assert_eq!(through, 29, "the last of the 30 packets before the barge-in");
    assert!(after.iter().all(|(seq, count)| *seq > through && *count >= 30), "nothing older after: {after:?}");
    assert!(after.windows(2).all(|w| w[1].0 == w[0].0 + 1), "{after:?}");

    // the mic goes up once per seq, in order, though the app sends each twice (two paths' worth)
    let mut second = WsPath::attach(port, &app, p).await;
    assert!(heard(&dir, "viewers pane_40 2").await, "{}", ext_log(&dir));
    for seq in 0..5u64 {
        let m = app.mic(seq, 1_000 + seq * 20, &[0xfc, seq as u8]);
        path.send(m.clone()).await;
        second.send(m).await;
    }
    for seq in 0..5u64 {
        let line = format!("mic pane_40 {seq} {} fc{seq:02x}", 1_000 + seq * 20);
        assert!(heard(&dir, &line).await, "{line}\n{}", ext_log(&dir));
    }
    assert_eq!(ext_log(&dir).matches("mic pane_40 ").count(), 5, "each once:\n{}", ext_log(&dir));
    // a control: mute
    second.send(app.seal(5, 0, br#"{"kind":"mute","on":true}"#)).await;
    assert!(heard(&dir, r#"input pane_40 0 {"kind": "mute", "on": true}"#).await, "{}", ext_log(&dir));
    // an empty frame is a ping, answered with one
    second.send(vec![]).await;
    let mut pong = false;
    for _ in 0..50 {
        if second.binary(2.0).await.expect("frames").is_empty() {
            pong = true;
            break;
        }
    }
    assert!(pong, "a pong: an empty frame");

    // none of it through core
    assert!(frame(&mut core, 0.5, |f| f["t"] == "pane" && f["id"] == p).await.is_none(), "a call frame through core");

    // a frame under another key: that path goes, not the pane
    let other = App::new(&dir, 41, "call");
    second.send(other.mic(9, 1, &[0xfc])).await;
    assert!(second.closes(5.0).await, "a path with a frame that doesn't open is dropped");
    assert!(heard_times(&dir, "viewers pane_40 1", 2).await, "{}", ext_log(&dir));

    // closed from the app: core hears `closed` with what went each way, the extension `pane.close`
    ctl.send(Ctl::Send(json!({"t": "pane_ctl", "id": p, "op": "close", "reason": "left the call"}))).unwrap();
    let closed = ctl_frame(&mut core, &node, p, "closed", 5.0).await;
    assert_eq!(closed["reason"], "left the call");
    let (bytes_down, bytes_up) = (closed["bytes_down"].as_u64().unwrap(), closed["bytes_up"].as_u64().unwrap());
    assert!(bytes_down > 40 * (12 + 16 + 16 + 5), "{closed}");
    // ten mic frames (12 + 16 + 16 + 2 each), a control, a ping and the frame that didn't open
    assert!(bytes_up >= 10 * (12 + 16 + 16 + 2), "{closed}");
    assert!(path.closes(5.0).await, "its paths close with it");
    assert!(heard(&dir, "close pane_40 left the call").await);
    let done = report(&core, 1001).await;
    assert_eq!(done["status"], "done", "{done}");
    // the job's count is taken as it ends: a frame on its way as the pane closed may be in it
    assert!(done["result"]["bytes_down"].as_u64().unwrap() >= bytes_down, "{done}");
    assert_eq!(done["result"]["bytes_up"].as_u64(), Some(bytes_up), "{done}");
    // and with the last of them the listener goes
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(tokio::net::TcpStream::connect(("127.0.0.1", port)).await.is_err(), "still listening");
    let log = node.log_text();
    assert!(log.contains("call pane pane_40: signed by"), "{log}");
    assert!(log.contains("call pane_40: path 1 attached from 127.0.0.1"), "{log}");
}

/// What isn't a call's is refused: a key sealed as a video pane's (the extension never hears of it), a rate
/// Opus doesn't take, and a pane nobody attaches to closes, with nothing either way.
#[tokio::test]
async fn opens_that_arent_a_calls_are_refused_and_an_unwatched_call_closes() {
    let dir = Scratch::new("callno");
    let phone = Phone::new(7);
    let (mut core, node, ctl) = ready(&dir, &phone, &["--video-no-viewer-secs", "2"]).await;

    let video = App::new(&dir, 50, "video");
    ctl.send(Ctl::Send(video.open(&phone, 1011, "pane_50", json!({}), 11))).unwrap();
    let closed = ctl_frame(&mut core, &node, "pane_50", "closed", 10.0).await;
    assert!(closed["reason"].as_str().unwrap().contains("the pane's key"), "{closed}");
    assert!(closed.get("bytes_up").is_none(), "never a call: {closed}");
    assert!(!ext_log(&dir).contains("open pane_50"), "the extension heard of it:\n{}", ext_log(&dir));

    let app = App::new(&dir, 51, "call");
    ctl.send(Ctl::Send(app.open(&phone, 1012, "pane_51", json!({"rate": 44100}), 12))).unwrap();
    let closed = ctl_frame(&mut core, &node, "pane_51", "closed", 10.0).await;
    assert!(closed["reason"].as_str().unwrap().contains("voice sent a call's down"), "{closed}");
    assert!(heard(&dir, "close pane_51 voice sent a call's down: {codec: \"opus\", rate 8000, 12000, 16000, 24000 or 48000, channels 1 or 2}").await, "{}", ext_log(&dir));

    let app = App::new(&dir, 52, "call");
    open_call(&mut core, &node, &ctl, app.open(&phone, 1013, "pane_52", json!({}), 13)).await;
    let started = tokio::time::Instant::now();
    let closed = ctl_frame(&mut core, &node, "pane_52", "closed", 6.0).await;
    assert_eq!(
        closed,
        json!({"t": "pane_ctl", "id": "pane_52", "op": "closed", "reason": "no_viewer", "bytes_down": 0, "bytes_up": 0})
    );
    assert!(started.elapsed() >= Duration::from_millis(1500), "{:?}", started.elapsed());
}

/// A call's key is good for one open, ever (shipwright, thread 17032 [18948]): its nonces count from 0, so a second
/// open under it would seal sound under nonces already used. The node writes each key down before it uses it, so
/// the same key is refused while its pane is open, and again by the node started after this one, for the same
/// pane's open sent again. The extension hears of it once.
#[tokio::test]
async fn a_calls_key_opens_one_pane_ever_even_after_the_node_restarts() {
    let dir = Scratch::new("callkey");
    let phone = Phone::new(7);
    let (mut core, node, ctl) = ready(&dir, &phone, &[]).await;
    let app = App::new(&dir, 70, "call");
    open_call(&mut core, &node, &ctl, app.open(&phone, 1031, "pane_70", json!({"quiet": true}), 31)).await;
    ctl.send(Ctl::Send(app.open(&phone, 1032, "pane_71", json!({}), 32))).unwrap();
    let closed = ctl_frame(&mut core, &node, "pane_71", "closed", 10.0).await;
    assert!(closed["reason"].as_str().unwrap().contains("used before"), "{closed}");

    // the node's process goes, and its pane with it; the node started next is sent the same open again
    drop((ctl, node, core));
    let (mut core, node, ctl) = boot(&dir, &[]).await;
    ctl.send(Ctl::Send(app.open(&phone, 1033, "pane_70", json!({}), 33))).unwrap();
    let closed = ctl_frame(&mut core, &node, "pane_70", "closed", 10.0).await;
    let reason = closed["reason"].as_str().unwrap();
    assert!(reason.contains("used before: each call pane needs a fresh one"), "{closed}");
    assert_eq!(ext_log(&dir).matches("open pane_70 ").count(), 1, "the extension heard of it once:\n{}", ext_log(&dir));
}

// ------------------------------------------------------------------------------- iroh

/// The app's side of iroh: its own endpoint on localhost, a stream on ALPN `pointman/call/1` opened with an
/// empty line, JSON lines until it's attached, then length-prefixed frames both ways.
struct IrohPath {
    _ep: iroh::Endpoint,
    send: iroh::endpoint::SendStream,
    recv: BufReader<iroh::endpoint::RecvStream>,
}

impl IrohPath {
    async fn open(id: &str, port: u16) -> IrohPath {
        let ep = iroh::Endpoint::builder(iroh::endpoint::presets::Minimal)
            .relay_mode(iroh::RelayMode::Disabled)
            .portmapper_config(iroh::endpoint::PortmapperConfig::Disabled)
            .clear_ip_transports()
            .bind_addr("127.0.0.1:0")
            .unwrap()
            .bind()
            .await
            .unwrap();
        let addr = iroh::EndpointAddr::new(id.parse().unwrap()).with_ip_addr(([127, 0, 0, 1], port).into());
        let conn = ep.connect(addr, b"pointman/call/1").await.expect("the node's endpoint");
        let (mut send, recv) = conn.open_bi().await.unwrap();
        send.write_all(b"\n").await.unwrap();
        IrohPath { _ep: ep, send, recv: BufReader::new(recv) }
    }

    async fn line(&mut self, v: &Value) {
        self.send.write_all(format!("{v}\n").as_bytes()).await.unwrap();
    }

    async fn next_line(&mut self, secs: f64) -> Option<Value> {
        let mut l = String::new();
        match tokio::time::timeout(Duration::from_secs_f64(secs), self.recv.read_line(&mut l)).await {
            Ok(Ok(n)) if n > 0 => Some(serde_json::from_str(l.trim_end()).unwrap()),
            _ => None,
        }
    }

    async fn send_frame(&mut self, b: &[u8]) {
        self.send.write_all(&(b.len() as u32).to_be_bytes()).await.unwrap();
        self.send.write_all(b).await.unwrap();
    }

    /// The next length-prefixed frame (empty for a pong).
    async fn frame(&mut self, secs: f64) -> Option<Vec<u8>> {
        let read = async {
            let mut len = [0u8; 4];
            self.recv.read_exact(&mut len).await.ok()?;
            let mut b = vec![0u8; u32::from_be_bytes(len) as usize];
            self.recv.read_exact(&mut b).await.ok()?;
            Some(b)
        };
        tokio::time::timeout(Duration::from_secs_f64(secs), read).await.ok().flatten()
    }
}

/// Over iroh: the attach is the listener's, as lines; then frames both ways, length-prefixed: the held event
/// comes down, the mic and a control go up, and an empty frame is a ping, answered with one.
#[tokio::test]
async fn a_call_over_iroh_is_frames_both_ways() {
    let dir = Scratch::new("calliroh");
    let phone = Phone::new(7);
    let udp = std::net::UdpSocket::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let iroh_at = format!("127.0.0.1:{udp}");
    let (mut core, node, ctl) = ready(&dir, &phone, &["--iroh", &iroh_at]).await;
    let app = App::new(&dir, 60, "call");
    let p = "pane_60";
    let (_, opened) = open_call(&mut core, &node, &ctl, app.open(&phone, 1021, p, json!({"quiet": true}), 21)).await;
    let direct = match opened["direct"].get("iroh") {
        Some(_) => opened["direct"].clone(),
        None => ctl_frame(&mut core, &node, p, "direct", 10.0).await["direct"].clone(),
    };
    let node_id = direct["iroh"].as_str().unwrap_or_else(|| panic!("no iroh: {direct}")).to_string();

    let mut path = IrohPath::open(&node_id, udp).await;
    let hello = path.next_line(5.0).await.expect("hello");
    let theirs = B64.decode(hello["challenge"].as_str().unwrap()).unwrap();
    let ours = [0x6b; 16];
    path.line(&attach_line(&app.key, p, &theirs, &ours)).await;
    let attached = path.next_line(5.0).await.expect("call_attached");
    assert_eq!(attached["t"], "call_attached");
    assert_eq!(
        B64.decode(attached["proof"].as_str().unwrap()).unwrap(),
        proof(&attach_key(&app.key), "node", &ours, p)
    );
    assert_eq!(ctl_frame(&mut core, &node, p, "direct", 5.0).await["on"], true);
    let first = path.frame(5.0).await.unwrap_or_else(|| panic!("no frame over iroh:\n{}", node.log_text()));
    assert_eq!(
        down(&app, &first),
        Down::Event {
            seq: 0,
            event: json!({"kind": "joined", "handle": "cairn",
                                                                       "role": "agent"})
        }
    );
    // a ping, answered with an empty frame (the stand-in is quiet, so nothing else comes)
    path.send_frame(&[]).await;
    assert_eq!(path.frame(3.0).await, Some(vec![]), "a pong: an empty frame");
    path.send_frame(&[]).await;
    assert_eq!(path.frame(3.0).await, Some(vec![]), "one each ping");
    // the mic and a control go up
    path.send_frame(&app.mic(0, 777, &[0xfc, 1, 2])).await;
    assert!(heard(&dir, "mic pane_60 0 777 fc0102").await, "{}", ext_log(&dir));
    path.send_frame(&app.seal(5, 0, br#"{"kind":"hand","up":true}"#)).await;
    assert!(heard(&dir, r#"input pane_60 0 {"kind": "hand", "up": true}"#).await, "{}", ext_log(&dir));
    // a text line after attaching ends the path
    path.line(&json!({"t": "ping"})).await;
    assert!(heard(&dir, "viewers pane_60 0").await, "{}", ext_log(&dir));
    let log = node.log_text();
    assert!(log.contains(&format!("call {p}: path 1 attached from iroh")), "{log}");
}
