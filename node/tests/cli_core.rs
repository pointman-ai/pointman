//! MB-379: `pointman core ext`, native, the real binary against a stand-in core, with cli.py's printed lines;
//! and core's own commands, `core token` and `pair` among them (thread 10562 [11241]: a token is never made
//! from a machine), which only say where they run, with nothing handed to Python or core.

// Unix only for now: these drive the node through its Unix socket, signals and sh stand-ins (MB-359).
#![cfg(unix)]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};

mod approver;
use approver::Approver;

const TOKEN: &str = "machine-token";
const PERSON: &str = "person-token";

#[derive(Debug, Clone)]
struct Got {
    method: String,
    path: String,
    auth: String,
}

/// A stand-in core on 127.0.0.1 that answers each request with the next (status, body) in order.
struct Core {
    url: String,
    got: Arc<Mutex<Vec<Got>>>,
}

impl Core {
    fn start(answers: Vec<(u16, Value)>) -> Core {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let got = Arc::new(Mutex::new(vec![]));
        let seen = got.clone();
        std::thread::spawn(move || {
            for (stream, (status, answer)) in listener.incoming().zip(answers) {
                let mut stream = stream.unwrap();
                let mut r = BufReader::new(stream.try_clone().unwrap());
                let mut line = String::new();
                r.read_line(&mut line).unwrap();
                let mut parts = line.split_whitespace();
                let (method, path) = (parts.next().unwrap().to_string(), parts.next().unwrap().to_string());
                let (mut len, mut auth) = (0usize, String::new());
                loop {
                    let mut h = String::new();
                    r.read_line(&mut h).unwrap();
                    if h.trim().is_empty() {
                        break;
                    }
                    let (k, v) = h.split_once(':').unwrap();
                    match k.to_ascii_lowercase().as_str() {
                        "content-length" => len = v.trim().parse().unwrap(),
                        "authorization" => auth = v.trim().to_string(),
                        _ => {}
                    }
                }
                let mut buf = vec![0; len];
                r.read_exact(&mut buf).unwrap();
                seen.lock().unwrap().push(Got { method, path, auth });
                let out = answer.to_string();
                write!(
                    stream,
                    "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{out}",
                    out.len()
                )
                .unwrap();
            }
        });
        Core { url, got }
    }

    fn got(&self) -> Vec<Got> {
        self.got.lock().unwrap().clone()
    }

    fn calls(&self) -> Vec<String> {
        self.got().iter().map(|g| format!("{} {}", g.method, g.path)).collect()
    }
}

/// A HOME of its own for one test: agent.toml pointing at `core`, a node (a stand-in) that approves each card
/// and makes its calls to `core` as the person, and a bin with a Python CLI that leaves a mark if anything is
/// handed to it.
fn scratch(core: &Core) -> (PathBuf, Approver) {
    let dir = approver::short_home();
    std::fs::create_dir_all(dir.join("bin")).unwrap();
    std::fs::write(
        dir.join("agent.toml"),
        format!("server = \"{}\"\ntoken = \"{TOKEN}\"\nroot = \"~\"\nname = \"studio\"\n", core.url),
    )
    .unwrap();
    let py = dir.join("bin/pointman-py");
    std::fs::write(&py, format!("#!/bin/sh\necho \"$@\" > {}\n", dir.join("PYTHON-RAN").display())).unwrap();
    std::fs::set_permissions(&py, std::fs::Permissions::from_mode(0o755)).unwrap();
    let node = Approver::start(&dir, &core.url, PERSON);
    (dir, node)
}

/// The binary in `dir`'s world (its PATH: the stand-ins, then /bin), with `stdin` piped in.
fn pointman(dir: &Path, args: &[&str], stdin: &str) -> std::process::Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_pointman"))
        .args(args)
        .env_clear()
        .env("HOME", dir)
        .env("PATH", format!("{}:/bin", dir.join("bin").display()))
        .env("TZ", "UTC")
        .env("POINTMAN_AGENT_CONFIG", dir.join("agent.toml"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(stdin.as_bytes()).unwrap();
    child.wait_with_output().unwrap()
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

fn me() -> (u16, Value) {
    (200, json!({"me": {"handle": "james", "workspaces": [{"id": "ws_1"}]}}))
}

/// `ext list` reads the catalogue as this machine; `ext remove` is yours, approved on your device.
#[test]
fn the_catalogue_is_listed_here_and_one_removed_as_you() {
    let core = Core::start(vec![
        me(),
        // ListExtensions, in protobuf's standard JSON
        (
            200,
            json!({"extensions": [
                {"id": "rota", "name": "Rota", "version": "0.9.1", "runsIn": "RUNS_IN_NODE",
                 "state": "STATE_READY",
                 "source": {"repo": "pointman-ai/mb-rota", "tag": "v0.9.1", "commit": "0123456789abcdef"},
                 "nodes": [{"node": {"id": "node_1"}, "machine": {"name": "mac-m4"}, "state": "running"},
                           {"node": {"id": "node_2"}, "state": "running"}]},
                {"id": "github", "name": "GitHub", "version": "1.0.0", "runsIn": "RUNS_IN_CORE",
                 "state": "STATE_READY"}
            ]}),
        ),
        me(),
        (200, json!({})),
        me(),
        (200, json!({"versions": 3})),
        me(),
        (404, json!({"error": {"code": "not_found", "message": "no such extension"}})),
    ]);
    let (dir, node) = scratch(&core);
    let out = pointman(&dir, &["core", "ext", "list"], "");
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(
        text(&out.stdout),
        format!(
            "  {:<14} {:<10} pointman-ai/mb-rota v0.9.1 (0123456)  on mac-m4, ?\n  {:<14} {:<10} core\n",
            "rota", "0.9.1", "github", "1.0.0"
        )
    );
    assert_eq!(text(&pointman(&dir, &["core", "ext", "list"], "").stdout), "  nothing yet\n");
    let out = pointman(&dir, &["core", "ext", "remove", "rota"], "");
    assert_eq!(text(&out.stdout), "rota is out of the catalogue (3 version(s)); machines keep what they have\n");
    let out = pointman(&dir, &["core", "ext", "remove", "nope"], "");
    assert!(!out.status.success() && text(&out.stderr).contains("server: no such extension"));
    assert_eq!(
        core.calls(),
        [
            "GET /v1/me",
            "GET /v1/workspaces/ws_1/extensions",
            "GET /v1/me",
            "GET /v1/workspaces/ws_1/extensions",
            "GET /v1/me",
            "DELETE /v1/workspaces/ws_1/extensions/rota",
            "GET /v1/me",
            "DELETE /v1/workspaces/ws_1/extensions/nope"
        ]
    );
    let auths: Vec<String> = core.got().iter().map(|g| g.auth.replace("Bearer ", "")).collect();
    assert_eq!(auths, [TOKEN, TOKEN, TOKEN, TOKEN, TOKEN, PERSON, TOKEN, PERSON]);
    let cards = node.cards();
    assert_eq!(cards.len(), 2, "one card per removal, none for a list");
    assert_eq!(cards[0]["command"], "pointman core ext remove rota");
    assert_eq!(cards[0]["summary"], "Take rota out of the workspace's catalogue");
    assert_eq!(cards[0]["routes"], json!([{"method": "DELETE", "path": "/v1/workspaces/ws_1/extensions/{extension}"}]));
    assert_eq!(cards[0]["limit"], 1);
}

/// Core's own commands need its data, and a token or a pairing is only ever made where core is: each says
/// where it runs, and nothing reaches Python or core.
#[test]
fn cores_own_commands_say_where_they_run() {
    let core = Core::start(vec![]);
    let (dir, node) = scratch(&core);
    for (args, cmd) in [
        (&["core", "serve", "--port", "8787"][..], "core serve"),
        (&["core", "backup", "--keep", "60"], "core backup"),
        (&["core", "storage", "stats"], "core storage"),
        (&["core", "token", "create", "iphone"], "core token"),
        (&["core", "token", "list"], "core token"),
        (&["core", "token", "revoke", "iphone"], "core token"),
        (&["core", "token", "device", "iPhone"], "core token"),
        (&["core", "token", "keep"], "core token"),
        (&["core", "move", "to", "loft"], "core move"),
    ] {
        let out = pointman(&dir, args, "");
        let err = text(&out.stderr);
        assert!(!out.status.success(), "{args:?}");
        assert!(
            err.contains(&format!(
                "`pointman {cmd}` runs where core is: on its server, or as `uv run pointman {cmd} …`"
            )),
            "{args:?}: {err}"
        );
    }
    // a board on this machine is `pointman up`'s now (MB-1011)
    for (args, cmd) in [(&["core", "setup-local", "--root", "/x"][..], "core setup-local"), (&["launchd", "install"], "launchd")] {
        let out = pointman(&dir, args, "");
        let err = text(&out.stderr);
        assert!(!out.status.success() && err.contains(&format!("`pointman {cmd}` is gone: `pointman up`")), "{err}");
    }
    let out = pointman(&dir, &["core", "nope"], "");
    assert!(!out.status.success() && text(&out.stderr).contains("no command `core nope`"), "{}", text(&out.stderr));
    let help = text(&pointman(&dir, &["core", "--help"], "").stdout);
    assert!(help.lines().any(|l| l.trim_start().starts_with("ext")), "ext in:\n{help}");
    assert!(!help.lines().any(|l| l.trim_start().starts_with("token")), "no token command:\n{help}");
    assert!(help.contains("run where core is"), "{help}");
    let top = text(&pointman(&dir, &["--help"], "").stdout);
    // pair is a board's `up` made, where core is this machine (MB-1012)
    assert!(top.lines().any(|l| l.trim_start().starts_with("pair") && l.contains("`pointman up` made")), "{top}");
    assert!(!dir.join("PYTHON-RAN").exists() && core.calls().is_empty() && node.cards().is_empty());
}
