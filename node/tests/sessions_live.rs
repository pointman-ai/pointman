//! Resident sessions over the node's socket, against a live herdr (docs/dev/sessions.md). Only
//! ever in the node's own test session, `mb-node-test`: it's stopped first, so the node starts it
//! headless, and stopped at the end, also when a test fails. Ignored by default (they start a
//! herdr server):
//!
//! ```text
//! cargo test --test sessions_live -- --ignored --nocapture --test-threads 1
//! MB_NODE_REAL_CLAUDE=1 cargo test --test sessions_live real_claude -- --ignored --nocapture
//! ```
//!
//! The first runs a stand-in (tests/fixtures/standin.py) instead of claude. The second starts a
//! real `claude` once, in a fresh temporary folder, with no MCP servers at all (no board, no
//! token), and only when MB_NODE_REAL_CLAUDE=1 says someone is watching.

mod mock;

use std::io::{BufRead, BufReader as StdBufReader, Write as _};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use mb_herdr::{Client, PaneRead, ReadSource, SocketTarget};
use mock::{Mock, Node, Opts, Scratch, TOKEN};
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;

const SESSION: &str = "mb-node-test";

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
        let _ = s.write_all(b"{\"id\":\"mb-node-test-stop\",\"method\":\"server.stop\",\"params\":{}}\n");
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
#[ignore = "starts the mb-node-test herdr session; run with --ignored"]
async fn resident_sessions_with_a_stand_in() {
    let Some(bin) = herdr_bin() else {
        eprintln!("skipped: no herdr (set MB_HERDR_BIN)");
        return;
    };
    let python = on_path("python3").expect("python3");
    let standin = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/standin.py");
    stop_test_server(); // from nothing: the node starts it
    let _stop = StopsTheServer;
    let dir = Scratch::new("live");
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
        let mut a = vec![python.to_string_lossy().to_string(), standin.to_string_lossy().to_string()];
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

    // 2. start: herdr comes up headless, the question is answered, folder and env go through
    let t = Instant::now();
    let started = op(&sock, start("scout", 7, argv(&["--ask", "first prompt, never in a log"]))).await;
    let took = t.elapsed();
    assert_eq!(started["ok"], true, "{started}");
    let pane = started["pane"].as_str().unwrap().to_string();
    let seen = wait_state(&sock, "scout", 7, &["idle"], 10).await;
    println!("start (herdr started too): answered {:.2} s as {}, then {seen:?}", took.as_secs_f64(), started["state"]);
    let herdr = Client::connect(SocketTarget::session(SESSION).unwrap()).await.unwrap();
    let text = screen_shows(&herdr, &pane, "standin: prompt 1: 28 chars, 1 lines").await;
    assert!(text.contains("standin: trusted"), "{text}");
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
    assert!(log.contains("answered Claude Code's \"trust this folder\" question"), "{log}");
    for secret in ["first prompt", "never in a log", "run-77", "MB_RUN_ID", "hello there", "second line", "standin.py"]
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
        eprintln!("skipped: set MB_NODE_REAL_CLAUDE=1 to start a real claude in mb-node-test");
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
    let ours: Vec<&str> = log.lines().filter(|l| l.contains("mb_node::sessions")).collect();
    println!("node log (sessions):\n{}", ours.join("\n"));
    let _ = std::fs::remove_dir_all(&folder);
}
