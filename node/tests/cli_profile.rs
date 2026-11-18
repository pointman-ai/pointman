//! AP2 (MB-400): `pointman agents export <name> [folder]`, the real binary against a stand-in core and a stand-in node
//! that approves its card (tests/approver): the agent's settings read as you, its face and the workspace's MCP servers
//! as this machine, and the repo written (node/src/cli/profile.rs has the files' own tests, and core's
//! tests/test_agent_profile_files.py checks what they hold).

// Unix only for now: these drive the node through its Unix socket, signals and sh stand-ins (MB-359).
#![cfg(unix)]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};

mod approver;
use approver::Approver;

const TOKEN: &str = "machine-token";
const PERSON: &str = "person-token";
const FACE: &str = "a face, as core serves it";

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
}

fn scratch(core: &Core) -> (PathBuf, Approver) {
    let dir = approver::short_home();
    std::fs::write(
        dir.join("agent.toml"),
        format!("server = \"{}\"\ntoken = \"{TOKEN}\"\nroot = \"~\"\nname = \"studio\"\n", core.url),
    )
    .unwrap();
    let node = Approver::start(&dir, &core.url, PERSON);
    (dir, node)
}

fn pointman(dir: &Path, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_pointman"))
        // a person's terminal: an agent's run (MB_RUN_ID) never acts as them
        .env_remove("MB_RUN_ID")
        .env_remove("POINTMAN_RUN_ID")
        .args(args)
        .current_dir(dir)
        .env("HOME", dir)
        .env("POINTMAN_AGENT_CONFIG", dir.join("agent.toml"))
        .env_remove("MB_AGENT_CONFIG")
        .stdin(Stdio::null())
        .output()
        .unwrap()
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

/// GetAgent's answer.
fn loupe() -> Value {
    json!({"agent": {"id": "mem_7", "handle": "loupe", "name": "Loupe", "clientExtension": {"id": "my-custom-client"},
           "model": "opus", "resident": true, "folder": "~/Documents/message-board",
           "description": "Product designer and UI/UX engineer.", "behaviors": [{"id": "karpathy"}],
           "permissions": ["Bash(xcodebuild:*)"]}})
}

#[test]
fn an_agent_becomes_a_profile_repo() {
    let core = Core::start(vec![
        (200, json!({"me": {"handle": "studio", "workspaces": [{"id": "ws_1"}]}})),
        (
            200,
            json!({"members": [{"id": "mem_7", "handle": "loupe", "kind": "KIND_AGENT",
                                  "avatarUrl": "/media/abc/avatar.webp?e=1&s=sig"}]}),
        ),
        (
            200,
            json!({"extensions": [{"id": "linear", "kind": "KIND_MCP", "agents": [{"id": "mem_7"}]},
                                    {"id": "rota", "kind": "KIND_EXTENSION"}]}),
        ),
        (200, loupe()),
        (200, json!(FACE)),
    ]);
    let (dir, node) = scratch(&core);
    let out = pointman(&dir, &["agents", "export", "@loupe", "--publisher", "pointman-ai"]);
    assert!(out.status.success(), "{}{}", text(&out.stdout), text(&out.stderr));
    assert!(
        text(&out.stdout).starts_with("Wrote @loupe as the profile loupe in pointman-loupe."),
        "{}",
        text(&out.stdout)
    );
    let repo = dir.join("pointman-loupe");
    let mut files: Vec<String> =
        std::fs::read_dir(&repo).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
    files.sort();
    assert_eq!(files, ["AGENT.md", "LICENSE", "README.md", "avatar.webp", "extension.toml"]);
    let toml = std::fs::read_to_string(repo.join("extension.toml")).unwrap();
    for line in [
        "id = \"loupe\"",
        "publisher = \"pointman-ai\"",
        "client = \"my-custom-client\"",
        "model = \"opus\"",
        "resident = true",
        "avatar = \"avatar.webp\"",
        "karpathy = { why",
        "linear = { why",
        "\"Bash(xcodebuild:*)\",",
    ] {
        assert!(toml.contains(line), "{line} in:\n{toml}");
    }
    assert_eq!(std::fs::read(repo.join("avatar.webp")).unwrap(), json!(FACE).to_string().into_bytes());
    // its settings as you, on one card; the rest as this machine
    let got = core.got();
    let calls: Vec<String> = got.iter().map(|g| format!("{} {}", g.method, g.path)).collect();
    assert_eq!(
        calls,
        [
            "GET /v1/me",
            "GET /v1/workspaces/ws_1/members?limit=200",
            "GET /v1/workspaces/ws_1/extensions",
            "GET /v1/workspaces/ws_1/agents:get?agent=loupe",
            "GET /media/abc/avatar.webp?e=1&s=sig"
        ]
    );
    let auths: Vec<&str> = got.iter().map(|g| g.auth.as_str()).collect();
    assert_eq!(auths[..3], [format!("Bearer {TOKEN}"), format!("Bearer {TOKEN}"), format!("Bearer {TOKEN}")]);
    assert_eq!((auths[3], auths[4]), (format!("Bearer {PERSON}").as_str(), ""), "the face is signed: no token");
    let card = &node.cards()[0];
    assert_eq!(card["command"], "pointman agents export @loupe --publisher pointman-ai");
    assert_eq!(card["summary"], "Read @loupe's settings, to export it as an agent profile");
    assert_eq!(card["routes"], json!([{"method": "GET", "path": "/v1/workspaces/ws_1/agents:get"}]));
    assert_eq!(card["limit"], 1);
}

#[test]
fn it_never_writes_over_a_folder_or_exports_a_stranger() {
    let core = Core::start(vec![
        (200, json!({"me": {"workspaces": [{"id": "ws_1"}]}})),
        (200, json!({"members": []})),
        (200, json!({"extensions": []})),
        (404, json!({"error": {"code": "not_found", "message": "agent"}})),
    ]);
    let (dir, _node) = scratch(&core);
    std::fs::create_dir_all(dir.join("taken")).unwrap();
    std::fs::write(dir.join("taken/notes.md"), "mine").unwrap();
    let out = pointman(&dir, &["agents", "export", "loupe", "taken"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(text(&out.stderr).contains("taken isn't empty: give a new folder"), "{}", text(&out.stderr));
    assert!(core.got().is_empty(), "nothing asked before the folder's checked");
    let out = pointman(&dir, &["agents", "export", "nobody"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(text(&out.stderr).contains("there's no agent called @nobody in this workspace"), "{}", text(&out.stderr));
    assert!(!dir.join("pointman-nobody").exists(), "nothing written");
    let out = pointman(&dir, &["agents", "export", "loupe", "--id", "Bad-Id"]);
    assert!(text(&out.stderr).contains("\"Bad-Id\" isn't a profile id"), "{}", text(&out.stderr));
    let out = pointman(&dir, &["agents", "export", "loupe", "--publisher", "not an account"]);
    assert!(text(&out.stderr).contains("isn't a GitHub account's name"), "{}", text(&out.stderr));
}
