//! An agent that isn't resident, woken by core (`agent.wake` with `resident: false`), runs as `claude -p`
//! (runs.rs; James, thread 649 [4328]: Rust-only). A stand-in `claude` script plays the session: it notes
//! its arguments, says a tool call, answers its prompt and the posts that follow, then exits when its
//! input closes.

mod mock;

use std::os::unix::fs::PermissionsExt;
use std::time::Duration;

use mock::{Ctl, Mock, Node, Opts, Scratch, TOKEN};
use serde_json::{json, Value};

const STANDIN: &str = r#"#!/bin/sh
printf '%s\n' "$@" > "$(dirname "$0")/args"
env > "$(dirname "$0")/env"
n=0
while IFS= read -r line; do
  n=$((n + 1))
  printf '%s\n' "$line" >> "$(dirname "$0")/input"
  echo '{"type":"assistant","message":{"content":[{"type":"tool_use","name":"Read","input":{"file_path":"/x/notes.md"}}]}}'
  if [ "$n" -ge 2 ]; then
    echo '{"type":"result","is_error":false,"result":"Answered both.","total_cost_usd":0.25}'
  fi
done
"#;

fn body_of(f: &Value) -> Value {
    f["body"].clone()
}

#[tokio::test]
async fn a_run_that_isnt_resident_is_claude_p_with_live_posts_and_its_end() {
    let dir = Scratch::new("runs");
    let folder = dir.path("scene");
    std::fs::create_dir_all(&folder).unwrap();
    let claude = dir.path("bin/claude");
    std::fs::create_dir_all(claude.parent().unwrap()).unwrap();
    std::fs::write(&claude, STANDIN).unwrap();
    std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).unwrap();
    let allow = dir.path("node-allow.toml");
    std::fs::write(&allow, format!("folders = [{:?}]\nclients = [\"claude\"]\n", folder.canonicalize().unwrap().to_string_lossy())).unwrap();
    let agents = dir.path("agents");
    std::fs::create_dir_all(&agents).unwrap();
    std::fs::write(agents.join("scene.token"), "scene-token\n").unwrap();
    let claude_json = dir.path("claude.json");
    std::fs::write(&claude_json, "{}").unwrap();

    let mut core = Mock::start(Opts::default()).await;
    let _node = Node::start_with_env(
        &dir,
        &core.url(),
        TOKEN,
        &[
            "--kinds",
            "agent.wake,agent.prompt,agent.stop,agent.run",
            "--allow-file",
            allow.to_str().unwrap(),
            "--claude-bin",
            claude.to_str().unwrap(),
            "--claude-json",
            claude_json.to_str().unwrap(),
            "--agents-dir",
            agents.to_str().unwrap(),
        ],
        &[("ANTHROPIC_API_KEY", std::path::Path::new("never-passed-on"))],
    );
    let (_, hello, _, ctl) = core.hello(5.0).await.expect("hello");
    assert!(hello["kinds"].as_array().unwrap().contains(&json!("agent.run")));

    let wake = json!({"run_id": 5, "handle": "scene", "thread": 9, "folder": folder.to_string_lossy(),
                      "client": "claude", "mcp": "board", "permission_mode": "auto",
                      "session": {"id": "3b64a1c2-0d4e-4f5a-8b6c-7d8e9f0a1b2c", "how": "new"},
                      "prompt": "You are @scene. Relight the loft.", "resident": false});
    ctl.send(Ctl::Send(json!({"t": "command", "id": 71, "kind": "agent.wake", "params": wake, "machine": null})))
        .unwrap();
    let report = core.call(10.0, |f| f["path"] == "/v1/node/requests/71").await.expect("the wake's report");
    assert_eq!(report["body"]["status"], "done", "{report}");
    let activity = core
        .call(10.0, |f| f["path"] == "/v1/node/runs/5" && body_of(f)["activity"].is_string())
        .await
        .expect("what it's doing");
    assert_eq!(body_of(&activity), json!({"activity": "Reading notes.md", "steps": 1}));

    // a post while it works goes into the session
    ctl.send(Ctl::Send(json!({"t": "command", "id": 72, "kind": "agent.prompt",
                              "params": {"run_id": 5, "handle": "scene", "thread": 9, "text": "Also the sky."}})))
        .unwrap();
    let report = core.call(10.0, |f| f["path"] == "/v1/node/requests/72").await.expect("the prompt's report");
    assert_eq!(report["body"]["status"], "done", "{report}");

    // its result ends its turn: done, with what it said and its cost
    let end = core.call(10.0, |f| f["path"] == "/v1/node/runs/5" && body_of(f)["status"].is_string()).await.expect("its end");
    assert_eq!(body_of(&end)["status"], "done");
    assert_eq!(body_of(&end)["summary"], "Answered both.");
    assert_eq!(body_of(&end)["cost_usd"], 0.25);

    let bin = claude.parent().unwrap();
    let args = std::fs::read_to_string(bin.join("args")).unwrap();
    let args: Vec<&str> = args.lines().collect();
    assert_eq!(&args[..6], ["-p", "--input-format", "stream-json", "--output-format", "stream-json", "--verbose"]);
    assert!(args.contains(&"--session-id") && !args.contains(&"You are @scene. Relight the loft."), "{args:?}");
    let input = std::fs::read_to_string(bin.join("input")).unwrap();
    let said: Vec<Value> = input.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(said[0]["message"]["content"], "You are @scene. Relight the loft.");
    assert_eq!(said[1]["message"]["content"], "Also the sky.");
    let env = std::fs::read_to_string(bin.join("env")).unwrap();
    assert!(env.contains("MB_RUN_ID=5") && env.contains("CLAUDE_CODE_DISABLE_CRON=1"), "{env}");
    assert!(!env.contains("ANTHROPIC_API_KEY"), "runs are on the CLI's own login");
    assert!(dir.path("runs/run-5.json").exists(), "its stream is kept");
}

#[tokio::test]
async fn a_stopped_run_is_cancelled() {
    let dir = Scratch::new("runs-stop");
    let folder = dir.path("scene");
    std::fs::create_dir_all(&folder).unwrap();
    let claude = dir.path("bin/claude");
    std::fs::create_dir_all(claude.parent().unwrap()).unwrap();
    std::fs::write(&claude, "#!/bin/sh\nwhile IFS= read -r l; do sleep 30; done\n").unwrap();
    std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).unwrap();
    let allow = dir.path("node-allow.toml");
    std::fs::write(&allow, format!("folders = [{:?}]\nclients = [\"claude\"]\n", folder.canonicalize().unwrap().to_string_lossy())).unwrap();
    let agents = dir.path("agents");
    std::fs::create_dir_all(&agents).unwrap();
    std::fs::write(agents.join("scene.token"), "scene-token\n").unwrap();
    let claude_json = dir.path("claude.json");
    std::fs::write(&claude_json, "{}").unwrap();
    let mut core = Mock::start(Opts::default()).await;
    let _node = Node::start(
        &dir,
        &core.url(),
        TOKEN,
        &[
            "--kinds",
            "agent.wake,agent.prompt,agent.stop,agent.run",
            "--allow-file",
            allow.to_str().unwrap(),
            "--claude-bin",
            claude.to_str().unwrap(),
            "--claude-json",
            claude_json.to_str().unwrap(),
            "--agents-dir",
            agents.to_str().unwrap(),
        ],
    );
    let (_, _, _, ctl) = core.hello(5.0).await.expect("hello");
    let wake = json!({"run_id": 6, "handle": "scene", "thread": 9, "folder": folder.to_string_lossy(),
                      "client": "claude", "mcp": "board", "session": {"id": "3b64a1c2-0d4e-4f5a-8b6c-7d8e9f0a1b2c",
                      "how": "new"}, "prompt": "Work slowly.", "resident": false});
    ctl.send(Ctl::Send(json!({"t": "command", "id": 81, "kind": "agent.wake", "params": wake}))).unwrap();
    core.call(10.0, |f| f["path"] == "/v1/node/requests/81").await.expect("the wake's report");
    ctl.send(Ctl::Send(json!({"t": "command", "id": 82, "kind": "agent.stop", "params": {"handle": "scene", "thread": 9}})))
        .unwrap();
    let end = core.call(15.0, |f| f["path"] == "/v1/node/runs/6" && body_of(f)["status"].is_string()).await.expect("its end");
    assert_eq!(body_of(&end)["status"], "cancelled");
    tokio::time::sleep(Duration::from_millis(50)).await;
}
