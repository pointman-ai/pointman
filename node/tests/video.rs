//! Video panes on the node (docs/dev/video.md; #extensions "Cam", thread 11576), end to end against the mock
//! core: a stand-in extension (a small Python script speaking the pane RPC) with a `video` pane that sends
//! frames while it's watched, and the app's side here, which opens it as a device does (a fresh key sealed to
//! the machine, the open signed) and attaches on the listener or over iroh. Never a camera: the frames are
//! a few made-up bytes.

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
id = "demo"
name = "Demo"
version = "0.3.0"

[run]
command = ["python", "demo.py"]
runtime = "python3.12"

[[panes]]
id = "live"
title = "Camera"
format = "video"
opens = ["menu", "command"]
"#;

/// The stand-in: frames only while a path is attached and no hint paused it (as a camera's light would be), in
/// the mode the target says: `steady` (20 a second), `burst` (`count` frames of `size` bytes as fast as it can),
/// or `big` (two over 4 MiB, then steady). Each frame's JPEG says its number (`n=12;`). With `sound` in its
/// target, its video has audio, and it sends sound every 20 ms while watched and not turned off: made-up ADTS,
/// its count in bytes 4–7. What it hears goes to log.txt in its state folder.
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
    return {"id": pid}

def flat(ev):
    o = dict(ev.get("fields") or {})
    o["kind"] = ev["kind"]
    return o

state_dir, targets, watched, paused, muted, started = ".", {}, {}, {}, {}, set()

def log(line):
    with open(os.path.join(state_dir, "log.txt"), "a") as f:
        f.write(line + "\n")

def jpeg(n, size=64):
    body = ("n=%d;" % n).encode()
    return b"\xff\xd8" + body + b"x" * max(0, size - len(body) - 4) + b"\xff\xd9"

def frame(pid, n, size=64):
    note("pane.frame", pane=P(pid), capturedMs=str(int(time.time() * 1000)), width=1280, height=720,
         jpeg=base64.b64encode(jpeg(n, size)).decode())

def hear(pid):
    k = 0
    while pid in targets:
        if watched.get(pid, 0) > 0 and not muted.get(pid):
            adts = b"\xff\xf1\x50\x80" + struct.pack(">I", k) + b"\x1f\xfc"
            note("pane.audio", pane=P(pid), capturedMs=str(int(time.time() * 1000)), aac=base64.b64encode(adts).decode())
            k += 1
        time.sleep(0.02)

def run(pid):
    t, n = targets[pid], 0
    mode = t.get("mode", "steady")
    if mode == "burst":
        for n in range(t["count"]):
            frame(pid, n, t["size"])
            time.sleep(t.get("gap_ms", 0) / 1000)
        log("burst done %s" % pid)
        return
    if mode == "big":
        # apart, so the node takes each (it keeps only the newest)
        frame(pid, -1, (4 << 20) + 1)
        time.sleep(0.4)
        frame(pid, -2, (4 << 20) + 9)
        time.sleep(0.4)
    while pid in targets:
        if watched.get(pid, 0) > 0 and not paused.get(pid):
            frame(pid, n)
            n += 1
        time.sleep(0.05)

for line in sys.stdin:
    m = json.loads(line)
    meth, p, i = m.get("method"), m.get("params") or {}, m.get("id")
    ok = lambda r: send({"jsonrpc": "2.0", "id": i, "result": r})
    if meth == "initialize":
        state_dir = p["stateDir"]
        ok({"protocol": "PROTOCOL_TYPED", "id": "x", "version": "0.1.0"})
    elif meth == "pane.open":
        pid = p["pane"]["id"]
        log("open %s %s" % (pid, ",".join(sorted(p))))
        targets[pid] = p.get("target") or {}
        if targets[pid].get("codec"):
            ok({"format": "PANE_FORMAT_VIDEO", "title": "Test pattern", "video": {"codec": "CODEC_" + targets[pid]["codec"].upper(), "width": 1280,
                                                                       "height": 720, "fps": 15}})
        else:
            video = {"codec": "CODEC_MJPEG", "width": 1280, "height": 720, "fps": 15, "extra": "dropped"}
            if targets[pid].get("sound"):
                video["audio"] = {"codec": "CODEC_AAC", "rate": 48000, "channels": 1, "extra": "dropped"}
            answer = {"format": "PANE_FORMAT_VIDEO", "title": "Test pattern", "video": video}
            if targets[pid].get("control"):
                answer["control"] = True
            ok(answer)
    elif meth == "pane.viewers":
        pid = p["pane"]["id"]
        watched[pid] = p.get("attached", 0)
        log("viewers %s %d" % (pid, p.get("attached", 0)))
        if p.get("attached", 0) > 0 and pid not in started:
            started.add(pid)
            threading.Thread(target=run, args=(pid,), daemon=True).start()
            if targets[pid].get("sound"):
                threading.Thread(target=hear, args=(pid,), daemon=True).start()
    elif meth == "pane.control":
        import calendar
        u = p.get("until")
        u = calendar.timegm(time.strptime(u, "%Y-%m-%dT%H:%M:%SZ")) if u else None
        log("control %s %s %s %s" % (p["pane"]["id"], u, (p.get("by") or {}).get("name"), (p.get("device") or {}).get("name")))
        ok({})
    elif meth == "pane.input":
        ev = flat(p["event"])
        if ev.get("kind") == "hint" and "max_fps" in ev:
            paused[p["pane"]["id"]] = ev["max_fps"] == 0
        if ev.get("kind") == "hint" and "audio" in ev:
            muted[p["pane"]["id"]] = not ev["audio"]
        log("input %s %d %s" % (p["pane"]["id"], int(p.get("seq", 0)), json.dumps(ev, sort_keys=True)))
        if ev.get("kind") == "key" and ev.get("code") == 99:
            why = "key code 99 isn't one the pane knows"
            send({"jsonrpc": "2.0", "id": i, "error": {"code": -32000, "message": why}})
        else:
            ok({})
    elif meth == "pane.close":
        targets.pop(p["pane"]["id"], None)
        log("close %s %s" % (p["pane"]["id"], p["reason"]))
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
    let root = dir.path("ext/demo/0.3.0");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("extension.toml"), MANIFEST).unwrap();
    std::fs::write(root.join("demo.py"), SCRIPT).unwrap();
    std::fs::write(
        dir.path("agent.toml"),
        format!("extensions = [\"demo\"]\nextensions_dir = \"{}\"\n", dir.path("ext").display()),
    )
    .unwrap();
    // the person's device pinned for ws_1: video opens it signs are the only ones taken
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

/// The node up with the stand-in running, and `pane.open` among what it takes.
async fn ready(dir: &Scratch, phone: &Phone, extra: &[&str]) -> (Mock, Node, UnboundedSender<Ctl>) {
    ready_with(dir, phone, extra, Opts::default()).await
}

/// As [`ready`], with a core of these `opts`.
async fn ready_with(dir: &Scratch, phone: &Phone, extra: &[&str], opts: Opts) -> (Mock, Node, UnboundedSender<Ctl>) {
    setup(dir, phone);
    boot(dir, extra, opts).await
}

/// The node up on what's set up in `dir`, its one extension running.
async fn boot(dir: &Scratch, extra: &[&str], opts: Opts) -> (Mock, Node, UnboundedSender<Ctl>) {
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
            // the Pointman app counts as open while the node itself runs, so a pane can be controlled here
            ("POINTMAN_APP_PROCESS", Path::new("pointman")),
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
    for _ in 0..200 {
        let text = std::fs::read_to_string(dir.path("state/extensions/demo/log.txt")).unwrap_or_default();
        if text.lines().any(|l| l == line) {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    false
}

fn ext_log(dir: &Scratch) -> String {
    std::fs::read_to_string(dir.path("state/extensions/demo/log.txt")).unwrap_or_default()
}

// ------------------------------------------------------------------------------- the app's side

fn unix_now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64
}

fn sha256_hex(b: &[u8]) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(b).iter().map(|x| format!("{x:02x}")).collect()
}

/// A video pane as an app opens it: a fresh key sealed to the machine as a terminal's of kind `video`.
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
            sealed: pointman_vault::seal_terminal_key(&key, &public, MACHINE, "video").unwrap(),
        }
    }

    /// `pane.open` of the stand-in's `live` as core sends it, signed by `phone` with `nonce`; `edit` changes the
    /// payload first.
    fn open(&self, phone: &Phone, job: i64, pane: &str, target: Value, nonce: u32, edit: impl Fn(&mut Value)) -> Value {
        self.open_of("demo", phone, job, pane, target, nonce, edit)
    }

    /// The same for extension `ext`'s `live`.
    #[allow(clippy::too_many_arguments)]
    fn open_of(
        &self,
        ext: &str,
        phone: &Phone,
        job: i64,
        pane: &str,
        target: Value,
        nonce: u32,
        edit: impl Fn(&mut Value),
    ) -> Value {
        let open_id = format!("open_{job}");
        let mut payload = json!({"op": "pane.open", "ws": "ws_1", "machine": MACHINE, "ts": unix_now(),
            "nonce": format!("{nonce:032x}"), "extension": ext, "open": "live", "target": target,
            "open_id": open_id, "sealed_key_sha256": sha256_hex(&B64.decode(&self.sealed).unwrap())});
        edit(&mut payload);
        json!({"t": "command", "id": job, "kind": "pane.open", "params": {
            "pane": pane, "extension": ext, "open": "live", "target": target, "context": {"channel": "ch_1"},
            "viewer": {"person": "james"}, "open_id": open_id, "sealed_key": self.sealed, "signed": phone.sign(&payload)}})
    }

    /// Sound, opened: its seq (the nonce's, checked against the one inside), captured_ms, and the stand-in's
    /// count in it.
    fn open_sound(&self, wire: &[u8]) -> (u64, u64, u32) {
        assert_eq!(&wire[..4], &2u32.to_be_bytes(), "node to app, sound");
        let seq = u64::from_be_bytes(wire[4..12].try_into().unwrap());
        let plain = self.cipher.decrypt(Nonce::from_slice(&wire[..12]), &wire[12..]).expect("it opens with the key");
        assert_eq!(u64::from_be_bytes(plain[8..16].try_into().unwrap()), seq, "the seq inside is the nonce's");
        let aac = &plain[16..];
        assert_eq!(&aac[..2], &[0xff, 0xf1], "ADTS");
        (seq, u64::from_be_bytes(plain[..8].try_into().unwrap()), u32::from_be_bytes(aac[4..8].try_into().unwrap()))
    }

    /// A frame's header and JPEG, opened, its nonce's seq checked against the one inside.
    fn open_frame(&self, wire: &[u8]) -> (u64, u64, u16, u16, Vec<u8>) {
        assert!(wire.len() >= 12 + 20 + 16, "{} bytes", wire.len());
        assert_eq!(&wire[..4], &1u32.to_be_bytes(), "node to app");
        let seq = u64::from_be_bytes(wire[4..12].try_into().unwrap());
        let plain = self.cipher.decrypt(Nonce::from_slice(&wire[..12]), &wire[12..]).expect("it opens with the key");
        let captured = u64::from_be_bytes(plain[..8].try_into().unwrap());
        assert_eq!(u64::from_be_bytes(plain[8..16].try_into().unwrap()), seq, "the seq inside is the nonce's");
        let w = u16::from_be_bytes(plain[16..18].try_into().unwrap());
        let h = u16::from_be_bytes(plain[18..20].try_into().unwrap());
        (seq, captured, w, h, plain[20..].to_vec())
    }
}

fn attach_key(key: &[u8; 32]) -> [u8; 32] {
    let mut out = [0u8; 32];
    hkdf::Hkdf::<sha2::Sha256>::new(None, key).expand(b"pointman-video-attach-v1", &mut out).unwrap();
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

fn attach_line(key: &[u8; 32], id: &str, node_challenge: &[u8], ours: &[u8], t: &str) -> Value {
    let p = proof(&attach_key(key), "app", node_challenge, id);
    json!({"t": t, "id": id, "challenge": B64.encode(ours), "proof": B64.encode(p)})
}

type Ws = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

/// A path on the listener, as the app's.
struct WsPath {
    ws: Ws,
}

impl WsPath {
    async fn connect(port: u16) -> WsPath {
        let ws =
            tokio_tungstenite::connect_async(format!("ws://127.0.0.1:{port}/video")).await.expect("the listener").0;
        WsPath { ws }
    }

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

    async fn send(&mut self, v: &Value) {
        self.ws.send(Message::text(v.to_string())).await.unwrap();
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
        let mut p = WsPath::connect(port).await;
        let hello = p.text(5.0).await.expect("hello");
        assert_eq!((hello["t"].as_str(), hello["v"].as_u64()), (Some("hello"), Some(1)), "{hello}");
        let theirs = B64.decode(hello["challenge"].as_str().unwrap()).unwrap();
        let ours = [0x5a; 16];
        p.send(&attach_line(&app.key, id, &theirs, &ours, "video_attach")).await;
        let a = p.text(5.0).await.expect("video_attached");
        assert_eq!((a["t"].as_str(), a["id"].as_str()), (Some("video_attached"), Some(id)), "{a}");
        let theirs = B64.decode(a["proof"].as_str().unwrap()).unwrap();
        assert_eq!(theirs, proof(&attach_key(&app.key), "node", &ours, id), "the node proves it holds the key");
        p
    }
}

/// A video pane opened and `opened` checked; the listener's port.
async fn open_video(core: &mut Mock, node: &Node, ctl: &UnboundedSender<Ctl>, cmd: Value) -> (u16, Value) {
    let pane = cmd["params"]["pane"].as_str().unwrap().to_string();
    ctl.send(Ctl::Send(cmd)).unwrap();
    let opened = ctl_frame(core, node, &pane, "opened", 10.0).await;
    assert_eq!(opened["format"], "video", "{opened}");
    assert_eq!(opened["title"], "Test pattern");
    assert_eq!(opened["video"], json!({"codec": "mjpeg", "width": 1280, "height": 720, "fps": 15.0}), "only its four");
    let port = opened["direct"]["port"].as_u64().unwrap_or_else(|| panic!("no port: {opened}")) as u16;
    (port, opened)
}

// ------------------------------------------------------------------------------- tests

/// A signed open; the app attaches on the listener; frames come sealed, their seq rising, none through core;
/// the extension hears viewers and the app's hint; core hears `direct` on and off and `closed` with
/// `bytes_down`.
#[tokio::test]
async fn a_signed_video_pane_sends_its_frames_direct() {
    let dir = Scratch::new("vid");
    let phone = Phone::new(7);
    let (mut core, node, ctl) = ready(&dir, &phone, &[]).await;
    let app = App::new(&dir, 31);
    let (p, open) = ("pane_31", app.open(&phone, 901, "pane_31", json!({"mode": "steady"}), 1, |_| {}));
    let (port, _) = open_video(&mut core, &node, &ctl, open).await;
    // the extension was asked without the key or the signature
    assert!(heard(&dir, "open pane_31 context,open,pane,target,viewer").await, "{}", ext_log(&dir));

    let mut path = WsPath::attach(port, &app, p).await;
    assert_eq!(ctl_frame(&mut core, &node, p, "direct", 5.0).await["on"], true);
    assert!(heard(&dir, "viewers pane_31 1").await, "{}", ext_log(&dir));
    let mut last: Option<u64> = None;
    for _ in 0..10 {
        let wire = path.binary(5.0).await.unwrap_or_else(|| panic!("no frame:\n{}", node.log_text()));
        let (seq, captured, w, h, jpeg) = app.open_frame(&wire);
        assert!(last.is_none_or(|l| seq > l), "seq rises: {seq} after {last:?}");
        assert_eq!((w, h), (1280, 720));
        assert!(captured.abs_diff(unix_now() as u64 * 1000) < 10_000, "{captured}");
        assert!(jpeg.starts_with(&[0xff, 0xd8]) && jpeg.ends_with(&[0xff, 0xd9]));
        if last.is_none() {
            assert_eq!(seq, 0, "no seq spent while nobody watched");
        }
        last = Some(seq);
    }
    // none through core
    assert!(frame(&mut core, 0.5, |f| f["t"] == "pane" && f["id"] == p).await.is_none(), "a video frame through core");

    // the app's hint goes to the extension as pane.input; one out of range doesn't
    path.send(&json!({"t": "video_ctl", "id": p, "op": "hint", "max_fps": 5, "max_width": 640})).await;
    path.send(&json!({"t": "video_ctl", "id": p, "op": "hint", "max_fps": -3, "max_width": 640})).await;
    path.send(&json!({"t": "video_ctl", "id": p, "op": "hint", "max_fps": 0, "max_width": 0})).await;
    assert!(
        heard(&dir, r#"input pane_31 0 {"kind": "hint", "max_fps": 5, "max_width": 640}"#).await,
        "{}",
        ext_log(&dir)
    );
    assert!(
        heard(&dir, r#"input pane_31 1 {"kind": "hint", "max_fps": 0, "max_width": 0}"#).await,
        "{}",
        ext_log(&dir)
    );
    // paused (the stand-in honours it), then back
    path.send(&json!({"t": "video_ctl", "id": p, "op": "hint", "max_fps": 15, "max_width": 1280})).await;
    assert!(
        heard(&dir, r#"input pane_31 2 {"kind": "hint", "max_fps": 15, "max_width": 1280}"#).await,
        "{}",
        ext_log(&dir)
    );

    // a second path gets the same frames; dropping one leaves the other, and the extension hears each count
    let mut second = WsPath::attach(port, &app, p).await;
    assert!(heard(&dir, "viewers pane_31 2").await, "{}", ext_log(&dir));
    // the same frames, sealed once: the seqs each path gets overlap (the first may still have older ones queued)
    let (mut sa, mut sb) = (vec![], vec![]);
    for _ in 0..20 {
        sa.push(app.open_frame(&path.binary(5.0).await.unwrap()).0);
        sb.push(app.open_frame(&second.binary(5.0).await.unwrap()).0);
    }
    assert!(sb.iter().filter(|s| sa.contains(s)).count() >= 10, "the same frames on both: {sa:?} {sb:?}");
    drop(second);
    assert!(heard(&dir, "viewers pane_31 1").await);
    assert!(path.binary(5.0).await.is_some());

    // something on the path that isn't the app's: the path goes (not the pane)
    path.send(&json!({"t": "term", "id": p})).await;
    assert!(path.closes(5.0).await, "a path that says something else is dropped");
    assert_eq!(ctl_frame(&mut core, &node, p, "direct", 5.0).await["on"], false, "the last path gone");
    assert!(heard(&dir, "viewers pane_31 0").await);

    // closed from the app: core hears `closed` with what went direct, the extension `pane.close`
    let mut third = WsPath::attach(port, &app, p).await;
    assert!(third.binary(5.0).await.is_some());
    ctl.send(Ctl::Send(json!({"t": "pane_ctl", "id": p, "op": "close", "reason": "closed in the app"}))).unwrap();
    let closed = ctl_frame(&mut core, &node, p, "closed", 5.0).await;
    assert_eq!(closed["reason"], "closed in the app");
    let down = closed["bytes_down"].as_u64().unwrap();
    assert!(down > 12 * (12 + 20 + 16 + 64) as u64, "{closed}");
    assert!(third.closes(5.0).await, "its paths close with it");
    assert!(heard(&dir, "close pane_31 closed in the app").await);
    let done = report(&core, 901).await;
    assert_eq!(done["status"], "done", "{done}");
    assert_eq!(done["result"]["bytes_down"], down, "{done}");
    // and with the last of them the listener goes
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(tokio::net::TcpStream::connect(("127.0.0.1", port)).await.is_err(), "still listening");
    let log = node.log_text();
    assert!(log.contains("video pane pane_31: signed by"), "{log}");
    assert!(log.contains("video pane_31: path 1 attached from 127.0.0.1"), "{log}");
    assert!(!log.contains("n=3;"), "nothing of a frame is logged");
}

/// EXT-156: a video pane whose extension answers `control: true` says so in `opened`, so the apps offer Control from
/// it rather than from the extension's id; one whose extension doesn't say it, doesn't.
#[tokio::test]
async fn a_video_pane_its_extension_lets_people_control_says_so_in_opened() {
    let dir = Scratch::new("vidctl");
    let phone = Phone::new(9);
    let (mut core, node, ctl) = ready(&dir, &phone, &[]).await;
    let app = App::new(&dir, 41);
    let open = app.open(&phone, 921, "pane_51", json!({"mode": "steady", "control": true}), 21, |_| {});
    let (_, opened) = open_video(&mut core, &node, &ctl, open).await;
    assert_eq!(opened["control"], true, "{opened}");
    let other = App::new(&dir, 42); // each video pane has a key of its own
    let open = other.open(&phone, 922, "pane_52", json!({"mode": "steady"}), 22, |_| {});
    let (_, opened) = open_video(&mut core, &node, &ctl, open).await;
    assert!(opened.get("control").is_none(), "{opened}");
}

/// Remote control (docs/dev/panes.md, "Remote control"; EXT-58): a grant the person's device signed, for this pane
/// and within the hour, reaches the extension as `pane.control`, and core hears who controls the pane; control's
/// input then reaches the extension, though it's a video pane; a stop ends it. A grant that isn't right is refused,
/// with why, and the extension never hears of it.
#[tokio::test]
async fn a_signed_grant_lets_control_in_until_its_stopped() {
    let dir = Scratch::new("ctl");
    let phone = Phone::new(9);
    let (mut core, node, ctl) = ready(&dir, &phone, &[]).await;
    let app = App::new(&dir, 41);
    let p = "pane_41";
    open_video(&mut core, &node, &ctl, app.open(&phone, 911, p, json!({"mode": "steady"}), 1, |_| {})).await;
    let grant = |nonce: u32, edit: &dyn Fn(&mut Value)| {
        let mut payload = json!({"op": "pane.control", "ws": "ws_1", "machine": MACHINE, "ts": unix_now(),
            "nonce": format!("{nonce:032x}"), "extension": "demo", "pane": p, "until": unix_now() + 600});
        edit(&mut payload);
        json!({"t": "pane_ctl", "id": p, "op": "control", "signed": phone.sign(&payload)})
    };
    let pointer = |seq: u64| {
        json!({"t": "pane", "id": p, "seq": seq, "op": "input",
               "event": {"kind": "pointer", "x": 0.5, "y": 0.5, "phase": "down", "button": "left", "clicks": 1}})
    };
    ctl.send(Ctl::Send(pointer(0))).unwrap(); // no grant yet: dropped here

    let wrong: [(u32, &dyn Fn(&mut Value), &str); 4] = [
        (2, &|v| v["pane"] = json!("pane_9"), "(pane)"),
        (3, &|v| v["extension"] = json!("cam"), "(extension)"),
        (4, &|v| v["until"] = json!(unix_now() + 7200), "within the hour"),
        (5, &|v| v["until"] = json!(unix_now() - 1), "within the hour"),
    ];
    for (nonce, edit, says) in wrong {
        ctl.send(Ctl::Send(grant(nonce, edit))).unwrap();
        let said = ctl_frame(&mut core, &node, p, "controlled", 5.0).await;
        assert!(said["until"].is_null() && said["reason"].as_str().unwrap().contains(says), "{says}: {said}");
    }
    assert!(!ext_log(&dir).contains("control pane_41"), "{}", ext_log(&dir));

    ctl.send(Ctl::Send(grant(6, &|_| {}))).unwrap();
    let said = ctl_frame(&mut core, &node, p, "controlled", 5.0).await;
    assert_eq!(said["by"], json!({"person": "james", "device": "phone"}), "{said}");
    assert!(said["until"].as_i64().unwrap() > unix_now(), "{said}");
    let asked = format!("control pane_41 {} james phone", said["until"]);
    assert!(heard(&dir, &asked).await, "{}", ext_log(&dir));
    // the same grant again (its nonce seen): refused
    ctl.send(Ctl::Send(grant(6, &|_| {}))).unwrap();
    assert!(ctl_frame(&mut core, &node, p, "controlled", 5.0).await["until"].is_null());

    // control's input now reaches the extension
    ctl.send(Ctl::Send(pointer(1))).unwrap();
    let pointed =
        r#"input pane_41 1 {"button": "left", "clicks": 1, "kind": "pointer", "phase": "down", "x": 0.5, "y": 0.5}"#;
    assert!(heard(&dir, pointed).await, "{}", ext_log(&dir));
    // one the extension turns down (EXT-219): counted, and its why logged, since a video pane's app never hears it
    let key = json!({"t": "pane", "id": p, "seq": 3, "op": "input",
                     "event": {"kind": "key", "code": 99, "phase": "down"}});
    ctl.send(Ctl::Send(key)).unwrap();
    assert!(heard(&dir, r#"input pane_41 3 {"code": 99, "kind": "key", "phase": "down"}"#).await, "{}", ext_log(&dir));
    let refused = "demo refused control's input 3: key code 99 isn't one the pane knows";
    for _ in 0..50 {
        if node.log_text().contains(refused) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(node.log_text().contains(refused), "{}", node.log_text());

    // stopped: the extension and core hear it, and input stops again
    ctl.send(Ctl::Send(json!({"t": "pane_ctl", "id": p, "op": "control", "signed": null}))).unwrap();
    let said = ctl_frame(&mut core, &node, p, "controlled", 5.0).await;
    assert_eq!((said["until"].clone(), said["reason"].clone()), (Value::Null, json!("stopped")), "{said}");
    assert!(heard(&dir, "control pane_41 None james phone").await, "{}", ext_log(&dir));
    let ended = "pane pane_41: control by james ended: stopped; 2 inputs went to the extension, 1 refused (last: key \
                 code 99 isn't one the pane knows), 0 came with control off";
    assert!(node.log_text().contains(ended), "{}", node.log_text());
    ctl.send(Ctl::Send(pointer(4))).unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await;
    let log = ext_log(&dir);
    assert!(!log.contains("input pane_41 0 ") && !log.contains("input pane_41 4 "), "{log}");
    assert!(node.log_text().contains("pane pane_41: controlled by james from phone until"));
}

/// Opens that aren't the person's device's, or reuse a key, are refused before the extension hears of them;
/// attaches that don't prove the key, or aren't a video's, are closed without a word.
#[tokio::test]
async fn opens_and_attaches_that_dont_prove_the_key_are_refused() {
    let dir = Scratch::new("vidno");
    let phone = Phone::new(7);
    let (mut core, node, ctl) = ready(&dir, &phone, &[]).await;
    let app = App::new(&dir, 41);
    // unsigned
    let mut cmd = app.open(&phone, 911, "pane_41", json!({}), 11, |_| {});
    cmd["params"].as_object_mut().unwrap().remove("signed");
    ctl.send(Ctl::Send(cmd)).unwrap();
    let r = report(&core, 911).await;
    assert!(r["status"] == "failed" && r["message"].as_str().unwrap().contains("signs it"), "{r}");
    // without a key
    let mut cmd = app.open(&phone, 912, "pane_42", json!({}), 12, |_| {});
    cmd["params"]["sealed_key"] = json!(null);
    ctl.send(Ctl::Send(cmd)).unwrap();
    let r = report(&core, 912).await;
    assert!(r["status"] == "failed" && r["message"].as_str().unwrap().contains("sealed_key"), "{r}");
    // another device
    let stranger = Phone::new(8);
    ctl.send(Ctl::Send(app.open(&stranger, 913, "pane_43", json!({}), 13, |_| {}))).unwrap();
    assert_eq!(report(&core, 913).await["status"], "failed");
    // signed for another target, extension, open id or key than core asks for
    for (job, field, value) in [
        (914, "target", json!({"device": "1"})),
        (915, "extension", json!("other")),
        (916, "open_id", json!("open_x")),
        (917, "sealed_key_sha256", json!(sha256_hex(b"another"))),
        (918, "op", json!("terminal.open")),
    ] {
        let cmd = app.open(&phone, job, &format!("pane_{job}"), json!({}), job as u32, |p| p[field] = value.clone());
        ctl.send(Ctl::Send(cmd)).unwrap();
        let r = report(&core, job).await;
        assert_eq!(r["status"], "failed", "{field}: {r}");
    }
    // a key sealed for a terminal doesn't open a video pane
    let public = pointman_vault::MachineKey::load(&dir.path("secret.key")).unwrap().public_key();
    let mut shellish = App::new(&dir, 42);
    shellish.sealed = pointman_vault::seal_terminal_key(&shellish.key, &public, MACHINE, "shell").unwrap();
    ctl.send(Ctl::Send(shellish.open(&phone, 919, "pane_919", json!({}), 919, |_| {}))).unwrap();
    let r = report(&core, 919).await;
    assert!(r["status"] == "failed" && r["message"].as_str().unwrap().contains("the pane's key"), "{r}");
    // none of them reached the extension, not even as a close
    assert!(!ext_log(&dir).lines().any(|l| l.starts_with("open ") || l.starts_with("close ")), "{}", ext_log(&dir));

    // a good one, then the same key again (another nonce): refused, a key opens one pane ever
    let (port, _) = open_video(&mut core, &node, &ctl, app.open(&phone, 920, "pane_44", json!({}), 20, |_| {})).await;
    ctl.send(Ctl::Send(app.open(&phone, 921, "pane_45", json!({}), 21, |_| {}))).unwrap();
    let r = report(&core, 921).await;
    assert!(r["status"] == "failed" && r["message"].as_str().unwrap().contains("used before"), "{r}");
    // the same signed open again (its nonce seen)
    let again = app.open(&phone, 922, "pane_46", json!({}), 20, |_| {});
    ctl.send(Ctl::Send(again)).unwrap();
    assert_eq!(report(&core, 922).await["status"], "failed");

    // attaches: a proof under another key, a terminal's attach on /video, a pane that isn't open here
    for (key, id, t) in [
        ([9u8; 32], "pane_44", "video_attach"),
        (app.key, "pane_44", "term_attach"),
        (app.key, "pane_47", "video_attach"),
    ] {
        let mut p = WsPath::connect(port).await;
        let hello = p.text(5.0).await.expect("hello");
        let theirs = B64.decode(hello["challenge"].as_str().unwrap()).unwrap();
        p.send(&attach_line(&key, id, &theirs, &[1; 16], t)).await;
        assert!(p.text(3.0).await.is_none(), "{t} {id}: nothing said");
        assert!(p.closes(3.0).await, "{t} {id}: closed");
    }
    // the right one still attaches
    let mut p = WsPath::attach(port, &app, "pane_44").await;
    assert!(p.binary(5.0).await.is_some());
    // a web page can't reach it, nor another path
    let mut req = tokio_tungstenite::tungstenite::client::IntoClientRequest::into_client_request(format!(
        "ws://127.0.0.1:{port}/video"
    ))
    .unwrap();
    req.headers_mut().insert("origin", "https://example.com".parse().unwrap());
    assert!(tokio_tungstenite::connect_async(req).await.is_err(), "a web page");
    assert!(tokio_tungstenite::connect_async(format!("ws://127.0.0.1:{port}/other")).await.is_err());
}

/// A path whose reader is slow gets the newest frame, not a queue: frames the node sealed meanwhile are
/// skipped on that path (its one pending frame replaced), and the last one sent arrives.
#[tokio::test]
async fn newest_wins_when_the_reader_is_slow() {
    let dir = Scratch::new("vidslow");
    let phone = Phone::new(7);
    let (mut core, node, ctl) = ready(&dir, &phone, &[]).await;
    let app = App::new(&dir, 51);
    // apart enough that the node seals each, so what's skipped is the path's doing
    let target = json!({"mode": "burst", "count": 60, "size": 1 << 20, "gap_ms": 50});
    let (port, _) = open_video(&mut core, &node, &ctl, app.open(&phone, 931, "pane_51", target, 31, |_| {})).await;
    let mut path = WsPath::attach(port, &app, "pane_51").await;
    // the extension sends 60 frames of 1 MiB in 3 s while the app reads nothing
    assert!(heard(&dir, "burst done pane_51").await, "{}", ext_log(&dir));
    tokio::time::sleep(Duration::from_secs(1)).await;
    let (mut seqs, mut ns, mut bytes) = (vec![], vec![], 0);
    while let Some(wire) = path.binary(2.0).await {
        bytes += wire.len();
        let (seq, _, _, _, jpeg) = app.open_frame(&wire);
        seqs.push(seq);
        let n = String::from_utf8_lossy(&jpeg[2..20]).split(';').next().unwrap().to_string();
        ns.push(n.trim_start_matches("n=").parse::<u64>().unwrap());
    }
    assert_eq!(seqs.first(), Some(&0), "the first goes at once: {seqs:?}");
    assert!(seqs.windows(2).all(|w| w[0] < w[1]), "rising: {seqs:?}");
    assert_eq!(ns.last(), Some(&59), "the newest arrives last: {ns:?}");
    assert!(ns.len() < 30, "a slow reader skips frames rather than queueing all 60: got {ns:?}");
    assert!(seqs.windows(2).any(|w| w[1] > w[0] + 1), "sealed frames were skipped on the path: {seqs:?}");
    // what core hears went down is what arrived
    ctl.send(Ctl::Send(json!({"t": "pane_ctl", "id": "pane_51", "op": "close", "reason": "done"}))).unwrap();
    let closed = ctl_frame(&mut core, &node, "pane_51", "closed", 5.0).await;
    assert_eq!(closed["bytes_down"], bytes, "{closed}");
}

/// No path attached for the time it's given: the pane closes as `no_viewer`, from the open and again once the
/// last path goes.
#[tokio::test]
async fn a_pane_nobody_watches_closes() {
    let dir = Scratch::new("vidalone");
    let phone = Phone::new(7);
    let (mut core, node, ctl) = ready(&dir, &phone, &["--video-no-viewer-secs", "2"]).await;
    let app = App::new(&dir, 61);
    open_video(&mut core, &node, &ctl, app.open(&phone, 941, "pane_61", json!({}), 41, |_| {})).await;
    let started = tokio::time::Instant::now();
    let closed = ctl_frame(&mut core, &node, "pane_61", "closed", 6.0).await;
    assert_eq!(
        closed,
        json!({"t": "pane_ctl", "id": "pane_61", "op": "closed", "reason": "no_viewer", "bytes_down": 0})
    );
    assert!(started.elapsed() >= Duration::from_millis(1500), "{:?}", started.elapsed());
    assert!(heard(&dir, "close pane_61 no_viewer").await, "{}", ext_log(&dir));

    // watched for a while, then left: it stays while watched, and goes 2 s after the last path does
    let app = App::new(&dir, 62);
    let (port, _) = open_video(&mut core, &node, &ctl, app.open(&phone, 942, "pane_62", json!({}), 42, |_| {})).await;
    let mut path = WsPath::attach(port, &app, "pane_62").await;
    let until = tokio::time::Instant::now() + Duration::from_secs(4);
    while tokio::time::Instant::now() < until {
        assert!(path.binary(2.0).await.is_some(), "frames while watched");
    }
    assert!(
        frame(&mut core, 0.1, |f| f["op"] == "closed" && f["id"] == "pane_62").await.is_none(),
        "closed while watched"
    );
    drop(path);
    let left = tokio::time::Instant::now();
    let closed = ctl_frame(&mut core, &node, "pane_62", "closed", 6.0).await;
    assert_eq!(closed["reason"], "no_viewer");
    assert!(closed["bytes_down"].as_u64().unwrap() > 0, "{closed}");
    assert!(left.elapsed() >= Duration::from_millis(1500), "{:?}", left.elapsed());
}

/// A frame over 4 MiB from the extension is dropped and said once; the frames after it go.
#[tokio::test]
async fn frames_over_4_mib_are_dropped_and_said_once() {
    let dir = Scratch::new("vidbig");
    let phone = Phone::new(7);
    let (mut core, node, ctl) = ready(&dir, &phone, &[]).await;
    let app = App::new(&dir, 71);
    let (port, _) =
        open_video(&mut core, &node, &ctl, app.open(&phone, 951, "pane_71", json!({"mode": "big"}), 51, |_| {})).await;
    let mut path = WsPath::attach(port, &app, "pane_71").await;
    let wire = path.binary(5.0).await.expect("the frames after it");
    let (seq, _, _, _, jpeg) = app.open_frame(&wire);
    assert_eq!(&jpeg[2..6], b"n=0;", "the big ones never went");
    assert_eq!(seq, 0, "and spent no seq");
    tokio::time::sleep(Duration::from_millis(300)).await;
    let log = node.log_text();
    assert_eq!(log.matches("frames over 4 MiB are dropped").count(), 1, "{log}");
}

/// The node's stream drops for a moment while a path is attached: frames go on direct meanwhile, and once
/// it's back core hears the pane is still direct, straight after the resume (vidcore, thread 11576 [11672]).
#[tokio::test]
async fn a_watched_pane_is_direct_again_after_a_drop() {
    let dir = Scratch::new("vidresume");
    let phone = Phone::new(7);
    let opts = Opts { pane_resume: Some(60.0), ..Opts::default() };
    let (mut core, node, ctl) = ready_with(&dir, &phone, &[], opts).await;
    let app = App::new(&dir, 91);
    let p = "pane_91";
    let (port, _) = open_video(&mut core, &node, &ctl, app.open(&phone, 971, p, json!({}), 71, |_| {})).await;
    let mut path = WsPath::attach(port, &app, p).await;
    assert_eq!(ctl_frame(&mut core, &node, p, "direct", 5.0).await["on"], true);

    ctl.send(Ctl::Close).unwrap();
    let seq = |wire: Vec<u8>| app.open_frame(&wire).0;
    let before = seq(path.binary(5.0).await.expect("frames while the stream's down"));
    let (_, _, _, _ctl) = core.hello(10.0).await.expect("the node comes back");
    let resume = frame(&mut core, 10.0, |f| f["t"] == "pane_ctl").await.expect("the resume");
    assert_eq!(resume["op"], "resume", "{resume}");
    assert_eq!(resume["panes"][0]["id"], p, "{resume}");
    let next = frame(&mut core, 5.0, |f| f["t"] == "pane_ctl").await.expect("direct after the resume");
    assert_eq!(next, json!({"t": "pane_ctl", "id": p, "op": "direct", "on": true}));
    assert!(seq(path.binary(5.0).await.expect("frames go on")) > before);
}

/// Sound beside the pictures (James, thread 11576 [11837]): `opened` says the pane's audio; sound comes on the
/// same path, direction 2, its own seq rising by one, in order, nothing skipped; turned off for the only path,
/// none comes and the extension hears no path wants it; on again, it goes on with later seqs.
#[tokio::test]
async fn sound_goes_direct_in_order_beside_the_pictures() {
    let dir = Scratch::new("vidsound");
    let phone = Phone::new(7);
    let (mut core, node, ctl) = ready(&dir, &phone, &[]).await;
    let app = App::new(&dir, 101);
    let p = "pane_101";
    ctl.send(Ctl::Send(app.open(&phone, 981, p, json!({"sound": true}), 81, |_| {}))).unwrap();
    let opened = ctl_frame(&mut core, &node, p, "opened", 10.0).await;
    assert_eq!(opened["video"]["audio"], json!({"codec": "aac", "rate": 48000, "channels": 1}), "{opened}");
    let port = opened["direct"]["port"].as_u64().unwrap() as u16;
    let mut path = WsPath::attach(port, &app, p).await;
    let direction = |wire: &[u8]| u32::from_be_bytes(wire[..4].try_into().unwrap());

    // a second or so of both
    let (mut pictures, mut sound) = (0, vec![]);
    while sound.len() < 40 {
        let wire = path.binary(5.0).await.unwrap_or_else(|| panic!("no frames:\n{}", node.log_text()));
        match direction(&wire) {
            1 => {
                app.open_frame(&wire);
                pictures += 1;
            }
            2 => sound.push(app.open_sound(&wire)),
            d => panic!("direction {d}"),
        }
    }
    assert!(pictures > 0, "pictures too");
    let seqs: Vec<u64> = sound.iter().map(|s| s.0).collect();
    assert_eq!(seqs, (0..40).collect::<Vec<_>>(), "sound's own count, from 0, none skipped");
    assert!(sound.windows(2).all(|w| w[1].2 == w[0].2 + 1 && w[1].1 >= w[0].1), "in order: {sound:?}");

    // off: the extension hears no path wants sound, and none comes (pictures do)
    path.send(&json!({"t": "video_ctl", "id": p, "op": "hint", "audio": false})).await;
    assert!(heard(&dir, r#"input pane_101 0 {"audio": false, "kind": "hint"}"#).await, "{}", ext_log(&dir));
    let last = sound.last().unwrap().0;
    let settle = tokio::time::Instant::now() + Duration::from_millis(300);
    while tokio::time::Instant::now() < settle {
        path.binary(1.0).await;
    }
    let (mut quiet_pictures, until) = (0, tokio::time::Instant::now() + Duration::from_secs(1));
    while tokio::time::Instant::now() < until {
        let wire = path.binary(2.0).await.expect("pictures go on");
        assert_eq!(direction(&wire), 1, "sound after it was turned off");
        quiet_pictures += 1;
    }
    assert!(quiet_pictures > 5, "{quiet_pictures}");

    // on again: the extension hears it, and sound goes on with later seqs, in order again
    path.send(&json!({"t": "video_ctl", "id": p, "op": "hint", "audio": true})).await;
    assert!(heard(&dir, r#"input pane_101 1 {"audio": true, "kind": "hint"}"#).await, "{}", ext_log(&dir));
    let mut again = vec![];
    while again.len() < 10 {
        let wire = path.binary(5.0).await.expect("frames");
        if direction(&wire) == 2 {
            again.push(app.open_sound(&wire).0);
        }
    }
    assert!(again[0] > last, "{again:?} after {last}");
    assert!(again.windows(2).all(|w| w[1] == w[0] + 1), "{again:?}");

    // what went down counts sound and pictures alike
    ctl.send(Ctl::Send(json!({"t": "pane_ctl", "id": p, "op": "close", "reason": "done"}))).unwrap();
    let closed = ctl_frame(&mut core, &node, p, "closed", 5.0).await;
    assert!(closed["bytes_down"].as_u64().unwrap() > 50 * (12 + 16 + 16 + 10), "{closed}");
    let done = report(&core, 981).await;
    assert_eq!(done["result"]["sound_dropped"], 0, "{done}");
}

// ------------------------------------------------------------------------------- the real cam extension

/// A JPEG's width and height, from its first start-of-frame marker.
fn jpeg_size(j: &[u8]) -> Option<(u16, u16)> {
    let mut i = 2;
    while i + 9 < j.len() && j[i] == 0xff {
        let len = u16::from_be_bytes([j[i + 2], j[i + 3]]) as usize;
        if matches!(j[i + 1], 0xc0..=0xc3) {
            return Some((u16::from_be_bytes([j[i + 7], j[i + 8]]), u16::from_be_bytes([j[i + 5], j[i + 6]])));
        }
        i += 2 + len;
    }
    None
}

/// The pids of `name`s whose parent is `pid`.
fn children(pid: &str, name: &str) -> Vec<String> {
    let out = std::process::Command::new("pgrep").args(["-P", pid, name]).output().unwrap();
    String::from_utf8_lossy(&out.stdout).split_whitespace().map(str::to_string).collect()
}

/// pointman-ai/pointman-cam on this node with its test card (testsrc2, and a sine for sound), as patchbay asked
/// for before shipping (thread 11576 [11882]): a signed open; JPEGs of the size `opened` says, seq rising, on
/// the listener and over iroh; ADTS sound on direction 2 that stops when the app turns it off; and no ffmpeg
/// left once the pane closes. Run with `CAM_BIN=<a built cam> CAM_MANIFEST=<its extension.toml> cargo test
/// --test video -- --ignored the_cam_extension`.
#[tokio::test]
#[ignore]
async fn the_cam_extension_runs_here() {
    let (Some(bin), Some(manifest)) = (std::env::var_os("CAM_BIN"), std::env::var_os("CAM_MANIFEST")) else {
        return eprintln!("CAM_BIN and CAM_MANIFEST not set: skipped");
    };
    let dir = Scratch::new("vidcam");
    let phone = Phone::new(7);
    setup(&dir, &phone);
    let root = dir.path("ext/cam/0.1.0");
    std::fs::create_dir_all(root.join("bin")).unwrap();
    std::fs::copy(&manifest, root.join("extension.toml")).unwrap();
    std::fs::copy(&bin, root.join("bin/cam")).unwrap();
    std::fs::write(
        dir.path("agent.toml"),
        format!("extensions = [\"cam\"]\nextensions_dir = \"{}\"\n", dir.path("ext").display()),
    )
    .unwrap();
    let udp = std::net::UdpSocket::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let iroh_at = format!("127.0.0.1:{udp}");
    let (mut core, node, ctl) = boot(&dir, &["--iroh", &iroh_at], Opts::default()).await;
    let app = App::new(&dir, 111);
    let p = "pane_111";
    ctl.send(Ctl::Send(app.open_of("cam", &phone, 991, p, json!({"device": "test"}), 91, |_| {}))).unwrap();
    let opened = ctl_frame(&mut core, &node, p, "opened", 30.0).await;
    let video = &opened["video"];
    assert_eq!(video["codec"], "mjpeg", "{opened}");
    assert_eq!(video["audio"]["codec"], "aac", "the test card has sound: {opened}");
    let size = (video["width"].as_u64().unwrap() as u16, video["height"].as_u64().unwrap() as u16);
    let port = opened["direct"]["port"].as_u64().unwrap() as u16;
    let direction = |wire: &[u8]| u32::from_be_bytes(wire[..4].try_into().unwrap());
    let check = |wire: &[u8], last: &mut (Option<u64>, Option<u64>)| -> u32 {
        match direction(wire) {
            1 => {
                let (seq, _, w, h, jpeg) = app.open_frame(wire);
                assert!(last.0.is_none_or(|l| seq > l), "pictures' seq rises");
                last.0 = Some(seq);
                assert_eq!((w, h), size, "the header's size is opened's");
                assert!(jpeg.starts_with(&[0xff, 0xd8]) && jpeg.ends_with(&[0xff, 0xd9]), "a whole JPEG");
                assert_eq!(jpeg_size(&jpeg), Some(size), "the JPEG is the size opened says");
                1
            }
            2 => {
                let (seq, _, _) = app.open_sound(wire);
                assert!(last.1.is_none_or(|l| seq > l), "sound's seq rises");
                last.1 = Some(seq);
                2
            }
            d => panic!("direction {d}"),
        }
    };

    // the listener: pictures and sound (ffmpeg takes a moment to start)
    let mut path = WsPath::attach(port, &app, p).await;
    let (mut seen, mut last) = ((0, 0), (None, None));
    let until = tokio::time::Instant::now() + Duration::from_secs(20);
    while (seen.0 < 15 || seen.1 < 15) && tokio::time::Instant::now() < until {
        let Some(wire) = path.binary(5.0).await else { break };
        match check(&wire, &mut last) {
            1 => seen.0 += 1,
            _ => seen.1 += 1,
        }
    }
    assert!(seen.0 >= 15 && seen.1 >= 15, "pictures and sound on the listener: {seen:?}\n{}", node.log_text());
    let cam = std::process::Command::new("pgrep").args(["-f", &root.join("bin/cam").display().to_string()]).output();
    let cam = String::from_utf8_lossy(&cam.unwrap().stdout).split_whitespace().next().expect("cam runs").to_string();
    assert!(!children(&cam, "ffmpeg").is_empty(), "ffmpeg captures while it's watched");

    // over iroh too: where, from `opened` or the `direct` that says it once iroh is up (not the attach's `on`)
    let direct = match opened["direct"].get("iroh") {
        Some(_) => opened["direct"].clone(),
        None => {
            let said =
                frame(&mut core, 10.0, |f| f["op"] == "direct" && f["id"] == p && f["direct"]["iroh"].is_string());
            said.await.unwrap_or_else(|| panic!("iroh never said:\n{}", node.log_text()))["direct"].clone()
        }
    };
    let mut over = IrohPath::open(direct["iroh"].as_str().unwrap(), udp).await;
    let hello = over.next_line(5.0).await.expect("hello");
    let theirs = B64.decode(hello["challenge"].as_str().unwrap()).unwrap();
    over.line(&attach_line(&app.key, p, &theirs, &[0x6c; 16], "video_attach")).await;
    assert_eq!(over.next_line(5.0).await.expect("video_attached")["t"], "video_attached");
    let (mut iroh_seen, mut iroh_last) = ((0, 0), (None, None));
    while iroh_seen.0 < 10 || iroh_seen.1 < 10 {
        let wire = over.frame(5.0).await.unwrap_or_else(|| panic!("frames over iroh: {iroh_seen:?}"));
        if wire.is_empty() {
            continue;
        }
        match check(&wire, &mut iroh_last) {
            1 => iroh_seen.0 += 1,
            _ => iroh_seen.1 += 1,
        }
    }

    // sound off on both paths: cam hears no path wants it, and none comes (pictures do)
    over.line(&json!({"t": "video_ctl", "id": p, "op": "hint", "audio": false})).await;
    path.send(&json!({"t": "video_ctl", "id": p, "op": "hint", "audio": false})).await;
    let settle = tokio::time::Instant::now() + Duration::from_millis(800);
    while tokio::time::Instant::now() < settle {
        path.binary(0.5).await;
    }
    let (mut quiet, until) = (0, tokio::time::Instant::now() + Duration::from_secs(2));
    while tokio::time::Instant::now() < until {
        let wire = path.binary(2.0).await.expect("pictures go on");
        assert_eq!(direction(&wire), 1, "sound after both paths turned it off");
        quiet += 1;
    }
    assert!(quiet > 5, "{quiet}");

    // closed: cam's ffmpeg goes with it, so no camera stays open
    ctl.send(Ctl::Send(json!({"t": "pane_ctl", "id": p, "op": "close", "reason": "done"}))).unwrap();
    let closed = ctl_frame(&mut core, &node, p, "closed", 5.0).await;
    assert!(closed["bytes_down"].as_u64().unwrap() > 0, "{closed}");
    let mut left = children(&cam, "ffmpeg");
    for _ in 0..50 {
        if left.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
        left = children(&cam, "ffmpeg");
    }
    assert!(left.is_empty(), "ffmpeg still running under cam: {left:?}");
    assert!(path.closes(5.0).await, "the path closes with the pane");
}

// ------------------------------------------------------------------------------- iroh

/// The app's side of iroh: its own endpoint on localhost, a stream on ALPN `pointman/video/1` opened with an
/// empty line, JSON lines until it's attached, then length-prefixed frames.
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
        let conn = ep.connect(addr, b"pointman/video/1").await.expect("the node's endpoint");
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

/// Over iroh: the node's endpoint comes up with the first video pane (this node takes no terminals), `pane_ctl
/// direct` says where; the attach is the listener's, frames come length-prefixed, and a ping is answered with
/// an empty frame while the pane is paused.
#[tokio::test]
async fn a_path_over_iroh_carries_frames_and_answers_pings() {
    let dir = Scratch::new("vidiroh");
    let phone = Phone::new(7);
    let udp = std::net::UdpSocket::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let iroh_at = format!("127.0.0.1:{udp}");
    let (mut core, node, ctl) = ready(&dir, &phone, &["--iroh", &iroh_at]).await;
    let app = App::new(&dir, 81);
    let p = "pane_81";
    let (_, opened) = open_video(&mut core, &node, &ctl, app.open(&phone, 961, p, json!({}), 61, |_| {})).await;
    let direct = match opened["direct"].get("iroh") {
        Some(_) => opened["direct"].clone(),
        None => ctl_frame(&mut core, &node, p, "direct", 10.0).await["direct"].clone(),
    };
    let node_id = direct["iroh"].as_str().unwrap_or_else(|| panic!("no iroh: {direct}")).to_string();

    let mut path = IrohPath::open(&node_id, udp).await;
    let hello = path.next_line(5.0).await.expect("hello");
    let theirs = B64.decode(hello["challenge"].as_str().unwrap()).unwrap();
    let ours = [0x6b; 16];
    path.line(&attach_line(&app.key, p, &theirs, &ours, "video_attach")).await;
    let attached = path.next_line(5.0).await.expect("video_attached");
    assert_eq!(attached["t"], "video_attached");
    assert_eq!(
        B64.decode(attached["proof"].as_str().unwrap()).unwrap(),
        proof(&attach_key(&app.key), "node", &ours, p)
    );
    assert_eq!(ctl_frame(&mut core, &node, p, "direct", 5.0).await["on"], true);
    let mut last = None;
    for _ in 0..5 {
        let wire = path.frame(5.0).await.unwrap_or_else(|| panic!("no frame over iroh:\n{}", node.log_text()));
        let seq = app.open_frame(&wire).0;
        assert!(last.is_none_or(|l| seq > l));
        last = Some(seq);
    }
    // the pane paused: frames stop, and a ping is answered with an empty frame
    path.line(&json!({"t": "video_ctl", "id": p, "op": "hint", "max_fps": 0, "max_width": 0})).await;
    assert!(
        heard(&dir, r#"input pane_81 0 {"kind": "hint", "max_fps": 0, "max_width": 0}"#).await,
        "{}",
        ext_log(&dir)
    );
    while path.frame(0.5).await.is_some() {}
    path.line(&json!({"t": "ping"})).await;
    assert_eq!(path.frame(3.0).await, Some(vec![]), "a pong: an empty frame");
    path.line(&json!({"t": "ping"})).await;
    assert_eq!(path.frame(3.0).await, Some(vec![]), "one each ping");
    // resumed, frames go on, their seq still rising
    path.line(&json!({"t": "video_ctl", "id": p, "op": "hint", "max_fps": 15, "max_width": 1280})).await;
    let wire = path.frame(5.0).await.expect("frames again");
    assert!(app.open_frame(&wire).0 > last.unwrap());
    let log = node.log_text();
    assert!(log.contains(&format!("video {p}: path 1 attached from iroh")), "{log}");
}
