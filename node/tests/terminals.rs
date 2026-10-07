//! Terminals and questions from the apps (MB-259), end to end: the real binary against a mock core
//! (tests/mock) and, for agents' sessions, a stand-in herdr on a socket of its own (never a herdr
//! anyone uses). Shells are /bin/sh in a scratch folder.

mod mock;

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
use mock::{Ctl, Event, Mock, Node, Opts, Scratch, TOKEN};
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

// ------------------------------------------------------------------------------- the app's side

/// What an app does: a fresh key sealed to the machine (v1, secret 0), and frames under it.
struct App {
    cipher: ChaCha20Poly1305,
    sealed: String,
    next: u64,
}

fn nonce(direction: u32, seq: u64) -> [u8; 12] {
    let mut n = [0u8; 12];
    n[..4].copy_from_slice(&direction.to_be_bytes());
    n[4..].copy_from_slice(&seq.to_be_bytes());
    n
}

impl App {
    fn new(machine_key: &Path, byte: u8) -> App {
        let public = mb_vault::MachineKey::load(machine_key).unwrap().public_key();
        let key = [byte; 32];
        App {
            cipher: ChaCha20Poly1305::new(Key::from_slice(&key)),
            sealed: mb_vault::seal(&key, &public, 0, false).unwrap(),
            next: 0,
        }
    }

    fn frame(&mut self, id: &str, text: &str) -> Value {
        let seq = self.next;
        self.next += 1;
        self.frame_at(id, seq, text)
    }

    fn frame_at(&self, id: &str, seq: u64, text: &str) -> Value {
        let data = self.cipher.encrypt(Nonce::from_slice(&nonce(0, seq)), text.as_bytes()).unwrap();
        json!({"t": "term", "id": id, "seq": seq, "data": B64.encode(data)})
    }

    fn open(&self, f: &Value) -> Vec<u8> {
        let data = B64.decode(f["data"].as_str().unwrap()).unwrap();
        self.cipher
            .decrypt(Nonce::from_slice(&nonce(1, f["seq"].as_u64().unwrap())), data.as_slice())
            .expect("a node's frame opens with the terminal's key")
    }
}

/// Frames for one terminal, as they come: its output (opened, in order) and its controls.
struct Screen {
    out: String,
    seq: Option<u64>,
}

impl Screen {
    fn new() -> Screen {
        Screen { out: String::new(), seq: None }
    }

    /// Takes frames until the output has `want` (Ok) or a `closed` comes (Err with its reason).
    async fn until(&mut self, core: &mut Mock, app: &App, id: &str, want: &str, secs: f64) -> Result<(), String> {
        let deadline = tokio::time::Instant::now() + Duration::from_secs_f64(secs);
        while !self.out.contains(want) {
            let left = deadline.saturating_duration_since(tokio::time::Instant::now()).as_secs_f64();
            let f = core
                .wait(left, |e| match e {
                    Event::Frame { frame, .. }
                        if frame["id"] == id && (frame["t"] == "term" || frame["t"] == "term_ctl") =>
                    {
                        Some(frame)
                    }
                    _ => None,
                })
                .await
                .unwrap_or_else(|| panic!("no {want:?} in time; the screen so far:\n{}", self.out));
            if f["t"] == "term_ctl" {
                if f["op"] == "closed" {
                    return Err(f["reason"].as_str().unwrap_or_default().to_string());
                }
                continue;
            }
            let seq = f["seq"].as_u64().unwrap();
            assert_eq!(seq, self.seq.map_or(0, |s| s + 1), "the node's frames count from 0, one by one");
            self.seq = Some(seq);
            self.out.push_str(&String::from_utf8_lossy(&app.open(&f)));
        }
        Ok(())
    }
}

async fn ctl_frame(core: &mut Mock, id: &str, op: &str, secs: f64) -> Value {
    core.wait(secs, |e| match e {
        Event::Frame { frame, .. } if frame["t"] == "term_ctl" && frame["id"] == id && frame["op"] == op => Some(frame),
        _ => None,
    })
    .await
    .unwrap_or_else(|| panic!("no {op} for {id}"))
}

async fn report(core: &mut Mock, job: i64) -> Value {
    core.call(5.0, |f| f["path"] == format!("/v1/node/requests/{job}")).await.expect("the job's report")["body"].clone()
}

fn allow(dir: &Scratch, terminals: &str) -> String {
    let file = dir.path("allow.toml");
    std::fs::write(&file, format!("folders = []\nclients = [\"claude\"]\nterminals = {terminals}\n")).unwrap();
    file.to_string_lossy().into_owned()
}

/// The node, taking terminals and questions, with its own key, allowlist and /bin/sh.
fn node(dir: &Scratch, core: &Mock, terminals: &str, extra: &[&str]) -> Node {
    let (key, allow) = (dir.path("secret.key").to_string_lossy().into_owned(), allow(dir, terminals));
    let mut args = vec![
        "--kinds",
        "node_ping,terminal.open,session.answer",
        "--key-file",
        &key,
        "--allow-file",
        &allow,
        "--shell",
        "/bin/sh",
    ];
    args.extend_from_slice(extra);
    Node::start(dir, &core.url(), TOKEN, &args)
}

fn open_shell(job: i64, id: &str, app: &App, folder: &Path) -> Value {
    json!({"t": "command", "id": job, "kind": "terminal.open", "params": {
        "terminal": id, "kind": "shell", "folder": folder, "cols": 100, "rows": 30, "sealed_key": app.sealed, "keys": true}})
}

// ------------------------------------------------------------------------------- shells

#[tokio::test]
async fn a_shell_types_resizes_and_closes_without_logging_a_byte() {
    let dir = Scratch::new("tshell");
    let mut core = Mock::start(Opts::default()).await;
    let node = node(&dir, &core, r#"["shell"]"#, &[]);
    let (_, hello, _, ctl) = core.hello(5.0).await.expect("hello");
    assert_eq!(hello["kinds"], json!(["node_ping", "terminal.open", "session.answer"]));
    let mut app = App::new(&dir.path("secret.key"), 1);

    ctl.send(Ctl::Send(open_shell(501, "term_s1", &app, &dir.0))).unwrap();
    let opened = ctl_frame(&mut core, "term_s1", "opened", 5.0).await;
    assert_eq!((opened["cols"].clone(), opened["rows"].clone()), (json!(100), json!(30)));

    // keys in, output back; the shell is in the folder asked for, a login shell with a clean environment
    let mut screen = Screen::new();
    ctl.send(Ctl::Send(app.frame("term_s1", "echo HELLO_$((6*7)) \"$PWD\" \"${MB_NODE_LOG:-clean}\"\n"))).unwrap();
    screen.until(&mut core, &app, "term_s1", "HELLO_42", 10.0).await.unwrap();
    let folder = dir.0.canonicalize().unwrap();
    screen.until(&mut core, &app, "term_s1", &format!("HELLO_42 {} clean", folder.display()), 5.0).await.unwrap();

    // a frame again (its seq not higher), one under another key, one from the node's direction: dropped
    ctl.send(Ctl::Send(app.frame_at("term_s1", 0, "echo NOPE_$((1+1))\n"))).unwrap();
    let other = App::new(&dir.path("secret.key"), 2);
    ctl.send(Ctl::Send(other.frame_at("term_s1", 50, "echo NOPE_$((2+1))\n"))).unwrap();
    ctl.send(Ctl::Send(app.frame("term_s1", "echo YES_$((2+2))\n"))).unwrap();
    screen.until(&mut core, &app, "term_s1", "YES_4", 5.0).await.unwrap();
    assert!(!screen.out.contains("NOPE_2") && !screen.out.contains("NOPE_3"), "{}", screen.out);

    // resize: the shell sees the new size
    ctl.send(Ctl::Send(json!({"t": "term_ctl", "id": "term_s1", "op": "resize", "cols": 50, "rows": 20}))).unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    ctl.send(Ctl::Send(app.frame("term_s1", "stty size\n"))).unwrap();
    screen.until(&mut core, &app, "term_s1", "20 50", 5.0).await.unwrap();

    // the app closes it
    ctl.send(Ctl::Send(json!({"t": "term_ctl", "id": "term_s1", "op": "close", "reason": "done"}))).unwrap();
    let closed = ctl_frame(&mut core, "term_s1", "closed", 5.0).await;
    assert_eq!(closed["reason"], "done");
    // its job lasted as long as it did (core takes a job's end as the terminal's)
    let done = report(&mut core, 501).await;
    assert_eq!(done["status"], "done", "{done}");
    assert!(done["message"].as_str().unwrap().starts_with("shell on "), "{done}");
    assert!(done["message"].as_str().unwrap().ends_with(": done"), "{done}");
    assert_eq!(done["result"]["kind"], "shell");
    assert!(done["result"]["bytes_in"].as_u64().unwrap() > 0 && done["result"]["bytes_out"].as_u64().unwrap() > 0);
    // frames for it now go nowhere
    ctl.send(Ctl::Send(app.frame("term_s1", "echo LATE\n"))).unwrap();

    // a second shell, with a fresh key, ends when its shell exits
    let mut app2 = App::new(&dir.path("secret.key"), 3);
    ctl.send(Ctl::Send(open_shell(502, "term_s2", &app2, &dir.0))).unwrap();
    ctl_frame(&mut core, "term_s2", "opened", 5.0).await;
    ctl.send(Ctl::Send(app2.frame("term_s2", "exit 3\n"))).unwrap();
    let mut screen2 = Screen::new();
    let why = screen2.until(&mut core, &app2, "term_s2", "never shown", 10.0).await.unwrap_err();
    assert_eq!(why, "the shell exited (3)");
    assert!(report(&mut core, 502).await["message"].as_str().unwrap().ends_with(": the shell exited (3)"));

    tokio::time::sleep(Duration::from_millis(200)).await;
    let log = node.log_text();
    assert!(log.contains("terminal term_s1 closed (done): shell on"), "{log}");
    assert!(log.contains("doesn't open with its key") && log.contains("again or out of order"), "{log}");
    for secret in ["HELLO", "YES_", "NOPE", "stty", "LATE", &app.sealed] {
        assert!(!log.contains(secret), "{secret:?} is in the log:\n{log}");
    }
}

#[tokio::test]
async fn terminals_are_refused_unless_allowed_and_keys_are_one_use() {
    let dir = Scratch::new("trefuse");
    let mut core = Mock::start(Opts::default()).await;
    let _node = node(&dir, &core, r#"["session"]"#, &[]);
    let (_, _, _, ctl) = core.hello(5.0).await.unwrap();
    let app = App::new(&dir.path("secret.key"), 4);

    // shells aren't allowed here: refused, and the app hears why
    ctl.send(Ctl::Send(open_shell(601, "term_r1", &app, &dir.0))).unwrap();
    let closed = ctl_frame(&mut core, "term_r1", "closed", 5.0).await;
    assert!(closed["reason"].as_str().unwrap().contains("doesn't open shell terminals"));
    let failed = report(&mut core, 601).await;
    assert_eq!(failed["status"], "failed");
    assert!(failed["message"].as_str().unwrap().contains("doesn't open shell terminals"), "{failed}");

    // allowed now (the file is read at each open)
    allow(&dir, r#"["session", "shell"]"#);
    ctl.send(Ctl::Send(open_shell(602, "term_r2", &app, &dir.0))).unwrap();
    ctl_frame(&mut core, "term_r2", "opened", 5.0).await;
    // the same key again, even for another id: refused
    ctl.send(Ctl::Send(open_shell(603, "term_r3", &app, &dir.0))).unwrap();
    let failed = report(&mut core, 603).await;
    assert!(failed["message"].as_str().unwrap().contains("used before"), "{failed}");
    // a key sealed to another machine doesn't open
    let elsewhere = App::new(&dir.path("other.key"), 5);
    ctl.send(Ctl::Send(open_shell(604, "term_r4", &elsewhere, &dir.0))).unwrap();
    let failed = report(&mut core, 604).await;
    assert!(failed["message"].as_str().unwrap().starts_with("the terminal's key:"), "{failed}");
    // nor a session with no agent here
    let s = App::new(&dir.path("secret.key"), 6);
    ctl.send(Ctl::Send(json!({"t": "command", "id": 605, "kind": "terminal.open", "params": {
        "terminal": "term_r5", "kind": "session", "handle": "scene", "thread": 1, "sealed_key": s.sealed}})))
        .unwrap();
    let failed = report(&mut core, 605).await;
    assert_eq!(failed["status"], "failed", "{failed}");
}

#[tokio::test]
async fn an_idle_terminal_closes_and_a_lost_stream_closes_the_rest() {
    let dir = Scratch::new("tidle");
    let mut core = Mock::start(Opts::default()).await;
    let node = node(&dir, &core, r#"["shell"]"#, &["--terminal-idle-secs", "2"]);
    let (_, _, _, ctl) = core.hello(5.0).await.unwrap();

    let app = App::new(&dir.path("secret.key"), 7);
    ctl.send(Ctl::Send(open_shell(701, "term_i1", &app, &dir.0))).unwrap();
    ctl_frame(&mut core, "term_i1", "opened", 5.0).await;
    let closed = ctl_frame(&mut core, "term_i1", "closed", 8.0).await;
    assert_eq!(closed["reason"], "idle");
    assert!(report(&mut core, 701).await["message"].as_str().unwrap().ends_with(": idle"));

    // a cancelled job closes its terminal
    let app = App::new(&dir.path("secret.key"), 10);
    ctl.send(Ctl::Send(open_shell(703, "term_i3", &app, &dir.0))).unwrap();
    ctl_frame(&mut core, "term_i3", "opened", 5.0).await;
    ctl.send(Ctl::Send(json!({"t": "cancel", "id": 703}))).unwrap();
    let closed = ctl_frame(&mut core, "term_i3", "closed", 5.0).await;
    assert_eq!(closed["reason"], "cancelled");
    assert_eq!(report(&mut core, 703).await["status"], "cancelled");

    let app = App::new(&dir.path("secret.key"), 8);
    ctl.send(Ctl::Send(open_shell(702, "term_i2", &app, &dir.0))).unwrap();
    ctl_frame(&mut core, "term_i2", "opened", 5.0).await;
    ctl.send(Ctl::Close).unwrap();
    for _ in 0..50 {
        if node.log_text().contains("terminal term_i2 closed (the node lost its connection to core)") {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("not closed with the stream:\n{}", node.log_text());
}

// ------------------------------------------------------------------------------- a stand-in herdr

/// One resident session (`@scene · #77`, pane w1:p1) in a herdr that answers as 0.9.0 does.
#[derive(Default)]
struct Herdr {
    status: String,
    /// The screen: plain, and as pane.read's ansi gives it.
    screen: String,
    exited: bool,
    typed: Vec<String>,
    keys: Vec<Vec<String>>,
}

type Shared = Arc<Mutex<Herdr>>;

fn pane(h: &Herdr) -> Value {
    json!({"pane_id": "w1:p1", "terminal_id": "term_x", "workspace_id": "w1", "tab_id": "w1:t1", "focused": true,
           "agent": "claude", "agent_status": h.status, "revision": 0})
}

fn herdr_answer(req: &Value, h: &mut Herdr) -> Value {
    let p = &req["params"];
    match req["method"].as_str().unwrap_or_default() {
        "ping" => json!({"type": "pong", "version": "0.9.0", "protocol": 22}),
        "session.snapshot" => json!({"type": "session_snapshot", "snapshot": {"version": "0.9.0", "protocol": 22,
            "workspaces": [{"workspace_id": "w1", "number": 1, "label": "@scene", "focused": true, "pane_count": 1,
                            "tab_count": 1, "active_tab_id": "w1:t1", "agent_status": h.status}],
            "tabs": [{"tab_id": "w1:t1", "workspace_id": "w1", "number": 1, "label": "@scene · #77", "focused": true,
                      "pane_count": 1, "agent_status": h.status}],
            "panes": [pane(h)], "agents": []}}),
        "pane.get" => json!({"type": "pane_info", "pane": pane(h)}),
        "pane.process_info" => {
            let fg = if h.exited { 100 } else { 200 };
            json!({"type": "pane_process_info", "process_info": {"pane_id": "w1:p1", "shell_pid": 100,
                   "foreground_process_group_id": fg, "foreground_processes": [{"pid": 999_999, "name": "claude"}]}})
        }
        "pane.read" => {
            let ansi = p["format"] == "ansi";
            let text = if ansi {
                h.screen.replace('\n', "\r\n").replace("Yes", "\x1b[1mYes\x1b[0m")
            } else {
                h.screen.clone()
            };
            json!({"type": "pane_read", "read": {"pane_id": "w1:p1", "workspace_id": "w1", "tab_id": "w1:t1",
                   "source": p["source"], "format": if ansi { "ansi" } else { "text" }, "text": text, "revision": 0,
                   "truncated": false}})
        }
        "pane.layout" => json!({"type": "pane_layout", "layout": {"panes": [{"pane_id": "w1:p1", "focused": true,
                                "rect": {"x": 0, "y": 0, "width": 120, "height": 40}}]}}),
        "pane.send_text" => {
            h.typed.push(p["text"].as_str().unwrap_or_default().to_string());
            json!({"type": "ok"})
        }
        "pane.send_keys" => {
            h.keys.push(p["keys"].as_array().unwrap().iter().map(|k| k.as_str().unwrap().to_string()).collect());
            json!({"type": "ok"})
        }
        other => json!({"id": req["id"], "error": {"code": "unknown_method", "message": other}}),
    }
}

/// Serves the stand-in at `<dir>/x/herdr/sessions/fk/herdr.sock` (XDG_CONFIG_HOME=<dir>/x).
fn serve_herdr(dir: &Scratch) -> (Shared, std::path::PathBuf) {
    let xdg = dir.path("x");
    let sock_dir = xdg.join("herdr/sessions/fk");
    std::fs::create_dir_all(&sock_dir).unwrap();
    let listener = tokio::net::UnixListener::bind(sock_dir.join("herdr.sock")).unwrap();
    let shared: Shared = Arc::default();
    let h = shared.clone();
    tokio::spawn(async move {
        loop {
            let Ok((s, _)) = listener.accept().await else { return };
            let h = h.clone();
            tokio::spawn(async move {
                let (r, mut w) = s.into_split();
                let Ok(Some(line)) = BufReader::new(r).lines().next_line().await else { return };
                let req: Value = serde_json::from_str(&line).unwrap();
                let out = herdr_answer(&req, &mut h.lock().unwrap());
                let out = if out.get("error").is_some() { out } else { json!({"id": req["id"], "result": out}) };
                let _ = w.write_all(format!("{out}\n").as_bytes()).await;
            });
        }
    });
    (shared, xdg)
}

const ASKING: &str = "⏺ Checking the login.

────────────────────────────────────────
 Bash command

   gh auth status

 Do you want to proceed?
 ❯ 1. Yes
   2. Yes, and don't ask again for gh auth status commands
   3. No, and tell Claude what to do differently (esc)
";

#[tokio::test]
async fn questions_become_cards_and_answers_choose_on_screen() {
    let dir = Scratch::new("tq");
    let (herdr, xdg) = serve_herdr(&dir);
    {
        let mut h = herdr.lock().unwrap();
        h.status = "blocked".into();
        h.screen = ASKING.into();
    }
    let mut core = Mock::start(Opts::default()).await;
    let key = dir.path("secret.key").to_string_lossy().into_owned();
    let allow = allow(&dir, r#"["session"]"#);
    let node = Node::start_with_env(
        &dir,
        &core.url(),
        TOKEN,
        &[
            "--kinds",
            "terminal.open,session.answer",
            "--key-file",
            &key,
            "--allow-file",
            &allow,
            "--herdr-session",
            "fk",
        ],
        &[("XDG_CONFIG_HOME", xdg.as_path())],
    );
    let (_, _, _, ctl) = core.hello(5.0).await.unwrap();

    // the question comes to core once, as read off the screen
    let posted =
        core.call(10.0, |f| f["path"] == "/v1/node/questions").await.unwrap_or_else(|| panic!("{}", node.log_text()));
    let q = &posted["body"];
    assert_eq!(
        (q["handle"].clone(), q["thread"].clone(), q["pane"].clone()),
        (json!("scene"), json!(77), json!("w1:p1"))
    );
    assert_eq!(q["kind"], "permission");
    assert_eq!(q["text"], "Bash command\n\n  gh auth status\n\nDo you want to proceed?");
    assert_eq!(q["options"][2], json!({"key": "3", "label": "No, and tell Claude what to do differently (esc)"}));
    let id = core.history.lock().unwrap().len();
    tokio::time::sleep(Duration::from_millis(1600)).await;
    let posts = core.history.lock().unwrap().iter().skip(id).filter(|f| f["path"] == "/v1/node/questions").count();
    assert_eq!(posts, 0, "sent once while it's the same question");
    let qid = "q_1";

    // an answer that isn't an option, or for another question, types nothing
    ctl.send(Ctl::Send(json!({"t": "command", "id": 801, "kind": "session.answer", "params": {
        "question": qid, "handle": "scene", "thread": 77, "pane": "w1:p1", "key": "9"}})))
        .unwrap();
    assert!(report(&mut core, 801).await["message"].as_str().unwrap().contains("isn't one of"));
    ctl.send(Ctl::Send(json!({"t": "command", "id": 802, "kind": "session.answer", "params": {
        "question": "q_99", "handle": "scene", "thread": 77, "pane": "w1:p1", "key": "1"}})))
        .unwrap();
    assert!(report(&mut core, 802).await["message"].as_str().unwrap().contains("isn't open"));
    assert!(herdr.lock().unwrap().keys.is_empty());

    // a tap on "No": the choice moves down twice, then Enter
    ctl.send(Ctl::Send(json!({"t": "command", "id": 803, "kind": "session.answer", "params": {
        "question": qid, "handle": "scene", "thread": 77, "pane": "w1:p1", "key": "3"}})))
        .unwrap();
    let done = report(&mut core, 803).await;
    assert_eq!(done["status"], "done", "{done}");
    assert_eq!(herdr.lock().unwrap().keys, [["down", "down", "enter"]]);
    // answered twice: no
    ctl.send(Ctl::Send(json!({"t": "command", "id": 804, "kind": "session.answer", "params": {
        "question": qid, "handle": "scene", "thread": 77, "pane": "w1:p1", "key": "1"}})))
        .unwrap();
    assert!(report(&mut core, 804).await["message"].as_str().unwrap().contains("answered already"));

    // it stops asking: an answered card isn't marked gone
    herdr.lock().unwrap().status = "working".into();
    tokio::time::sleep(Duration::from_millis(2000)).await;
    assert!(core.history.lock().unwrap().iter().all(|f| f["path"] != format!("/v1/node/questions/{qid}")));

    // a new question, and it's answered in herdr instead: gone
    {
        let mut h = herdr.lock().unwrap();
        h.status = "blocked".into();
        h.screen = ASKING.replace("gh auth status", "ls ~");
    }
    let posted = core.call(10.0, |f| f["path"] == "/v1/node/questions").await.unwrap();
    assert!(posted["body"]["text"].as_str().unwrap().contains("ls ~"));
    tokio::time::sleep(Duration::from_millis(300)).await;
    herdr.lock().unwrap().status = "idle".into();
    let gone = core
        .call(10.0, |f| f["path"] == "/v1/node/questions/q_2")
        .await
        .unwrap_or_else(|| panic!("{}", node.log_text()));
    assert_eq!((gone["method"].clone(), gone["body"].clone()), (json!("PATCH"), json!({"state": "gone"})));
    // the question is never in the log
    assert!(!node.log_text().contains("gh auth status"), "{}", node.log_text());
}

#[tokio::test]
async fn a_session_is_watched_then_typed_into_after_keys_on() {
    let dir = Scratch::new("tsess");
    let (herdr, xdg) = serve_herdr(&dir);
    {
        let mut h = herdr.lock().unwrap();
        h.status = "working".into();
        h.screen = "⏺ Reading the files\n  Yes, three of them\n> ".into();
    }
    let mut core = Mock::start(Opts::default()).await;
    let key = dir.path("secret.key").to_string_lossy().into_owned();
    let allow = allow(&dir, r#"["session"]"#);
    let node = Node::start_with_env(
        &dir,
        &core.url(),
        TOKEN,
        &["--kinds", "terminal.open", "--key-file", &key, "--allow-file", &allow, "--herdr-session", "fk"],
        &[("XDG_CONFIG_HOME", xdg.as_path())],
    );
    let (_, _, _, ctl) = core.hello(5.0).await.unwrap();
    let mut app = App::new(&dir.path("secret.key"), 9);
    // no thread: the agent's newest session here
    ctl.send(Ctl::Send(json!({"t": "command", "id": 901, "kind": "terminal.open", "params": {
        "terminal": "term_w1", "kind": "session", "handle": "scene", "thread": null, "cols": 80, "rows": 24,
        "sealed_key": app.sealed, "keys": true}})))
        .unwrap();
    // the pane's own size, not the app's
    let opened = ctl_frame(&mut core, "term_w1", "opened", 5.0).await;
    assert_eq!((opened["cols"].clone(), opened["rows"].clone()), (json!(120), json!(40)));

    // the whole screen first, colours and all
    let mut screen = Screen::new();
    screen.until(&mut core, &app, "term_w1", "\x1b[2;1H  \x1b[1mYes\x1b[0m, three of them", 5.0).await.unwrap();
    assert!(screen.out.starts_with("\x1b[?25l\x1b[0m\x1b[2J\x1b[1;1H⏺ Reading the files"), "{:?}", screen.out);
    // then only the row that changed
    herdr.lock().unwrap().screen = "⏺ Reading the files\n  Done.\n> ".into();
    let before = screen.out.len();
    screen.until(&mut core, &app, "term_w1", "Done.", 5.0).await.unwrap();
    assert_eq!(&screen.out[before..], "\x1b[2;1H\x1b[0m\x1b[2K  Done.\x1b[0m");

    // read-only: keys go nowhere until the opener takes them (the open's keys: true doesn't count)
    ctl.send(Ctl::Send(app.frame("term_w1", "no\r"))).unwrap();
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert!(herdr.lock().unwrap().typed.is_empty());
    ctl.send(Ctl::Send(json!({"t": "term_ctl", "id": "term_w1", "op": "keys", "on": true}))).unwrap();
    ctl.send(Ctl::Send(app.frame("term_w1", "hi\x1b[A\r"))).unwrap();
    for _ in 0..40 {
        if !herdr.lock().unwrap().typed.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(herdr.lock().unwrap().typed, ["hi\x1b[A\r"], "keys as the keyboard sends them");

    // the session ends: so does the terminal
    herdr.lock().unwrap().exited = true;
    let closed = ctl_frame(&mut core, "term_w1", "closed", 8.0).await;
    assert_eq!(closed["reason"], "the agent's session ended");
    let done = report(&mut core, 901).await;
    assert_eq!(done["status"], "done", "{done}");
    assert_eq!((done["result"]["thread"].clone(), done["result"]["pane"].clone()), (json!(77), json!("w1:p1")));
    let log = node.log_text();
    assert!(!log.contains("Reading the files") && !log.contains("hi\x1b"), "{log}");
}
