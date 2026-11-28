//! Agent profiles on the node (AP1, MB-399; profiles.rs): an extension with an `[agent]` table. A wake
//! from core names the agent's profile, and its persona goes after core's prompt and before the
//! behaviours, its skills folder readable and its rules in the run's tools; another agent's run has none of
//! it (patchbay, thread 7431 [13068]). A profile this node lacks leaves the run to go ahead without it, and
//! node health says so. A spawn from a profile this node lacks fails before anything is made. The extensions
//! are in the scratch folder (the mock's agent.toml), and no allowlist names them (649 [12181]).

// Unix only for now: these drive the node through its Unix socket, signals and sh stand-ins (MB-359).
#![cfg(unix)]

mod mock;

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use mock::{Ctl, Mock, Node, Opts, Scratch, TOKEN};
use serde_json::{json, Value};

/// A stand-in `claude -p`: notes its arguments and what it's told, and ends its turn at once.
const STANDIN: &str = r#"#!/bin/sh
printf '%s\n' "$@" > "$(dirname "$0")/args-$$"
while IFS= read -r line; do
  printf '%s\n' "$line" >> "$(dirname "$0")/input"
  echo '{"type":"result","is_error":false,"result":"Done.","total_cost_usd":0}'
done
"#;

/// The loupe profile's package: AGENT.md with frontmatter, and a skill in skills/.
fn loupe(root: &Path) {
    std::fs::create_dir_all(root.join("skills")).unwrap();
    std::fs::write(
        root.join("extension.toml"),
        "[extension]\nid = \"loupe\"\nname = \"Loupe\"\nversion = \"0.3.0\"\npublisher = \"pointman-ai\"\n\
         summary = \"A designer.\"\n\n[agent]\npersona = \"AGENT.md\"\nharnesses = [\"claude\"]\n\
         description = \"Designs things.\"\n\n[dependencies]\nopendesign = { version = \">=0.1,<1\" }\n\n\
         [permissions]\nrules = [\"Bash(xcodebuild:*)\"]\n",
    )
    .unwrap();
    std::fs::write(root.join("AGENT.md"), "---\nname: loupe\n---\n\n# Loupe\n\nYou design.\n").unwrap();
    std::fs::write(root.join("skills/review.md"), "Review a design.").unwrap();
}

fn karpathy(root: &Path) {
    std::fs::create_dir_all(root).unwrap();
    std::fs::write(
        root.join("extension.toml"),
        "[extension]\nid = \"karpathy\"\nversion = \"0.1.0\"\n\n[behavior]\nskill = \"SKILL.md\"\n",
    )
    .unwrap();
    std::fs::write(root.join("SKILL.md"), "---\nname: karpathy\n---\nThink first.\n").unwrap();
}

/// Where a test node's extensions are: its scratch folder's, as the mock's agent.toml says.
fn extensions(dir: &Scratch) -> PathBuf {
    dir.path("extensions")
}

/// The extensions' state folder under `home`, whose `enabled.json` `pointman remove` turns one off in.
fn ext_state(home: &Path) -> PathBuf {
    let agent = if cfg!(target_os = "macos") {
        "Library/Application Support/message-board/agent"
    } else {
        ".local/state/message-board/agent"
    };
    home.join(agent).join("extensions")
}

fn body_of(f: &Value) -> Value {
    f["body"].clone()
}

#[tokio::test]
async fn a_woken_run_has_its_persona_before_its_behaviours_and_goes_ahead_without_a_missing_one() {
    let dir = Scratch::new("pwake");
    let home = dir.path("home");
    let folder = home.join("agents/ux2");
    std::fs::create_dir_all(&folder).unwrap();
    loupe(&extensions(&dir).join("loupe/0.3.0"));
    karpathy(&extensions(&dir).join("karpathy/0.1.0"));
    let claude = dir.path("bin/claude");
    std::fs::create_dir_all(claude.parent().unwrap()).unwrap();
    std::fs::write(&claude, STANDIN).unwrap();
    std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).unwrap();
    let allow = dir.path("node-allow.toml");
    std::fs::write(&allow, "").unwrap();
    let agents = dir.path("agents");
    std::fs::create_dir_all(&agents).unwrap();
    for h in ["ux2", "ux3"] {
        std::fs::write(agents.join(format!("{h}.token")), format!("{h}-token\n")).unwrap();
    }
    let claude_json = dir.path("claude.json");
    std::fs::write(&claude_json, "{}").unwrap();
    let tools = dir.path("tools"); // no harnesses for health to find: nothing real runs
    std::fs::create_dir_all(&tools).unwrap();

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
            "--reports",
            "--health-tools",
            tools.to_str().unwrap(),
            "--machine",
            "studio",
        ],
        &[("HOME", home.as_path())],
    );
    let (_, _, _, ctl) = core.hello(5.0).await.expect("hello");

    let wake = |run: i64, handle: &str, profile: &str| {
        json!({"run_id": run, "handle": handle, "channel": 9, "folder": folder.to_string_lossy(), "harness": "claude",
               "mcp": "board", "permission_mode": "auto", "resident": false,
               "session": {"id": format!("3b64a1c2-0d4e-4f5a-8b6c-7d8e9f0a1b{run:02}"), "how": "new"},
               "prompt": format!("You are @{handle}. Design it."), "profile": profile})
    };
    // core says which of its optional dependencies aren't set up for it (AP4, MB-402)
    let mut first = wake(5, "ux2", "loupe");
    first["missing"] = json!([{"id": "opendesign", "why": "makes the designs",
                               "how": "ask an owner to run `pointman add opendesign`"}]);
    // and the workspace's notes for it (AP6, MB-404), between the persona and that line
    first["notes"] = json!("Ship on Fridays.");
    ctl.send(Ctl::Send(json!({"t": "command", "id": 71, "kind": "agent.wake", "params": first}))).unwrap();
    let report = core.seen(0, 10.0, |f| f["path"] == "/v1/node/requests/71").await.expect("the wake's report");
    assert_eq!(report["body"]["status"], "done", "{report}\n{}", node.log_text());
    let end = core.seen(0, 10.0, |f| f["path"] == "/v1/node/runs/5" && body_of(f)["status"].is_string()).await;
    assert_eq!(body_of(&end.expect("its end"))["status"], "done");

    let skills = extensions(&dir).join("loupe/0.3.0/skills");
    let bin = claude.parent().unwrap();
    let input = std::fs::read_to_string(bin.join("input")).unwrap();
    let said: Vec<Value> = input.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(
        said[0]["message"]["content"],
        format!(
            "You are @ux2. Design it.\n\n# Loupe\n\nYou design.\n\n(Your skills are in {}: read one when a task needs \
             it.)\n\n\n# Notes from your workspace\n\nShip on Fridays.\n\n\n(Optional extensions your profile has that aren't set up for you: opendesign (makes the designs): \
             ask an owner to run `pointman add opendesign`.)\n\n\nThink first.\n",
            skills.display()
        )
    );
    // each run's arguments, the newest last
    let args_of = || -> Vec<Vec<String>> {
        let mut files: Vec<PathBuf> = std::fs::read_dir(bin)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.file_name().unwrap().to_string_lossy().starts_with("args-"))
            .collect();
        files.sort_by_key(|p| std::fs::metadata(p).unwrap().modified().unwrap());
        files.iter().map(|p| std::fs::read_to_string(p).unwrap().lines().map(String::from).collect()).collect()
    };
    let args = args_of().pop().unwrap();
    assert!(args.contains(&format!("--add-dir={}", skills.display())), "{args:?}");
    // its rules: in its own run's tools
    assert!(args.iter().any(|a| a.starts_with("--allowedTools") && a.contains("Bash(xcodebuild:*)")), "{args:?}");

    // a profile this node hasn't got: the run goes ahead with core's prompt and the behaviours
    ctl.send(Ctl::Send(json!({"t": "command", "id": 72, "kind": "agent.wake", "params": wake(6, "ux3", "gone")})))
        .unwrap();
    let report = core.seen(0, 10.0, |f| f["path"] == "/v1/node/requests/72").await.expect("the wake's report");
    assert_eq!(report["body"]["status"], "done", "{report}");
    let end = core.seen(0, 10.0, |f| f["path"] == "/v1/node/runs/6" && body_of(f)["status"].is_string()).await;
    assert_eq!(body_of(&end.expect("its end"))["status"], "done");
    let input = std::fs::read_to_string(bin.join("input")).unwrap();
    let last: Value = serde_json::from_str(input.lines().last().unwrap()).unwrap();
    assert_eq!(last["message"]["content"], "You are @ux3. Design it.\n\nThink first.\n");
    assert!(node.log_text().contains("@ux3 goes ahead without its profile: gone isn't installed"));
    // and none of loupe's: its rules and skills are only loupe's agents', though it's installed here
    let args = args_of().pop().unwrap();
    assert!(!args.iter().any(|a| a.contains("Bash(xcodebuild:*)") || a.contains("loupe")), "{args:?}");

    // and node health says so, beside the profile it has
    ctl.send(Ctl::Send(json!({"t": "command", "id": 91, "kind": "health.check", "params": {}}))).unwrap();
    let done = core.seen(0, 30.0, |f| f["path"] == "/v1/node/requests/91").await.expect("the check's report");
    let parts = body_of(&done)["result"]["parts"].as_array().unwrap().clone();
    let part = |id: &str| parts.iter().find(|p| p["id"] == id).cloned().unwrap_or_else(|| panic!("{id}: {parts:?}"));
    let gone = part("extension/gone");
    assert_eq!((gone["kind"].clone(), gone["state"].clone()), (json!("profile"), json!("failing")));
    assert_eq!(gone["why"], "the profile of @ux3, but not installed on studio");
    let have = part("extension/loupe");
    assert_eq!(
        (have["kind"].clone(), have["state"].clone(), have["version"].clone()),
        (json!("profile"), json!("ok"), json!("0.3.0"))
    );
}

/// A scratch HOME with `~/agents`, a stand-in `claude` and the loupe profile installed; no allowlist.
fn spawn_home(tag: &str) -> Scratch {
    let dir = Scratch::new(tag);
    std::fs::create_dir_all(dir.path("agents")).unwrap();
    std::fs::create_dir_all(dir.path("bin")).unwrap();
    std::fs::write(dir.path("bin/claude"), "#!/bin/sh\n").unwrap();
    std::fs::set_permissions(dir.path("bin/claude"), std::fs::Permissions::from_mode(0o755)).unwrap();
    loupe(&extensions(&dir).join("loupe/0.3.0"));
    karpathy(&extensions(&dir).join("karpathy/0.1.0"));
    dir
}

/// A node that takes `kinds`, its harnesses only from the scratch bin/.
fn spawn_node(dir: &Scratch, core: &Mock, kinds: &str) -> Node {
    let claude = dir.path("bin/claude");
    Node::start_with_env(
        dir,
        &core.url(),
        TOKEN,
        &["--kinds", kinds, "--claude-bin", claude.to_str().unwrap()],
        &[("HOME", dir.0.as_path()), ("POINTMAN_HARNESSES_IN", &dir.path("bin"))],
    )
}

#[tokio::test]
async fn a_spawn_from_a_profile_needs_it_here_and_says_which_it_lacks() {
    let dir = spawn_home("pspawn");
    let mut core = Mock::start(Opts::default()).await;
    let node = spawn_node(&dir, &core, "spawn,despawn,rename_agent");
    let (_, hello, _, ctl) = core.hello(5.0).await.expect("hello");
    // a node that spawns says it runs profiles, so core spawns from them here
    assert!(hello["kinds"].as_array().unwrap().contains(&json!("agent.profile")), "{hello}");
    let send = |id: i64, params: Value| {
        ctl.send(Ctl::Send(json!({"t": "command", "id": id, "kind": "spawn", "params": params, "machine": "testnode"})))
            .unwrap()
    };
    let ended = |id: i64| {
        let path = format!("/v1/node/requests/{id}");
        let core = &core;
        async move { core.seen(0, 10.0, |f| f["method"] == "PATCH" && f["path"] == path.as_str()).await }
    };

    // not installed, and a behaviour, not a profile: refused before the folder or the token
    for (id, profile, why) in
        [(51, "gone", "gone isn't installed"), (52, "karpathy", "karpathy isn't an agent profile")]
    {
        send(id, json!({"handle": "ux2", "harness": "claude", "dir": "~/agents/ux2", "profile": profile}));
        let f = ended(id).await.unwrap_or_else(|| panic!("{id} never ended:\n{}", node.log_text()));
        assert_eq!(f["body"]["status"], "failed");
        assert_eq!(f["body"]["result"], json!({"profile_missing": profile}));
        let message = f["body"]["message"].as_str().unwrap();
        assert!(message.starts_with("@ux2's profile isn't on this machine: ") && message.contains(why), "{message}");
    }
    assert!(!dir.path("agents/ux2").exists());
    let calls: Vec<String> = core.history.lock().unwrap().iter().map(|f| f["path"].to_string()).collect();
    assert!(!calls.iter().any(|c| c.contains("/agent/spawns/")), "{calls:?}");

    // installed: spawned as ever
    send(
        53,
        json!({"handle": "ux2", "harness": "claude", "dir": "~/agents/ux2", "profile": "loupe",
                    "profile_version": "0.3.0"}),
    );
    let ready = core.seen(0, 10.0, |f| f["path"] == "/v1/node/agent/spawns/53/ready").await;
    assert!(ready.is_some(), "never ready:\n{}", node.log_text());
    assert!(dir.path("agents/ux2").is_dir());
    assert!(
        node.log_text().contains("spawn: @ux2, Claude Code in ")
            && node.log_text().contains("from profile loupe 0.3.0")
    );
}

/// `pointman remove loupe` turns it off and keeps its files: then it isn't installed, as far as a spawn goes.
#[tokio::test]
async fn a_spawn_from_a_profile_turned_off_here_is_refused() {
    let dir = spawn_home("poff");
    std::fs::create_dir_all(ext_state(&dir.0)).unwrap();
    std::fs::write(ext_state(&dir.0).join("enabled.json"), r#"{"on": [], "off": ["loupe"]}"#).unwrap();
    let mut core = Mock::start(Opts::default()).await;
    let node = spawn_node(&dir, &core, "spawn");
    let (_, _, _, ctl) = core.hello(5.0).await.expect("hello");
    ctl.send(Ctl::Send(json!({"t": "command", "id": 61, "kind": "spawn", "machine": "testnode",
                              "params": {"handle": "ux2", "dir": "~/agents/ux2", "profile": "loupe"}})))
        .unwrap();
    let f = core.seen(0, 10.0, |f| f["method"] == "PATCH" && f["path"] == "/v1/node/requests/61").await;
    let f = f.unwrap_or_else(|| panic!("never ended:\n{}", node.log_text()));
    assert_eq!(
        (f["body"]["status"].clone(), f["body"]["result"].clone()),
        (json!("failed"), json!({"profile_missing": "loupe"}))
    );
    assert!(f["body"]["message"].as_str().unwrap().contains("loupe is turned off here"), "{f}");
    assert!(!dir.path("agents/ux2").exists());
}
