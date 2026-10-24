//! The slash commands from the command line, in the same words (James, thread 7431 [13755]: "CLI and slash
//! commands must always mirror each other"): `pointman pin|unpin|github|agent|machine rename` and an extension's
//! verbs (`pointman rota usage`), the real binary against a stand-in core, as tests/cli_secrets.rs does. Each sends
//! the slash command's text to `POST …/commands/run` as you, once the card your device is shown (tests/approver) is
//! approved; an extension's verbs come from core's table at run time. /token, /member add|remove and /pair make a
//! token or a pairing, which only the apps do, so they have no `pointman` form (James, thread 7431 [13870]).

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

    fn calls(&self) -> Vec<String> {
        self.got().iter().map(|g| format!("{} {}", g.method, g.path)).collect()
    }
}

/// A HOME of its own, with an agent.toml pointing at `core`, and its node (a stand-in) approving each card.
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
        .args(args)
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

fn me() -> (u16, Value) {
    (200, json!({"handle": "james", "workspaces": [{"id": "ws_1"}]}))
}

fn reply(r: &str) -> (u16, Value) {
    (200, json!({"reply": r}))
}

#[test]
fn each_slash_command_as_you_in_the_same_words() {
    // (the command line, the slash command core is sent, its thread)
    let cases: Vec<(Vec<&str>, &str, Option<&str>)> = vec![
        (
            vec!["pin", "https://x.dev/docs", "Dev", "docs", "--thread", "812"],
            "/pin https://x.dev/docs Dev docs",
            Some("thr_812"),
        ),
        (vec!["unpin", "Dev", "docs", "--thread", "812"], "/unpin Dev docs", Some("thr_812")),
        (vec!["github", "watch", "#12", "--thread", "812"], "/github watch #12", Some("thr_812")),
        (vec!["github", "unwatch", "--thread", "812"], "/github unwatch", Some("thr_812")),
        (vec!["github", "watching", "--thread", "[812]"], "/github watching", Some("thr_812")),
        (vec!["agent", "@cairn"], "/agent cairn", None),
        (vec!["agent", "cairn", "notes", "Ship", "on", "Fridays."], "/agent cairn notes Ship on Fridays.", None),
        (vec!["agent", "cairn", "profile", "none"], "/agent cairn profile none", None),
        (vec!["machine", "rename", "James's Mac", "studio"], "/machine rename 'James'\\''s Mac' studio", None),
        (vec!["secrets", "share", "DEER_API_KEY", "--thread", "812"], "/secrets get DEER_API_KEY", Some("thr_812")),
    ];
    let mut answers = vec![];
    for (i, _) in cases.iter().enumerate() {
        answers.push(me());
        answers.push(reply(&format!("**done** {i}")));
    }
    let core = Core::start(answers);
    let (dir, node) = scratch(&core);
    for (i, (args, _, _)) in cases.iter().enumerate() {
        let out = pointman(&dir, args);
        assert!(out.status.success(), "{args:?}: {}", text(&out.stderr));
        assert_eq!(text(&out.stdout), format!("done {i}\n"), "{args:?}: the reply, plain");
    }
    let got = core.got();
    let cards = node.cards();
    assert_eq!((got.len(), cards.len()), (2 * cases.len(), cases.len()));
    for (i, (args, slash, thread)) in cases.iter().enumerate() {
        let (asked, run) = (&got[2 * i], &got[2 * i + 1]);
        assert_eq!((asked.path.as_str(), asked.auth.as_str()), ("/v1/me", "Bearer machine-token"), "the workspace");
        assert_eq!((run.method.as_str(), run.path.as_str()), ("POST", "/v1/workspaces/ws_1/commands/run"));
        assert_eq!(run.auth, format!("Bearer {PERSON}"), "{args:?}: as you, not the machine");
        let mut want = json!({"text": slash});
        if let Some(t) = thread {
            want["thread"] = json!(t);
        }
        assert_eq!(run.body, want, "{args:?}");
        assert_eq!(cards[i]["summary"], json!(format!("Run {slash}")));
        assert_eq!(cards[i]["routes"], json!([{"method": "POST", "path": "/v1/workspaces/ws_1/commands/run"}]));
        assert_eq!(cards[i]["limit"], 1);
    }
}

#[test]
fn what_core_or_the_words_turn_down() {
    let core = Core::start(vec![
        me(),
        (400, json!({"error": {"code": "invalid_request", "message": "pin a link: https://… or pointman://…"}})),
    ]);
    let (dir, node) = scratch(&core);
    let out = pointman(&dir, &["pin", "x.dev", "--thread", "812"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(text(&out.stderr).contains("server: pin a link"), "{}", text(&out.stderr));
    // what the words get wrong is said before your device is asked
    for (args, said) in [
        (&["pin", "https://x.dev"][..], "--thread"),
        (&["pin", "https://x.dev", "--thread", "general"], "a thread's number"),
        (&["github", "watch", "--thread", "1"], "<PR>"),
        (&["agent", "cairn", "add"], "add <extension>"),
        (&["agent", "cairn", "grant", "x"], "invalid value 'grant'"),
        (&["machine", "rename", "old"], "<NEW>"),
        (&["secrets", "share", "DEER_API_KEY"], "--thread"),
        (&["secrets", "share", "--thread", "812"], "<NAME>"),
    ] {
        let out = pointman(&dir, args);
        assert!(!out.status.success(), "{args:?}");
        assert!(text(&out.stderr).contains(said), "{args:?}: {}", text(&out.stderr));
    }
    assert_eq!((core.got().len(), node.cards().len()), (2, 1));
}

#[test]
fn denied_on_your_device_nothing_runs() {
    let core = Core::start(vec![me()]);
    let dir = approver::short_home();
    std::fs::write(
        dir.join("agent.toml"),
        format!("server = \"{}\"\ntoken = \"{TOKEN}\"\nname = \"studio\"\n", core.url),
    )
    .unwrap();
    let _node = Approver::denying(&dir);
    let out = pointman(&dir, &["agent", "cairn"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(text(&out.stderr).contains("denied on your device"), "{}", text(&out.stderr));
    assert_eq!(core.calls(), ["GET /v1/me"]);
}

/// A token or a pairing is made only in the apps, never on a machine (thread 10562 [11241]), so /token, /member
/// add|remove and /pair have no `pointman` form (James, thread 7431 [13870]): nothing of yours is asked.
#[test]
fn what_makes_a_token_isnt_a_command_here() {
    let none = || (200, json!([{"id": "rota", "adds": ["commands"]}]));
    let core = Core::start(vec![me(), none()]);
    let (dir, node) = scratch(&core);
    let out = pointman(&dir, &["token", "create", "ci"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(text(&out.stderr).contains("no command `token`"), "{}", text(&out.stderr));
    // pair, as ever: where core is
    let out = pointman(&dir, &["pair", "iPad"]);
    assert!(text(&out.stderr).contains("`pointman pair` runs where core is"), "{}", text(&out.stderr));
    for args in [&["member", "add", "scene"][..], &["member", "remove", "scene"]] {
        let out = pointman(&dir, args);
        assert!(!out.status.success() && text(&out.stderr).contains("unrecognized subcommand"), "{args:?}");
    }
    assert!(node.cards().is_empty(), "nothing asked of you");
    assert_eq!(core.calls().len(), 2, "only whether an extension is called token, with this machine's token");
}

/// The workspace's extensions with commands, as the node's own token reads them.
fn extensions() -> (u16, Value) {
    (
        200,
        json!([{"id": "rota", "adds": ["commands", "events"]}, {"id": "github", "adds": ["commands"]},
               {"id": "spacesheep", "adds": ["mcp"]}]),
    )
}

/// Core's table, with rota's verbs and /github's, core's and the extension's.
fn table() -> (u16, Value) {
    (
        200,
        json!([
            {"name": "spawn", "usage": "/spawn …", "summary": "Start a new agent"},
            {"name": "github", "extension": "github", "usage": "/github …",
             "verbs": [{"name": "watch"}, {"name": "unwatch"}, {"name": "watching"}, {"name": "add", "summary": "Add a repo"}]},
            {"name": "rota", "extension": "rota", "usage": "/rota <usage|add> …",
             "verbs": [{"name": "usage", "summary": "Usage by account"}, {"name": "add", "summary": "Add an account", "form": "account"}]},
        ]),
    )
}

#[test]
fn an_extensions_verbs_from_cores_table() {
    let core = Core::start(vec![
        // pointman rota usage week --machine mac-m4 --thread 812
        me(),
        extensions(),
        table(),
        (200, json!({"reply": "", "post": "post_901"})),
        // pointman rota: its verbs
        me(),
        extensions(),
        table(),
        // pointman rota swap --thread 812: not one of them
        me(),
        extensions(),
        table(),
        // pointman github add owner/repo --thread 3: the extension's verb beside core's
        me(),
        extensions(),
        table(),
        reply("Added owner/repo"),
        // pointman nope go --thread 1, and pointman rota usage with no thread: nothing asked of you
        me(),
        extensions(),
        me(),
        extensions(),
    ]);
    let (dir, node) = scratch(&core);
    let out = pointman(&dir, &["rota", "usage", "week", "--machine", "mac-m4", "--thread", "812"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(text(&out.stdout), "Posted (post_901)\n");
    let out = pointman(&dir, &["rota"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(
        text(&out.stdout),
        "pointman rota <verb> [words…] [--machine M] --thread N, as /rota <verb> …:\n  usage        Usage by account\n  \
         add          Add an account\n"
    );
    let out = pointman(&dir, &["rota", "swap", "--thread", "812"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(text(&out.stderr).contains("pointman rota takes one of: usage, add"), "{}", text(&out.stderr));
    let out = pointman(&dir, &["github", "add", "owner/repo", "--thread", "3"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(text(&out.stdout), "Added owner/repo\n");
    let out = pointman(&dir, &["nope", "go", "--thread", "1"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(
        text(&out.stderr).contains("no command `nope`: pointman --help lists them, and the workspace has no extension"),
        "{}",
        text(&out.stderr)
    );
    let out = pointman(&dir, &["rota", "usage"]);
    assert!(text(&out.stderr).contains("pointman rota usage runs in a thread: --thread N"), "{}", text(&out.stderr));
    // a name no slash command can have isn't looked for
    let out = pointman(&dir, &["mcp-servers", "list"]);
    assert!(text(&out.stderr).contains("no command `mcp-servers`"), "{}", text(&out.stderr));

    let got = core.got();
    assert_eq!(
        core.calls()[..4],
        [
            "GET /v1/me",
            "GET /v1/workspaces/ws_1/extensions",
            "GET /v1/workspaces/ws_1/commands",
            "POST /v1/workspaces/ws_1/commands/run"
        ]
    );
    assert_eq!(got[1].auth, format!("Bearer {TOKEN}"), "whether it's an extension: the node's own token");
    assert!(got[2].auth == format!("Bearer {PERSON}") && got[3].auth == format!("Bearer {PERSON}"), "the rest as you");
    assert_eq!(got[3].body, json!({"text": "/rota usage week mac-m4", "thread": "thr_812"}));
    assert_eq!(got[13].body, json!({"text": "/github add owner/repo", "thread": "thr_3"}));
    assert_eq!(got.len(), 18, "{:?}", core.calls());
    let cards = node.cards();
    assert_eq!(cards.len(), 4, "the unknown command and the one without a thread asked nobody");
    assert_eq!((cards[0]["summary"].clone(), cards[0]["limit"].clone()), (json!("Run /rota usage"), json!(2)));
    assert_eq!(
        cards[0]["routes"],
        json!([{"method": "GET", "path": "/v1/workspaces/ws_1/commands"},
               {"method": "POST", "path": "/v1/workspaces/ws_1/commands/run"}])
    );
    assert_eq!((cards[1]["summary"].clone(), cards[1]["limit"].clone()), (json!("List the verbs of /rota"), json!(1)));
    assert_eq!(cards[2]["calls"], json!(["GET /v1/workspaces/ws_1/commands"]), "a verb it hasn't: never run");
}
