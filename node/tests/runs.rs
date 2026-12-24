//! An agent that isn't resident, woken by core (`agent.wake` with `resident: false`), runs as `claude -p`
//! (runs.rs; James, thread 649 [4328]: Rust-only). A stand-in `claude` script plays the session: it notes
//! its arguments, says a tool call, answers its prompt and the posts that follow, then exits when its
//! input closes.

// Unix only for now: these drive the node through its Unix socket, signals and sh stand-ins (MB-359).
#![cfg(unix)]

mod mock;

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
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

/// Now as an ISO 8601 time, as Claude Code's transcripts stamp their lines.
fn chrono_now() -> String {
    let out = std::process::Command::new("date").args(["-u", "+%Y-%m-%dT%H:%M:%S.000Z"]).output().unwrap();
    String::from_utf8(out.stdout).unwrap().trim().to_string()
}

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
    std::fs::write(&allow, "").unwrap();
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

    let wake = json!({"run_id": 5, "handle": "scene", "channel": 9, "folder": folder.to_string_lossy(),
                      "harness": "claude", "mcp": "board", "permission_mode": "auto",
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
                              "params": {"run_id": 5, "handle": "scene", "channel": 9, "text": "Also the sky."}})))
        .unwrap();
    let report = core.call(10.0, |f| f["path"] == "/v1/node/requests/72").await.expect("the prompt's report");
    assert_eq!(report["body"]["status"], "done", "{report}");

    // its result ends its turn: done, with what it said and its cost
    let end =
        core.call(10.0, |f| f["path"] == "/v1/node/runs/5" && body_of(f)["status"].is_string()).await.expect("its end");
    assert_eq!(body_of(&end)["status"], "done");
    assert_eq!(body_of(&end)["summary"], "Answered both.");
    assert_eq!(body_of(&end)["cost_usd"], 0.25);

    let bin = claude.parent().unwrap();
    let args = std::fs::read_to_string(bin.join("args")).unwrap();
    let args: Vec<&str> = args.lines().collect();
    assert_eq!(&args[..6], ["-p", "--input-format", "stream-json", "--output-format", "stream-json", "--verbose"]);
    assert!(args.contains(&"--session-id") && !args.contains(&"You are @scene. Relight the loft."), "{args:?}");
    assert!(args.contains(&"--include-partial-messages"), "no node.toml: its posts show as it writes them: {args:?}");
    // a node.toml that says nothing of it is on too; false turns it off, and so does one that can't be read
    let toml = dir.path("xdg/pointman/node.toml");
    let cases = [("disk_warn_gb = 30\n", true), ("live_posts = false\n", false), ("live_posts = true\n", true), ("live_posts = \n", false)];
    for (i, (text, on)) in cases.into_iter().enumerate() {
        std::fs::write(&toml, text).unwrap();
        std::fs::remove_file(bin.join("args")).unwrap();
        let (run, id) = (50 + i as i64, 80 + i as i64);
        let mut wake = wake.clone();
        wake["run_id"] = json!(run);
        ctl.send(Ctl::Send(json!({"t": "command", "id": id, "kind": "agent.wake", "params": wake, "machine": null}))).unwrap();
        let report = core.call(10.0, |f| f["path"] == format!("/v1/node/requests/{id}")).await.expect("the wake's report");
        assert_eq!(report["body"]["status"], "done", "{report}");
        let path = format!("/v1/node/runs/{run}");
        core.call(10.0, |f| f["path"] == path && body_of(f)["activity"].is_string()).await.expect("it works");
        let args = std::fs::read_to_string(bin.join("args")).unwrap();
        assert_eq!(args.lines().any(|a| a == "--include-partial-messages"), on, "{text:?}: {args}");
        ctl.send(Ctl::Send(json!({"t": "command", "id": id + 10, "kind": "agent.prompt",
                                  "params": {"run_id": run, "handle": "scene", "channel": 9, "text": "That's all."}})))
            .unwrap();
        core.call(10.0, |f| f["path"] == path && body_of(f)["status"].is_string()).await.expect("its end");
    }
    let input = std::fs::read_to_string(bin.join("input")).unwrap();
    let said: Vec<Value> = input.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(said[0]["message"]["content"], "You are @scene. Relight the loft.");
    assert_eq!(said[1]["message"]["content"], "Also the sky.");
    let env = std::fs::read_to_string(bin.join("env")).unwrap();
    assert!(env.contains("MB_RUN_ID=5") && env.contains("CLAUDE_CODE_DISABLE_CRON=1"), "{env}");
    assert!(!env.contains("ANTHROPIC_API_KEY"), "runs are on the CLI's own login");
    assert!(dir.path("runs/run-5.json").exists(), "its stream is kept");
    // what extensions' agents.sessions says of it (thread 6914): its harness, the thread it was woken
    // for and its folder, kept for the node started next
    let kept: Value = serde_json::from_slice(&std::fs::read(dir.path("wakes.json")).unwrap()).unwrap();
    assert_eq!(kept["session_ids"]["scene"], "3b64a1c2-0d4e-4f5a-8b6c-7d8e9f0a1b2c");
    // and the folder it ran in, where its review opens (EXT-23), as the node made it real
    let real = folder.canonicalize().unwrap();
    assert_eq!(kept["latest"]["scene"], json!({"harness": "claude", "channel": 9, "folder": real}), "{kept}");
}

/// James, thread 6914 [9835]: an extension installed into a node applies to every agent on it. A run gets
/// each behaviour installed here and not turned off, whatever its agent asked for, and the `[permissions] rules`
/// of each such extension that the node passes on; no allowlist names them (thread 649 [12181]).
#[tokio::test]
async fn every_run_gets_the_behaviours_and_rules_of_the_nodes_extensions() {
    let dir = Scratch::new("runs-node-wide");
    let folder = dir.path("scene");
    std::fs::create_dir_all(&folder).unwrap();
    let claude = dir.path("bin/claude");
    std::fs::create_dir_all(claude.parent().unwrap()).unwrap();
    std::fs::write(
        &claude,
        "#!/bin/sh\nprintf '%s\\n' \"$@\" > \"$(dirname \"$0\")/args\"\nwhile IFS= read -r line; do\n  \
         printf '%s\\n' \"$line\" >> \"$(dirname \"$0\")/input\"\n  \
         echo '{\"type\":\"result\",\"is_error\":false,\"result\":\"Done.\",\"total_cost_usd\":0.01}'\ndone\n",
    )
    .unwrap();
    std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).unwrap();
    let ext = dir.path("ext");
    for (id, tables, skill) in [
        (
            "careful",
            "[behavior]\n\n[permissions]\nrules = [\"Bash(sheep:*)\", \"Bash(*)\"]\n",
            "---\nname: c\n---\nCheck twice.",
        ),
        ("sheep", "[permissions]\nrules = [\"Bash(sheep doc:*)\", \"Bash(sheep:*)\"]\n", ""),
        ("removed", "[behavior]\n\n[permissions]\nrules = [\"Bash(rg:*)\"]\n", "Turned off by pointman remove."),
    ] {
        let root = ext.join(id).join("0.1.0");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(
            root.join("extension.toml"),
            format!("[extension]\nid = \"{id}\"\nname = \"{id}\"\nversion = \"0.1.0\"\n\n{tables}"),
        )
        .unwrap();
        std::fs::write(root.join("SKILL.md"), skill).unwrap();
    }
    let config = dir.path("agent.toml");
    std::fs::write(&config, format!("extensions_dir = \"{}\"\n", ext.display())).unwrap();
    let allow = dir.path("node-allow.toml"); // none: nothing in it names them
    let state = dir.path("agent-state");
    std::fs::create_dir_all(state.join("extensions")).unwrap();
    std::fs::write(state.join("extensions/enabled.json"), r#"{"on": [], "off": ["removed"]}"#).unwrap();
    let agents = dir.path("agents");
    std::fs::create_dir_all(&agents).unwrap();
    std::fs::write(agents.join("scene.token"), "scene-token\n").unwrap();
    let claude_json = dir.path("claude.json");
    std::fs::write(&claude_json, "{}").unwrap();

    let mut core = Mock::start(Opts::default()).await;
    let node = Node::start_with_env(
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
            "--config",
            config.to_str().unwrap(),
        ],
        &[("POINTMAN_AGENT_STATE", &state)],
    );
    let (_, _, _, ctl) = core.hello(5.0).await.expect("hello");
    // its agent asks for a behaviour this node hasn't got, and none of those it has
    let wake = json!({"run_id": 6, "handle": "scene", "channel": 9, "folder": folder.to_string_lossy(),
                      "harness": "claude", "mcp": "board", "permission_mode": "auto", "behaviors": ["gone"],
                      "session": {"id": "4c75b2d3-1e5f-4a6b-9c7d-8e9f0a1b2c3d", "how": "new"},
                      "prompt": "You are @scene. Relight the loft.", "resident": false});
    ctl.send(Ctl::Send(json!({"t": "command", "id": 73, "kind": "agent.wake", "params": wake, "machine": null})))
        .unwrap();
    let end = core
        .call(10.0, |f| f["path"] == "/v1/node/runs/6" && body_of(f)["status"].is_string())
        .await
        .unwrap_or_else(|| panic!("no end:\n{}", node.log_text()));
    assert_eq!(body_of(&end)["status"], "done", "{end}");

    let bin = claude.parent().unwrap();
    let input = std::fs::read_to_string(bin.join("input")).unwrap();
    let said: Value = serde_json::from_str(input.lines().next().unwrap()).unwrap();
    assert_eq!(said["message"]["content"], "You are @scene. Relight the loft.\n\nCheck twice.\n");
    let args = std::fs::read_to_string(bin.join("args")).unwrap();
    let tools: Vec<&str> =
        args.lines().find_map(|a| a.strip_prefix("--allowedTools=")).expect("its tools").split(',').collect();
    assert!(tools.contains(&"Bash(sheep:*)") && tools.contains(&"Bash(sheep doc:*)"), "{tools:?}");
    assert_eq!(tools.iter().filter(|t| **t == "Bash(sheep:*)").count(), 1, "each rule once");
    assert!(!tools.contains(&"Bash(*)"), "every command: refused");
    assert!(!tools.contains(&"Bash(rg:*)"), "installed but turned off here");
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
    std::fs::write(&allow, "").unwrap();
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
    let wake = json!({"run_id": 6, "handle": "scene", "channel": 9, "folder": folder.to_string_lossy(),
                      "harness": "claude", "mcp": "board", "session": {"id": "3b64a1c2-0d4e-4f5a-8b6c-7d8e9f0a1b2c",
                      "how": "new"}, "prompt": "Work slowly.", "resident": false});
    ctl.send(Ctl::Send(json!({"t": "command", "id": 81, "kind": "agent.wake", "params": wake}))).unwrap();
    core.call(10.0, |f| f["path"] == "/v1/node/requests/81").await.expect("the wake's report");
    ctl.send(Ctl::Send(
        json!({"t": "command", "id": 82, "kind": "agent.stop", "params": {"handle": "scene", "channel": 9}}),
    ))
    .unwrap();
    let end =
        core.call(15.0, |f| f["path"] == "/v1/node/runs/6" && body_of(f)["status"].is_string()).await.expect("its end");
    assert_eq!(body_of(&end)["status"], "cancelled");
    tokio::time::sleep(Duration::from_millis(50)).await;
}

#[tokio::test]
async fn with_reports_the_node_sends_its_heartbeat_sessions_and_metrics() {
    let dir = Scratch::new("reports");
    let home = dir.path("home");
    std::fs::create_dir_all(home.join(".claude/sessions")).unwrap();
    let me = std::process::id();
    std::fs::write(
        home.join(".claude/sessions/1.json"),
        json!({"pid": me, "sessionId": "s-1", "name": "scene", "cwd": "/Users/x/Documents/scene", "status": "idle"})
            .to_string(),
    )
    .unwrap();
    std::fs::write(
        home.join(".claude.json"),
        json!({"mcpServers": {"pointman": {"env": {"MB_TOKEN": "t"}}}}).to_string(),
    )
    .unwrap();
    let projects = home.join(".claude/projects/-Users-x-Documents-scene");
    std::fs::create_dir_all(&projects).unwrap();
    let stamp = chrono_now();
    std::fs::write(
        projects.join("s-1.jsonl"),
        format!(
            "{}\n",
            json!({"type": "assistant", "timestamp": stamp, "cwd": "/Users/x/Documents/scene",
                   "message": {"id": "m1", "model": "claude-x", "usage": {"input_tokens": 3, "output_tokens": 7}}})
        ),
    )
    .unwrap();
    let mut core = Mock::start(Opts::default()).await;
    let _node = Node::start_with_env(&dir, &core.url(), TOKEN, &["--reports"], &[("HOME", home.as_path())]);
    core.hello(5.0).await.expect("hello");
    // seen, not call: they come in any order, and call consumes what it passes over
    let beat = core.seen(0, 10.0, |f| f["path"] == "/v1/node/agent/heartbeat").await.expect("a heartbeat");
    assert_eq!(beat["body"]["info"]["node"], "rust");
    assert_eq!(beat["body"]["info"]["wake"]["running"], json!([]));
    let sessions = core.seen(0, 10.0, |f| f["path"] == "/v1/node/agent/sessions").await.expect("the sessions");
    assert_eq!(sessions["body"]["sessions"][0]["session_id"], "s-1");
    assert!(sessions["body"]["sessions"][0]["token_hash"].as_str().is_some_and(|h| h.len() == 64));
    let metrics = core.seen(0, 15.0, |f| f["path"] == "/v1/node/agent/metrics").await.expect("metrics");
    assert!(metrics["body"]["samples"][0]["t"].as_f64().is_some());
    // MB-350: token use from the transcripts, and core's "which session made this call?"
    let usage = core.seen(0, 10.0, |f| f["path"] == "/v1/node/agent/usage").await.expect("usage");
    let row = &usage["body"]["rows"][0];
    assert_eq!(
        (row["session_id"].clone(), row["model"].clone(), row["output"].clone()),
        (json!("s-1"), json!("claude-x"), json!(7))
    );
    let asked = core.seen(0, 10.0, |f| f["path"] == "/v1/node/agent/lookups").await.expect("a lookups poll");
    assert_eq!(asked["method"], "GET");
}

/// MB-350: with `--reports` the node says all the Python node's heartbeat did, and reports node health
/// itself: on a `health.check` job, and its fixes as `health.fix` jobs.
#[tokio::test]
async fn with_reports_the_node_reports_its_health_and_takes_its_jobs() {
    let dir = Scratch::new("health");
    let home = dir.path("home");
    let tools = dir.path("tools"); // no claude, codex or gemini: nothing real runs
    std::fs::create_dir_all(dir.path("xdg/pointman")).unwrap();
    std::fs::create_dir_all(&home).unwrap(); // where free disk is measured from
    std::fs::create_dir_all(&tools).unwrap();
    std::fs::write(dir.path("xdg/pointman/node-allow.toml"), "extensions = [\"blender\", \"resolve\"]\n").unwrap();
    std::fs::write(dir.path("xdg/pointman/wake.toml"), "[[agents]]\nhandle = \"scene\"\ndir = \"~/Documents/scene\"\n")
        .unwrap();
    let mut core = Mock::start(Opts::default()).await;
    let tools_arg = tools.to_string_lossy().into_owned();
    let _node = Node::start_with_env(
        &dir,
        &core.url(),
        TOKEN,
        &["--reports", "--health-tools", &tools_arg, "--machine", "studio"],
        &[("HOME", home.as_path())],
    );
    let (_, hello, _, ctl) = core.hello(5.0).await.expect("hello");
    let kinds = hello["kinds"].as_array().unwrap();
    assert!(kinds.contains(&json!("health.check")) && kinds.contains(&json!("health.fix")), "{hello}");

    // the heartbeat: as the Python node's, Resolve aside
    let beat = core.seen(0, 10.0, |f| f["path"] == "/v1/node/agent/heartbeat").await.expect("a heartbeat");
    let info = &beat["body"]["info"];
    let platform = info["platform"].as_str().unwrap();
    assert!(platform.starts_with("macOS-") || platform.starts_with("Linux-"), "{platform}");
    assert!(info["disk_free_gb"].as_f64().is_some_and(|g| g > 0.0), "{info}");
    assert_eq!(info["detected"], json!(["blender", "unlisted"]), "there on this machine: no allowlist names them");
    assert_eq!(info["wake"]["agents"], json!(["scene"]));

    // "check now": the parts, reported to core and on the job
    ctl.send(Ctl::Send(json!({"t": "command", "id": 91, "kind": "health.check", "params": {}}))).unwrap();
    let done = core.call(30.0, |f| f["path"] == "/v1/node/requests/91").await.expect("the check's report");
    let body = body_of(&done);
    assert_eq!(body["status"], "done", "{body}");
    let parts = body["result"]["parts"].as_array().unwrap();
    let node = parts.iter().find(|p| p["id"] == "node").expect("the node part");
    assert_eq!((node["kind"].clone(), node["needs"].clone()), (json!("node"), json!(["update"])), "{node}");
    assert_eq!(node["latest"], "b".repeat(40), "core's build for this platform, which isn't this one");
    assert!(parts.iter().any(|p| p["id"] == "node/sessions"));
    assert!(!parts.iter().any(|p| p["id"].as_str().unwrap().starts_with("harness/")), "no harness in --health-tools");
    let sent = core.seen(0, 10.0, |f| f["path"] == "/v1/node/health").await.expect("the report to core");
    assert_eq!(sent["body"]["machine"], "studio");
    assert!(sent["body"]["parts"].as_array().unwrap().iter().any(|p| p["id"] == "node"));

    // fixes: anyone's to ask (James, thread 649 [12181]), only for parts it has; this one isn't run by launchd or
    // systemd, so it never updates itself
    ctl.send(Ctl::Send(
        json!({"t": "command", "id": 92, "kind": "health.fix", "params": {"part": "node", "action": "update"}}),
    ))
    .unwrap();
    let fix = core.call(10.0, |f| f["path"] == "/v1/node/requests/92").await.expect("the fix's report");
    assert_eq!(body_of(&fix)["status"], "failed");
    assert!(body_of(&fix)["message"].as_str().unwrap().contains("isn't run by launchd or systemd"), "{fix}");
    ctl.send(Ctl::Send(
        json!({"t": "command", "id": 93, "kind": "health.fix", "params": {"part": "harness/claude", "action": "auth"}}),
    ))
    .unwrap();
    let fix = core.call(10.0, |f| f["path"] == "/v1/node/requests/93").await.expect("the fix's report");
    assert_eq!(body_of(&fix)["status"], "failed");
    assert!(body_of(&fix)["message"].as_str().unwrap().contains("claude isn't installed on studio"), "{fix}");
}

#[tokio::test]
async fn without_reports_it_sends_none() {
    let dir = Scratch::new("no-reports");
    let mut core = Mock::start(Opts::default()).await;
    let _node = Node::start(&dir, &core.url(), TOKEN, &[]);
    core.hello(5.0).await.expect("hello");
    assert!(
        core.seen(0, 3.0, |f| f["path"] == "/v1/node/agent/heartbeat").await.is_none(),
        "the Python node's job until the switch"
    );
}

#[tokio::test]
async fn a_run_carries_on_while_the_node_restarts_and_the_next_node_picks_it_up() {
    let dir = Scratch::new("runs-restart");
    let folder = dir.path("scene");
    std::fs::create_dir_all(&folder).unwrap();
    let claude = dir.path("bin/claude");
    std::fs::create_dir_all(claude.parent().unwrap()).unwrap();
    std::fs::write(&claude, STANDIN).unwrap();
    std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).unwrap();
    let allow = dir.path("node-allow.toml");
    std::fs::write(&allow, "").unwrap();
    let agents = dir.path("agents");
    std::fs::create_dir_all(&agents).unwrap();
    std::fs::write(agents.join("scene.token"), "scene-token\n").unwrap();
    let claude_json = dir.path("claude.json");
    std::fs::write(&claude_json, "{}").unwrap();
    let args = [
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
    ];

    let mut core = Mock::start(Opts::default()).await;
    let first = Node::start(&dir, &core.url(), TOKEN, &args);
    let (_, _, _, ctl) = core.hello(5.0).await.expect("hello");
    let wake = json!({"run_id": 6, "handle": "scene", "channel": 9, "folder": folder.to_string_lossy(),
                      "harness": "claude", "mcp": "board", "permission_mode": "auto",
                      "session": {"id": "4c75b2d3-1e5f-4a6b-9c7d-8e9f0a1b2c3d", "how": "new"},
                      "prompt": "You are @scene. Relight the loft.", "resident": false});
    ctl.send(Ctl::Send(json!({"t": "command", "id": 81, "kind": "agent.wake", "params": wake, "machine": null})))
        .unwrap();
    core.call(10.0, |f| f["path"] == "/v1/node/runs/6" && body_of(f)["activity"].is_string())
        .await
        .expect("it's working on its prompt");

    // the node goes (an update, a crash): the run's keeper and session don't
    drop(first);
    tokio::time::sleep(Duration::from_millis(300)).await;
    let _second = Node::start(&dir, &core.url(), TOKEN, &args);
    let (_, _, _, ctl) = core.hello(5.0).await.expect("the next node's hello");

    // the next node has the run: a post goes into the same session, and its end is reported
    ctl.send(Ctl::Send(json!({"t": "command", "id": 82, "kind": "agent.prompt",
                              "params": {"run_id": 6, "handle": "scene", "channel": 9, "text": "Also the sky."}})))
        .unwrap();
    let report = core.call(10.0, |f| f["path"] == "/v1/node/requests/82").await.expect("the prompt's report");
    assert_eq!(report["body"]["status"], "done", "{report}");
    let end =
        core.call(10.0, |f| f["path"] == "/v1/node/runs/6" && body_of(f)["status"].is_string()).await.expect("its end");
    assert_eq!(body_of(&end)["status"], "done", "{end}");
    assert_eq!(body_of(&end)["summary"], "Answered both."); // one session heard both: it never restarted

    let input = std::fs::read_to_string(claude.parent().unwrap().join("input")).unwrap();
    assert_eq!(input.lines().count(), 2, "{input}");
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!dir.path("runs/run-6.meta.json").exists(), "a reported run leaves only its log");
    assert!(dir.path("runs/run-6.json").exists());
}

#[tokio::test]
async fn a_run_that_ends_while_the_node_is_down_is_reported_by_the_next_node() {
    let dir = Scratch::new("runs-down");
    let folder = dir.path("scene");
    std::fs::create_dir_all(&folder).unwrap();
    let claude = dir.path("bin/claude");
    std::fs::create_dir_all(claude.parent().unwrap()).unwrap();
    std::fs::write(
        &claude,
        "#!/bin/sh\nread -r line\nsleep 1\necho '{\"type\":\"result\",\"is_error\":false,\"result\":\"Lit.\",\"total_cost_usd\":0.1}'\n",
    )
    .unwrap();
    std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).unwrap();
    let allow = dir.path("node-allow.toml");
    std::fs::write(&allow, "").unwrap();
    let agents = dir.path("agents");
    std::fs::create_dir_all(&agents).unwrap();
    std::fs::write(agents.join("scene.token"), "scene-token\n").unwrap();
    let claude_json = dir.path("claude.json");
    std::fs::write(&claude_json, "{}").unwrap();
    let args = [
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
    ];

    let mut core = Mock::start(Opts::default()).await;
    let first = Node::start(&dir, &core.url(), TOKEN, &args);
    let (_, _, _, ctl) = core.hello(5.0).await.expect("hello");
    let wake = json!({"run_id": 7, "handle": "scene", "channel": 9, "folder": folder.to_string_lossy(),
                      "harness": "claude", "mcp": "board", "permission_mode": "auto",
                      "session": {"id": "5d86c3e4-2f6a-4b7c-8d9e-9f0a1b2c3d4e", "how": "new"},
                      "prompt": "You are @scene. Light it.", "resident": false});
    ctl.send(Ctl::Send(json!({"t": "command", "id": 91, "kind": "agent.wake", "params": wake, "machine": null})))
        .unwrap();
    let report = core.call(10.0, |f| f["path"] == "/v1/node/requests/91").await.expect("the wake's report");
    assert_eq!(report["body"]["status"], "done", "{report}");
    drop(first); // before the session's answer
    tokio::time::sleep(Duration::from_millis(2000)).await; // it answers and ends meanwhile

    let _second = Node::start(&dir, &core.url(), TOKEN, &args);
    core.hello(5.0).await.expect("the next node's hello");
    let end =
        core.call(10.0, |f| f["path"] == "/v1/node/runs/7" && body_of(f)["status"].is_string()).await.expect("its end");
    assert_eq!(body_of(&end)["status"], "done", "{end}");
    assert_eq!(body_of(&end)["summary"], "Lit.");
}

/// The next node picks up a run that worked through many steps and ended while it was down: it tells core its
/// last step once, not each one again (mac-m4's restart on 16 Oct sent 643 reports in 2 s), and core's 429s
/// don't lose its end (run 3315's was lost to one: thread 7940 [11767]).
#[tokio::test]
async fn a_run_picked_up_after_a_restart_reports_its_last_step_once_and_its_end_past_a_429() {
    let dir = Scratch::new("runs-replay");
    let folder = dir.path("scene");
    std::fs::create_dir_all(&folder).unwrap();
    let claude = dir.path("bin/claude");
    std::fs::create_dir_all(claude.parent().unwrap()).unwrap();
    let step = r#"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"Read","input":{"file_path":"notes-N.md"}}]}}"#;
    let steps: String = (1..=40).map(|n| format!("echo '{}'\n", step.replace('N', &n.to_string()))).collect();
    std::fs::write(
        &claude,
        format!("#!/bin/sh\nread -r line\nsleep 1\n{steps}echo '{{\"type\":\"result\",\"is_error\":false,\"result\":\"Lit.\",\"total_cost_usd\":0.1}}'\n"),
    )
    .unwrap();
    std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).unwrap();
    let allow = dir.path("node-allow.toml");
    std::fs::write(&allow, "").unwrap();
    let agents = dir.path("agents");
    std::fs::create_dir_all(&agents).unwrap();
    std::fs::write(agents.join("scene.token"), "scene-token\n").unwrap();
    let claude_json = dir.path("claude.json");
    std::fs::write(&claude_json, "{}").unwrap();
    let args = [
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
    ];

    let opts = Opts::default();
    let limit = opts.limit_run_patches.clone();
    let mut core = Mock::start(opts).await;
    let first = Node::start(&dir, &core.url(), TOKEN, &args);
    let (_, _, _, ctl) = core.hello(5.0).await.expect("hello");
    let wake = json!({"run_id": 7, "handle": "scene", "channel": 9, "folder": folder.to_string_lossy(),
                      "harness": "claude", "mcp": "board", "permission_mode": "auto",
                      "session": {"id": "5d86c3e4-2f6a-4b7c-8d9e-9f0a1b2c3d4e", "how": "new"},
                      "prompt": "You are @scene. Light it.", "resident": false});
    ctl.send(Ctl::Send(json!({"t": "command", "id": 91, "kind": "agent.wake", "params": wake, "machine": null})))
        .unwrap();
    let report = core.call(10.0, |f| f["path"] == "/v1/node/requests/91").await.expect("the wake's report");
    assert_eq!(report["body"]["status"], "done", "{report}");
    drop(first); // before the session says anything
    tokio::time::sleep(Duration::from_millis(2000)).await; // it works through its steps and ends meanwhile

    // core refuses the next node's first two reports of the run, as its rate limit would
    limit.store(2, std::sync::atomic::Ordering::SeqCst);
    let _second = Node::start(&dir, &core.url(), TOKEN, &args);
    core.hello(5.0).await.expect("the next node's hello");
    let reported = dir.path("runs/run-7.meta.json");
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    while reported.exists() && std::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(!reported.exists(), "its end reached core past the 429s (the node clears its files once core has it)");
    let run7: Vec<Value> = core
        .history
        .lock()
        .unwrap()
        .iter()
        .filter(|f| f["method"] == "PATCH" && f["path"] == "/v1/node/runs/7")
        .map(body_of)
        .collect();
    let told: Vec<&Value> = run7.iter().filter(|b| b["steps"].is_number()).collect();
    assert!(!told.is_empty() && told.iter().all(|b| b["steps"] == 40), "its last step, not each one: {told:?}");
    assert!(told.len() <= 2, "once (twice if the 429 took it): {told:?}");
    let ends: Vec<&Value> = run7.iter().filter(|b| b["status"].is_string()).collect();
    assert!(ends.iter().all(|b| b["status"] == "done" && b["summary"] == "Lit."), "{ends:?}");
}

/// A stand-in claude the machine's shutdown ends: it notes its pid, and SIGTERM ends it with 143, as
/// Claude Code does. A fresh session works until it's ended; a resumed one (`--resume`) answers, or works
/// on too while `block-resume` is there. With `answer-first`, a fresh one answers and then works on.
const STANDIN_RESTART: &str = r#"#!/bin/sh
here="$(dirname "$0")"
printf '%s\n' "$*" >> "$here/args"
echo $$ > "$here/pid"
trap 'exit 143' TERM
IFS= read -r line
printf '%s\n' "$line" >> "$here/input"
case " $* " in
  *" --resume "*)
    if [ -e "$here/block-resume" ]; then while :; do sleep 0.1; done; fi
    echo '{"type":"result","is_error":false,"result":"Carried on.","total_cost_usd":0.1}' ;;
  *)
    if [ -e "$here/answer-first" ]; then
      echo '{"type":"result","is_error":false,"result":"Answered before.","total_cost_usd":0.1}'
    else
      echo '{"type":"assistant","message":{"content":[{"type":"tool_use","name":"Read","input":{"file_path":"/x/notes.md"}}]}}'
    fi
    while :; do sleep 0.1; done ;;
esac
while IFS= read -r l; do :; done
"#;

/// A node set up for the restart tests: no extensions, the stand-in above as claude.
struct Restarts {
    folder: PathBuf,
    bin: PathBuf,
    args: Vec<String>,
}

impl Restarts {
    fn new(dir: &Scratch) -> Restarts {
        let folder = dir.path("scene");
        std::fs::create_dir_all(&folder).unwrap();
        let claude = dir.path("bin/claude");
        std::fs::create_dir_all(claude.parent().unwrap()).unwrap();
        std::fs::write(&claude, STANDIN_RESTART).unwrap();
        std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).unwrap();
        let allow = dir.path("node-allow.toml");
        std::fs::write(&allow, "").unwrap();
        let agents = dir.path("agents");
        std::fs::create_dir_all(&agents).unwrap();
        std::fs::write(agents.join("scene.token"), "scene-token\n").unwrap();
        let claude_json = dir.path("claude.json");
        std::fs::write(&claude_json, "{}").unwrap();
        let args = [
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
        ]
        .map(String::from)
        .to_vec();
        Restarts { folder, bin: claude.parent().unwrap().to_path_buf(), args }
    }

    /// A node, as if the machine had booted at `booted` (Unix seconds; None: as it did).
    async fn node(
        &self,
        dir: &Scratch,
        core: &mut Mock,
        booted: Option<u64>,
    ) -> (Node, tokio::sync::mpsc::UnboundedSender<Ctl>) {
        let args: Vec<&str> = self.args.iter().map(String::as_str).collect();
        let at = booted.map(|b| b.to_string()).unwrap_or_default();
        let env: Vec<(&str, &std::path::Path)> =
            booted.map(|_| ("POINTMAN_BOOT_TIME", std::path::Path::new(&at))).into_iter().collect();
        let node = Node::start_with_env(dir, &core.url(), TOKEN, &args, &env);
        let (_, _, _, ctl) = core.hello(5.0).await.expect("hello");
        (node, ctl)
    }

    /// The machine shuts down under the session: SIGTERM to the stand-in, whose keeper then writes 143.
    async fn shut_down(&self, dir: &Scratch, run: i64) {
        let pid = std::fs::read_to_string(self.bin.join("pid")).unwrap();
        assert!(std::process::Command::new("kill").args(["-TERM", pid.trim()]).status().unwrap().success());
        let exit = dir.path(&format!("runs/run-{run}.exit"));
        for _ in 0..100 {
            if exit.exists() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert_eq!(std::fs::read_to_string(&exit).unwrap().trim(), "143", "the keeper wrote the session's code");
    }

    fn lines(&self, name: &str) -> Vec<String> {
        std::fs::read_to_string(self.bin.join(name)).unwrap_or_default().lines().map(String::from).collect()
    }
}

/// Unix seconds a little ahead of every file written so far: a boot after them.
fn booted_now(ahead: u64) -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() + ahead
}

/// Starts run `run` on `ctl`'s node and waits until it's working.
async fn wake_restart(ctl: &tokio::sync::mpsc::UnboundedSender<Ctl>, setup: &Restarts, run: i64) {
    let wake = json!({"run_id": run, "handle": "scene", "channel": 9, "folder": setup.folder.to_string_lossy(),
                      "harness": "claude", "mcp": "board", "permission_mode": "auto",
                      "session": {"id": "8a19f6b7-5c9d-4eaf-9a2b-2c3d4e5f6a7b", "how": "new"},
                      "prompt": "You are @scene. Relight the loft.", "resident": false});
    ctl.send(Ctl::Send(
        json!({"t": "command", "id": 300 + run, "kind": "agent.wake", "params": wake, "machine": null}),
    ))
    .unwrap();
    for _ in 0..200 {
        if setup.bin.join("input").exists() && setup.bin.join("pid").exists() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("the run never started");
}

/// The machine restarts partway through a run: the node that comes back carries the same session on,
/// told why (thread 7940 [11763]: eight runs a reboot ended stayed failed and nobody woke them).
#[tokio::test]
async fn a_run_the_machine_restarted_under_carries_on_once() {
    let dir = Scratch::new("runs-reboot");
    let setup = Restarts::new(&dir);
    let mut core = Mock::start(Opts::default()).await;
    let (first, ctl) = setup.node(&dir, &mut core, None).await;
    wake_restart(&ctl, &setup, 13).await;
    drop(first);
    tokio::time::sleep(Duration::from_millis(300)).await;
    setup.shut_down(&dir, 13).await;

    let (second, _ctl) = setup.node(&dir, &mut core, Some(booted_now(1))).await;
    let end = core
        .call(15.0, |f| f["path"] == "/v1/node/runs/13" && body_of(f)["status"].is_string())
        .await
        .unwrap_or_else(|| panic!("no end:\n{}", second.log_text()));
    assert_eq!(body_of(&end)["status"], "done", "{end}");
    assert_eq!(body_of(&end)["summary"], "Carried on.");
    let args = setup.lines("args");
    assert_eq!(args.len(), 2, "{args:?}");
    assert!(args[0].contains("--session-id 8a19f6b7") && args[1].contains("--resume 8a19f6b7"), "{args:?}");
    let said: Vec<Value> = setup.lines("input").iter().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert!(said[1]["message"]["content"].as_str().unwrap().starts_with("The machine restarted partway"));
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(dir.path("runs/run-13-restarted.json").exists(), "the part before keeps its log");
}

/// Once only: a run the machine restarted under again fails, rather than carrying on in a loop.
#[tokio::test]
async fn a_run_restarted_under_twice_fails() {
    let dir = Scratch::new("runs-reboot-twice");
    let setup = Restarts::new(&dir);
    std::fs::write(setup.bin.join("block-resume"), "").unwrap();
    let mut core = Mock::start(Opts::default()).await;
    let (first, ctl) = setup.node(&dir, &mut core, None).await;
    wake_restart(&ctl, &setup, 14).await;
    drop(first);
    tokio::time::sleep(Duration::from_millis(300)).await;
    setup.shut_down(&dir, 14).await;

    // the first restart: it carries on, and works until the machine goes again
    let (second, _ctl) = setup.node(&dir, &mut core, Some(booted_now(1))).await;
    for _ in 0..200 {
        if setup.lines("args").len() == 2 && setup.lines("input").len() == 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(setup.lines("args").len(), 2, "it carried on:\n{}", second.log_text());
    drop(second);
    tokio::time::sleep(Duration::from_millis(300)).await;
    setup.shut_down(&dir, 14).await;

    let (third, _ctl) = setup.node(&dir, &mut core, Some(booted_now(2))).await;
    let end = core
        .call(15.0, |f| f["path"] == "/v1/node/runs/14" && body_of(f)["status"].is_string())
        .await
        .unwrap_or_else(|| panic!("no end:\n{}", third.log_text()));
    assert_eq!(body_of(&end)["status"], "failed", "{end}");
    assert_eq!(setup.lines("args").len(), 2, "no third start");
}

/// A run that answered before the machine restarted is reported as it was: nothing carries on.
#[tokio::test]
async fn a_run_that_answered_before_the_restart_is_reported_as_before() {
    let dir = Scratch::new("runs-reboot-answered");
    let setup = Restarts::new(&dir);
    std::fs::write(setup.bin.join("answer-first"), "").unwrap();
    let mut core = Mock::start(Opts::default()).await;
    let (first, ctl) = setup.node(&dir, &mut core, None).await;
    wake_restart(&ctl, &setup, 15).await;
    tokio::time::sleep(Duration::from_millis(500)).await; // its answer is in its log
    drop(first);
    tokio::time::sleep(Duration::from_millis(300)).await;
    setup.shut_down(&dir, 15).await;

    let (second, _ctl) = setup.node(&dir, &mut core, Some(booted_now(1))).await;
    let end = core
        .call(15.0, |f| f["path"] == "/v1/node/runs/15" && body_of(f)["status"].is_string())
        .await
        .unwrap_or_else(|| panic!("no end:\n{}", second.log_text()));
    assert_eq!(body_of(&end)["status"], "done", "{end}");
    assert_eq!(body_of(&end)["summary"], "Answered before.");
    assert_eq!(setup.lines("args").len(), 1, "nothing carried on");
}

/// A stand-in claude: a fresh session hits its account's limit; one resumed (`--resume`) carries on.
const STANDIN_LIMIT: &str = r#"#!/bin/sh
here="$(dirname "$0")"
printf '%s\n' "$*" >> "$here/args"
printf '%s\n' "$FAKE_ACCOUNT" >> "$here/accounts"
IFS= read -r line
printf '%s\n' "$line" >> "$here/input"
case " $* " in
  *" --resume "*) echo '{"type":"result","is_error":false,"result":"Carried on.","total_cost_usd":0.2}' ;;
  *) echo '{"type":"rate_limit_event","rate_limit_info":{"status":"rejected","rateLimitType":"five_hour"}}'
     echo '{"type":"result","is_error":true,"result":"You have hit your limit"}' ;;
esac
while IFS= read -r l; do :; done
"#;

/// A stand-in rota: each run's account, `a` first and `b` after (across its restarts), and what it heard of
/// each run's end.
const ROTA_MANIFEST: &str = r#"
[extension]
id = "fakerota"
name = "Fake rota"
version = "0.1.0"
publisher = "aurelio"
summary = "A stand-in"
platforms = ["macos-arm64", "macos-x86_64", "linux-x86_64", "linux-arm64"]
[run]
command = ["python", "rota.py"]
runtime = "python3.12"
[sessions]
harnesses = ["claude"]
env = ["FAKE_ACCOUNT"]
"#;
const ROTA_SCRIPT: &str = r#"
import json, os, sys
here = os.path.dirname(os.path.abspath(__file__))
picks = ["a", "b"]
for line in sys.stdin:
    m = json.loads(line)
    meth, p, i = m.get("method"), m.get("params") or {}, m.get("id")
    out = lambda r: (sys.stdout.write(json.dumps({"jsonrpc": "2.0", "id": i, "result": r}) + "\n"), sys.stdout.flush())
    if meth == "initialize":
        out({"protocol": "PROTOCOL_TYPED", "id": "rota", "version": "0.1.0"})
    elif meth == "session.prepare":
        # its picks kept in a file: a rota the next node starts goes on from there
        made = os.path.join(here, "prepared")
        n = len(open(made).readlines()) if os.path.exists(made) else 0
        acct = picks[n] if n < len(picks) else "b"
        open(made, "a").write(acct + "\n")
        out({"env": {"FAKE_ACCOUNT": acct}, "account": acct})
    elif meth == "session.ended":
        open(os.path.join(here, "ended"), "a").write(json.dumps({"status": (p.get("status") or "").replace("STATUS_", "").lower() or None, "account": p.get("account")}) + "\n")
        if i is not None:
            out({})
    elif meth == "shutdown":
        out({})
        break
    elif i is not None:
        sys.stdout.write(json.dumps({"jsonrpc": "2.0", "id": i, "error": {"code": -32601, "message": "no " + str(meth)}}) + "\n")
        sys.stdout.flush()
"#;

/// A node with the stand-in rota, its `claude` the script given.
struct WithRota {
    folder: PathBuf,
    claude: PathBuf,
    rota: PathBuf,
    args: Vec<String>,
    env: Vec<(&'static str, PathBuf)>,
}

impl WithRota {
    fn new(dir: &Scratch, standin: &str) -> WithRota {
        let folder = dir.path("scene");
        std::fs::create_dir_all(&folder).unwrap();
        let claude = dir.path("bin/claude");
        std::fs::create_dir_all(claude.parent().unwrap()).unwrap();
        std::fs::write(&claude, standin).unwrap();
        std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).unwrap();
        let rota = dir.path("ext/fakerota/0.1.0");
        std::fs::create_dir_all(&rota).unwrap();
        std::fs::write(rota.join("extension.toml"), ROTA_MANIFEST).unwrap();
        std::fs::write(rota.join("rota.py"), ROTA_SCRIPT).unwrap();
        let config = dir.path("agent.toml");
        std::fs::write(
            &config,
            format!("extensions = [\"fakerota\"]\nextensions_dir = \"{}\"\n", dir.path("ext").display()),
        )
        .unwrap();
        let allow = dir.path("node-allow.toml");
        std::fs::write(&allow, "").unwrap();
        let agents = dir.path("agents");
        std::fs::create_dir_all(&agents).unwrap();
        std::fs::write(agents.join("scene.token"), "scene-token\n").unwrap();
        let claude_json = dir.path("claude.json");
        std::fs::write(&claude_json, "{}").unwrap();
        let (state, sdk) = (dir.path("state"), dir.path("sdk"));
        std::fs::create_dir_all(&state).unwrap();
        std::fs::create_dir_all(&sdk).unwrap();
        let python = ["/nix/store/xahxrjs30p3mw0a42bqg9ikgkikskw8m-python3-3.14.8/bin/python3", "/usr/bin/python3", "/opt/homebrew/bin/python3", "/usr/local/bin/python3"]
            .into_iter()
            .map(PathBuf::from)
            .find(|p| p.exists())
            .expect("a python3 for the stand-in rota");
        let args = [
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
            "--extensions",
            "--config",
            config.to_str().unwrap(),
        ]
        .map(String::from)
        .to_vec();
        let env = vec![
            ("POINTMAN_AGENT_STATE", state),
            ("POINTMAN_EXTENSIONS_PYTHON", python),
            ("POINTMAN_EXTENSIONS_SDK", sdk),
        ];
        WithRota { folder, claude, rota, args, env }
    }

    /// A node started with it, once its rota runs.
    async fn start(&self, dir: &Scratch, core: &mut Mock) -> (Node, tokio::sync::mpsc::UnboundedSender<Ctl>) {
        let args: Vec<&str> = self.args.iter().map(String::as_str).collect();
        let env: Vec<(&str, &std::path::Path)> = self.env.iter().map(|(k, v)| (*k, v.as_path())).collect();
        let node = Node::start_with_env(dir, &core.url(), TOKEN, &args, &env);
        let (_, _, _, ctl) = core.hello(5.0).await.expect("hello");
        core.wait(15.0, |e| match e {
            mock::Event::Frame { frame, .. }
                if frame["t"] == "update" && frame["extensions"][0]["state"] == "running" =>
            {
                Some(())
            }
            _ => None,
        })
        .await
        .unwrap_or_else(|| panic!("the stand-in rota never ran:\n{}", node.log_text()));
        (node, ctl)
    }
}

#[tokio::test]
async fn a_run_that_hits_its_accounts_limit_carries_on_on_the_next_one() {
    let dir = Scratch::new("runs-move");
    let setup = WithRota::new(&dir, STANDIN_LIMIT);
    let (folder, claude, rota) = (&setup.folder, &setup.claude, &setup.rota);
    let mut core = Mock::start(Opts::default()).await;
    let (node, ctl) = setup.start(&dir, &mut core).await;

    let wake = json!({"run_id": 8, "handle": "scene", "channel": 9, "folder": folder.to_string_lossy(),
                      "harness": "claude", "mcp": "board", "permission_mode": "auto",
                      "session": {"id": "6e97d4f5-3a7b-4c8d-9e0f-0a1b2c3d4e5f", "how": "new"},
                      "prompt": "You are @scene. Relight the loft.", "resident": false});
    ctl.send(Ctl::Send(json!({"t": "command", "id": 101, "kind": "agent.wake", "params": wake, "machine": null})))
        .unwrap();
    let end = core
        .call(20.0, |f| f["path"] == "/v1/node/runs/8" && body_of(f)["status"].is_string())
        .await
        .unwrap_or_else(|| panic!("no end:\n{}", node.log_text()));
    assert_eq!(body_of(&end)["status"], "done", "{end}");
    assert_eq!(body_of(&end)["summary"], "Carried on.");

    let bin = claude.parent().unwrap();
    let accounts = std::fs::read_to_string(bin.join("accounts")).unwrap();
    assert_eq!(accounts.lines().collect::<Vec<_>>(), ["a", "b"], "the second part ran on the next account");
    let args = std::fs::read_to_string(bin.join("args")).unwrap();
    let parts: Vec<&str> = args.lines().collect();
    assert!(parts[0].contains("--session-id 6e97d4f5") && parts[1].contains("--resume 6e97d4f5"), "{args}");
    let input = std::fs::read_to_string(bin.join("input")).unwrap();
    let said: Vec<Value> = input.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(said[0]["message"]["content"], "You are @scene. Relight the loft.");
    assert!(said[1]["message"]["content"].as_str().unwrap().starts_with("Your account hit its usage limit"));
    tokio::time::sleep(Duration::from_millis(300)).await;
    let ended = std::fs::read_to_string(rota.join("ended")).unwrap();
    let ended: Vec<Value> = ended.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(ended, [json!({"status": "limited", "account": "a"}), json!({"status": "done", "account": "b"})]);
    assert!(dir.path("runs/run-8-1.json").exists(), "the first part's log is kept");
}

/// As STANDIN_LIMIT, but a fresh session works until `go` is there before it hits the limit: time for the
/// node to restart under it.
const STANDIN_LIMIT_LATER: &str = r#"#!/bin/sh
here="$(dirname "$0")"
printf '%s\n' "$*" >> "$here/args"
printf '%s\n' "$FAKE_ACCOUNT" >> "$here/accounts"
IFS= read -r line
printf '%s\n' "$line" >> "$here/input"
case " $* " in
  *" --resume "*) echo '{"type":"result","is_error":false,"result":"Carried on.","total_cost_usd":0.2}' ;;
  *) echo '{"type":"assistant","message":{"content":[{"type":"tool_use","name":"Read","input":{"file_path":"/x/notes.md"}}]}}'
     while [ ! -e "$here/go" ]; do sleep 0.1; done
     echo '{"type":"rate_limit_event","rate_limit_info":{"status":"rejected","rateLimitType":"five_hour"}}'
     echo '{"type":"result","is_error":true,"result":"You have hit your session limit"}' ;;
esac
while IFS= read -r l; do :; done
"#;

/// A run the node picks up after a restart moves at a limit too: its launch is kept with it (James, thread
/// 8028 [10107]: four runs picked up after the node restarted failed at the Mac's limit, another account free).
#[tokio::test]
async fn a_run_picked_up_after_a_restart_still_carries_on_on_the_next_account() {
    let dir = Scratch::new("runs-move-adopted");
    let setup = WithRota::new(&dir, STANDIN_LIMIT_LATER);
    let (folder, claude, rota) = (&setup.folder, &setup.claude, &setup.rota);
    let mut core = Mock::start(Opts::default()).await;
    let (first, ctl) = setup.start(&dir, &mut core).await;

    let wake = json!({"run_id": 12, "handle": "scene", "channel": 9, "folder": folder.to_string_lossy(),
                      "harness": "claude", "mcp": "board", "permission_mode": "auto",
                      "session": {"id": "7f08e5a6-4b8c-4d9e-8f1a-1b2c3d4e5f60", "how": "new"},
                      "prompt": "You are @scene. Relight the loft.", "resident": false});
    ctl.send(Ctl::Send(json!({"t": "command", "id": 121, "kind": "agent.wake", "params": wake, "machine": null})))
        .unwrap();
    core.call(10.0, |f| f["path"] == "/v1/node/runs/12" && body_of(f)["activity"].is_string())
        .await
        .unwrap_or_else(|| panic!("it never got to work:\n{}", first.log_text()));
    let meta = std::fs::read_to_string(dir.path("runs/run-12.meta.json")).unwrap();
    assert!(!meta.contains("FAKE_ACCOUNT"), "the hooks' env (an account's token) never goes on disk: {meta}");

    // the node goes and the next one picks the run up; then the run hits its account's limit
    drop(first);
    tokio::time::sleep(Duration::from_millis(300)).await;
    let (second, _ctl) = setup.start(&dir, &mut core).await;
    let bin = claude.parent().unwrap();
    std::fs::write(bin.join("go"), "").unwrap();

    let end = core
        .call(20.0, |f| f["path"] == "/v1/node/runs/12" && body_of(f)["status"].is_string())
        .await
        .unwrap_or_else(|| panic!("no end:\n{}", second.log_text()));
    assert_eq!(body_of(&end)["status"], "done", "{end}\n{}", second.log_text());
    assert_eq!(body_of(&end)["summary"], "Carried on.");
    let accounts = std::fs::read_to_string(bin.join("accounts")).unwrap();
    assert_eq!(accounts.lines().collect::<Vec<_>>(), ["a", "b"], "the second part ran on the next account");
    let args = std::fs::read_to_string(bin.join("args")).unwrap();
    let parts: Vec<&str> = args.lines().collect();
    assert!(parts[1].contains("--resume 7f08e5a6") && parts[1].contains("--mcp-config"), "{args}");
    tokio::time::sleep(Duration::from_millis(300)).await;
    let ended = std::fs::read_to_string(rota.join("ended")).unwrap();
    let ended: Vec<Value> = ended.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(ended, [json!({"status": "limited", "account": "a"}), json!({"status": "done", "account": "b"})]);
    assert!(dir.path("runs/run-12-1.json").exists(), "the first part's log is kept");
}

/// Hangs without a word the first time (as two runs did on 8 Oct, in macOS's getcwd before main), then
/// answers the second time it's started.
const STANDIN_STUCK_ONCE: &str = r#"#!/bin/sh
here="$(dirname "$0")"
if [ ! -e "$here/started-once" ]; then
  : > "$here/started-once"
  sleep 60
  exit 0
fi
while IFS= read -r line; do
  printf '%s\n' "$line" >> "$here/input"
  echo '{"type":"result","is_error":false,"result":"Started the second time.","total_cost_usd":0.01}'
done
"#;

#[tokio::test]
async fn a_run_that_never_starts_is_stopped_and_started_again() {
    let dir = Scratch::new("runs-stuck");
    let folder = dir.path("scene");
    std::fs::create_dir_all(&folder).unwrap();
    let claude = dir.path("bin/claude");
    std::fs::create_dir_all(claude.parent().unwrap()).unwrap();
    std::fs::write(&claude, STANDIN_STUCK_ONCE).unwrap();
    std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).unwrap();
    let allow = dir.path("node-allow.toml");
    std::fs::write(&allow, "").unwrap();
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
        // 8 s: a new build's first starts can wait ~6 s in dyld on macOS, and the suite runs its tests at once
        &[("POINTMAN_RUN_START_GRACE", std::path::Path::new("8"))],
    );
    let (_, _, _, ctl) = core.hello(5.0).await.expect("hello");
    let wake = json!({"run_id": 6, "handle": "scene", "channel": 9, "folder": folder.to_string_lossy(),
                      "harness": "claude", "mcp": "board", "permission_mode": "auto",
                      "session": {"id": "4c75b2d3-1e5f-4a6b-9c7d-8e9f0a1b2c3d", "how": "new"},
                      "prompt": "You are @scene. Relight the loft.", "resident": false});
    ctl.send(Ctl::Send(json!({"t": "command", "id": 81, "kind": "agent.wake", "params": wake, "machine": null})))
        .unwrap();
    // stopped after its silent start, started again, and done the second time: one run, reported once
    let end =
        core.call(30.0, |f| f["path"] == "/v1/node/runs/6" && body_of(f)["status"].is_string()).await.expect("its end");
    assert_eq!(body_of(&end)["status"], "done", "{end}");
    assert_eq!(body_of(&end)["summary"], "Started the second time.");
    let input = std::fs::read_to_string(claude.parent().unwrap().join("input")).unwrap();
    assert!(input.contains("Relight the loft"), "the prompt reached the second start: {input}");
    let log = std::fs::read_to_string(dir.path("runs/run-6.log")).unwrap_or_default();
    assert!(log.contains("stuck at start"), "{log}");
    assert!(dir.path("runs/run-6-stuck.json").exists(), "the stuck start's output is kept beside");
}

/// Claude Code on a `--resume` of a session it never saved (its first run stuck at start, 8 Oct).
const STANDIN_NOTHING_TO_RESUME: &str = r#"#!/bin/sh
here="$(dirname "$0")"
printf '%s\n' "$@" >> "$here/args"
for a in "$@"; do
  if [ "$a" = "--resume" ]; then
    echo "No conversation found with session ID: 5d86c3e4-2f6a-4b7c-8d9e-0f1a2b3c4d5e" >&2
    exit 1
  fi
done
while IFS= read -r line; do
  echo '{"type":"result","is_error":false,"result":"A new session, the same id.","total_cost_usd":0.01}'
done
"#;

#[tokio::test]
async fn a_resume_of_a_session_never_saved_starts_it_afresh() {
    let dir = Scratch::new("runs-unsaved");
    let folder = dir.path("scene");
    std::fs::create_dir_all(&folder).unwrap();
    let claude = dir.path("bin/claude");
    std::fs::create_dir_all(claude.parent().unwrap()).unwrap();
    std::fs::write(&claude, STANDIN_NOTHING_TO_RESUME).unwrap();
    std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).unwrap();
    let allow = dir.path("node-allow.toml");
    std::fs::write(&allow, "").unwrap();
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
    let wake = json!({"run_id": 7, "handle": "scene", "channel": 9, "folder": folder.to_string_lossy(),
                      "harness": "claude", "mcp": "board", "permission_mode": "auto",
                      "session": {"id": "5d86c3e4-2f6a-4b7c-8d9e-0f1a2b3c4d5e", "how": "resume"},
                      "prompt": "You are @scene. Carry on.", "resident": false});
    ctl.send(Ctl::Send(json!({"t": "command", "id": 91, "kind": "agent.wake", "params": wake, "machine": null})))
        .unwrap();
    let end =
        core.call(30.0, |f| f["path"] == "/v1/node/runs/7" && body_of(f)["status"].is_string()).await.expect("its end");
    assert_eq!(body_of(&end)["status"], "done", "{end}");
    assert_eq!(body_of(&end)["summary"], "A new session, the same id.");
    let args = std::fs::read_to_string(claude.parent().unwrap().join("args")).unwrap();
    let args: Vec<&str> = args.lines().collect();
    let resumes = args.windows(2).filter(|w| w[0] == "--resume").count();
    let fresh = args.windows(2).filter(|w| w[0] == "--session-id" && w[1] == "5d86c3e4-2f6a-4b7c-8d9e-0f1a2b3c4d5e");
    assert_eq!((resumes, fresh.count()), (1, 1), "{args:?}");
}

/// A stand-in that answers its first line at once, then lingers 2 s after its input closes: a run that's
/// finished its turn and hasn't ended yet.
const LINGERS: &str = r#"#!/bin/sh
here="$(dirname "$0")"
while IFS= read -r line; do
  printf '%s\n' "$line" >> "$here/input"
  echo '{"type":"assistant","message":{"content":[{"type":"tool_use","name":"Read","input":{"file_path":"/x/notes.md"}}]}}'
  echo '{"type":"result","is_error":false,"result":"Done.","total_cost_usd":0.01}'
done
sleep 2
"#;

/// A node with the stand-in `claude` `script`, taking agents' runs: core, its control and the folder.
async fn run_node(dir: &Scratch, script: &str) -> (Mock, Node, tokio::sync::mpsc::UnboundedSender<Ctl>, String) {
    run_node_with(dir, script, &[]).await
}

/// [`run_node`], with the node's environment set too.
async fn run_node_with(
    dir: &Scratch,
    script: &str,
    env: &[(&str, &std::path::Path)],
) -> (Mock, Node, tokio::sync::mpsc::UnboundedSender<Ctl>, String) {
    let folder = dir.path("scene");
    std::fs::create_dir_all(&folder).unwrap();
    let claude = dir.path("bin/claude");
    std::fs::create_dir_all(claude.parent().unwrap()).unwrap();
    std::fs::write(&claude, script).unwrap();
    std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).unwrap();
    let allow = dir.path("node-allow.toml");
    std::fs::write(&allow, "").unwrap();
    let agents = dir.path("agents");
    std::fs::create_dir_all(&agents).unwrap();
    std::fs::write(agents.join("scene.token"), "scene-token\n").unwrap();
    let claude_json = dir.path("claude.json");
    std::fs::write(&claude_json, "{}").unwrap();
    let mut core = Mock::start(Opts::default()).await;
    let node = Node::start_with_env(
        dir,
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
        env,
    );
    let (_, _, _, ctl) = core.hello(5.0).await.expect("hello");
    (core, node, ctl, folder.to_string_lossy().into_owned())
}

fn wake_of(run: i64, folder: &str, prompt: &str) -> Value {
    json!({"run_id": run, "handle": "scene", "channel": 9, "folder": folder, "harness": "claude", "mcp": "board",
           "permission_mode": "auto", "session": {"id": "3b64a1c2-0d4e-4f5a-8b6c-7d8e9f0a1b2c", "how": "new"},
           "prompt": prompt, "resident": false})
}

/// A stand-in `claude` that ends its turn with nothing in the background, then lives on after its input closes, as a
/// session does whose background task's end started a turn that left new tasks going (MB-1137).
const DEAF: &str = r#"#!/bin/sh
here="$(dirname "$0")"
IFS= read -r line
printf '%s\n' "$line" >> "$here/input"
echo '{"type":"assistant","message":{"content":[{"type":"tool_use","name":"Bash","input":{"command":"vite preview"}}]}}'
echo '{"type":"result","is_error":false,"result":"Serving.","total_cost_usd":0.01}'
while IFS= read -r line; do printf '%s\n' "$line" >> "$here/input"; done
echo '{"type":"system","subtype":"background_tasks_changed","tasks":[{"task_id":"b1","task_type":"local_bash"}]}'
sleep 60
"#;

/// A run whose input closed at its turn's end but whose session lives on can't take a post. Within the grace (a run
/// that's simply ending) the post is refused as before; past it, the run is ended and the refusal says `run_ended`,
/// so core wakes the agent with the post in a new run on its session (MB-1137).
#[tokio::test]
async fn a_run_that_lives_on_with_its_input_closed_is_ended_for_a_post() {
    let dir = Scratch::new("deafrun");
    let (mut core, node, ctl, folder) =
        run_node_with(&dir, DEAF, &[("POINTMAN_DEAF_GRACE", std::path::Path::new("6"))]).await;
    ctl.send(Ctl::Send(json!({"t": "command", "id": 91, "kind": "agent.wake",
                              "params": wake_of(9, &folder, "You are @scene. Serve the preview.")})))
        .unwrap();
    core.call(10.0, |f| f["path"] == "/v1/node/runs/9" && body_of(f)["activity"].is_string())
        .await
        .unwrap_or_else(|| panic!("run 9 isn't working:\n{}", node.log_text()));
    tokio::time::sleep(Duration::from_millis(500)).await; // its turn's over and its input closed; it lives on

    // within the grace: refused, and the run goes on
    ctl.send(Ctl::Send(json!({"t": "command", "id": 92, "kind": "agent.prompt",
                              "params": {"handle": "scene", "run_id": 9, "text": "Also this."}})))
        .unwrap();
    let report = core.call(10.0, |f| f["path"] == "/v1/node/requests/92").await.expect("the first prompt's report");
    assert_eq!(report["body"]["status"], "failed", "{report}");
    assert!(report["body"]["result"]["reason"].is_null(), "{report}");
    assert!(!node.log_text().contains("lives on with"), "{}", node.log_text());

    // past it: the run is ended, and the refusal says so. Its input closed before that refusal came, so a wait of
    // the grace and a second from here is past it, however long the refusal took
    tokio::time::sleep(Duration::from_secs(6 + 1)).await;
    ctl.send(Ctl::Send(json!({"t": "command", "id": 93, "kind": "agent.prompt",
                              "params": {"handle": "scene", "run_id": 9, "text": "And this."}})))
        .unwrap();
    let report = core.call(15.0, |f| f["path"] == "/v1/node/requests/93").await.expect("the second prompt's report");
    assert_eq!(report["body"]["status"], "failed", "{report}");
    assert_eq!(report["body"]["result"], json!({"reason": "run_ended"}), "{report}\n{}", node.log_text());
    let end = core.seen(0, 10.0, |f| f["path"] == "/v1/node/runs/9" && body_of(f)["status"].is_string()).await;
    let end = body_of(&end.expect("run 9's end"));
    // nobody stopped it, and its turn finished: done, with that turn's result, not "stopped from the app"
    assert_eq!(end["status"], "done", "{end}");
    assert_eq!(end["summary"], "Serving.", "{end}");
    assert!(end["error"].is_null(), "{end}");
    let log = node.log_text();
    assert!(!log.contains("run 9: stopped"), "{log}");
    assert!(log.contains("run 9: @scene's input closed") && log.contains("lives on with 1 background task(s)"), "{log}");
}

/// Core sends a wake for an agent whose run is still going (it took the run for over): while the run's turn
/// is open the posts go into it and the wake's own run is done (thread 6216 [6333]); once its turn is over,
/// the wake waits for it to end and then starts as usual.
#[tokio::test]
async fn a_wake_for_an_agent_whose_run_is_going_goes_into_it_or_waits_for_its_end() {
    let dir = Scratch::new("wakeinto");
    let (mut core, node, ctl, folder) = run_node(&dir, STANDIN).await;
    ctl.send(Ctl::Send(json!({"t": "command", "id": 71, "kind": "agent.wake",
                              "params": wake_of(5, &folder, "You are @scene. Relight the loft.")})))
        .unwrap();
    let report = core.call(10.0, |f| f["path"] == "/v1/node/requests/71").await.expect("the first wake's report");
    assert_eq!(report["body"]["status"], "done", "{report}");
    core.call(10.0, |f| f["path"] == "/v1/node/runs/5" && body_of(f)["activity"].is_string())
        .await
        .unwrap_or_else(|| panic!("run 5 isn't working:\n{}", node.log_text()));
    // a second wake while it works: into run 5, and run 6 is done
    ctl.send(Ctl::Send(json!({"t": "command", "id": 72, "kind": "agent.wake",
                              "params": wake_of(6, &folder, "You are @scene. Also the sky.")})))
        .unwrap();
    let report = core.call(10.0, |f| f["path"] == "/v1/node/requests/72").await.expect("the second wake's report");
    assert_eq!(report["body"]["status"], "done", "{report}");
    assert_eq!(report["body"]["result"]["into_run"], 5, "{report}");
    let six = core.seen(0, 10.0, |f| f["path"] == "/v1/node/runs/6" && body_of(f)["status"].is_string()).await;
    assert_eq!(six.expect("run 6's end")["body"]["status"], "done");
    let end = core.seen(0, 10.0, |f| f["path"] == "/v1/node/runs/5" && body_of(f)["status"].is_string()).await;
    assert_eq!(end.expect("run 5's end")["body"]["summary"], "Answered both.");
    let input = std::fs::read_to_string(dir.path("bin/input")).unwrap();
    let said: Vec<Value> = input.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(said[1]["message"]["content"], "You are @scene. Also the sky.");

    // a run that's finished its turn and lingers: the next wake waits for its end, then starts
    let dir = Scratch::new("wakeafter");
    let (mut core, node, ctl, folder) = run_node(&dir, LINGERS).await;
    ctl.send(Ctl::Send(json!({"t": "command", "id": 81, "kind": "agent.wake",
                              "params": wake_of(7, &folder, "You are @scene. First.")})))
        .unwrap();
    core.call(10.0, |f| f["path"] == "/v1/node/runs/7" && body_of(f)["activity"].is_string())
        .await
        .unwrap_or_else(|| panic!("run 7 isn't working:\n{}", node.log_text()));
    tokio::time::sleep(Duration::from_millis(500)).await; // its turn's over; it lingers

    // a prompt now is refused, and run 7 isn't failed for it: it ends as it does (thread 6216 [6324]). The refusal
    // waits for that end and says so, so core wakes the agent with the posts at once (MB-520)
    ctl.send(Ctl::Send(json!({"t": "command", "id": 80, "kind": "agent.prompt",
                              "params": {"handle": "scene", "run_id": 7, "text": "Also this."}})))
        .unwrap();
    let report = core.call(10.0, |f| f["path"] == "/v1/node/requests/80").await.expect("the prompt's report");
    assert_eq!(report["body"]["status"], "failed", "{report}");
    assert_eq!(report["body"]["result"], json!({"reason": "run_ended"}), "{report}");
    ctl.send(Ctl::Send(json!({"t": "command", "id": 82, "kind": "agent.wake",
                              "params": wake_of(8, &folder, "You are @scene. Second.")})))
        .unwrap();
    let report = core.call(15.0, |f| f["path"] == "/v1/node/requests/82").await.expect("the second wake's report");
    assert_eq!(report["body"]["status"], "done", "{report}\n{}", node.log_text());
    assert!(report["body"]["result"]["into_run"].is_null(), "a run of its own: {report}");
    let eight = core.seen(0, 15.0, |f| f["path"] == "/v1/node/runs/8" && body_of(f)["status"].is_string()).await;
    assert_eq!(eight.expect("run 8's end")["body"]["status"], "done");
    let seven = core.seen(0, 5.0, |f| f["path"] == "/v1/node/runs/7" && body_of(f)["status"].is_string()).await;
    assert_eq!(seven.expect("run 7's end")["body"]["status"], "done", "its own end, not the prompt's refusal");
    let input = std::fs::read_to_string(dir.path("bin/input")).unwrap();
    assert!(input.contains("Second.") && !input.contains("Also this."), "{input}");
}

/// Answers its first line, then lives on after its turn, as a session its own tasks keep going does.
const LIVES_ON: &str = r#"#!/bin/sh
here="$(dirname "$0")"
while IFS= read -r line; do
  printf '%s\n' "$line" >> "$here/input"
  echo '{"type":"assistant","message":{"content":[{"type":"tool_use","name":"Read","input":{"file_path":"/x/a.md"}}]}}'
  echo '{"type":"result","is_error":false,"result":"Done.","total_cost_usd":0.01}'
done
sleep 30
"#;

/// Posts for a run that's finished its turn and lives on are refused, so core gives them back and the
/// session reads them in its inbox; the run isn't failed for it.
#[tokio::test]
async fn posts_for_a_run_that_lives_on_after_its_turn_are_given_back() {
    let dir = Scratch::new("liveson");
    let (mut core, node, ctl, folder) = run_node(&dir, LIVES_ON).await;
    ctl.send(Ctl::Send(json!({"t": "command", "id": 91, "kind": "agent.wake",
                              "params": wake_of(9, &folder, "You are @scene. First.")})))
        .unwrap();
    let report = core.call(10.0, |f| f["path"] == "/v1/node/requests/91").await.expect("the wake's report");
    assert_eq!(report["body"]["status"], "done", "{report}");
    core.call(10.0, |f| f["path"] == "/v1/node/runs/9" && body_of(f)["activity"].is_string())
        .await
        .unwrap_or_else(|| panic!("run 9 isn't working:\n{}", node.log_text()));
    tokio::time::sleep(Duration::from_millis(500)).await; // its turn's over; it lives on

    ctl.send(Ctl::Send(json!({"t": "command", "id": 92, "kind": "agent.prompt",
                              "params": {"handle": "scene", "run_id": 9, "text": "Also this."}})))
        .unwrap();
    let report = core.call(20.0, |f| f["path"] == "/v1/node/requests/92").await.expect("the prompt's report");
    assert_eq!(report["body"]["status"], "failed", "given back: {report}");
    // it hasn't ended, so core leaves the posts for its end, not a new run beside it (MB-520)
    assert!(report["body"]["result"].is_null(), "{report}");
    let nine = core.seen(0, 0.5, |f| f["path"] == "/v1/node/runs/9" && body_of(f)["status"].is_string()).await;
    assert!(nine.is_none(), "run 9 goes on, not failed for it: {nine:?}\n{}", node.log_text());
    let input = std::fs::read_to_string(dir.path("bin/input")).unwrap();
    assert!(!input.contains("Also this."), "{input}");
    ctl.send(Ctl::Send(json!({"t": "command", "id": 93, "kind": "agent.stop", "params": {"handle": "scene"}})))
        .unwrap();
    core.call(10.0, |f| f["path"] == "/v1/node/runs/9" && body_of(f)["status"].is_string()).await.expect("its end");
}

/// A prompt for a run that ended before it came (its end on its way to core, MB-520: upnode's AP6 end to end lost
/// the post) is refused at once, saying so, so core wakes the agent with it in a new run.
#[tokio::test]
async fn a_prompt_for_a_run_that_has_ended_says_so() {
    let dir = Scratch::new("ranended");
    let (mut core, node, ctl, folder) = run_node(&dir, LINGERS).await;
    ctl.send(Ctl::Send(json!({"t": "command", "id": 95, "kind": "agent.wake",
                              "params": wake_of(10, &folder, "You are @scene. First.")})))
        .unwrap();
    let end = core.call(15.0, |f| f["path"] == "/v1/node/runs/10" && body_of(f)["status"].is_string()).await;
    assert_eq!(end.unwrap_or_else(|| panic!("run 10 never ended:\n{}", node.log_text()))["body"]["status"], "done");
    let asked = std::time::Instant::now();
    ctl.send(Ctl::Send(json!({"t": "command", "id": 96, "kind": "agent.prompt",
                              "params": {"handle": "scene", "run_id": 10, "text": "Also this."}})))
        .unwrap();
    let report = core.call(10.0, |f| f["path"] == "/v1/node/requests/96").await.expect("the prompt's report");
    assert_eq!(
        (&report["body"]["status"], &report["body"]["result"], &report["body"]["message"]),
        (&json!("failed"), &json!({"reason": "run_ended"}), &json!("@scene's run 10 has ended")),
        "{report}"
    );
    assert!(asked.elapsed() < Duration::from_secs(2), "at once: {:?}", asked.elapsed());
    // and one for a run this node never had is refused as before, with no reason
    ctl.send(Ctl::Send(json!({"t": "command", "id": 97, "kind": "agent.prompt",
                              "params": {"handle": "scene", "run_id": 99, "text": "Also this."}})))
        .unwrap();
    let report = core.call(10.0, |f| f["path"] == "/v1/node/requests/97").await.expect("the other prompt's report");
    assert_eq!(report["body"]["status"], "failed", "{report}");
    assert!(report["body"]["result"].is_null(), "{report}");
}

/// Claude Code's cost as it says it: its session's running total, kept on `--resume` (each turn adds 0.5),
/// with the session's id (wake_of's).
const COSTS: &str = r#"#!/bin/sh
here="$(dirname "$0")"
while IFS= read -r line; do
  printf '%s\n' "$line" >> "$here/input"
  t=$(cat "$here/total" 2>/dev/null || echo 0)
  t=$(awk -v t="$t" 'BEGIN { print t + 0.5 }')
  echo "$t" > "$here/total"
  echo "{\"type\":\"result\",\"is_error\":false,\"result\":\"Done.\",\"total_cost_usd\":$t,\"session_id\":\"3b64a1c2-0d4e-4f5a-8b6c-7d8e9f0a1b2c\"}"
done
sleep 1
"#;

/// A run reports what it cost, not its session's running total (run 1943 reported $23.92 for ~$3.90): a
/// new session's first run all of it, the next only what it added.
#[tokio::test]
async fn a_run_reports_its_own_cost_not_its_sessions_running_total() {
    let dir = Scratch::new("runcost");
    let (mut core, node, ctl, folder) = run_node(&dir, COSTS).await;
    let resumed = |run: i64, prompt: &str| {
        let mut w = wake_of(run, &folder, prompt);
        w["session"]["how"] = json!("resume");
        w
    };
    let end_of = |run: i64| format!("/v1/node/runs/{run}");
    ctl.send(Ctl::Send(
        json!({"t": "command", "id": 31, "kind": "agent.wake", "params": wake_of(21, &folder, "One.")}),
    ))
    .unwrap();
    let path = end_of(21);
    let end = core.call(15.0, |f| f["path"] == path && body_of(f)["status"].is_string()).await.expect("run 21's end");
    assert_eq!(body_of(&end)["cost_usd"], 0.5, "a new session's first run: {end}");

    ctl.send(Ctl::Send(json!({"t": "command", "id": 32, "kind": "agent.wake", "params": resumed(22, "Two.")})))
        .unwrap();
    let path = end_of(22);
    let end = core.call(20.0, |f| f["path"] == path && body_of(f)["status"].is_string()).await.expect("run 22's end");
    assert_eq!(body_of(&end)["cost_usd"], 0.5, "its own turn, not the session's 1.0: {end}\n{}", node.log_text());
}

/// A post core sends while a run is starting (its wake still reading the agent's config, or its prepare under
/// way) is refused, and core gives it back, but the run isn't failed: it starts and ends as it does.
#[tokio::test]
async fn a_post_for_a_run_still_starting_doesnt_fail_it() {
    let dir = Scratch::new("startpost");
    let (mut core, node, ctl, folder) = run_node_with_prepare(&dir, ENV_ONCE, &[("slowa", "A_TOKEN")], 2.0).await;
    let folder = folder.to_string_lossy();
    ctl.send(Ctl::Send(
        json!({"t": "command", "id": 61, "kind": "agent.wake", "params": wake_of(31, &folder, "One.")}),
    ))
    .unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await; // its prepare takes 2 s
    ctl.send(Ctl::Send(json!({"t": "command", "id": 62, "kind": "agent.prompt",
                              "params": {"handle": "scene", "run_id": 31, "text": "Also."}})))
        .unwrap();
    let report = core.call(10.0, |f| f["path"] == "/v1/node/requests/62").await.expect("the prompt's report");
    assert_eq!(report["body"]["status"], "failed", "{report}");
    let end = core.seen(0, 20.0, |f| f["path"] == "/v1/node/runs/31" && body_of(f)["status"].is_string()).await;
    let end = end.unwrap_or_else(|| panic!("run 31 never ended:\n{}", node.log_text()));
    assert_eq!(end["body"]["status"], "done", "its own end, not failed for the post: {end}");
}

/// A post longer than a pipe holds goes into a run's input whole (written as the keeper reads it), not as a
/// part and then all of it again.
#[tokio::test]
async fn a_long_post_reaches_a_run_whole() {
    let dir = Scratch::new("longpost");
    let (mut core, node, ctl, folder) = run_node(&dir, STANDIN).await;
    ctl.send(Ctl::Send(
        json!({"t": "command", "id": 81, "kind": "agent.wake", "params": wake_of(33, &folder, "One.")}),
    ))
    .unwrap();
    core.call(10.0, |f| f["path"] == "/v1/node/runs/33" && body_of(f)["activity"].is_string())
        .await
        .unwrap_or_else(|| panic!("run 33 isn't working:\n{}", node.log_text()));
    let long = "x".repeat(200_000);
    ctl.send(Ctl::Send(json!({"t": "command", "id": 82, "kind": "agent.wake", "params": wake_of(34, &folder, &long)})))
        .unwrap();
    let report = core.call(10.0, |f| f["path"] == "/v1/node/requests/82").await.expect("the wake's report");
    assert_eq!(report["body"]["result"]["into_run"], 33, "{report}");
    let end = core.call(15.0, |f| f["path"] == "/v1/node/runs/33" && body_of(f)["status"].is_string()).await;
    end.unwrap_or_else(|| panic!("run 33 never ended:\n{}", node.log_text()));
    let input = std::fs::read_to_string(dir.path("bin/input")).unwrap();
    let lines: Vec<&str> = input.lines().collect();
    assert_eq!(lines.len(), 2, "two lines, the second whole");
    let second: Value = serde_json::from_str(lines[1]).expect("the long line is whole JSON");
    assert_eq!(second["message"]["content"].as_str().map(str::len), Some(200_000));
}

/// A wake waiting for the agent's run to end doesn't start another if that run is stopped meanwhile: a
/// stop means no more of it. And one wake sent twice starts one run.
#[tokio::test]
async fn a_stop_while_a_wake_waits_stands_and_a_wake_sent_twice_starts_once() {
    let dir = Scratch::new("waitstop");
    let (mut core, node, ctl, folder) = run_node(&dir, LINGERS).await;
    ctl.send(Ctl::Send(
        json!({"t": "command", "id": 91, "kind": "agent.wake", "params": wake_of(41, &folder, "One.")}),
    ))
    .unwrap();
    core.call(10.0, |f| f["path"] == "/v1/node/runs/41" && body_of(f)["activity"].is_string())
        .await
        .unwrap_or_else(|| panic!("run 41 isn't working:\n{}", node.log_text()));
    tokio::time::sleep(Duration::from_millis(300)).await; // its turn's over; it lingers 2 s
    ctl.send(Ctl::Send(
        json!({"t": "command", "id": 92, "kind": "agent.wake", "params": wake_of(42, &folder, "Two.")}),
    ))
    .unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    ctl.send(Ctl::Send(json!({"t": "command", "id": 93, "kind": "agent.stop", "params": {"handle": "scene"}})))
        .unwrap();
    let report = core.call(25.0, |f| f["path"] == "/v1/node/requests/92").await.expect("the second wake's report");
    assert_eq!(report["body"]["status"], "failed", "it didn't start: {report}\n{}", node.log_text());
    let input = std::fs::read_to_string(dir.path("bin/input")).unwrap();
    assert!(!input.contains("Two."), "{input}");

    let dir = Scratch::new("waketwice");
    let (mut core, node, ctl, folder) = run_node(&dir, LINGERS).await;
    let wake = json!({"t": "command", "id": 95, "kind": "agent.wake", "params": wake_of(45, &folder, "Once.")});
    ctl.send(Ctl::Send(wake.clone())).unwrap();
    ctl.send(Ctl::Send(
        json!({"t": "command", "id": 96, "kind": "agent.wake", "params": wake_of(45, &folder, "Once.")}),
    ))
    .unwrap();
    let second = core.call(10.0, |f| f["path"] == "/v1/node/requests/96").await.expect("the second's report");
    assert_eq!(second["body"]["status"], "done", "{second}\n{}", node.log_text());
    assert!(second["body"]["result"]["into_run"].is_null(), "not into its own run: {second}");
    let end = core.call(15.0, |f| f["path"] == "/v1/node/runs/45" && body_of(f)["status"].is_string()).await;
    assert_eq!(end.expect("run 45's end")["body"]["status"], "done");
    let input = std::fs::read_to_string(dir.path("bin/input")).unwrap();
    assert_eq!(input.lines().count(), 1, "one run, one prompt: {input}");
}

/// A stand-in extension preparing runs slowly (1.5 s each, as rota and github can while they fetch their
/// vault items from core): it notes when it started and finished each, and gives the run `KEY`.
const SLOW_PREPARE_SCRIPT: &str = r#"
import json, os, sys, time
here = os.path.dirname(os.path.abspath(__file__))
for line in sys.stdin:
    m = json.loads(line)
    meth, p, i = m.get("method"), m.get("params") or {}, m.get("id")
    out = lambda r: (sys.stdout.write(json.dumps({"jsonrpc": "2.0", "id": i, "result": r}) + "\n"), sys.stdout.flush())
    if meth == "initialize":
        out({"protocol": "PROTOCOL_TYPED", "id": "rota", "version": "0.1.0"})
    elif meth == "session.prepare":
        started = time.time()
        time.sleep(1.5)
        open(os.path.join(here, "prepared"), "a").write(json.dumps([started, time.time()]) + "\n")
        out({"env": {"KEY": "from-" + os.path.basename(os.path.dirname(here))}})
    elif meth == "shutdown":
        out({})
        break
    elif i is not None:
        sys.stdout.write(json.dumps({"jsonrpc": "2.0", "id": i, "error": {"code": -32601, "message": "no " + str(meth)}}) + "\n")
        sys.stdout.flush()
"#;

/// Notes its environment and answers its prompt, then ends as its input closes.
const ENV_ONCE: &str = r#"#!/bin/sh
env > "$(dirname "$0")/env"
while IFS= read -r line; do
  echo '{"type":"result","is_error":false,"result":"Done.","total_cost_usd":0.01}'
done
"#;

/// Two extensions that prepare runs are asked at once, so a run's start waits on the slower of them rather
/// than on both in turn (wakes took up to 16 s on the Mac, 9 Oct), and the run has what each gave it.
/// A node taking agents' runs with the stand-in `claude` `script` and stand-in extensions that prepare each
/// run in `secs` seconds (`(id, the variable it gives)`), once they're running: core, the node, its control
/// and the agent's folder.
async fn run_node_with_prepare(
    dir: &Scratch,
    script: &str,
    exts: &[(&str, &str)],
    secs: f64,
) -> (Mock, Node, tokio::sync::mpsc::UnboundedSender<Ctl>, PathBuf) {
    let folder = dir.path("scene");
    std::fs::create_dir_all(&folder).unwrap();
    let claude = dir.path("bin/claude");
    std::fs::create_dir_all(claude.parent().unwrap()).unwrap();
    std::fs::write(&claude, script).unwrap();
    std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).unwrap();
    for (id, key) in exts {
        let root = dir.path(&format!("ext/{id}/0.1.0"));
        std::fs::create_dir_all(&root).unwrap();
        let manifest =
            ROTA_MANIFEST.replace("fakerota", id).replace("rota.py", "prepare.py").replace("FAKE_ACCOUNT", key);
        std::fs::write(root.join("extension.toml"), manifest).unwrap();
        let prepare =
            SLOW_PREPARE_SCRIPT.replace("KEY", key).replace("time.sleep(1.5)", &format!("time.sleep({secs})"));
        std::fs::write(root.join("prepare.py"), prepare).unwrap();
    }
    let ids: Vec<String> = exts.iter().map(|(id, _)| format!("{id:?}")).collect();
    let config = dir.path("agent.toml");
    std::fs::write(
        &config,
        format!("extensions = [{}]\nextensions_dir = \"{}\"\n", ids.join(", "), dir.path("ext").display()),
    )
    .unwrap();
    let allow = dir.path("node-allow.toml");
    std::fs::write(&allow, "").unwrap();
    let agents = dir.path("agents");
    std::fs::create_dir_all(&agents).unwrap();
    std::fs::write(agents.join("scene.token"), "scene-token\n").unwrap();
    let claude_json = dir.path("claude.json");
    std::fs::write(&claude_json, "{}").unwrap();
    let (state, sdk) = (dir.path("state"), dir.path("sdk"));
    std::fs::create_dir_all(&state).unwrap();
    std::fs::create_dir_all(&sdk).unwrap();
    let python = ["/nix/store/xahxrjs30p3mw0a42bqg9ikgkikskw8m-python3-3.14.8/bin/python3", "/usr/bin/python3", "/opt/homebrew/bin/python3", "/usr/local/bin/python3"]
        .into_iter()
        .map(std::path::Path::new)
        .find(|p| p.exists())
        .expect("a python3 for the stand-in extensions");

    let mut core = Mock::start(Opts::default()).await;
    let node = Node::start_with_env(
        dir,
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
            "--extensions",
            "--config",
            config.to_str().unwrap(),
        ],
        &[("POINTMAN_AGENT_STATE", &state), ("POINTMAN_EXTENSIONS_PYTHON", python), ("POINTMAN_EXTENSIONS_SDK", &sdk)],
    );
    let (_, _, _, ctl) = core.hello(5.0).await.expect("hello");
    let n = exts.len();
    core.wait(15.0, |e| match e {
        mock::Event::Frame { frame, .. }
            if frame["t"] == "update"
                && frame["extensions"]
                    .as_array()
                    .is_some_and(|x| x.len() == n && x.iter().all(|e| e["state"] == "running")) =>
        {
            Some(())
        }
        _ => None,
    })
    .await
    .unwrap_or_else(|| panic!("the stand-in extensions never ran:\n{}", node.log_text()));
    (core, node, ctl, folder)
}

#[tokio::test]
async fn the_extensions_preparing_a_run_are_asked_at_once() {
    let dir = Scratch::new("runs-prepare");
    let (mut core, node, ctl, folder) =
        run_node_with_prepare(&dir, ENV_ONCE, &[("slowa", "A_TOKEN"), ("slowb", "B_TOKEN")], 1.5).await;
    let claude = dir.path("bin/claude");

    ctl.send(Ctl::Send(json!({"t": "command", "id": 91, "kind": "agent.wake",
                              "params": wake_of(12, &folder.to_string_lossy(), "You are @scene. Relight the loft.")})))
        .unwrap();
    let end = core
        .call(20.0, |f| f["path"] == "/v1/node/runs/12" && body_of(f)["status"].is_string())
        .await
        .unwrap_or_else(|| panic!("run 12 never ended:\n{}", node.log_text()));
    assert_eq!(body_of(&end)["status"], "done", "{end}");

    let times = |id: &str| -> (f64, f64) {
        let got = std::fs::read_to_string(dir.path(&format!("ext/{id}/0.1.0/prepared"))).unwrap();
        let [a, b]: [f64; 2] = serde_json::from_str(got.lines().next().unwrap()).unwrap();
        (a, b)
    };
    let (a, b) = (times("slowa"), times("slowb"));
    assert!(a.0 < b.1 && b.0 < a.1, "each was asked while the other prepared: {a:?} {b:?}");
    let env = std::fs::read_to_string(claude.parent().unwrap().join("env")).unwrap();
    assert!(env.lines().any(|l| l == "A_TOKEN=from-slowa") && env.lines().any(|l| l == "B_TOKEN=from-slowb"), "{env}");
    let log = node.log_text();
    assert!(log.contains("slowa took 1.") && log.contains("s to prepare run 12"), "{log}");
    // and the wake, slow for it, says where its time went
    assert!(log.contains("agent.wake: @scene took 1.") && log.contains("s starting its run"), "{log}");
}

/// A stand-in claude whose account is out of usage, as sr-nixos's runs were (thread 11406): rejected, and
/// Claude Code's words.
const STANDIN_OUT: &str = r#"#!/bin/sh
IFS= read -r line
echo '{"type":"rate_limit_event","rate_limit_info":{"status":"rejected","resetsAt":2107836000,"rateLimitType":"seven_day"}}'
echo "{\"type\":\"result\",\"is_error\":true,\"result\":\"You've hit your org's monthly spend limit · your weekly limit resets Oct 17, 8am (Europe/Rome)\"}"
while IFS= read -r l; do :; done
"#;

/// A run that stops at its account's limit (and has nowhere else to go) fails with the limit: the harness, when it
/// resets and its words, for core to say in the thread (limits.rs, unheard.py).
#[tokio::test]
async fn a_run_whose_account_is_out_of_usage_says_until_when() {
    let dir = Scratch::new("runs-out");
    let (mut core, node, ctl, folder) = run_node(&dir, STANDIN_OUT).await;
    ctl.send(Ctl::Send(json!({"t": "command", "id": 95, "kind": "agent.wake",
                              "params": wake_of(14, &folder, "You are @scene. Relight the loft.")})))
        .unwrap();
    let end = core
        .call(20.0, |f| f["path"] == "/v1/node/runs/14" && body_of(f)["status"].is_string())
        .await
        .unwrap_or_else(|| panic!("run 14 never ended:\n{}", node.log_text()));
    let said = "You've hit your org's monthly spend limit · your weekly limit resets Oct 17, 8am (Europe/Rome)";
    assert_eq!(body_of(&end)["status"], "failed", "{end}");
    assert_eq!(body_of(&end)["error"], said);
    assert_eq!(body_of(&end)["limit"], json!({"harness": "claude", "resets_at": 2107836000, "message": said}));
}
