//! `pointman posts create|list|get|delete` (TYPES-4, docs/dev/types.md), the commands read from the .proto files:
//! the real binary against a stand-in core that records each request and answers from a script. What they send is
//! protobuf's standard JSON on core's routes for posts (under /next until the switch); who they call as is a person's
//! or agent's token, never the machine's own (core refuses a node there). That their usage, arguments and flags are
//! core's derivation is checked in src/cli/typed.rs; core's own side of the routes in its Python suite.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};

const MACHINE: &str = "machine-token";
const AGENT: &str = "agent-token";

#[derive(Debug, Clone)]
struct Got {
    method: String,
    path: String,
    auth: String,
    body: Value,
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
                let body = serde_json::from_slice(&buf).unwrap_or(Value::Null);
                seen.lock().unwrap().push(Got { method, path, auth, body });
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

/// A home of its own for one test (so no node's socket is reached), with an agent.toml pointing at `core` that
/// has the machine's token, and `projects_token` when given.
fn scratch(name: &str, core: &Core, projects_token: Option<&str>) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("pointman-typed-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut toml = format!("server = \"{}\"\ntoken = \"{MACHINE}\"\nroot = \"~\"\nname = \"studio\"\n", core.url);
    if let Some(t) = projects_token {
        toml.push_str(&format!("projects_token = \"{t}\"\n"));
    }
    std::fs::write(dir.join("agent.toml"), toml).unwrap();
    dir
}

fn pointman(dir: &Path, token: Option<&str>, args: &[&str]) -> std::process::Output {
    let mut c = Command::new(env!("CARGO_BIN_EXE_pointman"));
    c.args(args).env("HOME", dir).env("POINTMAN_AGENT_CONFIG", dir.join("agent.toml"));
    for p in ["POINTMAN_", "MB_", "DAILIES_"] {
        for k in ["TOKEN", "SERVER", "RUN_ID"] {
            c.env_remove(format!("{p}{k}"));
        }
    }
    c.env_remove("MB_AGENT_CONFIG");
    if let Some(t) = token {
        c.env("POINTMAN_TOKEN", t);
    }
    c.output().unwrap()
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

fn me() -> (u16, Value) {
    (200, json!({"me": {"handle": "typesrust", "workspaces": [{"id": "ws_1", "name": "Pointman"}]}}))
}

fn post(id: &str, words: &str) -> Value {
    json!({"id": id, "channel": {"id": "ch_5918"}, "author": {"id": "mem_7"},
           "createdAt": "2026-10-23T10:11:00Z", "blocks": [{"text": {"markdown": words}}]})
}

#[test]
fn a_post_goes_as_standard_json_and_its_answer_comes_back_so() {
    let answer = json!({"post": post("post_19650", "Release 50 is live."), "linked": {}});
    let core = Core::start(vec![me(), (201, answer.clone())]);
    let dir = scratch("create", &core, None);
    let out = pointman(
        &dir,
        Some(AGENT),
        &[
            "posts",
            "create",
            "Release 50 is live.",
            "@shipwright: done",
            "--channel",
            "5918",
            "--reply-to",
            "19443",
            "--task",
            "TYPES-4",
            "--json",
        ],
    );
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(serde_json::from_slice::<Value>(&out.stdout).unwrap(), answer);
    let got = core.got();
    let calls: Vec<String> = got.iter().map(|g| format!("{} {}", g.method, g.path)).collect();
    assert_eq!(calls, ["GET /v1/me", "POST /v1/workspaces/ws_1/posts"]);
    assert!(got.iter().all(|g| g.auth == format!("Bearer {AGENT}")), "the agent's token, not the machine's");
    assert_eq!(
        got[1].body,
        json!({"workspace": {"id": "ws_1"}, "channel": {"id": "ch_5918"},
               "blocks": [{"text": {"markdown": "Release 50 is live."}}, {"text": {"markdown": "@shipwright: done"}}],
               "replyTo": {"id": "post_19443"}, "task": {"name": "TYPES-4"}})
    );
}

#[test]
fn reads_go_in_the_query_and_the_path() {
    let page = json!({"posts": [post("post_1", "one"), post("post_2", "two")], "linked": {}, "page": {"next": "c2"}});
    let mut later = page.clone();
    later["posts"][0]["pinnedBy"] = json!("a field from a later core"); // skipped, as rule 4 says
    let core = Core::start(vec![me(), (200, later), me(), (200, json!({"post": post("post_2", "two"), "linked": {}}))]);
    let dir = scratch("reads", &core, Some(AGENT));
    let out =
        pointman(&dir, None, &["posts", "list", "--channel", "ch_5918", "--limit", "2", "--after", "c1", "--json"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(serde_json::from_slice::<Value>(&out.stdout).unwrap(), page);
    // without --json, as core's MCP tools say it (printer.rs): its own id first
    let out = pointman(&dir, None, &["posts", "get", "post_2"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert!(text(&out.stdout).starts_with("id: post_2\n"), "{}", text(&out.stdout));
    let got = core.got();
    let calls: Vec<String> = got.iter().map(|g| format!("{} {}", g.method, g.path)).collect();
    assert_eq!(
        calls,
        [
            "GET /v1/me",
            "GET /v1/workspaces/ws_1/posts?channel=ch_5918&after=c1&limit=2",
            "GET /v1/me",
            "GET /v1/workspaces/ws_1/posts/post_2"
        ]
    );
    // with no token given, this machine's own: a read nodes may make (TYPES-24), never agent.toml's projects_token,
    // which core lets reach the project files alone
    assert!(got.iter().all(|g| g.auth == format!("Bearer {MACHINE}")), "{got:?}");
}

#[test]
fn a_write_from_a_terminal_is_yours() {
    // with no token given, a write is this machine's person's, on their device (TYPES-24): never the machine's own
    // or agent.toml's projects_token, even where nodes may make the call (CreatePost)
    let core = Core::start(vec![
        me(),
        me(),
        (403, json!({"error": {"code": "forbidden", "message": "CreatePost is for people and agents"}})),
    ]);
    let dir = scratch("machine", &core, Some(AGENT));
    let out = pointman(&dir, None, &["posts", "create", "hi", "--channel", "1"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(text(&out.stderr).contains("this acts as you"), "{}", text(&out.stderr));
    let got = core.got();
    assert!(got.iter().all(|g| g.auth == format!("Bearer {MACHINE}") && g.method == "GET"), "{got:?}");
    // given the machine's token anyway, core's 403 is said as it is
    let out = pointman(&dir, Some(MACHINE), &["posts", "create", "hi", "--channel", "1"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(text(&out.stderr).contains("server: CreatePost is for people and agents"), "{}", text(&out.stderr));
    assert_eq!(core.got().iter().filter(|g| g.method == "POST").count(), 1);
}

#[test]
fn the_vaults_list_from_a_terminal_is_yours() {
    // MB-928: core shows a machine only the secrets it stored or was given, so `secrets list` with this machine's own
    // token said "None." for a full vault. With no token given it's asked as the person, on their device (none here)
    let core = Core::start(vec![me(), me(), me()]);
    let dir = scratch("vault", &core, Some(AGENT));
    for args in [&["secrets", "list"][..], &["secrets", "get", "GH_TOKEN"]] {
        let out = pointman(&dir, None, args);
        assert_eq!(out.status.code(), Some(1), "{args:?}");
        assert!(text(&out.stderr).contains("this acts as you"), "{}", text(&out.stderr));
    }
    assert!(core.got().iter().all(|g| !g.path.contains("/secrets")), "nothing asked as the machine: {:?}", core.got());
}

#[test]
fn what_core_refuses_is_said() {
    let refused = json!({"error": {"code": "invalid_request", "message": "channel.id: value does not match regex",
                                    "violations": [{"field": "channel.id", "message": "value does not match regex"}]}});
    let core = Core::start(vec![me(), (422, refused)]);
    let dir = scratch("refused", &core, Some(AGENT));
    let out = pointman(&dir, None, &["posts", "list", "--channel", "ch_x"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(text(&out.stderr).contains("server: channel.id: value does not match regex"), "{}", text(&out.stderr));
}

#[test]
fn delete_is_asked_of_the_person() {
    // DeletePost is a person's only: it waits on their device, through this machine's node (none here)
    let core = Core::start(vec![me()]);
    let dir = scratch("delete", &core, Some(AGENT));
    let out = pointman(&dir, None, &["posts", "delete", "19443"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(text(&out.stderr).contains("this acts as you"), "{}", text(&out.stderr));
    let got = core.got();
    assert!(got.iter().all(|g| g.auth == format!("Bearer {MACHINE}") && g.method == "GET"), "{got:?}");
}

#[test]
fn help_is_read_from_the_proto() {
    let core = Core::start(vec![]);
    let dir = scratch("help", &core, None);
    let out = pointman(&dir, None, &["posts", "--help"]);
    let help = text(&out.stdout);
    for verb in ["create", "list", "get", "delete"] {
        assert!(help.contains(&format!("  {verb} ")), "{help}");
    }
    let out = pointman(&dir, None, &["posts", "create", "--help"]);
    let help = text(&out.stdout);
    assert!(help.contains("Post in a channel, or reply in a post's thread: the answer first, then the blocks."), "{help}");
    // where it goes is one of two (CreatePost's oneof): neither flag alone is required
    assert!(help.contains("Usage: pointman posts create <blocks>... [flags]"), "{help}");
    assert!(help.contains("--channel <channel id>") && help.contains("--in-thread <post id>"), "{help}");
    assert!(help.contains("--reply-to <post id>") && !help.contains("--thread"), "{help}");
    assert!(!help.contains("--token"), "{help}");
    // a missing argument is said before anything's sent
    let out = pointman(&dir, Some(AGENT), &["posts", "create", "--channel", "1"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(core.got().is_empty());
}

#[test]
fn an_agents_run_never_acts_as_the_person() {
    // a run (MB_RUN_ID) with no token given puts no card on the person's phone (TYPES-24; shipwright, thread 4555
    // [22025]): a call nodes may make goes as this machine, the rest are refused before anything is sent
    let core = Core::start(vec![me(), (200, json!({"post": post("post_9", "hi"), "linked": {}}))]);
    let dir = scratch("run", &core, Some(AGENT));
    let in_run = |args: &[&str]| {
        let mut c = Command::new(env!("CARGO_BIN_EXE_pointman"));
        c.args(args).env("HOME", &dir).env("POINTMAN_AGENT_CONFIG", dir.join("agent.toml"));
        for p in ["POINTMAN_", "MB_", "DAILIES_"] {
            for k in ["TOKEN", "SERVER", "RUN_ID"] {
                c.env_remove(format!("{p}{k}"));
            }
        }
        c.env_remove("MB_AGENT_CONFIG").env("MB_RUN_ID", "run_77");
        c.output().unwrap()
    };
    for args in [&["posts", "delete", "19443"][..], &["tasks", "create", "Fix it", "--project", "MB"]] {
        let out = in_run(args);
        assert_eq!(out.status.code(), Some(1), "{args:?}");
        assert!(text(&out.stderr).contains("which an agent's run never does"), "{args:?}: {}", text(&out.stderr));
        assert!(!text(&out.stderr).contains("acts as you"), "no card: {}", text(&out.stderr));
    }
    assert!(core.got().is_empty(), "nothing sent before");
    let out = in_run(&["posts", "create", "hi", "--channel", "1"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    let got = core.got();
    assert_eq!(got.iter().map(|g| g.method.as_str()).collect::<Vec<_>>(), ["GET", "POST"]);
    assert!(got.iter().all(|g| g.auth == format!("Bearer {MACHINE}")), "this machine's own: {got:?}");
}
