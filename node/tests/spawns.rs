//! Agents spawned, renamed and despawned on the board (MB-349, spawns.rs): `spawn` makes the folder
//! inside a root node-allow.toml allows and writes the agent's token file where wakes read it, then
//! core's `ready` closes the job; `rename_agent` moves the token file; `despawn` removes it. HOME is a
//! scratch folder, so the node's own paths (node-allow.toml, the agents' tokens) are its defaults there.

mod mock;

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::time::Duration;

use mock::{Ctl, Mock, Node, Opts, Scratch, TOKEN};
use serde_json::{json, Value};
use tokio::sync::mpsc::UnboundedSender;

const KINDS: &str = "spawn,despawn,rename_agent";

/// A scratch HOME with `~/agents` allowed and a stand-in `claude`.
fn home(tag: &str) -> Scratch {
    let dir = Scratch::new(tag);
    std::fs::create_dir_all(dir.path("agents")).unwrap();
    let conf = dir.path("xdg/pointman");
    std::fs::create_dir_all(&conf).unwrap();
    let root = dir.path("agents").canonicalize().unwrap();
    std::fs::write(conf.join("node-allow.toml"), format!("folders = [{:?}]\n", root.to_string_lossy())).unwrap();
    std::fs::create_dir_all(dir.path("bin")).unwrap();
    std::fs::write(dir.path("bin/claude"), "#!/bin/sh\n").unwrap();
    std::fs::set_permissions(dir.path("bin/claude"), std::fs::Permissions::from_mode(0o755)).unwrap();
    dir
}

async fn start(dir: &Scratch, claude: &Path) -> (Mock, Node, UnboundedSender<Ctl>) {
    let mut core = Mock::start(Opts::default()).await;
    let node = Node::start_with_env(
        dir,
        &core.url(),
        TOKEN,
        &["--kinds", KINDS, "--claude-bin", claude.to_str().unwrap()],
        // clients only from bin/ (clients.rs), never this computer's own
        &[("HOME", dir.0.as_path()), ("POINTMAN_CLIENTS_IN", &dir.path("bin"))],
    );
    let (_, hello, _, ctl) = core.hello(5.0).await.expect("hello");
    for k in KINDS.split(',') {
        assert!(hello["kinds"].as_array().unwrap().contains(&json!(k)), "{hello}");
    }
    (core, node, ctl)
}

fn send(ctl: &UnboundedSender<Ctl>, id: i64, kind: &str, params: Value) {
    ctl.send(Ctl::Send(json!({"t": "command", "id": id, "kind": kind, "params": params, "machine": "testnode"})))
        .unwrap();
}

/// The job's end as the node reported it: (status, message).
async fn ended(core: &Mock, id: i64, node: &Node) -> (String, String) {
    let path = format!("/v1/node/requests/{id}");
    let f = core.seen(0, 10.0, |f| f["method"] == "PATCH" && f["path"] == path.as_str()).await;
    let f = f.unwrap_or_else(|| panic!("job {id} never ended:\n{}", node.log_text()));
    (f["body"]["status"].as_str().unwrap().to_string(), f["body"]["message"].as_str().unwrap().to_string())
}

/// The paths of the calls core has had, in order.
fn calls(core: &Mock) -> Vec<String> {
    core.history.lock().unwrap().iter().map(|f| format!("{} {}", f["method"], f["path"]).replace('"', "")).collect()
}

fn mode(p: &Path) -> u32 {
    std::fs::metadata(p).unwrap().permissions().mode() & 0o777
}

#[tokio::test]
async fn a_spawn_makes_its_folder_and_token_file_and_core_closes_it() {
    let dir = home("spawn");
    let (core, node, ctl) = start(&dir, &dir.path("bin/claude")).await;
    send(
        &ctl,
        41,
        "spawn",
        json!({"handle": "scout", "type": "claude", "dir": "~/agents/scout/work", "thread_id": 5, "channel_id": 1,
               "spawned_by": 1, "card_id": 6}),
    );
    let ready = core.seen(0, 10.0, |f| f["path"] == "/v1/node/agent/spawns/41/ready").await;
    assert!(ready.is_some(), "never ready:\n{}", node.log_text());
    // the folder, made two levels down, inside the allowed root
    assert!(dir.path("agents/scout/work").is_dir());
    // the token, where wakes read it: owner-only, in an owner-only folder
    let agents = dir.path("xdg/pointman/agents");
    assert_eq!(std::fs::read_to_string(agents.join("scout.token")).unwrap(), "spawn-token-41");
    assert_eq!((mode(&agents.join("scout.token")), mode(&agents)), (0o600, 0o700));
    let got = calls(&core);
    let token = got.iter().position(|c| c == "POST /v1/node/agent/spawns/41/token").expect("asked for the token");
    let ready = got.iter().position(|c| c == "POST /v1/node/agent/spawns/41/ready").unwrap();
    assert!(token < ready, "{got:?}");
    // ready closed the job in core: the node doesn't report over it
    tokio::time::sleep(Duration::from_millis(800)).await;
    assert!(!calls(&core).contains(&"PATCH /v1/node/requests/41".to_string()), "{:?}", calls(&core));
    assert!(node.log_text().contains("closed by core: @scout is ready"), "{}", node.log_text());
    // the token never reaches the log
    assert!(!node.log_text().contains("spawn-token-41"));
}

#[tokio::test]
async fn a_spawn_outside_the_allowed_folders_or_of_another_type_is_refused() {
    let dir = home("refuse");
    std::fs::create_dir_all(dir.path("outside")).unwrap();
    std::os::unix::fs::symlink(dir.path("outside"), dir.path("agents/link")).unwrap();
    let (core, node, ctl) = start(&dir, &dir.path("bin/claude")).await;

    send(&ctl, 42, "spawn", json!({"handle": "scout", "type": "claude", "dir": "~/elsewhere/x"}));
    let (status, message) = ended(&core, 42, &node).await;
    assert_eq!(status, "failed");
    assert!(message.contains("isn't inside a folder this node allows"), "{message}");
    assert!(message.contains("pointman allow --folder ~/elsewhere/x"), "{message}");
    assert!(!dir.path("elsewhere").exists());

    // a symlink in the root that leads out of it
    send(&ctl, 43, "spawn", json!({"handle": "scout", "type": "claude", "dir": "~/agents/link/x"}));
    let (status, message) = ended(&core, 43, &node).await;
    assert_eq!(status, "failed");
    assert!(message.contains("resolves to"), "{message}");
    assert!(!dir.path("outside/x").exists());

    // climbing out below what exists
    send(&ctl, 44, "spawn", json!({"handle": "scout", "dir": "~/agents/new/../../outside/y"}));
    let (status, message) = ended(&core, 44, &node).await;
    assert_eq!(status, "failed");
    assert!(message.contains("climbs out"), "{message}");
    assert!(!dir.path("outside/y").exists() && !dir.path("agents/new").exists());

    // a client that isn't installed here: what installs it
    send(&ctl, 45, "spawn", json!({"handle": "scout", "type": "codex", "dir": "~/agents/scout"}));
    let (status, message) = ended(&core, 45, &node).await;
    assert_eq!(status, "failed");
    assert!(
        message.starts_with("Codex CLI isn't installed on ") && message.contains("`pm add codex --nodes "),
        "{message}"
    );
    send(&ctl, 48, "spawn", json!({"handle": "scout", "type": "gemini", "dir": "~/agents/scout"}));
    let (status, message) = ended(&core, 48, &node).await;
    assert_eq!(
        (status.as_str(), message.as_str()),
        ("failed", "Gemini CLI agents don't run on nodes yet: they run claude, codex")
    );

    send(&ctl, 46, "spawn", json!({"handle": "../evil", "type": "claude", "dir": "~/agents/evil"}));
    let (status, message) = ended(&core, 46, &node).await;
    assert_eq!(status, "failed");
    assert!(message.contains("isn't a handle this node runs"), "{message}");

    // refused before the board was asked for a token, and no token file made
    assert!(!calls(&core).iter().any(|c| c.contains("/agent/spawns/")), "{:?}", calls(&core));
    assert!(!dir.path("xdg/pointman/agents").exists());
    assert!(!dir.path("agents/scout").exists() && !dir.path("agents/evil").exists());
}

#[tokio::test]
async fn a_spawn_core_turns_down_fails_saying_why() {
    let dir = home("core");
    let (core, node, ctl) = start(&dir, &dir.path("bin/claude")).await;
    // cancelled before the node asked for its token
    send(&ctl, 951, "spawn", json!({"handle": "late", "type": "claude", "dir": "~/agents/late"}));
    assert_eq!(
        ended(&core, 951, &node).await,
        ("failed".to_string(), "the board didn't give @late a token: 400 request 951 isn't a spawn in progress".into())
    );
    assert!(!dir.path("xdg/pointman/agents/late.token").exists());
    // cancelled while it was being set up: its ready refused
    send(&ctl, 901, "spawn", json!({"handle": "later", "type": "claude", "dir": "~/agents/later"}));
    assert_eq!(
        ended(&core, 901, &node).await,
        (
            "failed".to_string(),
            "the board didn't take @later as ready: 400 request 901 isn't a spawn in progress".into()
        )
    );
}

#[tokio::test]
async fn a_spawn_where_claude_isnt_installed_is_refused() {
    let dir = home("noclaude");
    std::fs::remove_file(dir.path("bin/claude")).unwrap();
    let (core, node, ctl) = start(&dir, &dir.path("bin/no-claude-here")).await;
    send(&ctl, 47, "spawn", json!({"handle": "scout", "type": "claude", "dir": "~/agents/scout"}));
    let (status, message) = ended(&core, 47, &node).await;
    assert_eq!(status, "failed");
    assert!(
        message.starts_with("Claude Code isn't installed on ") && message.contains("`pm add claude --nodes "),
        "{message}"
    );
    assert!(!dir.path("agents/scout").exists());
}

#[tokio::test]
async fn a_rename_moves_the_token_file_and_a_despawn_removes_it() {
    let dir = home("rename");
    let agents = dir.path("xdg/pointman/agents");
    std::fs::create_dir_all(&agents).unwrap();
    std::fs::write(agents.join("old.token"), "tok-old").unwrap();
    std::fs::write(agents.join("one.token"), "tok-one").unwrap();
    std::fs::write(agents.join("two.token"), "tok-two").unwrap();
    // the node's state folder is its socket's: the scratch folder, so its MCP configs are in agents-mcp/
    let mcp = dir.path("agents-mcp");
    std::fs::create_dir_all(&mcp).unwrap();
    for f in ["old.json", "old-x.json", "fresh.json"] {
        std::fs::write(mcp.join(f), "{}").unwrap();
    }
    std::fs::create_dir_all(dir.path("agents/fresh")).unwrap();
    std::fs::write(dir.path("agents/fresh/notes.md"), "kept").unwrap();
    let (core, node, ctl) = start(&dir, &dir.path("bin/claude")).await;

    send(&ctl, 51, "rename_agent", json!({"old": "old", "new": "fresh"}));
    assert_eq!(ended(&core, 51, &node).await, ("done".to_string(), "@old is @fresh on this node".to_string()));
    assert_eq!(std::fs::read_to_string(agents.join("fresh.token")).unwrap(), "tok-old");
    assert!(!agents.join("old.token").exists());
    assert!(!mcp.join("old.json").exists());
    assert!(mcp.join("old-x.json").exists() && mcp.join("fresh.json").exists());

    // never over a token file the new name has
    send(&ctl, 52, "rename_agent", json!({"old": "one", "new": "two"}));
    assert_eq!(
        ended(&core, 52, &node).await,
        ("done".to_string(), "@two already has a token file on this node, so @one's stays".to_string())
    );
    assert_eq!(std::fs::read_to_string(agents.join("two.token")).unwrap(), "tok-two");
    assert_eq!(std::fs::read_to_string(agents.join("one.token")).unwrap(), "tok-one");

    send(&ctl, 53, "rename_agent", json!({"old": "ghost", "new": "spirit"}));
    assert_eq!(ended(&core, 53, &node).await, ("done".to_string(), "no @ghost on this node".to_string()));

    send(&ctl, 54, "rename_agent", json!({"old": "one", "new": "../two"}));
    assert_eq!(ended(&core, 54, &node).await.0, "failed");
    assert!(agents.join("one.token").exists());

    send(&ctl, 55, "despawn", json!({"handle": "fresh"}));
    assert_eq!(ended(&core, 55, &node).await, ("done".to_string(), "@fresh despawned; its folder stays".to_string()));
    assert!(!agents.join("fresh.token").exists() && !mcp.join("fresh.json").exists());
    assert_eq!(std::fs::read_to_string(dir.path("agents/fresh/notes.md")).unwrap(), "kept");

    send(&ctl, 56, "despawn", json!({"handle": "ghost"}));
    assert_eq!(ended(&core, 56, &node).await, ("done".to_string(), "@ghost despawned".to_string()));
}

#[tokio::test]
async fn agents_register_checks_each_folder_here_then_asks_core() {
    // a person's tap on Needs you (#board-eng [7940]): each folder against node-allow.toml, then core, with the job
    let dir = home("register");
    std::fs::create_dir_all(dir.path("agents/ship")).unwrap();
    std::fs::create_dir_all(dir.path("outside")).unwrap();
    let mut core = Mock::start(Opts::default()).await;
    let node = Node::start_with_env(
        &dir,
        &core.url(),
        TOKEN,
        &["--kinds", "agents.register", "--machine", "testnode"],
        &[("HOME", dir.0.as_path())],
    );
    let (_, hello, _, ctl) = core.hello(5.0).await.expect("hello");
    assert!(hello["kinds"].as_array().unwrap().contains(&json!("agents.register")), "{hello}");
    send(
        &ctl,
        61,
        "agents.register",
        json!({"handles": ["shipwright", "spark", "taken"],
               "folders": {"shipwright": "~/agents/ship", "spark": "~/outside", "taken": "~/agents/ship"}}),
    );
    let (status, message) = ended(&core, 61, &node).await;
    assert_eq!(status, "done", "{message}");
    assert!(message.starts_with("@shipwright registered on testnode: a mention wakes it here"), "{message}");
    assert!(message.contains("@spark: the folder ~/outside (it resolves to"), "{message}");
    assert!(message.contains("isn't inside a folder this node allows"), "{message}");
    assert!(message.contains("@taken: the board refused it (403: job 61 doesn't register @taken)"), "{message}");
    // core heard of shipwright and taken only, each with the job and its folder as the job named it
    let puts: Vec<Value> = core
        .history
        .lock()
        .unwrap()
        .iter()
        .filter(|f| f["method"] == "PUT" && f["path"].as_str().unwrap_or("").starts_with("/v1/node/agents/"))
        .cloned()
        .collect();
    let paths: Vec<&str> = puts.iter().map(|f| f["path"].as_str().unwrap()).collect();
    assert_eq!(paths, ["/v1/node/agents/shipwright/registration", "/v1/node/agents/taken/registration"]);
    assert_eq!(puts[0]["body"], json!({"job": 61, "machine": "testnode", "folder": "~/agents/ship"}));
}
