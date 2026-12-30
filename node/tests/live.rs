//! Agents' live sessions in voice calls (docs/dev/call.md "Live sessions"; VOICE-6, thread 17032), end to end
//! against the mock core: a stand-in voice extension opens a call pane (signed, as an app opens it), has an agent
//! join it (`agents.join`), speaks to it, interrupts it and takes it out; a stand-in `claude` plays the agent's
//! session in stream-json, its words in pieces. Core makes the run (`POST /v1/node/agents/{handle}/live`); the mock
//! answers what the test sets. One test, ignored unless `POINTMAN_REAL_CLAUDE` names a Claude Code to run, does the
//! same with the real one (on haiku): `POINTMAN_REAL_CLAUDE=$(command -v claude) cargo test --test live -- --ignored`.

// Unix only for now: these drive the node through its Unix socket, signals and sh stand-ins (MB-359).
#![cfg(unix)]

mod mock;

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::time::Duration;

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use mock::{Ctl, Event, Mock, Node, Opts, Scratch, TOKEN};
use serde_json::{json, Value};
use tokio::sync::mpsc::UnboundedSender;

const MACHINE: &str = "testbox";

const MANIFEST: &str = r#"
[extension]
id = "voice"
name = "Voice"
version = "0.1.0"

[run]
command = ["python", "voice.py"]
runtime = "python3.12"

[permissions]
agents = true

[[panes]]
id = "call"
title = "Call"
format = "call"
opens = ["menu", "command"]
"#;

/// The stand-in voice extension. At its call's open it answers the call, then (in its target's order) has the agent
/// join (`join`), says hello and waits for its turn, interrupts a long one, and leaves (`leave`), or not (the call's
/// close takes it out); or it leaves partway through the long one (`leave_mid`). What it hears, and what each call answered, goes to log.txt in its state folder.
const SCRIPT: &str = r#"
import json, os, sys, threading, time

out = threading.Lock()
def send(o):
    with out:
        sys.stdout.write(json.dumps(o) + "\n")
        sys.stdout.flush()

state_dir, answers, waiting, n = ".", {}, {}, [0]
events, cond = [], threading.Condition()

def got(meth, p):
    with cond:
        events.append((meth, p, time.time()))
        cond.notify_all()

def wait_for(pred, secs=120):
    end = time.time() + secs
    with cond:
        while True:
            for e in events:
                if pred(e):
                    return e
            left = end - time.time()
            if left <= 0:
                log("timed out")
                raise SystemExit
            cond.wait(min(left, 1))

def log(line):
    with open(os.path.join(state_dir, "log.txt"), "a") as f:
        f.write(line + "\n")

def heard(prefix, secs=10):
    end = time.time() + secs
    while time.time() < end:
        with open(os.path.join(state_dir, "log.txt")) as f:
            if any(l.startswith(prefix) for l in f):
                return True
        time.sleep(0.05)
    return False

def to_wire(params):
    o = dict(params)
    if "live" in o: o["live"] = {"id": "run_%d" % o["live"]}
    if "agent" in o: o["agent"] = {"name": o["agent"]}
    if "pane" in o: o["pane"] = {"id": o["pane"]}
    if "effort" in o: o["effort"] = "EFFORT_" + o["effort"].upper()
    return o

def old(meth, p):
    o = {"live": int(p["live"]["id"][4:]), "seq": int(p.get("seq", 0))}
    if meth == "agents.text": o["text"] = p.get("text", "")
    if meth == "agents.tool":
        o["name"] = p.get("name", "")
        o["state"] = p.get("state", "").replace("STATE_", "").lower()
        o["id"] = p.get("id", "")
        if p.get("text"): o["text"] = p["text"]
    if meth == "agents.turn":
        o["text"] = p.get("text", "")
        o["interrupted"] = bool(p.get("interrupted"))
    if meth == "agents.left":
        o["reason"] = p.get("reason", "").replace("REASON_", "").lower()
        if p.get("error"): o["error"] = p["error"]
    return o

def from_wire(r):
    o = dict(r)
    if "live" in o and isinstance(o["live"], dict): o["live"] = int(o["live"]["id"][4:])
    if "voiceSpeed" in o: o["voice_speed"] = o.pop("voiceSpeed")
    return o

def ask(method, **params):
    params = to_wire(params)
    n[0] += 1
    i = 700 + n[0]
    waiting[i] = threading.Event()
    send({"jsonrpc": "2.0", "id": i, "method": method, "params": params})
    waiting[i].wait(30)
    a = answers.pop(i, {"error": {"message": "no answer"}})
    res = from_wire(a["result"]) if "result" in a else a.get("error")
    log("%s %s" % (method, json.dumps(res, sort_keys=True)))
    return (res if "result" in a else {})

def call(pid, t):
    j = ask("agents.join", agent=t["agent"], pane=pid, instructions="Speak in short sentences.", effort="low")
    if "live" not in j:
        return
    live = j["live"]
    ask("agents.say", live=live, text="James: hello")
    heard("agents.turn ")
    ask("agents.say", live=live, text="James: count to a thousand")
    heard('agents.text {"live": %d, "seq": 6' % live)
    if t.get("leave_mid"):
        ask("agents.leave", live=live)
        return
    ask("agents.interrupt", live=live)
    heard('agents.turn {"interrupted": true, "live": %d' % live)
    if t.get("leave"):
        ask("agents.leave", live=live)
    ask("agents.say", live=12345, text="not mine")

def real(pid, t):
    # the real Claude Code: its first words' and its interrupt's times are logged, for the engine's numbers
    j = ask("agents.join", agent=t["agent"], pane=pid, effort="low",
            instructions="This is a test call. The secret word is KIWI. Answer in one short sentence, with no tools.")
    if "live" not in j:
        return
    live, mine = j["live"], lambda e: e[1].get("live") == j["live"]
    said = time.time()
    ask("agents.say", live=live, text="James: say hello in three words")
    piece = wait_for(lambda e: mine(e) and e[0] == "agents.text")
    first = wait_for(lambda e: mine(e) and e[0] == "agents.turn")
    log("timing first_piece_ms=%d first_turn_ms=%d" % ((piece[2] - said) * 1000, (first[2] - said) * 1000))
    ask("agents.say", live=live, text="James: write the numbers from one to four hundred in words, one per line")
    wait_for(lambda e: mine(e) and e[0] == "agents.text" and e[1]["seq"] > first[1]["seq"] + 3)
    stop = time.time()
    ask("agents.interrupt", live=live)
    second = wait_for(lambda e: mine(e) and e[0] == "agents.turn" and e[1]["seq"] > first[1]["seq"])
    log("timing interrupt_ms=%d" % ((second[2] - stop) * 1000))
    ask("agents.say", live=live, text="James: what is the secret word in your instructions? One word.")
    wait_for(lambda e: mine(e) and e[0] == "agents.turn" and e[1]["seq"] > second[1]["seq"])
    ask("agents.leave", live=live)
    wait_for(lambda e: mine(e) and e[0] == "agents.left")
    log("real done")

for line in sys.stdin:
    m = json.loads(line)
    meth, p, i = m.get("method"), m.get("params") or {}, m.get("id")
    ok = lambda r: send({"jsonrpc": "2.0", "id": i, "result": r})
    if meth is None and i in waiting:
        answers[i] = m
        waiting.pop(i).set()
    elif meth == "initialize":
        state_dir = p["stateDir"]
        ok({"protocol": "PROTOCOL_TYPED", "id": "voice", "version": "0.1.0"})
    elif meth == "pane.open":
        pid = p["pane"]["id"]
        log("open %s" % pid)
        ok({"format": "PANE_FORMAT_CALL", "title": "Call in #board-eng", "call": {
            "down": {"codec": "CODEC_OPUS", "rate": 48000, "channels": 1}, "up": {"codec": "CODEC_OPUS", "rate": 16000, "channels": 1}}})
        t = p.get("target") or {}
        threading.Thread(target=real if t.get("real") else call, args=(pid, t), daemon=True).start()
    elif meth and meth.startswith("agents."):
        q = old(meth, p)
        log("%s %s" % (meth, json.dumps(q, sort_keys=True)))
        got(meth, q)
    elif meth == "pane.close":
        log("close %s %s" % (p["pane"]["id"], p["reason"]))
    elif meth == "shutdown":
        ok({})
        break
    elif i is not None and meth is not None:
        send({"jsonrpc": "2.0", "id": i, "error": {"code": -32000, "message": "no " + str(meth)}})
"#;

/// The agent's session: notes its arguments and what it's given. Spoken to, it streams two pieces of words, a tool
/// call and its result, and its turn's end; asked to count, it streams a piece and goes on until it's interrupted
/// (a `control_request`), then ends that turn as Claude Code 2.1.306 does, in an error with nothing said
/// (`error_during_execution`, a cost of 0). Interrupted while idle, it only answers. It ends when its input closes.
const STANDIN: &str = r#"#!/bin/sh
here="$(dirname "$0")"
printf '%s\n' "$@" > "$here/args"
ev() { printf '{"type":"stream_event","event":%s,"parent_tool_use_id":null}\n' "$1"; }
words() { ev "{\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"$1\"}}"; }
counting=""
while IFS= read -r line; do
  printf '%s\n' "$line" >> "$here/input"
  case "$line" in
    *control_request*)
      echo '{"type":"control_response","response":{"subtype":"success","request_id":"x","response":{"still_queued":[]}}}'
      if [ -n "$counting" ]; then
        echo '{"type":"result","subtype":"error_during_execution","is_error":true,"stop_reason":null,"total_cost_usd":0}'
      fi
      counting="" ;;
    *count*)
      words "One, " ; counting=1 ;;
    *)
      echo '{"type":"system","subtype":"init","session_id":"3b64a1c2-0d4e-4f5a-8b6c-7d8e9f0a1b2c"}'
      words "Hi " ; words "James."
      ev '{"type":"content_block_start","index":1,"content_block":{"type":"tool_use","id":"toolu_1","name":"Read","input":{}}}'
      echo '{"type":"assistant","message":{"content":[{"type":"tool_use","id":"toolu_1","name":"Read","input":{"file_path":"/x/notes.md"}}]},"parent_tool_use_id":null}'
      echo '{"type":"user","message":{"role":"user","content":[{"tool_use_id":"toolu_1","type":"tool_result","content":"ok"}]},"parent_tool_use_id":null}'
      echo '{"type":"result","is_error":false,"result":"Hi James.","total_cost_usd":0.02}' ;;
  esac
done
"#;

const SESSION: &str = "3b64a1c2-0d4e-4f5a-8b6c-7d8e9f0a1b2c";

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

fn unix_now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64
}

fn sha256_hex(b: &[u8]) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(b).iter().map(|x| format!("{x:02x}")).collect()
}

/// A call pane's `pane.open` as core sends it for an app: a fresh key sealed to the machine, the open signed, in
/// thread 17032.
fn open_call(dir: &Scratch, phone: &Phone, job: i64, pane: &str, byte: u8, target: Value) -> Value {
    let file = dir.path("secret.key");
    for _ in 0..100 {
        if file.exists() {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let public = pointman_vault::MachineKey::load(&file).unwrap().public_key();
    let sealed = pointman_vault::seal_terminal_key(&[byte; 32], &public, MACHINE, "call").unwrap();
    let open_id = format!("open_{job}");
    let payload = json!({"op": "pane.open", "ws": "ws_1", "machine": MACHINE, "ts": unix_now(),
        "nonce": format!("{job:032x}"), "extension": "voice", "open": "call", "target": target,
        "open_id": open_id, "sealed_key_sha256": sha256_hex(&B64.decode(&sealed).unwrap())});
    json!({"t": "command", "id": job, "kind": "pane.open", "params": {
        "pane": pane, "extension": "voice", "open": "call", "target": target, "context": {"channel": "ch_17032"},
        "viewer": {"person": "james"}, "open_id": open_id, "sealed_key": sealed, "signed": phone.sign(&payload)}})
}

/// The call's primer core gives a live session (VOICE-49): the agent's newest posts, for a fresh session.
const PRIMER: &str = "You are @scene on Pointman, joining a voice call. Your 1 newest posts: [17033] the loft's beams.";

/// What core's live route answers for a run: an `agent.wake`'s params but `resident`, the call's primer as its
/// prompt, and the agent's voice.
fn live_answer(run: i64, folder: &Path) -> (u16, Value) {
    (
        201,
        json!({"run_id": run, "handle": "scene", "channel": 17032, "folder": folder.to_string_lossy(),
               "harness": "claude", "model": null, "mcp": "board", "session": {"id": SESSION, "how": "resume"},
               "behaviors": [], "mcp_servers": [], "mcp_records": [], "permissions": [], "profile": null,
               "notes": null, "missing": [], "voice": "af_heart", "voice_speed": 1.1, "prompt": PRIMER}),
    )
}

/// The same for the real Claude Code, on the cheapest model: the agent's own session, made first as a run would have,
/// and resumed (a resumed session takes its system prompt as first recorded unless the record's off: the case that
/// matters).
fn real_answer(run: i64, folder: &Path, real: &Path) -> (u16, Value) {
    let (status, mut a) = live_answer(run, folder);
    let id = format!("{:08x}-1c2d-4e3f-8a4b-{:012x}", run, unix_now());
    std::fs::create_dir_all(folder).unwrap();
    let made = std::process::Command::new(real)
        .args(["-p", "--model", "haiku", "--session-id", &id, "Say OK."])
        .current_dir(folder)
        .output()
        .unwrap();
    assert!(made.status.success(), "{}", String::from_utf8_lossy(&made.stderr));
    a["session"] = json!({"id": id, "how": "resume"});
    a["model"] = json!("haiku");
    (status, a)
}

struct Setup {
    core: Mock,
    node: Node,
    ctl: UnboundedSender<Ctl>,
    bin: std::path::PathBuf,
}

/// The node and the stand-in extension, its sessions the stand-in `claude`'s, or `real`'s (only the test that asks).
async fn ready(dir: &Scratch, phone: &Phone, live: Vec<(u16, Value)>, real: Option<&Path>) -> Setup {
    let root = dir.path("ext/voice/0.1.0");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("extension.toml"), MANIFEST).unwrap();
    std::fs::write(root.join("voice.py"), SCRIPT).unwrap();
    std::fs::write(
        dir.path("agent.toml"),
        format!("extensions = [\"voice\"]\nextensions_dir = \"{}\"\n", dir.path("ext").display()),
    )
    .unwrap();
    std::fs::write(
        dir.path("allow.toml"),
        format!(
            "workspace = \"ws_1\"\n[[devices]]\nname = \"phone\"\nkey = \"{}\"\nfingerprint = \"{}\"\n\
             handle = \"james\"\n",
            phone.key, phone.fp
        ),
    )
    .unwrap();
    for d in ["state", "sdk", "scene", "agents", "bin"] {
        std::fs::create_dir_all(dir.path(d)).unwrap();
    }
    let claude = dir.path("bin/claude");
    match real {
        // the real one, its arguments noted as the stand-in's are
        Some(real) => std::fs::write(
            &claude,
            format!("#!/bin/sh\nprintf '%s\\n' \"$@\" > \"$(dirname \"$0\")/args\"\nexec {real:?} \"$@\"\n"),
        )
        .unwrap(),
        None => std::fs::write(&claude, STANDIN).unwrap(),
    }
    std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::write(dir.path("agents/scene.token"), "scene-token\n").unwrap();
    std::fs::write(dir.path("claude.json"), "{}").unwrap();

    let opts = Opts::default();
    opts.live.lock().unwrap().extend(live);
    let mut core = Mock::start(opts).await;
    let (config, allow, key) = (dir.path("agent.toml"), dir.path("allow.toml"), dir.path("secret.key"));
    let (claude_json, agents) = (dir.path("claude.json"), dir.path("agents"));
    let args = [
        "--extensions",
        "--kinds",
        "node_ping,agent.prompt,agent.wake",
        "--config",
        config.to_str().unwrap(),
        "--allow-file",
        allow.to_str().unwrap(),
        "--machine",
        MACHINE,
        "--key-file",
        key.to_str().unwrap(),
        "--claude-bin",
        claude.to_str().unwrap(),
        "--claude-json",
        claude_json.to_str().unwrap(),
        "--agents-dir",
        agents.to_str().unwrap(),
    ];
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
    update.unwrap_or_else(|| panic!("the extension isn't running:\n{}", node.log_text()));
    Setup { core, node, ctl, bin: dir.path("bin") }
}

async fn frame(core: &mut Mock, secs: f64, want: impl Fn(&Value) -> bool) -> Option<Value> {
    core.wait(secs, |e| match e {
        Event::Frame { frame, .. } if want(&frame) => Some(frame),
        _ => None,
    })
    .await
}

fn ext_log(dir: &Scratch) -> String {
    std::fs::read_to_string(dir.path("state/extensions/voice/log.txt")).unwrap_or_default()
}

/// The stand-in's log lines that start so, once it has `n` of them.
async fn heard(dir: &Scratch, start: &str, n: usize) -> Vec<String> {
    for _ in 0..300 {
        let lines: Vec<String> = ext_log(dir).lines().filter(|l| l.starts_with(start)).map(str::to_string).collect();
        if lines.len() >= n {
            return lines;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("never {n} of {start:?}:\n{}", ext_log(dir));
}

/// What the stand-in heard of the agent: each `agents.*` event's params, in the order of its seq.
fn events(dir: &Scratch) -> Vec<(String, Value)> {
    let mut said: Vec<(String, Value)> = ext_log(dir)
        .lines()
        .filter(|l| {
            l.starts_with("agents.text ")
                || l.starts_with("agents.tool ")
                || l.starts_with("agents.turn ")
                || l.starts_with("agents.left ")
        })
        .filter_map(|l| l.split_once(' ').map(|(m, p)| (m.to_string(), serde_json::from_str::<Value>(p).unwrap())))
        .filter(|(_, p)| p.get("seq").is_some())
        .collect();
    said.sort_by_key(|(_, p)| p["seq"].as_u64());
    said
}

/// An agent joins a call, through core (which makes its run): the session resumes its own, with the call's
/// instructions after its system prompt (taken afresh) and its effort; it's given no first message. What it says
/// streams to the extension in order: its words in pieces, its tool's start and end, its turn's end. A say goes into
/// its input; an interrupt ends its turn there and then, and the session goes on; a leave ends it, and the run's done.
/// Only the extension that joined it speaks to it.
#[tokio::test]
async fn an_agent_joins_a_call_speaks_in_pieces_and_leaves() {
    let dir = Scratch::new("live");
    let phone = Phone::new(7);
    let folder = dir.path("scene");
    let Setup { mut core, node, ctl, bin } = ready(&dir, &phone, vec![live_answer(77, &folder)], None).await;
    ctl.send(Ctl::Send(open_call(&dir, &phone, 1101, "pane_80", 80, json!({"agent": "scene", "leave": true}))))
        .unwrap();
    let asked = core.call(15.0, |f| f["path"].as_str().is_some_and(|p| p.starts_with("/v1/node/agents/scene/live")));
    let asked = asked.await.unwrap_or_else(|| panic!("core wasn't asked:\n{}\n{}", node.log_text(), ext_log(&dir)));
    assert_eq!(asked["method"], "POST");
    assert_eq!(asked["query"]["machine"], MACHINE, "{asked}");
    assert_eq!(asked["body"], json!({"pane": "pane_80", "channel": 17032}), "the channel its pane's open named");

    let joined = heard(&dir, "agents.join ", 1).await;
    assert_eq!(joined[0], r#"agents.join {"live": 77, "voice": "af_heart", "voice_speed": 1.1}"#);
    // the join answers once its keeper has started; the session writes its arguments a moment later
    for _ in 0..100 {
        if bin.join("args").exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let args = std::fs::read_to_string(bin.join("args")).unwrap();
    let args: Vec<&str> = args.lines().collect();
    let after = |flag: &str| args.iter().position(|a| *a == flag).map(|i| args[i + 1]);
    assert_eq!(&args[..6], ["-p", "--input-format", "stream-json", "--output-format", "stream-json", "--verbose"]);
    assert_eq!(after("--resume"), Some(SESSION), "its own session, never a fork: {args:?}");
    assert!(!args.contains(&"--fork-session") && args.contains(&"--include-partial-messages"), "{args:?}");
    assert_eq!(after("--system-prompt-snapshot"), Some("off"), "{args:?}");
    assert_eq!(after("--effort"), Some("low"));
    let system = std::fs::read_to_string(after("--append-system-prompt-file").expect("its system prompt's addition"));
    let system = system.unwrap();
    assert!(system.starts_with(PRIMER), "core's primer goes first: {system}");
    assert!(system.ends_with("Speak in short sentences."), "the call's instructions go last");

    // the hello, the count (interrupted), then the leave
    heard(&dir, "agents.left ", 1).await;
    let said = events(&dir);
    let kinds: Vec<(&str, Value)> = said
        .iter()
        .map(|(m, p)| (m.as_str(), p.get("text").or(p.get("name")).or(p.get("reason")).cloned().unwrap_or_default()))
        .collect();
    assert_eq!(
        kinds,
        [
            ("agents.text", json!("Hi ")),
            ("agents.text", json!("James.")),
            ("agents.tool", json!("Read")),
            ("agents.tool", json!("Read notes.md")),
            ("agents.tool", json!("Read")),
            ("agents.turn", json!("Hi James.")),
            ("agents.text", json!("One, ")),
            ("agents.turn", json!("")),
            ("agents.left", json!("left")),
        ],
        "in order, numbered from 0:\n{}",
        ext_log(&dir)
    );
    let seqs: Vec<u64> = said.iter().map(|(_, p)| p["seq"].as_u64().unwrap()).collect();
    assert_eq!(seqs[..3], [0, 1, 2]);
    assert!(said.iter().all(|(_, p)| p["live"] == 77));
    let states: Vec<Option<&str>> = said[2..5].iter().map(|(_, p)| p["state"].as_str()).collect();
    assert_eq!(states, [Some("start"), Some("start"), Some("end")], "as it's written, once it runs, its result");
    assert!(said[2..5].iter().all(|(_, p)| p["name"] == "Read" && p["id"] == "toolu_1"), "{said:?}");
    assert_eq!((said[5].1["interrupted"].as_bool(), said[7].1["interrupted"].as_bool()), (Some(false), Some(true)));
    // what went into its input: no first message, then the says and the interrupt
    let input = std::fs::read_to_string(bin.join("input")).unwrap();
    let lines: Vec<Value> = input.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(lines[0]["message"]["content"], "James: hello", "the first thing in is the first say");
    assert_eq!(lines[1]["message"]["content"], "James: count to a thousand");
    assert_eq!(
        (lines[2]["type"].as_str(), lines[2]["request"]["subtype"].as_str()),
        (Some("control_request"), Some("interrupt"))
    );
    // the leave ends the run: done, its last whole turn its summary, whatever its interrupted turn said
    let end = core.call(10.0, |f| f["path"] == "/v1/node/runs/77" && f["body"]["status"].is_string()).await;
    let end = end.expect("the run's end");
    assert_eq!(
        (end["body"]["status"].as_str(), end["body"]["summary"].as_str()),
        (Some("done"), Some("Hi James.")),
        "{end}"
    );
    // and a session that isn't its own is refused
    let refused = heard(&dir, "agents.say ", 3).await;
    assert_eq!(
        refused[2],
        r#"agents.say {"code": -32000, "message": "no live session 12345 here (it left, or never joined)"}"#
    );
    let log = node.log_text();
    assert!(log.contains("agents.join: @scene (resumed) joined the call in pane_80"), "{log}");
}

/// An agent asked in while this node has its run going (VOICE-39): core is asked all the same, since its refusal is
/// what has the agent join once that run ends. Should core think it's free, the live run core made is failed, and the
/// run going carries on.
#[tokio::test]
async fn a_join_during_this_nodes_own_run_asks_core_and_ends_a_live_run_core_made() {
    let dir = Scratch::new("livebusy");
    let phone = Phone::new(7);
    let folder = dir.path("scene");
    let waits = "@scene has a run going (run 76, in channel 9): it joins the call once that ends";
    let busy = (409, json!({"error": {"code": "conflict", "message": waits}}));
    let Setup { mut core, node, ctl, bin } = ready(&dir, &phone, vec![busy, live_answer(78, &folder)], None).await;
    let mut wake = live_answer(76, &folder).1;
    wake["prompt"] = json!("count to a thousand"); // the stand-in's run goes on until it's interrupted
    wake["resident"] = json!(false);
    ctl.send(Ctl::Send(json!({"t": "command", "id": 1120, "kind": "agent.wake", "params": wake}))).unwrap();
    let woken = core.call(10.0, |f| f["path"] == "/v1/node/requests/1120").await.expect("the wake's report");
    assert_eq!(woken["body"]["status"], "done", "{woken}");

    ctl.send(Ctl::Send(open_call(&dir, &phone, 1121, "pane_84", 84, json!({"agent": "scene"})))).unwrap();
    let refused = heard(&dir, "agents.join ", 1).await;
    assert!(refused[0].contains(waits), "core was asked, and its words are said: {refused:?}");

    ctl.send(Ctl::Send(open_call(&dir, &phone, 1122, "pane_85", 85, json!({"agent": "scene"})))).unwrap();
    let refused = heard(&dir, "agents.join ", 2).await;
    assert!(refused[1].contains("@scene has run 76 going"), "{refused:?}");
    let end = core.call(10.0, |f| f["path"] == "/v1/node/runs/78" && f["body"]["status"].is_string()).await;
    assert_eq!(end.expect("the live run's end")["body"]["status"], "failed");
    let input = std::fs::read_to_string(bin.join("input")).unwrap();
    assert_eq!(input.lines().count(), 1, "one session, still on its own run: {input}");
    assert!(!node.log_text().contains("run 76 done"), "{}", node.log_text());
}

/// A call that ends takes its agents with it, whoever ends it: here the app closes the pane, and the agent's
/// session leaves without the extension asking. A join core refuses fails with core's reason, and nothing starts.
/// An agent taken out partway through a turn (its turn interrupted, as every leave does) ends its run done, not
/// failed (voicelab, thread 17032 [19048]).
#[tokio::test]
async fn a_call_that_ends_takes_its_agents_and_cores_refusal_is_said() {
    let dir = Scratch::new("livecall");
    let phone = Phone::new(7);
    let folder = dir.path("scene");
    let busy = (409, json!({"error": {"code": "conflict", "message": "@scene has run 76 going in #board-eng"}}));
    let answers = vec![busy, live_answer(78, &folder), live_answer(79, &folder)];
    let Setup { mut core, node, ctl, bin } = ready(&dir, &phone, answers, None).await;

    ctl.send(Ctl::Send(open_call(&dir, &phone, 1111, "pane_81", 81, json!({"agent": "scene"})))).unwrap();
    let refused = heard(&dir, "agents.join ", 1).await;
    assert_eq!(refused[0], r#"agents.join {"code": -32000, "message": "@scene has run 76 going in #board-eng"}"#);
    assert!(!bin.join("args").exists(), "no session started");

    ctl.send(Ctl::Send(open_call(&dir, &phone, 1112, "pane_82", 82, json!({"agent": "scene"})))).unwrap();
    heard(&dir, "agents.turn ", 2).await;
    ctl.send(Ctl::Send(json!({"t": "pane_ctl", "id": "pane_82", "op": "close", "reason": "James left"}))).unwrap();
    let left = heard(&dir, "agents.left ", 1).await;
    let left: Value = serde_json::from_str(left[0].split_once(' ').unwrap().1).unwrap();
    assert_eq!((left["live"].as_i64(), left["reason"].as_str()), (Some(78), Some("left")), "{left}");
    let end = core.call(10.0, |f| f["path"] == "/v1/node/runs/78" && f["body"]["status"].is_string()).await;
    assert_eq!(end.expect("the run's end")["body"]["status"], "done");
    assert!(node.log_text().contains("run 78: its live session leaves: its call ended"), "{}", node.log_text());

    ctl.send(Ctl::Send(open_call(&dir, &phone, 1113, "pane_83", 83, json!({"agent": "scene", "leave_mid": true}))))
        .unwrap();
    let left = heard(&dir, "agents.left ", 2).await;
    let left: Value = serde_json::from_str(left[1].split_once(' ').unwrap().1).unwrap();
    assert_eq!((left["live"].as_i64(), left["reason"].as_str()), (Some(79), Some("left")), "{left}");
    let end = core.call(10.0, |f| f["path"] == "/v1/node/runs/79" && f["body"]["status"].is_string()).await;
    let end = end.expect("the run's end");
    assert_eq!(
        (end["body"]["status"].as_str(), end["body"]["summary"].as_str()),
        (Some("done"), Some("Hi James.")),
        "{end}"
    );
}

/// A tag by someone in the call (VOICE-55): core's prompt naming the call's own run goes into its session as the
/// call's words do; one naming another run is refused, and none of it reaches the session.
#[tokio::test]
async fn a_tag_naming_the_calls_run_goes_into_its_session() {
    let dir = Scratch::new("livetag");
    let phone = Phone::new(7);
    let answers = vec![live_answer(80, &dir.path("scene"))];
    let Setup { mut core, node, ctl, bin } = ready(&dir, &phone, answers, None).await;
    ctl.send(Ctl::Send(open_call(&dir, &phone, 1121, "pane_84", 84, json!({"agent": "scene"})))).unwrap();
    heard(&dir, "agents.turn ", 2).await;

    for (id, run, text, status) in [(1122, 80, "a tag in the call", "done"), (1123, 81, "held", "failed")] {
        let params = json!({"run_id": run, "handle": "scene", "text": text});
        ctl.send(Ctl::Send(json!({"t": "command", "id": id, "kind": "agent.prompt", "params": params}))).unwrap();
        let told = core.call(10.0, |f| f["path"] == format!("/v1/node/requests/{id}")).await.expect("its report");
        assert_eq!(told["body"]["status"], status, "{told}\n{}", node.log_text());
    }
    heard(&dir, "agents.turn ", 3).await;
    let input = std::fs::read_to_string(bin.join("input")).unwrap();
    assert!(input.contains("a tag in the call") && !input.contains("held"), "{input}");
}

/// The same through the real Claude Code (`POINTMAN_REAL_CLAUDE`, on haiku), resuming the agent's own session: its
/// words stream in pieces before its turn ends; an interrupt mid-turn ends that turn `interrupted`, and the session
/// goes on; the call's instructions reach the resumed session's system prompt; a leave ends the run done. Its first words' and its interrupt's times are
/// printed, for the engine's numbers.
#[tokio::test]
#[ignore = "runs the real Claude Code: POINTMAN_REAL_CLAUDE=$(command -v claude)"]
async fn a_real_claude_session_speaks_in_pieces_is_interrupted_and_leaves() {
    // only this test runs it, whatever else runs with the variable set (shipwright, 17032 [19274])
    let Some(real) = std::env::var_os("POINTMAN_REAL_CLAUDE").map(std::path::PathBuf::from) else { return };
    let dir = Scratch::new("livereal");
    let phone = Phone::new(7);
    let folder = dir.path("scene");
    let answers = vec![real_answer(90, &folder, &real)];
    let Setup { mut core, node, ctl, bin } = ready(&dir, &phone, answers, Some(&real)).await;
    ctl.send(Ctl::Send(open_call(&dir, &phone, 1201, "pane_90", 90, json!({"agent": "scene", "real": true})))).unwrap();
    for _ in 0..3600 {
        if ext_log(&dir).contains("real done") || ext_log(&dir).contains("timed out") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let log = ext_log(&dir);
    assert!(log.contains("real done"), "{log}\n{}", node.log_text());
    for line in log.lines().filter(|l| l.starts_with("timing ")) {
        println!("{line}");
    }
    let said = events(&dir);
    let turns: Vec<&Value> = said.iter().filter(|(m, _)| m == "agents.turn").map(|(_, p)| p).collect();
    assert_eq!(turns.len(), 3, "hello, the count, the secret word: {said:?}");
    let pieces_before = |turn: &Value| {
        said.iter().filter(|(m, p)| m == "agents.text" && p["seq"].as_u64() < turn["seq"].as_u64()).count()
    };
    assert!(pieces_before(turns[0]) >= 1 && !turns[0]["text"].as_str().unwrap().is_empty(), "{said:?}");
    assert_eq!(turns[0]["interrupted"], false);
    assert_eq!(turns[1]["interrupted"], true, "the count was interrupted: {:?}", turns[1]);
    assert!(pieces_before(turns[1]) > pieces_before(turns[0]) + 3, "it was streaming when interrupted");
    let secret = turns[2]["text"].as_str().unwrap().to_uppercase();
    assert!(secret.contains("KIWI"), "the call's instructions reached it: {:?}", turns[2]);
    assert_eq!(said.last().map(|(m, p)| (m.as_str(), p["reason"].clone())), Some(("agents.left", json!("left"))));
    let end = core.call(20.0, |f| f["path"] == "/v1/node/runs/90" && f["body"]["status"].is_string()).await;
    let end = end.expect("the run's end");
    assert_eq!(end["body"]["status"], "done", "{end}");
    let args = std::fs::read_to_string(bin.join("args")).unwrap();
    for flag in [
        "--resume",
        "--include-partial-messages",
        "--system-prompt-snapshot",
        "--append-system-prompt-file",
        "--effort",
    ] {
        assert!(args.lines().any(|a| a == flag), "{flag} in {args}");
    }
}
