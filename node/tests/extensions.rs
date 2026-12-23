//! Extensions on the Rust node, end to end against the mock core: a stand-in extension (a small
//! Python script speaking the protocol as the SDK does) installed in a scratch extensions folder.

// Unix only for now: these drive the node through its Unix socket, signals and sh stand-ins (MB-359).
#![cfg(unix)]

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
harnesses = ["claude"]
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

[[commands]]
kind = "demo.posts"
title = "Post, then read posts back"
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
        send({"jsonrpc": "2.0", "id": i, "result": {"protocol": "PROTOCOL_TYPED", "id": "demo", "version": "0.2.0"}})
        send_event("demo.status", {"ok": True, "token_in_env": "MB_TOKEN" in os.environ or "POINTMAN_TOKEN" in os.environ,
                                   "settings": p.get("settings"), "config_dir": p.get("configDir")})
    elif meth == "command.start":
        send({"jsonrpc": "2.0", "id": i, "result": {}})
        cid = p["command"]
        send({"jsonrpc": "2.0", "method": "progress", "params": {"command": cid, "fraction": 0.5, "stage": "halfway"}})
        if p["kind"] == "demo.secret":
            send({"jsonrpc": "2.0", "id": 900, "method": "secret.get", "params": {"secret": {"name": "other.thing"}}})
            answer = json.loads(sys.stdin.readline())
            send({"jsonrpc": "2.0", "method": "done", "params": {"command": cid, "result": {"answer": answer}}})
        elif p["kind"] == "demo.posts":
            # a post through files.publish (unless told not to), the node methods the test names, then core.call for
            # each path it names
            asks = [("files.publish", {"body": {"project": {"slug": "demo"}, "asset": {"path": "a.txt"},
                                                "files": [{"role": "main", "sha256": "ab" * 32}],
                                                "post": {"channel_id": 5}}})][:1 if p["params"].get("post", True) else 0]
            asks += [(m, prm) for m, prm in p["params"].get("asks", [])]
            asks += [("core.call", {"method": c[0], "path": c[1], **({"body": c[2]} if len(c) > 2 else {})})
                     for c in p["params"]["calls"]]
            answers = []
            for n, (method, params) in enumerate(asks):
                send({"jsonrpc": "2.0", "id": 910 + n, "method": method, "params": params})
                answers.append(json.loads(sys.stdin.readline()))
            send({"jsonrpc": "2.0", "method": "done", "params": {"command": cid, "result": {"answers": answers}}})
        elif p["kind"] == "demo.change":
            # the events it's told to send, in order (EXT-23's keyed and plain ones)
            for data in p["params"].get("data", []):
                send_event(p["params"]["event"], data)
            send({"jsonrpc": "2.0", "method": "done", "params": {"command": cid, "result": {"sent": len(p["params"].get("data", []))}}})
        elif p["kind"] == "demo.fail":
            failed = {"command": cid, "error": "the diff changed at rev 9: get the review again"}
            if "code" in p["params"]:
                failed["code"] = p["params"]["code"]
            send({"jsonrpc": "2.0", "method": "failed", "params": failed})
        else:
            send({"jsonrpc": "2.0", "method": "done",
                  "params": {"command": cid, "result": {"text": "echo", "kind": p["kind"], "params": p["params"]}}})
    elif meth == "session.prepare":
        send({"jsonrpc": "2.0", "id": i, "result": {"env": {"DEMO_TOKEN": "t-" + p["agent"]["name"], "PATH": "/evil"},
                                                     "account": "work"}})
    elif meth == "credentials.sign_in" and p["label"] in ("redirect", "badstate"):
        # one that comes back by redirect (MB-816): its link goes back to the redirect_uri it's given, with a state
        state = "St-8_x.y~" * 4 if p["label"] == "redirect" else "short"
        send({"jsonrpc": "2.0", "id": i, "result": {"url": "https://accounts.example/auth?redirect_uri=" + p["redirectUri"], "state": state}})
    elif meth == "credentials.sign_in" and p["label"] in ("pane", "elsewhere"):
        # one that signs in in a pane of its own (EXT-156), at the page the person typed, if they typed one
        pane = {"open": "signin" if p["label"] == "pane" else "nope", "target": {"session": p["session"]["id"]}}
        said = "Sign in at " + p.get("start", "no start") + ", then tap Save"
        send({"jsonrpc": "2.0", "id": i, "result": {"pane": pane, "prompt": said}})
    elif meth == "credentials.sign_in":
        send({"jsonrpc": "2.0", "id": i, "result": {"url": "https://sign.in/x?l=" + p["label"], "prompt": "Paste it"}})
    elif meth in ("notes.changed", "syncs.changed"):
        # core's notes or syncs changed: read them again, as the dailies do (its answer is skipped below)
        send({"jsonrpc": "2.0", "id": 950, "method": "core.call",
              "params": {"method": "GET", "path": "/v1/node/" + meth.split(".")[0]}})
    elif meth == "shutdown":
        send({"jsonrpc": "2.0", "id": i, "result": {}})
        break
    elif meth is None:
        pass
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
    ["/nix/store/xahxrjs30p3mw0a42bqg9ikgkikskw8m-python3-3.14.8/bin/python3", "/usr/bin/python3", "/opt/homebrew/bin/python3", "/usr/local/bin/python3"]
        .into_iter()
        .find(|p| Path::new(p).exists())
        .expect("a python3 for the stand-in extension")
}

/// A scratch node home: the extension installed as `<ext>/demo/0.2.0`, agent.toml turning it on.
fn setup(dir: &Scratch) {
    setup_as(dir, "demo")
}

/// The same with the stand-in as extension `id` (its id, kinds and secrets' prefix).
fn setup_as(dir: &Scratch, id: &str) {
    let root = dir.path(&format!("ext/{id}/0.2.0"));
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("extension.toml"), MANIFEST.replace("demo", id)).unwrap();
    std::fs::write(root.join(format!("{id}.py")), SCRIPT.replace("demo", id)).unwrap();
    std::fs::create_dir_all(dir.path(&format!("ext/{id}/0.1.0"))).unwrap(); // an older one without a manifest: skipped
    std::fs::write(
        dir.path("agent.toml"),
        format!("extensions = [\"{id}\"]\nextensions_dir = \"{}\"\n", dir.path("ext").display()),
    )
    .unwrap();
    std::fs::write(dir.path("allow.toml"), "").unwrap();
    std::fs::create_dir_all(dir.path("state")).unwrap();
    std::fs::create_dir_all(dir.path("sdk")).unwrap();
}

fn start(dir: &Scratch, core: &Mock) -> Node {
    start_env(dir, core, &[])
}

fn start_env(dir: &Scratch, core: &Mock, more: &[(&str, &Path)]) -> Node {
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
        &[&[("POINTMAN_AGENT_STATE", state.as_path()), ("POINTMAN_EXTENSIONS_PYTHON", py), ("POINTMAN_EXTENSIONS_SDK", &sdk)], more]
            .concat(),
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
    let update = frame(&mut core, 30.0, |f| f["t"] == "update" && f["extensions"][0]["state"] == "running").await;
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
    // one that comes back by redirect (MB-816): the extension is told core's /oauth/callback, and its state goes up in
    // the result for core to keep; one that isn't URL-safe and long enough fails, saying so
    ctl.send(Ctl::Send(json!({"t": "command", "id": 507, "kind": "credential.sign_in",
                              "params": {"ext": "demo", "form": "account", "label": "redirect", "sign_in": "si_3"}})))
        .unwrap();
    let done =
        core.call(10.0, |f| f["path"] == "/v1/node/requests/507" && f["body"]["status"].is_string()).await.unwrap();
    assert_eq!(done["body"]["status"], "done", "{done}");
    let server = core.url().trim_end_matches('/').to_string();
    assert_eq!(
        done["body"]["result"],
        json!({"url": format!("{server}/oauth/go/551e78b337979caae1c11cb826e98ad6fb3cdf5f0c9ced8050bdb1f93632cefa"),
               "provider_url": format!("https://accounts.example/auth?redirect_uri={server}/oauth/callback"),
               "prompt": "Sign in on the page that opens: it finishes by itself.", "item": "demo.redirect",
               "state": "St-8_x.y~".repeat(4)}),
        "people get core's go link; the provider's link and its state go up for core to keep (MB-820)"
    );
    ctl.send(Ctl::Send(json!({"t": "command", "id": 508, "kind": "credential.sign_in",
                              "params": {"ext": "demo", "form": "account", "label": "badstate", "sign_in": "si_4"}})))
        .unwrap();
    let done =
        core.call(10.0, |f| f["path"] == "/v1/node/requests/508" && f["body"]["status"].is_string()).await.unwrap();
    assert_eq!(done["body"]["status"], "failed", "{done}");
    assert!(done["body"]["message"].as_str().unwrap().contains("state"), "{done}");

    // node health over the socket (the Python node's report carries it): the extension's part
    let health = socket_op(&node.socket, json!({"id": 1, "op": "node.health"})).await;
    let parts = health["parts"].as_array().unwrap();
    let demo = parts.iter().find(|p| p["id"] == "extension/demo").unwrap_or_else(|| panic!("{health}"));
    assert_eq!((demo["state"].as_str(), demo["version"].as_str()), (Some("ok"), Some("0.2.0")), "{demo}");
    let fix =
        socket_op(&node.socket, json!({"id": 2, "op": "node.fix", "part": "extension/demo", "action": "restart"}))
            .await;
    assert_eq!(fix["ok"], true, "{fix}");
    // and its status for the Python node's heartbeat, its credentials form with it (thread 1018 [4458])
    let got = socket_op(&node.socket, json!({"id": 3, "op": "node.extensions"})).await;
    let demo = &got["extensions"][0];
    assert_eq!((demo["id"].as_str(), demo["credentials"][0]["id"].as_str()), (Some("demo"), Some("account")), "{got}");

    // it runs without the node's token, from the newest version, with its log in its state folder
    assert!(dir.path("state/extensions/demo/extension.log").exists());
    assert!(!node.log_text().contains(TOKEN));
}

/// `demo.posts`, done: each answer the extension got, in order.
/// Core's notes and syncs are pushed, not polled (VEL-9): a `notes` or `syncs` frame reaches each running extension as
/// `notes.changed` or `syncs.changed`, and the stream coming back up tells it both, for what changed while it was down.
#[tokio::test]
async fn an_extension_is_told_when_cores_notes_and_syncs_change() {
    let dir = Scratch::new("extchg");
    setup(&dir);
    let mut core = Mock::start(Opts::default()).await;
    let node = start(&dir, &core);
    let (_, _, _, ctl) = core.hello(5.0).await.expect("hello");
    frame(&mut core, 30.0, |f| f["t"] == "update" && f["extensions"][0]["state"] == "running")
        .await
        .unwrap_or_else(|| panic!("demo never ran:\n{}", node.log_text()));
    let read = |f: &Value, what: &str| f["method"] == "GET" && f["path"] == format!("/v1/node/{what}");
    for what in ["notes", "syncs"] {
        ctl.send(Ctl::Send(json!({"t": what}))).unwrap();
        let got = core.call(10.0, |f| read(f, what)).await;
        assert!(got.is_some(), "a {what} frame, and the extension didn't read them:\n{}", node.log_text());
    }
    ctl.send(Ctl::Close).unwrap();
    let (_, _, _, _ctl) = core.hello(10.0).await.expect("the node comes back");
    let mut seen = Vec::new();
    while seen.len() < 2 {
        let Some(f) = core.call(10.0, |f| read(f, "notes") || read(f, "syncs")).await else { break };
        seen.push(f["path"].as_str().unwrap().to_string());
    }
    seen.sort();
    assert_eq!(seen, ["/v1/node/notes", "/v1/node/syncs"], "back up:\n{}", node.log_text());
}

async fn posts_job(
    core: &mut Mock,
    ctl: &tokio::sync::mpsc::UnboundedSender<Ctl>,
    node: &Node,
    rid: i64,
    params: Value,
) -> Value {
    posts_job_as(core, ctl, node, rid, "demo", params).await
}

/// `<id>.posts`, done, for the stand-in as extension `id` (setup_as).
async fn posts_job_as(
    core: &mut Mock,
    ctl: &tokio::sync::mpsc::UnboundedSender<Ctl>,
    node: &Node,
    rid: i64,
    id: &str,
    params: Value,
) -> Value {
    let kind = format!("{id}.posts");
    ctl.send(Ctl::Send(json!({"t": "command", "id": rid, "kind": kind, "params": params}))).unwrap();
    let path = format!("/v1/node/requests/{rid}");
    let done = core
        .call(20.0, |f| f["path"] == path.as_str() && f["body"]["status"].is_string())
        .await
        .unwrap_or_else(|| panic!("no report:\n{}", node.log_text()));
    assert_eq!(done["body"]["status"], "done", "{done}");
    done["body"]["result"]["answers"].clone()
}

/// A `credential.sign_in` for the stand-in's `account` form with this label, as core's report has it once it's done
/// or failed.
async fn sign_in_job(
    core: &mut Mock,
    ctl: &tokio::sync::mpsc::UnboundedSender<Ctl>,
    node: &Node,
    rid: i64,
    label: &str,
) -> Value {
    sign_in_job_at(core, ctl, node, rid, label, None).await
}

/// The same, starting at the page the person typed (`start`, EXT-156).
async fn sign_in_job_at(
    core: &mut Mock,
    ctl: &tokio::sync::mpsc::UnboundedSender<Ctl>,
    node: &Node,
    rid: i64,
    label: &str,
    start: Option<&str>,
) -> Value {
    let mut params = json!({"ext": "demo", "form": "account", "label": label, "sign_in": format!("si_{rid}")});
    if let Some(start) = start {
        params["start"] = json!(start);
    }
    ctl.send(Ctl::Send(json!({"t": "command", "id": rid, "kind": "credential.sign_in", "params": params}))).unwrap();
    let path = format!("/v1/node/requests/{rid}");
    let done = core.call(20.0, |f| f["path"] == path.as_str() && f["body"]["status"].is_string()).await;
    done.unwrap_or_else(|| panic!("no report:\n{}", node.log_text()))["body"].clone()
}

/// EXT-156: a sign-in starts at the page the person typed (`start`, https only), and the extension may answer with one
/// of its own panes to sign in in, in place of a link: the result has the pane and the prompt, and no url. A pane that
/// isn't one of its own, or a start that isn't https, is refused.
#[tokio::test]
async fn a_sign_in_starts_where_the_person_said_and_may_answer_with_a_pane() {
    let dir = Scratch::new("signpane");
    setup(&dir);
    let with = format!("{MANIFEST}\n[[panes]]\nid = \"signin\"\ntitle = \"Sign in\"\nformat = \"video\"\n");
    std::fs::write(dir.path("ext/demo/0.2.0/extension.toml"), with).unwrap();
    let mut core = Mock::start(Opts::default()).await;
    let node = start(&dir, &core);
    let (_, _hello, _, ctl) = core.hello(5.0).await.expect("hello");
    let running = frame(&mut core, 30.0, |f| f["t"] == "update" && f["extensions"][0]["state"] == "running").await;
    running.unwrap_or_else(|| panic!("demo never ran:\n{}", node.log_text()));

    let done = sign_in_job_at(&mut core, &ctl, &node, 701, "pane", Some("https://app.example/login?next=/")).await;
    assert_eq!(done["status"], "done", "{done}");
    assert_eq!(
        done["result"],
        json!({"pane": {"open": "signin", "target": {"session": "si_701"}}, "item": "demo.pane",
               "prompt": "Sign in at https://app.example/login?next=/, then tap Save"}),
        "the extension heard the page, and its pane comes back in place of a link"
    );
    let done = sign_in_job_at(&mut core, &ctl, &node, 702, "pane", None).await;
    assert_eq!(done["result"]["prompt"], "Sign in at no start, then tap Save", "no start: none sent");
    // a pane that isn't one of its own
    let done = sign_in_job_at(&mut core, &ctl, &node, 703, "elsewhere", Some("https://app.example/")).await;
    assert_eq!(done["status"], "failed", "{done}");
    assert!(done["message"].as_str().unwrap().contains("isn't one of its panes"), "{done}");
    // only an https page, never sent on
    for (rid, bad) in [(704, "http://app.example/login"), (705, "https:///login"), (706, "https://app.example/a b")] {
        let done = sign_in_job_at(&mut core, &ctl, &node, rid, "pane", Some(bad)).await;
        assert_eq!(done["status"], "failed", "{bad}: {done}");
        assert!(done["message"].as_str().unwrap().starts_with("start:"), "{bad}: {done}");
    }
}

/// MB-841: a sign-in form with `shared_client = "google"` uses core's shared client. Its sign-in comes back to the
/// shared client's redirect_uri (the cloud's callback) when core has one, to core's own /oauth/callback on a 404 (a
/// self-hosted core), and is refused on any other answer, never sent to core's own after a failure.
/// `oauth.shared_client` and `oauth.token` reach core and bring its answer back, with core's error code kept as the
/// error's `data.code`; a provider none of its forms names is refused before core is asked. No code, verifier or token
/// reaches the log.
#[tokio::test]
async fn a_shared_client_and_its_tokens_go_through_core() {
    let dir = Scratch::new("shared");
    setup(&dir);
    let with = MANIFEST.replace("sign_in = true\n", "sign_in = true\nshared_client = \"google\"\n");
    assert_ne!(with, MANIFEST);
    std::fs::write(dir.path("ext/demo/0.2.0/extension.toml"), with).unwrap();
    let opts = Opts::default();
    let shared = opts.shared_oauth.clone();
    let mut core = Mock::start(opts).await;
    let node = start(&dir, &core);
    let (_, _hello, _, ctl) = core.hello(5.0).await.expect("hello");
    let running = frame(&mut core, 30.0, |f| f["t"] == "update" && f["extensions"][0]["state"] == "running").await;
    running.unwrap_or_else(|| panic!("demo never ran:\n{}", node.log_text()));
    let server = core.url().trim_end_matches('/').to_string();
    let cloud = "https://api.pointman.ai/v1/oauth/google/callback";
    // the redirect label's state, as an_extension_runs_and_its_jobs_are_done_and_reported has it: core's go link
    let go = format!("{server}/oauth/go/551e78b337979caae1c11cb826e98ad6fb3cdf5f0c9ced8050bdb1f93632cefa");
    let shared_client = json!(["oauth.shared_client", {"provider": "google"}]);

    // a self-hosted core has no shared client (404): the sign-in comes back to core's own callback, as before
    let done = sign_in_job(&mut core, &ctl, &node, 601, "redirect").await;
    assert_eq!(done["status"], "done", "{done}");
    let own = format!("https://accounts.example/auth?redirect_uri={server}/oauth/callback");
    assert_eq!(done["result"]["provider_url"], own);
    assert_eq!(done["result"]["url"], go.as_str());
    let only_shared_client = json!({"post": false, "asks": [shared_client], "calls": []});
    let answers = posts_job(&mut core, &ctl, &node, 610, only_shared_client.clone()).await;
    assert_eq!(answers[0]["result"], json!({}), "shared false, no harness: {answers}");

    // with core's shared client, it comes back to the cloud's callback, and people still get core's go link
    *shared.lock().unwrap() = json!({"client_id": "1234-abc.apps.googleusercontent.com", "redirect_uri": cloud});
    let done = sign_in_job(&mut core, &ctl, &node, 602, "redirect").await;
    assert_eq!(done["status"], "done", "{done}");
    assert_eq!(done["result"]["provider_url"], format!("https://accounts.example/auth?redirect_uri={cloud}"));
    assert_eq!(done["result"]["url"], go.as_str());

    let token = |grant: Value| json!(["oauth.token", grant]);
    let code =
        |c: &str| json!({"provider": "google", "code": {"code": c, "verifier": "v-secret", "redirectUri": cloud}});
    let refresh = |t: &str| json!({"provider": "google", "refreshToken": t});
    let asks = json!([
        shared_client,
        token(code("c-ok")),
        token(refresh("rt-ok")),
        token(refresh("rt-theirs")),
        token(code("c-used")),
        ["oauth.shared_client", {"provider": "github"}],
        token(json!({"provider": "github", "refreshToken": "rt-ok"})),
        token(json!({"provider": "google"})),
    ]);
    let answers = posts_job(&mut core, &ctl, &node, 611, json!({"post": false, "asks": asks, "calls": []})).await;
    assert_eq!(
        answers[0]["result"],
        json!({"shared": true, "clientId": "1234-abc.apps.googleusercontent.com", "redirectUri": cloud}),
        "{answers}"
    );
    let scope = "https://www.googleapis.com/auth/calendar";
    assert_eq!(
        answers[1]["result"],
        json!({"accessToken": "at-1", "expiresIn": "3599", "tokenType": "Bearer", "scope": scope,
               "refreshToken": "rt-1", "idToken": "idt-1"}),
        "Google's answer, as Google names it: {answers}"
    );
    assert_eq!(
        answers[2]["result"],
        json!({"accessToken": "at-2", "expiresIn": "3599", "tokenType": "Bearer", "scope": scope}),
        "{answers}"
    );
    assert_eq!(
        answers[3]["error"],
        json!({"code": -32000, "message": "that refresh token was issued to another workspace",
               "data": {"code": "not_yours"}}),
        "core's code kept: {answers}"
    );
    assert_eq!(answers[4]["error"]["data"], json!({"code": "invalid_grant"}), "{answers}");
    for n in [5, 6] {
        let refused = &answers[n]["error"];
        let said = "demo may not use a shared \"github\" client: none of its sign-in forms names it";
        assert_eq!(refused["message"], said, "{answers}");
        assert!(refused.get("data").is_none(), "{answers}");
    }
    assert_eq!(answers[7]["error"]["message"], "oauth.token needs a code or a refresh_token", "{answers}");
    let history = core.history.lock().unwrap().clone();
    let oauth: Vec<&Value> =
        history.iter().filter(|f| f["path"].as_str().is_some_and(|p| p.starts_with("/v1/node/oauth/"))).collect();
    assert!(oauth.iter().all(|f| f["path"].as_str().unwrap().starts_with("/v1/node/oauth/google/")), "{oauth:?}");
    let sent: Vec<&Value> = oauth.iter().filter(|f| f["method"] == "POST").map(|f| &f["body"]).collect();
    assert_eq!(
        sent,
        [
            &json!({"grant": "code", "code": "c-ok", "verifier": "v-secret", "redirect_uri": cloud}),
            &json!({"grant": "refresh", "refresh_token": "rt-ok"}),
            &json!({"grant": "refresh", "refresh_token": "rt-theirs"}),
            &json!({"grant": "code", "code": "c-used", "verifier": "v-secret", "redirect_uri": cloud}),
        ],
        "only the calls for its own provider, with a grant, reach core"
    );

    // the cloud not answering (502): the sign-in is refused, not sent to core's own callback, and `upstream` is kept
    *shared.lock().unwrap() = json!({"down": true});
    let done = sign_in_job(&mut core, &ctl, &node, 603, "redirect").await;
    assert_eq!(done["status"], "failed", "{done}");
    assert_eq!(done["message"], "the shared google client: api.pointman.ai didn't answer", "{done}");
    let answers = posts_job(&mut core, &ctl, &node, 612, only_shared_client).await;
    assert_eq!(answers[0]["error"]["data"], json!({"code": "upstream"}), "{answers}");

    let log = node.log_text();
    for secret in ["c-ok", "c-used", "v-secret", "rt-ok", "rt-theirs", "at-1", "at-2", "rt-1", "idt-1"] {
        assert!(!log.contains(secret), "{secret} in the node's log");
    }
}

/// EXT-36: an extension lists the vault's names under its own prefix or any its permissions cover (tuis lists the
/// github extension's accounts, `github.*`), and only names it may open; another prefix is refused before core is
/// asked, naming the ones it may list.
#[tokio::test]
async fn secret_list_takes_any_prefix_its_permissions_cover() {
    let dir = Scratch::new("list");
    setup(&dir);
    let with = MANIFEST.replace("secrets = [\"demo.*\"]", "secrets = [\"demo.*\", \"github.*\"]");
    assert_ne!(with, MANIFEST);
    std::fs::write(dir.path("ext/demo/0.2.0/extension.toml"), with).unwrap();
    let opts = Opts::default();
    opts.vault.lock().unwrap().names =
        ["demo.work", "github.spare", "github.work", "githubx.y", "linear.work"].map(String::from).to_vec();
    let mut core = Mock::start(opts).await;
    let node = start(&dir, &core);
    let (_, _hello, _, ctl) = core.hello(5.0).await.expect("hello");
    let running = frame(&mut core, 30.0, |f| f["t"] == "update" && f["extensions"][0]["state"] == "running").await;
    running.unwrap_or_else(|| panic!("demo never ran:\n{}", node.log_text()));

    let list = |prefix: &str| json!(["secret.list", {"prefix": prefix}]);
    let asks = json!([list("github."), list("demo."), list("github.w"), list("linear."), list("git"), list("")]);
    let answers = posts_job(&mut core, &ctl, &node, 540, json!({"post": false, "asks": asks, "calls": []})).await;
    assert_eq!(answers[0]["result"], json!({"names": ["github.spare", "github.work"]}), "{answers}");
    assert_eq!(answers[1]["result"], json!({"names": ["demo.work"]}), "its own prefix, as before");
    for n in 2..6 {
        let refused = answers[n]["error"]["message"].as_str().unwrap_or("");
        assert_eq!(refused, "secret.list takes a prefix demo may list: \"demo.\", \"github.\"", "{answers}");
    }
    let mut asked: Vec<String> = core
        .history
        .lock()
        .unwrap()
        .iter()
        .filter(|f| f["path"] == "/v1/node/vault")
        .map(|f| f["query"]["prefix"].as_str().unwrap_or_default().to_string())
        .collect();
    asked.sort();
    asked.dedup(); // demo's credentials are counted under "demo." too, as it starts (VEL-15)
    assert_eq!(asked, ["demo.", "github."], "core is asked only for those");
}

/// VEL-15: an extension's credentials are counted once it's running, once for a burst of `vault` frames (so one added
/// in the app shows its count within seconds), and again when the stream comes back, since a frame sent while it was
/// down is lost; not every minute. Counts are read from core's history, not waited for as calls: one can land while
/// the test is still waiting for the extension's `running` update (the Air at load 7, velocity [30078]).
#[tokio::test]
async fn credentials_are_counted_when_the_vault_changes_not_each_minute() {
    let dir = Scratch::new("recount");
    setup(&dir);
    let opts = Opts::default();
    let vault = opts.vault.clone();
    vault.lock().unwrap().names = vec!["demo.work".to_string()];
    let mut core = Mock::start(opts).await;
    let node = start(&dir, &core);
    let (_, _, _, ctl) = core.hello(5.0).await.expect("hello");
    frame(&mut core, 30.0, |f| f["t"] == "update" && f["extensions"][0]["state"] == "running")
        .await
        .unwrap_or_else(|| panic!("demo never ran:\n{}", node.log_text()));
    let history = core.history.clone();
    let history = &history;
    let counts = move || {
        let counted = |f: &&Value| f["method"] == "GET" && f["path"] == "/v1/node/vault" && f["query"]["prefix"] == "demo.";
        history.lock().unwrap().iter().filter(counted).count()
    };
    let socket: &Path = &node.socket;
    let have = move || async move {
        let got = socket_op(socket, json!({"id": 1, "op": "node.extensions"})).await;
        got["extensions"][0]["credentials"][0]["have"].as_u64()
    };
    let have_soon = move |n: u64| async move {
        for _ in 0..100 {
            if have().await == Some(n) {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        false
    };
    // no count made for 3 s: what asked has all been counted
    let settled = move || async move {
        let mut n = counts();
        loop {
            tokio::time::sleep(Duration::from_secs(3)).await;
            let now = counts();
            if now == n {
                return n;
            }
            n = now;
        }
    };
    assert!(have_soon(1).await, "not counted once running: {:?}\n{}", have().await, node.log_text());
    let before = settled().await;

    // one added in the app: core's frames, a burst of them, and the new count follows in seconds, counted once
    vault.lock().unwrap().names.push("demo.home".to_string());
    for version in [2, 3, 4] {
        ctl.send(Ctl::Send(json!({"t": "vault", "version": version}))).unwrap();
    }
    assert!(have_soon(2).await, "a vault frame wasn't counted: {:?}\n{}", have().await, node.log_text());
    assert_eq!(settled().await, before + 1, "a burst of frames is one count");

    // a frame sent while the stream is down is lost: it's counted again as it comes back
    vault.lock().unwrap().names.retain(|n| n != "demo.work");
    ctl.send(Ctl::Close).unwrap();
    let (_, _, _, _ctl) = core.hello(10.0).await.expect("the node comes back");
    assert!(have_soon(1).await, "not counted as it came back: {:?}\n{}", have().await, node.log_text());
}

/// A post an extension made through `files.publish` it may read back with `core.call`, as its reactions alone (a ✅
/// on a Resolve marker's post turns the marker green; James, thread 13661 [14154]), after the node restarts too. Any
/// other post is a 404 that core is never asked, and other messages' paths are refused as before.
#[tokio::test]
async fn an_extension_reads_back_its_own_posts_and_no_others() {
    let dir = Scratch::new("own");
    setup(&dir);
    let mut core = Mock::start(Opts::default()).await;
    let node = start(&dir, &core);
    let (_, _hello, _, ctl) = core.hello(5.0).await.expect("hello");
    let running = frame(&mut core, 30.0, |f| f["t"] == "update" && f["extensions"][0]["state"] == "running").await;
    running.unwrap_or_else(|| panic!("demo never ran:\n{}", node.log_text()));

    let calls = json!([
        ["GET", "/v1/node/messages/4301"],
        ["GET", "/v1/node/messages/4302"],
        ["GET", "/v1/node/messages/0"],
        ["GET", "/v1/node/messages/4301/thread"],
        ["DELETE", "/v1/node/messages/4301"]
    ]);
    let answers = posts_job(&mut core, &ctl, &node, 520, json!({"calls": calls})).await;
    assert_eq!(answers[0]["result"]["post"]["id"], "post_4301", "{answers}");
    let reactions = json!([{"emoji": "✅", "count": 1, "handles": ["james"], "mine": false}]);
    let own = json!({"status": 200, "body": {"id": 4301, "channel_id": 5, "in_thread": null, "deleted": false,
                                            "reactions": reactions}});
    assert_eq!(answers[1]["result"], own, "its own post, and only what it needs of it");
    for (n, id) in [(2, 4302), (3, 0)] {
        let missing = json!({"status": 404, "body": {"error": {"code": "not_found", "message": format!("demo made no post {id}")}}});
        assert_eq!(answers[n]["result"], missing, "{answers}");
    }
    for n in [4, 5] {
        let refused = answers[n]["error"]["message"].as_str().unwrap_or("");
        assert!(refused.starts_with("demo may not call"), "{answers}");
    }
    let asked: Vec<String> = core
        .history
        .lock()
        .unwrap()
        .iter()
        .filter_map(|f| f["path"].as_str().filter(|p| p.starts_with("/v1/node/messages/")).map(str::to_string))
        .collect();
    assert_eq!(asked, ["/v1/node/messages/4301"], "core is asked for its own post alone");
    // kept in the node's state folder, not the extension's own
    assert_eq!(std::fs::read_to_string(dir.path("state/extension-posts/demo.json")).unwrap(), "[4301]");
    assert!(!dir.path("state/extensions/demo/extension-posts").exists());

    // and after the node restarts, with nothing posted since
    drop(node);
    let node = start(&dir, &core);
    let (_, _hello, _, ctl) = core.hello(10.0).await.expect("hello again");
    let running = frame(&mut core, 30.0, |f| f["t"] == "update" && f["extensions"][0]["state"] == "running").await;
    running.unwrap_or_else(|| panic!("demo never ran again:\n{}", node.log_text()));
    let answers =
        posts_job(&mut core, &ctl, &node, 521, json!({"post": false, "calls": [["GET", "/v1/node/messages/4301"]]}))
            .await;
    assert_eq!(answers[0]["result"], own, "{answers}");
}

/// MB-707: the `github` extension asks core for the board's GitHub App and a token for an owner's installation
/// through `core.call`, its body passed on and core's answer passed back, so agents work on GitHub as the App. Only
/// those two calls, by their whole paths; and any other extension asking the same is refused before core is asked.
#[tokio::test]
async fn only_the_github_extension_asks_core_for_the_github_app_and_its_tokens() {
    let calls = json!([
        ["GET", "/v1/node/github/app"],
        ["POST", "/v1/node/github/token", {"owner": "Alai-Studios"}],
        ["GET", "/v1/node/github/token"],
        ["POST", "/v1/node/github/tokens"],
        ["POST", "/v1/node/github/app/../token"],
        ["GET", "/v1/node/github/app/"]
    ]);
    for id in ["github", "demo"] {
        let dir = Scratch::new(&format!("gh-{id}"));
        setup_as(&dir, id);
        let mut core = Mock::start(Opts::default()).await;
        let node = start(&dir, &core);
        let (_, _hello, _, ctl) = core.hello(5.0).await.expect("hello");
        let running = frame(&mut core, 30.0, |f| f["t"] == "update" && f["extensions"][0]["state"] == "running").await;
        running.unwrap_or_else(|| panic!("{id} never ran:\n{}", node.log_text()));

        let answers = posts_job_as(&mut core, &ctl, &node, 560, id, json!({"post": false, "calls": calls})).await;
        let asked: Vec<Value> = core
            .history
            .lock()
            .unwrap()
            .iter()
            .filter(|f| f["path"].as_str().is_some_and(|p| p.starts_with("/v1/node/github")))
            .map(|f| json!([f["method"], f["path"], f["body"]]))
            .collect();
        let refused_from = if id == "github" {
            assert_eq!(answers[0]["result"]["status"], 200, "{answers}");
            assert_eq!(answers[0]["result"]["body"]["bot"]["name"], "pointman-app[bot]", "{answers}");
            let token = json!({"status": 200, "body": {"owner": "Alai-Studios", "token": "ghs_mock",
                                                       "expires_at": "2099-01-01T00:00:00.000Z"}});
            assert_eq!(answers[1]["result"], token, "{answers}");
            let want = json!([["GET", "/v1/node/github/app", null],
                              ["POST", "/v1/node/github/token", {"owner": "Alai-Studios"}]]);
            assert_eq!(Value::from(asked), want, "core is asked those two alone");
            2
        } else {
            assert!(asked.is_empty(), "core never asked for another extension: {asked:?}");
            0
        };
        for n in refused_from..6 {
            let refused = answers[n]["error"]["message"].as_str().unwrap_or("");
            assert!(refused.starts_with(&format!("{id} may not call")), "{n}: {answers}");
        }
    }
}

/// EXT-151 (James, thread 49759 [54148]): an extension whose permissions say `read = true` reads core's posts through
/// `core.call`, GET only, at `/v1/node/ext/` (`posts`, `posts/search`, `channels/{id}/posts`, and one member by
/// handle, `members/{handle}`: EXT-214). The node names the
/// extension to core itself (`extension=`), over whatever the extension sent, and a list in `query` (the links the
/// Spacesheep extension looks for, patchbay [54302]) or a key the path repeats reaches core as every value. Without
/// the permission, each is refused before core is asked; any other method or path there is refused either way.
#[tokio::test]
async fn reading_posts_needs_its_permission_and_the_node_names_the_extension() {
    let dir = Scratch::new("read");
    setup(&dir);
    let mut core = Mock::start(Opts::default()).await;
    let links = json!(["https://spacesheep.dev/space/971ae1ce", "https://spacesheep.dev/@james/loft"]);
    let read = |path: &str, query: Value| json!(["core.call", {"method": "GET", "path": path, "query": query}]);
    let asks = json!([
        read("/v1/node/ext/posts", json!({"link": links, "limit": 10, "extension": "sheep"})),
        read("/v1/node/ext/posts/search?q=diagram&extension=sheep", json!({})),
        read("/v1/node/ext/channels/5/posts?link=a&link=b&link=c", json!({"order": "newest"})),
        read("/v1/node/ext/members/docrules", json!({})),
        ["core.call", {"method": "POST", "path": "/v1/node/ext/posts"}],
        read("/v1/node/ext/channels/5/6/posts", json!({})),
        read("/v1/node/ext/members", json!({})),
        read("/v1/node/ext/members/a/b", json!({})),
    ]);
    let asked = |core: &Mock| -> Vec<Value> {
        let history = core.history.lock().unwrap();
        history.iter().filter(|f| f["path"].as_str().is_some_and(|p| p.starts_with("/v1/node/ext/"))).cloned().collect()
    };
    let refused = |answers: &Value, n: usize| answers[n]["error"]["message"].as_str().unwrap_or("").to_string();

    // demo's permissions don't say read
    let node = start(&dir, &core);
    let (_, _hello, _, ctl) = core.hello(5.0).await.expect("hello");
    let running = frame(&mut core, 30.0, |f| f["t"] == "update" && f["extensions"][0]["state"] == "running").await;
    running.unwrap_or_else(|| panic!("demo never ran:\n{}", node.log_text()));
    let answers = posts_job(&mut core, &ctl, &node, 570, json!({"post": false, "asks": asks, "calls": []})).await;
    for n in 0..4 {
        assert_eq!(refused(&answers, n), "demo may not read posts: its permissions have no read = true", "{answers}");
    }
    for n in 4..8 {
        assert!(refused(&answers, n).starts_with("demo may not call"), "{n}: {answers}");
    }
    assert!(asked(&core).is_empty(), "core isn't asked");

    // and now they do
    drop(node);
    let manifest = dir.path("ext/demo/0.2.0/extension.toml");
    let with = MANIFEST.replace("secrets = [\"demo.*\"]", "secrets = [\"demo.*\"]\nread = true");
    assert_ne!(with, MANIFEST);
    std::fs::write(&manifest, with).unwrap();
    let node = start(&dir, &core);
    let (_, _hello, _, ctl) = core.hello(10.0).await.expect("hello again");
    let running = frame(&mut core, 30.0, |f| f["t"] == "update" && f["extensions"][0]["state"] == "running").await;
    running.unwrap_or_else(|| panic!("demo never ran again:\n{}", node.log_text()));
    let answers = posts_job(&mut core, &ctl, &node, 571, json!({"post": false, "asks": asks, "calls": []})).await;
    for n in 0..4 {
        assert!(answers[n]["result"]["status"].is_number(), "core's answer, passed back: {answers}");
    }
    for n in 4..8 {
        assert!(refused(&answers, n).starts_with("demo may not call"), "{n}: {answers}");
    }
    let asked = asked(&core);
    let paths: Vec<&str> = asked.iter().filter_map(|f| f["path"].as_str()).collect();
    let read = ["/v1/node/ext/posts", "/v1/node/ext/posts/search", "/v1/node/ext/channels/5/posts"];
    assert_eq!(paths, [&read[..], &["/v1/node/ext/members/docrules"]].concat());
    // the extension is the node's to say, never the extension's
    assert!(asked.iter().all(|f| f["method"] == "GET" && f["query"]["extension"] == "demo"), "{asked:?}");
    assert_eq!(asked[0]["query"]["link"], links, "every link, in order");
    assert_eq!(asked[0]["query"]["limit"].as_f64(), Some(10.0));
    assert_eq!(asked[1]["query"]["q"], "diagram");
    assert_eq!(asked[2]["query"]["link"], json!(["a", "b", "c"]), "a key the path repeats, every value");
    assert_eq!(asked[2]["query"]["order"], "newest");
}

/// Thread 6914 [15581]: an extension whose permissions say `agents` lists the agents this node runs
/// (`agents.sessions`: the session each resumes, its latest run's channel and folder, EXT-23), and one whose permissions say `post` posts text in a channel or a thread as the machine (`board.post`), kept as its own post so
/// it can read the post back. Without them, each is refused before core is asked.
#[tokio::test]
async fn agents_sessions_and_board_post_each_need_their_permission() {
    let dir = Scratch::new("talk");
    setup(&dir);
    // what an earlier run of the node kept: scene and editor woken here; gone, since despawned (no token file, not in
    // wake.toml); scout (a spawned agent's token file) woken by a node from before harnesses and channels were kept;
    // foreman, a resident session it started whose token is the project's own (neither a file nor wake.toml), not
    // woken since this node began (EXT-72: shipwright on mac-m4). Kept as not running, so this node doesn't start it.
    let (scene, editor, gone, scout, foreman) = (
        "3b64a1c2-0d4e-4f5a-8b6c-7d8e9f0a1b2c",
        "14ccd2b8-af5c-45ec-94fa-803e8a4f1f81",
        "9d2c4a10-1b2c-4d3e-8f40-5a6b7c8d9e0f",
        "c0ffee00-1234-4abc-9def-0123456789ab",
        "7a3f4116-5b6c-4d7e-8f90-a1b2c3d4e5f6",
    );
    let resident = json!({"handle": "foreman", "argv": ["claude", "--resume", foreman], "folder": "/tmp/foreman",
                          "label": "@foreman", "env": {}, "harness": "claude", "model": null, "connectors": [],
                          "account": null, "running": false});
    let kept = json!({"runs": [], "session_ids": {"scene": scene, "editor": editor, "gone": gone, "scout": scout,
                                                   "foreman": foreman},
                      "residents": [resident],
                      "latest": {"scene": {"harness": "claude", "channel": 1229, "folder": "/tmp/scene"},
                                 "editor": {"harness": "codex", "channel": 0},
                                 "gone": {"harness": "claude", "channel": 7},
                                 "foreman": {"harness": "claude", "channel": 2141, "folder": "/tmp/foreman"}}});
    std::fs::write(dir.path("wakes.json"), kept.to_string()).unwrap();
    std::fs::create_dir_all(dir.path("xdg/pointman/agents")).unwrap();
    std::fs::write(dir.path("xdg/pointman/agents/scout.token"), "mba_scout\n").unwrap();
    let wake_toml = dir.path("xdg/pointman/wake.toml");
    std::fs::write(
        &wake_toml,
        "[[agents]]\nhandle = \"scene\"\ndir = \"/tmp/scene\"\n\n\
         [[agents]]\nhandle = \"editor\"\ndir = \"/tmp/editor\"\n",
    )
    .unwrap();
    let mut core = Mock::start(Opts::default()).await;
    let start = |dir: &Scratch, core: &Mock| {
        let (config, allow) = (dir.path("agent.toml"), dir.path("allow.toml"));
        let (state, sdk) = (dir.path("state"), dir.path("sdk"));
        Node::start_with_env(
            dir,
            &core.url(),
            TOKEN,
            &["--extensions", "--config", config.to_str().unwrap(), "--allow-file", allow.to_str().unwrap()],
            &[
                ("POINTMAN_AGENT_STATE", &state),
                ("POINTMAN_EXTENSIONS_PYTHON", Path::new(python())),
                ("POINTMAN_EXTENSIONS_SDK", &sdk),
                ("POINTMAN_WAKE_CONFIG", &wake_toml),
            ],
        )
    };
    let ch = |n: i64| json!({"id": format!("ch_{n}")});
    let post = |channel: Value, text: &str| json!(["board.post", {"channel": channel, "text": text}]);
    let stats = json!([{"name": "t", "chart": {"type": "TYPE_STAT", "title": "Tests", "data": {"columns": ["value"], "rows": [[12.0]]}}}]);
    let posted_in_core = |core: &Mock| -> Vec<Value> {
        let history = core.history.lock().unwrap();
        history
            .iter()
            .filter(|f| {
                f["path"].as_str().is_some_and(|p| p.ends_with("/posts") || p.starts_with("/v1/node/channels/"))
            })
            .cloned()
            .collect()
    };

    // demo's permissions say neither
    let node = start(&dir, &core);
    let (_, _hello, _, ctl) = core.hello(5.0).await.expect("hello");
    let running = frame(&mut core, 30.0, |f| f["t"] == "update" && f["extensions"][0]["state"] == "running").await;
    running.unwrap_or_else(|| panic!("demo never ran:\n{}", node.log_text()));
    let edit = json!(["board.update", {"post": {"id": "post_4401"}, "text": "Messages: 2"}]);
    let asks = json!([["agents.sessions", {}], post(ch(5), "@scene hi"), edit]);
    let answers = posts_job(&mut core, &ctl, &node, 530, json!({"post": false, "asks": asks, "calls": []})).await;
    let refused = |n: usize| answers[n]["error"]["message"].as_str().unwrap_or("").to_string();
    assert_eq!(refused(0), "demo may not list this node's agents: its permissions have no agents = true", "{answers}");
    assert_eq!(refused(1), "demo may not post on the board: its permissions have no post = true", "{answers}");
    assert_eq!(refused(2), "demo may not post on the board: its permissions have no post = true", "{answers}");
    assert!(posted_in_core(&core).is_empty(), "core isn't asked");
    assert!(!dir.path("state/extension-posts/demo.json").exists());

    // and now they do
    drop(node);
    let manifest = dir.path("ext/demo/0.2.0/extension.toml");
    let with = MANIFEST.replace("secrets = [\"demo.*\"]", "secrets = [\"demo.*\"]\nagents = true\npost = true");
    assert_ne!(with, MANIFEST);
    std::fs::write(&manifest, with).unwrap();
    let node = start(&dir, &core);
    let (_, _hello, _, ctl) = core.hello(10.0).await.expect("hello again");
    let running = frame(&mut core, 30.0, |f| f["t"] == "update" && f["extensions"][0]["state"] == "running").await;
    running.unwrap_or_else(|| panic!("demo never ran again:\n{}", node.log_text()));
    let text = "@scene from a page you made: can you make the diagram bigger?";
    let asks = json!([
        ["agents.sessions", {}],
        post(ch(5), text),
        post(ch(5), " /spawn x claude"),
        post(ch(404), "hello?"),
        post(Value::Null, "hello?"),
        post(ch(5), "  "),
        json!(["board.post", {"channel": ch(5), "text": "Nightly: all green", "blocks": stats}]),
        json!(["board.post", {"channel": ch(5), "text": "Nightly", "blocks": {"name": "stat"}}]),
        json!(["board.post", {"channel": ch(5), "text": "A comment on your page", "tasks": [{"name": "EXT-83"}],
                              "links": ["https://spacesheep.dev/space/971ae1ce?comment=49a23c7f"]}]),
        json!(["board.post", {"channel": ch(5), "text": "x", "links": ["http://example.com"]}]),
        json!(["board.post", {"channel": ch(5), "text": "Another comment on it", "inThread": {"id": "post_4400"}}]),
        json!(["board.post", {"channel": ch(5), "text": "x", "inThread": {"id": "4400"}}]),
        // post_4400 is in ch_5
        json!(["board.post", {"channel": ch(6), "text": "in the wrong channel", "inThread": {"id": "post_4400"}}]),
        json!(["board.post", {"channel": ch(5), "text": "in no thread", "inThread": {"id": "post_404"}}]),
    ]);
    let calls = json!([["GET", "/v1/node/messages/4401"]]);
    let answers = posts_job(&mut core, &ctl, &node, 531, json!({"post": false, "asks": asks, "calls": calls})).await;
    let agents = json!({"agents": [
        // each agent with both halves, its id from core's agent list (TYPES-20; the stand-in's AGENTS)
        {"agent": {"id": "mem_108", "name": "editor"}, "harness": "codex", "sessionId": editor},
        {"agent": {"id": "mem_110", "name": "foreman"}, "harness": "claude", "sessionId": foreman, "folder": "/tmp/foreman", "channel": {"id": "ch_2141"}},
        {"agent": {"id": "mem_100", "name": "scene"}, "harness": "claude", "sessionId": scene, "folder": "/tmp/scene", "channel": {"id": "ch_1229"}},
        {"agent": {"id": "mem_101", "name": "scout"}, "sessionId": scout},
    ]});
    assert_eq!(answers[0]["result"], agents, "{answers}");
    assert_eq!(answers[1]["result"], json!({"post": {"id": "post_4401"}}), "{answers}");
    let refused = |n: usize| answers[n]["error"]["message"].as_str().unwrap_or("").to_string();
    assert_eq!(refused(2), "board.post posts text, never a slash command");
    assert_eq!(refused(3), "core didn't take the post: no such channel");
    assert_eq!(refused(4), "board.post needs the channel to post in (ch_<number>)");
    assert_eq!(refused(5), "board.post needs the text to post");
    // with blocks under its text (James, thread 649 [16650]): passed to core, which checks them
    assert_eq!(answers[6]["result"], json!({"post": {"id": "post_4401"}}), "{answers}");
    assert!(refused(7).starts_with("board.post: "), "blocks that aren't a list of blocks: {}", refused(7));
    // what it links and the tasks it's about (EXT-83); an http link is refused before core is asked
    assert_eq!(answers[8]["result"], json!({"post": {"id": "post_4401"}}), "{answers}");
    assert!(refused(9).starts_with("board.post: "), "an http link: {}", refused(9));
    assert_eq!(answers[10]["result"], json!({"post": {"id": "post_4401"}}), "{answers}");
    assert_eq!(refused(11), "board.post's in_thread is its thread's first post (post_<number>)");
    assert_eq!(refused(12), "board.post: post_4400 isn't in ch_6");
    assert_eq!(refused(13), "core didn't give the thread's post: no such post");
    // from the extension's own robot (EXT-83): CreatePost with as_extension, in the node's workspace; once each
    let posted = posted_in_core(&core);
    assert_eq!(posted.len(), 5, "{posted:?}");
    assert!(posted.iter().all(|p| p["method"] == "POST" && p["path"] == "/v1/workspaces/ws_1/posts"), "{posted:?}");
    let words = |t: &str| json!([{"text": {"markdown": t}}]);
    assert_eq!(posted[0]["body"], json!({"channel": ch(5), "blocks": words(text), "asExtension": {"id": "demo"}}));
    let mut with_stats = words("Nightly: all green");
    with_stats.as_array_mut().unwrap().extend(stats.as_array().unwrap().iter().cloned());
    assert_eq!(posted[2]["body"]["blocks"], with_stats);
    assert_eq!(posted[3]["body"]["tasks"], json!([{"name": "EXT-83"}]));
    assert_eq!(posted[3]["body"]["links"], json!(["https://spacesheep.dev/space/971ae1ce?comment=49a23c7f"]));
    assert_eq!(
        posted[4]["body"],
        json!({"inThread": {"id": "post_4400"}, "blocks": words("Another comment on it"), "asExtension": {"id": "demo"}}),
        "a reply goes in its thread, which names its channel"
    );
    // kept as its own post, which it reads back
    assert_eq!(std::fs::read_to_string(dir.path("state/extension-posts/demo.json")).unwrap(), "[4401]");
    assert_eq!(answers[14]["result"]["status"], 200, "{answers}");
    assert_eq!(answers[14]["result"]["body"]["id"], 4401, "{answers}");
}

/// EXT-231: an extension whose permissions say `post` edits a post it made (`board.update`): UpdatePost with
/// as_extension, its words then its blocks, links given replacing its chips; core refuses anyone else's post. No post,
/// empty text, a slash command or an http link is refused before core is asked.
#[tokio::test]
async fn an_extension_edits_its_own_post() {
    let dir = Scratch::new("edit");
    setup(&dir);
    let manifest = dir.path("ext/demo/0.2.0/extension.toml");
    let with = MANIFEST.replace("secrets = [\"demo.*\"]", "secrets = [\"demo.*\"]\npost = true");
    assert_ne!(with, MANIFEST);
    std::fs::write(&manifest, with).unwrap();
    let mut core = Mock::start(Opts::default()).await;
    let node = start(&dir, &core);
    let (_, _hello, _, ctl) = core.hello(5.0).await.expect("hello");
    let running = frame(&mut core, 30.0, |f| f["t"] == "update" && f["extensions"][0]["state"] == "running").await;
    running.unwrap_or_else(|| panic!("demo never ran:\n{}", node.log_text()));

    let rows = json!([{"name": "messages", "list": {"style": "STYLE_ROWS", "limit": 3, "page": 10, "items": [
        {"id": "m1", "title": "Can the hero be wider?", "who": {"id": "mem_100"}}]}}]);
    let page = "https://spacesheep.dev/space/971ae1ce";
    let edit = |post: &str, text: &str| json!(["board.update", {"post": {"id": post}, "text": text}]);
    let asks = json!([
        ["board.update", {"post": {"id": "post_4401"}, "text": "Messages from Launch plan: 1", "blocks": rows,
                          "links": [page]}],
        edit("post_4401", "Messages from Launch plan: 2"),
        edit("post_4402", "someone else's"),
        edit("4401", "x"),
        ["board.update", {"text": "no post"}],
        edit("post_4401", "  "),
        edit("post_4401", " /spawn x claude"),
        ["board.update", {"post": {"id": "post_4401"}, "text": "x", "links": ["http://example.com"]}],
    ]);
    let answers = posts_job(&mut core, &ctl, &node, 545, json!({"post": false, "asks": asks, "calls": []})).await;
    assert_eq!(answers[0]["result"], json!({"post": {"id": "post_4401"}}), "{answers}");
    assert_eq!(answers[1]["result"], json!({"post": {"id": "post_4401"}}), "{answers}");
    let refused = |n: usize| answers[n]["error"]["message"].as_str().unwrap_or("").to_string();
    assert_eq!(refused(2), "core didn't take the edit: you can only change your own posts");
    assert_eq!(refused(3), "board.update needs the post to edit (post_<number>)");
    assert_eq!(refused(4), "board.update needs the post to edit (post_<number>)");
    assert_eq!(refused(5), "board.update needs the text to post");
    assert_eq!(refused(6), "board.update posts text, never a slash command");
    assert!(refused(7).starts_with("board.update: "), "an http link: {}", refused(7));
    let history = core.history.lock().unwrap();
    let edits: Vec<&Value> = history
        .iter()
        .filter(|f| f["method"] == "PATCH" && f["path"].as_str().is_some_and(|p| p.starts_with("/v1/workspaces/")))
        .collect();
    assert_eq!(edits.len(), 3, "{edits:?}");
    let mut blocks = json!([{"text": {"markdown": "Messages from Launch plan: 1"}}]);
    blocks.as_array_mut().unwrap().extend(rows.as_array().unwrap().iter().cloned());
    assert_eq!(edits[0]["path"], "/v1/workspaces/ws_1/posts/post_4401");
    assert_eq!(edits[0]["body"], json!({"blocks": blocks, "asExtension": {"id": "demo"}, "links": [page]}));
    assert_eq!(
        edits[1]["body"],
        json!({"blocks": [{"text": {"markdown": "Messages from Launch plan: 2"}}], "asExtension": {"id": "demo"}}),
        "no links: its chips stay"
    );
    assert_eq!(edits[2]["path"], "/v1/workspaces/ws_1/posts/post_4402");
}

/// EXT-62 (James, thread 18342 [18417]): an extension keeps its own files in the workspace and reads them back,
/// versioned (`files.put`, `files.list`, `files.get`), through core's routes for the extension the node runs: never one
/// it names. A bad path or too much text is refused before core is asked.
#[tokio::test]
async fn an_extension_keeps_its_own_files_and_reads_them_back() {
    let dir = Scratch::new("files");
    setup(&dir);
    let mut core = Mock::start(Opts::default()).await;
    let node = start(&dir, &core);
    let (_, hello, _, ctl) = core.hello(5.0).await.expect("hello");
    let running = frame(&mut core, 30.0, |f| f["t"] == "update" && f["extensions"][0]["state"] == "running").await;
    running.unwrap_or_else(|| panic!("demo never ran:\n{}", node.log_text()));

    let put = |path: &str, text: &str| json!(["files.put", {"path": path, "text": text}]);
    let get = |path: &str, version: Value| json!(["files.get", {"path": path, "version": version}]);
    let asks = json!([
        put("impacts/mb-607.json", "{\"status\": \"open\"}"),
        put("impacts/mb-607.json", "{\"status\": \"fixed\"}"),
        // the extension names another one's: the node asks for its own
        ["files.put", {"path": "recent.md", "text": "# Recent", "ext": "other"}],
        ["files.list", {"prefix": "impacts/"}],
        ["files.list", {}],
        get("impacts/mb-607.json", Value::Null),
        get("impacts/mb-607.json", json!(1)),
        get("impacts/mb-607.json", json!(3)),
        get("impacts/none.json", Value::Null),
        put("/etc/passwd", "x"),
        put("impacts/../../x", "x"),
        put("Impacts.json", "x"),
        put(&"x".repeat(201), "x"),
        put("impacts//x.toml", "x"),
        put("impacts/", "x"),
        ["files.put", {"path": "big.txt", "text": "x".repeat((256 << 10) + 1)}],
        ["files.put", {"path": "a.txt"}],
        ["files.list", {"prefix": "../"}],
        ["files.list", {"prefix": "impacts//"}],
        get("impacts/mb-607.json", json!(0)),
    ]);
    let answers = posts_job(&mut core, &ctl, &node, 540, json!({"post": false, "asks": asks, "calls": []})).await;
    let machine = hello["machine"].as_str().unwrap();
    assert_eq!(answers[0]["result"], json!({"path": "impacts/mb-607.json", "version": 1}), "{answers}");
    assert_eq!(answers[1]["result"], json!({"path": "impacts/mb-607.json", "version": 2}), "{answers}");
    assert_eq!(answers[2]["result"], json!({"path": "recent.md", "version": 1}), "{answers}");
    let impacts = json!({"files": [{"path": "impacts/mb-607.json", "version": 2, "by": {"id": "machine_1", "name": machine},
                                    "updatedAt": "2026-10-22T08:00:01Z"}]});
    assert_eq!(answers[3]["result"], impacts, "{answers}");
    let every: Vec<&str> =
        answers[4]["result"]["files"].as_array().unwrap().iter().filter_map(|f| f["path"].as_str()).collect();
    assert_eq!(every, ["impacts/mb-607.json", "recent.md"]);
    let newest = json!({"file": {"path": "impacts/mb-607.json", "version": 2, "text": "{\"status\": \"fixed\"}",
                                 "by": {"id": "machine_1", "name": machine}, "updatedAt": "2026-10-22T08:00:01Z"}});
    assert_eq!(answers[5]["result"], newest, "{answers}");
    assert_eq!(answers[6]["result"]["file"]["text"], "{\"status\": \"open\"}", "{answers}");
    let refused = |n: usize| answers[n]["error"]["message"].as_str().unwrap_or("").to_string();
    assert_eq!(refused(7), "no file impacts/mb-607.json at version 3");
    assert_eq!(refused(8), "no file impacts/none.json");
    let bad_path = "path: relative, at most 200 characters of a-z 0-9 . _ - /, with no .. or empty part";
    for n in 9..=14 {
        assert_eq!(refused(n), bad_path, "{answers}");
    }
    assert_eq!(refused(15), format!("text: at most 256 KiB, and this is {} bytes", (256 << 10) + 1));
    assert_eq!(answers[16]["result"], json!({"path": "a.txt", "version": 1}), "no text is the empty file: {answers}");
    let bad_prefix = "prefix: relative, at most 200 characters of a-z 0-9 . _ - /, with no .. or empty part";
    assert_eq!((refused(17), refused(18)), (bad_prefix.to_string(), bad_prefix.to_string()));
    assert_eq!(refused(19), "files.get's version is a number from 1");

    // core was asked for the good ones alone, each for demo on this machine
    let asked: Vec<Value> = core
        .history
        .lock()
        .unwrap()
        .iter()
        .filter(|f| f["path"].as_str().is_some_and(|p| p.starts_with("/v1/node/extfiles/")))
        .cloned()
        .collect();
    let paths: Vec<String> = asked.iter().map(|f| format!("{} {}", f["method"], f["path"]).replace('"', "")).collect();
    assert_eq!(
        paths,
        [
            "PUT /v1/node/extfiles/demo/impacts/mb-607.json",
            "PUT /v1/node/extfiles/demo/impacts/mb-607.json",
            "PUT /v1/node/extfiles/demo/recent.md",
            "GET /v1/node/extfiles/demo",
            "GET /v1/node/extfiles/demo",
            "GET /v1/node/extfiles/demo/impacts/mb-607.json",
            "GET /v1/node/extfiles/demo/impacts/mb-607.json",
            "GET /v1/node/extfiles/demo/impacts/mb-607.json",
            "GET /v1/node/extfiles/demo/impacts/none.json",
            "PUT /v1/node/extfiles/demo/a.txt",
        ]
    );
    assert!(asked.iter().all(|f| f["query"]["machine"] == machine), "{asked:?}");
    assert_eq!(asked[0]["body"], json!({"text": "{\"status\": \"open\"}"}));
    assert_eq!(asked[6]["query"]["version"], "1");
}

/// EXT-23 (docs/dev/review.md, "The node's socket"): something on the machine runs an extension's command over the
/// node's socket (`ext.call`), its params checked first, and waits on its events (`ext.wait`). A keyed event is kept per
/// key, so one key's change never answers another's wait, and never reaches core; a `failed`'s `code` comes back.
#[tokio::test]
async fn the_socket_calls_an_extensions_commands_and_waits_on_its_events() {
    let dir = Scratch::new("local");
    setup(&dir);
    let extra = r#"
[[commands]]
kind = "demo.change"
title = "Send events"
params = { type = "object" }

[[commands]]
kind = "demo.fail"
title = "Fail with a code"
params = { type = "object" }

[[commands]]
kind = "demo.typed"
title = "Typed params"
params = { type = "object", required = ["n"], additionalProperties = false, properties = { n = { type = "integer", minimum = 1 } } }

[[events]]
name = "demo.changed"
key = "item"
description = "An item changed: {item, rev}"

[[events]]
name = "demo.tick"
description = "A tick: {rev}"
"#;
    std::fs::write(dir.path("ext/demo/0.2.0/extension.toml"), format!("{MANIFEST}{extra}")).unwrap();
    let mut core = Mock::start(Opts::default()).await;
    let node = start(&dir, &core);
    let _ = core.hello(5.0).await.expect("hello");
    let running = frame(&mut core, 30.0, |f| f["t"] == "update" && f["extensions"][0]["state"] == "running").await;
    running.unwrap_or_else(|| panic!("demo never ran:\n{}", node.log_text()));
    let sock = node.socket.clone();
    let call = |id: u64, kind: &str, params: Value| json!({"id": id, "op": "ext.call", "extension": {"id": "demo"}, "kind": kind, "params": params});
    let wait = |id: u64, event: &str, key: Option<&str>, since: u64, timeout: u64| {
        let mut w = json!({"id": id, "op": "ext.wait", "extension": {"id": "demo"}, "event": event, "since": since, "timeout": timeout});
        if let Some(k) = key {
            w["key"] = json!(k);
        }
        w
    };

    // a command, answered on the line's id with what `done` gave
    let got = socket_op(&sock, call(1, "demo.echo", json!({"a": 1}))).await;
    assert_eq!(got, json!({"ok": true, "result": {"text": "echo", "kind": "demo.echo", "params": {"a": 1}}, "id": 1}));
    // params checked against the command's schema before the extension sees them
    let got = socket_op(&sock, call(2, "demo.typed", json!({"n": 0}))).await;
    assert_eq!(got, json!({"error": "params.n is 0, below 1", "code": "invalid", "id": 2}));
    let got = socket_op(&sock, call(3, "demo.typed", json!({"n": 2, "m": 1}))).await;
    assert_eq!(got, json!({"error": "params.m isn't one of its params", "code": "invalid", "id": 3}));
    let got = socket_op(&sock, call(4, "demo.typed", json!({"n": 2}))).await;
    assert_eq!(got["ok"], true, "{got}");
    // `failed`'s code passed on, and none when it gave none or one that isn't a short word
    let got = socket_op(&sock, call(5, "demo.fail", json!({"code": "stale"}))).await;
    assert_eq!(got, json!({"error": "the diff changed at rev 9: get the review again", "code": "stale", "id": 5}));
    let got = socket_op(&sock, call(6, "demo.fail", json!({}))).await;
    assert_eq!(got, json!({"error": "the diff changed at rev 9: get the review again", "id": 6}));
    let got = socket_op(&sock, call(7, "demo.fail", json!({"code": "Not A Code!"}))).await;
    assert_eq!(got, json!({"error": "the diff changed at rev 9: get the review again", "id": 7}));
    // what isn't there
    let got = socket_op(&sock, call(8, "demo.nope", json!({}))).await;
    assert_eq!(got, json!({"error": "demo.nope isn't a command of demo", "code": "not_found", "id": 8}));
    let got = socket_op(&sock, json!({"id": 9, "op": "ext.call", "extension": {"id": "nope"}, "kind": "nope.x"})).await;
    assert_eq!(got, json!({"error": "no extension nope runs here", "code": "not_found", "id": 9}));
    let got = socket_op(&sock, json!({"id": 10, "op": "ext.call", "extension": {"id": "demo"}})).await;
    assert_eq!(got, json!({"error": "say which kind", "code": "invalid", "id": 10}));

    // a wait with nothing sent yet: null at its timeout
    let got = socket_op(&sock, wait(11, "demo.changed", Some("a"), 0, 1)).await;
    assert_eq!(got, json!({"ok": true, "data": null, "timeout": true, "id": 11}));
    // a wait on a, answered by a's change and not by b's sent just before it
    let waiting = tokio::spawn({
        let sock = sock.clone();
        let w = wait(12, "demo.changed", Some("a"), 0, 15);
        async move { socket_op(&sock, w).await }
    });
    tokio::time::sleep(Duration::from_millis(300)).await;
    let data = json!([{"item": "b", "rev": 5}, {"item": "a", "rev": 1}]);
    let got = socket_op(&sock, call(13, "demo.change", json!({"event": "demo.changed", "data": data}))).await;
    assert_eq!(got["result"], json!({"sent": 2}), "{got}");
    let got = waiting.await.unwrap();
    assert_eq!(got, json!({"ok": true, "data": {"item": "a", "rev": 1}, "id": 12}));
    // b's kept beside it: a later rev at once, an old one waits out its timeout
    let got = socket_op(&sock, wait(14, "demo.changed", Some("b"), 4, 15)).await;
    assert_eq!(got, json!({"ok": true, "data": {"item": "b", "rev": 5}, "id": 14}));
    let got = socket_op(&sock, wait(15, "demo.changed", Some("a"), 1, 1)).await;
    assert_eq!(got, json!({"ok": true, "data": {"item": "a", "rev": 1}, "timeout": true, "id": 15}));
    // a plain event, by name
    socket_op(&sock, call(16, "demo.change", json!({"event": "demo.tick", "data": [{"rev": 3}]}))).await;
    let got = socket_op(&sock, wait(17, "demo.tick", None, 2, 15)).await;
    assert_eq!(got, json!({"ok": true, "data": {"rev": 3}, "id": 17}));
    // a wait that doesn't say what it needs
    let got = socket_op(&sock, wait(18, "demo.changed", None, 0, 1)).await;
    assert_eq!(got, json!({"error": "demo.changed is kept by its item: say which key", "code": "invalid", "id": 18}));
    let got = socket_op(&sock, wait(19, "demo.tick", Some("a"), 0, 1)).await;
    assert_eq!(got, json!({"error": "demo.tick has no key", "code": "invalid", "id": 19}));
    let got = socket_op(&sock, wait(20, "demo.nope", None, 0, 1)).await;
    assert_eq!(got, json!({"error": "demo has no event demo.nope", "code": "not_found", "id": 20}));
    let got = socket_op(&sock, json!({"id": 21, "op": "ext.wait", "extension": {"id": "demo"}, "event": "demo.tick"})).await;
    assert_eq!(got, json!({"error": "say since which rev", "code": "invalid", "id": 21}));

    // keyed events are the node's alone: what it reports of the extension has the plain one, never a keyed one
    let got = socket_op(&sock, json!({"id": 22, "op": "node.extensions"})).await;
    let events = &got["extensions"][0]["events"];
    assert_eq!(events["demo.tick"], json!({"rev": 3}), "{got}");
    assert!(events.get("demo.changed").is_none(), "{got}");
    // core never sees these, so the node's log has a line for each call that ran, never its params (shipwright,
    // thread 17734 [17780])
    let log = node.log_text();
    assert!(log.contains("ext.call demo demo.echo: ok in "), "{log}");
    assert!(log.contains("ext.call demo demo.fail: stale in "), "{log}");
    assert!(log.contains("ext.call demo demo.typed: ok in ") && !log.contains("\"n\""), "{log}");
    // and nothing of it went to core: no request for any of these calls (the socket's calls are local)
    let history = core.history.lock().unwrap();
    assert!(!history.iter().any(|f| f.to_string().contains("demo.changed")), "{history:?}");
}

/// One session line on the node's socket, as the relay sends it: a JSON-RPC call to the board's MCP server, the
/// node's answer (status and body).
async fn session_rpc(path: &Path, id: u64, method: &str, params: Value) -> Value {
    let line = json!({"id": id, "headers": {"authorization": "Bearer agent-token", "x-mb-session": "sess-1"},
                      "body": {"jsonrpc": "2.0", "id": id, "method": method, "params": params}});
    socket_op(path, line).await
}

/// EXT-238: a `machine = true` tool takes a `machine` the command never sees. Its job on another machine is waited for
/// through core: a `job_ended` frame answers the call at once, done, failed or cancelled, and when none comes the node
/// asks GetJob within a few seconds. Left out, the machine is this one, as for any tool.
#[tokio::test]
async fn a_machine_tool_runs_on_another_machine_and_hears_it_end() {
    let dir = Scratch::new("machinetool");
    setup(&dir);
    let extra = r#"
[[commands]]
kind = "demo.where"
title = "Has a machine of its own"
params = { type = "object", properties = { machine = { type = "string" } } }

[[tools]]
name = "demo_echo"
command = "demo.echo"
description = "Echo what it is given"
returns = "result"
machine = true

[[tools]]
name = "demo_where"
command = "demo.where"
description = "A command with a machine param of its own"
machine = true
"#;
    std::fs::write(dir.path("ext/demo/0.2.0/extension.toml"), format!("{MANIFEST}{extra}")).unwrap();
    let mut core = Mock::start(Opts::default()).await;
    let node = start(&dir, &core);
    let (_, _hello, _, ctl) = core.hello(5.0).await.expect("hello");
    let running = frame(&mut core, 30.0, |f| f["t"] == "update" && f["extensions"][0]["state"] == "running").await;
    running.unwrap_or_else(|| panic!("demo never ran:\n{}", node.log_text()));
    let sock = node.socket.clone();

    // the tool's schema gains `machine`; one whose command has its own is left out
    let listed = session_rpc(&sock, 1, "tools/list", json!({})).await;
    assert_eq!(tool_names(&listed), ["echo", "demo_taken", "demo_echo"], "{listed}");
    let schema = &listed["body"]["result"]["tools"][2]["inputSchema"];
    assert_eq!(schema["properties"]["machine"]["type"], "string", "{schema}");

    // on another machine: create_job names it, the command's params are without it, and the frame ends the wait
    let call = |id: u64, args: Value| {
        let sock = sock.clone();
        tokio::spawn(async move {
            session_rpc(&sock, id, "tools/call", json!({"name": "demo_echo", "arguments": args})).await
        })
    };
    let waiting = call(2, json!({"x": 1, "job": 760, "machine": "studio"}));
    let made = core
        .call(10.0, |f| f["path"] == "/mcp" && f["body"]["params"]["name"] == "create_job")
        .await
        .unwrap_or_else(|| panic!("no create_job:\n{}", node.log_text()));
    let ask = &made["body"]["params"]["arguments"];
    assert_eq!(ask["machine"], "studio", "{ask}");
    assert_eq!(ask["params"], json!({"extension": {"x": 1, "job": 760}}), "the command never sees `machine`");
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(!waiting.is_finished(), "it waits for the job");
    let began = std::time::Instant::now();
    ctl.send(Ctl::Send(json!({"t": "job_ended", "id": 760, "kind": "demo.echo", "status": "done", "message": "ok",
                              "result": {"text": "from studio"}})))
        .unwrap();
    let got = waiting.await.unwrap();
    assert_eq!(got["body"]["result"], json!({"content": [{"type": "text", "text": "from studio"}], "isError": false}));
    assert!(began.elapsed() < Duration::from_secs(1), "the frame answers it, not a poll: {:?}", began.elapsed());

    // failed and cancelled there: an error that says which, and why
    for (job, status, message) in [(761, "failed", "no such window"), (762, "cancelled", "")] {
        let waiting = call(3, json!({"job": job, "machine": "studio"}));
        core.call(10.0, |f| f["body"]["params"]["arguments"]["params"]["extension"]["job"] == job).await.unwrap();
        ctl.send(Ctl::Send(json!({"t": "job_ended", "id": job, "kind": "demo.echo", "status": status,
                                  "message": message, "result": null})))
            .unwrap();
        let got = waiting.await.unwrap();
        let result = &got["body"]["result"];
        assert_eq!(result["isError"], true, "{got}");
        let text = result["content"][0]["text"].as_str().unwrap();
        assert!(text.contains(&format!("job_{job} {status}")) && text.contains(message), "{text}");
    }

    // no frame (a missed one, an older core, an asker core can't place): GetJob is asked within a few seconds
    let began = std::time::Instant::now();
    let got = call(4, json!({"job": 780, "machine": "studio"})).await.unwrap();
    assert_eq!(got["body"]["result"]["content"][0]["text"], "asked", "{got}");
    assert!(began.elapsed() < Duration::from_secs(6), "asked soon: {:?}", began.elapsed());
    let asked = core.call(5.0, |f| f["path"] == "/v1/workspaces/ws_1/jobs/job_780").await.expect("GetJob");
    assert_eq!(asked["headers"]["authorization"], "Bearer agent-token", "as the session's agent");

    // a machine that isn't running it is core's refusal, as it says it
    let got = call(5, json!({"refuse": true, "machine": "attic"})).await.unwrap();
    let text = got["body"]["result"]["content"][0]["text"].as_str().unwrap().to_string();
    assert!(got["body"]["result"]["isError"] == true && text.contains("attic isn't running Demo right now"), "{got}");

    // a machine that isn't a name is refused here; none given is this machine, heard as before
    let got = call(6, json!({"machine": 7})).await.unwrap();
    assert_eq!(got["body"]["result"]["isError"], true, "{got}");
    let waiting = call(7, json!({"job": 763}));
    let made = core.call(10.0, |f| f["body"]["params"]["arguments"]["params"]["extension"]["job"] == 763).await.unwrap();
    let here = made["body"]["params"]["arguments"]["machine"].as_str().unwrap().to_string();
    assert!(!here.is_empty() && here != "studio", "{made}");
    ctl.send(Ctl::Send(json!({"t": "command", "id": 763, "kind": "demo.echo", "params": {"job": 763}}))).unwrap();
    assert_eq!(waiting.await.unwrap()["body"]["result"]["content"][0]["text"], "echo");
}

/// EXT-245: a `result` call hands its job's answer over itself, so it tells create_job how long it waits and core
/// posts the agent no notice meanwhile. A call that stops waiting without handing the answer over says so on the job
/// (`unheard`), which brings core's notice back: one that gave up, and one whose session had gone when the job ended.
#[tokio::test]
async fn a_result_tool_says_when_its_answer_went_unheard() {
    let dir = Scratch::new("unheardtool");
    setup(&dir);
    let extra = "\n[[tools]]\nname = \"demo_echo\"\ncommand = \"demo.echo\"\ndescription = \"Echo\"\n\
                 returns = \"result\"\nmachine = true\n";
    std::fs::write(dir.path("ext/demo/0.2.0/extension.toml"), format!("{MANIFEST}{extra}")).unwrap();
    let mut core = Mock::start(Opts::default()).await;
    let node = start_env(&dir, &core, &[("POINTMAN_TOOL_WAIT_MS", Path::new("2500"))]);
    let (_, _hello, _, ctl) = core.hello(5.0).await.expect("hello");
    let running = frame(&mut core, 30.0, |f| f["t"] == "update" && f["extensions"][0]["state"] == "running").await;
    running.unwrap_or_else(|| panic!("demo never ran:\n{}", node.log_text()));
    let sock = node.socket.clone();
    let call = |id: u64, job: i64| {
        let sock = sock.clone();
        let args = json!({"job": job, "machine": "studio"});
        tokio::spawn(async move {
            session_rpc(&sock, id, "tools/call", json!({"name": "demo_echo", "arguments": args})).await
        })
    };
    let ended = |job: i64| {
        json!({"t": "job_ended", "id": job, "kind": "demo.echo", "status": "done", "message": "ok", "result": {"text": "hi"}})
    };
    let unheard = |job: i64| move |f: &Value| {
        f["method"] == "PATCH" && f["path"].as_str().is_some_and(|p| p.ends_with(&format!("/requests/{job}")))
    };

    // answered: the wait is said to core, and nothing more
    let waiting = call(1, 790);
    let made = core.call(10.0, |f| f["body"]["params"]["name"] == "create_job").await.expect("create_job");
    assert_eq!(made["body"]["params"]["arguments"]["waited_for"], "2.5s", "{made}");
    ctl.send(Ctl::Send(ended(790))).unwrap();
    assert_eq!(waiting.await.unwrap()["body"]["result"]["content"][0]["text"], "hi");

    // its session gone when the job ends: nobody took the answer
    let waiting = call(2, 791);
    core.call(10.0, |f| f["body"]["params"]["arguments"]["params"]["extension"]["job"] == 791).await.unwrap();
    waiting.abort();
    tokio::time::sleep(Duration::from_millis(300)).await;
    ctl.send(Ctl::Send(ended(791))).unwrap();
    let said = core.call(5.0, unheard(791)).await.unwrap_or_else(|| panic!("no word on 791:\n{}", node.log_text()));
    assert_eq!(said["body"], json!({"unheard": true}), "{said}");

    // it gave up waiting: the job is still going, and core is told the answer wasn't handed over
    let got = call(3, 792).await.unwrap();
    let text = got["body"]["result"]["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("job_792 is still going on studio"), "{text}");
    assert_eq!(core.call(5.0, unheard(792)).await.expect("a word on 792")["body"], json!({"unheard": true}));
    assert!(core.call(0.5, unheard(790)).await.is_none(), "an answered call says nothing more");
}

fn tool_names(answer: &Value) -> Vec<&str> {
    answer["body"]["result"]["tools"].as_array().unwrap().iter().filter_map(|t| t["name"].as_str()).collect()
}

/// EXT-108: the `[[tools]]` of an extension running here are every agent's tools of the board's server: listed after
/// core's, left out when the extension stops or the name is core's, and a call is core's create_job for this machine as
/// the agent, answered with the job's result, its failure, or (accepted) its id.
#[tokio::test]
async fn a_running_extensions_tools_are_every_agents_tools() {
    let dir = Scratch::new("tools");
    setup(&dir);
    let extra = r#"
[[commands]]
kind = "demo.fail"
title = "Fail with a code"
params = { type = "object" }

[[tools]]
name = "demo_echo"
command = "demo.echo"
description = "Echo what it is given"
returns = "result"

[[tools]]
name = "demo_fail"
command = "demo.fail"
description = "Fail with a reason"
returns = "result"

[[tools]]
name = "demo_publish"
command = "demo.publish"
description = "Publish, and say when it's queued"

[[tools]]
name = "demo_taken"
command = "demo.echo"
description = "Takes the name of one of core's tools"
"#;
    std::fs::write(dir.path("ext/demo/0.2.0/extension.toml"), format!("{MANIFEST}{extra}")).unwrap();
    let mut core = Mock::start(Opts::default()).await;
    let node = start(&dir, &core);
    let (_, _hello, _, ctl) = core.hello(5.0).await.expect("hello");
    let running = frame(&mut core, 30.0, |f| f["t"] == "update" && f["extensions"][0]["state"] == "running").await;
    running.unwrap_or_else(|| panic!("demo never ran:\n{}", node.log_text()));
    let sock = node.socket.clone();

    // listed after core's, whatever the session (this one has no x-mb-session of the node's own kind either)
    let listed = session_rpc(&sock, 1, "tools/list", json!({})).await;
    assert_eq!(tool_names(&listed), ["echo", "demo_taken", "demo_echo", "demo_fail", "demo_publish"], "{listed}");
    let tools = listed["body"]["result"]["tools"].as_array().unwrap();
    assert_eq!(tools[1]["description"], "A core tool a demo_ name could clash with", "core's demo_taken stays");
    assert_eq!(tools[2]["description"], "Echo what it is given");
    assert_eq!(tools[2]["inputSchema"], json!({"type": "object"}));
    let bare = socket_op(
        &sock,
        json!({"id": 2, "headers": {"authorization": "Bearer agent-token"},
               "body": {"jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {}}}),
    )
    .await;
    assert_eq!(tool_names(&bare), ["echo", "demo_taken", "demo_echo", "demo_fail", "demo_publish"], "{bare}");
    // the clash is in node health, and in the log
    let health = socket_op(&sock, json!({"id": 3, "op": "node.health"})).await;
    let part = health["parts"].as_array().unwrap().iter().find(|p| p["id"] == "extension/demo/tool-demo_taken");
    let part = part.unwrap_or_else(|| panic!("{health}"));
    assert_eq!(part["state"], "failing", "{part}");
    assert!(part["why"].as_str().unwrap().contains("a tool of the board's or the node's has that name"), "{part}");
    assert!(node.log_text().contains("tool demo_taken: a tool of the board's or the node's has that name"));

    // a call with `result` is core's create_job for this machine, as the agent, then waits for the job
    let waiting = tokio::spawn({
        let sock = sock.clone();
        async move {
            session_rpc(&sock, 4, "tools/call", json!({"name": "demo_echo", "arguments": {"x": 1, "job": 701}})).await
        }
    });
    let made = core
        .call(10.0, |f| f["path"] == "/mcp" && f["body"]["params"]["name"] == "create_job")
        .await
        .unwrap_or_else(|| panic!("no create_job:\n{}", node.log_text()));
    let ask = &made["body"]["params"]["arguments"];
    assert_eq!(ask["kind"], "demo.echo");
    assert_eq!(ask["params"], json!({"extension": {"x": 1, "job": 701}}));
    assert!(ask["machine"].as_str().is_some_and(|m| !m.is_empty()), "{ask}");
    assert_eq!(made["headers"]["authorization"], "Bearer agent-token", "the agent's own token");
    assert_eq!(made["headers"]["x-mb-session"], "sess-1");
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(!waiting.is_finished(), "it waits for the job");
    ctl.send(Ctl::Send(json!({"t": "command", "id": 701, "kind": "demo.echo", "params": {"x": 1, "job": 701}})))
        .unwrap();
    let got = waiting.await.unwrap();
    assert_eq!(got["status"], 200, "{got}");
    assert_eq!(got["body"]["id"], 4);
    assert_eq!(got["body"]["result"], json!({"content": [{"type": "text", "text": "echo"}], "isError": false}), "{got}");

    // a job that fails answers with why, as an error
    let waiting = tokio::spawn({
        let sock = sock.clone();
        async move { session_rpc(&sock, 5, "tools/call", json!({"name": "demo_fail", "arguments": {"job": 702}})).await }
    });
    core.call(10.0, |f| f["body"]["params"]["arguments"]["params"]["extension"]["job"] == 702).await.unwrap();
    ctl.send(Ctl::Send(json!({"t": "command", "id": 702, "kind": "demo.fail", "params": {"job": 702}}))).unwrap();
    let got = waiting.await.unwrap();
    let result = &got["body"]["result"];
    assert_eq!(result["isError"], true, "{got}");
    let text = result["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("job_702") && text.contains("the diff changed at rev 9"), "{text}");

    // a job that ended before the call looked for it is found all the same
    ctl.send(Ctl::Send(json!({"t": "command", "id": 703, "kind": "demo.echo", "params": {"job": 703}}))).unwrap();
    core.call(10.0, |f| f["path"] == "/v1/node/requests/703" && f["body"]["status"] == "done").await.unwrap();
    let got = session_rpc(&sock, 6, "tools/call", json!({"name": "demo_echo", "arguments": {"job": 703}})).await;
    assert_eq!(got["body"]["result"]["content"][0]["text"], "echo", "{got}");

    // `accepted`: the job's id at once, with nothing waited for
    let got = session_rpc(&sock, 7, "tools/call", json!({"name": "demo_publish", "arguments": {"job": 720}})).await;
    let result = &got["body"]["result"];
    assert_eq!(result["isError"], false, "{got}");
    assert!(result["content"][0]["text"].as_str().unwrap().contains("job_720"), "{got}");

    // what core refuses, said as it says it
    let got = session_rpc(&sock, 8, "tools/call", json!({"name": "demo_echo", "arguments": {"refuse": true}})).await;
    let result = &got["body"]["result"];
    assert_eq!(result["isError"], true, "{got}");
    assert!(result["content"][0]["text"].as_str().unwrap().contains("isn't running Demo right now"), "{got}");

    // a name that isn't one of the extension's is core's
    let got = session_rpc(&sock, 9, "tools/call", json!({"name": "demo_taken", "arguments": {"text": "hi"}})).await;
    assert_eq!(got["body"]["result"]["content"][0]["text"], "hi", "core's demo_taken answered, not a job: {got}");

    // stopped (no longer one it runs): no tools of its own in the list
    std::fs::write(
        dir.path("agent.toml"),
        format!("extensions = []\nextensions_dir = \"{}\"\n", dir.path("ext").display()),
    )
    .unwrap();
    let fix =
        socket_op(&sock, json!({"id": 10, "op": "node.fix", "part": "extension/demo", "action": "restart"})).await;
    assert_eq!(fix["ok"], true, "{fix}");
    let listed = session_rpc(&sock, 11, "tools/list", json!({})).await;
    assert_eq!(tool_names(&listed), ["echo", "demo_taken"], "{listed}");
}

/// `pointman-node update --kinds` changes the node's own kinds: its extensions' stay, and their next offer
/// keeps the new list rather than going back to `--kinds` (ttydirect, thread 6653 [7869]).
#[tokio::test]
async fn an_update_keeps_the_extensions_kinds() {
    let dir = Scratch::new("ext-update");
    setup(&dir);
    let mut core = Mock::start(Opts::default()).await;
    let node = start(&dir, &core);
    core.hello(5.0).await.expect("hello");
    let running = frame(&mut core, 30.0, |f| f["t"] == "update" && f["extensions"][0]["state"] == "running").await;
    running.unwrap_or_else(|| panic!("no update with demo running:\n{}", node.log_text()));
    node.socket_ready().await;
    let kinds_of = |f: &Value| -> Vec<String> {
        f["kinds"].as_array().unwrap().iter().filter_map(Value::as_str).map(String::from).collect()
    };

    let out = std::process::Command::new(env!("CARGO_BIN_EXE_pointman"))
        .args(["update", "--kinds", "rescan", "--socket"])
        .arg(&node.socket)
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let said = String::from_utf8(out.stdout).unwrap();
    assert!(said.contains("rescan") && said.contains("demo.echo"), "{said}");
    let update = frame(&mut core, 5.0, |f| f["t"] == "update").await.expect("an update frame");
    let kinds = kinds_of(&update);
    for k in ["rescan", "demo.echo", "demo.publish", "publish", "credential.sign_in"] {
        assert!(kinds.contains(&k.to_string()), "{k} missing from {kinds:?}");
    }
    assert!(!kinds.contains(&"node_ping".to_string()), "{kinds:?}");
    assert_eq!(update["extensions"], json!([{"id": "demo", "version": "0.2.0", "state": "running"}]));

    // the extensions' next offer (demo turned off, as `pointman remove` does: installed, it runs unless it's off)
    // starts from the updated list, not `--kinds`
    std::fs::create_dir_all(dir.path("state/extensions")).unwrap();
    std::fs::write(dir.path("state/extensions/enabled.json"), r#"{"on": [], "off": ["demo"]}"#).unwrap();
    let off = frame(&mut core, 30.0, |f| {
        f["t"] == "update" && f["extensions"] != json!([{"id": "demo", "version": "0.2.0", "state": "running"}])
    })
    .await;
    let kinds = kinds_of(&off.unwrap_or_else(|| panic!("demo didn't stop:\n{}", node.log_text())));
    assert!(kinds.contains(&"rescan".to_string()), "{kinds:?}");
    assert!(!kinds.contains(&"node_ping".to_string()) && !kinds.contains(&"demo.echo".to_string()), "{kinds:?}");
}

/// A behaviour runs no process, so no host says it's here: the node says so itself, `installed` with its version,
/// beside what runs, so core lists it on this node (patchbay, thread 9921 [12884]). Turned off, it goes.
#[tokio::test]
async fn a_behaviour_is_said_to_be_installed() {
    let dir = Scratch::new("ext-behaviour");
    setup(&dir);
    let root = dir.path("ext/terse/0.1.0");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("SKILL.md"), "Say less.\n").unwrap();
    std::fs::write(
        root.join("extension.toml"),
        "[extension]\nid = \"terse\"\nname = \"Terse\"\nversion = \"0.1.0\"\npublisher = \"aurelio\"\n\
         summary = \"Short answers.\"\n\n[behavior]\n",
    )
    .unwrap();
    let mut core = Mock::start(Opts::default()).await;
    let node = start(&dir, &core);
    core.hello(5.0).await.expect("hello");
    let both = json!([{"id": "demo", "version": "0.2.0", "state": "running"},
                      {"id": "terse", "version": "0.1.0", "state": "installed"}]);
    frame(&mut core, 30.0, |f| f["t"] == "update" && f["extensions"] == both)
        .await
        .unwrap_or_else(|| panic!("no update with demo running and terse installed:\n{}", node.log_text()));
    assert!(!node.log_text().contains("extension terse can't start"), "{}", node.log_text());

    // turned off, as `pointman remove` does: it's no longer said
    std::fs::create_dir_all(dir.path("state/extensions")).unwrap();
    std::fs::write(dir.path("state/extensions/enabled.json"), r#"{"on": [], "off": ["terse"]}"#).unwrap();
    frame(&mut core, 30.0, |f| {
        f["t"] == "update" && f["extensions"] == json!([{"id": "demo", "version": "0.2.0", "state": "running"}])
    })
    .await
    .unwrap_or_else(|| panic!("terse was still said after it was turned off:\n{}", node.log_text()));
}

/// An agent profile (AP1, MB-399) runs no process either: it's said to be `installed` as a behaviour is, so
/// `pointman list` shows it on this node, and nothing tries to start it.
#[tokio::test]
async fn a_profile_is_said_to_be_installed() {
    let dir = Scratch::new("ext-profile");
    setup(&dir);
    let root = dir.path("ext/loupe/0.3.0");
    std::fs::create_dir_all(root.join("skills")).unwrap();
    std::fs::write(root.join("AGENT.md"), "You design.\n").unwrap();
    std::fs::write(
        root.join("extension.toml"),
        "[extension]\nid = \"loupe\"\nname = \"Loupe\"\nversion = \"0.3.0\"\npublisher = \"pointman-ai\"\n\
         summary = \"A designer.\"\n\n[agent]\npersona = \"AGENT.md\"\nharnesses = [\"claude\"]\n\
         description = \"Designs things.\"\n",
    )
    .unwrap();
    let mut core = Mock::start(Opts::default()).await;
    let node = start(&dir, &core);
    core.hello(5.0).await.expect("hello");
    let both = json!([{"id": "demo", "version": "0.2.0", "state": "running"},
                      {"id": "loupe", "version": "0.3.0", "state": "installed"}]);
    frame(&mut core, 30.0, |f| f["t"] == "update" && f["extensions"] == both)
        .await
        .unwrap_or_else(|| panic!("no update with demo running and loupe installed:\n{}", node.log_text()));
    assert!(!node.log_text().contains("extension loupe can't start"), "{}", node.log_text());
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

/// Its settings (MB-383): agent.toml's table moves to `<xdg>/pointman/extensions/demo/config.toml` at the
/// node's first start, the file has every key, and `initialize` gives the settings and the folder. An edit
/// starts it again with the new ones; a bad value or a table back in agent.toml keeps it stopped, and node
/// health says which key and why.
#[tokio::test]
async fn its_settings_are_a_file_of_its_own() {
    let dir = Scratch::new("extconf");
    setup(&dir);
    let manifest = format!(
        "{MANIFEST}\n[settings]\ntype = \"object\"\n\
         [settings.properties.greeting]\ntype = \"string\"\ntitle = \"Greeting\"\ndefault = \"hi\"\n\
         [settings.properties.count]\ntype = \"integer\"\nminimum = 1\ndefault = 3\n"
    );
    std::fs::write(dir.path("ext/demo/0.2.0/extension.toml"), manifest).unwrap();
    let agent = dir.path("agent.toml");
    let before = std::fs::read_to_string(&agent).unwrap();
    // one that can move, and one that can't (an id that isn't one): it stays, and health says why
    std::fs::write(
        &agent,
        format!(
            "{before}\n# a comment above, kept\n[extension_settings.demo]\ngreeting = \"hello\"\n\n\
             [extension_settings.open-design]\npath = \"~/od\"\n"
        ),
    )
    .unwrap();
    let mut core = Mock::start(Opts::default()).await;
    let node = start(&dir, &core);
    let _ = core.hello(5.0).await.expect("hello");
    frame(&mut core, 30.0, |f| f["t"] == "update" && f["extensions"][0]["state"] == "running")
        .await
        .unwrap_or_else(|| panic!("not running:\n{}", node.log_text()));

    // moved once: the table is in its file, out of agent.toml, and agent.toml was kept as it was
    let file = dir.path("xdg/pointman/extensions/demo/config.toml");
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.contains("\ngreeting = \"hello\"\n") && text.contains("\n# count = 3\n"), "{text}");
    let now = std::fs::read_to_string(&agent).unwrap();
    assert!(!now.contains("[extension_settings.demo]") && !now.contains("greeting"), "{now}");
    assert!(now.contains("# a comment above, kept\n") && now.contains("[extension_settings.open-design]"), "{now}");
    let backup = std::fs::read_dir(dir.0.clone())
        .unwrap()
        .filter_map(Result::ok)
        .find(|e| e.file_name().to_string_lossy().starts_with("agent.toml.bak-extconf-"))
        .expect("agent.toml kept");
    assert!(std::fs::read_to_string(backup.path()).unwrap().contains("[extension_settings.demo]"));
    assert!(dir.path("state/extensions/settings-moved.json").exists());

    let health = socket_op(&node.socket, json!({"id": 9, "op": "node.health"})).await;
    let stuck =
        health["parts"].as_array().unwrap().iter().find(|p| p["id"] == "extension_settings/open-design").cloned();
    let stuck = stuck.unwrap_or_else(|| panic!("{health}"));
    let why = stuck["why"].as_str().unwrap();
    assert_eq!((stuck["state"].as_str(), stuck["needs"].clone()), (Some("failing"), json!([])), "{stuck}");
    assert!(why.contains("isn't an extension's id") && why.contains("still the only copy"), "{why}");

    // what initialize gave it
    let status = |node: &Node| {
        let socket = node.socket.clone();
        async move {
            let got = socket_op(&socket, json!({"id": 1, "op": "node.extensions"})).await;
            got["extensions"][0].clone()
        }
    };
    let demo = status(&node).await;
    assert_eq!(demo["events"]["demo.status"]["settings"], json!({"greeting": "hello"}), "{demo}");
    assert_eq!(demo["events"]["demo.status"]["config_dir"], json!(dir.path("xdg/pointman/extensions/demo")));

    // an edit starts it again with the new settings
    std::fs::write(&file, text.replace("# count = 3", "count = 5")).unwrap();
    let mut seen = Value::Null;
    for _ in 0..100 {
        seen = status(&node).await;
        if seen["events"]["demo.status"]["settings"] == json!({"greeting": "hello", "count": 5}) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(seen["events"]["demo.status"]["settings"], json!({"count": 5, "greeting": "hello"}), "{seen}");
    assert_eq!(seen["state"], "running");

    // a value its schema refuses keeps it stopped, and node health says which and why
    std::fs::write(&file, text.replace("# count = 3", "count = 0")).unwrap();
    let held = frame(&mut core, 10.0, |f| f["t"] == "update" && f["extensions"][0]["state"] == "failed").await;
    held.unwrap_or_else(|| panic!("not kept stopped:\n{}", node.log_text()));
    let health = socket_op(&node.socket, json!({"id": 2, "op": "node.health"})).await;
    let part = health["parts"].as_array().unwrap().iter().find(|p| p["id"] == "extension/demo").cloned().unwrap();
    assert_eq!((part["state"].as_str(), part["needs"].clone()), (Some("failing"), json!([])), "{part}");
    let why = part["why"].as_str().unwrap();
    assert!(why.contains("demo/config.toml: count must be at least 1 (it's 0)"), "{why}");
    assert!(status(&node).await["error"].as_str().unwrap().contains("count must be at least 1"));

    // fixed: it runs again
    std::fs::write(&file, text.replace("# count = 3", "count = 2")).unwrap();
    frame(&mut core, 10.0, |f| f["t"] == "update" && f["extensions"][0]["state"] == "running")
        .await
        .unwrap_or_else(|| panic!("not started again:\n{}", node.log_text()));

    // a table back in agent.toml isn't read: it's an error until it's gone
    let now = std::fs::read_to_string(&agent).unwrap();
    std::fs::write(&agent, format!("{now}\n[extension_settings.demo]\ncount = 4\n")).unwrap();
    frame(&mut core, 10.0, |f| f["t"] == "update" && f["extensions"][0]["state"] == "failed")
        .await
        .unwrap_or_else(|| panic!("a table in agent.toml didn't stop it:\n{}", node.log_text()));
    let error = status(&node).await["error"].as_str().unwrap_or_default().to_string();
    assert!(error.contains("agent.toml's [extension_settings.demo] isn't read: demo's settings are in"), "{error}");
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

/// uv where this machine has it, given to the node ($POINTMAN_UV: it never runs PATH's itself); a test of uv's
/// Pythons passes without.
fn uv() -> Option<std::path::PathBuf> {
    let on_path =
        std::env::var_os("PATH").and_then(|p| std::env::split_paths(&p).map(|d| d.join("uv")).find(|u| u.is_file()));
    let home = std::env::var("HOME").unwrap_or_default();
    let known = [format!("{home}/.local/bin/uv"), "/opt/homebrew/bin/uv".into(), "/usr/local/bin/uv".into()];
    let uv = on_path.or_else(|| known.iter().map(std::path::PathBuf::from).find(|p| p.is_file()));
    if uv.is_none() {
        eprintln!("no uv on this machine: skipped");
    }
    uv
}

/// A node whose extensions get their Python from `uv` (no `$POINTMAN_EXTENSIONS_PYTHON`).
fn start_on_uv(dir: &Scratch, core: &Mock, uv: &std::path::Path) -> Node {
    let config = dir.path("agent.toml");
    let allow = dir.path("allow.toml");
    let state = dir.path("state");
    let sdk = dir.path("sdk");
    Node::start_with_env(
        dir,
        &core.url(),
        TOKEN,
        &["--extensions", "--config", config.to_str().unwrap(), "--allow-file", allow.to_str().unwrap()],
        &[("POINTMAN_AGENT_STATE", &state), ("POINTMAN_EXTENSIONS_SDK", &sdk), ("POINTMAN_UV", uv)],
    )
}

/// A Python extension runs on uv's Python of its version, or, with a lockfile, on an environment of its
/// own made from it in its state folder (MB-379 step 2, thread 5827 [6687]): never the uv tool's.
#[tokio::test]
async fn a_python_extension_runs_on_uvs_python_or_its_own_environment_from_its_lockfile() {
    let Some(uv) = uv() else { return };
    for locked in [false, true] {
        let dir = Scratch::new(if locked { "ext-uvlock" } else { "ext-uv" });
        setup(&dir);
        let root = dir.path("ext/demo/0.2.0");
        if locked {
            // no packages, so uv locks and syncs it offline
            std::fs::write(
                root.join("pyproject.toml"),
                "[project]\nname = \"demo\"\nversion = \"0.2.0\"\nrequires-python = \">=3.12\"\ndependencies = []\n",
            )
            .unwrap();
            let out =
                std::process::Command::new(&uv).args(["lock", "--offline", "--project"]).arg(&root).output().unwrap();
            assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        }
        let mut core = Mock::start(Opts::default()).await;
        let node = start_on_uv(&dir, &core, &uv);
        let (_, _hello, _, ctl) = core.hello(5.0).await.expect("hello");
        let update = frame(&mut core, 60.0, |f| f["t"] == "update" && f["extensions"][0]["state"] == "running").await;
        update.unwrap_or_else(|| panic!("demo never ran on uv's Python:\n{}", node.log_text()));
        ctl.send(Ctl::Send(json!({"t": "command", "id": 601, "kind": "demo.echo", "params": {"x": 1}}))).unwrap();
        let done = core.call(10.0, |f| f["path"] == "/v1/node/requests/601" && f["body"]["status"] == "done").await;
        done.unwrap_or_else(|| panic!("no report:\n{}", node.log_text()));
        let env = dir.path("state/extensions/demo/venv");
        assert_eq!(env.join(".pointman-synced").is_file(), locked, "its own environment only with a lockfile");
        assert_eq!(node.log_text().contains("extension demo: its environment made from its uv.lock"), locked);
        assert!(!root.join(".venv").exists(), "nothing written into the extension's own folder");
    }
}
