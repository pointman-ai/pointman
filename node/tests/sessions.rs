//! Resident sessions over the node's socket, each in a terminal of its own (sessions.rs, termkeep.rs; MB-461). A
//! stand-in (tests/fixtures/standin_claude.rs, compiled here into a file named `claude`) plays Claude
//! Code: it runs the hooks the node gives it, as Claude Code does, and writes what it says to `.standin-said` in its
//! folder, which the tests read. The last test starts a real `claude` once, in a fresh temporary folder, with no MCP
//! servers at all (no board, no token), and only when MB_NODE_REAL_CLAUDE=1 says someone is watching:
//!
//! ```text
//! MB_NODE_REAL_CLAUDE=1 cargo test --test sessions real_claude -- --ignored --nocapture
//! ```

// Unix only for now: these drive the node through its Unix socket, signals and sh stand-ins (MB-359).
#![cfg(unix)]

mod mock;

use std::io::Write as _;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use mock::{Ctl, Mock, Node, Opts, Scratch, TOKEN};
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;

/// The CLI rules the node adds to every session's --allowedTools (wakes::cli_tools, as it builds them).
fn pointman_node_cli_tools() -> String {
    let commands = [
        "post",
        "push",
        "projects",
        "secrets run",
        "mcp",
        "channel",
        "machine fingerprint",
        "restart",
        "agents list",
        "list",
        "status",
    ];
    commands.iter().map(|c| format!("Bash(pointman {c}:*)")).collect::<Vec<_>>().join(",")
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

/// The `--settings` the node gives a session for its hooks (hooks.rs), for sessions a test starts itself.
fn hooks_settings(sock: &Path) -> String {
    let exe = env!("CARGO_BIN_EXE_pointman");
    let command = format!("'{exe}' hook --socket '{}' SessionStart || true", sock.display());
    json!({"hooks": {"SessionStart": [{"hooks": [{"type": "command", "command": command, "timeout": 3}]}]}}).to_string()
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

async fn status(socket: &Path, handle: &str) -> Value {
    op(socket, json!({"id": 1, "op": "session.status", "agent": {"name": handle}})).await
}

/// Polls status until it's one of `want`; the states seen on the way, with when.
async fn wait_state(socket: &Path, handle: &str, want: &[&str], secs: u64) -> Vec<(f64, String)> {
    let t = Instant::now();
    let mut seen: Vec<(f64, String)> = Vec::new();
    loop {
        let s = status(socket, handle).await["state"].as_str().unwrap_or("?").to_string();
        if seen.last().is_none_or(|(_, last)| *last != s) {
            seen.push((t.elapsed().as_secs_f64(), s.clone()));
        }
        if want.contains(&s.as_str()) {
            return seen;
        }
        assert!(t.elapsed() < Duration::from_secs(secs), "{handle} never got to {want:?}: {seen:?}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// What the stand-in in `folder` has said.
fn said(folder: &Path) -> String {
    std::fs::read_to_string(folder.join(".standin-said")).unwrap_or_default()
}

async fn says(folder: &Path, what: &str) -> String {
    for _ in 0..100 {
        let s = said(folder);
        if s.contains(what) {
            return s;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("the stand-in in {} never said {what:?}:\n{}", folder.display(), said(folder));
}

/// How the stand-in in `folder` was last started.
fn launched(folder: &Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(folder.join(".standin-launch.json")).unwrap()).unwrap()
}

fn argv_of(folder: &Path) -> Vec<String> {
    serde_json::from_value(launched(folder)["argv"].clone()).unwrap()
}

/// The keepers of sessions in `dir`'s state folder that are running (their processes), as a reboot would end them.
fn keepers(dir: &Scratch) -> Vec<i32> {
    let out = std::process::Command::new("pgrep")
        .args(["-f", &format!("term-keep --dir {}", dir.path("sessions").display())])
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).lines().filter_map(|l| l.trim().parse().ok()).collect()
}

/// A reboot, as the sessions see it: every keeper (and so every session in them) gone at once.
async fn reboot(dir: &Scratch) {
    for pid in keepers(dir) {
        // SAFETY: a signal to a keeper this test's node started
        unsafe { libc::kill(pid, libc::SIGKILL) };
    }
    for _ in 0..50 {
        if keepers(dir).is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(keepers(dir).is_empty(), "keepers left after the reboot");
}

async fn log_says(node: &Node, what: &str) {
    for _ in 0..100 {
        if node.log_text().contains(what) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("the node never logged {what:?}:\n{}", node.log_text());
}

#[tokio::test]
async fn resident_sessions_in_their_own_terminals() {
    let dir = Scratch::new("own");
    let standin = standin(&dir);
    let base = dir.0.canonicalize().unwrap();
    let folder = |h: &str| {
        let f = base.join("work").join(h);
        std::fs::create_dir_all(&f).unwrap();
        f
    };
    let mut core = Mock::start(Opts::default()).await;
    // despawns too, with agents' token files in the scratch folder
    let agents = dir.path("agents").to_string_lossy().to_string();
    let extra = ["--kinds", "despawn", "--agents-dir", agents.as_str(), "--shell", "/bin/sh"];
    let node = Node::start(&dir, &core.url(), TOKEN, &extra);
    core.hello(5.0).await.unwrap();
    node.socket_ready().await;
    let sock = node.socket.clone();
    let settings = hooks_settings(&sock);
    let argv = |h: &str, more: &[&str]| -> Vec<String> {
        let mut a = vec![standin.to_string_lossy().to_string()];
        a.extend(more.iter().map(|s| s.to_string()));
        a.extend(["--settings".to_string(), settings.clone(), "--session-id".into(), format!("sid-{h}")]);
        a
    };
    let start = |handle: &str, argv: Vec<String>, f: &Path| {
        json!({"id": 2, "op": "session.start", "agent": {"name": handle}, "folder": f, "argv": argv,
               "env": {"MB_RUN_ID": "run-77"}, "label": format!("@{handle} (test)")})
    };

    // 1. nothing yet
    assert_eq!(op(&sock, json!({"id": 1, "op": "session.list"})).await, json!({"id": 1, "ok": true, "sessions": []}));
    assert_eq!(status(&sock, "scout").await["state"], "missing");

    // 2. Claude Code's trust dialog at start: nothing is pressed; the session is blocked, and says why
    let asker = folder("asker");
    let t = Instant::now();
    let asked = op(&sock, start("asker", argv("asker", &["--ask", "x"]), &asker)).await;
    println!("start, trust dialog: answered {:.2} s as {}", t.elapsed().as_secs_f64(), asked["state"]);
    assert_eq!(
        (asked["state"].clone(), asked["question"].clone()),
        (json!("blocked"), json!("trust this folder")),
        "{asked}"
    );
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert!(!said(&asker).contains("standin: trusted"), "the node answered the dialog");
    assert_eq!(op(&sock, json!({"id": 1, "op": "session.stop", "agent": {"name": "asker"}})).await["ok"], true);

    // 3. start: folder and env go through, in a keeper of its own; its hooks say it's past starting up
    let scout = folder("scout");
    let t = Instant::now();
    let started = op(&sock, start("scout", argv("scout", &["first prompt, never in a log"]), &scout)).await;
    let took = t.elapsed();
    assert_eq!((started["ok"].clone(), started["hooked"].clone()), (json!(true), json!(true)), "{started}");
    let pane = started["pane"].as_str().unwrap().to_string();
    assert!(pane.starts_with("scout-"), "{pane}");
    let seen = wait_state(&sock, "scout", &["idle"], 10).await;
    println!("start: answered {:.2} s as {}, then {seen:?}", took.as_secs_f64(), started["state"]);
    let text = says(&scout, "standin: prompt 1: 28 chars, 1 lines").await;
    assert!(text.contains(&format!("standin: ready in {} run=run-77", scout.display())), "{text}");
    assert_eq!(launched(&scout)["pane"], json!(pane), "its hooks know their pane");
    assert!(dir.path(&format!("sessions/{pane}.sock")).exists(), "its keeper's socket");

    // already open: nothing new
    let again = op(&sock, start("scout", argv("scout", &[]), &scout)).await;
    assert_eq!((again["existing"].clone(), again["pane"].clone()), (json!(true), json!(pane)), "{again}");

    // 4. another agent, in its own keeper; the board's channel question at start, which the node answers
    let ranger = folder("ranger");
    let t = Instant::now();
    let r =
        op(&sock, start("ranger", argv("ranger", &["--dangerously-load-development-channels", "server:x"]), &ranger))
            .await;
    println!("start with the channel question: {:.2} s as {}", t.elapsed().as_secs_f64(), r["state"]);
    assert_eq!(r["state"], "idle", "{r}");
    says(&ranger, "standin: channels loaded: server:x").await;
    assert_ne!(r["pane"], json!(pane));

    // 5. a prompt: two lines, one message
    let prompted =
        op(&sock, json!({"id": 3, "op": "session.prompt", "agent": {"name": "scout"}, "text": "hello there\nsecond line"}))
            .await;
    assert_eq!(prompted["ok"], true, "{prompted}");
    println!("prompt answered as {}", prompted["state"]);
    says(&scout, "standin: prompt 2: 23 chars, 2 lines").await;
    wait_state(&sock, "scout", &["idle"], 10).await;
    // never typed: a slash command, a shell command, a memory
    for bad in ["/exit", "!rm -rf ~", "#remember"] {
        let refused = op(&sock, json!({"id": 3, "op": "session.prompt", "agent": {"name": "scout"}, "text": bad})).await;
        assert!(refused["error"].as_str().unwrap().contains("can't start with"), "{refused}");
    }
    tokio::time::sleep(Duration::from_millis(700)).await;
    assert!(!said(&scout).contains("prompt 3:"), "a refused prompt went in");

    // 5b. its state is what its hooks say: blocked on a permission refuses prompts, and goes on after it
    let hook = |event: &str, more: Value| {
        let mut input = json!({"session_id": "sid-scout", "hook_event_name": event, "cwd": scout});
        for (k, v) in more.as_object().unwrap() {
            input[k] = v.clone();
        }
        let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_pointman"))
            .args(["hook", event, "--socket"])
            .arg(&sock)
            .env("POINTMAN_PANE", &pane)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(input.to_string().as_bytes()).unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success() && out.stdout.is_empty(), "a hook exits 0 and says nothing: {out:?}");
    };
    hook("UserPromptSubmit", json!({"prompt": "never sent"}));
    assert_eq!(status(&sock, "scout").await["state"], "working");
    hook("PermissionRequest", json!({"tool_name": "Bash", "tool_input": {"command": "rm -rf build"}}));
    assert_eq!(status(&sock, "scout").await["state"], "blocked", "as its hook said");
    let refused = op(&sock, json!({"id": 3, "op": "session.prompt", "agent": {"name": "scout"}, "text": "while blocked"})).await;
    assert!(refused["error"].as_str().unwrap().contains("blocked"), "{refused}");
    hook("PostToolUse", json!({"tool_name": "Bash"}));
    assert_eq!(status(&sock, "scout").await["state"], "working");
    hook("Stop", json!({}));
    assert_eq!(status(&sock, "scout").await["state"], "idle");
    let prompted =
        op(&sock, json!({"id": 3, "op": "session.prompt", "agent": {"name": "scout"}, "text": "after the hooks"})).await;
    assert_eq!(prompted["ok"], true, "{prompted}");
    says(&scout, "standin: prompt 3: 15 chars, 1 lines").await;
    wait_state(&sock, "scout", &["idle"], 10).await;
    let log = node.log_text();
    assert!(!log.contains("never sent") && !log.contains("rm -rf build"), "a prompt or a tool's input in the log");

    // 5c. its program turned bracketed paste on at start (as Claude Code does): the node's screen says so, and keeps
    // it beside the keeper for the node after it (PT-12)
    let screen = op(&sock, json!({"id": 3, "op": "session.screen", "pane": pane})).await;
    assert_eq!((screen["ok"].clone(), screen["paste"].clone()), (json!(true), json!(true)), "{screen}");
    assert!(dir.path(&format!("sessions/{pane}.paste")).exists(), "kept beside its keeper");

    // 6. a restarted node carries on with them, in the same keepers
    let log_before = node.log_text();
    drop(node);
    let node = Node::start(&dir, &core.url(), TOKEN, &extra);
    let (_, _, _, ctl) = core.hello(5.0).await.unwrap();
    node.socket_ready().await;
    log_says(&node, "2 resident session(s) carried on").await;
    let listed = op(&sock, json!({"id": 4, "op": "session.list"})).await;
    let sessions = listed["sessions"].as_array().unwrap();
    // each session's agent with both halves, its id from core's agent list (TYPES-20)
    let handles: Vec<&str> = sessions.iter().map(|s| s["agent"]["name"].as_str().unwrap()).collect();
    assert_eq!(handles, ["ranger", "scout"], "{listed}");
    let s = sessions.iter().find(|s| s["agent"]["name"] == "scout").unwrap();
    assert_eq!(s["agent"]["id"], "mem_101", "{listed}");
    assert_eq!((s["pane"].as_str(), s["state"].as_str()), (Some(pane.as_str()), Some("idle")));
    assert!(sessions.iter().all(|s| s["since"].as_f64().is_some()), "{listed}");
    // and when its state began, which a node started after the session saw first (PT-14: Chat says it, as core does)
    assert!(sessions.iter().all(|s| s["state_since"].as_f64() >= s["since"].as_f64()), "{listed}");
    // its bracketed paste too, which the keeper's output no longer has: the screen starts from what it still held
    let screen = op(&sock, json!({"id": 3, "op": "session.screen", "pane": pane})).await;
    assert_eq!(screen["paste"], true, "after a restart: {screen}");
    // still prompted, as if nothing happened
    let prompted =
        op(&sock, json!({"id": 3, "op": "session.prompt", "agent": {"name": "scout"}, "text": "after a restart"})).await;
    assert_eq!(prompted["ok"], true, "{prompted}");
    says(&scout, "standin: prompt 4: 15 chars, 1 lines").await;
    wait_state(&sock, "scout", &["idle"], 10).await;

    // 7. stop one; the other stays, and its keeper's gone
    let t = Instant::now();
    assert_eq!(op(&sock, json!({"id": 5, "op": "session.stop", "agent": {"name": "scout"}})).await["ok"], true);
    println!("stop: {:.2} s", t.elapsed().as_secs_f64());
    assert_eq!(status(&sock, "scout").await["state"], "missing");
    assert_eq!(status(&sock, "ranger").await["state"], "idle");
    for _ in 0..50 {
        if !dir.path(&format!("sessions/{pane}.sock")).exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(!dir.path(&format!("sessions/{pane}.sock")).exists(), "its keeper ended with it");
    assert!(!dir.path(&format!("sessions/{pane}.paste")).exists(), "and what was kept beside it");

    // 8. a session whose program ended is `exited`, and starts again, in a new keeper
    op(&sock, json!({"id": 6, "op": "session.prompt", "agent": {"name": "ranger"}, "text": "exit"})).await;
    wait_state(&sock, "ranger", &["exited"], 10).await;
    let refused = op(&sock, json!({"id": 7, "op": "session.prompt", "agent": {"name": "ranger"}, "text": "x"})).await;
    assert!(refused["error"].as_str().unwrap().contains("exited"), "{refused}");
    let restarted = op(&sock, start("ranger", argv("ranger", &[]), &ranger)).await;
    assert_eq!((restarted["state"].clone(), restarted.get("existing")), (json!("idle"), None), "{restarted}");
    assert_ne!(restarted["pane"], r["pane"], "{restarted}");

    // 9. nothing there: a clear answer
    let none = op(&sock, json!({"id": 8, "op": "session.prompt", "agent": {"name": "nobody"}, "text": "x"})).await;
    assert_eq!(none["error"], "no session for @nobody");

    // 10. a despawn closes the agent's session, as agent.stop does: then nothing's open, no keeper either
    let despawn = json!({"handle": "ranger"});
    ctl.send(Ctl::Send(json!({"t": "command", "id": 91, "kind": "despawn", "params": despawn, "machine": "testnode"})))
        .unwrap();
    let ended = core.seen(0, 15.0, |f| f["method"] == "PATCH" && f["path"] == "/v1/node/requests/91").await;
    let ended = ended.unwrap_or_else(|| panic!("the despawn never ended:\n{}", node.log_text()));
    assert_eq!(
        (ended["body"]["status"].as_str(), ended["body"]["message"].as_str()),
        (Some("done"), Some("@ranger despawned; its session stopped")),
        "{ended}"
    );
    assert_eq!(op(&sock, json!({"id": 10, "op": "session.list"})).await["sessions"], json!([]));
    for _ in 0..50 {
        if keepers(&dir).is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(keepers(&dir).is_empty(), "keepers left");

    // 11. the logs say who and where, never argv, env or a prompt
    let log = log_before + &node.log_text();
    assert!(log.contains("session @scout started in scout-"), "{log}");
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
        eprintln!("skipped: set MB_NODE_REAL_CLAUDE=1 to start a real claude");
        return;
    }
    let claude = std::env::var_os("MB_NODE_CLAUDE")
        .map(PathBuf::from)
        .or_else(|| Some(PathBuf::from("/opt/homebrew/bin/claude")).filter(|p| p.exists()))
        .or_else(|| on_path("claude"))
        .expect("claude");
    let dir = Scratch::new("claude");
    let folder = std::env::temp_dir().join(format!("mbn-claude-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let folder = folder.canonicalize().unwrap();
    let no_servers = dir.path("no-mcp-servers.json");
    std::fs::write(&no_servers, r#"{"mcpServers": {}}"#).unwrap();
    let mut core = Mock::start(Opts::default()).await;
    let node = Node::start(&dir, &core.url(), TOKEN, &[]);
    core.hello(5.0).await.unwrap();
    node.socket_ready().await;
    let sock = node.socket.clone();
    let settings = hooks_settings(&sock);

    // the prompt first: --mcp-config takes several values and would swallow it
    let argv = json!([
        claude,
        "reply with the word ok",
        "--strict-mcp-config",
        "--mcp-config",
        no_servers,
        "--settings",
        settings
    ]);
    let t = Instant::now();
    let started = op(
        &sock,
        json!({"id": 1, "op": "session.start", "agent": {"name": "mbtest"}, "folder": folder, "argv": argv, "env": {},
               "label": "@mbtest"}),
    )
    .await;
    let answered = t.elapsed();
    assert_eq!(started["ok"], true, "{started}");
    let seen = wait_state(&sock, "mbtest", &["idle"], 120).await;
    println!(
        "real claude: session.start answered in {:.2} s as {}; idle {:.2} s after start; states {seen:?}",
        answered.as_secs_f64(),
        started["state"],
        t.elapsed().as_secs_f64()
    );
    let t = Instant::now();
    let prompted =
        op(&sock, json!({"id": 2, "op": "session.prompt", "agent": {"name": "mbtest"}, "text": "now reply with the word two"}))
            .await;
    assert_eq!(prompted["ok"], true, "{prompted}");
    let seen = wait_state(&sock, "mbtest", &["idle"], 120).await;
    println!(
        "real claude: session.prompt answered as {}; idle {:.2} s after it; states {seen:?}",
        prompted["state"],
        t.elapsed().as_secs_f64()
    );
    let t = Instant::now();
    assert_eq!(op(&sock, json!({"id": 3, "op": "session.stop", "agent": {"name": "mbtest"}})).await["ok"], true);
    println!("real claude: stopped in {:.2} s", t.elapsed().as_secs_f64());
    assert_eq!(status(&sock, "mbtest").await["state"], "missing");
    let log = node.log_text();
    assert!(!log.contains("reply with the word"), "a prompt in the log:\n{log}");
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

/// Core waking resident agents (sessions.md): agent.wake / agent.prompt / agent.stop through the stream, checked by
/// the node, argv built by the node, runs and sessions reported; then what the node does by itself when it starts
/// again (MB-461): a session whose keeper lived through it carried on, one a reboot ended resumed from its own list,
/// one that ended on its own (`/exit`) left. The stand-in plays claude (`--claude-bin`).
#[tokio::test]
async fn core_wakes_resident_agents_through_the_node() {
    let dir = Scratch::new("wakes");
    let standin = standin(&dir);
    let base = dir.0.canonicalize().unwrap();
    // the agent's folder: any absolute one, with no allowlist to name it (James, thread 649 [12181])
    let root = base.join("agents");
    let scout = root.join("scout");
    std::fs::create_dir_all(&scout).unwrap();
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
    let allow_file = base.join("node-allow.toml"); // none: the node's own permission mode and tools

    let mut core = Mock::start(Opts::default()).await;
    let s = |p: &Path| p.to_string_lossy().to_string();
    let (sb, cj, ad, af) = (s(&standin), s(&claude_json), s(&base.join("tokens")), s(&allow_file));
    let extra = [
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
        "--shell",
        "/bin/sh",
    ];
    let node = Node::start(&dir, &core.url(), TOKEN, &extra);
    let (_, hello, _, ctl) = core.hello(5.0).await.unwrap();
    // and it installs a wake's harness first where the machine hasn't got it (harnesses.rs), which core hears
    assert_eq!(hello["kinds"], json!(["node_ping", "agent.wake", "agent.prompt", "agent.stop", "harness.install"]));
    node.socket_ready().await;
    let sock = node.socket.clone();
    let sid = "3b64a1c2-0d4e-4f5a-8b6c-7d8e9f0a1b2c";
    // `channel`: where the post that woke it is, only for the run's record
    let wake = |run: i64, channel: u64, folder: &Path, how: &str, prompt: &str| {
        json!({"run_id": run, "handle": "scout", "channel": channel, "folder": folder, "harness": "claude",
               "model": null, "mcp": "board", "permission_mode": "auto", "allowed_tools": ["mcp__message-board"],
               "session": {"id": sid, "how": how}, "prompt": prompt})
    };
    let send = |id: i64, kind: &str, params: Value, machine: &str| {
        ctl.send(mock::Ctl::Send(json!({"t": "command", "id": id, "kind": kind, "params": params, "machine": machine})))
            .unwrap()
    };

    // 1. refused, each with why, and the run fails with the reason; nothing starts
    send(10, "agent.wake", wake(100, 42, Path::new("relative/scout"), "new", "You are @scout"), "studio");
    let r = patched(&mut core, "/v1/node/requests/10").await;
    assert_eq!(r["status"], "failed");
    assert!(r["message"].as_str().unwrap().contains("isn't an absolute path"), "{r}");
    let run = patched(&mut core, "/v1/node/runs/100").await;
    assert_eq!((run["status"].clone(), run["error"].clone()), (json!("failed"), r["message"].clone()));
    let refusals: Vec<(i64, Value, &str, &str)> = vec![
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

    // 2. a wake that passes: argv built by the node, the board through its relay as the agent, and the board's
    // channel loaded as the agent, whose question at start the node answers
    let prompt = "You are @scout on the Message Board. Reply to [1].";
    let t = Instant::now();
    send(20, "agent.wake", wake(120, 42, &scout, "new", prompt), "studio");
    let r = patched(&mut core, "/v1/node/requests/20").await;
    assert_eq!(r["status"], "done", "{r}");
    println!("agent.wake answered in {:.2} s", t.elapsed().as_secs_f64());
    let run = patched(&mut core, "/v1/node/runs/120").await;
    assert_eq!(run, json!({"status": "done"}));
    println!("run done {:.2} s after the wake", t.elapsed().as_secs_f64());
    let launch = launched(&scout);
    let argv = argv_of(&scout);
    let after = |flag: &str| argv[argv.iter().position(|a| a == flag).unwrap() + 1].clone();
    let (mcp_file, settings) = (after("--mcp-config"), after("--settings"));
    assert_eq!(
        argv,
        [
            s(&standin),
            prompt.into(),
            "--permission-mode".into(),
            "auto".into(),
            "--name".into(),
            "board @scout".into(),
            format!("--allowedTools=mcp__message-board,mcp__pointman,{}", pointman_node_cli_tools()),
            "--mcp-config".into(),
            mcp_file.clone(),
            "--strict-mcp-config".into(),
            "--settings".into(),
            settings.clone(),
            "--dangerously-load-development-channels".into(),
            "server:pointman-agent-channel".into(),
            "--session-id".into(),
            sid.into()
        ]
    );
    assert_eq!(Path::new(&mcp_file), dir.path("agents-mcp/scout.json"), "one config per agent");
    let settings: Value = serde_json::from_str(&settings).unwrap();
    let mut allowed: Vec<&str> =
        settings["allowedMcpServers"].as_array().unwrap().iter().map(|a| a["serverName"].as_str().unwrap()).collect();
    allowed.sort();
    assert_eq!(allowed, ["local-one", "pointman", "pointman-agent-channel", "proj"], "{settings}");
    assert_eq!(launch["run"], "120");
    let path = launch["path"].as_str().unwrap();
    assert!(path.contains("/.local/bin:") && path.contains("/opt/homebrew/bin"), "{path}");
    assert_eq!(std::fs::metadata(&mcp_file).unwrap().permissions().mode() & 0o777, 0o600);
    let mcp: Value = serde_json::from_str(&std::fs::read_to_string(&mcp_file).unwrap()).unwrap();
    let mut names: Vec<String> = mcp["mcpServers"].as_object().unwrap().keys().cloned().collect();
    names.sort();
    assert_eq!(names, ["local-one", "pointman", "pointman-agent-channel", "proj"]);
    assert_eq!(
        mcp["mcpServers"]["pointman"],
        json!({"type": "stdio", "command": env!("CARGO_BIN_EXE_pointman"), "args": ["mcp", "--socket", sock],
               "env": {"MB_TOKEN": "scout-tok-0123456789", "MB_SESSION": sid, "MB_MACHINE": "studio"}})
    );
    assert_eq!(
        mcp["mcpServers"]["pointman-agent-channel"],
        json!({"type": "stdio", "command": env!("CARGO_BIN_EXE_pointman"),
               "args": ["channel", "--name", "pointman-agent-channel", "--socket", sock],
               "env": {"POINTMAN_BOARD_URL": core.url(), "POINTMAN_BOARD_TOKEN": "scout-tok-0123456789"}})
    );
    let text = says(&scout, "standin: channels loaded: server:pointman-agent-channel").await;
    assert!(text.contains("standin: prompt 1:") || says(&scout, "standin: prompt 1:").await.contains("prompt 1"));

    // 3. the sessions go to core, by agent (a core without the endpoint answers 404: carried on past)
    let said_core = core
        .seen(0, 10.0, |f| {
            f["path"] == "/v1/node/agent/resident"
                && f["body"]["sessions"]
                    .as_array()
                    .is_some_and(|a| a.iter().any(|x| x["handle"] == "scout" && x["state"] == "idle"))
        })
        .await
        .expect("a resident report");
    assert_eq!(said_core["method"], "POST");
    assert_eq!(said_core["body"]["machine"], "studio");
    let one = &said_core["body"]["sessions"][0];
    assert_eq!((one["handle"].clone(), one["session_id"].clone()), (json!("scout"), json!(sid)), "{said_core}");
    assert!(one["since"].as_f64().is_some() && one["state_since"].as_f64().is_some(), "{said_core}");

    // 4. agent.prompt into the agent's open session, for a post in another thread: typed, its run done once
    // it's idle again
    let text = "[9] reply from @james in #board-eng › “Bug reports” (thread 43)";
    send(21, "agent.prompt", json!({"run_id": 121, "handle": "scout", "text": text}), "studio");
    assert_eq!(patched(&mut core, "/v1/node/requests/21").await["status"], "done");
    assert_eq!(patched(&mut core, "/v1/node/runs/121").await, json!({"status": "done"}));
    says(&scout, &format!("standin: prompt 2: {} chars, 1 lines", text.chars().count())).await;

    // a prompt Claude Code would take as a slash command: refused, its run failed
    send(29, "agent.prompt", json!({"run_id": 129, "handle": "scout", "text": "/clear"}), "studio");
    assert!(patched(&mut core, "/v1/node/requests/29").await["message"].as_str().unwrap().contains("can't start with"));
    assert_eq!(patched(&mut core, "/v1/node/runs/129").await["status"], "failed");

    // 5. a wake while its session is open (whatever thread woke it), and a prompt for an agent with none:
    // refused, their runs failed
    send(22, "agent.wake", wake(122, 43, &scout, "resume", "x"), "studio");
    assert!(patched(&mut core, "/v1/node/requests/22").await["message"].as_str().unwrap().contains("already open"));
    assert_eq!(patched(&mut core, "/v1/node/runs/122").await["status"], "failed");
    send(23, "agent.prompt", json!({"run_id": 123, "handle": "ranger", "text": "x"}), "studio");
    assert_eq!(patched(&mut core, "/v1/node/requests/23").await["message"], "no session for @ranger");
    assert_eq!(patched(&mut core, "/v1/node/runs/123").await["error"], "no session for @ranger");

    // 6. the node restarts (an upgrade): the session's keeper kept it going, and the new node carries on with it,
    // resuming nothing
    let launched_at = std::fs::metadata(scout.join(".standin-launch.json")).unwrap().modified().unwrap();
    drop(node);
    let node = Node::start(&dir, &core.url(), TOKEN, &extra);
    let (_, _, _, ctl) = core.hello(5.0).await.unwrap();
    let send = |id: i64, kind: &str, params: Value, machine: &str| {
        ctl.send(mock::Ctl::Send(json!({"t": "command", "id": id, "kind": kind, "params": params, "machine": machine})))
            .unwrap()
    };
    node.socket_ready().await;
    log_says(&node, "session @scout carried on in scout-").await;
    assert_eq!(status(&sock, "scout").await["state"], "idle");
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(
        std::fs::metadata(scout.join(".standin-launch.json")).unwrap().modified().unwrap(),
        launched_at,
        "nothing started again"
    );
    send(24, "agent.prompt", json!({"run_id": 124, "handle": "scout", "text": "after an upgrade"}), "studio");
    assert_eq!(patched(&mut core, "/v1/node/runs/124").await, json!({"status": "done"}));

    // 7. a reboot: the node, its keepers and their sessions all gone at once. The node that starts after resumes
    // what ran here, from its own list (wakes.json), with no wake from core: --resume of the same id
    drop(node);
    reboot(&dir).await;
    let node = Node::start(&dir, &core.url(), TOKEN, &extra);
    let (_, _, _, ctl) = core.hello(5.0).await.unwrap();
    let send = |id: i64, kind: &str, params: Value, machine: &str| {
        ctl.send(mock::Ctl::Send(json!({"t": "command", "id": id, "kind": kind, "params": params, "machine": machine})))
            .unwrap()
    };
    node.socket_ready().await;
    log_says(&node, "session @scout resumed in scout-").await;
    wait_state(&sock, "scout", &["idle"], 15).await;
    let argv = argv_of(&scout);
    assert!(argv.windows(2).any(|w| w[0] == "--resume" && w[1] == sid), "{argv:?}");
    assert!(
        argv.contains(&"--settings".to_string()) && argv.contains(&"--dangerously-load-development-channels".into())
    );
    assert!(!argv.contains(&prompt.to_string()), "no first prompt: {argv:?}");
    send(25, "agent.prompt", json!({"run_id": 125, "handle": "scout", "text": "after a reboot"}), "studio");
    assert_eq!(patched(&mut core, "/v1/node/runs/125").await, json!({"status": "done"}));

    // 8. a session that ended on its own (`/exit`): left as it is at the next start, for its next wake
    send(26, "agent.prompt", json!({"run_id": 126, "handle": "scout", "text": "exit"}), "studio");
    wait_state(&sock, "scout", &["exited"], 10).await;
    tokio::time::sleep(Duration::from_millis(600)).await; // the waker marks it
    let kept: Value = serde_json::from_str(&std::fs::read_to_string(dir.path("wakes.json")).unwrap()).unwrap();
    let resident = kept["residents"].as_array().unwrap().iter().find(|r| r["handle"] == "scout").cloned().unwrap();
    assert_eq!(resident["running"], false, "{resident}");
    drop(node);
    reboot(&dir).await;
    let node = Node::start(&dir, &core.url(), TOKEN, &extra);
    let (_, _, _, ctl) = core.hello(5.0).await.unwrap();
    let send = |id: i64, kind: &str, params: Value, machine: &str| {
        ctl.send(mock::Ctl::Send(json!({"t": "command", "id": id, "kind": kind, "params": params, "machine": machine})))
            .unwrap()
    };
    node.socket_ready().await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(status(&sock, "scout").await["state"], "missing", "not brought back:\n{}", node.log_text());

    // 9. woken again from another thread: --resume of the same id, the channel loaded again
    send(27, "agent.wake", wake(127, 44, &scout, "resume", prompt), "studio");
    assert_eq!(patched(&mut core, "/v1/node/requests/27").await["status"], "done");
    let argv = argv_of(&scout);
    assert!(argv.windows(2).any(|w| w[0] == "--resume" && w[1] == sid) && !argv.contains(&"--session-id".to_string()));
    assert!(argv.contains(&"--dangerously-load-development-channels".to_string()));
    assert_eq!(patched(&mut core, "/v1/node/runs/127").await["status"], "done");
    send(31, "agent.stop", json!({"handle": "scout"}), "studio");
    patched(&mut core, "/v1/node/requests/31").await;
    assert_eq!(status(&sock, "scout").await["state"], "missing");

    // a resume of a session Claude Code never saved: a new one under the same id, with the wake's prompt
    std::fs::write(scout.join(".standin-unsaved"), "").unwrap();
    send(32, "agent.wake", wake(132, 45, &scout, "resume", prompt), "studio");
    let r = patched(&mut core, "/v1/node/requests/32").await;
    assert_eq!(r["status"], "done", "{r}");
    let argv = argv_of(&scout);
    assert!(argv.windows(2).any(|w| w[0] == "--session-id" && w[1] == sid) && argv[1] == prompt, "{argv:?}");
    assert_eq!(patched(&mut core, "/v1/node/runs/132").await["status"], "done");
    std::fs::remove_file(scout.join(".standin-unsaved")).unwrap();
    send(33, "agent.stop", json!({"handle": "scout"}), "studio");
    patched(&mut core, "/v1/node/requests/33").await;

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
    assert_eq!(status(&sock, "scout").await["state"], "missing");

    // 10. a session that closes before it works: its run fails
    send(34, "agent.wake", wake(134, 43, &scout, "new", "die"), "studio");
    let r = patched(&mut core, "/v1/node/requests/34").await;
    assert_eq!(r["status"], "failed", "{r}");
    let run = patched(&mut core, "/v1/node/runs/134").await;
    assert_eq!(run["status"], "failed");
    assert!(run["error"].as_str().unwrap().contains("closed"), "{run}");
    send(35, "agent.stop", json!({"handle": "scout"}), "studio");
    patched(&mut core, "/v1/node/requests/35").await;

    // 11. the log: who, where and why, never a prompt, a token or argv
    let log = node.log_text();
    for secret in [
        "You are @scout",
        "Reply to [1]",
        "reply from @james",
        "scout-tok-0123456789",
        "project-tok",
        "--permission-mode",
        "--mcp-config",
    ] {
        assert!(!log.contains(secret), "{secret:?} is in the node's log:\n{log}");
    }
}

/// A session whose shell's startup waits for input never starts its program: an rc file's question nobody here
/// answers (oh-my-zsh's 13-day "Would you like to update? [Y/n]", MB-801). Past `--session-start-secs` (60 s; 3 here,
/// after the wake's answer at `--session-settle-ms`) the node puts the session away, and its run fails saying what
/// the terminal showed, instead of reading as starting for good. The stand-in plays claude; it never runs.
#[tokio::test]
async fn a_shell_that_waits_at_startup_fails_its_run_saying_why() {
    let dir = Scratch::new("stuckrc");
    let standin = standin(&dir);
    let base = dir.0.canonicalize().unwrap();
    let scout = base.join("agents/scout");
    std::fs::create_dir_all(&scout).unwrap();
    let claude_json = base.join("claude.json");
    std::fs::write(&claude_json, "{}").unwrap();
    std::fs::create_dir_all(base.join("tokens")).unwrap();
    std::fs::write(base.join("tokens/scout.token"), "scout-tok-0123456789\n").unwrap();
    // a login shell whose startup asks first, then runs its -c line as sh would
    let shell = base.join("bin/askingsh");
    std::fs::write(
        &shell,
        "#!/bin/sh\nprintf '[oh-my-zsh] Would you like to update? [Y/n] '\nread answer\nexec /bin/sh \"$@\"\n",
    )
    .unwrap();
    std::fs::set_permissions(&shell, std::fs::Permissions::from_mode(0o755)).unwrap();

    let mut core = Mock::start(Opts::default()).await;
    let s = |p: &Path| p.to_string_lossy().to_string();
    let (sb, cj, ad, sh) = (s(&standin), s(&claude_json), s(&base.join("tokens")), s(&shell));
    let af = s(&base.join("node-allow.toml"));
    let extra = [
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
        "--shell",
        sh.as_str(),
        "--session-settle-ms",
        "1000",
        "--session-start-secs",
        "3",
    ];
    let node = Node::start(&dir, &core.url(), TOKEN, &extra);
    let (_, _, _, ctl) = core.hello(5.0).await.unwrap();
    node.socket_ready().await;
    let sock = node.socket.clone();

    let t = Instant::now();
    let wake = json!({"run_id": 130, "handle": "scout", "channel": 42, "folder": scout, "harness": "claude",
                      "model": null, "mcp": "board", "permission_mode": "auto", "allowed_tools": ["mcp__message-board"],
                      "session": {"id": "4c75b2d3-1e5f-4a6b-9c7d-8e9f0a1b2c3d", "how": "new"}, "prompt": "You are @scout"});
    ctl.send(Ctl::Send(json!({"t": "command", "id": 30, "kind": "agent.wake", "params": wake, "machine": "studio"})))
        .unwrap();
    // the wake is taken (its session reads as starting once the settle is over), and the run is the node's
    let r = patched(&mut core, "/v1/node/requests/30").await;
    assert_eq!(r["status"], "done", "{r}");
    let run = patched(&mut core, "/v1/node/runs/130").await;
    println!("run ended {:.2} s after the wake: {run}", t.elapsed().as_secs_f64());
    assert_eq!(run["status"], "failed", "{run}");
    assert_eq!(
        run["error"],
        "@scout's shell didn't start its program within 3 s; its terminal shows \"[oh-my-zsh] Would you like to update? [Y/n]\"",
    );
    assert!(t.elapsed() >= Duration::from_millis(2900), "failed before its bound: {:.2} s", t.elapsed().as_secs_f64());
    // put away: its keeper's gone, its program never ran, and no launch file is left
    wait_state(&sock, "scout", &["exited", "missing"], 10).await;
    for _ in 0..50 {
        if keepers(&dir).is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(keepers(&dir).is_empty(), "its keeper is still there");
    assert_eq!(said(&scout), "", "the stand-in ran");
    let left: Vec<_> = std::fs::read_dir(node.socket.parent().unwrap().join("launch"))
        .map(|d| d.flatten().map(|e| e.file_name()).collect())
        .unwrap_or_default();
    assert!(left.is_empty(), "launch files left: {left:?}");
    log_says(&node, "its shell didn't start its program within 3 s").await;
}

/// A session stuck mid-turn (MB-941): one quiet past the hung time with no tool going is put away, and its run
/// fails with `give_back`, so core wakes the agent again with what it took; a turn whose one tool call runs longer
/// than that isn't; nor is one that never says a word before its run is that old, which then is.
/// `POINTMAN_RUN_HUNG_AFTER=3` stands in for 30 minutes, a 5-second tool for a 31-minute one.
#[tokio::test]
async fn a_session_quiet_mid_turn_is_put_away_but_one_in_a_long_tool_isnt() {
    let dir = Scratch::new("hung");
    let standin = standin(&dir);
    let base = dir.0.canonicalize().unwrap();
    let scout = base.join("agents/scout");
    std::fs::create_dir_all(&scout).unwrap();
    let claude_json = base.join("claude.json");
    std::fs::write(&claude_json, "{}").unwrap();
    std::fs::create_dir_all(base.join("tokens")).unwrap();
    std::fs::write(base.join("tokens/scout.token"), "scout-tok-0123456789\n").unwrap();
    let mut core = Mock::start(Opts::default()).await;
    let s = |p: &Path| p.to_string_lossy().to_string();
    let (sb, cj, ad, af) = (s(&standin), s(&claude_json), s(&base.join("tokens")), s(&base.join("node-allow.toml")));
    let extra = [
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
        "--shell",
        "/bin/sh",
    ];
    let hung_after = [("POINTMAN_RUN_HUNG_AFTER", Path::new("3"))];
    let node = Node::start_with_env(&dir, &core.url(), TOKEN, &extra, &hung_after);
    let (_, _, _, ctl) = core.hello(5.0).await.unwrap();
    node.socket_ready().await;
    let send = |id: i64, kind: &str, params: Value| {
        ctl.send(Ctl::Send(json!({"t": "command", "id": id, "kind": kind, "params": params, "machine": "studio"})))
            .unwrap()
    };

    // one tool call longer than the hung time: the turn ends as it would, and its session stays
    let wake = json!({"run_id": 140, "handle": "scout", "channel": 42, "folder": scout, "harness": "claude",
                      "model": null, "mcp": "board", "permission_mode": "auto", "allowed_tools": ["mcp__message-board"],
                      "session": {"id": "5d86c3e4-2f6a-4b7c-8d9e-9f0a1b2c3d4e", "how": "new"}, "prompt": "tool 5000"});
    send(40, "agent.wake", wake);
    assert_eq!(patched(&mut core, "/v1/node/requests/40").await["status"], "done");
    assert_eq!(patched(&mut core, "/v1/node/runs/140").await, json!({"status": "done"}));
    says(&scout, "standin: prompt 1: 9 chars").await;
    wait_state(&node.socket, "scout", &["idle"], 10).await;

    // a turn that says nothing more: put away once it's been quiet that long, its run failed, its posts given back
    let t = Instant::now();
    send(41, "agent.prompt", json!({"run_id": 141, "handle": "scout", "text": "hang"}));
    assert_eq!(patched(&mut core, "/v1/node/requests/41").await["status"], "done");
    let run = patched(&mut core, "/v1/node/runs/141").await;
    println!("run ended {:.2} s after the prompt: {run}", t.elapsed().as_secs_f64());
    assert_eq!((&run["status"], &run["give_back"]), (&json!("failed"), &json!(true)), "{run}");
    assert!(run["error"].as_str().unwrap().starts_with("@scout's session said nothing for "), "{run}");
    assert!(t.elapsed() >= Duration::from_millis(2900), "ended before its bound: {:.2} s", t.elapsed().as_secs_f64());
    wait_state(&node.socket, "scout", &["exited", "missing"], 10).await;
    log_says(&node, "it's put away as hung").await;

    // its next wake resumes it, and it never takes its prompt nor says a word (rtx-render's, left at its start for
    // days): put away once its run is that old, not before, saying what its terminal shows
    std::fs::write(scout.join(".standin-silent"), "").unwrap();
    let t = Instant::now();
    let wake = json!({"run_id": 142, "handle": "scout", "channel": 42, "folder": scout, "harness": "claude",
                      "model": null, "mcp": "board", "permission_mode": "auto", "allowed_tools": ["mcp__message-board"],
                      "session": {"id": "5d86c3e4-2f6a-4b7c-8d9e-9f0a1b2c3d4e", "how": "resume"}, "prompt": "hello"});
    send(42, "agent.wake", wake);
    assert_eq!(patched(&mut core, "/v1/node/requests/42").await["status"], "done");
    let run = patched(&mut core, "/v1/node/runs/142").await;
    println!("run ended {:.2} s after the wake: {run}", t.elapsed().as_secs_f64());
    assert_eq!((&run["status"], &run["give_back"]), (&json!("failed"), &json!(true)), "{run}");
    let error = run["error"].as_str().unwrap();
    assert!(error.starts_with("@scout's session said nothing since it started "), "{run}");
    assert!(error.ends_with("its terminal shows \"standin: left at its start\""), "{run}");
    assert!(t.elapsed() >= Duration::from_millis(2900), "ended before its bound: {:.2} s", t.elapsed().as_secs_f64());
    wait_state(&node.socket, "scout", &["exited", "missing"], 10).await;
}

/// Restarting agents' sessions when each is next idle (`pointman agents restart`, restarts.rs; James, thread 7940
/// [9454]): sessions an earlier build of the node started, as wakes.json kept them. An idle one restarts, its
/// conversation resumed with this build's settings; a busy one waits until it's idle; one the node didn't start is
/// put away. The stand-in plays claude.
#[tokio::test]
async fn sessions_restart_when_each_is_next_idle() {
    let dir = Scratch::new("restarts");
    let standin = standin(&dir);
    let base = dir.0.canonicalize().unwrap();
    let folder = |h: &str| {
        let f = base.join("agents").join(h);
        std::fs::create_dir_all(&f).unwrap();
        // the stand-in draws Claude Code's empty prompt box when it's idle, as a restart looks for
        std::fs::write(f.join(".standin-box"), "").unwrap();
        f
    };
    let (scout, ranger, stray) = (folder("scout"), folder("ranger"), folder("stray"));
    let id = |n: u8| format!("3b64a1c2-0d4e-4f5a-8b6c-7d8e9f0a1b{n:02x}");
    let mut core = Mock::start(Opts::default()).await;
    let node = Node::start(&dir, &core.url(), TOKEN, &["--wake-poll-ms", "150", "--shell", "/bin/sh"]);
    core.hello(5.0).await.unwrap();
    node.socket_ready().await;
    let sock = node.socket.clone();
    let settings = hooks_settings(&sock);
    // as an earlier build started them, and kept them in wakes.json: SessionStart its only hook
    let old_argv = |h: &str, n: u8| -> Vec<String> {
        let mcp = base.join(format!("agents-mcp/{h}.json")).to_string_lossy().to_string();
        let exe = standin.to_string_lossy().to_string();
        let a = [exe, "--permission-mode".into(), "auto".into(), "--mcp-config".into(), mcp];
        a.into_iter().chain(["--settings".into(), settings.clone(), "--resume".into(), id(n)]).collect()
    };
    let start = |h: &str, argv: Vec<String>, f: &Path| json!({"id": 2, "op": "session.start", "agent": {"name": h}, "folder": f, "argv": argv, "env": {}, "label": format!("@{h}")});
    let mut panes = std::collections::HashMap::new();
    for (h, argv, f) in [
        ("scout", old_argv("scout", 1), &scout),
        ("ranger", old_argv("ranger", 2), &ranger),
        (
            "stray",
            {
                let mut a = vec![standin.to_string_lossy().to_string()];
                a.extend(["--settings".to_string(), settings.clone(), "--session-id".into(), id(3)]);
                a
            },
            &stray,
        ),
    ] {
        let s = op(&sock, start(h, argv, f)).await;
        assert_eq!(s["state"], "idle", "{s}");
        panes.insert(h, s["pane"].as_str().unwrap().to_string());
    }
    // the node kept the first two, as an earlier build did
    drop(node);
    let kept = |h: &str, n: u8, f: &Path| {
        json!({"handle": h, "argv": old_argv(h, n), "folder": f, "label": format!("@{h}"), "env": {"PATH": "/usr/bin:/bin"},
               "harness": "claude", "model": null, "connectors": [], "account": null, "build": "older"})
    };
    let wakes = json!({"runs": [], "session_ids": {"scout": id(1), "ranger": id(2)},
                       "residents": [kept("scout", 1, &scout), kept("ranger", 2, &ranger)]});
    std::fs::write(dir.path("wakes.json"), wakes.to_string()).unwrap();
    let node = Node::start(&dir, &core.url(), TOKEN, &["--wake-poll-ms", "150", "--shell", "/bin/sh"]);
    core.hello(5.0).await.unwrap();
    node.socket_ready().await;
    log_says(&node, "3 resident session(s) carried on").await;
    // this build's settings: every hook (Stop among them), where the earlier build's had SessionStart alone
    let all_hooks = |f: &Path| {
        let argv = argv_of(f);
        let at = argv.iter().position(|a| a == "--settings").expect("--settings");
        let settings: Value = serde_json::from_str(&argv[at + 1]).unwrap();
        settings["hooks"]["Stop"].is_array()
    };
    assert!(!all_hooks(&scout));
    // ranger is mid-turn, as its hooks say
    let hook = |event: &str, pane: &str| {
        let input = json!({"session_id": id(2), "hook_event_name": event, "cwd": ranger, "prompt": "x"});
        let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_pointman"))
            .args(["hook", event, "--socket"])
            .arg(&sock)
            .env("POINTMAN_PANE", pane)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(input.to_string().as_bytes()).unwrap();
        assert!(child.wait().unwrap().success());
    };
    hook("UserPromptSubmit", &panes["ranger"]);
    assert_eq!(status(&sock, "ranger").await["state"], "working");

    // the CLI's dry run: which would restart, and how, changing nothing. Run without holding this test's thread,
    // which the stand-in core answers on: an answer that names agents can wait for core to give their ids
    let cli = |args: &[&str]| {
        let mut c = tokio::process::Command::new(env!("CARGO_BIN_EXE_pointman"));
        c.args(["agents", "restart"]).args(args).arg("--socket").arg(&sock);
        async move {
            let out = c.output().await.unwrap();
            assert!(out.status.success(), "{out:?}");
            String::from_utf8(out.stdout).unwrap()
        }
    };
    let said_cli = cli(&["--dry-run"]).await;
    println!("{said_cli}");
    assert_eq!(
        said_cli,
        "Would restart, each when it's next idle, with the node's settings as they are now:\n  @ranger        working\n  \
         @scout         idle\n  @stray         idle: put away once it's idle (the node didn't start it), then core starts it \
         at its next post\nDry run: nothing changed.\n"
    );
    assert_eq!(cli(&["--status"]).await, "This node hasn't restarted any agent's session since it started.\n");

    // every one: scout restarts at once, with this build's settings, the same conversation
    let t = Instant::now();
    let said_cli = cli(&[]).await;
    assert!(said_cli.starts_with("Restarting 3 sessions when each is next idle"), "{said_cli}");
    let restart_of = |h: &'static str| {
        let sock = sock.clone();
        async move {
            let s = op(&sock, json!({"id": 9, "op": "agent.restart.status"})).await;
            s["restarts"].as_array().unwrap().iter().find(|r| r["agent"]["name"] == h).cloned().unwrap_or_default()
        }
    };
    let until = |h: &'static str, want: &'static str, secs: u64| {
        let restart_of = &restart_of;
        async move {
            let t = Instant::now();
            loop {
                let r = restart_of(h).await;
                if r["state"] == want {
                    return r;
                }
                assert!(t.elapsed() < Duration::from_secs(secs), "@{h} never {want}: {r}");
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }
    };
    let r = until("scout", "restarted", 30).await;
    println!("scout restarted {:.1} s after it was asked: {r}", t.elapsed().as_secs_f64());
    assert_ne!(r["pane"].as_str(), Some(panes["scout"].as_str()), "a keeper of its own again");
    let argv = argv_of(&scout);
    assert!(all_hooks(&scout), "this build's settings: {argv:?}");
    assert!(argv.windows(2).any(|w| w[0] == "--resume" && w[1] == id(1)), "the same conversation: {argv:?}");
    wait_state(&sock, "scout", &["idle"], 10).await;
    // the one the node didn't start is put away, for core to start at its next post
    until("stray", "put away", 30).await;
    assert_eq!(status(&sock, "stray").await["state"], "missing");
    // ranger waits while it works
    let r = restart_of("ranger").await;
    assert_eq!((r["state"].as_str(), r["waiting_on"].as_str()), (Some("waiting"), Some("working")), "{r}");
    assert!(!all_hooks(&ranger));

    // its turn over: it restarts too
    hook("Stop", &panes["ranger"]);
    until("ranger", "restarted", 30).await;
    assert!(all_hooks(&ranger));
    let said_cli = cli(&["--status"]).await;
    println!("{said_cli}");
    assert!(
        said_cli.contains("  @ranger        restarted ") && said_cli.contains("  @stray         put away "),
        "{said_cli}"
    );

    // this build started both now: an upgrade's restart (another build's only) leaves them
    let v = op(&sock, json!({"id": 10, "op": "agent.restart", "outdated": true, "dry_run": true})).await;
    let wills: Vec<(&str, &str)> = v["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| (s["agent"]["name"].as_str().unwrap(), s["will"].as_str().unwrap()))
        .collect();
    assert_eq!(wills, [("ranger", "none"), ("scout", "none")], "{v}");
    let kept: Value = serde_json::from_str(&std::fs::read_to_string(dir.path("wakes.json")).unwrap()).unwrap();
    assert!(kept["residents"].as_array().unwrap().iter().all(|r| r["build"] == v["build"]), "{kept}");
    let log = node.log_text();
    assert!(
        log.contains("session @scout restarted in scout-") && log.contains("session @ranger ended in ranger-"),
        "{log}"
    );
    for h in ["scout", "ranger"] {
        assert_eq!(op(&sock, json!({"id": 11, "op": "session.stop", "agent": {"name": h}})).await["ok"], true);
    }
    assert_eq!(op(&sock, json!({"id": 12, "op": "session.list"})).await["sessions"], json!([]));
}
