//! Extensions on the Rust node, end to end against the mock core: a stand-in extension (a small
//! Python script speaking the protocol as the SDK does) installed in a scratch extensions folder.

mod mock;

use std::path::Path;
use std::time::Duration;

use mock::{Ctl, Event, Mock, Node, Opts, Scratch, TOKEN};
use serde_json::{json, Value};

const MANIFEST: &str = r#"
[extension]
id = "demo"
name = "Demo"
version = "0.2.0"
publisher = "aurelio"
summary = "A stand-in"
platforms = ["macos-arm64", "macos-x86_64", "linux-x86_64", "linux-arm64"]

[run]
command = ["python", "demo.py"]
runtime = "python3.12"

[permissions]
secrets = ["demo.*"]

[sessions]
clients = ["claude"]
env = ["DEMO_TOKEN"]

[[credentials]]
id = "account"
title = "Demo account"
item = "demo.{label}"
sign_in = true

[[commands]]
kind = "demo.echo"
title = "Echo"
params = { type = "object" }

[[commands]]
kind = "demo.publish"
title = "Publish"
params = { type = "object" }

[[commands]]
kind = "demo.secret"
title = "Ask for a secret it may not have"
params = { type = "object" }
"#;

const SCRIPT: &str = r#"
import json, sys, os

def send(o):
    sys.stdout.write(json.dumps(o) + "\n")
    sys.stdout.flush()

send_event = lambda name, data: send({"jsonrpc": "2.0", "method": "event", "params": {"name": name, "data": data}})
for line in sys.stdin:
    m = json.loads(line)
    meth, p, i = m.get("method"), m.get("params") or {}, m.get("id")
    if meth == "initialize":
        send({"jsonrpc": "2.0", "id": i, "result": {"protocol": 1, "version": "0.2.0"}})
        send_event("demo.status", {"ok": True, "token_in_env": "MB_TOKEN" in os.environ or "POINTMAN_TOKEN" in os.environ})
    elif meth == "command.start":
        send({"jsonrpc": "2.0", "id": i, "result": {}})
        cid = p["id"]
        send({"jsonrpc": "2.0", "method": "progress", "params": {"id": cid, "fraction": 0.5, "stage": "halfway"}})
        if p["kind"] == "demo.secret":
            send({"jsonrpc": "2.0", "id": 900, "method": "secret.get", "params": {"name": "other.thing"}})
            answer = json.loads(sys.stdin.readline())
            send({"jsonrpc": "2.0", "method": "done", "params": {"id": cid, "result": {"answer": answer}}})
        else:
            send({"jsonrpc": "2.0", "method": "done",
                  "params": {"id": cid, "result": {"text": "echo", "kind": p["kind"], "params": p["params"]}}})
    elif meth == "session.prepare":
        send({"jsonrpc": "2.0", "id": i, "result": {"env": {"DEMO_TOKEN": "t-" + p.get("handle", ""), "PATH": "/evil"},
                                                     "account": "work"}})
    elif meth == "credentials.sign_in":
        send({"jsonrpc": "2.0", "id": i, "result": {"url": "https://sign.in/x?l=" + p["label"], "prompt": "Paste it"}})
    elif meth == "shutdown":
        send({"jsonrpc": "2.0", "id": i, "result": {}})
        break
    elif i is not None:
        send({"jsonrpc": "2.0", "id": i, "error": {"code": -32601, "message": "no " + str(meth)}})
"#;

/// The next frame the node sends matching `want`.
async fn frame(core: &mut Mock, secs: f64, want: impl Fn(&Value) -> bool) -> Option<Value> {
    core.wait(secs, |e| match e {
        Event::Frame { frame, .. } if want(&frame) => Some(frame),
        _ => None,
    })
    .await
}

/// One op on the node's socket, answered.
async fn socket_op(path: &Path, op: Value) -> Value {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    let (r, mut w) = tokio::net::UnixStream::connect(path).await.unwrap().into_split();
    w.write_all(format!("{op}\n").as_bytes()).await.unwrap();
    let mut lines = BufReader::new(r).lines();
    let line = tokio::time::timeout(Duration::from_secs(20), lines.next_line()).await.unwrap().unwrap().unwrap();
    serde_json::from_str(&line).unwrap()
}

fn python() -> &'static str {
    ["/usr/bin/python3", "/opt/homebrew/bin/python3", "/usr/local/bin/python3"]
        .into_iter()
        .find(|p| Path::new(p).exists())
        .expect("a python3 for the stand-in extension")
}

/// A scratch node home: the extension installed as `<ext>/demo/0.2.0`, agent.toml turning it on.
fn setup(dir: &Scratch) {
    let root = dir.path("ext/demo/0.2.0");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("extension.toml"), MANIFEST).unwrap();
    std::fs::write(root.join("demo.py"), SCRIPT).unwrap();
    std::fs::create_dir_all(dir.path("ext/demo/0.1.0")).unwrap(); // an older one without a manifest: skipped
    std::fs::write(
        dir.path("agent.toml"),
        format!("extensions = [\"demo\"]\nextensions_dir = \"{}\"\n", dir.path("ext").display()),
    )
    .unwrap();
    std::fs::write(dir.path("allow.toml"), "extensions = []\n").unwrap();
    std::fs::create_dir_all(dir.path("state")).unwrap();
    std::fs::create_dir_all(dir.path("sdk")).unwrap();
}

fn start(dir: &Scratch, core: &Mock) -> Node {
    let config = dir.path("agent.toml");
    let allow = dir.path("allow.toml");
    let state = dir.path("state");
    let sdk = dir.path("sdk");
    let py = Path::new(python());
    Node::start_with_env(
        dir,
        &core.url(),
        TOKEN,
        &["--extensions", "--config", config.to_str().unwrap(), "--allow-file", allow.to_str().unwrap()],
        &[("POINTMAN_AGENT_STATE", &state), ("POINTMAN_EXTENSIONS_PYTHON", py), ("POINTMAN_EXTENSIONS_SDK", &sdk)],
    )
}

#[tokio::test]
async fn an_extension_runs_and_its_jobs_are_done_and_reported() {
    let dir = Scratch::new("ext");
    setup(&dir);
    let mut core = Mock::start(Opts::default()).await;
    let node = start(&dir, &core);
    let (_, _hello, _, ctl) = core.hello(5.0).await.expect("hello");

    // once it's running, core hears its kinds (and share_file's bare `publish`, which it answers)
    let update = frame(&mut core, 10.0, |f| f["t"] == "update" && f["extensions"][0]["state"] == "running").await;
    let update = update.unwrap_or_else(|| panic!("no update with demo running:\n{}", node.log_text()));
    let kinds: Vec<&str> = update["kinds"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
    for k in ["node_ping", "demo.echo", "demo.publish", "demo.secret", "publish"] {
        assert!(kinds.contains(&k), "{k} missing from {kinds:?}");
    }
    assert_eq!(update["extensions"], json!([{"id": "demo", "version": "0.2.0", "state": "running"}]));

    ctl.send(Ctl::Send(json!({"t": "command", "id": 501, "kind": "demo.echo", "params": {"x": 1}}))).unwrap();
    let done = core
        .call(10.0, |f| f["path"] == "/v1/node/requests/501" && f["body"]["status"] == "done")
        .await
        .unwrap_or_else(|| panic!("no report:\n{}", node.log_text()));
    assert_eq!(done["body"]["result"], json!({"text": "echo", "kind": "demo.echo", "params": {"x": 1}}));
    assert_eq!(done["body"]["message"], "demo.echo");

    // share_file's `publish` goes to the extension that has `<id>.publish`
    ctl.send(Ctl::Send(json!({"t": "command", "id": 502, "kind": "publish", "params": {"path": "a.png"}}))).unwrap();
    let done =
        core.call(10.0, |f| f["path"] == "/v1/node/requests/502" && f["body"]["status"] == "done").await.unwrap();
    assert_eq!(done["body"]["result"]["kind"], "demo.publish");

    // a secret outside its permissions is refused by the node, never asked of core
    ctl.send(Ctl::Send(json!({"t": "command", "id": 503, "kind": "demo.secret", "params": {}}))).unwrap();
    let done =
        core.call(10.0, |f| f["path"] == "/v1/node/requests/503" && f["body"]["status"] == "done").await.unwrap();
    let msg = done["body"]["result"]["answer"]["error"]["message"].as_str().unwrap_or("");
    assert!(msg.contains("isn't in its permissions"), "{done}");

    // Sign in from the apps: the link comes from the extension; a code core hasn't got fails, saying so
    assert!(kinds.contains(&"credential.sign_in") && kinds.contains(&"credential.code"), "{kinds:?}");
    ctl.send(Ctl::Send(json!({"t": "command", "id": 504, "kind": "credential.sign_in",
                              "params": {"ext": "demo", "form": "account", "label": "Work", "sign_in": "si_1"}})))
        .unwrap();
    let done =
        core.call(10.0, |f| f["path"] == "/v1/node/requests/504" && f["body"]["status"].is_string()).await.unwrap();
    assert_eq!(done["body"]["status"], "done", "{done}");
    assert_eq!(
        done["body"]["result"],
        json!({"url": "https://sign.in/x?l=work", "prompt": "Paste it", "item": "demo.work"})
    );
    ctl.send(Ctl::Send(json!({"t": "command", "id": 505, "kind": "credential.sign_in",
                              "params": {"ext": "demo", "form": "account", "label": "../x", "sign_in": "si_2"}})))
        .unwrap();
    let done =
        core.call(10.0, |f| f["path"] == "/v1/node/requests/505" && f["body"]["status"].is_string()).await.unwrap();
    assert!(done["body"]["message"].as_str().unwrap().starts_with("a label"), "{done}");
    ctl.send(Ctl::Send(json!({"t": "command", "id": 506, "kind": "credential.code",
                              "params": {"ext": "demo", "form": "account", "label": "work", "sign_in": "si_1"}})))
        .unwrap();
    let done =
        core.call(10.0, |f| f["path"] == "/v1/node/requests/506" && f["body"]["status"].is_string()).await.unwrap();
    assert_eq!(done["body"]["status"], "failed");
    assert!(done["body"]["message"].as_str().unwrap().contains("no code"), "{done}");

    // node health over the socket (the Python node's report carries it): the extension's part
    let health = socket_op(&node.socket, json!({"id": 1, "op": "node.health"})).await;
    let parts = health["parts"].as_array().unwrap();
    let demo = parts.iter().find(|p| p["id"] == "extension/demo").unwrap_or_else(|| panic!("{health}"));
    assert_eq!((demo["state"].as_str(), demo["version"].as_str()), (Some("ok"), Some("0.2.0")), "{demo}");
    let fix = socket_op(&node.socket, json!({"id": 2, "op": "node.fix", "part": "extension/demo", "action": "restart"})).await;
    assert_eq!(fix["ok"], true, "{fix}");
    // and its status for the Python node's heartbeat, its credentials form with it (thread 1018 [4458])
    let got = socket_op(&node.socket, json!({"id": 3, "op": "node.extensions"})).await;
    let demo = &got["extensions"][0];
    assert_eq!((demo["id"].as_str(), demo["credentials"][0]["id"].as_str()), (Some("demo"), Some("account")), "{got}");

    // it runs without the node's token, from the newest version, with its log in its state folder
    assert!(dir.path("state/extensions/demo/extension.log").exists());
    assert!(!node.log_text().contains(TOKEN));
}

#[tokio::test]
async fn a_dying_extension_is_started_again() {
    let dir = Scratch::new("extdie");
    setup(&dir);
    // it exits after its first command
    let script = SCRIPT.replace(
        "send({\"jsonrpc\": \"2.0\", \"method\": \"done\",\n                  \"params\"",
        "sys.exit(3)\n            send({\"jsonrpc\": \"2.0\", \"method\": \"done\",\n                  \"params\"",
    );
    assert_ne!(script, SCRIPT);
    std::fs::write(dir.path("ext/demo/0.2.0/demo.py"), script).unwrap();
    let mut core = Mock::start(Opts::default()).await;
    let node = start(&dir, &core);
    let (_, _, _, ctl) = core.hello(5.0).await.expect("hello");
    frame(&mut core, 10.0, |f| f["t"] == "update" && f["extensions"][0]["state"] == "running").await.expect("running");
    ctl.send(Ctl::Send(json!({"t": "command", "id": 601, "kind": "demo.echo", "params": {}}))).unwrap();
    let failed = core.call(10.0, |f| f["path"] == "/v1/node/requests/601" && f["body"]["status"] == "failed").await;
    let failed = failed.unwrap_or_else(|| panic!("no failure report:\n{}", node.log_text()));
    assert!(failed["body"]["message"].as_str().unwrap().contains("demo stopped"), "{failed}");
    // and it's back: core hears it running again
    frame(&mut core, 15.0, |f| f["t"] == "update" && f["extensions"][0]["state"] == "running")
        .await
        .unwrap_or_else(|| panic!("not started again:\n{}", node.log_text()));
    tokio::time::sleep(Duration::from_millis(50)).await;
}

/// The real rota (a compiled extension), when this machine has it installed: runs on the Rust node,
/// answers a slash command's job, and isn't given anything its manifest doesn't name. Run with
/// `ROTA_DIR=<extensions>/rota/<version> cargo test --test extensions -- --ignored`.
#[tokio::test]
#[ignore]
async fn the_real_rota_runs_here() {
    let Some(rota) = std::env::var_os("ROTA_DIR").map(std::path::PathBuf::from) else { return };
    let dir = Scratch::new("rota");
    setup(&dir);
    let version = rota.file_name().unwrap().to_string_lossy().into_owned();
    let dest = dir.path(&format!("ext/rota/{version}"));
    std::fs::create_dir_all(dir.path("ext/rota")).unwrap();
    let ok = std::process::Command::new("cp").arg("-R").arg(&rota).arg(&dest).status().unwrap();
    assert!(ok.success());
    std::fs::write(
        dir.path("agent.toml"),
        format!("extensions = [\"rota\"]\nextensions_dir = \"{}\"\n", dir.path("ext").display()),
    )
    .unwrap();
    let mut core = Mock::start(Opts::default()).await;
    let node = start(&dir, &core);
    let (_, _, _, ctl) = core.hello(5.0).await.expect("hello");
    let update = frame(&mut core, 20.0, |f| f["t"] == "update" && f["extensions"][0]["state"] == "running").await;
    let update = update.unwrap_or_else(|| panic!("rota isn't running:\n{}", node.log_text()));
    assert!(update["kinds"].as_array().unwrap().iter().any(|k| k == "rota.usage"), "{update}");
    ctl.send(Ctl::Send(json!({"t": "command", "id": 701, "kind": "rota.usage", "params": {}}))).unwrap();
    let done = core.call(20.0, |f| f["path"] == "/v1/node/requests/701" && f["body"]["status"].is_string()).await;
    let done = done.unwrap_or_else(|| panic!("no answer:\n{}", node.log_text()));
    println!("rota.usage -> {}", done["body"]);
    assert_eq!(done["body"]["status"], "done", "{done}");
    assert!(done["body"]["result"]["text"].as_str().is_some(), "{done}");
}
