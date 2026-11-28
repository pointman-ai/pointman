//! Agents spawned, renamed and despawned on the board (MB-349, spawns.rs): `spawn` makes the folder, any
//! absolute one (James, thread 649 [12181]), and writes the agent's token file where wakes read it, then
//! core's `ready` closes the job; `rename_agent` moves the token file; `despawn` removes it. HOME is a
//! scratch folder, so the node's own paths (node-allow.toml, the agents' tokens) are its defaults there.

// Unix only for now: these drive the node through its Unix socket, signals and sh stand-ins (MB-359).
#![cfg(unix)]

mod mock;

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::time::Duration;

use mock::{Ctl, Mock, Node, Opts, Scratch, TOKEN};
use serde_json::{json, Value};
use tokio::sync::mpsc::UnboundedSender;

const KINDS: &str = "spawn,despawn,rename_agent";

/// A scratch HOME with `~/agents` and a stand-in `claude`, and no allowlist.
fn home(tag: &str) -> Scratch {
    let dir = Scratch::new(tag);
    std::fs::create_dir_all(dir.path("agents")).unwrap();
    std::fs::create_dir_all(dir.path("bin")).unwrap();
    std::fs::write(dir.path("bin/claude"), "#!/bin/sh\n").unwrap();
    std::fs::set_permissions(dir.path("bin/claude"), std::fs::Permissions::from_mode(0o755)).unwrap();
    dir
}

async fn start(dir: &Scratch, claude: &Path) -> (Mock, Node, UnboundedSender<Ctl>) {
    start_with(dir, claude, &[]).await
}

/// [`start`], with more of the node's environment.
async fn start_with(dir: &Scratch, claude: &Path, env: &[(&str, &Path)]) -> (Mock, Node, UnboundedSender<Ctl>) {
    let mut core = Mock::start(Opts::default()).await;
    // harnesses only from bin/ (harnesses.rs), never this computer's own, and nothing downloaded but stand-ins
    let bin = dir.path("bin");
    let mut all: Vec<(&str, &Path)> = vec![("HOME", dir.0.as_path()), ("POINTMAN_HARNESSES_IN", &bin)];
    all.extend_from_slice(env);
    let node = Node::start_with_env(
        dir,
        &core.url(),
        TOKEN,
        &["--kinds", KINDS, "--claude-bin", claude.to_str().unwrap()],
        &all,
    );
    let (_, hello, _, ctl) = core.hello(5.0).await.expect("hello");
    // and it installs a harness a spawn needs first (harnesses.rs): core lets those through
    for k in KINDS.split(',').chain(["harness.install"]) {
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
        json!({"handle": "scout", "harness": "claude", "dir": "~/elsewhere/scout/work", "channel_id": 5,
               "spawned_by": 1, "card_id": 6}),
    );
    let ready = core.seen(0, 10.0, |f| f["path"] == "/v1/node/agent/spawns/41/ready").await;
    assert!(ready.is_some(), "never ready:\n{}", node.log_text());
    // the folder, made three levels down, where no allowlist names it
    assert!(dir.path("elsewhere/scout/work").is_dir());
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
async fn a_spawn_in_a_relative_folder_or_of_another_type_is_refused() {
    let dir = home("refuse");
    let (core, node, ctl) = start(&dir, &dir.path("bin/claude")).await;

    // not an absolute folder: refused, and no folder_not_allowed for core to ask a person about
    send(&ctl, 42, "spawn", json!({"handle": "scout", "harness": "claude", "dir": "elsewhere/x"}));
    let f = core.seen(0, 10.0, |f| f["method"] == "PATCH" && f["path"] == "/v1/node/requests/42").await.unwrap();
    assert_eq!(f["body"]["status"], "failed");
    assert!(f["body"]["message"].as_str().unwrap().contains("isn't an absolute path"), "{f}");
    assert!(f["body"]["result"].is_null(), "{f}");

    // a harness that isn't installed here, and can't be (nowhere to download it from): why
    send(&ctl, 45, "spawn", json!({"handle": "scout", "harness": "codex", "dir": "~/agents/scout"}));
    let (status, message) = ended(&core, 45, &node).await;
    assert_eq!(status, "failed");
    assert!(
        message.starts_with("Codex CLI couldn't be downloaded on ")
            && message.ends_with(": this node has nowhere to download it from"),
        "{message}"
    );
    send(&ctl, 48, "spawn", json!({"handle": "scout", "harness": "gemini", "dir": "~/agents/scout"}));
    let (status, message) = ended(&core, 48, &node).await;
    assert_eq!(
        (status.as_str(), message.as_str()),
        ("failed", "Gemini CLI agents don't run on nodes yet: they run claude, codex")
    );

    send(&ctl, 49, "spawn", json!({"handle": "scout", "harness": "not-here", "dir": "~/agents/scout"}));
    assert_eq!(
        ended(&core, 49, &node).await,
        ("failed".into(), "no harness called not-here here: `pm add not-here`".into())
    );

    send(&ctl, 46, "spawn", json!({"handle": "../evil", "harness": "claude", "dir": "~/agents/evil"}));
    let (status, message) = ended(&core, 46, &node).await;
    assert_eq!(status, "failed");
    assert!(message.contains("isn't a handle this node runs"), "{message}");

    // refused before the board was asked for a token, and no token file made
    assert!(!calls(&core).iter().any(|c| c.contains("/agent/spawns/")), "{:?}", calls(&core));
    assert!(!dir.path("xdg/pointman/agents").exists());
    assert!(!dir.path("agents/scout").exists() && !dir.path("agents/evil").exists());
}

#[tokio::test]
async fn a_spawn_resolves_an_installed_manifest_harness() {
    let dir = home("custom-harness");
    let ext = dir.path("extensions/toy/0.1.0");
    std::fs::create_dir_all(&ext).unwrap();
    std::fs::write(
        ext.join("extension.toml"),
        r#"[extension]
id = "toy"
name = "Toy CLI"
version = "0.1.0"
[harness]
binaries = ["toy"]
protocol = "text"
[harness.install]
from = "npm"
package = "@toy/cli"
[harness.run]
args = ["{prompt}"]
"#,
    )
    .unwrap();
    std::fs::write(dir.path("bin/toy"), "#!/bin/sh\necho toy\n").unwrap();
    std::fs::set_permissions(dir.path("bin/toy"), std::fs::Permissions::from_mode(0o755)).unwrap();
    let config = dir.path("custom.toml");
    std::fs::write(&config, format!("extensions_dir = {:?}\n", dir.path("extensions"))).unwrap();
    let (core, node, ctl) = start_with(&dir, &dir.path("bin/claude"), &[("POINTMAN_AGENT_CONFIG", &config)]).await;
    send(&ctl, 41, "spawn", json!({"handle": "scout", "harness": "toy", "dir": "~/agents/scout"}));
    assert!(
        core.seen(0, 10.0, |f| f["path"] == "/v1/node/agent/spawns/41/ready").await.is_some(),
        "never ready: {}",
        node.log_text()
    );
    assert!(dir.path("agents/scout").is_dir());
    assert_eq!(std::fs::read_to_string(dir.path("xdg/pointman/agents/scout.token")).unwrap(), "spawn-token-41");
}

#[tokio::test]
async fn a_spawn_core_turns_down_fails_saying_why() {
    let dir = home("core");
    let (core, node, ctl) = start(&dir, &dir.path("bin/claude")).await;
    // cancelled before the node asked for its token
    send(&ctl, 951, "spawn", json!({"handle": "late", "harness": "claude", "dir": "~/agents/late"}));
    assert_eq!(
        ended(&core, 951, &node).await,
        ("failed".to_string(), "the board didn't give @late a token: 400 request 951 isn't a spawn in progress".into())
    );
    assert!(!dir.path("xdg/pointman/agents/late.token").exists());
    // cancelled while it was being set up: its ready refused
    send(&ctl, 901, "spawn", json!({"handle": "later", "harness": "claude", "dir": "~/agents/later"}));
    assert_eq!(
        ended(&core, 901, &node).await,
        (
            "failed".to_string(),
            "the board didn't take @later as ready: 400 request 901 isn't a spawn in progress".into()
        )
    );
}

#[tokio::test]
async fn a_spawn_where_claude_can_t_be_installed_fails_saying_why() {
    let dir = home("noclaude");
    std::fs::remove_file(dir.path("bin/claude")).unwrap();
    let (core, node, ctl) = start(&dir, &dir.path("bin/no-claude-here")).await;
    send(&ctl, 47, "spawn", json!({"handle": "scout", "harness": "claude", "dir": "~/agents/scout"}));
    let (status, message) = ended(&core, 47, &node).await;
    assert_eq!(status, "failed");
    assert!(
        message.starts_with("Claude Code couldn't be downloaded on ")
            && message.ends_with(": this node has nowhere to download it from"),
        "{message}"
    );
    assert!(!dir.path("agents/scout").exists());
}

/// This machine as Claude Code's native builds name it (harnesses.rs, claude_platform).
fn claude_platform() -> String {
    let arch = if std::env::consts::ARCH == "aarch64" { "arm64" } else { "x64" };
    if std::env::consts::OS == "macos" {
        return format!("darwin-{arch}");
    }
    let musl = Path::new("/lib/libc.musl-x86_64.so.1").exists() || Path::new("/lib/libc.musl-aarch64.so.1").exists();
    format!("linux-{arch}{}", if musl { "-musl" } else { "" })
}

/// Anthropic's releases of Claude Code's native build, as stand-ins in `sources/claude`: 2.1.303, whose build, run
/// as `claude install latest`, puts itself in `~/.local/share/claude/versions` and links `~/.local/bin/claude` as the
/// real one does.
fn claude_release(dir: &Scratch) {
    use sha2::Digest;
    let build = "#!/bin/sh\necho \"$@\" >> \"$HOME/claude-calls\"\nmkdir -p \"$HOME/.local/share/claude/versions\" \
                 \"$HOME/.local/bin\"\ncp \"$0\" \"$HOME/.local/share/claude/versions/2.1.303\"\nln -sf \
                 \"$HOME/.local/share/claude/versions/2.1.303\" \"$HOME/.local/bin/claude\"\n";
    let base = dir.path("sources/claude");
    let at = base.join("2.1.303").join(claude_platform());
    std::fs::create_dir_all(&at).unwrap();
    std::fs::write(at.join("claude"), build).unwrap();
    let sha = format!("{:x}", sha2::Sha256::digest(build.as_bytes()));
    let manifest = json!({"version": "2.1.303", "platforms": {claude_platform(): {"checksum": sha}}});
    std::fs::write(base.join("2.1.303/manifest.json"), manifest.to_string()).unwrap();
    std::fs::write(base.join("latest"), "2.1.303\n").unwrap();
}

#[tokio::test]
async fn a_spawn_where_claude_isnt_installed_installs_it_first() {
    // James, thread 13661 [14112]: a new machine needs nothing installed first; the spawn installs its harness
    let dir = home("installclaude");
    std::fs::remove_file(dir.path("bin/claude")).unwrap();
    claude_release(&dir);
    let sources = dir.path("sources");
    let (core, node, ctl) =
        start_with(&dir, &dir.path("bin/no-claude-here"), &[("POINTMAN_HARNESS_SOURCES", &sources)]).await;
    send(&ctl, 49, "spawn", json!({"handle": "scout", "harness": "claude", "dir": "~/agents/scout"}));
    let ready = core.seen(0, 20.0, |f| f["path"] == "/v1/node/agent/spawns/49/ready").await;
    assert!(ready.is_some(), "never ready:\n{}", node.log_text());
    // Anthropic's installer ran here, in this home, and its claude is where it puts it
    assert_eq!(std::fs::read_to_string(dir.path("claude-calls")).unwrap(), "install latest\n");
    let link = dir.path(".local/bin/claude");
    assert!(std::fs::symlink_metadata(&link).unwrap().file_type().is_symlink());
    assert!(dir.path("agents/scout").is_dir());
    let log = node.log_text();
    assert!(
        log.contains("Claude Code 2.1.303 installed on ") && log.contains("installed for an agent that runs on it"),
        "{log}"
    );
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
    // a person's tap on Needs you (#board-eng [7940]): each folder an absolute one (James, thread 649 [12181]), then
    // core, with the job
    let dir = home("register");
    std::fs::create_dir_all(dir.path("agents/ship")).unwrap();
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
        json!({"handles": ["shipwright", "spark", "taken", "lost"],
               "folders": {"shipwright": "~/agents/ship", "spark": "~/outside", "taken": "~/agents/ship",
                           "lost": "relative/x"}}),
    );
    let (status, message) = ended(&core, 61, &node).await;
    assert_eq!(status, "done", "{message}");
    assert!(message.starts_with("@shipwright, @spark registered on testnode: a mention wakes them here"), "{message}");
    assert!(message.contains("@lost: the folder relative/x isn't an absolute path"), "{message}");
    assert!(message.contains("@taken: the board refused it (403: job 61 doesn't register @taken)"), "{message}");
    assert!(dir.path("outside").is_dir(), "made, as a wake would");
    // core heard of shipwright, spark and taken, each with the job and its folder as the job named it
    let puts: Vec<Value> = core
        .history
        .lock()
        .unwrap()
        .iter()
        .filter(|f| f["method"] == "PUT" && f["path"].as_str().unwrap_or("").starts_with("/v1/node/agents/"))
        .cloned()
        .collect();
    let paths: Vec<&str> = puts.iter().map(|f| f["path"].as_str().unwrap()).collect();
    assert_eq!(
        paths,
        [
            "/v1/node/agents/shipwright/registration",
            "/v1/node/agents/spark/registration",
            "/v1/node/agents/taken/registration"
        ]
    );
    assert_eq!(puts[0]["body"], json!({"job": 61, "machine": "testnode", "folder": "~/agents/ship"}));
}
