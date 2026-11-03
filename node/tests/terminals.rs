//! Terminals and questions from the apps (MB-259), end to end: the real binary against a mock core
//! (tests/mock) and, for agents' sessions, a resident session in a keeper of the node's own whose screen the test
//! draws (tests/fixtures/standin_claude.rs, `--pane`). Shells are /bin/sh in a scratch folder.

// Unix only for now: these drive the node through its Unix socket, signals and sh stand-ins (MB-359).
#![cfg(unix)]

mod mock;

use std::path::Path;
use std::time::Duration;

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
use mock::{Ctl, Event, Mock, Node, Opts, Scratch, TOKEN};
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio_tungstenite::tungstenite::Message;

// ------------------------------------------------------------------------------- the app's side

/// The machine the test nodes run as (`--machine`), which a terminal's key is sealed for.
const MACHINE: &str = "testbox";

/// What an app does: a fresh key sealed to the machine for one kind of terminal, and frames under it.
struct App {
    key: [u8; 32],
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
    /// On to a terminal's next epoch (Resume): its key, and counts from 0.
    fn enter_epoch(&mut self, base: &[u8; 32], epoch: u32) {
        let mut info = b"pointman-term-epoch-v1".to_vec();
        info.extend_from_slice(&epoch.to_be_bytes());
        hkdf::Hkdf::<sha2::Sha256>::new(None, base).expand(&info, &mut self.key).unwrap();
        self.cipher = ChaCha20Poly1305::new(Key::from_slice(&self.key));
        self.next = 0;
    }

    fn new(machine_key: &Path, byte: u8, kind: &str) -> App {
        App::for_machine(machine_key, byte, MACHINE, kind)
    }

    fn for_machine(machine_key: &Path, byte: u8, machine: &str, kind: &str) -> App {
        let public = pointman_vault::MachineKey::load(machine_key).unwrap().public_key();
        let key = [byte; 32];
        App {
            key,
            cipher: ChaCha20Poly1305::new(Key::from_slice(&key)),
            sealed: pointman_vault::seal_terminal_key(&key, &public, machine, kind).unwrap(),
            next: 0,
        }
    }

    fn frame(&mut self, id: &str, text: &str) -> Value {
        self.frame_bytes(id, text.as_bytes())
    }

    fn frame_bytes(&mut self, id: &str, bytes: &[u8]) -> Value {
        let seq = self.next;
        self.next += 1;
        self.frame_at(id, seq, bytes)
    }

    fn frame_at(&self, id: &str, seq: u64, bytes: &[u8]) -> Value {
        let data = self.cipher.encrypt(Nonce::from_slice(&nonce(0, seq)), bytes).unwrap();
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

/// A job's report, from everything core was sent (reports can come in any order).
async fn report(core: &mut Mock, job: i64) -> Value {
    core.seen(0, 5.0, |f| f["path"] == format!("/v1/node/requests/{job}")).await.expect("the job's report")["body"]
        .clone()
}

/// Its allowlist: both kinds of terminal open with none (James, thread 649 [12181]); only questions are in it.
fn allow_with(dir: &Scratch, questions: bool) -> String {
    let file = dir.path("allow.toml");
    std::fs::write(&file, format!("questions = {questions}\n")).unwrap();
    file.to_string_lossy().into_owned()
}

fn allow(dir: &Scratch) -> String {
    allow_with(dir, false)
}

/// The node, taking terminals and questions, with its own key, allowlist and /bin/sh.
fn node(dir: &Scratch, core: &Mock, extra: &[&str]) -> Node {
    node_taking(dir, core, "node_ping,terminal.open,session.answer", extra)
}

/// As [`node`], taking `kinds`.
fn node_taking(dir: &Scratch, core: &Mock, kinds: &str, extra: &[&str]) -> Node {
    let (key, allow) = (dir.path("secret.key").to_string_lossy().into_owned(), allow(dir));
    let mut args =
        vec!["--kinds", kinds, "--machine", MACHINE, "--key-file", &key, "--allow-file", &allow, "--shell", "/bin/sh"];
    args.extend_from_slice(extra);
    Node::start(dir, &core.url(), TOKEN, &args)
}

fn open_shell(job: i64, id: &str, app: &App, folder: &Path) -> Value {
    json!({"t": "command", "id": job, "kind": "terminal.open", "params": {
        "terminal": id, "kind": "shell", "folder": folder, "cols": 100, "rows": 30, "sealed_key": app.sealed, "keys": true}})
}

/// Whether a process is still there.
fn alive(pid: i32) -> bool {
    // SAFETY: signal 0 only asks whether it exists
    unsafe { libc::kill(pid, 0) == 0 }
}

// ------------------------------------------------------------------------------- shells

#[tokio::test]
async fn a_shell_types_resizes_and_closes_without_logging_a_byte() {
    let dir = Scratch::new("tshell");
    let mut core = Mock::start(Opts::default()).await;
    let node = node(&dir, &core, &[]);
    let (_, hello, _, ctl) = core.hello(5.0).await.expect("hello");
    assert_eq!(hello["kinds"], json!(["node_ping", "terminal.open", "session.answer"]));
    let mut app = App::new(&dir.path("secret.key"), 1, "shell");

    ctl.send(Ctl::Send(open_shell(501, "term_s1", &app, &dir.0))).unwrap();
    let opened = ctl_frame(&mut core, "term_s1", "opened", 5.0).await;
    assert_eq!((opened["cols"].clone(), opened["rows"].clone()), (json!(100), json!(30)));

    // keys in, output back; the shell is in the folder asked for, a login shell with a clean environment
    let mut screen = Screen::new();
    ctl.send(Ctl::Send(app.frame("term_s1", "echo HELLO_$((6*7)) \"$PWD\" \"${MB_NODE_LOG:-clean}\"\n"))).unwrap();
    screen.until(&mut core, &app, "term_s1", "HELLO_42", 10.0).await.unwrap();
    let folder = dir.0.canonicalize().unwrap();
    screen.until(&mut core, &app, "term_s1", &format!("HELLO_42 {} clean", folder.display()), 5.0).await.unwrap();
    // an empty frame is the app still being there: nothing's typed, and the next frame follows on
    ctl.send(Ctl::Send(app.frame("term_s1", ""))).unwrap();
    ctl.send(Ctl::Send(app.frame("term_s1", "echo YES_$((2+2))\n"))).unwrap();
    screen.until(&mut core, &app, "term_s1", "YES_4", 5.0).await.unwrap();
    // 24-bit colour, said as Ghostty says it, so Neovim turns on termguicolors (James, thread 4841 [6896])
    ctl.send(Ctl::Send(app.frame("term_s1", "echo COLOURS_$((1+1)) $TERM $COLORTERM $TERM_PROGRAM\n"))).unwrap();
    screen.until(&mut core, &app, "term_s1", "COLOURS_2 xterm-256color truecolor Pointman", 5.0).await.unwrap();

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
    let mut app2 = App::new(&dir.path("secret.key"), 3, "shell");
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
    for secret in ["HELLO", "YES_", "stty", "LATE", &app.sealed] {
        assert!(!log.contains(secret), "{secret:?} is in the log:\n{log}");
    }
}

/// The node's next Needs you report whose records are `want` (id and state each), and that report's records.
async fn records(core: &mut Mock, want: &[(&str, &str)]) -> Vec<Value> {
    let want: Vec<(String, String)> = want.iter().map(|(i, s)| (i.to_string(), s.to_string())).collect();
    let f = core
        .call(10.0, |f| {
            f["path"] == "/v1/node/needs"
                && f["body"]["records"].as_array().is_some_and(|rs| {
                    rs.iter()
                        .map(|r| (r["id"].as_str().unwrap_or("").to_string(), r["state"].as_str().unwrap_or("").to_string()))
                        .collect::<Vec<_>>()
                        == want
                })
        })
        .await
        .unwrap_or_else(|| panic!("no report of {want:?}"));
    f["body"]["records"].as_array().unwrap().clone()
}

/// What a program in a shell says with OSC 7501 reaches core as the node's Needs you records (osc7501.rs,
/// needlink.rs, needs.rs): the whole set when it changes, with the process's incarnation and a rev; a new prompt
/// (OSC 133 A) ends what was blocked; the query is answered into the shell; a closed terminal's records go.
#[tokio::test]
async fn osc_7501_in_a_shell_reaches_core_as_records() {
    let dir = Scratch::new("tneeds");
    let mut core = Mock::start(Opts::default()).await;
    let _node = node(&dir, &core, &[]);
    let (_, _, _, ctl) = core.hello(5.0).await.expect("hello");
    // first, once shells left by a node before are carried on (10 s), the empty set: what it had is gone
    let first = core.call(20.0, |f| f["method"] == "PUT" && f["path"] == "/v1/node/needs").await.expect("a report");
    assert_eq!(first["body"]["records"], json!([]));
    assert_eq!(first["body"]["rev"], 1);
    let incarnation = first["body"]["incarnation"].as_u64().unwrap();
    assert!(incarnation > 1_700_000_000_000, "unix ms: {incarnation}");

    let mut app = App::new(&dir.path("secret.key"), 5, "shell");
    ctl.send(Ctl::Send(open_shell(511, "term_n1", &app, &dir.0))).unwrap();
    ctl_frame(&mut core, "term_n1", "opened", 5.0).await;

    // a program is blocked on the person, then the prompt comes back
    let title = B64.encode("terraform apply");
    let blocked =
        format!("printf '\\033]7501;state=blocked:kind=permission:app=terraform:id=apply:title={title}\\033\\\\'\n");
    ctl.send(Ctl::Send(app.frame("term_n1", &blocked))).unwrap();
    let got = records(&mut core, &[("testbox/terminals/term_n1/id/apply", "blocked")]).await;
    assert_eq!((got[0]["kind"].clone(), got[0]["app"].clone()), (json!("permission"), json!("terraform")));
    assert!(got[0]["title"].as_str().unwrap().starts_with("terraform apply in "), "{}", got[0]);
    assert_eq!(got[0]["action"], json!({"label": "Open the terminal", "open": "pointman://terminal/term_n1"}));
    ctl.send(Ctl::Send(app.frame("term_n1", "printf '\\033]133;A\\007'\n"))).unwrap();
    records(&mut core, &[]).await;

    // the query is answered into the shell: the shell reads the answer, and says so with a record of its own
    let ask = "stty -icanon -echo min 0 time 20; printf '\\033]7501;?\\007'; r=$(dd bs=200 count=1 2>/dev/null); \
               stty icanon echo; case \"$r\" in *'7501;?'*) printf '\\033]7501;state=done:id=heard\\007';; esac\n";
    ctl.send(Ctl::Send(app.frame("term_n1", ask))).unwrap();
    records(&mut core, &[("testbox/terminals/term_n1/id/heard", "done")]).await;

    // done stays at a prompt; with no id it's the terminal's root; closing the terminal takes them all
    let done = format!("printf '\\033]7501;state=error:msg={}\\007'\n", B64.encode("build failed"));
    ctl.send(Ctl::Send(app.frame("term_n1", &done))).unwrap();
    let got = records(
        &mut core,
        &[("testbox/terminals/term_n1/id/heard", "done"), ("testbox/terminals/term_n1/root", "error")],
    )
    .await;
    assert_eq!(got[1]["msg"], "build failed");
    ctl.send(Ctl::Send(json!({"t": "term_ctl", "id": "term_n1", "op": "close", "reason": "done"}))).unwrap();
    let last = core
        .call(10.0, |f| f["path"] == "/v1/node/needs" && f["body"]["records"] == json!([]))
        .await
        .expect("an empty set");
    assert_eq!(last["body"]["incarnation"].as_u64(), Some(incarnation));
    assert!(last["body"]["rev"].as_u64().unwrap() > 1);
}

/// The app's frames are taken in seq order, whichever path brings them (Direct paths): one again is
/// dropped, one early waits up to 2 s for the gap to fill, then the node carries on past it. One that
/// doesn't open is someone else's, and the terminal closes (shipwright's review).
#[tokio::test]
async fn frames_are_taken_once_in_order_and_only_under_the_key() {
    let dir = Scratch::new("tturn");
    let mut core = Mock::start(Opts::default()).await;
    let node = node(&dir, &core, &[]);
    let (_, _, _, ctl) = core.hello(5.0).await.unwrap();

    // the same frame again: typed once
    let mut app = App::new(&dir.path("secret.key"), 41, "shell");
    ctl.send(Ctl::Send(open_shell(510, "term_f1", &app, &dir.0))).unwrap();
    ctl_frame(&mut core, "term_f1", "opened", 5.0).await;
    ctl.send(Ctl::Send(app.frame("term_f1", "echo ONCE_$((1+1))\n"))).unwrap();
    ctl.send(Ctl::Send(app.frame_at("term_f1", 0, b"echo ONCE_$((1+1))\n"))).unwrap();
    ctl.send(Ctl::Send(app.frame("term_f1", "echo NEXT_$((2+1))\n"))).unwrap();
    let mut screen = Screen::new();
    screen.until(&mut core, &app, "term_f1", "NEXT_3", 10.0).await.unwrap();
    assert_eq!(screen.out.matches("ONCE_2").count(), 1, "{}", screen.out);

    // one early (5 when 0 is due): held, then taken once 2 s have passed without 0 to 4
    let app = App::new(&dir.path("secret.key"), 42, "shell");
    ctl.send(Ctl::Send(open_shell(511, "term_f2", &app, &dir.0))).unwrap();
    ctl_frame(&mut core, "term_f2", "opened", 5.0).await;
    let sent = tokio::time::Instant::now();
    ctl.send(Ctl::Send(app.frame_at("term_f2", 5, b"echo EARLY_$((2+2))\n"))).unwrap();
    let mut screen = Screen::new();
    screen.until(&mut core, &app, "term_f2", "EARLY_4", 10.0).await.unwrap();
    assert!(sent.elapsed() >= Duration::from_millis(1800), "taken after {:?}", sent.elapsed());
    // and one of the gap, late, isn't typed
    ctl.send(Ctl::Send(app.frame_at("term_f2", 2, b"echo LATE_$((2+3))\n"))).unwrap();
    ctl.send(Ctl::Send(app.frame_at("term_f2", 6, b"echo AFTER_$((3+3))\n"))).unwrap();
    screen.until(&mut core, &app, "term_f2", "AFTER_6", 10.0).await.unwrap();
    assert!(!screen.out.contains("LATE_5"), "{}", screen.out);

    // one under another key closes it
    let app = App::new(&dir.path("secret.key"), 43, "shell");
    ctl.send(Ctl::Send(open_shell(512, "term_f3", &app, &dir.0))).unwrap();
    ctl_frame(&mut core, "term_f3", "opened", 5.0).await;
    let nope = App::new(&dir.path("secret.key"), 99, "shell").frame_at("term_f3", 0, b"echo NOPE_$((1+1))\n");
    ctl.send(Ctl::Send(nope)).unwrap();
    let mut screen = Screen::new();
    let why = screen.until(&mut core, &app, "term_f3", "never shown", 5.0).await.unwrap_err();
    assert_eq!(why, "a frame that doesn't open with its key");
    assert!(!screen.out.contains("NOPE_2"), "{}", screen.out);

    let log = node.log_text();
    assert!(log.contains("terminal term_f1: frame 0 came again or late, dropped"), "{log}");
    assert!(log.contains("terminal term_f2: frames 0 to 4 never came; on from 5"), "{log}");
    assert!(log.contains("terminal term_f2: frame 2 came again or late, dropped"), "{log}");
    assert!(log.contains("frame 0 doesn't open with its key"), "{log}");
}

#[tokio::test]
async fn terminals_open_with_no_allowlist_and_keys_are_one_use() {
    let dir = Scratch::new("trefuse");
    let mut core = Mock::start(Opts::default()).await;
    let _node = node(&dir, &core, &[]);
    let (_, _, _, ctl) = core.hello(5.0).await.unwrap();
    let app = App::new(&dir.path("secret.key"), 4, "shell");

    // an allowlist that isn't valid refuses everything (the file is read at each open)
    std::fs::write(dir.path("allow.toml"), "terminals = [\"shell\"\n").unwrap();
    ctl.send(Ctl::Send(open_shell(612, "term_r12", &App::new(&dir.path("secret.key"), 31, "shell"), &dir.0))).unwrap();
    assert!(report(&mut core, 612).await["message"].as_str().unwrap().contains("isn't valid"));

    // an old `terminals` that names no kind is ignored: both open on every node (James, thread 649 [12181])
    std::fs::write(dir.path("allow.toml"), "terminals = []\n").unwrap();
    ctl.send(Ctl::Send(open_shell(602, "term_r2", &app, &dir.0))).unwrap();
    ctl_frame(&mut core, "term_r2", "opened", 5.0).await;
    // the same key again, even for another id: refused
    ctl.send(Ctl::Send(open_shell(603, "term_r3", &app, &dir.0))).unwrap();
    let failed = report(&mut core, 603).await;
    assert!(failed["message"].as_str().unwrap().contains("used before"), "{failed}");
    // keys that don't open here: sealed to another machine's key, for another machine's name, or for another kind
    for (n, other) in [
        App::new(&dir.path("other.key"), 5, "shell"),
        App::for_machine(&dir.path("secret.key"), 6, "otherbox", "shell"),
        App::new(&dir.path("secret.key"), 7, "session"),
    ]
    .iter()
    .enumerate()
    {
        let job = 604 + n as i64;
        ctl.send(Ctl::Send(open_shell(job, &format!("term_r4{n}"), other, &dir.0))).unwrap();
        let failed = report(&mut core, job).await;
        assert!(failed["message"].as_str().unwrap().starts_with("the terminal's key:"), "{failed}");
    }
    // nor a command for another machine
    let mut cmd = open_shell(608, "term_r8", &App::new(&dir.path("secret.key"), 32, "shell"), &dir.0);
    cmd["machine"] = json!("elsewhere");
    ctl.send(Ctl::Send(cmd)).unwrap();
    assert!(report(&mut core, 608).await["message"].as_str().unwrap().contains("for machine elsewhere"));
    // nor a session with no agent here
    let s = App::new(&dir.path("secret.key"), 33, "session");
    ctl.send(Ctl::Send(json!({"t": "command", "id": 609, "kind": "terminal.open", "params": {
        "terminal": "term_r9", "kind": "session", "handle": "scene", "sealed_key": s.sealed}})))
        .unwrap();
    assert_eq!(report(&mut core, 609).await["status"], "failed");

    // eight at most, and an id that's open isn't opened again
    for n in 0..7u8 {
        let a = App::new(&dir.path("secret.key"), 50 + n, "shell");
        ctl.send(Ctl::Send(open_shell(620 + n as i64, &format!("term_c{n}"), &a, &dir.0))).unwrap();
        ctl_frame(&mut core, &format!("term_c{n}"), "opened", 5.0).await;
    }
    let ninth = App::new(&dir.path("secret.key"), 60, "shell");
    ctl.send(Ctl::Send(open_shell(630, "term_c9", &ninth, &dir.0))).unwrap();
    assert!(report(&mut core, 630).await["message"].as_str().unwrap().contains("8 terminals open already"));
    ctl.send(Ctl::Send(json!({"t": "term_ctl", "id": "term_c0", "op": "close", "reason": "room"}))).unwrap();
    ctl_frame(&mut core, "term_c0", "closed", 5.0).await;
    let again = App::new(&dir.path("secret.key"), 61, "shell");
    ctl.send(Ctl::Send(open_shell(631, "term_c1", &again, &dir.0))).unwrap();
    assert!(report(&mut core, 631).await["message"].as_str().unwrap().contains("already open"));
}

/// Whether a `closed` comes for a terminal within `secs`.
async fn closes_within(core: &mut Mock, id: &str, secs: f64) -> bool {
    core.wait(secs, |e| match e {
        Event::Frame { frame, .. } if frame["t"] == "term_ctl" && frame["id"] == id && frame["op"] == "closed" => {
            Some(())
        }
        _ => None,
    })
    .await
    .is_some()
}

/// James (6653 [7831]): a shell is kept while no app looks, for its app to come back to: no idle close.
#[tokio::test]
async fn a_shell_stays_while_no_app_looks_and_a_lost_stream_closes_the_rest() {
    let dir = Scratch::new("tidle");
    let mut core = Mock::start(Opts::default()).await;
    let node = node(&dir, &core, &["--terminal-idle-secs", "2"]);
    let (_, _, _, ctl) = core.hello(5.0).await.unwrap();

    // nothing from the app for twice the idle time, printing all the while: still open
    let mut app = App::new(&dir.path("secret.key"), 7, "shell");
    ctl.send(Ctl::Send(open_shell(701, "term_i1", &app, &dir.0))).unwrap();
    ctl_frame(&mut core, "term_i1", "opened", 5.0).await;
    ctl.send(Ctl::Send(app.frame("term_i1", "while :; do echo tick; sleep 0.2; done\n"))).unwrap();
    assert!(!closes_within(&mut core, "term_i1", 5.0).await, "a shell doesn't close as idle:\n{}", node.log_text());

    // a cancelled job closes its terminal
    let app = App::new(&dir.path("secret.key"), 10, "shell");
    ctl.send(Ctl::Send(open_shell(703, "term_i3", &app, &dir.0))).unwrap();
    ctl_frame(&mut core, "term_i3", "opened", 5.0).await;
    ctl.send(Ctl::Send(json!({"t": "cancel", "id": 703}))).unwrap();
    let closed = ctl_frame(&mut core, "term_i3", "closed", 5.0).await;
    assert_eq!(closed["reason"], "cancelled");
    assert_eq!(report(&mut core, 703).await["status"], "cancelled");

    let app = App::new(&dir.path("secret.key"), 8, "shell");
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

/// A session (an agent's pane, read-only) still closes when no app has looked for the idle time.
#[tokio::test]
async fn a_session_still_closes_as_idle() {
    let dir = Scratch::new("tsidle");
    let mut core = Mock::start(Opts::default()).await;
    let (key, allow) = (dir.path("secret.key").to_string_lossy().into_owned(), allow(&dir));
    let args = ["--kinds", "terminal.open", "--machine", MACHINE, "--key-file", &key, "--allow-file", &allow];
    let more = ["--terminal-idle-secs", "2", "--shell", "/bin/sh"];
    let node = Node::start(&dir, &core.url(), TOKEN, &[&args[..], &more[..]].concat());
    let (_, _, _, ctl) = core.hello(5.0).await.unwrap();
    node.socket_ready().await;
    let pane = scene_session(&dir, &node, "> ").await;
    hook(&node, &pane, "UserPromptSubmit", json!({}));
    let app = App::new(&dir.path("secret.key"), 11, "session");
    ctl.send(Ctl::Send(json!({"t": "command", "id": 940, "kind": "terminal.open", "params": {
        "terminal": "term_si1", "kind": "session", "handle": "scene", "cols": 80, "rows": 24,
        "sealed_key": app.sealed, "keys": false}})))
        .unwrap();
    ctl_frame(&mut core, "term_si1", "opened", 5.0).await;
    assert_eq!(ctl_frame(&mut core, "term_si1", "closed", 10.0).await["reason"], "idle");
}

/// James (6653 [7831]), ttyapp's interface ([7832], [7836]): the app comes back to the shell it left.
/// `reattach` moves it into its next epoch, the app hears `resumed` with `screen`, and the screen comes
/// whole under the new key, scrollback first. A frame the app sealed before it is dropped, not taken as a
/// stranger's; typing goes on under the new key. A reattach for one the node doesn't have says it's gone.
#[tokio::test]
async fn an_app_comes_back_to_the_shell_it_left() {
    let dir = Scratch::new("treattach");
    let mut core = Mock::start(Opts::default()).await;
    let node = node(&dir, &core, &["--terminal-idle-secs", "1"]);
    let (_, _, _, ctl) = core.hello(5.0).await.unwrap();
    let (id, byte) = ("term_b1", 107);
    let mut app = App::new(&dir.path("secret.key"), byte, "shell");
    ctl.send(Ctl::Send(open_shell(930, id, &app, &dir.0))).unwrap();
    ctl_frame(&mut core, id, "opened", 5.0).await;
    let cmd = "printf 'KEPT_%s\\n' $((6*7)); for i in $(seq 1 60); do echo row$i; done; echo DONE_$((2+3))\n";
    ctl.send(Ctl::Send(app.frame(id, cmd))).unwrap();
    Screen::new().until(&mut core, &app, id, "DONE_5", 10.0).await.unwrap();

    // away for longer than the idle time; a frame sealed now comes late, after it's back
    assert!(!closes_within(&mut core, id, 3.0).await, "kept while away:\n{}", node.log_text());
    let late = app.frame(id, "echo STALE_$((1+1))\n");
    ctl.send(Ctl::Send(json!({"t": "term_ctl", "id": id, "op": "reattach"}))).unwrap();
    let resumed = ctl_frame(&mut core, id, "resumed", 10.0).await;
    assert_eq!((resumed["epoch"].clone(), resumed["screen"].clone()), (json!(1), json!(true)), "{resumed}");
    ctl.send(Ctl::Send(late)).unwrap();

    // drawn again whole under epoch 1's key, from seq 0: the scrollback's KEPT_42 too
    app.enter_epoch(&[byte; 32], 1);
    let mut screen = Screen::new();
    screen.until(&mut core, &app, id, "row60", 10.0).await.unwrap();
    assert!(screen.out.contains("KEPT_42"), "the scrollback comes first: {:?}", screen.out);
    ctl.send(Ctl::Send(app.frame(id, "echo AFTER_$((1+1))\n"))).unwrap();
    screen.until(&mut core, &app, id, "AFTER_2", 10.0).await.unwrap();
    assert!(!screen.out.contains("STALE_2"), "the late frame was dropped: {:?}", screen.out);
    assert!(node.log_text().contains(&format!("terminal {id}: its app is back, in epoch 1")), "{}", node.log_text());

    ctl.send(Ctl::Send(json!({"t": "term_ctl", "id": "term_b9", "op": "reattach"}))).unwrap();
    assert_eq!(ctl_frame(&mut core, "term_b9", "closed", 5.0).await["reason"], "not open on its machine");
}

/// shipwright's review: closing hangs up the shell's whole session, a job that ignores the hangup too.
#[tokio::test]
async fn closing_ends_every_job_the_shell_started() {
    let dir = Scratch::new("tjobs");
    let mut core = Mock::start(Opts::default()).await;
    let _node = node(&dir, &core, &[]);
    let (_, _, _, ctl) = core.hello(5.0).await.unwrap();
    let mut app = App::new(&dir.path("secret.key"), 70, "shell");
    ctl.send(Ctl::Send(open_shell(720, "term_j1", &app, &dir.0))).unwrap();
    ctl_frame(&mut core, "term_j1", "opened", 5.0).await;
    let mut screen = Screen::new();
    // (the quotes keep the typed line, which the terminal echoes, from reading as the answer)
    // ($! before a space: an interactive shell's history expansion leaves it be)
    ctl.send(Ctl::Send(app.frame("term_j1", "(trap '' HUP; exec sleep 300) & echo 'P''ID='$! 'E''ND'\n"))).unwrap();
    screen.until(&mut core, &app, "term_j1", " END", 10.0).await.unwrap();
    let pid: i32 = screen.out.rsplit("PID=").next().unwrap().split(" END").next().unwrap().trim().parse().unwrap();
    assert!(alive(pid), "the job runs");
    ctl.send(Ctl::Send(json!({"t": "term_ctl", "id": "term_j1", "op": "close", "reason": "bye"}))).unwrap();
    ctl_frame(&mut core, "term_j1", "closed", 5.0).await;
    for _ in 0..60 {
        if !alive(pid) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("job {pid} outlived its terminal");
}

// ------------------------------------------------------------------------------- an agent's session

/// The stand-in (tests/fixtures/standin_claude.rs), compiled into `<dir>/bin/claude`.
fn standin(dir: &Scratch) -> std::path::PathBuf {
    let src = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/standin_claude.rs");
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

/// One op on the node's socket.
async fn op(socket: &Path, v: Value) -> Value {
    let s = tokio::net::UnixStream::connect(socket).await.unwrap();
    let (r, mut w) = s.into_split();
    w.write_all(format!("{v}\n").as_bytes()).await.unwrap();
    let mut lines = BufReader::new(r).lines();
    let line = tokio::time::timeout(Duration::from_secs(60), lines.next_line()).await.unwrap().unwrap().unwrap();
    serde_json::from_str(&line).unwrap()
}

const SCENE_SID: &str = "5c1e7e2a-0d4e-4f5a-8b6c-7d8e9f0a1b2c";

/// `@scene`'s resident session, in a keeper of the node's own: the stand-in's `--pane`, showing `screen` (a test
/// changes it with [`draw`]), idle as its hooks say. Its pane.
async fn scene_session(dir: &Scratch, node: &Node, screen: &str) -> String {
    let standin = standin(dir);
    let folder = dir.path("scene");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join(".standin-screen"), screen).unwrap();
    let exe = env!("CARGO_BIN_EXE_pointman");
    let command = format!("'{exe}' hook --socket '{}' SessionStart || true", node.socket.display());
    let settings = json!({"hooks": {"SessionStart": [{"hooks": [{"type": "command", "command": command}]}]}});
    let argv = json!([standin, "--pane", "--settings", settings.to_string(), "--session-id", SCENE_SID]);
    let started = op(
        &node.socket,
        json!({"id": 1, "op": "session.start", "agent": {"name": "scene"}, "folder": folder, "argv": argv, "env": {}}),
    )
    .await;
    assert_eq!(started["state"], "idle", "{started}\n{}", node.log_text());
    started["pane"].as_str().unwrap().to_string()
}

/// What `@scene`'s screen shows from now on.
fn draw(dir: &Scratch, screen: &str) {
    std::fs::write(dir.path("scene/.standin-screen"), screen).unwrap();
}

/// What's been typed into `@scene`'s session.
fn typed(dir: &Scratch) -> String {
    String::from_utf8_lossy(&std::fs::read(dir.path("scene/.standin-typed")).unwrap_or_default()).into_owned()
}

/// What `@scene`'s Claude Code hooks would say: its state.
fn hook(node: &Node, pane: &str, event: &str, more: Value) {
    use std::io::Write as _;
    let mut input = json!({"session_id": SCENE_SID, "hook_event_name": event});
    for (k, v) in more.as_object().unwrap() {
        input[k] = v.clone();
    }
    let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_pointman"))
        .args(["hook", event, "--socket"])
        .arg(&node.socket)
        .env("POINTMAN_PANE", pane)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(input.to_string().as_bytes()).unwrap();
    assert!(child.wait().unwrap().success());
}

async fn state_of(node: &Node) -> String {
    op(&node.socket, json!({"id": 2, "op": "session.status", "agent": {"name": "scene"}})).await["state"]
        .as_str()
        .unwrap_or_default()
        .to_string()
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

/// The node for an agent's session, with `kinds` and its allowlist.
fn node_for_sessions(dir: &Scratch, core: &Mock, kinds: &str, allow: &str) -> Node {
    let key = dir.path("secret.key").to_string_lossy().into_owned();
    Node::start(
        dir,
        &core.url(),
        TOKEN,
        &["--kinds", kinds, "--machine", MACHINE, "--key-file", &key, "--allow-file", allow, "--shell", "/bin/sh"],
    )
}

fn answer(job: i64, question: &str, pane: &str, key: &str) -> Value {
    json!({"t": "command", "id": job, "kind": "session.answer", "params": {
        "question": question, "handle": "scene", "pane": pane, "key": key}})
}

#[tokio::test]
async fn questions_become_cards_and_answers_choose_on_screen() {
    let dir = Scratch::new("tq");
    let mut core = Mock::start(Opts::default()).await;
    let allow = allow_with(&dir, false);
    let node = node_for_sessions(&dir, &core, "terminal.open,session.answer", &allow);
    let (_, _, _, ctl) = core.hello(5.0).await.unwrap();
    node.socket_ready().await;
    let pane = scene_session(&dir, &node, ASKING).await;
    hook(&node, &pane, "PermissionRequest", json!({"tool_name": "Bash"}));
    // what it asks, once a question is drawn: blocked, as its hooks say
    let ask = |screen: &str| {
        draw(&dir, screen);
        std::thread::sleep(Duration::from_millis(300));
        hook(&node, &pane, "PermissionRequest", json!({"tool_name": "Bash"}));
    };
    let typed_now = || async {
        for _ in 0..40 {
            let t = typed(&dir);
            if !t.is_empty() {
                return t;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        typed(&dir)
    };

    // off unless this machine says so (shipwright's review, B5): nothing goes to core, nothing's typed
    tokio::time::sleep(Duration::from_millis(2000)).await;
    assert!(core.history.lock().unwrap().iter().all(|f| f["path"] != "/v1/node/questions"));
    ctl.send(Ctl::Send(answer(800, "q_1", &pane, "1"))).unwrap();
    assert!(report(&mut core, 800).await["message"].as_str().unwrap().contains("questions = true"));
    allow_with(&dir, true);

    // the question comes to core once, as read off the screen, without the option that stops it asking
    let posted =
        core.call(10.0, |f| f["path"] == "/v1/node/questions").await.unwrap_or_else(|| panic!("{}", node.log_text()));
    let q = &posted["body"];
    // the agent, which has one session: core posts it where the agent is at work
    assert_eq!((q["handle"].clone(), q["pane"].clone()), (json!("scene"), json!(pane)));
    assert!(q.get("thread").is_none(), "{q}");
    assert_eq!(q["kind"], "permission");
    assert_eq!(q["text"], "Bash command\n\n  gh auth status\n\nDo you want to proceed?");
    assert_eq!(
        q["options"],
        json!([{"key": "1", "label": "Yes"}, {"key": "3", "label": "No, and tell Claude what to do differently (esc)"}])
    );
    let id = core.history.lock().unwrap().len();
    tokio::time::sleep(Duration::from_millis(1600)).await;
    let posts = core.history.lock().unwrap().iter().skip(id).filter(|f| f["path"] == "/v1/node/questions").count();
    assert_eq!(posts, 0, "sent once while it's the same question");
    let qid = "q_1";

    // an answer that isn't an option, one that would stop it asking, or one for another question: nothing typed
    ctl.send(Ctl::Send(answer(801, qid, &pane, "9"))).unwrap();
    assert!(report(&mut core, 801).await["message"].as_str().unwrap().contains("isn't one of"));
    ctl.send(Ctl::Send(answer(807, qid, &pane, "2"))).unwrap();
    assert!(report(&mut core, 807).await["message"].as_str().unwrap().contains("would stop it asking"));
    ctl.send(Ctl::Send(answer(802, "q_99", &pane, "1"))).unwrap();
    assert!(report(&mut core, 802).await["message"].as_str().unwrap().contains("isn't open"));
    assert!(typed(&dir).is_empty());

    // two taps at once: one is typed, a tap on "No" (down twice, then Enter), and the other is refused
    ctl.send(Ctl::Send(answer(803, qid, &pane, "3"))).unwrap();
    ctl.send(Ctl::Send(answer(804, qid, &pane, "1"))).unwrap();
    let (a, b) = (report(&mut core, 803).await, report(&mut core, 804).await);
    assert_eq!([&a["status"], &b["status"]].iter().filter(|s| **s == "done").count(), 1, "{a} {b}");
    let refused = if a["status"] == "done" { &b } else { &a };
    assert!(refused["message"].as_str().unwrap().contains("answered already"), "{refused}");
    let once = typed_now().await;
    assert!(once == "\x1b[B\x1b[B\r" || once == "\r", "typed once, as the keys choose: {once:?}");

    // it stops asking: an answered card isn't marked gone
    hook(&node, &pane, "PostToolUse", json!({"tool_name": "Bash"}));
    tokio::time::sleep(Duration::from_millis(2000)).await;
    assert!(core.history.lock().unwrap().iter().all(|f| f["path"] != format!("/v1/node/questions/{qid}")));

    // a new question, and it's answered at the machine instead: gone
    ask(&ASKING.replace("gh auth status", "ls ~"));
    let posted = core.call(10.0, |f| f["path"] == "/v1/node/questions").await.unwrap();
    assert!(posted["body"]["text"].as_str().unwrap().contains("ls ~"));
    tokio::time::sleep(Duration::from_millis(300)).await;
    hook(&node, &pane, "Stop", json!({}));
    let gone = core
        .call(10.0, |f| f["path"] == "/v1/node/questions/q_2")
        .await
        .unwrap_or_else(|| panic!("{}", node.log_text()));
    assert_eq!((gone["method"].clone(), gone["body"].clone()), (json!("PATCH"), json!({"state": "gone"})));

    // another: an answer for it after the screen changed types nothing
    ask(&ASKING.replace("gh auth status", "rm -rf build"));
    core.call(10.0, |f| f["path"] == "/v1/node/questions").await.unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    draw(&dir, &ASKING.replace("gh auth status", "rm -rf /"));
    tokio::time::sleep(Duration::from_millis(300)).await;
    ctl.send(Ctl::Send(answer(805, "q_3", &pane, "1"))).unwrap();
    let r = report(&mut core, 805).await;
    let m = r["message"].as_str().unwrap();
    assert!(m.contains("changed") || m.contains("isn't open"), "{r}");
    assert_eq!(typed(&dir), once, "nothing more typed");

    // switched off: what's on a card is gone
    let next = core.call(10.0, |f| f["path"] == "/v1/node/questions").await.unwrap();
    assert!(next["body"]["text"].as_str().unwrap().contains("rm -rf /"));
    allow_with(&dir, false);
    let gone = core.call(10.0, |f| f["path"] == "/v1/node/questions/q_4").await.unwrap();
    assert_eq!(gone["body"], json!({"state": "gone"}));
    // the question is never in the log
    assert!(!node.log_text().contains("gh auth status"), "{}", node.log_text());
}

#[tokio::test]
async fn a_session_is_watched_then_typed_into_after_keys_on() {
    let dir = Scratch::new("tsess");
    let mut core = Mock::start(Opts::default()).await;
    let allow = allow(&dir);
    let node = node_for_sessions(&dir, &core, "terminal.open", &allow);
    let (_, _, _, ctl) = core.hello(5.0).await.unwrap();
    node.socket_ready().await;
    let pane = scene_session(&dir, &node, "⏺ Reading the files\n  \x1b[1mYes\x1b[0m, three of them\n> ").await;
    hook(&node, &pane, "UserPromptSubmit", json!({}));
    let mut app = App::new(&dir.path("secret.key"), 9, "session");
    // the agent's one session here
    ctl.send(Ctl::Send(json!({"t": "command", "id": 901, "kind": "terminal.open", "params": {
        "terminal": "term_w1", "kind": "session", "handle": "scene", "cols": 80, "rows": 24,
        "sealed_key": app.sealed, "keys": true}})))
        .unwrap();
    // the session's own size, not the app's
    let opened = ctl_frame(&mut core, "term_w1", "opened", 5.0).await;
    assert_eq!((opened["cols"].clone(), opened["rows"].clone()), (json!(120), json!(40)));

    // the whole screen first, colours and all
    let mut screen = Screen::new();
    screen.until(&mut core, &app, "term_w1", ", three of them", 5.0).await.unwrap();
    assert!(screen.out.starts_with("\x1b[?25l\x1b[0m\x1b[2J\x1b[1;1H⏺ Reading the files"), "{:?}", screen.out);
    assert!(screen.out.contains("\x1b[2;1H  \x1b[1mYes"), "bold as it was drawn: {:?}", screen.out);
    // then only the row that changed
    draw(&dir, "⏺ Reading the files\n  Done.\n> ");
    let before = screen.out.len();
    screen.until(&mut core, &app, "term_w1", "Done.", 5.0).await.unwrap();
    assert_eq!(&screen.out[before..], "\x1b[2;1H\x1b[0m\x1b[2K  Done.\x1b[0m");

    // read-only: keys go nowhere until the opener takes them (the open's keys: true doesn't count)
    ctl.send(Ctl::Send(app.frame("term_w1", "no\r"))).unwrap();
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert!(typed(&dir).is_empty());
    ctl.send(Ctl::Send(json!({"t": "term_ctl", "id": "term_w1", "op": "keys", "on": true}))).unwrap();
    ctl.send(Ctl::Send(app.frame("term_w1", "hi\x1b[A\r"))).unwrap();
    // a character split across two frames arrives whole
    let e = "é".as_bytes();
    ctl.send(Ctl::Send(app.frame_bytes("term_w1", &e[..1]))).unwrap();
    ctl.send(Ctl::Send(app.frame_bytes("term_w1", &e[1..]))).unwrap();
    for _ in 0..40 {
        if typed(&dir).ends_with('é') {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(typed(&dir), "hi\x1b[A\ré", "keys as the keyboard sends them");

    // the session ends: typing stops, and the terminal closes
    std::fs::write(dir.path("scene/.standin-exit"), "").unwrap();
    for _ in 0..50 {
        if state_of(&node).await == "exited" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    ctl.send(Ctl::Send(app.frame("term_w1", "rm -rf ~\r"))).unwrap();
    let closed = ctl_frame(&mut core, "term_w1", "closed", 8.0).await;
    assert_eq!(closed["reason"], "the agent's session ended");
    assert_eq!(typed(&dir), "hi\x1b[A\ré", "nothing typed after it ended");
    let done = report(&mut core, 901).await;
    assert_eq!(done["status"], "done", "{done}");
    assert_eq!((done["result"]["handle"].clone(), done["result"]["pane"].clone()), (json!("scene"), json!(pane)));
    assert!(done["result"].get("thread").is_none(), "{done}");
    let log = node.log_text();
    assert!(!log.contains("Reading the files") && !log.contains("hi\x1b"), "{log}");
}

/// A person's `pm` on this machine, in an agent's session with no core in the path (PT-12; James, thread 4555
/// [25669]): `session.screen` is the node's own copy of its terminal, and `session.keys` types into it as the
/// keyboard sends them, with core gone.
#[tokio::test]
async fn a_persons_pm_reads_and_types_into_a_session_with_core_gone() {
    let dir = Scratch::new("tspm");
    let mut core = Mock::start(Opts::default()).await;
    let node = Node::start(&dir, &core.url(), TOKEN, &["--machine", MACHINE, "--shell", "/bin/sh"]);
    core.hello(5.0).await.unwrap();
    node.socket_ready().await;
    let pane = scene_session(&dir, &node, "\x1b[1mhello\x1b[0m from @scene\r\n> ").await;
    // core goes away: from here the session's terminal is the node's alone
    drop(core);
    let sock = &node.socket;
    let screen = |id: u64| op(sock, json!({"id": id, "op": "session.screen", "pane": pane}));

    let mut shown = Value::Null;
    for _ in 0..50 {
        shown = screen(1).await;
        if shown["screen"].as_str().is_some_and(|s| s.contains("from @scene")) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let rows = shown["screen"].as_str().unwrap_or_default();
    assert!(rows.contains("hello") && rows.contains("from @scene") && rows.contains('\n'), "{shown}");
    assert!(rows.contains("\x1b["), "with its colours: {shown}");
    assert_eq!((shown["ok"].clone(), shown["state"].clone()), (json!(true), json!("idle")), "{shown}");
    assert!(shown["cols"].as_u64().unwrap() >= 80 && shown["rows"].as_u64().unwrap() >= 24, "{shown}");

    // a person's keys, as they are: a slash command, an arrow and Enter, which session.prompt never types
    let keys = "/model\x1b[A\r";
    let took = op(sock, json!({"id": 2, "op": "session.keys", "pane": pane, "keys": keys})).await;
    assert_eq!(took["ok"], true, "{took}");
    for _ in 0..50 {
        if typed(&dir) == keys {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(typed(&dir), keys, "keys as the keyboard sends them");

    // nothing to type, or nobody there: said so
    let empty = op(sock, json!({"id": 3, "op": "session.keys", "pane": pane, "keys": ""})).await;
    assert_eq!(empty["error"], "keys: what to type", "{empty}");
    let nobody = op(sock, json!({"id": 4, "op": "session.screen", "pane": "nobody-1"})).await;
    assert_eq!(nobody["error"], "no session in nobody-1", "{nobody}");

    // its program ends: the pane is a shell now, and nothing more goes in
    std::fs::write(dir.path("scene/.standin-exit"), "").unwrap();
    for _ in 0..50 {
        if screen(5).await["state"] == "exited" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let refused = op(sock, json!({"id": 6, "op": "session.keys", "pane": pane, "keys": "rm -rf ~\r"})).await;
    assert!(refused["error"].as_str().unwrap_or_default().contains("has exited"), "{refused}");
    assert_eq!(typed(&dir), keys, "nothing typed after it ended");
}

// ------------------------------------------------------------------------------- signed (MB-269)

/// A person's device: a P-256 key (as the Secure Enclave's), its fingerprint, and what it signs.
struct Phone {
    sk: p256::ecdsa::SigningKey,
    key: String,
    fp: String,
}

impl Phone {
    fn new(seed: u8) -> Phone {
        use sha2::Digest;
        let sk = p256::ecdsa::SigningKey::from_slice(&[seed; 32]).unwrap();
        let raw = sk.verifying_key().to_encoded_point(false).as_bytes().to_vec();
        let hex: String = sha2::Sha256::digest(&raw)[..8].iter().map(|b| format!("{b:02X}")).collect();
        let fp = format!("{}-{}-{}-{}", &hex[..4], &hex[4..8], &hex[8..12], &hex[12..]);
        Phone { sk, key: B64.encode(raw), fp }
    }

    /// `signed`, as the app sends it: the payload's keys sorted, no spaces.
    fn sign(&self, payload: &Value) -> Value {
        use p256::ecdsa::signature::Signer;
        let text = serde_json::to_string(payload).unwrap();
        let sig: p256::ecdsa::Signature = self.sk.sign(format!("pointman-sig-v1\n{text}").as_bytes());
        json!({"device": self.fp, "payload": text, "signature": B64.encode(sig.to_bytes())})
    }
}

fn unix_now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64
}

fn sha256_hex(b: &[u8]) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(b).iter().map(|x| format!("{x:02x}")).collect()
}

/// An allowlist with these devices pinned for ws_1 (so shell, keys and answer need a signature).
fn pinned(dir: &Scratch, questions: bool, phones: &[&Phone]) -> String {
    let file = dir.path("allow.toml");
    let devices: String = phones
        .iter()
        .map(|p| {
            format!(
                "[[devices]]\nname = \"phone\"\nkey = \"{}\"\nfingerprint = \"{}\"\nhandle = \"james\"\n",
                p.key, p.fp
            )
        })
        .collect();
    std::fs::write(&file, format!("questions = {questions}\nworkspace = \"ws_1\"\n{devices}")).unwrap();
    file.to_string_lossy().into_owned()
}

/// Sends `cmd` as job `job` and checks it's refused, saying `why`.
async fn refused(core: &mut Mock, ctl: &tokio::sync::mpsc::UnboundedSender<Ctl>, job: i64, mut cmd: Value, why: &str) {
    cmd["id"] = json!(job);
    ctl.send(Ctl::Send(cmd)).unwrap();
    let r = report(core, job).await;
    assert_eq!(r["status"], "failed", "{r}");
    assert!(r["message"].as_str().unwrap().contains(why), "{why}: {r}");
}

/// What the app signs to open a shell, and the command core sends for it.
fn open_payload(app: &App, open_id: &str, folder: &Path, nonce: u32) -> Value {
    json!({"op": "terminal.open", "ws": "ws_1", "machine": MACHINE, "ts": unix_now(), "nonce": format!("{nonce:032x}"),
           "kind": "shell", "handle": null, "thread": null, "folder": folder, "open_id": open_id,
           "sealed_key_sha256": sha256_hex(&B64.decode(&app.sealed).unwrap())})
}

fn signed_shell(job: i64, id: &str, app: &App, folder: &Path, open_id: &str, signed: Value) -> Value {
    json!({"t": "command", "id": job, "kind": "terminal.open", "params": {
        "terminal": id, "kind": "shell", "handle": null, "thread": null, "folder": folder, "cols": 100, "rows": 30,
        "sealed_key": app.sealed, "keys": true, "open_id": open_id, "signed": signed}})
}

/// S5: unsigned, an unpinned device, another key, a replay, a stale time, another machine or kind, another
/// sealed key, all refused; a signed shell takes tagged keys and sealed controls, and ignores core's
/// plaintext ones.
#[tokio::test]
async fn shells_open_only_when_a_pinned_device_signs() {
    let dir = Scratch::new("tsign");
    let mut core = Mock::start(Opts::default()).await;
    let phone = Phone::new(11);
    let stranger = Phone::new(12);
    let (key, allow) = (dir.path("secret.key").to_string_lossy().into_owned(), pinned(&dir, false, &[&phone]));
    let _node = Node::start(
        &dir,
        &core.url(),
        TOKEN,
        &[
            "--kinds",
            "terminal.open",
            "--machine",
            MACHINE,
            "--key-file",
            &key,
            "--allow-file",
            &allow,
            "--shell",
            "/bin/sh",
        ],
    );
    let (_, _, _, ctl) = core.hello(5.0).await.unwrap();
    let folder = dir.0.clone();
    let oid = "open-0123456789abcdef";

    // refused, each with why
    let app = App::new(&dir.path("secret.key"), 80, "shell");
    // unsigned
    let mut cmd = signed_shell(0, "term_g1", &app, &folder, oid, Value::Null);
    cmd["params"].as_object_mut().unwrap().remove("signed");
    refused(&mut core, &ctl, 1101, cmd, "only when one of your devices signs it").await;
    // a device that isn't pinned here
    let app = App::new(&dir.path("secret.key"), 81, "shell");
    refused(
        &mut core,
        &ctl,
        1102,
        signed_shell(0, "term_g2", &app, &folder, oid, stranger.sign(&open_payload(&app, oid, &folder, 1))),
        "hasn't joined",
    )
    .await;
    // the stranger's signature under the phone's name
    let mut s = stranger.sign(&open_payload(&app, oid, &folder, 2));
    s["device"] = json!(phone.fp);
    refused(&mut core, &ctl, 1103, signed_shell(0, "term_g3", &app, &folder, oid, s), "doesn't verify").await;
    // stale; for another machine; for a session; for another sealed key; for another open
    let mut p = open_payload(&app, oid, &folder, 3);
    p["ts"] = json!(unix_now() - 120);
    refused(&mut core, &ctl, 1104, signed_shell(0, "term_g4", &app, &folder, oid, phone.sign(&p)), "clock").await;
    let mut p = open_payload(&app, oid, &folder, 4);
    p["machine"] = json!("laptop");
    refused(&mut core, &ctl, 1105, signed_shell(0, "term_g5", &app, &folder, oid, phone.sign(&p)), "another machine")
        .await;
    let mut p = open_payload(&app, oid, &folder, 5);
    p["kind"] = json!("session");
    refused(
        &mut core,
        &ctl,
        1106,
        signed_shell(0, "term_g6", &app, &folder, oid, phone.sign(&p)),
        "doesn't match the request (kind)",
    )
    .await;
    let other_app = App::new(&dir.path("secret.key"), 82, "shell");
    refused(
        &mut core,
        &ctl,
        1107,
        signed_shell(0, "term_g7", &app, &folder, oid, phone.sign(&open_payload(&other_app, oid, &folder, 6))),
        "(sealed_key_sha256)",
    )
    .await;
    refused(
        &mut core,
        &ctl,
        1108,
        signed_shell(
            0,
            "term_g8",
            &app,
            &folder,
            "open-another-one-123",
            phone.sign(&open_payload(&app, oid, &folder, 7)),
        ),
        "(open_id)",
    )
    .await;

    // signed: it opens, and its keys come tagged
    let mut app = App::new(&dir.path("secret.key"), 83, "shell");
    let good = phone.sign(&open_payload(&app, oid, &folder, 8));
    ctl.send(Ctl::Send(signed_shell(1201, "term_g9", &app, &folder, oid, good.clone()))).unwrap();
    ctl_frame(&mut core, "term_g9", "opened", 5.0).await;
    let mut screen = Screen::new();
    ctl.send(Ctl::Send(app.frame_bytes("term_g9", b"\x00echo SIGNED_$((1+1))\n"))).unwrap();
    screen.until(&mut core, &app, "term_g9", "SIGNED_2", 10.0).await.unwrap();
    // core's plaintext keys off doesn't count; the device's sealed one does
    ctl.send(Ctl::Send(json!({"t": "term_ctl", "id": "term_g9", "op": "keys", "on": false}))).unwrap();
    ctl.send(Ctl::Send(app.frame_bytes("term_g9", b"\x00echo STILL_$((2+1))\n"))).unwrap();
    screen.until(&mut core, &app, "term_g9", "STILL_3", 5.0).await.unwrap();
    ctl.send(Ctl::Send(app.frame_bytes("term_g9", b"\x01{\"op\":\"keys\",\"on\":false}"))).unwrap();
    ctl.send(Ctl::Send(app.frame_bytes("term_g9", b"\x00echo NOPE_$((3+1))\n"))).unwrap();
    ctl.send(Ctl::Send(app.frame_bytes("term_g9", b"\x01{\"op\":\"keys\",\"on\":true}"))).unwrap();
    ctl.send(Ctl::Send(app.frame_bytes("term_g9", b"\x01{\"op\":\"resize\",\"cols\":60,\"rows\":15}"))).unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    ctl.send(Ctl::Send(app.frame_bytes("term_g9", b"\x00stty size\n"))).unwrap();
    screen.until(&mut core, &app, "term_g9", "15 60", 5.0).await.unwrap();
    assert!(!screen.out.contains("NOPE_4"), "{}", screen.out);
    ctl.send(Ctl::Send(app.frame_bytes("term_g9", b"\x01{\"op\":\"close\",\"reason\":\"from the phone\"}"))).unwrap();
    assert_eq!(ctl_frame(&mut core, "term_g9", "closed", 5.0).await["reason"], "from the phone");
    // the same signed open again: its nonce was used
    let app2 = App::new(&dir.path("secret.key"), 84, "shell");
    let mut again = signed_shell(0, "term_g10", &app2, &folder, oid, good);
    again["params"]["sealed_key"] = json!(app.sealed);
    refused(&mut core, &ctl, 1109, again, "used before").await;

    // a frame without a tag on a signed terminal closes it
    let mut app = App::new(&dir.path("secret.key"), 85, "shell");
    ctl.send(Ctl::Send(signed_shell(
        1202,
        "term_g11",
        &app,
        &folder,
        oid,
        phone.sign(&open_payload(&app, oid, &folder, 9)),
    )))
    .unwrap();
    ctl_frame(&mut core, "term_g11", "opened", 5.0).await;
    ctl.send(Ctl::Send(app.frame("term_g11", "echo untagged\n"))).unwrap();
    assert_eq!(ctl_frame(&mut core, "term_g11", "closed", 5.0).await["reason"], "a frame that isn't one");
}

/// EXT-16: a shell whose device signed a command runs it, and only it, in its folder; a command the signature
/// lacks, one that differs, or one it has and core left out is refused.
#[tokio::test]
async fn a_shell_runs_the_command_its_device_signed_and_no_other() {
    let dir = Scratch::new("tcmd");
    let mut core = Mock::start(Opts::default()).await;
    let phone = Phone::new(13);
    let (key, allow) = (dir.path("secret.key").to_string_lossy().into_owned(), pinned(&dir, false, &[&phone]));
    let _node = Node::start(
        &dir,
        &core.url(),
        TOKEN,
        &[
            "--kinds",
            "terminal.open",
            "--machine",
            MACHINE,
            "--key-file",
            &key,
            "--allow-file",
            &allow,
            "--shell",
            "/bin/sh",
        ],
    );
    let (_, _, _, ctl) = core.hello(5.0).await.unwrap();
    let folder = dir.0.clone();
    let oid = "open-0123456789abcdef";
    let line = "echo RAN_$((40+2)) \"$PWD\"; exec cat";
    let signing = |app: &App, nonce: u32, command: Option<&str>| {
        let mut p = open_payload(app, oid, &folder, nonce);
        if let Some(c) = command {
            p["command"] = json!(c);
        }
        phone.sign(&p)
    };
    let asking = |id: &str, app: &App, command: Option<&str>, signed: Value| {
        let mut cmd = signed_shell(0, id, app, &folder, oid, signed);
        if let Some(c) = command {
            cmd["params"]["command"] = json!(c);
        }
        cmd
    };

    let app = App::new(&dir.path("secret.key"), 90, "shell");
    // core adds one the device didn't sign, changes it, or leaves it out
    let cmd = asking("term_c1", &app, Some(line), signing(&app, 1, None));
    refused(&mut core, &ctl, 1301, cmd, "doesn't match the request (command)").await;
    let cmd = asking("term_c2", &app, Some("rm -rf ~"), signing(&app, 2, Some(line)));
    refused(&mut core, &ctl, 1302, cmd, "doesn't match the request (command)").await;
    let cmd = asking("term_c3", &app, None, signing(&app, 3, Some(line)));
    refused(&mut core, &ctl, 1303, cmd, "doesn't match the request (command)").await;

    // as signed: the shell runs it in the folder, and becomes it (cat echoes what's typed, with no prompt)
    let mut app = App::new(&dir.path("secret.key"), 91, "shell");
    let mut cmd = asking("term_c4", &app, Some(line), signing(&app, 4, Some(line)));
    cmd["id"] = json!(1304);
    ctl.send(Ctl::Send(cmd)).unwrap();
    ctl_frame(&mut core, "term_c4", "opened", 5.0).await;
    let mut screen = Screen::new();
    let canonical = folder.canonicalize().unwrap();
    screen.until(&mut core, &app, "term_c4", &format!("RAN_42 {}", canonical.display()), 10.0).await.unwrap();
    ctl.send(Ctl::Send(app.frame_bytes("term_c4", b"\x00CAT_SAYS\n"))).unwrap();
    screen.until(&mut core, &app, "term_c4", "CAT_SAYS", 5.0).await.unwrap();
    // when it ends, so does the terminal: there's no shell left under it
    ctl.send(Ctl::Send(app.frame_bytes("term_c4", b"\x00\x04"))).unwrap();
    assert!(screen.until(&mut core, &app, "term_c4", "never shown", 10.0).await.unwrap_err().contains("exited"));
}

/// EXT-16: where shells open unsigned, one with a command still needs a device's signature.
#[tokio::test]
async fn an_unsigned_shell_runs_no_command() {
    let dir = Scratch::new("tcmdu");
    let mut core = Mock::start(Opts::default()).await;
    let _node = node(&dir, &core, &[]);
    let (_, _, _, ctl) = core.hello(5.0).await.unwrap();
    let app = App::new(&dir.path("secret.key"), 92, "shell");
    let mut cmd = open_shell(0, "term_u1", &app, &dir.0);
    cmd["params"]["command"] = json!("echo RAN");
    refused(&mut core, &ctl, 1311, cmd, "only when one of your devices signs it").await;
}

/// S5 for answers: unsigned refused once a device is pinned; one signed for another option refused; the
/// right one typed.
#[tokio::test]
async fn answers_need_a_pinned_devices_signature() {
    let dir = Scratch::new("tsigq");
    let mut core = Mock::start(Opts::default()).await;
    let phone = Phone::new(21);
    let allow = pinned(&dir, true, &[&phone]);
    let node = node_for_sessions(&dir, &core, "session.answer", &allow);
    let (_, _, _, ctl) = core.hello(5.0).await.unwrap();
    node.socket_ready().await;
    let pane = scene_session(&dir, &node, ASKING).await;
    hook(&node, &pane, "PermissionRequest", json!({"tool_name": "Bash"}));
    core.call(10.0, |f| f["path"] == "/v1/node/questions").await.unwrap();
    let pay = |key: &str, n: u32| {
        json!({"op": "session.answer", "ws": "ws_1", "machine": MACHINE, "ts": unix_now(),
               "nonce": format!("{n:032x}"), "question": "q_1", "pane": pane, "key": key})
    };
    ctl.send(Ctl::Send(answer(1301, "q_1", &pane, "1"))).unwrap();
    assert!(report(&mut core, 1301).await["message"]
        .as_str()
        .unwrap()
        .contains("only when one of your devices signs"));
    let mut cmd = answer(1302, "q_1", &pane, "1");
    cmd["params"]["signed"] = phone.sign(&pay("3", 1));
    ctl.send(Ctl::Send(cmd)).unwrap();
    assert!(report(&mut core, 1302).await["message"].as_str().unwrap().contains("doesn't match the request (key)"));
    assert!(typed(&dir).is_empty());
    let mut cmd = answer(1303, "q_1", &pane, "3");
    cmd["params"]["signed"] = phone.sign(&pay("3", 2));
    ctl.send(Ctl::Send(cmd)).unwrap();
    assert_eq!(report(&mut core, 1303).await["status"], "done");
    for _ in 0..40 {
        if typed(&dir).ends_with('\r') {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(typed(&dir), "\x1b[B\x1b[B\r", "down, down, enter");
}

/// "One check per device" (terminals-signing.md): a device that isn't pinned here opens a shell once core
/// shows a chain of joins from it back to one that is, checked here; with no chain, or one core made up (a
/// join signed by a device that isn't in), it's refused.
#[tokio::test]
async fn a_device_that_joined_opens_a_shell_and_one_core_made_up_doesnt() {
    let dir = Scratch::new("tjoin");
    let opts = Opts::default();
    let vault = opts.vault.clone();
    let mut core = Mock::start(opts).await;
    let (mac, phone, stranger) = (Phone::new(21), Phone::new(22), Phone::new(23));
    let (key, allow) = (dir.path("secret.key").to_string_lossy().into_owned(), pinned(&dir, false, &[&mac]));
    let _node = Node::start(
        &dir,
        &core.url(),
        TOKEN,
        &[
            "--kinds",
            "terminal.open",
            "--machine",
            MACHINE,
            "--key-file",
            &key,
            "--allow-file",
            &allow,
            "--shell",
            "/bin/sh",
        ],
    );
    let (_, _, _, ctl) = core.hello(5.0).await.unwrap();
    let (folder, oid) = (dir.0.clone(), "open-0123456789abcdef");
    let join = |by: &Phone| {
        by.sign(&json!({"op": "device.join", "ws": "ws_1", "device": phone.fp, "key": phone.key, "name": "James's iPhone",
                        "ts": unix_now(), "nonce": format!("{:032x}", 77)}))
    };
    let chain = |by: &Phone| json!({"chain": [{"device": phone.fp, "key": phone.key, "name": "James's iPhone", "join": join(by)}]});

    // core knows of no join
    let app = App::new(&dir.path("secret.key"), 90, "shell");
    let open = phone.sign(&open_payload(&app, oid, &folder, 1));
    refused(&mut core, &ctl, 1301, signed_shell(0, "term_j1", &app, &folder, oid, open), "hasn't joined").await;
    // a join core made up: signed by a device that isn't in
    vault.lock().unwrap().chains.insert(phone.fp.clone(), chain(&stranger));
    let app = App::new(&dir.path("secret.key"), 91, "shell");
    let open = phone.sign(&open_payload(&app, oid, &folder, 2));
    refused(&mut core, &ctl, 1302, signed_shell(0, "term_j2", &app, &folder, oid, open), "hasn't joined").await;
    // the Mac, pinned here, let the phone in: it opens
    vault.lock().unwrap().chains.insert(phone.fp.clone(), chain(&mac));
    let mut app = App::new(&dir.path("secret.key"), 92, "shell");
    let open = phone.sign(&open_payload(&app, oid, &folder, 3));
    ctl.send(Ctl::Send(signed_shell(1303, "term_j3", &app, &folder, oid, open))).unwrap();
    ctl_frame(&mut core, "term_j3", "opened", 5.0).await;
    ctl.send(Ctl::Send(app.frame_bytes("term_j3", b"\x00echo JOINED_$((1+1))\n"))).unwrap();
    Screen::new().until(&mut core, &app, "term_j3", "JOINED_2", 10.0).await.unwrap();
}

// ------------------------------------------------------------------------------- permission rules (MB-335)

/// A rule approved in the app goes in ~/.claude/settings.json (HOME is the scratch folder here, never the
/// real one) only when a pinned device signed exactly that request; once per request.
#[tokio::test]
async fn a_permission_rule_goes_in_only_when_a_pinned_device_signs_it() {
    let dir = Scratch::new("tperm");
    let home = dir.path("home");
    std::fs::create_dir_all(home.join(".claude")).unwrap();
    let settings = home.join(".claude/settings.json");
    std::fs::write(&settings, "{\"model\": \"opus\", \"permissions\": {\"deny\": [\"Bash(rm:*)\"]}}\n").unwrap();
    let mut core = Mock::start(Opts::default()).await;
    let (mac, stranger) = (Phone::new(31), Phone::new(32));
    let (key, allow) = (dir.path("secret.key").to_string_lossy().into_owned(), pinned(&dir, false, &[&mac]));
    let _node = Node::start_with_env(
        &dir,
        &core.url(),
        TOKEN,
        &[
            "--kinds",
            "permission.add,permission.list",
            "--machine",
            MACHINE,
            "--key-file",
            &key,
            "--allow-file",
            &allow,
        ],
        &[("HOME", home.as_path())],
    );
    let (_, _, _, ctl) = core.hello(5.0).await.unwrap();
    let rule = "Edit(//**/ios/MessageBoard/Support/DeviceKey.swift)";
    let pay = |n: u32, request: &str, ts: i64| {
        json!({"op": "permission.add", "ws": "ws_1", "machine": MACHINE, "ts": ts, "nonce": format!("{n:032x}"),
               "request": request, "rule": rule, "list": "permissions.allow", "file": "~/.claude/settings.json"})
    };
    let cmd = |request: &str, signed: Value| {
        json!({"t": "command", "kind": "permission.add", "machine": MACHINE, "params": {
            "request": request, "rule": rule, "list": "permissions.allow", "file": "~/.claude/settings.json",
            "channel": 4841, "handle": "loupe", "signed": signed}})
    };
    let untouched = std::fs::read_to_string(&settings).unwrap();

    refused(&mut core, &ctl, 1, cmd("perm_1", Value::Null), "has to be signed").await;
    refused(&mut core, &ctl, 2, cmd("perm_1", stranger.sign(&pay(1, "perm_1", unix_now()))), "hasn't joined").await;
    refused(&mut core, &ctl, 3, cmd("perm_2", mac.sign(&pay(2, "perm_1", unix_now()))), "doesn't match").await;
    // signed ahead of this clock, or longer ago than core keeps an approval for a node that's away (a day; one
    // signed 10 min ago is taken: James, thread 1018 [13734])
    refused(&mut core, &ctl, 4, cmd("perm_1", mac.sign(&pay(3, "perm_1", unix_now() + 600))), "clock").await;
    refused(&mut core, &ctl, 40, cmd("perm_1", mac.sign(&pay(30, "perm_1", unix_now() - 25 * 3600))), "waited")
        .await;
    assert_eq!(std::fs::read_to_string(&settings).unwrap(), untouched);

    let ok = mac.sign(&pay(4, "perm_1", unix_now()));
    let mut job = cmd("perm_1", ok.clone());
    job["id"] = json!(5);
    ctl.send(Ctl::Send(job)).unwrap();
    let r = report(&mut core, 5).await;
    assert_eq!(r["status"], "done", "{r}");
    assert_eq!(r["result"]["added"], json!(true), "{r}");
    let s: Value = serde_json::from_str(&std::fs::read_to_string(&settings).unwrap()).unwrap();
    assert_eq!(s["permissions"]["allow"], json!([rule]));
    assert_eq!((s["model"].clone(), s["permissions"]["deny"].clone()), (json!("opus"), json!(["Bash(rm:*)"])));
    // the same job again (core sends running jobs again after a reconnect): done, nothing written
    let written = std::fs::read_to_string(&settings).unwrap();
    let mut job = cmd("perm_1", ok);
    job["id"] = json!(6);
    ctl.send(Ctl::Send(job)).unwrap();
    let r = report(&mut core, 6).await;
    assert_eq!((r["status"].clone(), r["result"]["added"].clone()), (json!("done"), json!(false)), "{r}");
    assert_eq!(std::fs::read_to_string(&settings).unwrap(), written);
    // a fresh signature for another request, replayed: refused once used
    let fresh = mac.sign(&pay(5, "perm_2", unix_now()));
    let mut job = cmd("perm_2", fresh.clone());
    job["id"] = json!(7);
    ctl.send(Ctl::Send(job)).unwrap();
    assert_eq!(report(&mut core, 7).await["status"], "done");
    refused(&mut core, &ctl, 9, cmd("perm_3", fresh), "used before").await;

    // the lists, unsigned, and nothing else from the file
    std::fs::write(&settings, {
        let mut s = s.clone();
        s["env"] = json!({"API_KEY": "sk-not-for-core"});
        s.to_string()
    })
    .unwrap();
    ctl.send(Ctl::Send(json!({"t": "command", "id": 10, "kind": "permission.list", "machine": MACHINE, "params": {}})))
        .unwrap();
    let r = report(&mut core, 10).await;
    assert_eq!(r["status"], "done", "{r}");
    assert_eq!(r["result"]["lists"]["permissions.allow"], json!([rule]));
    assert_eq!(r["result"]["lists"]["permissions.deny"], json!(["Bash(rm:*)"]));
    assert_eq!(r["result"]["lists"].as_object().unwrap().len(), 5);
    assert!(!r.to_string().contains("sk-not-for-core") && !r.to_string().contains("opus"), "{r}");
}

// ------------------------------------------------------------------------------- direct paths

type Ws = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

/// The attach key, as the apps make it: HKDF-SHA256 of the terminal's key, no salt.
fn attach_key(key: &[u8; 32]) -> [u8; 32] {
    let mut out = [0u8; 32];
    hkdf::Hkdf::<sha2::Sha256>::new(None, key).expand(b"pointman-term-attach-v1", &mut out).unwrap();
    out
}

/// HMAC-SHA256 under the attach key of `side ‖ challenge ‖ id`.
fn proof(attach: &[u8; 32], side: &str, challenge: &[u8], id: &str) -> Vec<u8> {
    use hmac::Mac;
    let mut m = <hmac::Hmac<sha2::Sha256> as Mac>::new_from_slice(attach).unwrap();
    m.update(side.as_bytes());
    m.update(challenge);
    m.update(id.as_bytes());
    m.finalize().into_bytes().to_vec()
}

/// The node's next message on a path within `secs`; None when it closes the path or nothing comes.
async fn next_msg(ws: &mut Ws, secs: f64) -> Option<Value> {
    use futures_util::StreamExt;
    let until = tokio::time::Instant::now() + Duration::from_secs_f64(secs);
    loop {
        match tokio::time::timeout_at(until, ws.next()).await {
            Ok(Some(Ok(Message::Text(t)))) => return Some(serde_json::from_str(t.as_str()).unwrap()),
            Ok(Some(Ok(Message::Ping(_) | Message::Pong(_)))) => continue,
            _ => return None,
        }
    }
}

/// Whether the node closes a path within `secs` without sending anything first.
async fn closed_quietly(ws: &mut Ws, secs: f64) -> bool {
    use futures_util::StreamExt;
    matches!(
        tokio::time::timeout(Duration::from_secs_f64(secs), ws.next()).await,
        Ok(None | Some(Err(_)) | Some(Ok(Message::Close(_))))
    )
}

/// Whether the node closes a path within `secs`, whatever it sends first (output still on its way).
async fn closes(ws: &mut Ws, secs: f64) -> bool {
    use futures_util::StreamExt;
    let until = tokio::time::Instant::now() + Duration::from_secs_f64(secs);
    loop {
        match tokio::time::timeout_at(until, ws.next()).await {
            Ok(None | Some(Err(_)) | Some(Ok(Message::Close(_)))) => return true,
            Ok(Some(Ok(_))) => continue,
            Err(_) => return false,
        }
    }
}

async fn connect(port: u16) -> Ws {
    tokio_tungstenite::connect_async(format!("ws://127.0.0.1:{port}/term")).await.expect("the listener").0
}

/// The node's `hello`: its challenge.
async fn hello(ws: &mut Ws) -> Vec<u8> {
    let h = next_msg(ws, 5.0).await.expect("hello");
    assert_eq!((h["t"].as_str(), h["v"].as_u64()), (Some("hello"), Some(1)), "{h}");
    let c = B64.decode(h["challenge"].as_str().unwrap()).unwrap();
    assert_eq!(c.len(), 16);
    c
}

fn attach_msg(key: &[u8; 32], id: &str, node_challenge: &[u8], ours: &[u8]) -> Message {
    let p = proof(&attach_key(key), "app", node_challenge, id);
    Message::text(
        json!({"t": "term_attach", "id": id, "challenge": B64.encode(ours), "proof": B64.encode(p)}).to_string(),
    )
}

async fn send_ws(ws: &mut Ws, m: Message) {
    use futures_util::SinkExt;
    ws.send(m).await.unwrap();
}

/// A direct path attached as an app attaches one, the node's proof checked.
async fn attach(port: u16, app: &App, id: &str) -> Direct {
    let mut ws = connect(port).await;
    let theirs = hello(&mut ws).await;
    let ours = [0x5a; 16];
    send_ws(&mut ws, attach_msg(&app.key, id, &theirs, &ours)).await;
    let a = next_msg(&mut ws, 5.0).await.expect("term_attached");
    assert_eq!((a["t"].as_str(), a["id"].as_str()), (Some("term_attached"), Some(id)), "{a}");
    let theirs = B64.decode(a["proof"].as_str().unwrap()).unwrap();
    assert_eq!(theirs, proof(&attach_key(&app.key), "node", &ours, id), "the node proves it holds the key");
    Direct { ws, out: String::new(), seqs: vec![], acks: vec![] }
}

/// What the node sends on a path: its frames' text, their seqs, and its acks of the app's.
struct Direct {
    ws: Ws,
    out: String,
    seqs: Vec<u64>,
    acks: Vec<u64>,
}

impl Direct {
    async fn send(&mut self, f: Value) {
        send_ws(&mut self.ws, Message::text(f.to_string())).await;
    }

    /// Takes what the node sends until the output has `want`, acking each frame when `ack`.
    async fn until(&mut self, app: &App, id: &str, want: &str, ack: bool, secs: f64) {
        let deadline = tokio::time::Instant::now() + Duration::from_secs_f64(secs);
        while !self.out.contains(want) {
            let left = deadline.saturating_duration_since(tokio::time::Instant::now()).as_secs_f64();
            let m = next_msg(&mut self.ws, left)
                .await
                .unwrap_or_else(|| panic!("no {want:?} on the path; so far:\n{}", self.out));
            assert_eq!(m["id"], id, "a path speaks for its own terminal: {m}");
            match m["t"].as_str() {
                Some("term") => {
                    let seq = m["seq"].as_u64().unwrap();
                    self.seqs.push(seq);
                    self.out.push_str(&String::from_utf8_lossy(&app.open(&m)));
                    if ack {
                        self.send(json!({"t": "term_ack", "id": id, "seq": seq})).await;
                    }
                }
                Some("term_ack") => self.acks.push(m["seq"].as_u64().unwrap()),
                _ => panic!("not a frame for a path: {m}"),
            }
        }
    }
}

/// The node's output through core until it has `want`, each seq taken once (the app's way).
async fn through_core(core: &mut Mock, app: &App, id: &str, want: &str, secs: f64) -> (String, Vec<u64>) {
    let (mut out, mut seqs) = (String::new(), Vec::new());
    let deadline = tokio::time::Instant::now() + Duration::from_secs_f64(secs);
    while !out.contains(want) {
        let left = deadline.saturating_duration_since(tokio::time::Instant::now()).as_secs_f64();
        let f = core
            .wait(left, |e| match e {
                Event::Frame { frame, .. } if frame["id"] == id && frame["t"] == "term" => Some(frame),
                _ => None,
            })
            .await
            .unwrap_or_else(|| panic!("no {want:?} through core; so far:\n{out}"));
        let seq = f["seq"].as_u64().unwrap();
        if !seqs.contains(&seq) {
            seqs.push(seq);
            out.push_str(&String::from_utf8_lossy(&app.open(&f)));
        }
    }
    (out, seqs)
}

/// A shell open on a node whose direct listener is on loopback; its port, from `opened`.
async fn open_direct(
    core: &mut Mock,
    ctl: &tokio::sync::mpsc::UnboundedSender<Ctl>,
    job: i64,
    id: &str,
    app: &App,
    dir: &Scratch,
) -> u16 {
    ctl.send(Ctl::Send(open_shell(job, id, app, &dir.0))).unwrap();
    let opened = ctl_frame(core, id, "opened", 5.0).await;
    let direct = &opened["direct"];
    let addrs = direct["addrs"].as_array().expect("opened says where the node can be reached");
    assert!(addrs.len() <= 8, "{direct}");
    for a in addrs {
        let ip: std::net::IpAddr = a.as_str().unwrap().parse().unwrap();
        assert!(!ip.is_loopback() && !ip.is_unspecified(), "{a}");
    }
    direct["port"].as_u64().unwrap() as u16
}

#[tokio::test]
async fn a_direct_path_attaches_and_carries_the_frames_both_ways() {
    let dir = Scratch::new("tdirect");
    let mut core = Mock::start(Opts::default()).await;
    let node = node(&dir, &core, &[]);
    let (_, _, _, ctl) = core.hello(5.0).await.unwrap();
    let mut app = App::new(&dir.path("secret.key"), 70, "shell");
    let port = open_direct(&mut core, &ctl, 801, "term_d1", &app, &dir).await;

    let mut path = attach(port, &app, "term_d1").await;
    assert_eq!(ctl_frame(&mut core, "term_d1", "direct", 5.0).await["on"], true);
    // keys go direct, and the output comes back the same way
    path.send(app.frame("term_d1", "echo DIRECT_$((3*3))\n")).await;
    path.until(&app, "term_d1", "DIRECT_9", true, 10.0).await;
    // the node acks the app's frame on the path
    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    while !path.acks.contains(&0) && tokio::time::Instant::now() < deadline {
        if let Some(m) = next_msg(&mut path.ws, 0.5).await {
            if m["t"] == "term_ack" {
                path.acks.push(m["seq"].as_u64().unwrap());
            }
        }
    }
    assert_eq!(path.acks, [0], "acked once, with the last seq taken");
    // the frames it sent direct never went through core
    for seq in &path.seqs {
        let through = core.wait(0.3, |e| match e {
            Event::Frame { frame, .. } if frame["t"] == "term" && frame["seq"] == *seq => Some(()),
            _ => None,
        });
        assert!(through.await.is_none(), "frame {seq} went through core too");
    }

    // a lot of output at once on a path the app acks: it waits for acks, and the path is never taken for dead
    path.send(app.frame("term_d1", "yes 0123456789abcdef | head -n 100000; echo BULK_$((9*9))\n")).await;
    path.until(&app, "term_d1", "BULK_81", true, 60.0).await;
    assert!(path.out.matches("0123456789abcdef\r\n").count() >= 100_000, "all of it");
    let dropped = core.wait(0.5, |e| match e {
        Event::Frame { frame, .. } if frame["op"] == "direct" => Some(frame),
        _ => None,
    });
    assert!(dropped.await.is_none(), "the path was dropped");

    // closing: `closed` says what went direct, the path closes, and with the last terminal the listener goes
    ctl.send(Ctl::Send(json!({"t": "term_ctl", "id": "term_d1", "op": "close", "reason": "done"}))).unwrap();
    let closed = ctl_frame(&mut core, "term_d1", "closed", 5.0).await;
    let typed = ["echo DIRECT_$((3*3))\n", "yes 0123456789abcdef | head -n 100000; echo BULK_$((9*9))\n"];
    assert_eq!(closed["bytes_up"], json!(typed.iter().map(|t| 16 + t.len()).sum::<usize>()), "{closed}");
    assert!(closed["bytes_down"].as_u64().unwrap() > 16 * path.seqs.len() as u64, "{closed}");
    assert!(closes(&mut path.ws, 5.0).await, "the path closes with the terminal");
    tokio::time::sleep(Duration::from_millis(300)).await;
    // the local API keeps the listener up on the loopback (MB-730); a closed terminal's path attaches to nothing
    let log = node.log_text();
    assert!(log.contains("terminal term_d1: path 1 attached from 127.0.0.1"), "{log}");
    assert!(log.contains("direct paths: no terminal open; back to the loopback only"), "{log}");
    assert!(!log.contains("DIRECT_"), "{log}");
}

#[tokio::test]
async fn attaches_that_dont_prove_the_key_are_closed_without_a_word() {
    let dir = Scratch::new("tdirectno");
    let mut core = Mock::start(Opts::default()).await;
    let _node = node(&dir, &core, &[]);
    let (_, _, _, ctl) = core.hello(5.0).await.unwrap();
    let app = App::new(&dir.path("secret.key"), 71, "shell");
    let port = open_direct(&mut core, &ctl, 802, "term_d2", &app, &dir).await;

    // a proof under another key
    let other = App::new(&dir.path("secret.key"), 72, "shell");
    let mut ws = connect(port).await;
    let theirs = hello(&mut ws).await;
    send_ws(&mut ws, attach_msg(&other.key, "term_d2", &theirs, &[1; 16])).await;
    assert!(closed_quietly(&mut ws, 2.0).await, "another key's proof");
    // the right key, for another connection's challenge (a proof seen elsewhere)
    let mut first = connect(port).await;
    let challenge = hello(&mut first).await;
    let mut ws = connect(port).await;
    hello(&mut ws).await;
    send_ws(&mut ws, attach_msg(&app.key, "term_d2", &challenge, &[1; 16])).await;
    assert!(closed_quietly(&mut ws, 2.0).await, "another challenge's proof");
    drop(first);
    // a terminal that isn't open here, under its own key
    let mut ws = connect(port).await;
    let theirs = hello(&mut ws).await;
    send_ws(&mut ws, attach_msg(&app.key, "term_nope", &theirs, &[1; 16])).await;
    assert!(closed_quietly(&mut ws, 2.0).await, "a terminal not open here");
    // frames before attaching, a binary message, a challenge of the wrong size
    for bad in [
        Message::text(app.frame_at("term_d2", 0, b"echo NO\n").to_string()),
        Message::binary(vec![1, 2, 3]),
        Message::text(
            json!({"t": "term_attach", "id": "term_d2", "challenge": B64.encode([1; 8]),
                             "proof": B64.encode([0; 32])})
            .to_string(),
        ),
    ] {
        let mut ws = connect(port).await;
        hello(&mut ws).await;
        send_ws(&mut ws, bad).await;
        assert!(closed_quietly(&mut ws, 2.0).await);
    }
    // a path that isn't /term, and a browser's request (it has an Origin)
    assert!(tokio_tungstenite::connect_async(format!("ws://127.0.0.1:{port}/other")).await.is_err());
    let mut req = tokio_tungstenite::tungstenite::client::IntoClientRequest::into_client_request(format!(
        "ws://127.0.0.1:{port}/term"
    ))
    .unwrap();
    req.headers_mut().insert("origin", "http://127.0.0.1:7744".parse().unwrap());
    assert!(tokio_tungstenite::connect_async(req).await.is_err(), "a web page");
    // nothing within 5 s: closed then
    let mut ws = connect(port).await;
    let started = tokio::time::Instant::now();
    hello(&mut ws).await;
    assert!(closed_quietly(&mut ws, 8.0).await, "never attached, never closed");
    let waited = started.elapsed();
    assert!(waited >= Duration::from_millis(4500) && waited < Duration::from_secs(7), "{waited:?}");

    // none of them attached, and the right proof still does: core hears of it then, once
    let mut path = attach(port, &app, "term_d2").await;
    let direct = ctl_frame(&mut core, "term_d2", "direct", 5.0).await;
    assert_eq!(direct["on"], true);
    // a frame on it that doesn't open (forged on the way, say) drops the path, not the terminal
    path.send(other.frame_at("term_d2", 0, b"echo NO\n")).await;
    assert!(closes(&mut path.ws, 2.0).await, "the path goes");
    assert_eq!(ctl_frame(&mut core, "term_d2", "direct", 5.0).await["on"], false);
    let mut app = app;
    ctl.send(Ctl::Send(app.frame("term_d2", "echo STILL_$((2*3))\n"))).unwrap();
    through_core(&mut core, &app, "term_d2", "STILL_6", 10.0).await;
}

#[tokio::test]
async fn the_apps_frames_are_taken_once_and_in_order_whichever_path_they_take() {
    let dir = Scratch::new("tdirectseq");
    let mut core = Mock::start(Opts::default()).await;
    let node = node(&dir, &core, &[]);
    let (_, _, _, ctl) = core.hello(5.0).await.unwrap();
    let app = App::new(&dir.path("secret.key"), 73, "shell");
    let id = "term_d3";
    let port = open_direct(&mut core, &ctl, 803, id, &app, &dir).await;
    let mut path = attach(port, &app, id).await;

    // frame 0 through core and 1 direct, then each again the other way: each typed once, in order
    ctl.send(Ctl::Send(app.frame_at(id, 0, b"echo ONE_$((0+1))\n"))).unwrap();
    path.send(app.frame_at(id, 1, b"echo TWO_$((1+1))\n")).await;
    path.send(app.frame_at(id, 0, b"echo ONE_$((0+1))\n")).await;
    ctl.send(Ctl::Send(app.frame_at(id, 1, b"echo TWO_$((1+1))\n"))).unwrap();
    // 3 direct before 2 through core: 3 waits for 2
    path.send(app.frame_at(id, 3, b"echo FOUR_$((2+2))\n")).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    ctl.send(Ctl::Send(app.frame_at(id, 2, b"echo THREE_$((1+2))\n"))).unwrap();
    path.until(&app, id, "FOUR_4", true, 10.0).await;
    let at = |s: &str| {
        assert_eq!(path.out.matches(s).count(), 1, "{s} once:\n{}", path.out);
        path.out.find(s).unwrap()
    };
    assert!(at("ONE_1") < at("TWO_2") && at("TWO_2") < at("THREE_3") && at("THREE_3") < at("FOUR_4"), "{}", path.out);

    // a gap that never fills: 5 is taken 2 s after it came, and 4, late, is never typed
    let sent = tokio::time::Instant::now();
    path.send(app.frame_at(id, 5, b"echo SIX_$((3+3))\n")).await;
    path.until(&app, id, "SIX_6", true, 10.0).await;
    assert!(sent.elapsed() >= Duration::from_millis(1800), "{:?}", sent.elapsed());
    path.send(app.frame_at(id, 4, b"echo FIVE_$((2+3))\n")).await;
    path.send(app.frame_at(id, 6, b"echo SEVEN_$((3+4))\n")).await;
    path.until(&app, id, "SEVEN_7", true, 10.0).await;
    assert!(!path.out.contains("FIVE_5"), "{}", path.out);
    // the node's own frames on the path count on from its frames through core, each once
    let mut seen = path.seqs.clone();
    seen.dedup();
    assert_eq!(seen, path.seqs, "each of the node's frames once");
    assert!(path.seqs.windows(2).all(|w| w[0] < w[1]), "{:?}", path.seqs);
    let log = node.log_text();
    assert!(log.contains("terminal term_d3: frames 4 to 4 never came; on from 5"), "{log}");
}

#[tokio::test]
async fn when_its_direct_path_goes_the_node_goes_back_through_core() {
    let dir = Scratch::new("tdirectdrop");
    let mut core = Mock::start(Opts::default()).await;
    let node = node(&dir, &core, &[]);
    let (_, _, _, ctl) = core.hello(5.0).await.unwrap();
    let mut app = App::new(&dir.path("secret.key"), 74, "shell");
    let id = "term_d4";
    let port = open_direct(&mut core, &ctl, 804, id, &app, &dir).await;

    // the path drops with output the app never acked: it comes again through core, then what's new
    let mut path = attach(port, &app, id).await;
    assert_eq!(ctl_frame(&mut core, id, "direct", 5.0).await["on"], true);
    path.send(app.frame(id, "echo GONE_$((4*5))\n")).await;
    path.until(&app, id, "GONE_20", false, 10.0).await;
    // an ack above what was sent is someone else's: it acks nothing
    path.send(json!({"t": "term_ack", "id": id, "seq": 1_000_000})).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    drop(path);
    assert_eq!(ctl_frame(&mut core, id, "direct", 5.0).await["on"], false);
    let (out, _) = through_core(&mut core, &app, id, "GONE_20", 5.0).await;
    assert!(out.contains("GONE_20"));
    ctl.send(Ctl::Send(app.frame(id, "echo CORE_$((5*6))\n"))).unwrap();
    through_core(&mut core, &app, id, "CORE_30", 10.0).await;

    // a path that stops acking counts as dead after 5 s: dropped, and what it carried goes through core
    let mut path = attach(port, &app, id).await;
    assert_eq!(ctl_frame(&mut core, id, "direct", 5.0).await["on"], true);
    path.send(app.frame(id, "echo SILENT_$((6*7))\n")).await;
    path.until(&app, id, "SILENT_42", false, 10.0).await;
    let from = tokio::time::Instant::now();
    assert_eq!(ctl_frame(&mut core, id, "direct", 10.0).await["on"], false);
    assert!(from.elapsed() >= Duration::from_millis(3500), "dropped after {:?}", from.elapsed());
    through_core(&mut core, &app, id, "SILENT_42", 5.0).await;
    assert!(closes(&mut path.ws, 2.0).await, "the node closes a path it gave up on");

    // acked output isn't sent again
    let mut path = attach(port, &app, id).await;
    assert_eq!(ctl_frame(&mut core, id, "direct", 5.0).await["on"], true);
    path.send(app.frame(id, "echo KEPT_$((7*8))\n")).await;
    path.until(&app, id, "KEPT_56", true, 10.0).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    drop(path);
    assert_eq!(ctl_frame(&mut core, id, "direct", 5.0).await["on"], false);
    ctl.send(Ctl::Send(app.frame(id, "echo BACK_$((8*9))\n"))).unwrap();
    let (out, _) = through_core(&mut core, &app, id, "BACK_72", 10.0).await;
    assert!(!out.contains("KEPT_56"), "{out}");
    let log = node.log_text();
    assert!(log.contains("terminal term_d4: path 2 hasn't acked for 5 s: dropped"), "{log}");
}

#[tokio::test]
async fn the_listener_holds_its_limits() {
    let dir = Scratch::new("tdirectmax");
    let mut core = Mock::start(Opts::default()).await;
    let _node = node(&dir, &core, &[]);
    let (_, _, _, ctl) = core.hello(5.0).await.unwrap();
    let app = App::new(&dir.path("secret.key"), 75, "shell");
    let id = "term_d5";
    let port = open_direct(&mut core, &ctl, 805, id, &app, &dir).await;

    // 8 paths a terminal: a ninth attaches, and the oldest that isn't in use goes (a phone that left the
    // Wi-Fi without a word keeps no slot for good)
    let mut paths = Vec::new();
    for _ in 0..8 {
        paths.push(attach(port, &app, id).await);
    }
    paths.push(attach(port, &app, id).await);
    assert!(closes(&mut paths[0].ws, 2.0).await, "the oldest path goes for a ninth");
    paths.remove(0);

    // 64 connections in all: the 8 paths and 56 that haven't attached; the next is turned away
    let mut waiting = Vec::new();
    for _ in 0..56 {
        waiting.push(tokio::net::TcpStream::connect(("127.0.0.1", port)).await.unwrap());
    }
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(tokio_tungstenite::connect_async(format!("ws://127.0.0.1:{port}/term")).await.is_err(), "a 65th");
    // room again once some go
    drop(waiting);
    paths.pop();
    tokio::time::sleep(Duration::from_millis(300)).await;
    paths.push(attach(port, &app, id).await);
}

/// shipwright's review (6653 [6754]): a slow path that keeps acking is never taken for dead, and the end of
/// the output arrives when the shell exits, whatever was still on its way on the path.
#[tokio::test]
async fn a_slow_path_keeps_its_terminal_to_the_last_line() {
    use futures_util::StreamExt;
    let dir = Scratch::new("tslow");
    let mut core = Mock::start(Opts::default()).await;
    let node = node(&dir, &core, &[]);
    let (_, _, _, ctl) = core.hello(5.0).await.unwrap();
    let mut app = App::new(&dir.path("secret.key"), 91, "shell");
    let id = "term_sl";
    let port = open_direct(&mut core, &ctl, 906, id, &app, &dir).await;
    let mut path = attach(port, &app, id).await;
    path.send(app.frame(id, "yes 0123456789abcdef | head -n 20000; echo END_$((6*7)); exit\n")).await;
    // a slow reader: it acks each frame as it reads it, 20 ms apart, until the node closes the path
    let mut out = String::new();
    while let Ok(Some(Ok(m))) = tokio::time::timeout(Duration::from_secs(30), path.ws.next()).await {
        let Message::Text(t) = m else { continue };
        let m: Value = serde_json::from_str(t.as_str()).unwrap();
        if m["t"] == "term" {
            use futures_util::SinkExt;
            out.push_str(&String::from_utf8_lossy(&app.open(&m)));
            // the node may have closed the path by now
            let _ = path.ws.send(Message::text(json!({"t": "term_ack", "id": id, "seq": m["seq"]}).to_string())).await;
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
    // whatever didn't come on the path came through core, before `closed`
    let mut via_core = String::new();
    loop {
        let f = core
            .wait(5.0, |e| match e {
                Event::Frame { frame, .. } if frame["id"] == id => Some(frame),
                _ => None,
            })
            .await
            .expect("closed");
        if f["t"] == "term" {
            via_core.push_str(&String::from_utf8_lossy(&app.open(&f)));
        } else if f["op"] == "closed" {
            break;
        } else if f["op"] == "direct" {
            assert_eq!(f["on"], true, "the path was dropped: {f}");
        }
    }
    assert!(out.contains("END_42") || via_core.contains("END_42"), "the tail was lost");
    let log = node.log_text();
    assert!(!log.contains("hasn't acked"), "{log}");
}

#[tokio::test]
async fn a_silent_path_is_dropped() {
    let dir = Scratch::new("tsilent");
    let mut core = Mock::start(Opts::default()).await;
    let node = node(&dir, &core, &[]);
    let (_, _, _, ctl) = core.hello(5.0).await.unwrap();
    let app = App::new(&dir.path("secret.key"), 92, "shell");
    let id = "term_si";
    let port = open_direct(&mut core, &ctl, 907, id, &app, &dir).await;
    let mut path = attach(port, &app, id).await;
    assert_eq!(ctl_frame(&mut core, id, "direct", 5.0).await["on"], true);
    // what the node sends first (the prompt it sent through core a moment ago, say) is acked, then nothing
    while let Some(m) = next_msg(&mut path.ws, 1.0).await {
        if m["t"] == "term" {
            path.send(json!({"t": "term_ack", "id": id, "seq": m["seq"]})).await;
        }
    }
    let started = tokio::time::Instant::now();
    // no frame, no ack, no ping: after 15 s the node lets it go
    assert_eq!(ctl_frame(&mut core, id, "direct", 25.0).await["on"], false);
    assert!(started.elapsed() >= Duration::from_secs(13), "{:?}", started.elapsed());
    assert!(node.log_text().contains("path 1 silent for 15 s: dropped"), "{}", node.log_text());
}

/// A listener that just stopped (its last terminal closed) can hold its port a moment: the next open takes
/// it again rather than go without direct paths.
#[tokio::test]
async fn the_listener_comes_back_on_its_port() {
    let dir = Scratch::new("tport");
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let listen = format!("127.0.0.1:{port}");
    let mut core = Mock::start(Opts::default()).await;
    let _node = node(&dir, &core, &["--direct-listen", &listen]);
    let (_, _, _, ctl) = core.hello(5.0).await.unwrap();
    for (n, id) in ["term_p1", "term_p2", "term_p3"].iter().enumerate() {
        let app = App::new(&dir.path("secret.key"), 93 + n as u8, "shell");
        assert_eq!(open_direct(&mut core, &ctl, 908 + n as i64, id, &app, &dir).await, port, "{id}");
        ctl.send(Ctl::Send(json!({"t": "term_ctl", "id": id, "op": "close", "reason": "next"}))).unwrap();
        ctl_frame(&mut core, id, "closed", 5.0).await;
    }
}

// ------------------------------------------------------------------------------- iroh

/// The app's side of iroh: its own endpoint (no relay, on localhost), a stream to the node opened with an
/// empty line, then the attach, one message a line.
struct IrohPath {
    _ep: iroh::Endpoint,
    send: iroh::endpoint::SendStream,
    lines: tokio::io::Lines<BufReader<iroh::endpoint::RecvStream>>,
}

impl IrohPath {
    async fn open(id: &str, port: u16) -> IrohPath {
        let ep = iroh::Endpoint::builder(iroh::endpoint::presets::Minimal)
            .relay_mode(iroh::RelayMode::Disabled)
            .portmapper_config(iroh::endpoint::PortmapperConfig::Disabled)
            .clear_ip_transports()
            .bind_addr("127.0.0.1:0")
            .unwrap()
            .bind()
            .await
            .unwrap();
        let addr = iroh::EndpointAddr::new(id.parse().unwrap()).with_ip_addr(([127, 0, 0, 1], port).into());
        let conn = ep.connect(addr, b"pointman/term/1").await.expect("the node's endpoint");
        let (mut send, recv) = conn.open_bi().await.unwrap();
        send.write_all(b"\n").await.unwrap();
        IrohPath { _ep: ep, send, lines: BufReader::new(recv).lines() }
    }

    async fn line(&mut self, v: &Value) {
        self.send.write_all(format!("{v}\n").as_bytes()).await.unwrap();
    }

    async fn next(&mut self, secs: f64) -> Option<Value> {
        match tokio::time::timeout(Duration::from_secs_f64(secs), self.lines.next_line()).await {
            Ok(Ok(Some(l))) => Some(serde_json::from_str(&l).unwrap()),
            _ => None,
        }
    }
}

#[tokio::test]
async fn a_path_over_iroh_attaches_and_carries_the_frames() {
    let dir = Scratch::new("tiroh");
    let port = std::net::UdpSocket::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let mut core = Mock::start(Opts::default()).await;
    let node = node(&dir, &core, &["--iroh", &format!("127.0.0.1:{port}")]);
    let (_, _, _, ctl) = core.hello(5.0).await.unwrap();
    // a node that takes terminals has it up from the start, before any is opened
    for _ in 0..50 {
        if node.log_text().contains("iroh: up as") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(node.log_text().contains("iroh: up as"), "{}", node.log_text());
    let (id, mut app) = ("term_q1", App::new(&dir.path("secret.key"), 95, "shell"));
    ctl.send(Ctl::Send(open_shell(915, id, &app, &dir.0))).unwrap();
    let opened = ctl_frame(&mut core, id, "opened", 10.0).await;
    let direct = with_iroh(&mut core, id, &opened).await;
    let node_id = direct["iroh"].as_str().expect("the node says its iroh ID").to_string();
    assert!(node_id.len() == 64 && node_id.chars().all(|c| c.is_ascii_hexdigit()), "{node_id}");
    assert!(direct.get("relay").is_none(), "no relay here: {direct}");

    // the app opens a stream with an empty line; the node says hello, and the attach is the listener's
    let mut path = IrohPath::open(&node_id, port).await;
    let hello = path.next(5.0).await.expect("hello");
    assert_eq!(hello["t"], "hello");
    let theirs = B64.decode(hello["challenge"].as_str().unwrap()).unwrap();
    let ours = [0x6b; 16];
    let p = proof(&attach_key(&app.key), "app", &theirs, id);
    path.line(&json!({"t": "term_attach", "id": id, "challenge": B64.encode(ours), "proof": B64.encode(p)})).await;
    let attached = path.next(5.0).await.expect("term_attached");
    assert_eq!(
        B64.decode(attached["proof"].as_str().unwrap()).unwrap(),
        proof(&attach_key(&app.key), "node", &ours, id)
    );
    assert_eq!(ctl_frame(&mut core, id, "direct", 5.0).await["on"], true);

    // frames both ways, one a line
    path.line(&app.frame(id, "echo IROH_$((5*5))\n")).await;
    let mut out = String::new();
    while !out.contains("IROH_25") {
        let m = path.next(10.0).await.unwrap_or_else(|| panic!("no IROH_25 over iroh; so far:\n{out}"));
        if m["t"] == "term" {
            out.push_str(&String::from_utf8_lossy(&app.open(&m)));
            path.line(&json!({"t": "term_ack", "id": id, "seq": m["seq"]})).await;
        }
    }
    // the node's key, made at its first start, owner-only, in the person's config (the scratch one here)
    use std::os::unix::fs::PermissionsExt;
    let key = dir.path("xdg/pointman/iroh.key");
    assert_eq!(std::fs::metadata(&key).unwrap().permissions().mode() & 0o777, 0o600);
    assert!(node.log_text().contains(&format!("iroh: up as {node_id}")), "{}", node.log_text());
}

/// Where the app can reach the node, iroh included: `opened`'s `direct` when iroh was up by then, else the
/// `term_ctl direct` that follows it once iroh is (panels, 7347 [7522]).
async fn with_iroh(core: &mut Mock, id: &str, opened: &Value) -> Value {
    if opened["direct"].get("iroh").is_some() {
        return opened["direct"].clone();
    }
    let then = ctl_frame(core, id, "direct", 10.0).await;
    assert!(then.get("on").is_none(), "where the node is, not a path attached: {then}");
    then["direct"].clone()
}

/// panels (7347 [7522]): `opened` never waits for iroh. A node that takes terminals only once it's running
/// (`pointman update --kinds`) starts iroh with its first one: `opened` goes at once with the listener, and once
/// iroh is up the app hears the lot as `term_ctl direct`, and attaches over iroh.
#[tokio::test]
async fn opened_doesnt_wait_for_iroh() {
    let dir = Scratch::new("tirohlate");
    let port = std::net::UdpSocket::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let mut core = Mock::start(Opts::default()).await;
    let node = node_taking(&dir, &core, "node_ping,session.answer", &["--iroh", &format!("127.0.0.1:{port}")]);
    let (_, _, _, ctl) = core.hello(5.0).await.unwrap();
    node.socket_ready().await;
    assert!(!node.log_text().contains("iroh: up as"), "no terminals yet, so no iroh: {}", node.log_text());
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_pointman"))
        .args(["update", "--kinds", "node_ping,terminal.open,session.answer", "--socket"])
        .arg(&node.socket)
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(!node.log_text().contains("iroh: up as"), "still none: {}", node.log_text());
    let (id, app) = ("term_q4", App::new(&dir.path("secret.key"), 106, "shell"));
    ctl.send(Ctl::Send(open_shell(919, id, &app, &dir.0))).unwrap();
    let opened = ctl_frame(&mut core, id, "opened", 10.0).await;
    assert!(opened["direct"]["port"].is_u64(), "the listener, at once: {opened}");
    assert!(opened["direct"].get("iroh").is_none(), "iroh isn't up when it's opened: {opened}");
    let then = ctl_frame(&mut core, id, "direct", 10.0).await;
    assert!(then.get("on").is_none(), "{then}");
    assert_eq!(then["direct"]["port"], opened["direct"]["port"], "the lot again: {then}");
    assert_eq!(then["direct"]["addrs"], opened["direct"]["addrs"], "the lot again: {then}");
    let node_id = then["direct"]["iroh"].as_str().expect("iroh, once it's up").to_string();
    let mut path = IrohPath::open(&node_id, port).await;
    let hello = path.next(5.0).await.expect("hello");
    let theirs = B64.decode(hello["challenge"].as_str().unwrap()).unwrap();
    let p = proof(&attach_key(&app.key), "app", &theirs, id);
    path.line(&json!({"t": "term_attach", "id": id, "challenge": B64.encode([2u8; 16]), "proof": B64.encode(p)})).await;
    assert_eq!(path.next(5.0).await.expect("term_attached")["t"], "term_attached");
}

/// A stranger's endpoint: no relay, on localhost.
async fn stranger() -> iroh::Endpoint {
    iroh::Endpoint::builder(iroh::endpoint::presets::Minimal)
        .relay_mode(iroh::RelayMode::Disabled)
        .portmapper_config(iroh::endpoint::PortmapperConfig::Disabled)
        .clear_ip_transports()
        .bind_addr("127.0.0.1:0")
        .unwrap()
        .bind()
        .await
        .unwrap()
}

async fn iroh_id(node: &Node) -> String {
    for _ in 0..100 {
        if let Some(rest) = node.log_text().split("iroh: up as ").nth(1) {
            return rest.chars().take(64).collect();
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("no iroh: {}", node.log_text());
}

fn rss_kb(pid: u32) -> u64 {
    let out = std::process::Command::new("ps").args(["-o", "rss=", "-p", &pid.to_string()]).output().unwrap();
    String::from_utf8_lossy(&out.stdout).trim().parse().unwrap_or(0)
}

/// shipwright's review (6653 [7003]): anyone with the node's ID reaches iroh before attaching, so a stranger
/// can't make the node hold their bytes: no unidirectional streams, a few small bidirectional ones, and a
/// connection with nothing attached closed after 5 s.
#[tokio::test]
async fn a_stranger_on_iroh_cant_grow_the_node() {
    let dir = Scratch::new("trmem");
    let port = std::net::UdpSocket::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let core = Mock::start(Opts::default()).await;
    let node = node(&dir, &core, &["--iroh", &format!("127.0.0.1:{port}")]);
    let id = iroh_id(&node).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let before = rss_kb(node.child.id());
    let chunk = vec![b'x'; 1_200_000];
    let mut conns = Vec::new();
    for _ in 0..2 {
        let ep = stranger().await;
        let addr = iroh::EndpointAddr::new(id.parse().unwrap()).with_ip_addr(([127, 0, 0, 1], port).into());
        let conn = ep.connect(addr, b"pointman/term/1").await.expect("connect");
        // unidirectional streams aren't taken at all; bidirectional ones only a few, a small window each
        let uni = tokio::time::timeout(Duration::from_millis(500), conn.open_uni()).await;
        assert!(!matches!(uni, Ok(Ok(_))), "a unidirectional stream was given credit");
        for _ in 0..100 {
            let Ok(Ok((mut s, _r))) = tokio::time::timeout(Duration::from_millis(300), conn.open_bi()).await else {
                break;
            };
            let _ = tokio::time::timeout(Duration::from_millis(300), s.write_all(&chunk)).await;
            std::mem::forget(s);
        }
        conns.push((ep, conn));
    }
    tokio::time::sleep(Duration::from_secs(1)).await;
    let after = rss_kb(node.child.id());
    assert!(after < before + 30_000, "a stranger grew the node from {before} KB to {after} KB");
    // nothing attached on them: closed by the node
    for (_, conn) in &conns {
        assert!(tokio::time::timeout(Duration::from_secs(8), conn.closed()).await.is_ok(), "still open");
    }
}

/// shipwright's review (6653 [7003]): iroh's streams have a budget of their own, so a stranger holding every
/// one of them never turns away the app's path on the home network.
#[tokio::test]
async fn a_stranger_on_iroh_cant_block_the_home_path() {
    let dir = Scratch::new("trslot");
    let port = std::net::UdpSocket::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let mut core = Mock::start(Opts::default()).await;
    let node = node(&dir, &core, &["--iroh", &format!("127.0.0.1:{port}")]);
    let (_, _, _, ctl) = core.hello(5.0).await.unwrap();
    let nid = iroh_id(&node).await;
    let (id, app) = ("term_r1", App::new(&dir.path("secret.key"), 96, "shell"));
    let ws_port = open_direct(&mut core, &ctl, 916, id, &app, &dir).await;

    // as many connections and streams as the node takes, each sending only its empty line
    let mut held = Vec::new();
    for _ in 0..20 {
        let ep = stranger().await;
        let addr = iroh::EndpointAddr::new(nid.parse().unwrap()).with_ip_addr(([127, 0, 0, 1], port).into());
        let Ok(Ok(conn)) = tokio::time::timeout(Duration::from_secs(2), ep.connect(addr, b"pointman/term/1")).await
        else {
            break;
        };
        for _ in 0..8 {
            let Ok(Ok((mut s, r))) = tokio::time::timeout(Duration::from_millis(300), conn.open_bi()).await else {
                break;
            };
            let _ = s.write_all(b"\n").await;
            held.push((s, r));
        }
        held.len();
        std::mem::forget((ep, conn));
    }
    // the app on the home network, with the key, still attaches
    let mut path = attach(ws_port, &app, id).await;
    path.send(json!({"t": "term_ack", "id": id, "seq": 0})).await;
    assert!(node.log_text().contains(&format!("terminal {id}: path 1 attached from 127.0.0.1")), "{}", node.log_text());
}

/// shipwright's review (6653 [7003]): the listener and iroh are switched each on its own; with the listener
/// off, `opened.direct` still says where iroh is, and the app attaches there.
#[tokio::test]
async fn iroh_alone_is_said_and_attaches() {
    let dir = Scratch::new("tirohonly");
    let port = std::net::UdpSocket::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let mut core = Mock::start(Opts::default()).await;
    let _node = node(&dir, &core, &["--direct-listen", "off", "--iroh", &format!("127.0.0.1:{port}")]);
    let (_, _, _, ctl) = core.hello(5.0).await.unwrap();
    let (id, app) = ("term_q2", App::new(&dir.path("secret.key"), 97, "shell"));
    ctl.send(Ctl::Send(open_shell(917, id, &app, &dir.0))).unwrap();
    let opened = ctl_frame(&mut core, id, "opened", 10.0).await;
    let direct = with_iroh(&mut core, id, &opened).await;
    assert!(direct.get("port").is_none() && direct.get("addrs").is_none(), "no listener: {direct}");
    let node_id = direct["iroh"].as_str().expect("iroh is said").to_string();
    let mut path = IrohPath::open(&node_id, port).await;
    let hello = path.next(5.0).await.expect("hello");
    let theirs = B64.decode(hello["challenge"].as_str().unwrap()).unwrap();
    let p = proof(&attach_key(&app.key), "app", &theirs, id);
    path.line(&json!({"t": "term_attach", "id": id, "challenge": B64.encode([1u8; 16]), "proof": B64.encode(p)})).await;
    assert_eq!(path.next(5.0).await.expect("term_attached")["t"], "term_attached");

    // and with iroh off and the listener on, only the listener is said
    let dir = Scratch::new("tlistenonly");
    let mut core = Mock::start(Opts::default()).await;
    let _node = node(&dir, &core, &[]);
    let (_, _, _, ctl) = core.hello(5.0).await.unwrap();
    let app = App::new(&dir.path("secret.key"), 98, "shell");
    ctl.send(Ctl::Send(open_shell(918, "term_q3", &app, &dir.0))).unwrap();
    let opened = ctl_frame(&mut core, "term_q3", "opened", 10.0).await;
    assert!(opened["direct"]["port"].is_u64() && opened["direct"].get("iroh").is_none(), "{opened}");
}

// ------------------------------------------------------------------------------- resume

fn claimed(f: &Value) -> bool {
    f["t"] == "term_ctl" && f["op"] == "resume"
}

/// The node's claim (`term_ctl resume`), the next one core is sent.
async fn claim(core: &mut Mock, secs: f64) -> Value {
    core.wait(secs, |e| match e {
        Event::Frame { frame, .. } if claimed(&frame) => Some(frame),
        _ => None,
    })
    .await
    .expect("the node claims its terminals")
}

#[tokio::test]
async fn a_shell_carries_on_when_the_stream_comes_back() {
    let dir = Scratch::new("tback");
    let mut core = Mock::start(Opts { term_resume: Some(60.0), ..Opts::default() }).await;
    let node = node(&dir, &core, &[]);
    let (_, _, _, ctl) = core.hello(5.0).await.unwrap();
    let (id, byte) = ("term_b1", 76u8);
    let mut app = App::new(&dir.path("secret.key"), byte, "shell");
    let port = open_direct(&mut core, &ctl, 901, id, &app, &dir).await;
    ctl.send(Ctl::Send(app.frame(id, "X=41; echo SET_$((X))\n"))).unwrap();
    Screen::new().until(&mut core, &app, id, "SET_41", 10.0).await.unwrap();
    let mut path = attach(port, &app, id).await;

    // the stream drops: the terminal waits (its direct path dropped), and when it's back the node claims it,
    // in epoch 1, before anything else of it
    ctl.send(Ctl::Close).unwrap();
    assert!(closes(&mut path.ws, 5.0).await, "a direct path goes while the terminal waits");
    let (_, _, _, ctl) = core.hello(15.0).await.expect("the node comes back");
    assert_eq!(claim(&mut core, 5.0).await["terminals"], json!([{"id": id, "epoch": 1}]));

    // the same shell, under epoch 1's key, counting from 0 each way
    app.enter_epoch(&[byte; 32], 1);
    ctl.send(Ctl::Send(app.frame(id, "echo AGAIN_$((X+1))\n"))).unwrap();
    Screen::new().until(&mut core, &app, id, "AGAIN_42", 10.0).await.unwrap();
    // a direct path attaches under epoch 1's attach key, never epoch 0's
    let old = App::new(&dir.path("secret.key"), byte, "shell");
    let mut ws = connect(port).await;
    let theirs = hello(&mut ws).await;
    send_ws(&mut ws, attach_msg(&old.key, id, &theirs, &[3; 16])).await;
    assert!(closed_quietly(&mut ws, 2.0).await, "epoch 0's attach key");
    let mut path = attach(port, &app, id).await;
    path.send(app.frame(id, "echo DIRECT_$((X+2))\n")).await;
    path.until(&app, id, "DIRECT_43", true, 10.0).await;
    // nothing of it is on disk but its keeper's socket
    let files = || std::fs::read_dir(dir.path("terms")).unwrap().flatten().map(|e| e.file_name()).collect::<Vec<_>>();
    assert!(files().iter().all(|f| !f.to_string_lossy().ends_with(".json")), "{:?}", files());
    ctl.send(Ctl::Send(json!({"t": "term_ctl", "id": id, "op": "close", "reason": "done"}))).unwrap();
    ctl_frame(&mut core, id, "closed", 5.0).await;
    assert!(node.log_text().contains("the stream is back: 1 terminal(s) claimed"), "{}", node.log_text());
}

/// zsh in a node's shell marks its prompts (osc-review, thread 7940 [9347] P2-5): a program blocked on the person
/// and stopped with ^C leaves no record once the prompt is back, and the person's own .zshenv and .zshrc still run
/// (the node's folder gives zsh theirs back at once).
#[tokio::test]
async fn zsh_marks_its_prompts_and_still_reads_your_files() {
    let Some(zsh) = on_path("zsh") else {
        eprintln!("no zsh here: skipped");
        return;
    };
    let dir = Scratch::new("tzsh");
    let home = dir.path("home");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join(".zshenv"), "export FROM_ZSHENV=yes\n").unwrap();
    std::fs::write(home.join(".zshrc"), "export FROM_ZSHRC=yes\n").unwrap();
    let mut core = Mock::start(Opts::default()).await;
    let (key, allow) = (dir.path("secret.key").to_string_lossy().into_owned(), allow(&dir));
    let args = ["--kinds", "node_ping,terminal.open", "--machine", MACHINE, "--key-file", &key, "--allow-file", &allow,
        "--shell", &zsh];
    let _node = Node::start_with_env(&dir, &core.url(), TOKEN, &args, &[("HOME", home.as_path())]);
    let (_, _, _, ctl) = core.hello(5.0).await.expect("hello");
    let mut app = App::new(&dir.path("secret.key"), 9, "shell");
    ctl.send(Ctl::Send(open_shell(905, "term_z1", &app, &dir.0))).unwrap();
    ctl_frame(&mut core, "term_z1", "opened", 5.0).await;

    // its own files ran, and zsh has its own folder back: a record says so
    let said = "printf '\\033]7501;state=done:id=env-%s-%s-%s\\007' \"$FROM_ZSHENV\" \"$FROM_ZSHRC\" \"${ZDOTDIR-unset}\"\n";
    ctl.send(Ctl::Send(app.frame("term_z1", said))).unwrap();
    let env = ("testbox/terminals/term_z1/id/env-yes-yes-unset", "done");
    records(&mut core, &[env]).await;
    // a program blocked on the person, then stopped with ^C: the prompt comes back, and its record goes
    let stuck = "sh -c \"printf '\\033]7501;state=blocked:kind=auth:id=login\\007'; sleep 60\"\n";
    ctl.send(Ctl::Send(app.frame("term_z1", stuck))).unwrap();
    records(&mut core, &[env, ("testbox/terminals/term_z1/id/login", "blocked")]).await;
    ctl.send(Ctl::Send(app.frame("term_z1", "\u{3}"))).unwrap();
    records(&mut core, &[env]).await;
}

/// A shell's path, from PATH (a NixOS machine has no /bin/bash).
fn on_path(name: &str) -> Option<String> {
    let out = std::process::Command::new("sh").arg("-c").arg(format!("command -v {name}")).output().ok()?;
    let path = String::from_utf8(out.stdout).ok()?.trim().to_string();
    (out.status.success() && path.starts_with('/')).then_some(path)
}

/// bash marks its prompts too, after your own files: a profile that sets its own PROMPT_COMMAND (ss-oai, thread
/// 7940 [9361]), as a string or an array ([9368]: bash before 5.1 runs only an array's first element), still
/// runs, keeps it, and ^C on a blocked program still takes its record; history stays ~/.bash_history.
#[tokio::test]
async fn bash_marks_its_prompts_after_your_files() {
    bash_case("PROMPT_COMMAND=':'", "term_b1", 10).await;
}

#[tokio::test]
async fn bash_marks_its_prompts_after_an_array_prompt_command() {
    bash_case("PROMPT_COMMAND=(':')", "term_b2", 11).await;
}

async fn bash_case(prompt_command: &str, id: &str, byte: u8) {
    let Some(bash) = on_path("bash") else {
        eprintln!("no bash here: skipped");
        return;
    };
    let dir = Scratch::new(&format!("tbash-{id}"));
    let home = dir.path("home");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join(".bash_profile"), format!("export FROM_PROFILE=yes\n{prompt_command}\n")).unwrap();
    let mut core = Mock::start(Opts::default()).await;
    let (key, allow) = (dir.path("secret.key").to_string_lossy().into_owned(), allow(&dir));
    let args = ["--kinds", "node_ping,terminal.open", "--machine", MACHINE, "--key-file", &key, "--allow-file", &allow,
        "--shell", &bash];
    let _node = Node::start_with_env(&dir, &core.url(), TOKEN, &args, &[("HOME", home.as_path())]);
    let (_, _, _, ctl) = core.hello(5.0).await.expect("hello");
    let mut app = App::new(&dir.path("secret.key"), byte, "shell");
    ctl.send(Ctl::Send(open_shell(906, id, &app, &dir.0))).unwrap();
    ctl_frame(&mut core, id, "opened", 5.0).await;
    let said = "pc=lost; [ \"${PROMPT_COMMAND%%$'\\n'*}\" = : ] && pc=kept; \
                printf '\\033]7501;state=done:id=env-%s-%s-%s\\007' \"$FROM_PROFILE\" \"${HISTFILE##*/}\" \"$pc\"\n";
    ctl.send(Ctl::Send(app.frame(id, said))).unwrap();
    // the profile's PROMPT_COMMAND (`:`) is kept, and the mark comes after it
    let env_id = format!("testbox/terminals/{id}/id/env-yes-.bash_history-kept");
    let login_id = format!("testbox/terminals/{id}/id/login");
    let env = (env_id.as_str(), "done");
    records(&mut core, &[env]).await;
    let stuck = "sh -c \"printf '\\033]7501;state=blocked:kind=auth:id=login\\007'; sleep 60\"\n";
    ctl.send(Ctl::Send(app.frame(id, stuck))).unwrap();
    records(&mut core, &[env, (login_id.as_str(), "blocked")]).await;
    ctl.send(Ctl::Send(app.frame(id, "\u{3}"))).unwrap();
    records(&mut core, &[env]).await;
}

/// A program blocked in a shell stays in Needs you through a node's restart (osc-review, thread 7940 [9347]
/// P2-4): the next node carries the shell on with what its programs had said, and its first set has it.
#[tokio::test]
async fn a_shells_records_outlive_its_node() {
    let dir = Scratch::new("tneedskeep");
    let mut core = Mock::start(Opts { term_resume: Some(60.0), ..Opts::default() }).await;
    let mut first = node(&dir, &core, &[]);
    let (_, _, _, ctl) = core.hello(5.0).await.unwrap();
    let (id, byte) = ("term_r1", 78u8);
    let mut app = App::new(&dir.path("secret.key"), byte, "shell");
    ctl.send(Ctl::Send(open_shell(903, id, &app, &dir.0))).unwrap();
    ctl_frame(&mut core, id, "opened", 5.0).await;
    let blocked = "printf '\\033]7501;state=blocked:kind=auth:app=gh:id=login\\007'\n";
    ctl.send(Ctl::Send(app.frame(id, blocked))).unwrap();
    let want = [("testbox/terminals/term_r1/id/login", "blocked")];
    let before = core
        .call(25.0, |f| f["path"] == "/v1/node/needs" && f["body"]["records"].as_array().is_some_and(|r| !r.is_empty()))
        .await
        .expect("the blocked record");
    assert_eq!(before["body"]["records"][0]["id"], want[0].0);
    let was = before["body"]["incarnation"].as_u64().unwrap();

    // the node stops (an update); the next one carries the shell on, and its first set still has the record
    unsafe { libc::kill(first.child.id() as i32, libc::SIGTERM) };
    first.exited(10.0).await;
    let second = node(&dir, &core, &[]);
    let (_, _, _, ctl) = core.hello(10.0).await.expect("the next node");
    let next = core
        .call(25.0, |f| f["path"] == "/v1/node/needs" && f["body"]["incarnation"].as_u64() != Some(was))
        .await
        .expect("the next node's first set");
    assert_eq!(next["body"]["records"].as_array().map(|r| r.len()), Some(1), "{next}");
    assert_eq!((next["body"]["records"][0]["id"].clone(), next["body"]["rev"].clone()), (json!(want[0].0), json!(1)));
    assert!(second.log_text().contains("terminal term_r1 carried on from the last node"), "{}", second.log_text());
    // closed: its records go, and so does what was kept of them
    ctl.send(Ctl::Send(json!({"t": "term_ctl", "id": id, "op": "close", "reason": "done"}))).unwrap();
    records(&mut core, &[]).await;
    assert!(!dir.path("terms/term_r1.needs.json").exists());
}

#[tokio::test]
async fn a_shell_outlives_its_node() {
    let dir = Scratch::new("tkeep");
    let mut core = Mock::start(Opts { term_resume: Some(60.0), ..Opts::default() }).await;
    let mut first = node(&dir, &core, &[]);
    let (_, _, _, ctl) = core.hello(5.0).await.unwrap();
    let (id, byte) = ("term_k1", 77u8);
    let mut app = App::new(&dir.path("secret.key"), byte, "shell");
    ctl.send(Ctl::Send(open_shell(902, id, &app, &dir.0))).unwrap();
    ctl_frame(&mut core, id, "opened", 5.0).await;
    ctl.send(Ctl::Send(app.frame(id, "X=41; echo SET_$((X))\n"))).unwrap();
    Screen::new().until(&mut core, &app, id, "SET_41", 10.0).await.unwrap();

    // the node stops (an update): its shell carries on in its keeper, and the next node claims it
    unsafe { libc::kill(first.child.id() as i32, libc::SIGTERM) };
    first.exited(10.0).await;
    // what the shell prints meanwhile is kept for the next node
    let second = node(&dir, &core, &[]);
    let (_, _, _, ctl) = core.hello(10.0).await.expect("the next node");
    assert_eq!(claim(&mut core, 10.0).await["terminals"], json!([{"id": id, "epoch": 1}]));
    app.enter_epoch(&[byte; 32], 1);
    ctl.send(Ctl::Send(app.frame(id, "echo AGAIN_$((X+1))\n"))).unwrap();
    Screen::new().until(&mut core, &app, id, "AGAIN_42", 10.0).await.unwrap();
    assert!(second.log_text().contains("terminal term_k1 carried on from the last node"), "{}", second.log_text());

    // closed by the app: its keeper hangs the shell up and goes, and so does its state
    ctl.send(Ctl::Send(json!({"t": "term_ctl", "id": id, "op": "close", "reason": "done"}))).unwrap();
    ctl_frame(&mut core, id, "closed", 5.0).await;
    for _ in 0..50 {
        if !dir.path("terms/term_k1.sock").exists() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("the keeper stayed");
}

#[tokio::test]
async fn a_shell_outlives_an_update_that_moves_a_new_file_in() {
    let dir = Scratch::new("tupd");
    // the node runs from its own copy, as from ~/.local/bin/pointman-node
    std::fs::create_dir_all(dir.path("bin")).unwrap();
    let exe = dir.path("bin/pointman-node");
    std::fs::copy(env!("CARGO_BIN_EXE_pointman"), &exe).unwrap();
    let mut core = Mock::start(Opts { term_resume: Some(60.0), ..Opts::default() }).await;
    let from = |dir: &Scratch, core: &Mock| {
        let (key, allow) = (dir.path("secret.key").to_string_lossy().into_owned(), allow(dir));
        let args = [
            "--kinds",
            "node_ping,terminal.open",
            "--machine",
            MACHINE,
            "--key-file",
            &key,
            "--allow-file",
            &allow,
            "--shell",
            "/bin/sh",
        ];
        Node::start_from(&exe, dir, &core.url(), TOKEN, &args, &[])
    };
    let mut first = from(&dir, &core);
    let (_, _, _, ctl) = core.hello(5.0).await.unwrap();
    let (id, byte) = ("term_u1", 78u8);
    let mut app = App::new(&dir.path("secret.key"), byte, "shell");
    ctl.send(Ctl::Send(open_shell(905, id, &app, &dir.0))).unwrap();
    ctl_frame(&mut core, id, "opened", 5.0).await;
    ctl.send(Ctl::Send(app.frame(id, "X=41; echo SET_$((X))\n"))).unwrap();
    Screen::new().until(&mut core, &app, id, "SET_41", 10.0).await.unwrap();
    unsafe { libc::kill(first.child.id() as i32, libc::SIGTERM) };
    first.exited(10.0).await;

    // the update: a new file at the same path (copied in, then moved over it, as the installers do)
    use std::os::unix::fs::MetadataExt;
    let before = std::fs::metadata(&exe).unwrap().ino();
    std::fs::copy(env!("CARGO_BIN_EXE_pointman"), dir.path("bin/pointman-node.new")).unwrap();
    std::fs::rename(dir.path("bin/pointman-node.new"), &exe).unwrap();
    assert_ne!(std::fs::metadata(&exe).unwrap().ino(), before, "the update is a new file");

    // the node started from it again adopts the shell, and the keeper takes it
    let second = from(&dir, &core);
    let (_, _, _, ctl) = core.hello(10.0).await.expect("the next node");
    assert_eq!(claim(&mut core, 10.0).await["terminals"], json!([{"id": id, "epoch": 1}]));
    app.enter_epoch(&[byte; 32], 1);
    ctl.send(Ctl::Send(app.frame(id, "echo AGAIN_$((X+1))\n"))).unwrap();
    Screen::new().until(&mut core, &app, id, "AGAIN_42", 10.0).await.unwrap();
    assert!(second.log_text().contains("terminal term_u1 carried on from the last node"), "{}", second.log_text());
    ctl.send(Ctl::Send(json!({"t": "term_ctl", "id": id, "op": "close", "reason": "done"}))).unwrap();
    ctl_frame(&mut core, id, "closed", 5.0).await;
}

#[tokio::test]
async fn a_keeper_a_node_left_before_setting_it_up_is_hung_up_at_once() {
    let dir = Scratch::new("tnoset");
    let terms = dir.path("terms");
    std::fs::create_dir_all(&terms).unwrap();
    std::fs::set_permissions(&terms, std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
    // a node started this keeper and stopped before it said what it holds
    let mut keeper = std::process::Command::new(env!("CARGO_BIN_EXE_pointman"))
        .args(["term-keep", "--id", "term_n1", "--shell", "/bin/sh", "--cols", "80", "--rows", "24", "--dir"])
        .arg(&terms)
        .arg("--folder")
        .arg(&dir.0)
        .env("HOME", &dir.0)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    for _ in 0..200 {
        if terms.join("term_n1.sock").exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let mut core = Mock::start(Opts { term_resume: Some(60.0), ..Opts::default() }).await;
    let node = node(&dir, &core, &[]);
    core.hello(5.0).await.unwrap();
    // the next node finds it, hears nothing of it, and hangs it up rather than leave it 120 s
    let mut ended = None;
    for _ in 0..150 {
        ended = keeper.try_wait().unwrap();
        if ended.is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    if ended.is_none() {
        let _ = keeper.kill();
    }
    assert!(ended.is_some_and(|s| s.success()), "the keeper was left running");
    assert!(
        node.log_text().contains("terminal term_n1 not carried on: its keeper said nothing of it"),
        "{}",
        node.log_text()
    );
    assert!(!terms.join("term_n1.sock").exists());
}

#[tokio::test]
async fn a_shell_core_wont_take_back_is_closed() {
    let dir = Scratch::new("tnothere");
    let gone = |id: &str| !dir.path(&format!("terms/{id}.sock")).exists();
    let mut core = Mock::start(Opts { term_resume: Some(60.0), ..Opts::default() }).await;
    let mut first = node(&dir, &core, &[]);
    let (_, _, _, ctl) = core.hello(5.0).await.unwrap();
    let app = App::new(&dir.path("secret.key"), 78, "shell");
    ctl.send(Ctl::Send(open_shell(903, "term_n1", &app, &dir.0))).unwrap();
    ctl_frame(&mut core, "term_n1", "opened", 5.0).await;
    unsafe { libc::kill(first.child.id() as i32, libc::SIGTERM) };
    first.exited(10.0).await;

    // a core that doesn't take terminals back: the next node closes what it found, its keeper and all
    let mut other = Mock::start(Opts::default()).await;
    let mut second = node(&dir, &other, &[]);
    other.hello(10.0).await.expect("the next node");
    let closed = ctl_frame(&mut other, "term_n1", "closed", 10.0).await;
    assert_eq!(closed["reason"], "core doesn't take terminals back");
    for _ in 0..50 {
        if gone("term_n1") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(gone("term_n1"), "its keeper stayed:\n{}", second.log_text());
    unsafe { libc::kill(second.child.id() as i32, libc::SIGTERM) };
    second.exited(10.0).await;

    // one core says it doesn't hold (its 60 s gone, say) is closed when it answers so
    let mut third = node(&dir, &core, &[]);
    let (_, _, _, ctl) = core.hello(10.0).await.unwrap();
    let app = App::new(&dir.path("secret.key"), 79, "shell");
    ctl.send(Ctl::Send(open_shell(904, "term_n2", &app, &dir.0))).unwrap();
    ctl_frame(&mut core, "term_n2", "opened", 5.0).await;
    unsafe { libc::kill(third.child.id() as i32, libc::SIGTERM) };
    third.exited(10.0).await;
    let fourth = node(&dir, &core, &[]);
    let (_, _, _, ctl) = core.hello(10.0).await.unwrap();
    assert_eq!(claim(&mut core, 10.0).await["terminals"], json!([{"id": "term_n2", "epoch": 1}]));
    ctl.send(Ctl::Send(json!({"t": "term_ctl", "id": "term_n2", "op": "close", "reason": "not held"}))).unwrap();
    assert_eq!(ctl_frame(&mut core, "term_n2", "closed", 5.0).await["reason"], "not held");
    for _ in 0..50 {
        if gone("term_n2") {
            drop(fourth);
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("the keeper stayed:\n{}", fourth.log_text());
}

#[tokio::test]
async fn a_session_terminal_outlives_its_node() {
    let dir = Scratch::new("tsessk");
    let mut core = Mock::start(Opts { term_resume: Some(60.0), ..Opts::default() }).await;
    let allow = allow(&dir);
    let mut first = node_for_sessions(&dir, &core, "terminal.open", &allow);
    let (_, _, _, ctl) = core.hello(5.0).await.unwrap();
    first.socket_ready().await;
    scene_session(&dir, &first, "one\ntwo\n> ").await;
    let (id, byte) = ("term_w2", 81u8);
    let mut app = App::new(&dir.path("secret.key"), byte, "session");
    ctl.send(Ctl::Send(json!({"t": "command", "id": 905, "kind": "terminal.open", "params": {
        "terminal": id, "kind": "session", "handle": "scene", "cols": 80, "rows": 24, "sealed_key": app.sealed}})))
        .unwrap();
    ctl_frame(&mut core, id, "opened", 5.0).await;
    Screen::new().until(&mut core, &app, id, "two", 5.0).await.unwrap();
    ctl.send(Ctl::Send(json!({"t": "term_ctl", "id": id, "op": "keys", "on": true}))).unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;

    // the node stops; the session's keeper keeps it, and the next node carries on with both: it claims the
    // session's terminal, draws it whole under epoch 1's key, and its keys are still on
    unsafe { libc::kill(first.child.id() as i32, libc::SIGTERM) };
    first.exited(10.0).await;
    let second = node_for_sessions(&dir, &core, "terminal.open", &allow);
    let (_, _, _, ctl) = core.hello(10.0).await.expect("the next node");
    assert_eq!(claim(&mut core, 10.0).await["terminals"], json!([{"id": id, "epoch": 1}]));
    app.enter_epoch(&[byte; 32], 1);
    let mut screen = Screen::new();
    screen.until(&mut core, &app, id, "two", 5.0).await.unwrap();
    assert!(screen.out.starts_with("\x1b[?25l\x1b[0m\x1b[2J"), "drawn whole: {:?}", screen.out);
    ctl.send(Ctl::Send(app.frame(id, "ok\r"))).unwrap();
    for _ in 0..40 {
        if typed(&dir).contains("ok\r") {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("not typed after the restart:\n{}", second.log_text());
}

/// Review (6653 [6840]): a keeper talks only to the node's binary. Any other process of the same user (an
/// agent) that connects to its socket is refused, and the node keeps its shell.
#[tokio::test]
async fn a_local_process_cant_take_a_keepers_shell() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let dir = Scratch::new("thijk");
    let mut core = Mock::start(Opts { term_resume: Some(60.0), ..Opts::default() }).await;
    let _node = node(&dir, &core, &[]);
    let (_, _, _, ctl) = core.hello(5.0).await.unwrap();
    let id = "term_h1";
    let mut app = App::new(&dir.path("secret.key"), 92, "shell");
    ctl.send(Ctl::Send(open_shell(912, id, &app, &dir.0))).unwrap();
    ctl_frame(&mut core, id, "opened", 5.0).await;
    ctl.send(Ctl::Send(app.frame(id, "SECRET=hunter2\n"))).unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await;

    // not the node: a plain connect, then keys
    let mut s = tokio::net::UnixStream::connect(dir.path("terms/term_h1.sock")).await.expect("connects");
    let cmd = b"echo HIJACK_$SECRET\n";
    let mut m = vec![2u8];
    m.extend_from_slice(&(cmd.len() as u32).to_be_bytes());
    m.extend_from_slice(cmd);
    let _ = s.write_all(&m).await;
    let mut seen = Vec::new();
    let mut buf = vec![0u8; 65536];
    let _ = tokio::time::timeout(Duration::from_secs(3), async {
        while let Ok(n) = s.read(&mut buf).await {
            if n == 0 {
                break;
            }
            seen.extend_from_slice(&buf[..n]);
        }
    })
    .await;
    assert!(seen.is_empty(), "the keeper said something to a stranger: {:?}", String::from_utf8_lossy(&seen));
    // the shell is still the node's: nothing was typed into it, and the app goes on with it
    ctl.send(Ctl::Send(app.frame(id, "echo STILL_${SECRET}_$((1+1))\n"))).unwrap();
    let (out, _) = through_core(&mut core, &app, id, "STILL_hunter2_2", 10.0).await;
    assert!(!out.contains("HIJACK_hunter2"), "{out}");
}

/// Review (6653 [6840]): the keeper moves the epoch on, so no two claims of a terminal, by one node or the
/// next, are in the same epoch.
#[tokio::test]
async fn an_epoch_is_never_used_twice() {
    let dir = Scratch::new("tepoch");
    let mut core = Mock::start(Opts { term_resume: Some(60.0), ..Opts::default() }).await;
    let mut first = node(&dir, &core, &[]);
    let (_, _, _, ctl) = core.hello(5.0).await.unwrap();
    let id = "term_e1";
    let app = App::new(&dir.path("secret.key"), 93, "shell");
    ctl.send(Ctl::Send(open_shell(913, id, &app, &dir.0))).unwrap();
    ctl_frame(&mut core, id, "opened", 5.0).await;
    // the stream drops twice, then the node stops and the next one carries on: 1, 2, then 3
    let mut seen = Vec::new();
    let mut ctl = ctl;
    for _ in 0..2 {
        ctl.send(Ctl::Close).unwrap();
        ctl = core.hello(15.0).await.expect("back").3;
        seen.push(claim(&mut core, 5.0).await["terminals"][0]["epoch"].as_u64().unwrap());
    }
    unsafe { libc::kill(first.child.id() as i32, libc::SIGTERM) };
    first.exited(10.0).await;
    let _second = node(&dir, &core, &[]);
    core.hello(10.0).await.expect("the next node");
    seen.push(claim(&mut core, 10.0).await["terminals"][0]["epoch"].as_u64().unwrap());
    assert_eq!(seen, [1, 2, 3]);
}

/// Review (6653 [6840]): a node started next carries a terminal on only while this machine would still open it as
/// it was opened: an unsigned shell isn't, once node-allow.toml says shells need a device's signature.
#[tokio::test]
async fn adopting_checks_this_machine_still_opens_it() {
    let dir = Scratch::new("tallow");
    let mut core = Mock::start(Opts { term_resume: Some(60.0), ..Opts::default() }).await;
    let mut first = node(&dir, &core, &[]);
    let (_, _, _, ctl) = core.hello(5.0).await.unwrap();
    let id = "term_a1";
    let app = App::new(&dir.path("secret.key"), 94, "shell");
    ctl.send(Ctl::Send(open_shell(914, id, &app, &dir.0))).unwrap();
    ctl_frame(&mut core, id, "opened", 5.0).await;
    unsafe { libc::kill(first.child.id() as i32, libc::SIGTERM) };
    first.exited(10.0).await;
    // shells need a device's signature here now
    let (key, strict) = (dir.path("secret.key").to_string_lossy().into_owned(), dir.path("strict.toml"));
    std::fs::write(&strict, "require_signed = [\"shell\"]\n").unwrap();
    let strict = strict.to_string_lossy().into_owned();
    let args =
        ["--kinds", "node_ping,terminal.open", "--machine", MACHINE, "--key-file", &key, "--allow-file", &strict];
    let second = Node::start(&dir, &core.url(), TOKEN, &args);
    core.hello(10.0).await.expect("the next node");
    for _ in 0..50 {
        if !dir.path("terms/term_a1.sock").exists() {
            let log = second.log_text();
            assert!(log.contains("terminal term_a1 not carried on"), "{log}");
            assert!(log.contains("only when a device signs it"), "{log}");
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("its keeper stayed:\n{}", second.log_text());
}

// ------------------------------------------------------------------------------- an agent drives a shell

/// A node taking terminals and agents' drives, its shells signed by `phone`.
fn driving_node(dir: &Scratch, core: &Mock, phone: &Phone, extra: &[&str]) -> Node {
    let (key, allow) = (dir.path("secret.key").to_string_lossy().into_owned(), pinned(dir, false, &[phone]));
    let mut args = vec![
        "--kinds",
        "terminal.open,terminal.drive",
        "--machine",
        MACHINE,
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

/// A signed shell's open with an agent let in (`driver` fields in the signature and the body alike).
fn driven_shell(job: i64, id: &str, app: &App, dir: &Scratch, phone: &Phone, nonce: u32, driver: Value) -> Value {
    let oid = format!("open-{nonce:016x}");
    let mut payload = open_payload(app, &oid, &dir.0, nonce);
    let mut cmd = signed_shell(job, id, app, &dir.0, &oid, Value::Null);
    for (k, v) in driver.as_object().unwrap() {
        payload[k] = v.clone();
        cmd["params"][k] = v.clone();
    }
    cmd["params"]["signed"] = phone.sign(&payload);
    cmd
}

fn drive(job: i64, id: &str, handle: &str, op: Value) -> Value {
    let mut params = json!({"terminal": id, "handle": handle});
    for (k, v) in op.as_object().unwrap() {
        params[k] = v.clone();
    }
    json!({"t": "command", "id": job, "kind": "terminal.drive", "params": params})
}

/// A sealed control in a signed terminal's frame (tag 0x01).
fn sealed(app: &mut App, id: &str, control: Value) -> Value {
    let mut b = vec![1u8];
    b.extend(serde_json::to_vec(&control).unwrap());
    app.frame_bytes(id, &b)
}

/// Panel Control (thread 7347): an agent the person lets in types into the shell, reads it and waits on it;
/// read only when that's all it's let do; never an agent it didn't name, nor after the person takes it back.
#[tokio::test]
async fn an_agent_drives_a_shell_the_person_lets_it_into() {
    let dir = Scratch::new("tdrive");
    let mut core = Mock::start(Opts::default()).await;
    let phone = Phone::new(21);
    let _node = driving_node(&dir, &core, &phone, &[]);
    let (_, _, _, ctl) = core.hello(5.0).await.unwrap();
    let (id, mut app) = ("term_dv1", App::new(&dir.path("secret.key"), 101, "shell"));
    let until = unix_now() as u64 + 600;
    let driver = json!({"driver": "panels", "driver_until": until, "driver_mode": "type"});
    ctl.send(Ctl::Send(driven_shell(1201, id, &app, &dir, &phone, 1, driver))).unwrap();
    ctl_frame(&mut core, id, "opened", 5.0).await;
    let told = ctl_frame(&mut core, id, "driver", 5.0).await;
    assert_eq!((told["handle"].clone(), told["mode"].clone()), (json!("panels"), json!("type")), "{told}");
    assert_eq!(told["until"], json!(until));

    // it types, and the screen comes back
    ctl.send(Ctl::Send(drive(
        1202,
        id,
        "panels",
        json!({"op": "send", "text": "echo DRIVE_$((6*7))", "keys": ["Enter"]}),
    )))
    .unwrap();
    let r = report(&mut core, 1202).await;
    assert_eq!(r["status"], "done", "{r}");
    // it waits for what a slower command prints, and reads a few lines
    ctl.send(Ctl::Send(drive(
        1203,
        id,
        "panels",
        json!({"op": "send", "text": "sleep 0.5; echo WAITED_$((1+1))", "keys": ["Enter"]}),
    )))
    .unwrap();
    report(&mut core, 1203).await;
    ctl.send(Ctl::Send(drive(1204, id, "panels", json!({"op": "wait", "pattern": "^WAITED_\\d+$", "timeout": 10}))))
        .unwrap();
    let r = report(&mut core, 1204).await;
    assert_eq!(r["result"]["matched"], true, "{r}");
    let text = r["result"]["text"].as_str().unwrap();
    assert!(text.contains("DRIVE_42") && text.contains("WAITED_2"), "{text}");
    ctl.send(Ctl::Send(drive(1205, id, "panels", json!({"op": "read", "lines": 2})))).unwrap();
    let r = report(&mut core, 1205).await;
    assert!(r["result"]["text"].as_str().unwrap().lines().count() <= 2, "{r}");
    // a wait that never matches says so, in its time
    ctl.send(Ctl::Send(drive(1206, id, "panels", json!({"op": "wait", "pattern": "NEVER_HERE", "timeout": 1}))))
        .unwrap();
    assert_eq!(report(&mut core, 1206).await["result"]["matched"], false);
    // another agent isn't let in
    refused(&mut core, &ctl, 1207, drive(0, id, "scene", json!({"op": "read"})), "isn't let into").await;

    // the person lets it only read now (sealed): it reads, but can't type
    let control = json!({"op": "driver", "handle": "panels", "until": until, "mode": "read"});
    ctl.send(Ctl::Send(sealed(&mut app, id, control))).unwrap();
    assert_eq!(ctl_frame(&mut core, id, "driver", 5.0).await["mode"], "read");
    refused(&mut core, &ctl, 1208, drive(0, id, "panels", json!({"op": "send", "text": "x"})), "may read").await;
    ctl.send(Ctl::Send(drive(1209, id, "panels", json!({"op": "read"})))).unwrap();
    assert_eq!(report(&mut core, 1209).await["status"], "done");

    // core can't let anyone in: a driver control in the clear is ignored
    ctl.send(Ctl::Send(json!({"t": "term_ctl", "id": id, "op": "driver", "handle": "scene", "mode": "type"}))).unwrap();
    refused(&mut core, &ctl, 1210, drive(0, id, "scene", json!({"op": "send", "text": "x"})), "isn't let into").await;

    // the person takes it back
    ctl.send(Ctl::Send(sealed(&mut app, id, json!({"op": "driver", "handle": null})))).unwrap();
    assert_eq!(ctl_frame(&mut core, id, "driver", 5.0).await["handle"], Value::Null);
    refused(&mut core, &ctl, 1211, drive(0, id, "panels", json!({"op": "read"})), "isn't let into").await;
}

/// Panel Control: an agent is let in only by what the person's device signed or sealed. An unsigned open's
/// driver is ignored, and a signed one whose driver fields core changed (or left out) is refused.
#[tokio::test]
async fn core_cant_let_an_agent_in() {
    let dir = Scratch::new("tdrivenot");
    let mut core = Mock::start(Opts::default()).await;
    let phone = Phone::new(22);
    let _node = driving_node(&dir, &core, &phone, &[]);
    let (_, _, _, ctl) = core.hello(5.0).await.unwrap();
    let until = unix_now() as u64 + 600;

    // a driver in the body the device didn't sign
    let app = App::new(&dir.path("secret.key"), 102, "shell");
    let mut cmd = driven_shell(0, "term_dn1", &app, &dir, &phone, 2, json!({}));
    cmd["params"]["driver"] = json!("panels");
    refused(&mut core, &ctl, 1221, cmd, "doesn't match the request (driver)").await;
    // read, as signed, made type by core leaving the mode out
    let app = App::new(&dir.path("secret.key"), 103, "shell");
    let signed = json!({"driver": "panels", "driver_until": until, "driver_mode": "read"});
    let mut cmd = driven_shell(0, "term_dn2", &app, &dir, &phone, 3, signed);
    cmd["params"].as_object_mut().unwrap().remove("driver_mode");
    refused(&mut core, &ctl, 1222, cmd, "doesn't match the request (driver_mode)").await;
    // a longer time than signed
    let app = App::new(&dir.path("secret.key"), 104, "shell");
    let mut cmd =
        driven_shell(0, "term_dn3", &app, &dir, &phone, 4, json!({"driver": "panels", "driver_until": until}));
    cmd["params"]["driver_until"] = json!(until + 3600);
    refused(&mut core, &ctl, 1223, cmd, "doesn't match the request (driver_until)").await;
}

/// Panel Control: an agent's time in a shell runs out, and the app hears so.
#[tokio::test]
async fn an_agents_time_runs_out() {
    let dir = Scratch::new("tdriveend");
    let mut core = Mock::start(Opts::default()).await;
    let phone = Phone::new(23);
    let _node = driving_node(&dir, &core, &phone, &[]);
    let (_, _, _, ctl) = core.hello(5.0).await.unwrap();
    let (id, app) = ("term_de1", App::new(&dir.path("secret.key"), 105, "shell"));
    let driver = json!({"driver": "panels", "driver_until": unix_now() as u64 + 2});
    ctl.send(Ctl::Send(driven_shell(1231, id, &app, &dir, &phone, 5, driver))).unwrap();
    assert_eq!(ctl_frame(&mut core, id, "driver", 5.0).await["handle"], "panels");
    let over = ctl_frame(&mut core, id, "driver", 10.0).await;
    assert_eq!(over["handle"], Value::Null, "{over}");
    refused(&mut core, &ctl, 1232, drive(0, id, "panels", json!({"op": "read"})), "isn't let into").await;
}
