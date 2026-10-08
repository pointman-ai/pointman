//! Resident sessions over the node's socket, against a live herdr (docs/dev/sessions.md). Only
//! ever in the node's own test session, `pointman-node-test`: it's stopped first, so the node starts it
//! headless, and stopped at the end, also when a test fails. Ignored by default (they start a
//! herdr server):
//!
//! ```text
//! cargo test --test sessions_live -- --ignored --nocapture --test-threads 1
//! MB_NODE_REAL_CLAUDE=1 cargo test --test sessions_live real_claude -- --ignored --nocapture
//! ```
//!
//! The first two run a stand-in (tests/fixtures/standin_claude.rs, compiled here into a file named
//! `claude`, since herdr prompts only a process it recognises) instead of claude. The last starts a
//! real `claude` once, in a fresh temporary folder, with no MCP servers at all (no board, no
//! token), and only when MB_NODE_REAL_CLAUDE=1 says someone is watching.

mod mock;

use std::io::{BufRead, BufReader as StdBufReader, Write as _};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use pointman_herdr::{Client, PaneRead, ReadSource, SocketTarget};
use mock::{Mock, Node, Opts, Scratch, TOKEN};
use serde_json::{json, Value};

/// The CLI rules the node adds to every session's --allowedTools (wakes::cli_tools, as it builds them).
fn pointman_node_cli_tools() -> String {
    let commands = [
        "post",
        "push",
        "sync",
        "projects",
        "secrets run",
        "vault run",
        "mcp",
        "channel",
        "node list",
        "node status",
        "node restart",
        "node add",
        "node upgrade",
        "node remove",
        "machine fingerprint",
        "restart",
        "agents",
        "list",
        "status",
        "wake",
        "agent retry",
        "ext",
    ];
    commands.iter().map(|c| format!("Bash(pointman {c}:*)")).collect::<Vec<_>>().join(",")
}
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;

const SESSION: &str = "pointman-node-test";

const CONFIG: &str = r#"onboarding = false

[terminal]
default_shell = "/bin/sh"
shell_mode = "non_login"

[update]
version_check = false
manifest_check = false

[session]
resume_agents_on_restore = false
"#;

fn herdr_bin() -> Option<PathBuf> {
    if let Some(b) = std::env::var_os("MB_HERDR_BIN") {
        return Some(b.into());
    }
    let local = PathBuf::from(std::env::var_os("HOME")?).join(".local/bin/herdr");
    local.exists().then_some(local)
}

fn on_path(name: &str) -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?).map(|d| d.join(name)).find(|p| p.is_file())
}

/// The stand-in, compiled into `<dir>/bin/claude`.
fn standin(dir: &Scratch) -> PathBuf {
    let src = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/standin_claude.rs");
    let out = dir.path("bin/claude");
    std::fs::create_dir_all(out.parent().unwrap()).unwrap();
    let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let built = std::process::Command::new(rustc)
        .args(["--edition", "2021", "-O", "-o"])
        .arg(&out)
        .arg(&src)
        .status()
        .expect("rustc");
    assert!(built.success(), "compiling the stand-in");
    out
}

fn test_socket() -> PathBuf {
    let path = SocketTarget::session(SESSION).unwrap().resolve().unwrap();
    assert!(path.ends_with(format!("sessions/{SESSION}/herdr.sock")), "not the test session: {}", path.display());
    path
}

/// Stops the test session's server, if it's running (synchronous, so it works while unwinding).
fn stop_test_server() {
    let path = test_socket();
    if let Ok(mut s) = std::os::unix::net::UnixStream::connect(&path) {
        let _ = s.set_read_timeout(Some(Duration::from_secs(5)));
        let _ = s.write_all(b"{\"id\":\"pointman-node-test-stop\",\"method\":\"server.stop\",\"params\":{}}\n");
        let mut line = String::new();
        let _ = StdBufReader::new(&s).read_line(&mut line);
        for _ in 0..50 {
            if std::os::unix::net::UnixStream::connect(&path).is_err() {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

struct StopsTheServer;

impl Drop for StopsTheServer {
    fn drop(&mut self) {
        stop_test_server();
    }
}

/// One op on the node's socket.
async fn op(socket: &Path, v: Value) -> Value {
    let s = UnixStream::connect(socket).await.unwrap();
    let (r, mut w) = s.into_split();
    w.write_all(format!("{v}\n").as_bytes()).await.unwrap();
    let mut lines = BufReader::new(r).lines();
    let line = tokio::time::timeout(Duration::from_secs(60), lines.next_line()).await.unwrap().unwrap().unwrap();
    serde_json::from_str(&line).unwrap()
}

async fn status(socket: &Path, handle: &str, thread: u64) -> Value {
    op(socket, json!({"id": 1, "op": "session.status", "handle": handle, "thread": thread})).await
}

/// Polls status until it's one of `want`; the states seen on the way, with when.
async fn wait_state(socket: &Path, handle: &str, thread: u64, want: &[&str], secs: u64) -> Vec<(f64, String)> {
    let t = Instant::now();
    let mut seen: Vec<(f64, String)> = Vec::new();
    loop {
        let s = status(socket, handle, thread).await["state"].as_str().unwrap_or("?").to_string();
        if seen.last().is_none_or(|(_, last)| *last != s) {
            seen.push((t.elapsed().as_secs_f64(), s.clone()));
        }
        if want.contains(&s.as_str()) {
            return seen;
        }
        assert!(t.elapsed() < Duration::from_secs(secs), "{handle} #{thread} never got to {want:?}: {seen:?}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

async fn screen(herdr: &Client, pane: &str) -> String {
    herdr
        .pane_read(&PaneRead::new(pane, ReadSource::RecentUnwrapped).lines(60))
        .await
        .map(|r| r.text)
        .unwrap_or_default()
}

async fn screen_shows(herdr: &Client, pane: &str, what: &str) -> String {
    for _ in 0..50 {
        let s = screen(herdr, pane).await;
        if s.contains(what) {
            return s;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("pane {pane} never showed {what:?}:\n{}", screen(herdr, pane).await);
}

#[tokio::test]
#[ignore = "starts the pointman-node-test herdr session; run with --ignored"]
async fn resident_sessions_with_a_stand_in() {
    let Some(bin) = herdr_bin() else {
        eprintln!("skipped: no herdr (set MB_HERDR_BIN)");
        return;
    };
    stop_test_server(); // from nothing: the node starts it
    let _stop = StopsTheServer;
    let dir = Scratch::new("live");
    let standin = standin(&dir);
    let config = dir.path("herdr.toml");
    std::fs::write(&config, CONFIG).unwrap();
    let work = dir.path("work");
    std::fs::create_dir_all(&work).unwrap();
    let work = work.canonicalize().unwrap();
    let mut core = Mock::start(Opts::default()).await;
    let (cfg, binp) = (config.to_string_lossy().to_string(), bin.to_string_lossy().to_string());
    let extra = ["--herdr-session", SESSION, "--herdr-config", cfg.as_str(), "--herdr-bin", binp.as_str()];
    let node = Node::start(&dir, &core.url(), TOKEN, &extra);
    core.hello(5.0).await.unwrap();
    node.socket_ready().await;
    let sock = node.socket.clone();
    let argv = |more: &[&str]| -> Vec<String> {
        let mut a = vec![standin.to_string_lossy().to_string()];
        a.extend(more.iter().map(|s| s.to_string()));
        a
    };
    let start = |handle: &str, thread: u64, argv: Vec<String>| {
        json!({"id": 2, "op": "session.start", "handle": handle, "thread": thread, "folder": work, "argv": argv,
               "env": {"MB_RUN_ID": "run-77"}, "label": format!("@{handle} · #{thread} (test)")})
    };

    // 1. nothing yet; asking doesn't start herdr
    assert_eq!(op(&sock, json!({"id": 1, "op": "session.list"})).await, json!({"id": 1, "ok": true, "sessions": []}));
    assert_eq!(status(&sock, "scout", 7).await["state"], "missing");
    assert!(std::os::unix::net::UnixStream::connect(test_socket()).is_err(), "herdr was started for a question");

    // 2. Claude Code's trust dialog at start: nothing is pressed; the session is blocked, and says why
    let t = Instant::now();
    let asked = op(&sock, start("asker", 1, argv(&["--ask", "x"]))).await;
    println!(
        "start (herdr started too), trust dialog: answered {:.2} s as {}",
        t.elapsed().as_secs_f64(),
        asked["state"]
    );
    assert_eq!(
        (asked["state"].clone(), asked["question"].clone()),
        (json!("blocked"), json!("trust this folder")),
        "{asked}"
    );
    let herdr = Client::connect(SocketTarget::session(SESSION).unwrap()).await.unwrap();
    let asker_pane = asked["pane"].as_str().unwrap().to_string();
    screen_shows(&herdr, &asker_pane, "Yes, I trust this folder").await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert!(!screen(&herdr, &asker_pane).await.contains("standin: trusted"), "the node answered the dialog");
    assert_eq!(op(&sock, json!({"id": 1, "op": "session.stop", "handle": "asker", "thread": 1})).await["ok"], true);

    // 3. start: folder and env go through
    let t = Instant::now();
    let started = op(&sock, start("scout", 7, argv(&["first prompt, never in a log"]))).await;
    let took = t.elapsed();
    assert_eq!(started["ok"], true, "{started}");
    let pane = started["pane"].as_str().unwrap().to_string();
    let seen = wait_state(&sock, "scout", 7, &["idle"], 10).await;
    println!("start: answered {:.2} s as {}, then {seen:?}", took.as_secs_f64(), started["state"]);
    let text = screen_shows(&herdr, &pane, "standin: prompt 1: 28 chars, 1 lines").await;
    assert!(!text.contains("standin: trusted"), "{text}");
    assert!(text.contains(&format!("standin: ready in {} run=run-77", work.display())), "{text}");
    let snap = herdr.session_snapshot().await.unwrap();
    let ws = snap.workspaces.iter().find(|w| w.label == "@scout").expect("a workspace for @scout");
    let tab = snap.tabs.iter().find(|t| t.label == "@scout · #7").expect("a tab for the thread");
    assert_eq!(tab.workspace_id, ws.workspace_id);
    let p = snap.panes.iter().find(|p| p.pane_id == pane).unwrap();
    assert_eq!(p.label.as_deref(), Some("@scout · #7 (test)"));

    // 3. already open: nothing new
    let again = op(&sock, start("scout", 7, argv(&[]))).await;
    assert_eq!((again["existing"].clone(), again["pane"].clone()), (json!(true), json!(pane)), "{again}");

    // 4. another thread in the same workspace; another agent in its own
    let t = Instant::now();
    let s8 = op(&sock, start("scout", 8, argv(&[]))).await;
    println!("start (herdr already up, no first prompt): {:.2} s as {}", t.elapsed().as_secs_f64(), s8["state"]);
    assert_eq!(s8["state"], "idle", "{s8}");
    let r7 = op(&sock, start("ranger", 7, argv(&[]))).await;
    assert_eq!(r7["ok"], true, "{r7}");
    let snap = herdr.session_snapshot().await.unwrap();
    let tab8 = snap.tabs.iter().find(|t| t.label == "@scout · #8").unwrap();
    assert_eq!(tab8.workspace_id, ws.workspace_id);
    assert!(snap.workspaces.iter().any(|w| w.label == "@ranger"));

    // 5. a prompt: two lines, one message (the stand-in isn't an agent herdr started: typed in)
    let prompted = op(
        &sock,
        json!({"id": 3, "op": "session.prompt", "handle": "scout", "thread": 7,
                                    "text": "hello there\nsecond line"}),
    )
    .await;
    assert_eq!(prompted["ok"], true, "{prompted}");
    println!("prompt answered as {}", prompted["state"]);
    wait_state(&sock, "scout", 7, &["idle"], 10).await;
    screen_shows(&herdr, &pane, "standin: prompt 2: 23 chars, 2 lines").await;
    // never typed: a slash command, a shell command, a memory
    for bad in ["/exit", "!rm -rf ~", "#remember"] {
        let refused =
            op(&sock, json!({"id": 3, "op": "session.prompt", "handle": "scout", "thread": 7, "text": bad})).await;
        assert!(refused["error"].as_str().unwrap().contains("can't start with"), "{refused}");
    }
    // nor into a pane herdr doesn't take for an agent: nothing is typed there
    let other = op(&sock, start("plain", 1, vec!["/bin/sleep".into(), "60".into()])).await;
    let plain_pane = other["pane"].as_str().unwrap().to_string();
    let refused =
        op(&sock, json!({"id": 3, "op": "session.prompt", "handle": "plain", "thread": 1, "text": "hello plain"}))
            .await;
    assert!(refused["error"].as_str().unwrap().contains("herdr won't prompt"), "{refused}");
    assert!(!screen(&herdr, &plain_pane).await.contains("hello plain"));
    assert_eq!(op(&sock, json!({"id": 3, "op": "session.stop", "handle": "plain", "thread": 1})).await["ok"], true);
    tokio::time::sleep(Duration::from_millis(700)).await;
    assert!(!screen(&herdr, &pane).await.contains("prompt 3:"), "a refused prompt went in");

    // 6. a restarted node finds them all, in the same panes
    let log_before = node.log_text();
    drop(node);
    let node = Node::start(&dir, &core.url(), TOKEN, &extra);
    core.hello(5.0).await.unwrap();
    node.socket_ready().await;
    let listed = op(&sock, json!({"id": 4, "op": "session.list"})).await;
    let sessions = listed["sessions"].as_array().unwrap();
    let keys: Vec<(String, u64)> =
        sessions.iter().map(|s| (s["handle"].as_str().unwrap().to_string(), s["thread"].as_u64().unwrap())).collect();
    assert_eq!(keys, [("ranger".to_string(), 7), ("scout".to_string(), 7), ("scout".to_string(), 8)], "{listed}");
    let scout7 = sessions.iter().find(|s| s["handle"] == "scout" && s["thread"] == 7).unwrap();
    assert_eq!((scout7["pane"].as_str(), scout7["state"].as_str()), (Some(pane.as_str()), Some("idle")));
    assert!(sessions.iter().all(|s| s["since"].as_f64().is_some()), "{listed}");
    for _ in 0..50 {
        if node.log_text().contains("found 3 resident session(s)") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(node.log_text().contains("found 3 resident session(s)"), "{}", node.log_text());

    // 7. stop one; the rest stay
    let t = Instant::now();
    assert_eq!(op(&sock, json!({"id": 5, "op": "session.stop", "handle": "scout", "thread": 8})).await["ok"], true);
    println!("stop: {:.2} s", t.elapsed().as_secs_f64());
    assert_eq!(status(&sock, "scout", 8).await["state"], "missing");
    assert_eq!(status(&sock, "scout", 7).await["state"], "idle");

    // 8. a session whose program ended is `exited`, and starts again in its own pane
    op(&sock, json!({"id": 6, "op": "session.prompt", "handle": "ranger", "thread": 7, "text": "exit"})).await;
    wait_state(&sock, "ranger", 7, &["exited"], 10).await;
    let refused =
        op(&sock, json!({"id": 7, "op": "session.prompt", "handle": "ranger", "thread": 7, "text": "x"})).await;
    assert!(refused["error"].as_str().unwrap().contains("exited"), "{refused}");
    let restarted = op(&sock, start("ranger", 7, argv(&[]))).await;
    assert_eq!((restarted["pane"].clone(), restarted.get("existing")), (r7["pane"].clone(), None), "{restarted}");
    assert_eq!(restarted["state"], "idle");

    // 9. nothing there: a clear answer
    let none = op(&sock, json!({"id": 8, "op": "session.prompt", "handle": "nobody", "thread": 1, "text": "x"})).await;
    assert_eq!(none["error"], "no session for @nobody #1");

    // 10. stop everything: the workspaces go too
    for (h, th) in [("scout", 7), ("ranger", 7)] {
        assert_eq!(op(&sock, json!({"id": 9, "op": "session.stop", "handle": h, "thread": th})).await["ok"], true);
    }
    assert_eq!(op(&sock, json!({"id": 10, "op": "session.list"})).await["sessions"], json!([]));
    let snap = herdr.session_snapshot().await.unwrap();
    assert!(!snap.workspaces.iter().any(|w| w.label == "@scout" || w.label == "@ranger"));

    // 11. the logs say who and where, never argv, env or a prompt
    let log = log_before + &node.log_text();
    assert!(log.contains("session @scout #7 started in pane"), "{log}");
    assert!(log.contains("asks \"trust this folder\" at start; the node doesn't answer it"), "{log}");
    for secret in ["first prompt", "never in a log", "run-77", "MB_RUN_ID", "hello there", "second line", "/bin/claude"]
    {
        assert!(!log.contains(secret), "{secret:?} is in the node's log:\n{log}");
    }
    assert_eq!(std::fs::read_dir(dir.path("launch")).unwrap().count(), 0, "launch files left behind");
}

/// One real `claude`, supervised: started in a fresh temporary folder with no MCP servers (no
/// board, no token), a trivial first prompt, a second one through `session.prompt`, then stopped.
#[tokio::test]
#[ignore = "starts a real claude; needs MB_NODE_REAL_CLAUDE=1 and someone watching"]
async fn real_claude_starts_answers_twice_and_stops() {
    if std::env::var("MB_NODE_REAL_CLAUDE").as_deref() != Ok("1") {
        eprintln!("skipped: set MB_NODE_REAL_CLAUDE=1 to start a real claude in pointman-node-test");
        return;
    }
    let Some(bin) = herdr_bin() else { panic!("no herdr") };
    let claude = std::env::var_os("MB_NODE_CLAUDE")
        .map(PathBuf::from)
        .or_else(|| Some(PathBuf::from("/opt/homebrew/bin/claude")).filter(|p| p.exists()))
        .or_else(|| on_path("claude"))
        .expect("claude");
    stop_test_server();
    let _stop = StopsTheServer;
    let dir = Scratch::new("claude");
    let config = dir.path("herdr.toml");
    std::fs::write(&config, CONFIG).unwrap();
    let folder = std::env::temp_dir().join(format!("mbn-claude-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let folder = folder.canonicalize().unwrap();
    let no_servers = dir.path("no-mcp-servers.json");
    std::fs::write(&no_servers, r#"{"mcpServers": {}}"#).unwrap();
    let mut core = Mock::start(Opts::default()).await;
    let (cfg, binp) = (config.to_string_lossy().to_string(), bin.to_string_lossy().to_string());
    let node = Node::start(
        &dir,
        &core.url(),
        TOKEN,
        &["--herdr-session", SESSION, "--herdr-config", cfg.as_str(), "--herdr-bin", binp.as_str()],
    );
    core.hello(5.0).await.unwrap();
    node.socket_ready().await;
    let sock = node.socket.clone();

    // the prompt first: --mcp-config takes several values and would swallow it
    let argv = json!([claude, "reply with the word ok", "--strict-mcp-config", "--mcp-config", no_servers]);
    let t = Instant::now();
    let started = op(
        &sock,
        json!({"id": 1, "op": "session.start", "handle": "mbtest", "thread": 1,
                                   "folder": folder, "argv": argv, "env": {}, "label": "@mbtest · #1"}),
    )
    .await;
    let answered = t.elapsed();
    assert_eq!(started["ok"], true, "{started}");
    let pane = started["pane"].as_str().unwrap().to_string();
    let seen = wait_state(&sock, "mbtest", 1, &["idle"], 120).await;
    let to_idle = t.elapsed();
    println!(
        "real claude: session.start answered in {:.2} s as {}; idle {:.2} s after start; states {seen:?}",
        answered.as_secs_f64(),
        started["state"],
        to_idle.as_secs_f64()
    );
    let herdr = Client::connect(SocketTarget::session(SESSION).unwrap()).await.unwrap();
    let agent = herdr.agent_get(&pane).await.unwrap();
    println!(
        "herdr: agent {:?} named {:?}, session id reported: {}",
        agent.agent,
        agent.name,
        agent.agent_session.is_some()
    );

    let t = Instant::now();
    let prompted = op(
        &sock,
        json!({"id": 2, "op": "session.prompt", "handle": "mbtest", "thread": 1,
                                    "text": "now reply with the word two"}),
    )
    .await;
    assert_eq!(prompted["ok"], true, "{prompted}");
    let seen = wait_state(&sock, "mbtest", 1, &["idle"], 120).await;
    println!(
        "real claude: session.prompt answered as {}; idle {:.2} s after it; states {seen:?}",
        prompted["state"],
        t.elapsed().as_secs_f64()
    );
    let text = screen(&herdr, &pane).await;
    assert!(text.contains("two"), "{text}");

    let t = Instant::now();
    assert_eq!(op(&sock, json!({"id": 3, "op": "session.stop", "handle": "mbtest", "thread": 1})).await["ok"], true);
    println!("real claude: stopped in {:.2} s", t.elapsed().as_secs_f64());
    assert_eq!(status(&sock, "mbtest", 1).await["state"], "missing");
    let log = node.log_text();
    assert!(!log.contains("reply with the word"), "a prompt in the log:\n{log}");
    // the node's own session lines only (its debug log also has every herdr call)
    let ours: Vec<&str> = log.lines().filter(|l| l.contains("pointman_node::sessions")).collect();
    println!("node log (sessions):\n{}", ours.join("\n"));
    let _ = std::fs::remove_dir_all(&folder);
}

/// The PATCH body core got for a request, or a run.
async fn patched(core: &mut Mock, path: &str) -> Value {
    // from the history: a run's PATCH can come before its request's
    let f = core.seen(0, 20.0, |f| f["method"] == "PATCH" && f["path"] == path).await;
    f.unwrap_or_else(|| panic!("no PATCH {path}"))["body"].clone()
}

/// Core waking resident agents (sessions.md, "Next"): agent.wake / agent.prompt / agent.stop
/// through the stream, checked against the node's allowlist, argv built by the node, runs and
/// sessions reported. The stand-in plays claude (`--claude-bin`).
#[tokio::test]
#[ignore = "starts the pointman-node-test herdr session; run with --ignored"]
async fn core_wakes_resident_agents_through_the_node() {
    let Some(bin) = herdr_bin() else {
        eprintln!("skipped: no herdr (set MB_HERDR_BIN)");
        return;
    };
    stop_test_server();
    let _stop = StopsTheServer;
    let dir = Scratch::new("wakes");
    let standin = standin(&dir);
    let config = dir.path("herdr.toml");
    std::fs::write(&config, CONFIG).unwrap();
    let base = dir.0.canonicalize().unwrap();
    // an allowed root with the agent's folder, a folder outside it, and a link out of the root
    let root = base.join("agents");
    let scout = root.join("scout");
    std::fs::create_dir_all(&scout).unwrap();
    std::fs::create_dir_all(base.join("elsewhere")).unwrap();
    std::os::unix::fs::symlink(base.join("elsewhere"), root.join("escape")).unwrap();
    std::fs::write(scout.join(".mcp.json"), r#"{"mcpServers": {"proj": {"command": "p"}}}"#).unwrap();
    // the agent's board tokens: its token file wins over its project's entry (never real ones)
    let claude_json = base.join("claude.json");
    std::fs::write(
        &claude_json,
        json!({"projects": {scout.to_string_lossy(): {"mcpServers": {
            "message-board": {"type": "http", "url": "http://x/mcp", "headers": {"Authorization": "Bearer project-tok"}},
            "local-one": {"type": "stdio", "command": "x"}}}}})
        .to_string(),
    )
    .unwrap();
    std::fs::create_dir_all(base.join("tokens")).unwrap();
    std::fs::write(base.join("tokens/scout.token"), "scout-tok-0123456789\n").unwrap();
    let allow_file = base.join("node-allow.toml"); // not there yet: everything is refused

    let mut core = Mock::start(Opts::default()).await;
    let s = |p: &Path| p.to_string_lossy().to_string();
    let (cfg, binp, sb, cj, ad, af) =
        (s(&config), s(&bin), s(&standin), s(&claude_json), s(&base.join("tokens")), s(&allow_file));
    let extra = [
        "--herdr-session",
        SESSION,
        "--herdr-config",
        cfg.as_str(),
        "--herdr-bin",
        binp.as_str(),
        "--kinds",
        "node_ping,agent.wake,agent.prompt,agent.stop",
        "--machine",
        "studio",
        "--claude-bin",
        sb.as_str(),
        "--claude-json",
        cj.as_str(),
        "--agents-dir",
        ad.as_str(),
        "--allow-file",
        af.as_str(),
        "--wake-poll-ms",
        "150",
    ];
    let node = Node::start(&dir, &core.url(), TOKEN, &extra);
    let (_, hello, _, ctl) = core.hello(5.0).await.unwrap();
    assert_eq!(hello["kinds"], json!(["node_ping", "agent.wake", "agent.prompt", "agent.stop"]));
    node.socket_ready().await;
    let sock = node.socket.clone();
    let sid = "3b64a1c2-0d4e-4f5a-8b6c-7d8e9f0a1b2c";
    let wake = |run: i64, thread: u64, folder: &Path, how: &str, prompt: &str| {
        json!({"run_id": run, "handle": "scout", "thread": thread, "folder": folder, "client": "claude",
               "model": null, "mcp": "board", "permission_mode": "auto", "allowed_tools": ["mcp__message-board"],
               "session": {"id": sid, "how": how}, "prompt": prompt})
    };
    let send = |id: i64, kind: &str, params: Value, machine: &str| {
        ctl.send(mock::Ctl::Send(json!({"t": "command", "id": id, "kind": kind, "params": params, "machine": machine})))
            .unwrap()
    };

    // 1. no allowlist: refused, and the run fails with the reason
    send(10, "agent.wake", wake(100, 42, &scout, "new", "You are @scout"), "studio");
    let r = patched(&mut core, "/v1/node/requests/10").await;
    assert_eq!(r["status"], "failed");
    assert!(r["message"].as_str().unwrap().contains("allows no folders"), "{r}");
    let run = patched(&mut core, "/v1/node/runs/100").await;
    assert_eq!((run["status"].clone(), run["error"].clone()), (json!("failed"), r["message"].clone()));

    // 2. pointman allow adds the root
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_pointman"))
        .args(["allow", "--folder", &s(&root), "--allow-file", &af])
        .output()
        .unwrap();
    assert!(out.status.success() && String::from_utf8_lossy(&out.stdout).contains(&s(&root)));

    // 3. refused, each with why; nothing starts
    let refusals: Vec<(i64, Value, &str, &str)> = vec![
        (11, wake(101, 42, &base.join("elsewhere"), "new", "x"), "studio", "isn't inside a folder this node allows"),
        (12, wake(102, 42, &root.join("escape"), "new", "x"), "studio", "resolves to"),
        (
            13,
            {
                let mut p = wake(103, 42, &scout, "new", "x");
                p["client"] = json!("codex");
                p
            },
            "studio",
            "codex",
        ),
        (
            14,
            {
                let mut p = wake(104, 42, &scout, "new", "x");
                p["permission_mode"] = json!("bypassPermissions");
                p
            },
            "studio",
            "permission mode",
        ),
        (
            15,
            {
                let mut p = wake(105, 42, &scout, "new", "x");
                p["allowed_tools"] = json!(["Bash(rm -rf /)"]);
                p
            },
            "studio",
            "isn't a tool name",
        ),
        (
            16,
            {
                let mut p = wake(106, 42, &scout, "new", "x");
                p["session"] = json!({"id": "nope", "how": "new"});
                p
            },
            "studio",
            "UUID",
        ),
        (
            17,
            {
                let mut p = wake(107, 42, &scout, "new", "x");
                p["model"] = json!("--dangerously-skip-permissions");
                p
            },
            "studio",
            "model",
        ),
        (18, wake(108, 42, &scout, "new", "x"), "laptop", "for machine laptop"),
    ];
    for (id, params, machine, why) in refusals {
        let run_id = params["run_id"].as_i64().unwrap();
        send(id, "agent.wake", params, machine);
        let r = patched(&mut core, &format!("/v1/node/requests/{id}")).await;
        assert_eq!(r["status"], "failed", "{id}: {r}");
        assert!(r["message"].as_str().unwrap().contains(why), "{id}: {r}");
        assert_eq!(patched(&mut core, &format!("/v1/node/runs/{run_id}")).await["status"], "failed");
    }
    assert_eq!(op(&sock, json!({"id": 1, "op": "session.list"})).await["sessions"], json!([]), "nothing started");

    // 4. an allowed wake: argv built by the node, the board through its relay as the agent
    let prompt = "You are @scout on the Message Board. Reply to [1].";
    let t = Instant::now();
    send(20, "agent.wake", wake(120, 42, &scout, "new", prompt), "studio");
    let r = patched(&mut core, "/v1/node/requests/20").await;
    assert_eq!(r["status"], "done", "{r}");
    println!("agent.wake answered in {:.2} s (herdr started too)", t.elapsed().as_secs_f64());
    let run = patched(&mut core, "/v1/node/runs/120").await;
    assert_eq!(run, json!({"status": "done"}));
    println!("run done {:.2} s after the wake", t.elapsed().as_secs_f64());
    let launch: Value =
        serde_json::from_str(&std::fs::read_to_string(scout.join(".standin-launch.json")).unwrap()).unwrap();
    let argv: Vec<String> = serde_json::from_value(launch["argv"].clone()).unwrap();
    let mcp_file = argv[argv.iter().position(|a| a == "--mcp-config").unwrap() + 1].clone();
    assert_eq!(
        argv,
        [
            s(&standin),
            prompt.into(),
            "--permission-mode".into(),
            "auto".into(),
            "--name".into(),
            "board @scout thread 42".into(),
            format!("--allowedTools=mcp__message-board,{}", pointman_node_cli_tools()),
            "--strict-mcp-config".into(),
            "--mcp-config".into(),
            mcp_file.clone(),
            "--session-id".into(),
            sid.into()
        ]
    );
    assert_eq!(launch["run"], "120");
    let path = launch["path"].as_str().unwrap();
    assert!(path.contains("/.local/bin:") && path.contains("/opt/homebrew/bin"), "{path}");
    assert_eq!(std::fs::metadata(&mcp_file).unwrap().permissions().mode() & 0o777, 0o600);
    let mcp: Value = serde_json::from_str(&std::fs::read_to_string(&mcp_file).unwrap()).unwrap();
    let mut names: Vec<String> = mcp["mcpServers"].as_object().unwrap().keys().cloned().collect();
    names.sort();
    assert_eq!(names, ["local-one", "message-board", "proj"]);
    assert_eq!(
        mcp["mcpServers"]["message-board"],
        json!({"type": "stdio", "command": env!("CARGO_BIN_EXE_pointman"), "args": ["mcp", "--socket", sock],
               "env": {"MB_TOKEN": "scout-tok-0123456789", "MB_SESSION": sid, "MB_MACHINE": "studio"}})
    );

    // 5. the sessions go to core (a core without the endpoint answers 404: carried on past)
    let said = core
        .seen(0, 10.0, |f| {
            f["path"] == "/v1/node/agent/resident"
                && f["body"]["sessions"]
                    .as_array()
                    .is_some_and(|a| a.iter().any(|x| x["handle"] == "scout" && x["state"] == "idle"))
        })
        .await
        .expect("a resident report");
    assert_eq!(said["method"], "POST");
    assert_eq!(said["body"]["machine"], "studio");
    let one = &said["body"]["sessions"][0];
    assert_eq!((one["thread"].clone(), one["session_id"].clone()), (json!(42), json!(sid)), "{said}");
    assert!(one["since"].as_f64().is_some() && one["state_since"].as_f64().is_some(), "{said}");

    // 6. agent.prompt into the open session: typed, its run done once it's idle again
    let herdr = Client::connect(SocketTarget::session(SESSION).unwrap()).await.unwrap();
    let text = "New on the Message Board for you: [9] reply from @james in thread 42.";
    send(21, "agent.prompt", json!({"run_id": 121, "handle": "scout", "thread": 42, "text": text}), "studio");
    assert_eq!(patched(&mut core, "/v1/node/requests/21").await["status"], "done");
    assert_eq!(patched(&mut core, "/v1/node/runs/121").await, json!({"status": "done"}));
    let pane = status(&sock, "scout", 42).await["pane"].as_str().unwrap().to_string();
    screen_shows(&herdr, &pane, &format!("standin: prompt 2: {} chars, 1 lines", text.len())).await;

    // a prompt Claude Code would take as a slash command: refused, its run failed
    send(29, "agent.prompt", json!({"run_id": 129, "handle": "scout", "thread": 42, "text": "/clear"}), "studio");
    assert!(patched(&mut core, "/v1/node/requests/29").await["message"].as_str().unwrap().contains("can't start with"));
    assert_eq!(patched(&mut core, "/v1/node/runs/129").await["status"], "failed");

    // 7. a wake for an open session, and a prompt for none: refused, their runs failed
    send(22, "agent.wake", wake(122, 42, &scout, "resume", "x"), "studio");
    assert!(patched(&mut core, "/v1/node/requests/22").await["message"].as_str().unwrap().contains("already open"));
    assert_eq!(patched(&mut core, "/v1/node/runs/122").await["status"], "failed");
    send(23, "agent.prompt", json!({"run_id": 123, "handle": "scout", "thread": 99, "text": "x"}), "studio");
    assert_eq!(patched(&mut core, "/v1/node/requests/23").await["message"], "no session for @scout #99");
    assert_eq!(patched(&mut core, "/v1/node/runs/123").await["error"], "no session for @scout #99");

    // 8. agent.stop puts it away; core hears it's gone
    let mark = core.history.lock().unwrap().len();
    send(24, "agent.stop", json!({"handle": "scout", "thread": 42}), "studio");
    assert_eq!(patched(&mut core, "/v1/node/requests/24").await["status"], "done");
    assert_eq!(status(&sock, "scout", 42).await["state"], "missing");
    core.seen(mark, 10.0, |f| f["path"] == "/v1/node/agent/resident" && f["body"]["sessions"] == json!([]))
        .await
        .expect("a report without it");

    // 9. resumed: --resume with the same id
    send(25, "agent.wake", wake(125, 42, &scout, "resume", prompt), "studio");
    assert_eq!(patched(&mut core, "/v1/node/requests/25").await["status"], "done");
    let launch: Value =
        serde_json::from_str(&std::fs::read_to_string(scout.join(".standin-launch.json")).unwrap()).unwrap();
    let argv: Vec<String> = serde_json::from_value(launch["argv"].clone()).unwrap();
    assert!(argv.windows(2).any(|w| w[0] == "--resume" && w[1] == sid) && !argv.contains(&"--session-id".to_string()));
    assert_eq!(patched(&mut core, "/v1/node/runs/125").await["status"], "done");

    // a folder where Claude Code asks whether to trust it: the node answers nothing, the wake fails
    // saying why, and the session is put away
    let asker = root.join("asker");
    std::fs::create_dir_all(&asker).unwrap();
    std::fs::write(asker.join(".standin-ask"), "").unwrap();
    std::fs::write(
        &claude_json,
        json!({"projects": {asker.to_string_lossy(): {"mcpServers": {"message-board": {"type": "http",
               "url": "http://x/mcp", "headers": {"Authorization": "Bearer project-tok"}}}}}})
        .to_string(),
    )
    .unwrap();
    send(30, "agent.wake", wake(130, 50, &asker, "new", prompt), "studio");
    let r = patched(&mut core, "/v1/node/requests/30").await;
    assert_eq!(r["status"], "failed", "{r}");
    assert!(r["message"].as_str().unwrap().contains("asked \"trust this folder\" at start"), "{r}");
    assert_eq!(patched(&mut core, "/v1/node/runs/130").await["status"], "failed");
    assert_eq!(status(&sock, "scout", 50).await["state"], "missing");

    // 10. a session that closes before it works: its run fails
    send(26, "agent.wake", wake(126, 43, &scout, "new", "die"), "studio");
    let r = patched(&mut core, "/v1/node/requests/26").await;
    assert_eq!(r["status"], "failed", "{r}");
    let run = patched(&mut core, "/v1/node/runs/126").await;
    assert_eq!(run["status"], "failed");
    assert!(run["error"].as_str().unwrap().contains("closed"), "{run}");

    send(27, "agent.stop", json!({"handle": "scout", "thread": 42}), "studio");
    patched(&mut core, "/v1/node/requests/27").await;
    send(28, "agent.stop", json!({"handle": "scout", "thread": 43}), "studio");
    patched(&mut core, "/v1/node/requests/28").await;

    // 11. the log: who, where and why, never a prompt, a token or argv
    let log = node.log_text();
    assert!(log.contains("core doesn't take resident sessions' states yet (404)"), "{log}");
    assert_eq!(log.matches("(404)").count(), 1, "said once");
    for secret in [
        "You are @scout",
        "Reply to [1]",
        "New on the Message Board",
        "scout-tok-0123456789",
        "project-tok",
        "--permission-mode",
        "--mcp-config",
    ] {
        assert!(!log.contains(secret), "{secret:?} is in the node's log:\n{log}");
    }
}
