//! Adding and removing extensions from the apps on the Rust node (MB-351), end to end: core asks over the
//! stream (`extension.install`, `extension.remove`), and the node fetches the package from the same core
//! over HTTP, checks it, unpacks it in a scratch extensions folder and starts it, with no allowlist to name it
//! (James, thread 649 [12181]). Each test has its own home, state folder, allowlist and agent.toml: never this
//! machine's.

// Unix only for now: these drive the node through its Unix socket, signals and sh stand-ins (MB-359).
#![cfg(unix)]

mod mock;

use std::collections::HashMap;
use std::io::Write;
use std::net::SocketAddr;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use mock::{Ctl, Event, Mock, Node, Opts, Scratch, TOKEN};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const SCRIPT: &str = r#"
import json, sys
for line in sys.stdin:
    m = json.loads(line)
    meth, p, i = m.get("method"), m.get("params") or {}, m.get("id")
    say = lambda r: (sys.stdout.write(json.dumps({"jsonrpc": "2.0", "id": i, "result": r}) + "\n"), sys.stdout.flush())
    if meth == "initialize":
        say({"protocol": "PROTOCOL_TYPED"})
    elif meth == "command.start":
        say({})
        sys.stdout.write(json.dumps({"jsonrpc": "2.0", "method": "done",
                                     "params": {"command": p["command"], "result": {"text": "echo"}}}) + "\n")
        sys.stdout.flush()
    elif meth == "shutdown":
        say({}); break
    elif i is not None:
        sys.stdout.write(json.dumps({"jsonrpc": "2.0", "id": i, "error": {"code": -32601, "message": "no"}}) + "\n")
        sys.stdout.flush()
"#;

/// One that exits as soon as it starts.
const BROKEN: &str = "import sys\nsys.exit(3)\n";

fn manifest(version: &str) -> String {
    format!(
        "[extension]\nid = \"demo\"\nname = \"Demo\"\nversion = \"{version}\"\npublisher = \"aurelio\"\nsummary = \"x\"\n\n\
         [run]\ncommand = [\"python\", \"demo.py\"]\nruntime = \"python3.12\"\n\n\
         [[commands]]\nkind = \"demo.echo\"\ntitle = \"Echo\"\nparams = {{ type = \"object\" }}\n"
    )
}

/// A tar entry's header (ustar), its checksum filled in.
fn header(name: &str, size: usize) -> Vec<u8> {
    let mut h = vec![0u8; 512];
    h[..name.len()].copy_from_slice(name.as_bytes());
    h[100..107].copy_from_slice(b"0000644");
    h[124..135].copy_from_slice(format!("{size:011o}").as_bytes());
    h[156] = b'0';
    h[257..263].copy_from_slice(b"ustar\0");
    h[148..156].copy_from_slice(b"        ");
    let sum: u32 = h.iter().map(|b| *b as u32).sum();
    h[148..155].copy_from_slice(format!("{sum:06o}\0").as_bytes());
    h
}

/// demo's package, as core packs one: its files in a .tar.gz.
fn package(version: &str, script: &str) -> Vec<u8> {
    packed(&[("extension.toml", &manifest(version)), ("demo.py", script)])
}

fn packed(files: &[(&str, &str)]) -> Vec<u8> {
    let mut tar = vec![];
    for (path, data) in files {
        tar.extend(header(path, data.len()));
        tar.extend(data.as_bytes());
        tar.resize(tar.len().div_ceil(512) * 512, 0);
    }
    tar.extend([0u8; 1024]);
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    gz.write_all(&tar).unwrap();
    gz.finish().unwrap()
}

fn sha(b: &[u8]) -> String {
    Sha256::digest(b).iter().map(|x| format!("{x:02x}")).collect()
}

#[derive(Clone)]
struct Resp {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
    delay: Duration,
}

fn answer(v: Value) -> Resp {
    Resp {
        status: 200,
        headers: vec![("Content-Type".into(), "application/json".into())],
        body: v.to_string().into_bytes(),
        delay: Duration::ZERO,
    }
}

/// The package as core serves it: its hash and version in headers.
fn served(version: &str, script: &str) -> Resp {
    served_package(version, package(version, script))
}

fn served_package(version: &str, body: Vec<u8>) -> Resp {
    Resp {
        status: 200,
        headers: vec![("X-MB-SHA256".into(), sha(&body)), ("X-MB-Version".into(), version.into())],
        body,
        delay: Duration::ZERO,
    }
}

/// Core on one port, as the node sees it: `/v1/stream` goes through to the mock core, and anything else
/// (packages, versions) is answered from `routes` ("GET /path", without the query), else 404.
struct Front {
    url: String,
    routes: Arc<Mutex<HashMap<String, Resp>>>,
    got: Arc<Mutex<Vec<(String, Option<String>)>>>,
}

impl Front {
    async fn start(stream: SocketAddr) -> Front {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let (routes, got) = (Arc::new(Mutex::new(HashMap::<String, Resp>::new())), Arc::new(Mutex::new(vec![])));
        let (r, seen) = (routes.clone(), got.clone());
        tokio::spawn(async move {
            loop {
                let (tcp, _) = listener.accept().await.unwrap();
                tokio::spawn(serve(tcp, stream, r.clone(), seen.clone()));
            }
        });
        Front { url, routes, got }
    }

    fn set(&self, key: &str, resp: Resp) {
        self.routes.lock().unwrap().insert(key.to_string(), resp);
    }

    /// What was asked over HTTP since the last look: "GET /v1/…?…" each.
    fn calls(&self) -> Vec<String> {
        self.got.lock().unwrap().drain(..).map(|(request, _)| request).collect()
    }
}

async fn serve(
    mut tcp: TcpStream,
    stream: SocketAddr,
    routes: Arc<Mutex<HashMap<String, Resp>>>,
    got: Arc<Mutex<Vec<(String, Option<String>)>>>,
) {
    let mut head = vec![];
    let mut buf = [0u8; 4096];
    loop {
        let n = tcp.peek(&mut buf).await.unwrap_or(0);
        if n == 0 {
            return;
        }
        if buf[..n].windows(4).any(|w| w == b"\r\n\r\n") || n == buf.len() {
            head.extend_from_slice(&buf[..n]);
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let text = String::from_utf8_lossy(&head).into_owned();
    let line = text.lines().next().unwrap_or("");
    let mut parts = line.split_whitespace();
    let (method, path) = (parts.next().unwrap_or("").to_string(), parts.next().unwrap_or("").to_string());
    if path == "/v1/stream" {
        let Ok(mut mock) = TcpStream::connect(stream).await else { return };
        let _ = tokio::io::copy_bidirectional(&mut tcp, &mut mock).await;
        return;
    }
    let end = text.find("\r\n\r\n").map(|i| i + 4).unwrap_or(head.len());
    let mut drop_head = vec![0u8; end];
    let _ = tcp.read_exact(&mut drop_head).await;
    let agent = text.lines().filter_map(|line| line.split_once(':'))
        .find(|(key, _)| key.eq_ignore_ascii_case("user-agent")).map(|(_, value)| value.trim().to_string());
    let key = format!("{method} {}", path.split('?').next().unwrap_or(""));
    let resp = routes.lock().unwrap().get(&key).cloned().unwrap_or_else(|| Resp {
        status: 404,
        headers: vec![],
        body: json!({"error": {"code": "not_found", "message": format!("no {key}")}}).to_string().into_bytes(),
        delay: Duration::ZERO,
    });
    got.lock().unwrap().push((format!("{method} {path}"), agent));
    if !resp.delay.is_zero() {
        tokio::time::sleep(resp.delay).await;
    }
    let mut out = format!("HTTP/1.1 {} X\r\nContent-Length: {}\r\nConnection: close\r\n", resp.status, resp.body.len());
    for (k, v) in &resp.headers {
        out += &format!("{k}: {v}\r\n");
    }
    let _ = tcp.write_all(format!("{out}\r\n").as_bytes()).await;
    let _ = tcp.write_all(&resp.body).await;
}

fn python() -> &'static str {
    ["/nix/store/xahxrjs30p3mw0a42bqg9ikgkikskw8m-python3-3.14.8/bin/python3", "/usr/bin/python3", "/opt/homebrew/bin/python3", "/usr/local/bin/python3"]
        .into_iter()
        .find(|p| Path::new(p).exists())
        .expect("a python3 for the stand-in extension")
}

/// A scratch machine called studio: agent.toml (`extra` added), its allowlist, an empty extensions folder.
fn setup(dir: &Scratch, extra: &str, allow: Option<&str>) {
    for d in ["ext", "state", "sdk", "home"] {
        std::fs::create_dir_all(dir.path(d)).unwrap();
    }
    std::fs::write(
        dir.path("agent.toml"),
        format!("name = \"studio\"\nextensions_dir = \"{}\"\n{extra}", dir.path("ext").display()),
    )
    .unwrap();
    if let Some(text) = allow {
        std::fs::write(dir.path("allow.toml"), text).unwrap();
    }
}

/// demo `version` installed by hand and turned on in agent.toml.
fn installed(dir: &Scratch, version: &str) {
    let root = dir.path(&format!("ext/demo/{version}"));
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("extension.toml"), manifest(version)).unwrap();
    std::fs::write(root.join("demo.py"), SCRIPT).unwrap();
}

fn start(dir: &Scratch, front: &Front) -> Node {
    start_with(dir, front, &[])
}

fn start_with(dir: &Scratch, front: &Front, extra: &[&str]) -> Node {
    let (config, allow) = (dir.path("agent.toml"), dir.path("allow.toml"));
    let (state, sdk, home) = (dir.path("state"), dir.path("sdk"), dir.path("home"));
    let mut args = vec!["--extensions", "--config", config.to_str().unwrap(), "--allow-file", allow.to_str().unwrap()];
    args.extend(extra);
    Node::start_with_env(
        dir,
        &front.url,
        TOKEN,
        &args,
        &[
            ("HOME", &home),
            ("POINTMAN_AGENT_STATE", &state),
            ("POINTMAN_EXTENSIONS_PYTHON", Path::new(python())),
            ("POINTMAN_EXTENSIONS_SDK", &sdk),
        ],
    )
}

/// The next frame the node sends matching `want`.
async fn frame(core: &mut Mock, secs: f64, want: impl Fn(&Value) -> bool) -> Option<Value> {
    core.wait(secs, |e| match e {
        Event::Frame { frame, .. } if want(&frame) => Some(frame),
        _ => None,
    })
    .await
}

fn takes(f: &Value, kind: &str) -> bool {
    f["kinds"].as_array().is_some_and(|k| k.iter().any(|x| x == kind))
}

/// Whether the node takes the apps' adds and removes: said in its hello, or in an update soon after.
async fn manages(core: &mut Mock, hello: &Value) -> bool {
    let both = |f: &Value| takes(f, "extension.install") && takes(f, "extension.remove");
    both(hello) || frame(core, 15.0, |f| f["t"] == "update" && both(f)).await.is_some()
}

/// Core asks for one job, and the node's report of its end: (status, message).
async fn job(
    core: &mut Mock,
    ctl: &tokio::sync::mpsc::UnboundedSender<Ctl>,
    node: &Node,
    id: i64,
    kind: &str,
    params: Value,
) -> (String, String) {
    ctl.send(Ctl::Send(json!({"t": "command", "id": id, "kind": kind, "params": params}))).unwrap();
    let path = format!("/v1/node/requests/{id}");
    let done = core
        .call(60.0, |f| f["path"] == path.as_str() && f["body"]["status"].is_string())
        .await
        .unwrap_or_else(|| panic!("no report of {kind}:\n{}", node.log_text()));
    (done["body"]["status"].as_str().unwrap().into(), done["body"]["message"].as_str().unwrap().into())
}

fn state(dir: &Scratch, file: &str) -> Value {
    std::fs::read_to_string(dir.path(&format!("state/extensions/{file}")))
        .map(|t| serde_json::from_str(&t).unwrap())
        .unwrap_or(Value::Null)
}

async fn wait_for_install(path: &Path, seconds: u64) {
    tokio::time::timeout(Duration::from_secs(seconds), async {
        while !path.is_file() {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{} was not installed", path.display()));
}

async fn socket_op(path: &Path, op: Value) -> Value {
    use tokio::io::{AsyncBufReadExt, BufReader};
    let (r, mut w) = tokio::net::UnixStream::connect(path).await.unwrap().into_split();
    w.write_all(format!("{op}\n").as_bytes()).await.unwrap();
    let mut lines = BufReader::new(r).lines();
    let line = tokio::time::timeout(Duration::from_secs(20), lines.next_line()).await.unwrap().unwrap().unwrap();
    serde_json::from_str(&line).unwrap()
}

const TOY_MANIFEST: &str =
        "[extension]\nid = \"toy\"\nname = \"Toy CLI\"\nversion = \"0.2.0\"\nnode = \">=0.6,<1\"\n\
         [harness]\nbinaries = [\"toy\"]\nprotocol = \"text\"\n\
         [harness.install]\nfrom = \"npm\"\npackage = \"@toy/cli\"\n\
         [harness.run]\nargs = [\"run\", \"{prompt}\"]\n";

#[tokio::test]
async fn refused_extensions_upgrade_before_the_first_wake() {
    use std::os::unix::fs::PermissionsExt;

    let dir = Scratch::new("harness-up");
    setup(&dir, "", Some(""));
    for path in ["ext/toy/0.1.0", "ext/guide/0.1.0", "tools", "agents", "work",
        "home/.local/share/message-board/clients/toy/bin"] {
        std::fs::create_dir_all(dir.path(path)).unwrap();
    }
    let manifest = TOY_MANIFEST;
    std::fs::write(
        dir.path("ext/toy/0.1.0/extension.toml"),
        manifest.replace("0.2.0", "0.1.0").replace(">=0.6,<1", ">=0.1,<1").replace("[harness", "[client"),
    )
    .unwrap();
    let guide = "[extension]\nid = \"guide\"\nname = \"Guide\"\nversion = \"0.2.0\"\nnode = \">=0.6,<1\"\n\
        [behavior]\nharnesses = [\"toy\"]\n";
    std::fs::write(
        dir.path("ext/guide/0.1.0/extension.toml"),
        guide.replace("0.2.0", "0.1.0").replace(">=0.6,<1", ">=0.1,<1").replace("harnesses =", "clients ="),
    ).unwrap();
    // The host skips the failed 0.3 and the out-of-range 0.4, leaving the legacy 0.1 to upgrade.
    for version in ["0.3.0", "0.4.0"] {
        let root = dir.path(&format!("ext/guide/{version}"));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("extension.toml"), guide.replace("0.2.0", version)).unwrap();
    }
    std::fs::create_dir_all(dir.path("state/extensions")).unwrap();
    std::fs::write(dir.path("state/extensions/requirements.json"), r#"{"guide": ">=0.1,<0.4"}"#).unwrap();
    std::fs::write(dir.path("state/extensions/failed.json"), r#"{"guide": {"0.3.0": "failed before restart"}}"#).unwrap();
    let program = dir.path("home/.local/share/message-board/clients/toy/bin/toy");
    std::fs::write(
        &program,
        "#!/bin/sh\n[ \"$1\" = run ] || exit 1\n[ -f ../ext/toy/0.2.0/extension.toml ] && [ -f ../ext/guide/0.2.0/extension.toml ] || exit 2\necho woke >> wakes\nprintf 'ready\\n'\n",
    )
    .unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::write(dir.path("agents/scout.token"), "agent-board-token-0123\n").unwrap();

    let mut core = Mock::start(Opts::default()).await;
    let front = Front::start(core.addr).await;
    front.set("GET /v1/extensions/toy/package", served_package("0.2.0", packed(&[("extension.toml", manifest)])));
    front.set("GET /v1/packages/guide/versions", answer(json!({"versions": [
        {"version": "0.4.0", "state": "STATE_APPROVED"},
        {"version": "0.2.0", "state": "STATE_APPROVED"}
    ]})));
    front.set("GET /v1/extensions/guide/package", served_package("0.2.0",
        packed(&[("extension.toml", guide), ("SKILL.md", "Check twice.")])));
    let tools = dir.path("tools");
    let agents = dir.path("agents");
    let node = start_with(
        &dir,
        &front,
        &["--kinds", "agent.wake", "--health-tools", tools.to_str().unwrap(), "--agents-dir", agents.to_str().unwrap()],
    );
    let (_, hello, _, ctl) = core.hello(10.0).await.unwrap_or_else(|| panic!("no hello:\n{}", node.log_text()));
    assert_eq!(hello["version"], env!("CARGO_PKG_VERSION"), "{hello}");
    assert!(takes(&hello, "agent.wake"), "{hello}");
    assert_eq!(hello["harnesses"][0]["id"], "toy", "{hello}");
    assert_eq!(std::fs::read_to_string(dir.path("ext/toy/0.2.0/extension.toml")).unwrap(), manifest);
    wait_for_install(&dir.path("ext/guide/0.2.0/extension.toml"), 10).await;
    assert_eq!(std::fs::read_to_string(dir.path("ext/guide/0.2.0/extension.toml")).unwrap(), guide);
    assert!(!program.exists());
    assert!(dir.path("home/.local/share/message-board/harnesses/toy/bin/toy").is_file());
    let requests = front.got.lock().unwrap().clone();
    for id in ["guide", "toy"] {
        assert!(requests.iter().any(|(request, agent)| {
            request.starts_with(&format!("GET /v1/extensions/{id}/package?"))
                && agent.as_deref() == Some(concat!("pointman/", env!("CARGO_PKG_VERSION")))
        }), "{requests:?}");
    }
    assert!(requests.iter().any(|(request, _)| {
        request.starts_with("GET /v1/extensions/guide/package?") && request.ends_with("&version=0.2.0")
    }), "{requests:?}");

    let wake = json!({"run_id": 800, "handle": "scout", "channel": 9, "folder": dir.path("work"),
        "harness": "toy", "session": {"id": "3b64a1c2-0d4e-4f5a-8b6c-7d8e9f0a1b2c", "how": "new"},
        "prompt": "Wake once.", "resident": false});
    let done = job(&mut core, &ctl, &node, 800, "agent.wake", wake).await;
    assert_eq!(done.0, "done", "{done:?}\n{}", node.log_text());
    let run = core.call(10.0, |f| f["path"] == "/v1/node/runs/800" && f["body"]["status"].is_string()).await;
    let run = run.unwrap_or_else(|| panic!("no run end:\n{}", node.log_text()));
    assert_eq!(run["body"]["status"], "done", "{run}");
    assert_eq!(std::fs::read_to_string(dir.path("work/wakes")).unwrap(), "woke\n");
}

fn installed_legacy_toy(dir: &Scratch) {
    use std::os::unix::fs::PermissionsExt;
    for folder in ["ext/toy/0.1.0", "tools", "agents", "work",
        "home/.local/share/message-board/harnesses/toy/bin"] {
        std::fs::create_dir_all(dir.path(folder)).unwrap();
    }
    std::fs::write(
        dir.path("ext/toy/0.1.0/extension.toml"),
        TOY_MANIFEST.replace("0.2.0", "0.1.0").replace(">=0.6,<1", ">=0.1,<1").replace("[harness", "[client"),
    ).unwrap();
    let program = dir.path("home/.local/share/message-board/harnesses/toy/bin/toy");
    std::fs::write(&program, "#!/bin/sh\nprintf 'ready\\n'\necho woke >> wakes\n").unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::write(dir.path("agents/scout.token"), "agent-board-token-0123\n").unwrap();
}

#[tokio::test]
async fn startup_upgrade_timeout_is_reported_without_holding_hello() {
    let dir = Scratch::new("upgrade-timeout");
    setup(&dir, "", Some(""));
    installed_legacy_toy(&dir);
    let mut core = Mock::start(Opts::default()).await;
    let front = Front::start(core.addr).await;
    let package = served_package("0.2.0", packed(&[("extension.toml", TOY_MANIFEST)]));
    let mut delayed = package.clone();
    delayed.delay = Duration::from_secs(60);
    front.set("GET /v1/extensions/toy/package", delayed);
    let tools = dir.path("tools");
    let agents = dir.path("agents");
    let node = start_with(&dir, &front, &["--reports", "--kinds", "agent.wake", "--health-tools",
        tools.to_str().unwrap(), "--agents-dir", agents.to_str().unwrap()]);
    let (_, hello, _, ctl) = core.hello(45.0).await.unwrap_or_else(|| panic!("no hello:\n{}", node.log_text()));
    assert!(hello["harnesses"].as_array().is_none_or(|h| h.iter().all(|h| h["id"] != "toy")), "{hello}");
    ctl.send(Ctl::Send(json!({"t": "command", "id": 801, "kind": "health.check", "params": {}}))).unwrap();
    let health = core.call(30.0, |f| f["path"] == "/v1/node/requests/801" && f["body"]["status"] == "done")
        .await.unwrap_or_else(|| panic!("no health check result:\n{}", node.log_text()));
    let parts = health["body"]["result"]["parts"].as_array().unwrap();
    let part = parts.iter().find(|p| p["id"] == "extension/toy")
        .unwrap_or_else(|| panic!("no toy health part in {health}:\n{}", node.log_text()));
    assert_eq!(part["state"], "failing", "{part}\n{}", node.log_text());
    assert_eq!(part["version"], "0.1.0", "{part}\n{}", node.log_text());
    assert_eq!(part["why"], "startup extension upgrade timed out", "{part}\n{}", node.log_text());
    assert!(!dir.path("ext/toy/0.2.0").exists());

    front.set("GET /v1/extensions/toy/package", package);
    let offer = frame(&mut core, 60.0, |f| {
        f["t"] == "update" && f["harnesses"].as_array().is_some_and(|items| items.iter().any(|h| h["id"] == "toy"))
    }).await;
    assert!(offer.is_some(), "no recovered harness:\n{}", node.log_text());
    let wake = json!({"run_id": 802, "handle": "scout", "channel": 9, "folder": dir.path("work"),
        "harness": "toy", "session": {"id": "3b64a1c2-0d4e-4f5a-8b6c-7d8e9f0a1b2c", "how": "new"},
        "prompt": "Wake after recovery.", "resident": false});
    let done = job(&mut core, &ctl, &node, 802, "agent.wake", wake).await;
    assert_eq!(done.0, "done", "{done:?}\n{}", node.log_text());
    let run = core.call(10.0, |f| f["path"] == "/v1/node/runs/802" && f["body"]["status"].is_string()).await;
    let run = run.unwrap_or_else(|| panic!("no run end:\n{}", node.log_text()));
    assert_eq!(run["body"]["status"], "done", "{run}");
    assert_eq!(std::fs::read_to_string(dir.path("work/wakes")).unwrap(), "woke\n");
}

#[tokio::test]
async fn available_harness_is_offered_while_slow_behavior_is_still_waiting() {
    let dir = Scratch::new("slow-extension");
    setup(&dir, "", Some(""));
    installed_legacy_toy(&dir);
    let legacy = dir.path("ext/aaa_guide/0.1.0");
    std::fs::create_dir_all(&legacy).unwrap();
    let guide = "[extension]\nid = \"aaa_guide\"\nversion = \"0.2.0\"\n[behavior]\nharnesses = [\"toy\"]\n";
    std::fs::write(legacy.join("extension.toml"),
        guide.replace("0.2.0", "0.1.0").replace("harnesses =", "clients =")).unwrap();

    let mut core = Mock::start(Opts::default()).await;
    let front = Front::start(core.addr).await;
    let guide_package = served_package("0.2.0", packed(&[("extension.toml", guide), ("SKILL.md", "Check twice.")]));
    let mut slow_guide = guide_package.clone();
    slow_guide.delay = Duration::from_secs(120);
    front.set("GET /v1/extensions/aaa_guide/package", slow_guide);
    front.set("GET /v1/extensions/toy/package", served_package("0.2.0", packed(&[("extension.toml", TOY_MANIFEST)])));
    let tools = dir.path("tools");
    let node = start_with(&dir, &front, &["--kinds", "agent.wake", "--health-tools", tools.to_str().unwrap()]);
    let (_, hello, _, _) = core.hello(10.0).await.unwrap_or_else(|| panic!("no hello:\n{}", node.log_text()));
    assert_eq!(hello["harnesses"][0]["id"], "toy", "{hello}");
    let guide_manifest = dir.path("ext/aaa_guide/0.2.0/extension.toml");
    assert!(!guide_manifest.exists(), "hello came before the slow response");
    let requests = front.got.lock().unwrap().clone();
    assert!(requests.iter().any(|(request, _)| request.starts_with("GET /v1/extensions/toy/package?")), "{requests:?}");
    tokio::time::timeout(Duration::from_secs(5), async {
        while !front.got.lock().unwrap().iter().any(|(request, _)| request.contains("/aaa_guide/package?")) {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("the running node never fetched the behavior:\n{}", node.log_text()));
    front.set("GET /v1/extensions/aaa_guide/package", guide_package);
    wait_for_install(&guide_manifest, 45).await;
}

#[tokio::test]
async fn installed_from_the_apps_started_and_removed() {
    let dir = Scratch::new("inst");
    setup(&dir, "", None);
    let mut core = Mock::start(Opts::default()).await;
    let front = Front::start(core.addr).await;
    front.set("GET /v1/extensions/demo/package", served("0.2.0", SCRIPT));
    // ListPackageVersions, in protobuf's standard JSON (TYPES-12)
    let approved = |v: &str| json!({"version": v, "state": "STATE_APPROVED"});
    front.set("GET /v1/packages/demo/versions", answer(json!({"versions": [approved("0.2.0"), approved("0.1.0")]})));
    let node = start(&dir, &front);
    let (_, hello, _, ctl) = core.hello(5.0).await.expect("hello");

    // the only node here (no `moved`): it takes the apps' adds and removes
    assert!(manages(&mut core, &hello).await, "never offered:\n{}", node.log_text());

    let got = job(&mut core, &ctl, &node, 801, "extension.install", json!({"id": "demo", "version": "0.2.0"})).await;
    assert_eq!(got, ("done".into(), "Demo 0.2.0 is running on studio".into()));
    let calls = front.calls();
    assert_eq!(calls.len(), 1, "{calls:?}"); // no range kept: core's newest, no versions asked for
    assert!(calls[0].starts_with("GET /v1/extensions/demo/package?platform="), "{calls:?}");
    assert!(dir.path("ext/demo/0.2.0/demo.py").exists());
    assert_eq!(state(&dir, "enabled.json"), json!({"on": ["demo"], "off": []}));
    let f = frame(&mut core, 10.0, |f| f["t"] == "update" && f["extensions"][0]["state"] == "running").await;
    let f = f.unwrap_or_else(|| panic!("demo never running:\n{}", node.log_text()));
    assert_eq!(f["extensions"], json!([{"id": "demo", "version": "0.2.0", "state": "running"}]));
    assert!(takes(&f, "demo.echo") && takes(&f, "extension.install"), "{f}");
    assert_eq!(job(&mut core, &ctl, &node, 802, "demo.echo", json!({})).await.0, "done");

    // removed: stopped, turned off, its kinds gone; the files stay
    let got = job(&mut core, &ctl, &node, 803, "extension.remove", json!({"id": "demo"})).await;
    assert_eq!(got, ("done".into(), "demo is off on studio".into()));
    assert_eq!(state(&dir, "enabled.json"), json!({"on": [], "off": ["demo"]}));
    let f = frame(&mut core, 10.0, |f| f["t"] == "update" && f["extensions"] == json!([])).await.expect("gone");
    assert!(!takes(&f, "demo.echo") && takes(&f, "extension.install"), "{f}");
    assert!(dir.path("ext/demo/0.2.0/demo.py").exists());

    // added again, kept to a range: core's newest in it, and running again
    let got = job(&mut core, &ctl, &node, 804, "extension.install", json!({"id": "demo", "want": "==0.2.0"})).await;
    assert_eq!(got, ("done".into(), "Demo 0.2.0 is running on studio".into()));
    let calls = front.calls();
    assert_eq!(calls[0], "GET /v1/packages/demo/versions", "{calls:?}");
    assert!(calls[1].contains("/package?platform=") && calls[1].ends_with("&version=0.2.0"), "{calls:?}");
    assert_eq!(state(&dir, "requirements.json"), json!({"demo": "==0.2.0"}));
    assert_eq!(state(&dir, "enabled.json"), json!({"on": ["demo"], "off": []}));
    let got = socket_op(&node.socket, json!({"id": 1, "op": "node.extensions"})).await;
    assert_eq!(
        (got["extensions"][0]["id"].as_str(), got["extensions"][0]["state"].as_str()),
        (Some("demo"), Some("running"))
    );
    assert!(!node.log_text().contains(TOKEN));
}

/// James, thread 649 [12181]: a node whose node-allow.toml doesn't name an extension (an old list that names
/// another) installs it all the same, and runs it.
#[tokio::test]
async fn installs_what_its_allowlist_doesnt_name() {
    let dir = Scratch::new("allow");
    setup(&dir, "", Some("extensions = [\"other\"]\nfolders = [\"/tmp\"]\n"));
    let mut core = Mock::start(Opts::default()).await;
    let front = Front::start(core.addr).await;
    front.set("GET /v1/extensions/demo/package", served("0.2.0", SCRIPT));
    let node = start(&dir, &front);
    let (_, hello, _, ctl) = core.hello(5.0).await.expect("hello");
    assert!(manages(&mut core, &hello).await, "never offered:\n{}", node.log_text());

    let got = job(&mut core, &ctl, &node, 901, "extension.install", json!({"id": "demo", "version": "0.2.0"})).await;
    assert_eq!(got, ("done".into(), "Demo 0.2.0 is running on studio".into()), "{}", node.log_text());
    assert!(dir.path("ext/demo/0.2.0/demo.py").exists());
    assert_eq!(state(&dir, "enabled.json"), json!({"on": ["demo"], "off": []}));
    assert_eq!(
        std::fs::read_to_string(dir.path("allow.toml")).unwrap(),
        "extensions = [\"other\"]\nfolders = [\"/tmp\"]\n"
    );
    let f = frame(&mut core, 10.0, |f| f["t"] == "update" && f["extensions"][0]["state"] == "running").await;
    assert!(f.is_some(), "demo never running:\n{}", node.log_text());
    // not an extension's id at all
    let got = job(&mut core, &ctl, &node, 950, "extension.install", json!({"id": "../demo"})).await;
    assert_eq!(got, ("failed".into(), "no extension '../demo'".into()));
}

#[tokio::test]
async fn a_package_that_isnt_what_core_says_is_refused() {
    let dir = Scratch::new("bad");
    setup(&dir, "", None);
    let mut core = Mock::start(Opts::default()).await;
    let front = Front::start(core.addr).await;
    let node = start(&dir, &front);
    let (_, hello, _, ctl) = core.hello(5.0).await.expect("hello");
    assert!(manages(&mut core, &hello).await, "never offered:\n{}", node.log_text());

    // the bytes changed on the way
    let mut tampered = served("0.2.0", SCRIPT);
    tampered.body.push(b'x');
    front.set("GET /v1/extensions/demo/package", tampered);
    let got = job(&mut core, &ctl, &node, 1001, "extension.install", json!({"id": "demo"})).await;
    assert_eq!(got, ("failed".into(), "the package doesn't match its hash; not installed".into()));
    // a version that would name a path
    let mut lying = served("0.2.0", SCRIPT);
    lying.headers[1].1 = "../../escaped".into();
    front.set("GET /v1/extensions/demo/package", lying);
    let got = job(&mut core, &ctl, &node, 1002, "extension.install", json!({"id": "demo"})).await;
    assert_eq!(got, ("failed".into(), "core gave a version that isn't one: '../../escaped'".into()));
    // not in core's catalogue
    front.routes.lock().unwrap().clear();
    let got = job(&mut core, &ctl, &node, 1003, "extension.install", json!({"id": "demo"})).await;
    assert_eq!(got, ("failed".into(), "demo isn't in core's catalogue".into()));
    assert!(!dir.path("escaped").exists() && !dir.path("ext/escaped").exists());
    let left: Vec<_> = std::fs::read_dir(dir.path("ext/demo"))
        .map(|d| d.flatten().map(|e| e.file_name()).collect())
        .unwrap_or_default();
    assert!(left.is_empty(), "{left:?}");
    assert!(state(&dir, "enabled.json").is_null());
}

#[tokio::test]
async fn a_new_version_takes_over_once_it_runs_and_one_that_doesnt_start_leaves_the_old() {
    let dir = Scratch::new("move");
    setup(&dir, "extensions = [\"demo\"]\n", None);
    installed(&dir, "0.1.0");
    let mut core = Mock::start(Opts::default()).await;
    let front = Front::start(core.addr).await;
    let node = start(&dir, &front);
    let (_, _, _, ctl) = core.hello(5.0).await.expect("hello");
    frame(&mut core, 30.0, |f| f["t"] == "update" && f["extensions"][0]["state"] == "running")
        .await
        .expect("0.1.0 running");

    front.set("GET /v1/extensions/demo/package", served("0.2.0", SCRIPT));
    let got = job(&mut core, &ctl, &node, 1101, "extension.install", json!({"id": "demo"})).await;
    assert_eq!(got, ("done".into(), "Demo 0.2.0 is running on studio".into()));
    let f = frame(&mut core, 10.0, |f| f["t"] == "update" && f["extensions"][0]["version"] == "0.2.0")
        .await
        .expect("moved");
    assert_eq!(f["extensions"], json!([{"id": "demo", "version": "0.2.0", "state": "running"}]));

    front.set("GET /v1/extensions/demo/package", served("0.3.0", BROKEN));
    let (status, message) = job(&mut core, &ctl, &node, 1102, "extension.install", json!({"id": "demo"})).await;
    assert_eq!(status, "failed");
    assert!(
        message.starts_with("Demo 0.3.0 installed but didn't start (") && message.ends_with("); 0.2.0 goes on"),
        "{message}"
    );
    assert!(state(&dir, "failed.json")["demo"]["0.3.0"].is_string(), "{}", state(&dir, "failed.json"));
    // 0.2.0 goes on, and isn't started again by the node's next look (a 10 s round)
    tokio::time::sleep(Duration::from_secs(11)).await;
    let got = socket_op(&node.socket, json!({"id": 1, "op": "node.extensions"})).await;
    assert_eq!(
        (got["extensions"][0]["version"].as_str(), got["extensions"][0]["state"].as_str()),
        (Some("0.2.0"), Some("running")),
        "{got}"
    );
    assert!(!node.log_text().contains("moved demo to 0.2.0"), "{}", node.log_text());
    assert_eq!(job(&mut core, &ctl, &node, 1103, "demo.echo", json!({})).await.0, "done");
}

/// Node health's `update` for an extension (`--reports`, MB-350): the newest from core, as an install from
/// the apps is, with no `upkeep` to allow it (James, thread 649 [12181]).
#[tokio::test]
async fn node_health_updates_an_extension_from_core() {
    let dir = Scratch::new("hupd");
    setup(&dir, "extensions = [\"demo\"]\n", None);
    installed(&dir, "0.1.0");
    let tools = dir.path("tools"); // no claude, codex or gemini: nothing real runs
    std::fs::create_dir_all(&tools).unwrap();
    let mut core = Mock::start(Opts::default()).await;
    let front = Front::start(core.addr).await;
    let node = start_with(&dir, &front, &["--reports", "--health-tools", tools.to_str().unwrap()]);
    let (_, _, _, ctl) = core.hello(5.0).await.expect("hello");
    frame(&mut core, 30.0, |f| f["t"] == "update" && f["extensions"][0]["state"] == "running")
        .await
        .expect("0.1.0 running");

    front.set("GET /v1/extensions/demo/package", served("0.2.0", SCRIPT));
    let fix = json!({"part": "extension/demo", "action": "update"});
    let got = job(&mut core, &ctl, &node, 1202, "health.fix", fix).await;
    assert_eq!(got, ("done".into(), "Demo 0.2.0 is running on studio".into()));
    let f = frame(&mut core, 10.0, |f| f["t"] == "update" && f["extensions"][0]["version"] == "0.2.0")
        .await
        .expect("moved");
    assert_eq!(f["extensions"], json!([{"id": "demo", "version": "0.2.0", "state": "running"}]));
}

#[tokio::test]
async fn beside_the_python_node_only_once_extensions_have_moved() {
    let dir = Scratch::new("moved");
    setup(&dir, "moved = [\"rota\"]\n", None);
    let mut core = Mock::start(Opts::default()).await;
    let front = Front::start(core.addr).await;
    let node = start(&dir, &front);
    let (_, hello, _, _ctl) = core.hello(5.0).await.expect("hello");
    assert!(!takes(&hello, "extension.install"), "{hello}");
    // the Python node takes them until agent.toml's `moved` has "extensions"; then this one does, within a round
    std::fs::write(
        dir.path("agent.toml"),
        format!(
            "name = \"studio\"\nextensions_dir = \"{}\"\nmoved = [\"rota\", \"extensions\"]\n",
            dir.path("ext").display()
        ),
    )
    .unwrap();
    let f = frame(&mut core, 15.0, |f| f["t"] == "update" && takes(f, "extension.install")).await;
    let f = f.unwrap_or_else(|| panic!("never offered after the move:\n{}", node.log_text()));
    assert!(takes(&f, "extension.remove"), "{f}");
    // and back
    std::fs::write(
        dir.path("agent.toml"),
        format!("name = \"studio\"\nextensions_dir = \"{}\"\nmoved = [\"rota\"]\n", dir.path("ext").display()),
    )
    .unwrap();
    frame(&mut core, 15.0, |f| f["t"] == "update" && !takes(f, "extension.install"))
        .await
        .unwrap_or_else(|| panic!("still offered after moving back:\n{}", node.log_text()));
}
