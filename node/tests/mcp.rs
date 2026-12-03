//! MCP servers through the Rust node (MB-352), end to end against the mock core: a stand-in for an
//! `[mcp]` extension (a small Python script answering as pointman_mcp_remote does, its tokens kept by
//! the node with `oauth.load` and `oauth.save`), signed in from core and from a session, sessions'
//! calls over `mcp.sock` and through `pointman mcp --server`, and two machines with one refresher.

// Unix only for now: these drive the node through its Unix socket, signals and sh stand-ins (MB-359).
#![cfg(unix)]

mod mock;

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use mock::{Ctl, Event, Mock, Node, Opts, Scratch, TOKEN};
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

const MANIFEST: &str = r#"
[extension]
id = "spacesheep"
name = "Sheep"
version = "0.1.0"
publisher = "aurelio"
summary = "A stand-in for Spacesheep"
platforms = ["macos-arm64", "macos-x86_64", "linux-x86_64", "linux-arm64"]

[run]
command = ["python", "sheep.py"]
runtime = "python3.12"

[permissions]
network = true

[mcp]
url = "https://mcp.example/mcp"
"#;

/// pointman_mcp_remote's methods, upstream played here: a person's tokens come from the node
/// (`oauth.load`), a sign-in's are given to it (`oauth.save`), and every tool needs them.
const SCRIPT: &str = r#"
import hashlib, json, os, sys, threading

lock = threading.Lock()
waiting = {}
ids = [1000]
state = {}

def send(o):
    with lock:
        sys.stdout.write(json.dumps(o) + "\n")
        sys.stdout.flush()

def ask(method, params):
    with lock:
        ids[0] += 1
        i = ids[0]
    slot = waiting[i] = [threading.Event(), None]
    send({"jsonrpc": "2.0", "id": i, "method": method, "params": params})
    slot[0].wait(30)
    m = waiting.pop(i)[1] or {}
    if "error" in m or "result" not in m:
        raise RuntimeError(m.get("error", {}).get("message", "no answer"))
    return m["result"]

def tokens(person):
    return ask("oauth.load", {"person": {"name": person}}).get("data")

def handle(meth, p):
    if meth == "initialize":
        state["dir"] = p["stateDir"]
        return {"protocol": "PROTOCOL_TYPED", "id": "spacesheep", "version": "0.1.0"}
    if meth == "oauth.start":
        who = p["person"]["name"]
        if tokens(who):
            return {"signedIn": True}
        st = "st-" + who
        return {"url": "https://auth.example/authorize?state=" + st + "&redirect_uri=" + p["redirectUri"],
                "state": st, "expiresIn": 900}
    if meth == "oauth.callback":
        person = p["state"][3:]
        token = "at-" + hashlib.sha256(p["code"].encode()).hexdigest()[:8]
        ask("oauth.save", {"person": {"name": person}, "data": {"access_token": token, "iss": p.get("iss")}, "state": p["state"]})
        return {"signedIn": True, "person": {"name": person}, "tools": 2}
    if meth == "mcp.info":
        return {"name": "Sheep", "instructions": "Sheep publishes pages."}
    if meth == "mcp.status":
        return {"signedIn": bool(tokens(p["person"]["name"]))}
    if meth == "mcp.list_tools":
        t = tokens(p["person"]["name"])
        return {"signedIn": bool(t), "tools": [{"name": "stage_begin"}, {"name": "deploy"}] if t else []}
    if meth == "mcp.call_tool" and p["name"] in ("load", "save", "people"):
        # the node's own methods, asked as the extension asks them, for its person
        a = p.get("arguments") or {}
        if p["name"] == "load":
            out = ask("oauth.load", {"person": p["person"]})
            out.setdefault("refresh", False)
        elif p["name"] == "save":
            out = ask("oauth.save", dict({"person": p["person"], "data": a["data"]}, **({"state": a["state"]} if a.get("state") else {})))
        else:
            out = ask("oauth.people", {})
            out = {"people": [x["name"] for x in out.get("people", [])]}
        return {"result": {"content": [{"type": "text", "text": json.dumps(out)}]}}
    if meth == "mcp.call_tool":
        who = p["person"]["name"]
        t = tokens(who)
        if not t:
            raise RuntimeError(who + " hasn't signed in to Sheep")
        with open(os.path.join(state["dir"], "calls.jsonl"), "a") as f:
            f.write(json.dumps({"person": who, "name": p["name"], "arguments": p.get("arguments")}) + "\n")
        a = p.get("arguments") or {}
        if p["name"] == "stage_begin":
            out = {"upload_url": "https://upload.example/stage", "already_staged": [f["sha"] for f in a["files"]]}
        elif p["name"] == "deploy" and a.get("uuid"):
            out = {"uuid": a["uuid"]}
        elif p["name"] == "deploy":
            out = {"uuid": "u-" + a["slug"], "url": "https://spacesheep.dev/@james/" + a["slug"]}
        else:
            out = {"person": who, "token": t["access_token"][:3], "arguments": a}
        return {"result": {"content": [{"type": "text", "text": json.dumps(out)}]}}
    if meth == "health.check":
        out = []
        for x in [q["name"] for q in p.get("people") or []]:
            ok = bool(tokens(x))
            out.append({"id": x, "kind": "sign-in", "person": {"name": x}, "state": "STATE_OK" if ok else "STATE_STOPPED",
                        "needs": [] if ok else ["ACTION_AUTH"]})
        return {"parts": out}
    if meth == "shutdown":
        return {}
    raise RuntimeError("no " + str(meth))

def serve(m):
    try:
        send({"jsonrpc": "2.0", "id": m["id"], "result": handle(m["method"], m.get("params") or {})})
    except Exception as e:
        send({"jsonrpc": "2.0", "id": m["id"], "error": {"code": -32000, "message": str(e)}})
    if m["method"] == "shutdown":
        os._exit(0)

for line in sys.stdin:
    m = json.loads(line)
    if "method" not in m:
        slot = waiting.get(m.get("id"))
        if slot:
            slot[1] = m
            slot[0].set()
    elif "id" in m:
        threading.Thread(target=serve, args=(m,), daemon=True).start()
"#;

fn python() -> &'static str {
    ["/nix/store/xahxrjs30p3mw0a42bqg9ikgkikskw8m-python3-3.14.8/bin/python3", "/usr/bin/python3", "/opt/homebrew/bin/python3", "/usr/local/bin/python3"]
        .into_iter()
        .find(|p| Path::new(p).exists())
        .expect("a python3 for the stand-in extension")
}

/// A scratch node home with the stand-in installed and on; this machine's key for secrets made, its
/// public half returned (core has it approved).
fn setup(dir: &Scratch, extra: &str) -> String {
    let root = dir.path("ext/spacesheep/0.1.0");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("extension.toml"), MANIFEST).unwrap();
    std::fs::write(root.join("sheep.py"), SCRIPT).unwrap();
    std::fs::write(
        dir.path("agent.toml"),
        format!("extensions = [\"spacesheep\"]\nextensions_dir = \"{}\"\n{extra}", dir.path("ext").display()),
    )
    .unwrap();
    std::fs::write(dir.path("allow.toml"), "").unwrap();
    std::fs::create_dir_all(dir.path("state")).unwrap();
    std::fs::create_dir_all(dir.path("sdk")).unwrap();
    pointman_vault::MachineKey::load(&dir.path("secret.key")).unwrap().public_key()
}

fn start(dir: &Scratch, core: &Mock, path: Option<&str>) -> Node {
    start_with(dir, core, path, &[], &[])
}

fn start_with(dir: &Scratch, core: &Mock, path: Option<&str>, extra: &[&str], env: &[(&str, &Path)]) -> Node {
    start_on(dir, core, "studio", path, extra, env)
}

fn start_on(
    dir: &Scratch,
    core: &Mock,
    machine: &str,
    path: Option<&str>,
    extra: &[&str],
    env: &[(&str, &Path)],
) -> Node {
    let (config, allow, key) = (dir.path("agent.toml"), dir.path("allow.toml"), dir.path("secret.key"));
    let (state, sdk) = (dir.path("state"), dir.path("sdk"));
    let py = Path::new(python());
    let path_var = PathBuf::from(path.map(str::to_string).unwrap_or_else(|| std::env::var("PATH").unwrap_or_default()));
    let mut args = vec![
        "--extensions",
        "--config",
        config.to_str().unwrap(),
        "--allow-file",
        allow.to_str().unwrap(),
        "--machine",
        machine,
        "--key-file",
        key.to_str().unwrap(),
    ];
    args.extend(extra);
    let mut vars: Vec<(&str, &Path)> = vec![
        ("POINTMAN_AGENT_STATE", &state),
        ("POINTMAN_EXTENSIONS_PYTHON", py),
        ("POINTMAN_EXTENSIONS_SDK", &sdk),
        ("PATH", &path_var),
    ];
    vars.extend(env);
    Node::start_with_env(dir, &core.url(), TOKEN, &args, &vars)
}

/// The next frame the node sends matching `want`.
async fn frame(core: &mut Mock, secs: f64, want: impl Fn(&Value) -> bool) -> Option<Value> {
    core.wait(secs, |e| match e {
        Event::Frame { frame, .. } if want(&frame) => Some(frame),
        _ => None,
    })
    .await
}

/// The stand-in running, and the kinds the node takes then.
async fn running(core: &mut Mock, node: &Node) -> (tokio::sync::mpsc::UnboundedSender<Ctl>, Vec<String>) {
    let (_, _, _, ctl) = core.hello(5.0).await.expect("hello");
    let update = frame(core, 30.0, |f| f["t"] == "update" && f["extensions"][0]["state"] == "running").await;
    let update = update.unwrap_or_else(|| panic!("no update with the stand-in running:\n{}", node.log_text()));
    let kinds = update["kinds"].as_array().unwrap().iter().filter_map(|k| k.as_str().map(str::to_string)).collect();
    (ctl, kinds)
}

/// A job from core, and the node's final report of it.
async fn job(
    core: &mut Mock,
    ctl: &tokio::sync::mpsc::UnboundedSender<Ctl>,
    node: &Node,
    id: i64,
    kind: &str,
    params: Value,
) -> Value {
    ctl.send(Ctl::Send(json!({"t": "command", "id": id, "kind": kind, "params": params}))).unwrap();
    let path = format!("/v1/node/requests/{id}");
    let report = core
        .call(30.0, |f| f["path"] == path && matches!(f["body"]["status"].as_str(), Some("done" | "failed")))
        .await
        .unwrap_or_else(|| panic!("no report of {kind}:\n{}", node.log_text()));
    report["body"].clone()
}

/// A session's connection to `mcp.sock`, after its hello.
struct Session {
    lines: tokio::io::Lines<BufReader<tokio::net::unix::OwnedReadHalf>>,
    w: tokio::net::unix::OwnedWriteHalf,
    id: u64,
}

async fn session(sock: &Path, token: &str, server: &str) -> (Value, Session) {
    let mut conn = None;
    for _ in 0..300 {
        if let Ok(c) = tokio::net::UnixStream::connect(sock).await {
            conn = Some(c);
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let (r, mut w) = conn.expect("mcp.sock never came up").into_split();
    w.write_all(format!("{}\n", json!({"hello": {"token": token, "server": server}})).as_bytes()).await.unwrap();
    let mut lines = BufReader::new(r).lines();
    let line = tokio::time::timeout(Duration::from_secs(20), lines.next_line()).await.unwrap().unwrap().unwrap();
    (serde_json::from_str(&line).unwrap(), Session { lines, w, id: 0 })
}

impl Session {
    async fn call(&mut self, method: &str, params: Value) -> Value {
        self.id += 1;
        let ask = json!({"id": self.id, "method": method, "params": params});
        self.w.write_all(format!("{ask}\n").as_bytes()).await.unwrap();
        loop {
            let line =
                tokio::time::timeout(Duration::from_secs(30), self.lines.next_line()).await.unwrap().unwrap().unwrap();
            let msg: Value = serde_json::from_str(&line).unwrap();
            if msg["id"] == self.id {
                return msg;
            }
        }
    }
}

/// `pointman mcp --server spacesheep` for one session, on stdin and stdout.
struct Bridge {
    child: tokio::process::Child,
    stdin: tokio::process::ChildStdin,
    lines: tokio::io::Lines<BufReader<tokio::process::ChildStdout>>,
}

impl Bridge {
    fn start(sock: &Path, token: &str, log: &Path) -> Bridge {
        let mut child = tokio::process::Command::new(env!("CARGO_BIN_EXE_pointman"))
            .args(["mcp", "--server", "spacesheep", "--watch-every", "1", "--socket"])
            .arg(sock)
            .env("MB_TOKEN", token)
            .env_remove("POINTMAN_BOARD_TOKEN")
            .env_remove("MB_BOARD_TOKEN")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(std::fs::File::create(log).unwrap())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let stdin = child.stdin.take().unwrap();
        let lines = BufReader::new(child.stdout.take().unwrap()).lines();
        Bridge { child, stdin, lines }
    }

    async fn send(&mut self, msg: Value) {
        self.stdin.write_all(format!("{msg}\n").as_bytes()).await.unwrap();
    }

    /// The next line it writes that `want` takes.
    async fn next(&mut self, secs: u64, want: impl Fn(&Value) -> bool) -> Value {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(secs);
        loop {
            let line =
                tokio::time::timeout_at(deadline, self.lines.next_line()).await.expect("the bridge said nothing");
            let msg: Value = serde_json::from_str(&line.unwrap().expect("the bridge stopped")).unwrap();
            if want(&msg) {
                return msg;
            }
        }
    }

    async fn ask(&mut self, id: u64, method: &str, params: Value) -> Value {
        self.send(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})).await;
        self.next(30, |m| m["id"] == id).await
    }
}

/// One op line to the node's own socket, and its answer.
async fn op(node: &Node, line: Value) -> Value {
    let (r, mut w) = tokio::net::UnixStream::connect(&node.socket).await.unwrap().into_split();
    w.write_all(format!("{line}\n").as_bytes()).await.unwrap();
    let mut lines = BufReader::new(r).lines();
    let line = tokio::time::timeout(Duration::from_secs(30), lines.next_line()).await.unwrap().unwrap().unwrap();
    serde_json::from_str(&line).unwrap()
}

fn tool_text(result: &Value) -> String {
    result["content"][0]["text"].as_str().unwrap_or_default().to_string()
}

#[tokio::test]
async fn signing_in_tokens_and_sessions_go_through_the_node() {
    let dir = Scratch::new("mcp");
    let public = setup(&dir, "");
    let opts = Opts::default();
    opts.vault.lock().unwrap().keys.insert("studio".into(), json!({"key": public, "opens": ["v1", "age"]}));
    {
        let mut o = opts.oauth.lock().unwrap();
        o.tokens.insert("tok-scene".into(), ("scene".into(), "james".into()));
        o.tokens.insert("tok-mia".into(), ("mias-agent".into(), "mia".into()));
    }
    let (oauth, vault) = (opts.oauth.clone(), opts.vault.clone());
    let mut core = Mock::start(opts).await;
    let node = start(&dir, &core, None);
    let (ctl, kinds) = running(&mut core, &node).await;
    assert!(kinds.contains(&"oauth_start".into()) && kinds.contains(&"oauth_code".into()), "{kinds:?}");
    assert!(!kinds.contains(&"docs.publish".into()), "no docs_repo, so no docs: {kinds:?}");

    // a session's hello: a token core doesn't know, or a server this node doesn't run, is refused
    let sock = dir.path("state/mcp.sock");
    let (no, _) = session(&sock, "tok-nobody", "spacesheep").await;
    assert_eq!(no["error"], "core doesn't know this session's board token");
    let (no, _) = session(&sock, "tok-scene", "nope").await;
    assert_eq!(no["error"], "studio has no MCP server \"nope\" on (it has: spacesheep)");
    let (hi, mut scene) = session(&sock, "tok-scene", "spacesheep").await;
    assert_eq!(hi["ok"], true, "{hi}");
    assert_eq!(
        (hi["member"].as_str(), hi["person"].as_str(), hi["machine"].as_str()),
        (Some("scene"), Some("james"), Some("studio"))
    );
    assert_eq!((hi["name"].as_str(), hi["instructions"].as_str()), (Some("Sheep"), Some("Sheep publishes pages.")));
    let mode = std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(&sock).unwrap().permissions());
    assert_eq!(mode & 0o777, 0o600, "only this user's sessions connect");

    // not signed in yet: a sign-in link, its state told to core as the session's person, started by its agent
    assert_eq!(scene.call("tools/list", json!({})).await["result"]["signed_in"], false);
    let link = scene.call("sign_in", json!({})).await;
    let url = link["result"]["url"].as_str().unwrap_or_else(|| panic!("{link}"));
    // the session gets core's go link; the provider's link goes to core with the state, to keep in memory (MB-820)
    let server = core.url().trim_end_matches('/').to_string();
    assert_eq!(url, format!("{server}/oauth/go/253b1730802f809c8d93cd9477b0625a22ffbe393496e00b5cae62a2429a4776"));
    let told = oauth.lock().unwrap().states.last().cloned().unwrap();
    let page = told["url"].as_str().unwrap_or_default().to_string();
    assert!(page.contains("state=st-james") && page.contains(&format!("redirect_uri={}/oauth/callback", core.url())), "{told}");
    assert_eq!(
        told,
        json!({"state": "st-james", "extension": "spacesheep", "person": "james", "machine": "studio", "started_by": "scene",
               "url": page})
    );

    // the provider sent the browser back to core: oauth_code brings the code, once, and the tokens are
    // sealed to this machine's key in the vault
    oauth
        .lock()
        .unwrap()
        .codes
        .insert("st-james".into(), ("c0de-secret-123".into(), Some("https://auth.example".into())));
    let done =
        job(&mut core, &ctl, &node, 601, "oauth_code", json!({"extension": "spacesheep", "state": "st-james"})).await;
    assert_eq!(done["status"], "done", "{done}");
    assert_eq!(done["message"], "Signed in to Sheep for @james");
    assert_eq!(done["result"], json!({"person": "james", "tools": 2}));
    let sealed = vault.lock().unwrap().seals.get(&(41, "studio".to_string())).cloned().expect("sealed for studio");
    let key = pointman_vault::MachineKey::load(&dir.path("secret.key")).unwrap();
    let opened: Value = serde_json::from_slice(&pointman_vault::unseal(&sealed, &key, 41).unwrap()).unwrap();
    assert!(opened["access_token"].as_str().unwrap().starts_with("at-"), "{opened}");
    assert!(!sealed.contains("at-") && !sealed.contains("c0de"), "sealed, not plain");
    let put = core.seen(0, 1.0, |f| f["method"] == "PUT" && f["path"] == "/v1/node/agent/secrets/41").await.unwrap();
    assert_eq!(put["body"]["info"], json!({"kind": "oauth", "name": "oauth.spacesheep.james"}));
    // the code is taken once: again, it fails, and says so without it
    let again =
        job(&mut core, &ctl, &node, 602, "oauth_code", json!({"extension": "spacesheep", "state": "st-james"})).await;
    assert_eq!(again["status"], "failed");
    let msg = again["message"].as_str().unwrap();
    assert!(msg.starts_with("Sheep: core has no code for that sign-in (404)"), "{msg}");
    let everything = format!("{:?}{}", core.history.lock().unwrap(), node.log_text());
    let reports: Vec<String> =
        core.history.lock().unwrap().iter().filter(|f| f["method"] == "PATCH").map(|f| f.to_string()).collect();
    assert!(
        !reports.iter().any(|r| r.contains("c0de")) && !node.log_text().contains("c0de"),
        "the code is in no report or log line"
    );
    assert!(
        !everything.contains(&format!("\"{}\"", opened["access_token"].as_str().unwrap())),
        "no token goes to core in the clear"
    );

    // signed in: the session's calls go upstream with its person's tokens, opened from the vault
    let listed = scene.call("tools/list", json!({"fresh": true})).await;
    assert_eq!(listed["result"], json!({"signed_in": true, "tools": [{"name": "stage_begin"}, {"name": "deploy"}]}));
    let called = scene.call("tools/call", json!({"name": "echo", "arguments": {"x": 1}})).await;
    let out: Value = serde_json::from_str(&tool_text(&called["result"])).unwrap();
    assert_eq!(out, json!({"person": "james", "token": "at-", "arguments": {"x": 1}}));
    assert_eq!(scene.call("nope", json!({})).await["error"], "no method nope");
    let people: Value =
        serde_json::from_str(&std::fs::read_to_string(dir.path("state/integrations/people.json")).unwrap()).unwrap();
    assert_eq!(people, json!({"spacesheep": ["james"]}));

    // another person's session never rides james's sign-in
    let (hi, mut mia) = session(&sock, "tok-mia", "spacesheep").await;
    assert_eq!(hi["person"], "mia");
    assert_eq!(mia.call("tools/list", json!({})).await["result"]["signed_in"], false);
    let refused = mia.call("tools/call", json!({"name": "echo"})).await;
    assert_eq!(refused["error"], "mia hasn't signed in to Sheep");

    // from the apps: oauth_start for someone signed in already, and for someone who isn't
    let done =
        job(&mut core, &ctl, &node, 603, "oauth_start", json!({"extension": "spacesheep", "person": "james"})).await;
    assert_eq!(
        (done["message"].as_str(), &done["result"]),
        (Some("Already signed in to Sheep"), &json!({"signed_in": true}))
    );
    let done = job(
        &mut core,
        &ctl,
        &node,
        604,
        "oauth_start",
        json!({"extension": "spacesheep", "person": "mia", "started_by": "james"}),
    )
    .await;
    assert_eq!(done["message"], "Open the link to sign in to Sheep");
    assert!(
        done["result"]["url"].as_str().unwrap().ends_with("/oauth/go/f4417650458ba4c1518462c3355baed4213bcdffe73fe1daeb7c221437b5131e"),
        "{done}"
    );
    assert_eq!(oauth.lock().unwrap().states.last().unwrap()["started_by"], "james");
    let done = job(&mut core, &ctl, &node, 605, "oauth_start", json!({"extension": "nope", "person": "james"})).await;
    assert_eq!(
        (done["status"].as_str(), done["message"].as_str()),
        (Some("failed"), Some("studio doesn't have nope on"))
    );
    let done = job(&mut core, &ctl, &node, 606, "oauth_start", json!({"extension": "spacesheep"})).await;
    assert_eq!(done["message"], "Sheep: who's signing in? (no person)");

    // node health asks it about each person whose sign-in this machine has used
    let health = op(&node, json!({"id": 1, "op": "node.health"})).await;
    let parts = health["parts"].as_array().unwrap_or_else(|| panic!("{health}"));
    let signin = parts.iter().find(|p| p["id"] == "extension/spacesheep/james").unwrap_or_else(|| panic!("{health}"));
    assert_eq!((signin["for"].as_str(), signin["parent"].as_str()), (Some("james"), Some("extension/spacesheep")));
    assert_eq!((signin["state"].as_str(), &signin["needs"]), (Some("ok"), &json!([])));

    // and its fix for a person's part (node.fix from the Python node's report): a sign-in link for them,
    // its state told to core, or that they're signed in already
    let fix = |part: &str| json!({"id": 2, "op": "node.fix", "part": part, "action": "auth"});
    let done = op(&node, fix("extension/spacesheep/james")).await;
    assert_eq!(
        done,
        json!({"id": 2, "ok": true, "message": "@james is signed in to Sheep already", "signed_in": true})
    );
    let done = op(&node, fix("extension/spacesheep/ana")).await;
    assert_eq!(done["message"], "Open the link to sign in to Sheep as @ana", "{done}");
    assert_eq!(
        done["url"],
        format!("{server}/oauth/go/37ecda9ddd80ef338a0bd7fea24a34c8f08dee8ebca5b74983e6b8fbc983a4ce"),
        "{done}"
    );
    let told = oauth.lock().unwrap().states.last().cloned().unwrap();
    let page = told["url"].as_str().unwrap_or_default().to_string();
    assert!(page.starts_with("https://auth.example/authorize?state=st-ana"), "{told}");
    assert_eq!(
        told,
        json!({"state": "st-ana", "extension": "spacesheep", "person": "ana", "machine": "studio", "started_by": null,
               "url": page})
    );
    let done = op(&node, fix("extension/spacesheep")).await;
    assert_eq!(done["error"], "sign-ins are per person: pick one under spacesheep");
    let done = op(&node, fix("extension/spacesheep/../x")).await;
    assert_eq!(done["error"], "no part \"../x\" under spacesheep");

    // a session's own end: `pointman mcp --server spacesheep`, for mia, who signs in while it's open
    let mut bridge = Bridge::start(&sock, "tok-mia", &dir.path("bridge.log"));
    let init = bridge.ask(1, "initialize", json!({"protocolVersion": "2025-06-18"})).await;
    assert_eq!(init["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(init["result"]["serverInfo"]["name"], "spacesheep");
    assert_eq!(init["result"]["instructions"], "Sheep publishes pages.");
    assert_eq!(init["result"]["capabilities"]["tools"]["listChanged"], true);
    let tools = bridge.ask(2, "tools/list", json!({})).await;
    assert_eq!(tools["result"]["tools"][0]["name"], "spacesheep_sign_in", "{tools}");
    let link = bridge.ask(3, "tools/call", json!({"name": "spacesheep_sign_in", "arguments": {}})).await;
    let text = tool_text(&link["result"]);
    assert_eq!(
        text,
        format!("Post this link to @mia (only they should open it) to sign in to Sheep on studio; it works for 15 minutes, so post it with needs=[\"mia\"] (it waits in their Needs You) and, in a thread, also_in_channel=true:\n{server}/oauth/go/f4417650458ba4c1518462c3355baed4213bcdffe73fe1daeb7c221437b5131e")
    );
    oauth.lock().unwrap().codes.insert("st-mia".into(), ("another-code".into(), None));
    let done =
        job(&mut core, &ctl, &node, 607, "oauth_code", json!({"extension": "spacesheep", "state": "st-mia"})).await;
    assert_eq!(done["message"], "Signed in to Sheep for @mia");
    bridge.next(15, |m| m["method"] == "notifications/tools/list_changed").await;
    let tools = bridge.ask(4, "tools/list", json!({})).await;
    assert_eq!(tools["result"]["tools"], json!([{"name": "stage_begin"}, {"name": "deploy"}]));
    let called = bridge.ask(5, "tools/call", json!({"name": "echo", "arguments": {"y": 2}})).await;
    let out: Value = serde_json::from_str(&tool_text(&called["result"])).unwrap();
    assert_eq!((out["person"].as_str(), &out["arguments"]), (Some("mia"), &json!({"y": 2})));
    assert_eq!(bridge.ask(6, "ping", json!({})).await["result"], json!({}));
    assert_eq!(bridge.ask(7, "resources/list", json!({})).await["error"]["code"], -32601);
    drop(bridge.stdin);
    let status =
        tokio::time::timeout(Duration::from_secs(10), bridge.child.wait()).await.expect("it ends with stdin").unwrap();
    assert!(status.success());
}

/// Node health on this node (`--reports`, MB-350): `auth` on a person's part of a server the node serves
/// is a sign-in link for them, as health.py's _fix_extension had it, and only they can ask for it (core
/// sends who asked as `person`).
#[tokio::test]
async fn node_health_signs_a_person_in_to_a_server_the_node_serves() {
    let dir = Scratch::new("mcp-health");
    setup(&dir, "");
    let opts = Opts::default();
    let oauth = opts.oauth.clone();
    let mut core = Mock::start(opts).await;
    let (home, tools) = (dir.path("home"), dir.path("tools")); // no claude, codex or gemini: nothing real runs
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&tools).unwrap();
    let tools_arg = tools.to_string_lossy().into_owned();
    let node = start_with(&dir, &core, None, &["--reports", "--health-tools", &tools_arg], &[("HOME", &home)]);
    let (ctl, kinds) = running(&mut core, &node).await;
    assert!(kinds.iter().any(|k| k == "health.fix"), "{kinds:?}");

    let fix = |part: &str, person: &str| json!({"part": part, "action": "auth", "person": person});
    let done = job(&mut core, &ctl, &node, 701, "health.fix", fix("extension/spacesheep/ana", "ana")).await;
    assert_eq!(
        (done["status"].as_str(), done["message"].as_str()),
        (Some("done"), Some("Open the link to sign in to Sheep as @ana")),
        "{done}"
    );
    // ana gets core's go link; the provider's link went to core with the state (MB-820)
    let server = core.url().trim_end_matches('/').to_string();
    assert_eq!(
        done["result"]["url"],
        format!("{server}/oauth/go/37ecda9ddd80ef338a0bd7fea24a34c8f08dee8ebca5b74983e6b8fbc983a4ce"),
        "{done}"
    );
    let told = oauth.lock().unwrap().states.last().cloned().unwrap();
    let page = told["url"].as_str().unwrap_or_default().to_string();
    assert!(page.starts_with("https://auth.example/authorize?state=st-ana"), "{told}");
    assert_eq!(
        told,
        json!({"state": "st-ana", "extension": "spacesheep", "person": "ana", "machine": "studio", "started_by": "ana",
               "url": page})
    );
    let done = job(&mut core, &ctl, &node, 702, "health.fix", fix("extension/spacesheep/ana", "mia")).await;
    assert_eq!(
        (done["status"].as_str(), done["message"].as_str()),
        (Some("failed"), Some("only @ana can sign in as @ana")),
        "{done}"
    );
    let done = job(&mut core, &ctl, &node, 703, "health.fix", fix("extension/spacesheep", "ana")).await;
    assert_eq!(done["message"], "sign-ins are per person: pick one under spacesheep", "{done}");
}

/// A stand-in `claude` for a woken run: it keeps its MCP config and settings, answers its prompt and
/// ends. Kept waiting for more, it and its run-keep outlived every run of the test (thread 868 [5838]).
const CLAUDE: &str = r#"#!/bin/sh
here="$(dirname "$0")"
printf '%s\n' "$@" > "$here/argv.txt"
prev=
for a in "$@"; do
  [ "$prev" = "--mcp-config" ] && cp "$a" "$here/mcp.json"
  [ "$prev" = "--settings" ] && printf '%s' "$a" > "$here/settings.json"
  prev=$a
done
IFS= read -r line
echo '{"type":"result","is_error":false,"result":"ok","total_cost_usd":0}'
"#;

#[tokio::test]
async fn a_woken_run_gets_what_the_node_serves_and_none_of_claude_codes_own() {
    // MB-256 (cairn, thread 2800 [3711]): Claude Code's own Spacesheep entry may never have been signed in,
    // while the node serves Spacesheep itself, signed in as each session's person. And a name granted from
    // Claude Code's config no longer brings that server in: the workspace's servers are core's (thread 10562)
    let dir = Scratch::new("mcp-wake");
    setup(&dir, "");
    let folder = dir.path("scene");
    std::fs::create_dir_all(&folder).unwrap();
    let folder = folder.canonicalize().unwrap();
    std::fs::write(dir.path("allow.toml"), "").unwrap();
    let claude = dir.path("bin/claude");
    std::fs::create_dir_all(claude.parent().unwrap()).unwrap();
    std::fs::write(&claude, CLAUDE).unwrap();
    std::fs::set_permissions(&claude, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    std::fs::create_dir_all(dir.path("agents")).unwrap();
    std::fs::write(dir.path("agents/scene.token"), "tok-scene\n").unwrap();
    let spacesheep = json!({"type": "http", "url": "https://mcp.spacesheep.dev/mcp"}); // never signed in
    let grafana = json!({"command": "grafana-mcp"});
    let claude_json = dir.path("claude.json");
    std::fs::write(&claude_json, json!({"mcpServers": {"spacesheep": spacesheep, "grafana": grafana}}).to_string())
        .unwrap();

    let opts = Opts::default();
    opts.oauth.lock().unwrap().tokens.insert("tok-scene".into(), ("scene".into(), "james".into()));
    let mut core = Mock::start(opts).await;
    let (claude_s, claude_json_s, agents_s) = (
        claude.to_string_lossy().into_owned(),
        claude_json.to_string_lossy().into_owned(),
        dir.path("agents").to_string_lossy().into_owned(),
    );
    let node = start_with(
        &dir,
        &core,
        None,
        &[
            "--kinds",
            "agent.wake,agent.prompt,agent.stop,agent.run",
            "--claude-bin",
            &claude_s,
            "--claude-json",
            &claude_json_s,
            "--agents-dir",
            &agents_s,
        ],
        &[],
    );
    let (ctl, _) = running(&mut core, &node).await;

    let wake = json!({"run_id": 5, "handle": "scene", "channel": 9, "folder": folder.to_string_lossy(),
                      "harness": "claude", "mcp": "board", "permission_mode": "auto",
                      "session": {"id": "3b64a1c2-0d4e-4f5a-8b6c-7d8e9f0a1b2c", "how": "new"},
                      "prompt": "You are @scene.", "resident": false,
                      "mcp_servers": ["spacesheep", "grafana", "missing", "pointman"]});
    let done = job(&mut core, &ctl, &node, 71, "agent.wake", wake).await;
    assert_eq!(done["status"], "done", "{done}");
    let bin = claude.parent().unwrap();
    for _ in 0..100 {
        if bin.join("mcp.json").exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let config: Value = serde_json::from_str(&std::fs::read_to_string(bin.join("mcp.json")).unwrap()).unwrap();
    let servers = config["mcpServers"].as_object().unwrap();
    let mut names: Vec<&String> = servers.keys().collect();
    names.sort();
    // and the gateway to the workspace's servers (EXT-174), in every run beside what the node serves
    assert_eq!(names, ["pointman", "pointman-tools", "spacesheep"], "Claude Code's own servers stay out, granted or not");
    assert!(!servers.contains_key("grafana"));
    let argv = std::fs::read_to_string(bin.join("argv.txt")).unwrap();
    assert!(argv.lines().any(|a| a == "--strict-mcp-config"), "no other config loads: {argv}");
    assert_eq!(servers["pointman"]["env"]["MB_SESSION"], "3b64a1c2-0d4e-4f5a-8b6c-7d8e9f0a1b2c", "the board stays");
    let entry = &servers["spacesheep"];
    let sock = dir.path("state/mcp.sock");
    assert_eq!(
        (&entry["args"], &entry["env"]),
        (&json!(["mcp", "--server", "spacesheep", "--socket", sock]), &json!({"MB_TOKEN": "tok-scene"}))
    );
    let settings: Value = serde_json::from_str(&std::fs::read_to_string(bin.join("settings.json")).unwrap()).unwrap();
    assert!(settings["allowedMcpServers"].as_array().unwrap().contains(&json!({"serverName": "spacesheep"})));

    // the entry as the run starts it: the node's server, as the agent's person
    let mut child = tokio::process::Command::new(entry["command"].as_str().unwrap())
        .args(entry["args"].as_array().unwrap().iter().map(|a| a.as_str().unwrap()))
        .env("MB_TOKEN", "tok-scene")
        .env_remove("POINTMAN_BOARD_TOKEN")
        .env_remove("MB_BOARD_TOKEN")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(std::fs::File::create(dir.path("bridge.log")).unwrap())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let ask = json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18"}});
    stdin.write_all(format!("{ask}\n").as_bytes()).await.unwrap();
    let line = tokio::time::timeout(Duration::from_secs(20), lines.next_line()).await.unwrap().unwrap().unwrap();
    let init: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(init["result"]["serverInfo"]["name"], "spacesheep", "{init}");
    assert_eq!(init["result"]["instructions"], "Sheep publishes pages.");
}

/// The workspace's MCP servers, from core (thread 10562): a woken run gets those that apply to it, each secret
/// opened here from its seal, an OAuth one through the node as a made-up extension, and a stdio one on every node
/// it's added to (James, thread 649 [12181]: an old `mcp_stdio = false` is ignored); tool calls on that extension
/// are only for the agents core lists; `mcp.changed` gets the list again, and a server that's gone stops.
#[tokio::test]
async fn the_workspaces_servers_reach_the_agents_they_apply_to() {
    let dir = Scratch::new("mcp-records");
    let public = setup(&dir, "");
    // the made-up extensions run the SDK's pointman_mcp_remote (OAuth) and pointman_mcp_client (a key or none): the
    // stand-in plays both here
    std::fs::write(dir.path("sdk/pointman_mcp_remote.py"), SCRIPT).unwrap();
    std::fs::write(dir.path("sdk/pointman_mcp_client.py"), SCRIPT).unwrap();
    let folder = dir.path("scene");
    std::fs::create_dir_all(&folder).unwrap();
    let folder = folder.canonicalize().unwrap();
    std::fs::write(dir.path("allow.toml"), "mcp_stdio = false\n").unwrap();
    let claude = dir.path("bin/claude");
    std::fs::create_dir_all(claude.parent().unwrap()).unwrap();
    std::fs::write(&claude, CLAUDE).unwrap();
    std::fs::set_permissions(&claude, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    std::fs::create_dir_all(dir.path("agents")).unwrap();
    std::fs::write(dir.path("agents/scene.token"), "tok-scene\n").unwrap();
    let claude_json = dir.path("claude.json");
    std::fs::write(&claude_json, json!({"mcpServers": {"linear": {"command": "old-linear"}}}).to_string()).unwrap();

    let seal = |id: i64, payload: Value| json!({"secret_id": id, "sealed": pointman_vault::seal(payload.to_string().as_bytes(), &public, id, true).unwrap()});
    let linear = json!({"name": "linear", "transport": "http", "url": "https://mcp.linear.example/mcp",
                        "headers": {"Authorization": "secret:LINEAR_KEY"}, "env": {}, "auth": "header",
                        "secrets": {"LINEAR_KEY": seal(41, json!({"kind": "env", "vars": {"LINEAR_KEY": "Bearer lin_123"}}))}});
    let notes = json!({"name": "notes", "transport": "stdio", "command": "notes-mcp", "args": ["--quiet"],
                       "env": {"NOTES_TOKEN": "secret:NOTES"}, "headers": {}, "auth": "none",
                       "secrets": {"NOTES": seal(42, json!({"kind": "env", "vars": {"NOTES": "n-456"}}))}});
    let figma = json!({"name": "figma", "transport": "http", "url": "https://mcp.figma.example/mcp", "auth": "oauth",
                       "headers": {}, "env": {}, "secrets": {}});
    let unsealed = json!({"name": "drive-x", "transport": "http", "url": "https://x.example/mcp", "auth": "header",
                          "headers": {"X-Key": "secret:X_KEY"}, "secrets": {"X_KEY": null}});
    let listed = |r: &Value, agents: &[&str]| {
        let mut r = r.clone();
        r["agents"] = json!(agents);
        r
    };

    let opts = Opts::default();
    {
        let mut o = opts.oauth.lock().unwrap();
        o.tokens.insert("tok-scene".into(), ("scene".into(), "james".into()));
        o.tokens.insert("tok-other".into(), ("other".into(), "james".into()));
    }
    *opts.mcp_servers.lock().unwrap() =
        json!([listed(&figma, &["scene"]), listed(&linear, &["scene"]), listed(&notes, &["scene"])]);
    let mut core = Mock::start(opts.clone()).await;
    let (claude_s, claude_json_s, agents_s) = (
        claude.to_string_lossy().into_owned(),
        claude_json.to_string_lossy().into_owned(),
        dir.path("agents").to_string_lossy().into_owned(),
    );
    let node = start_with(
        &dir,
        &core,
        None,
        &[
            "--kinds",
            "agent.wake,agent.prompt,agent.stop,agent.run,mcp.changed",
            "--claude-bin",
            &claude_s,
            "--claude-json",
            &claude_json_s,
            "--agents-dir",
            &agents_s,
        ],
        &[],
    );
    let (_, _, _, ctl) = core.hello(5.0).await.expect("hello");
    // the list at the start: the OAuth server runs here as an extension of its own, beside the installed one
    let both = frame(&mut core, 40.0, |f| {
        let running = |id: &str| {
            f["extensions"].as_array().is_some_and(|x| x.iter().any(|e| e["id"] == id && e["state"] == "running"))
        };
        f["t"] == "update" && running("figma") && running("spacesheep")
    })
    .await;
    assert!(both.is_some(), "no update with figma and spacesheep running:\n{}", node.log_text());
    let asked = core.history.lock().unwrap().iter().find(|c| c["path"] == "/v1/node/agent/mcp-servers").cloned();
    assert_eq!(asked.unwrap()["query"]["machine"], "studio");
    let package = dir.path("state/mcp-servers/figma");
    assert!(package.join("extension.toml").is_file() && package.join("uv.lock").is_file());

    let wake = |run: i64, records: Value| {
        json!({"run_id": run, "handle": "scene", "channel": 9, "folder": folder.to_string_lossy(),
               "harness": "claude", "mcp": "board", "permission_mode": "auto",
               "session": {"id": "3b64a1c2-0d4e-4f5a-8b6c-7d8e9f0a1b2c", "how": "new"},
               "prompt": "You are @scene.", "resident": false, "mcp_servers": ["linear"], "mcp_records": records})
    };
    let bin = claude.parent().unwrap();
    // what the stand-in claude was started with, once it has a config with `name` in it
    let started_with = |name: &'static str| {
        let (file, argv) = (bin.join("mcp.json"), bin.join("argv.txt"));
        async move {
            for _ in 0..400 {
                let config = std::fs::read_to_string(&file).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok());
                if let Some(servers) = config.and_then(|c| c["mcpServers"].as_object().cloned()) {
                    if servers.contains_key(name) {
                        return Some((servers, std::fs::read_to_string(&argv).unwrap_or_default()));
                    }
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            None
        }
    };
    let records = json!([figma, linear, notes, unsealed]);
    let done = job(&mut core, &ctl, &node, 71, "agent.wake", wake(5, records)).await;
    assert_eq!(done["status"], "done", "{done}");
    let (servers, argv) = started_with("figma").await.unwrap_or_else(|| panic!("no run:\n{}", node.log_text()));
    let mut names: Vec<&String> = servers.keys().collect();
    names.sort();
    assert_eq!(names, ["figma", "linear", "notes", "pointman", "pointman-tools", "spacesheep"], "one whose secret isn't sealed");
    assert_eq!(
        servers["notes"],
        json!({"type": "stdio", "command": "notes-mcp", "args": ["--quiet"], "env": {"NOTES_TOKEN": "n-456"}}),
        "a command, its env opened here"
    );
    assert_eq!(
        servers["linear"],
        json!({"type": "http", "url": "https://mcp.linear.example/mcp", "headers": {"Authorization": "Bearer lin_123"}}),
        "core's linear, not Claude Code's own of the same name, its secret opened here"
    );
    let sock = dir.path("state/mcp.sock");
    assert_eq!(
        (&servers["figma"]["args"], &servers["figma"]["env"]),
        (&json!(["mcp", "--server", "figma", "--socket", sock]), &json!({"MB_TOKEN": "tok-scene"}))
    );
    assert!(argv.lines().any(|a| a == "--strict-mcp-config"), "{argv}");
    let log = node.log_text();
    assert!(!log.contains("MCP server notes is left out"), "{log}");
    assert!(
        log.contains("MCP server drive-x is left out") && log.contains("X_KEY isn't sealed to studio yet"),
        "{log}"
    );
    assert!(!log.contains("lin_123") && !log.contains("n-456"), "no secret's value in the log");

    // the made-up extension's tools are for the agents core lists; its sign-in is anyone's to start
    let (hello, mut ours) = session(&sock, "tok-scene", "figma").await;
    assert_eq!((hello["ok"].clone(), hello["member"].clone()), (json!(true), json!("scene")), "{hello}");
    let listed_tools = ours.call("tools/list", json!({})).await;
    assert_eq!(listed_tools["result"]["signed_in"], false, "{listed_tools}");
    let (_, mut theirs) = session(&sock, "tok-other", "figma").await;
    let refused = theirs.call("tools/list", json!({})).await;
    assert!(
        refused["error"].as_str().unwrap_or_default().contains("@other isn't given the MCP server figma"),
        "{refused}"
    );
    let call = theirs.call("tools/call", json!({"name": "x"})).await;
    assert!(call["error"].as_str().is_some(), "{call}");
    let status = theirs.call("status", json!({})).await;
    assert!(status.get("result").is_some(), "{status}");
    // spacesheep, installed here, still answers anyone
    let (_, mut sheep) = session(&sock, "tok-other", "spacesheep").await;
    assert!(sheep.call("tools/list", json!({})).await.get("result").is_some());

    // the gateway (EXT-174), in every run: each of the workspace's servers the agent is given, as they are now
    assert_eq!(
        (&servers["pointman-tools"]["args"], &servers["pointman-tools"]["env"]),
        (&json!(["mcp", "--gateway", "--socket", sock]), &json!({"MB_TOKEN": "tok-scene"}))
    );
    let (hello, mut gate) = session(&sock, "tok-scene", "*").await;
    assert_eq!((hello["ok"].clone(), hello["member"].clone()), (json!(true), json!("scene")), "{hello}");
    let mine = gate.call("servers", json!({})).await;
    assert_eq!(mine["result"], json!(["figma", "linear", "notes"]), "drive-x's secret isn't sealed here: {mine}");
    let tools = gate.call("tools/list", json!({"server": "linear"})).await;
    assert!(tools.get("result").is_some(), "{tools}");
    let installed = gate.call("tools/list", json!({"server": "spacesheep"})).await;
    assert!(installed["error"].as_str().unwrap_or_default().contains("has no MCP server \"spacesheep\""), "{installed}");
    let (_, mut other_gate) = session(&sock, "tok-other", "*").await;
    assert_eq!(other_gate.call("servers", json!({})).await["result"], json!([]));
    let refused = other_gate.call("tools/list", json!({"server": "linear"})).await;
    assert!(refused["error"].as_str().unwrap_or_default().contains("@other isn't given the MCP server linear"), "{refused}");

    // figma goes and @other is given linear: mcp.changed gets the list again, figma's extension stops, and the
    // gateway's sessions, still open, have what's given now (EXT-174: mid-turn, no restart)
    *opts.mcp_servers.lock().unwrap() = json!([listed(&linear, &["scene", "other"])]);
    let changed = job(&mut core, &ctl, &node, 73, "mcp.changed", json!({"agents": ["scene", "other"]})).await;
    assert_eq!(changed["status"], "done", "{changed}");
    assert_eq!(other_gate.call("servers", json!({})).await["result"], json!(["linear"]));
    assert!(other_gate.call("tools/list", json!({"server": "linear"})).await.get("result").is_some());
    assert_eq!(gate.call("servers", json!({})).await["result"], json!(["linear"]));
    assert!(changed["message"].as_str().unwrap().contains("stopped MCP server figma"), "{changed}");
    assert!(!package.exists(), "its package goes with it");
    let gone = frame(&mut core, 20.0, |f| {
        f["t"] == "update" && f["extensions"].as_array().is_some_and(|x| !x.iter().any(|e| e["id"] == "figma"))
    })
    .await;
    assert!(gone.is_some(), "figma still offered:\n{}", node.log_text());
    let bad = job(&mut core, &ctl, &node, 74, "mcp.changed", json!({"agents": ["Not A Handle"]})).await;
    assert_eq!(bad["status"], "failed");
}

/// One of the node's own methods (`load`, `save`, `people`), asked through the stand-in for the session's person.
async fn node_method(s: &mut Session, name: &str, arguments: Value) -> Result<Value, String> {
    let got = s.call("tools/call", json!({"name": name, "arguments": arguments})).await;
    match got.get("result") {
        Some(r) => Ok(serde_json::from_str(&tool_text(r)).unwrap_or_else(|_| panic!("{got}"))),
        None => Err(got["error"].as_str().unwrap_or_else(|| panic!("{got}")).to_string()),
    }
}

/// One refresher per token (thread 10562 [10805]): two machines signed in as one person to the same server through
/// one core. Only the machine core names refreshes (`oauth.load`'s `refresh`). The other's save is a 409
/// `not_refresher`, said once and nothing sealed, and it gets the refresher's version once core reseals it. A
/// sign-in's save (its state) moves the refresher, `oauth.people` is whose a machine refreshes, and a core from
/// before says nothing of it, so every machine refreshes its own.
#[tokio::test]
async fn one_machine_refreshes_a_persons_tokens_and_the_others_load_its_versions() {
    let (studio_dir, nixos_dir) = (Scratch::new("mcp-r1"), Scratch::new("mcp-r2"));
    let (studio_key, nixos_key) = (setup(&studio_dir, ""), setup(&nixos_dir, ""));
    let opts = Opts::default();
    {
        let mut v = opts.vault.lock().unwrap();
        v.keys.insert("studio".into(), json!({"key": studio_key, "opens": ["v1", "age"]}));
        v.keys.insert("nixos".into(), json!({"key": nixos_key, "opens": ["v1", "age"]}));
        let mut o = opts.oauth.lock().unwrap();
        o.tokens.insert("tok-scene".into(), ("scene".into(), "james".into()));
        o.refreshers = Some(Default::default());
    }
    let (oauth, vault) = (opts.oauth.clone(), opts.vault.clone());
    let mut core = Mock::start(opts).await;
    let studio = start_on(&studio_dir, &core, "studio", None, &[], &[]);
    let (to_studio, _) = running(&mut core, &studio).await;
    let nixos = start_on(&nixos_dir, &core, "nixos", None, &[], &[]);
    let _ = running(&mut core, &nixos).await;
    // what core does with each new version: opens nothing itself, but has it sealed to nixos too
    let reseal = |sid: i64| {
        let mut v = vault.lock().unwrap();
        let key = pointman_vault::MachineKey::load(&studio_dir.path("secret.key")).unwrap();
        let plain = pointman_vault::unseal(&v.seals[&(sid, "studio".to_string())], &key, sid).unwrap();
        v.seals.insert((sid, "nixos".into()), pointman_vault::seal(&plain, &nixos_key, sid, true).unwrap());
    };
    let refresher =
        |o: &mock::MockOAuth| o.refreshers.as_ref().unwrap().get(&("spacesheep".into(), "james".into())).cloned();

    // signed in on studio: the save says which sign-in it is, so core takes it and studio refreshes these
    oauth.lock().unwrap().codes.insert("st-james".into(), ("c0de-1".into(), None));
    let done =
        job(&mut core, &to_studio, &studio, 601, "oauth_code", json!({"extension": "spacesheep", "state": "st-james"}))
            .await;
    assert_eq!(done["message"], "Signed in to Sheep for @james", "{done}");
    let post = core.seen(0, 1.0, |f| f["method"] == "POST" && f["path"] == "/v1/node/agent/oauth/tokens").await;
    assert_eq!(
        post.unwrap()["body"],
        json!({"extension": "spacesheep", "person": "james", "machine": "studio", "state": "st-james"})
    );
    assert_eq!(refresher(&oauth.lock().unwrap()).as_deref(), Some("studio"));
    reseal(41);

    // both machines have that version; only studio is told it refreshes it, and whose it refreshes
    let (_, mut on_studio) = session(&studio_dir.path("state/mcp.sock"), "tok-scene", "spacesheep").await;
    let (_, mut on_nixos) = session(&nixos_dir.path("state/mcp.sock"), "tok-scene", "spacesheep").await;
    let first = node_method(&mut on_studio, "load", json!({})).await.unwrap();
    let theirs = node_method(&mut on_nixos, "load", json!({})).await.unwrap();
    assert_eq!((&first["refresh"], &theirs["refresh"]), (&json!(true), &json!(false)));
    assert!(first["data"]["access_token"].as_str().unwrap().starts_with("at-") && first["data"] == theirs["data"]);
    assert_eq!(node_method(&mut on_studio, "people", json!({})).await.unwrap(), json!({"people": ["james"]}));
    assert_eq!(node_method(&mut on_nixos, "people", json!({})).await.unwrap(), json!({"people": []}));
    let asked = core.seen(0, 1.0, |f| f["path"] == "/v1/node/agent/oauth/refreshes").await.unwrap();
    assert_eq!(asked["query"]["machine"], "studio");

    // a refresh from nixos: core turns it down, the node says so plainly once, and nothing is sealed or sent again
    let calls = core.history.lock().unwrap().len();
    let refused = node_method(&mut on_nixos, "save", json!({"data": {"access_token": "at-nixos"}})).await.unwrap_err();
    assert_eq!(
        refused,
        "nixos doesn't refresh @james's spacesheep sign-in (another machine does), so core didn't take this version: \
         studio refreshes @james's spacesheep sign-in"
    );
    let sent: Vec<String> = core.history.lock().unwrap()[calls..]
        .iter()
        .filter(|f| f["path"].as_str().is_some_and(|p| p.contains("/oauth/tokens") || p.contains("/secrets/")))
        .map(|f| format!("{} {}", f["method"].as_str().unwrap(), f["path"].as_str().unwrap()))
        .collect();
    assert_eq!(sent, ["POST /v1/node/agent/oauth/tokens"], "asked once, and nothing sealed");
    assert_eq!(nixos.log_text().matches("nixos doesn't refresh @james's spacesheep sign-in").count(), 1);
    assert_eq!(refresher(&oauth.lock().unwrap()).as_deref(), Some("studio"));

    // studio's refresh is taken. nixos keeps loading the version before until core has resealed the new one
    let saved = node_method(&mut on_studio, "save", json!({"data": {"access_token": "at-2"}})).await;
    assert_eq!(saved.unwrap(), json!({}));
    assert_eq!(oauth.lock().unwrap().versions[&("spacesheep".to_string(), "james".to_string())], [41, 42]);
    let theirs = node_method(&mut on_nixos, "load", json!({})).await.unwrap();
    assert_eq!(theirs["data"], first["data"]);
    reseal(42);
    let theirs = node_method(&mut on_nixos, "load", json!({})).await.unwrap();
    assert_eq!(theirs, json!({"data": {"access_token": "at-2"}, "refresh": false}));

    // a sign-in on nixos (its save has its state) moves the refresher there
    let saved =
        node_method(&mut on_nixos, "save", json!({"data": {"access_token": "at-3"}, "state": "st-again"})).await;
    assert_eq!(saved.unwrap(), json!({}));
    assert_eq!(refresher(&oauth.lock().unwrap()).as_deref(), Some("nixos"));
    assert_eq!(node_method(&mut on_nixos, "people", json!({})).await.unwrap(), json!({"people": ["james"]}));
    assert_eq!(node_method(&mut on_studio, "people", json!({})).await.unwrap(), json!({"people": []}));
    let mine = node_method(&mut on_studio, "load", json!({})).await.unwrap();
    assert_eq!(mine, json!({"data": {"access_token": "at-2"}, "refresh": false}));

    // a core from before says nothing of refreshing: every machine refreshes its own, for the people it has used
    oauth.lock().unwrap().refreshers = None;
    assert_eq!(node_method(&mut on_studio, "load", json!({})).await.unwrap()["refresh"], true);
    assert_eq!(node_method(&mut on_studio, "people", json!({})).await.unwrap(), json!({"people": ["james"]}));
    let saved = node_method(&mut on_studio, "save", json!({"data": {"access_token": "at-4"}})).await;
    assert_eq!(saved.unwrap(), json!({}));
}

#[tokio::test]
async fn a_session_with_no_node_gets_the_sign_in_tool_and_an_error() {
    let dir = Scratch::new("mcpnone");
    let mut bridge = Bridge::start(&dir.path("missing.sock"), "tok-x", &dir.path("bridge.log"));
    let init = bridge.ask(1, "initialize", json!({"protocolVersion": "1999-01-01"})).await;
    assert_eq!(init["result"]["protocolVersion"], "2025-11-25", "the newest it speaks");
    assert_eq!(bridge.ask(2, "tools/list", json!({})).await["result"]["tools"], json!([]));
    let got = bridge.ask(3, "tools/call", json!({"name": "deploy"})).await;
    assert_eq!(got["result"]["isError"], true);
    assert!(tool_text(&got["result"]).starts_with("this machine's node isn't running spacesheep"), "{got}");
}
