//! The actual node/keeper protocol, with a stand-in Codex CLI. No provider calls or live board writes.

// Unix only for now: these drive the node through its Unix socket, signals and sh stand-ins (MB-359).
#![cfg(unix)]
mod mock;

use mock::{Ctl, Mock, Node, Opts, Scratch, TOKEN};
use serde_json::{json, Value};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

const THREAD: &str = "11111111-2222-3333-4444-555555555555";
const SESSION: &str = "3b64a1c2-0d4e-4f5a-8b6c-7d8e9f0a1b2c";
const CLI: &str = r#"#!/usr/bin/python3
import os, sys, json, pathlib, time
base = pathlib.Path(__file__).parent
args = sys.argv[1:]
if args == ['login', 'status']:  # signed in, as a spawn asks first
    sys.exit(0)
prompt = sys.stdin.read()
with (base / 'calls').open('a') as f:
    f.write(json.dumps({'args': args, 'prompt': prompt, 'env': dict(os.environ)}) + '\n')
def emit(event):
    print(json.dumps(event), flush=True)
emit({'type': 'thread.started', 'thread_id': '11111111-2222-3333-4444-555555555555'})
emit({'type': 'turn.started'})
emit({'type': 'item.started', 'item': {'id': 'i1', 'type': 'mcp_tool_call', 'server': 'pointman', 'tool': 'get_thread'}})
if 'wait' in prompt:
    while not (base / 'release').exists():
        time.sleep(.05)
if 'fail' in prompt:
    emit({'type': 'turn.failed', 'error': {'message': 'subscription expired'}})
    sys.exit(1)
if 'out of usage' in prompt:
    emit({'type': 'turn.failed', 'error': {'message': "You've hit your usage limit. Try again in 2 hours 30 minutes."}})
    sys.exit(1)
emit({'type': 'item.completed', 'item': {'id': 'i2', 'type': 'agent_message', 'text': 'Answered: ' + prompt}})
emit({'type': 'turn.completed', 'usage': {'input_tokens': 10, 'output_tokens': 5}})
"#;

fn setup(tag: &str) -> Scratch {
    let dir = Scratch::new(tag);
    for name in ["bin", "agents", "workspace"] {
        std::fs::create_dir_all(dir.path(name)).unwrap();
    }
    std::fs::write(dir.path("bin/codex"), CLI).unwrap();
    std::fs::set_permissions(dir.path("bin/codex"), std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::write(dir.path("agents/astra.token"), "astra-board-token").unwrap();
    std::fs::write(dir.path("claude.json"), "{}").unwrap();
    std::fs::write(dir.path("allow.toml"), "").unwrap();
    dir
}

fn start(dir: &Scratch, core: &Mock) -> Node {
    Node::start_with_env(
        dir,
        &core.url(),
        TOKEN,
        &[
            "--kinds",
            "spawn,despawn,agent.wake,agent.prompt,agent.stop,agent.run",
            "--allow-file",
            dir.path("allow.toml").to_str().unwrap(),
            "--agents-dir",
            dir.path("agents").to_str().unwrap(),
            "--claude-json",
            dir.path("claude.json").to_str().unwrap(),
        ],
        &[
            ("PATH", &dir.path("bin")),
            ("HOME", &dir.path("home")),
            ("OPENAI_API_KEY", Path::new("must-not-reach-codex")),
            ("CODEX_API_KEY", Path::new("must-not-reach-codex")),
        ],
    )
}

fn wake(dir: &Scratch, run: i64, prompt: &str) -> Value {
    json!({"run_id": run, "handle": "astra", "channel": 2800, "harness": "codex",
        "folder": dir.path("workspace"), "session": {"id": SESSION, "how": "resume"},
        "prompt": prompt, "resident": true, "model": "test-model",
        "mcp_records": [{"name": "docs", "transport": "http", "url": "https://docs.example/mcp", "auth": "none"}]})
}

fn send(ctl: &tokio::sync::mpsc::UnboundedSender<Ctl>, id: i64, kind: &str, params: Value) {
    ctl.send(Ctl::Send(json!({"t": "command", "id": id, "kind": kind, "params": params}))).unwrap();
}

async fn report(core: &mut Mock, id: i64) -> Value {
    core.call(10.0, |f| f["path"] == format!("/v1/node/requests/{id}")).await.expect("command report")["body"].clone()
}

async fn end(core: &mut Mock, run: i64) -> Value {
    core.call(15.0, |f| f["path"] == format!("/v1/node/runs/{run}") && f["body"]["status"].is_string())
        .await
        .expect("run ending")["body"]
        .clone()
}

#[tokio::test]
async fn codex_spawn_runs_and_resumes_queued_posts_across_a_node_restart() {
    let dir = setup("codex-restart");
    let mut core = Mock::start(Opts::default()).await;
    let mut node = start(&dir, &core);
    let (_, _, _, ctl) = core.hello(5.0).await.unwrap();
    send(&ctl, 20, "spawn", json!({"handle": "astra", "harness": "codex", "dir": dir.path("workspace")}));
    // ready closes the spawn in core (there is no second request completion).
    core.call(10.0, |f| f["path"] == "/v1/node/agent/spawns/20/ready").await.expect("Codex ready");
    send(&ctl, 21, "agent.wake", wake(&dir, 500, "wait for another post"));
    assert_eq!(report(&mut core, 21).await["status"], "done");
    let step =
        core.call(10.0, |f| f["path"] == "/v1/node/runs/500" && f["body"]["activity"].is_string()).await.unwrap();
    assert_eq!(step["body"]["activity"], "Reading the thread");
    send(&ctl, 22, "agent.prompt", json!({"run_id": 500, "handle": "astra", "text": "second post"}));
    assert_eq!(report(&mut core, 22).await["status"], "done");

    // The keeper remains alive. The new node adopts it, and accepted posts are still queued.
    node.child.kill().unwrap();
    node.child.wait().unwrap();
    node = start(&dir, &core);
    let (_, _, _, ctl) = core.hello(10.0).await.unwrap();
    send(&ctl, 23, "agent.prompt", json!({"run_id": 500, "handle": "astra", "text": "third post"}));
    assert_eq!(report(&mut core, 23).await["status"], "done");
    std::fs::write(dir.path("bin/release"), "").unwrap();
    let ended = end(&mut core, 500).await;
    assert_eq!(ended["status"], "done", "{ended}");
    assert_eq!(ended["summary"], "Answered: second post\n\nthird post");

    let calls: Vec<Value> = std::fs::read_to_string(dir.path("bin/calls"))
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0]["args"][0], "exec");
    assert_eq!(calls[1]["args"][1], "resume");
    assert!(calls[1]["args"].as_array().unwrap().contains(&json!(THREAD)));
    for c in &calls {
        assert!(c["env"]["OPENAI_API_KEY"].is_null() && c["env"]["CODEX_API_KEY"].is_null());
        assert!(!c["args"].to_string().contains("astra-board-token"));
        let home = c["env"]["CODEX_HOME"].as_str().unwrap();
        let config: toml::Value =
            toml::from_str(&std::fs::read_to_string(Path::new(home).join("config.toml")).unwrap()).unwrap();
        assert_eq!(config["approval_policy"].as_str(), Some("never"));
        assert_eq!(config["sandbox_mode"].as_str(), Some("workspace-write"));
        assert_eq!(config["mcp_servers"]["pointman"]["env"]["MB_SESSION"].as_str(), Some(SESSION));
        // the workspace's servers, as Codex's config says them (thread 10562)
        let docs = &config["mcp_servers"]["docs"];
        assert_eq!((docs["url"].as_str(), docs.get("type")), (Some("https://docs.example/mcp"), None));
    }

    // A later wake resumes the same Codex conversation using core's stable identity.
    send(&ctl, 24, "agent.wake", wake(&dir, 501, "fourth post"));
    assert_eq!(report(&mut core, 24).await["status"], "done");
    assert_eq!(end(&mut core, 501).await["status"], "done");
    let calls: Vec<Value> = std::fs::read_to_string(dir.path("bin/calls"))
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(calls[2]["args"][1], "resume");
    assert!(calls[2]["args"].as_array().unwrap().contains(&json!(THREAD)));
    node.child.kill().unwrap();
    node.child.wait().unwrap();
}

#[tokio::test]
async fn codex_provider_failure_and_stop_are_reported() {
    let dir = setup("codex-errors");
    let mut core = Mock::start(Opts::default()).await;
    let mut node = start(&dir, &core);
    let (_, _, _, ctl) = core.hello(5.0).await.unwrap();
    send(&ctl, 30, "agent.wake", wake(&dir, 600, "fail this turn"));
    assert_eq!(report(&mut core, 30).await["status"], "done");
    let ended = end(&mut core, 600).await;
    assert_eq!(ended["status"], "failed");
    assert_eq!(ended["error"], "subscription expired");
    assert!(ended["limit"].is_null(), "{ended}");
    // its account out of usage: when it resets, for core to say in the thread (limits.rs)
    let before = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64;
    send(&ctl, 33, "agent.wake", wake(&dir, 602, "out of usage"));
    assert_eq!(report(&mut core, 33).await["status"], "done");
    let ended = end(&mut core, 602).await;
    let said = "You've hit your usage limit. Try again in 2 hours 30 minutes.";
    assert_eq!(
        (&ended["status"], &ended["limit"]["harness"], &ended["limit"]["message"]),
        (&json!("failed"), &json!("codex"), &json!(said))
    );
    let resets = ended["limit"]["resets_at"].as_i64().unwrap() - 9000;
    assert!(resets >= before && resets <= before + 60, "{ended}");
    send(&ctl, 31, "agent.wake", wake(&dir, 601, "wait until stopped"));
    assert_eq!(report(&mut core, 31).await["status"], "done");
    core.call(10.0, |f| f["path"] == "/v1/node/runs/601" && f["body"]["activity"].is_string()).await.unwrap();
    send(&ctl, 32, "agent.stop", json!({"handle": "astra"}));
    assert_eq!(report(&mut core, 32).await["status"], "done");
    assert_eq!(end(&mut core, 601).await["status"], "cancelled");
    node.child.kill().unwrap();
    node.child.wait().unwrap();
}

// Uses the installed Codex and its subscription login, with a mock board and a temporary workspace.
#[tokio::test]
#[ignore = "requires a Codex subscription login; set POINTMAN_CODEX_LIVE_BIN and CODEX_HOME"]
async fn real_codex_uses_the_relay_and_resumes_its_conversation() {
    let Some(bin) = std::env::var_os("POINTMAN_CODEX_LIVE_BIN") else { return };
    let auth_home = std::env::var_os("CODEX_HOME").expect("the real Codex auth home");
    let dir = setup("codex-live");
    std::fs::remove_file(dir.path("bin/codex")).unwrap();
    std::os::unix::fs::symlink(bin, dir.path("bin/codex")).unwrap();
    let mut core = Mock::start(Opts::default()).await;
    let _node = Node::start_with_env(
        &dir,
        &core.url(),
        TOKEN,
        &[
            "--kinds",
            "agent.wake,agent.prompt,agent.stop,agent.run",
            "--allow-file",
            dir.path("allow.toml").to_str().unwrap(),
            "--agents-dir",
            dir.path("agents").to_str().unwrap(),
            "--claude-json",
            dir.path("claude.json").to_str().unwrap(),
        ],
        &[("PATH", &dir.path("bin")), ("CODEX_HOME", Path::new(&auth_home))],
    );
    let (_, _, _, ctl) = core.hello(5.0).await.unwrap();
    let mut first = wake(&dir, 700, "Remember the exact phrase azure-kiwi-482. Call the pointman echo MCP tool with text azure-kiwi-482, then respond with only that phrase. Do not run shell commands or modify any files.");
    first["model"] = Value::Null;
    send(&ctl, 40, "agent.wake", first);
    assert_eq!(report(&mut core, 40).await["status"], "done");
    let call = core
        .call(90.0, |f| f["path"] == "/mcp" && f["body"]["method"] == "tools/call")
        .await
        .expect("a real Codex tool call through the node");
    assert_eq!(call["body"]["params"]["name"], "echo");
    assert_eq!(call["headers"]["x-mb-session"], SESSION);
    let ended = core
        .call(90.0, |f| f["path"] == "/v1/node/runs/700" && f["body"]["status"].is_string())
        .await
        .expect("real Codex ending")["body"]
        .clone();
    assert_eq!(ended["status"], "done", "{ended}");
    assert!(ended["summary"].as_str().unwrap().contains("azure-kiwi-482"));
    let mut second = wake(&dir, 701, "What exact phrase did I ask you to remember? Respond with only that phrase. Do not use tools or modify any files.");
    second["model"] = Value::Null;
    send(&ctl, 41, "agent.wake", second);
    assert_eq!(report(&mut core, 41).await["status"], "done");
    let ended = core
        .call(90.0, |f| f["path"] == "/v1/node/runs/701" && f["body"]["status"].is_string())
        .await
        .expect("real resumed Codex ending")["body"]
        .clone();
    assert_eq!(ended["status"], "done", "{ended}");
    assert!(ended["summary"].as_str().unwrap().contains("azure-kiwi-482"));
}
