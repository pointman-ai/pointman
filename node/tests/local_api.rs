//! The node's local API (MB-730; docs/dev/node-local.md), end to end: the real binary against a mock core. It is up
//! from the node's start, with no terminal open; a pinned device attaches with its key and asks for the node's
//! state; and none of it needs core.

mod mock;

use std::time::Duration;

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use futures_util::{SinkExt, StreamExt};
use mock::{Mock, Node, Opts, Scratch, TOKEN};
use p256::ecdsa::signature::Signer;
use p256::ecdsa::{Signature, SigningKey};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tokio_tungstenite::tungstenite::Message;

const MACHINE: &str = "testbox";

type Client = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

/// A device as the apps make it: a P-256 key and its fingerprint.
fn device() -> (SigningKey, String, String) {
    let sk = SigningKey::from_slice(&[11u8; 32]).unwrap();
    let key = B64.encode(sk.verifying_key().to_encoded_point(false).as_bytes());
    let h = Sha256::digest(B64.decode(&key).unwrap());
    let hex: String = h[..8].iter().map(|b| format!("{:02X}", b)).collect();
    let fp = hex.as_bytes().chunks(4).map(|c| String::from_utf8_lossy(c).into_owned()).collect::<Vec<_>>().join("-");
    (sk, key, fp)
}

fn node(dir: &Scratch, core: &Mock, port: u16, key: &str, fp: &str) -> Node {
    let allow = dir.path("allow.toml");
    std::fs::write(
        &allow,
        format!(
            "workspace = \"ws_1\"\n[[devices]]\nname = \"the Mac\"\nkey = {key:?}\nfingerprint = {fp:?}\nhandle = \"james\"\nadded = 0\n"
        ),
    )
    .unwrap();
    let (secret, allow) = (dir.path("secret.key").to_string_lossy().into_owned(), allow.to_string_lossy().into_owned());
    let listen = format!("127.0.0.1:{port}");
    Node::start(
        dir,
        &core.url(),
        TOKEN,
        &["--kinds", "node_ping", "--machine", MACHINE, "--key-file", &secret, "--allow-file", &allow, "--direct-listen", &listen],
    )
}

async fn hear(c: &mut Client, secs: f64) -> Option<Value> {
    loop {
        match tokio::time::timeout(Duration::from_secs_f64(secs), c.next()).await {
            Ok(Some(Ok(Message::Text(t)))) => return serde_json::from_str(t.as_str()).ok(),
            Ok(Some(Ok(_))) => continue,
            _ => return None,
        }
    }
}

/// Connects to /local, retrying while the node starts.
async fn connect(port: u16) -> Client {
    for _ in 0..100 {
        if let Ok((c, _)) = tokio_tungstenite::connect_async(format!("ws://127.0.0.1:{port}/local")).await {
            return c;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("nothing listens on 127.0.0.1:{port}/local");
}

async fn attach(port: u16, sk: &SigningKey, fp: &str) -> Client {
    let mut c = connect(port).await;
    let hello = hear(&mut c, 5.0).await.expect("a hello");
    assert_eq!((hello["t"].as_str(), hello["machine"].as_str()), (Some("hello"), Some(MACHINE)));
    let app = B64.encode([5u8; 16]);
    // the payload is the node's, the workspace's, both challenges
    let payload = format!("pointman-local-attach-v1\n{MACHINE}\nws_1\n{}\n{app}", hello["challenge"].as_str().unwrap());
    let sig: Signature = sk.sign(format!("pointman-sig-v1\n{payload}").as_bytes());
    let line = json!({"t": "local_attach", "device": fp, "challenge": app, "signature": B64.encode(sig.to_bytes())});
    c.send(Message::text(line.to_string())).await.unwrap();
    let got = hear(&mut c, 5.0).await.expect("an answer");
    assert_eq!(got["t"], "local_attached", "{got}");
    c
}

async fn state(c: &mut Client, id: i64) -> Value {
    c.send(Message::text(json!({"t": "req", "id": id, "op": "node.state"}).to_string())).await.unwrap();
    let got = hear(c, 5.0).await.expect("the state");
    assert_eq!((got["t"].as_str(), got["ok"].as_bool()), (Some("res"), Some(true)), "{got}");
    got["state"].clone()
}

#[tokio::test]
async fn the_local_api_is_up_with_no_terminal_open_and_tells_the_nodes_state() {
    let dir = Scratch::new("lapi");
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let mut core = Mock::start(Opts::default()).await;
    let (sk, key, fp) = device();
    let _node = node(&dir, &core, port, &key, &fp);
    core.hello(5.0).await.expect("the node's hello");
    let mut c = attach(port, &sk, &fp).await;
    let s = state(&mut c, 1).await;
    assert_eq!(s["machine"], MACHINE);
    assert_eq!(s["core"]["up"], true);
    assert!(s["version"].as_str().is_some() && s["sessions"].is_array() && s["extensions"].is_array(), "{s}");
}

#[tokio::test]
async fn a_watcher_is_told_when_the_stream_to_core_drops() {
    let dir = Scratch::new("lapi-drop");
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let mut core = Mock::start(Opts::default()).await;
    let (sk, key, fp) = device();
    let _node = node(&dir, &core, port, &key, &fp);
    let (_, _, _, ctl) = core.hello(5.0).await.expect("the node's hello");
    let mut c = attach(port, &sk, &fp).await;
    c.send(Message::text(json!({"t": "req", "id": 1, "op": "node.watch"}).to_string())).await.unwrap();
    assert_eq!(hear(&mut c, 5.0).await.unwrap()["state"]["core"]["up"], true);
    ctl.send(mock::Ctl::Close).unwrap();
    let mut down = false;
    for _ in 0..10 {
        if let Some(e) = hear(&mut c, 1.0).await {
            if e["t"] == "event" && e["state"]["core"]["up"] == false {
                down = true;
                break;
            }
        }
    }
    assert!(down, "the watcher never heard the stream drop");
}

/// A node whose core is nowhere: a pinned device still attaches (no core to ask) and is told, truthfully, that
/// the node's link to core is down.
#[tokio::test]
async fn it_works_with_core_unreachable_and_says_so() {
    let dir = Scratch::new("lapi-nocore");
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let dead = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let (sk, key, fp) = device();
    let allow = dir.path("allow.toml");
    std::fs::write(
        &allow,
        format!("workspace = \"ws_1\"\n[[devices]]\nname = \"the Mac\"\nkey = {key:?}\nfingerprint = {fp:?}\nhandle = \"james\"\nadded = 0\n"),
    )
    .unwrap();
    let (secret, allow) = (dir.path("secret.key").to_string_lossy().into_owned(), allow.to_string_lossy().into_owned());
    let listen = format!("127.0.0.1:{port}");
    let _node = Node::start(
        &dir,
        &format!("http://127.0.0.1:{dead}"),
        TOKEN,
        &["--kinds", "node_ping", "--machine", MACHINE, "--key-file", &secret, "--allow-file", &allow, "--direct-listen", &listen],
    );
    let mut c = attach(port, &sk, &fp).await;
    let s = state(&mut c, 1).await;
    assert_eq!((s["machine"].as_str(), s["core"]["up"].as_bool()), (Some(MACHINE), Some(false)), "{s}");
}

/// What This Mac's row costs now: an attach, and a `node.state` round trip over the loopback. (Before: core's
/// GET /nodes at 250-400 ms p50 from this Mac, MB-730 step 1.) A debug build; the numbers print with --nocapture.
#[tokio::test]
async fn the_state_is_milliseconds_not_a_core_round_trip() {
    let dir = Scratch::new("lapi-speed");
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let mut core = Mock::start(Opts::default()).await;
    let (sk, key, fp) = device();
    let _node = node(&dir, &core, port, &key, &fp);
    core.hello(5.0).await.expect("the node's hello");
    let _first = attach(port, &sk, &fp).await; // the first waits for the node's listener to come up
    let t = std::time::Instant::now();
    let mut c = attach(port, &sk, &fp).await;
    let attach_ms = t.elapsed().as_secs_f64() * 1000.0;
    let mut ms = Vec::new();
    for i in 0..200 {
        let t = std::time::Instant::now();
        state(&mut c, i).await;
        ms.push(t.elapsed().as_secs_f64() * 1000.0);
    }
    ms.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let (p50, p95) = (ms[ms.len() / 2], ms[ms.len() * 95 / 100]);
    eprintln!("local API: attach {attach_ms:.1} ms (connect, hello, signature, answer); node.state p50 {p50:.2} ms p95 {p95:.2} ms over 200");
    assert!(p50 < 25.0, "p50 {p50} ms");
}
