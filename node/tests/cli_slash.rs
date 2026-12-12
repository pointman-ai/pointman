//! The slash commands from the command line, in the same words (James, thread 7431 [13755]: "CLI and slash
//! commands must always mirror each other"): `pointman pin|unpin|agent|machine rename` and an extension's verbs
//! (`pointman rota usage`, `pointman github add`), the real binary against a stand-in core, as tests/cli_secrets.rs does. Each runs
//! the slash command through CommandService.RunCommand (`POST …/commands/{command}:run`) as you, once the card your
//! device is shown (tests/approver) is approved; an extension's verbs come from core's table (ListCommands) at run
//! time. /token, /member add|remove and /pair make a
//! token or a pairing, which only the apps do, so they have no `pointman` form (James, thread 7431 [13870]).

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
        // a person's terminal: an agent's run (MB_RUN_ID) never acts as them
        .env_remove("MB_RUN_ID")
        .env_remove("POINTMAN_RUN_ID")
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
    (200, json!({"me": {"handle": "james", "workspaces": [{"id": "ws_1"}]}}))
}

fn reply(r: &str) -> (u16, Value) {
    (200, json!({"reply": r}))
}

#[test]
fn spawn_uses_the_catalogue_for_a_harness_installed_only_on_a_remote_node() {
    let core = Core::start(vec![
        me(),
        (
            200,
            json!({"extensions": [
                {"id": "grok", "kind": "KIND_HARNESS"},
                {"id": "docs", "kind": "KIND_EXTENSION"}
            ]}),
        ),
        reply("Spawning scout on nixos"),
    ]);
    let (dir, node) = scratch(&core);
    // This scratch HOME has no Grok manifest or executable. Its catalogue entry is enough to parse the command.
    let out = pointman(&dir, &["spawn", "scout", "grok", "nixos", "~/work", "--no-open", "--channel", "ch_5"]);
    assert!(out.status.success(), "{}{}", text(&out.stdout), text(&out.stderr));
    assert_eq!(text(&out.stdout), "Spawning scout on nixos\n");
    let got = core.got();
    assert_eq!(got.len(), 3, "{got:?}");
    assert_eq!(got[1].method, "GET");
    assert_eq!(got[1].path, "/v1/workspaces/ws_1/extensions");
    assert_eq!(got[1].auth, format!("Bearer {TOKEN}"));
    assert_eq!(got[2].method, "POST");
    assert_eq!(got[2].path, "/v1/workspaces/ws_1/commands/spawn:run");
    assert_eq!(got[2].auth, format!("Bearer {PERSON}"));
    assert_eq!(
        got[2].body,
        json!({"workspace": {"id": "ws_1"}, "command": "spawn",
                                  "args": "scout grok nixos ~/work", "channel": {"id": "ch_5"}})
    );
    assert_eq!(node.cards().len(), 1);
    drop(node);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn each_slash_command_as_you_in_the_same_words() {
    // (the command line, the slash command core is sent, its channel)
    let cases: Vec<(Vec<&str>, &str, Option<&str>)> = vec![
        (
            vec!["pin", "https://x.dev/docs", "Dev", "docs", "--channel", "812"],
            "/pin https://x.dev/docs Dev docs",
            Some("ch_812"),
        ),
        (vec!["unpin", "Dev", "docs", "--channel", "ch_812"], "/unpin Dev docs", Some("ch_812")),
        (vec!["agent", "@cairn"], "/agent cairn", None),
        (vec!["agent", "cairn", "notes", "Ship", "on", "Fridays."], "/agent cairn notes Ship on Fridays.", None),
        (vec!["agent", "cairn", "profile", "none"], "/agent cairn profile none", None),
        (vec!["machine", "rename", "James's Mac", "studio"], "/machine rename 'James'\\''s Mac' studio", None),
        (vec!["secrets", "share", "DEER_API_KEY", "--channel", "812"], "/secrets share DEER_API_KEY", Some("ch_812")),
    ];
    // RunCommand's own words: the command's name, and the rest of the line
    let words = |slash: &str| {
        let (name, args) = slash[1..].split_once(' ').unwrap_or((&slash[1..], ""));
        (name.to_string(), args.to_string())
    };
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
    for (i, (args, slash, channel)) in cases.iter().enumerate() {
        let (asked, run) = (&got[2 * i], &got[2 * i + 1]);
        assert_eq!((asked.path.as_str(), asked.auth.as_str()), ("/v1/me", "Bearer machine-token"), "the workspace");
        let (name, rest) = words(slash);
        let route = format!("/v1/workspaces/ws_1/commands/{name}:run");
        assert_eq!((run.method.as_str(), run.path.as_str()), ("POST", route.as_str()));
        assert_eq!(run.auth, format!("Bearer {PERSON}"), "{args:?}: as you, not the machine");
        let mut want = json!({"workspace": {"id": "ws_1"}, "command": name, "args": rest});
        if let Some(c) = channel {
            want["channel"] = json!({"id": c});
        }
        assert_eq!(run.body, want, "{args:?}");
        assert_eq!(cards[i]["summary"], json!(format!("Run {slash}")));
        assert_eq!(cards[i]["routes"], json!([{"method": "POST", "path": route}]));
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
    let out = pointman(&dir, &["pin", "x.dev", "--channel", "812"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(text(&out.stderr).contains("server: pin a link"), "{}", text(&out.stderr));
    // what the words get wrong is said before your device is asked
    for (args, said) in [
        (&["pin", "https://x.dev"][..], "--channel"),
        (&["pin", "https://x.dev", "--channel", "general"], "a channel's id"),
        (&["pin", "https://x.dev", "--channel", "thr_812"], "a channel's id"),
        (&["agent", "cairn", "add"], "add <extension>"),
        (&["agent", "cairn", "grant", "x"], "invalid value 'grant'"),
        (&["machine", "rename", "old"], "<NEW>"),
        (&["secrets", "share", "DEER_API_KEY"], "--channel"),
        (&["secrets", "share", "--channel", "812"], "<NAME>"),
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
    let none = || (200, json!({"extensions": [{"id": "rota", "adds": ["ADDS_COMMANDS"]}]}));
    let core = Core::start(vec![me(), none()]);
    let (dir, node) = scratch(&core);
    let out = pointman(&dir, &["token", "create", "ci"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(text(&out.stderr).contains("no command `token`"), "{}", text(&out.stderr));
    // pair makes no token here: it's a board's `up` made, with sudo, and takes no name (MB-1012)
    let out = pointman(&dir, &["pair", "iPad"]);
    assert!(!out.status.success() && text(&out.stderr).contains("unexpected argument"), "{}", text(&out.stderr));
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
        json!({"extensions": [{"id": "rota", "adds": ["ADDS_COMMANDS", "ADDS_EVENTS"]},
                              {"id": "github", "adds": ["ADDS_COMMANDS"]},
                              {"id": "spacesheep", "adds": ["ADDS_MCP"]}]}),
    )
}

/// Core's table, with rota's verbs and /github's, core's and the extension's.
fn table() -> (u16, Value) {
    (
        200,
        json!({"commands": [
            {"name": "spawn", "usage": "/spawn …", "summary": "Start a new agent"},
            {"name": "github", "extension": {"id": "github"}, "usage": "/github …",
             "verbs": [{"name": "watch"}, {"name": "unwatch"}, {"name": "watching"}, {"name": "add", "summary": "Add a repo"}]},
            {"name": "rota", "extension": {"id": "rota"}, "usage": "/rota <usage|add> …",
             "verbs": [{"name": "usage", "summary": "Usage by account"}, {"name": "add", "summary": "Add an account", "form": "account"}]},
        ]}),
    )
}

#[test]
fn an_extensions_verbs_from_cores_table() {
    let core = Core::start(vec![
        // pointman rota usage week --machine mac-m4 --channel 812
        me(),
        extensions(),
        table(),
        (200, json!({"post": {"id": "pst_901"}})),
        // pointman rota: its verbs
        me(),
        extensions(),
        table(),
        // pointman rota swap --channel 812: not one of them
        me(),
        extensions(),
        table(),
        // pointman github add owner/repo --channel 3: the extension's verb beside core's
        me(),
        extensions(),
        table(),
        reply("Added owner/repo"),
        // pointman nope go --channel 1, and pointman rota usage with no channel: nothing asked of you
        me(),
        extensions(),
        me(),
        extensions(),
    ]);
    let (dir, node) = scratch(&core);
    let out = pointman(&dir, &["rota", "usage", "week", "--machine", "mac-m4", "--channel", "812"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(text(&out.stdout), "Posted (pst_901)\n");
    let out = pointman(&dir, &["rota"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(
        text(&out.stdout),
        "pointman rota <verb> [words…] [--machine M] --channel N, as /rota <verb> …:\n  usage        Usage by account\n  \
         add          Add an account\n"
    );
    let out = pointman(&dir, &["rota", "swap", "--channel", "812"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(text(&out.stderr).contains("pointman rota takes one of: usage, add"), "{}", text(&out.stderr));
    let out = pointman(&dir, &["github", "add", "owner/repo", "--channel", "ch_3"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(text(&out.stdout), "Added owner/repo\n");
    let out = pointman(&dir, &["nope", "go", "--channel", "1"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(
        text(&out.stderr).contains("no command `nope`: pointman --help lists them, and the workspace has no extension"),
        "{}",
        text(&out.stderr)
    );
    let out = pointman(&dir, &["rota", "usage"]);
    assert!(text(&out.stderr).contains("pointman rota usage runs in a channel: --channel N"), "{}", text(&out.stderr));
    // a name no slash command can have isn't looked for
    let out = pointman(&dir, &["no-such", "list"]);
    assert!(text(&out.stderr).contains("no command `no-such`"), "{}", text(&out.stderr));

    let got = core.got();
    assert_eq!(
        core.calls()[..4],
        [
            "GET /v1/me",
            "GET /v1/workspaces/ws_1/extensions",
            "GET /v1/workspaces/ws_1/commands",
            "POST /v1/workspaces/ws_1/commands/rota:run"
        ]
    );
    assert_eq!(got[1].auth, format!("Bearer {TOKEN}"), "whether it's an extension: the node's own token");
    assert_eq!(got[2].auth, format!("Bearer {TOKEN}"), "its verbs too: listing them asks no one (TYPES-24)");
    assert_eq!(got[3].auth, format!("Bearer {PERSON}"), "running one, as you");
    let run = |command: &str, args: &str, channel: &str| json!({"workspace": {"id": "ws_1"}, "command": command, "args": args, "channel": {"id": channel}});
    assert_eq!(got[3].body, run("rota", "usage week mac-m4", "ch_812"));
    assert_eq!(got[13].body, run("github", "add owner/repo", "ch_3"));
    assert_eq!(got.len(), 18, "{:?}", core.calls());
    let cards = node.cards();
    assert_eq!(cards.len(), 2, "only running a verb asks you: listing them, a verb it hasn't, or none, ask nobody");
    assert_eq!((cards[0]["summary"].clone(), cards[0]["limit"].clone()), (json!("Run /rota usage"), json!(1)));
    assert_eq!(cards[0]["routes"], json!([{"method": "POST", "path": "/v1/workspaces/ws_1/commands/rota:run"}]));
    assert_eq!(cards[1]["summary"], json!("Run /github add"));
}

/// An agent's run (MB_RUN_ID) never acts as the person (TYPES-24; shipwright, thread 4555 [22089]): an extension's
/// verbs list as ever, with this machine's token, and running one is refused before a card is made.
#[test]
fn an_agents_run_puts_no_card_on_your_device() {
    let core = Core::start(vec![me(), extensions(), table(), me(), extensions(), table()]);
    let (dir, node) = scratch(&core);
    let in_run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_pointman"))
            .args(args)
            .env("HOME", &dir)
            .env("POINTMAN_AGENT_CONFIG", dir.join("agent.toml"))
            .env_remove("MB_AGENT_CONFIG")
            .env_remove("POINTMAN_RUN_ID")
            .env("MB_RUN_ID", "run_77")
            .stdin(Stdio::null())
            .output()
            .unwrap()
    };
    let out = in_run(&["rota", "--help"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert!(text(&out.stdout).contains("usage        Usage by account"), "{}", text(&out.stdout));
    let out = in_run(&["rota", "usage", "--channel", "812"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(text(&out.stderr).contains("which an agent's run never does"), "{}", text(&out.stderr));
    for args in [&["agent", "cairn"][..], &["pin", "https://x.dev", "--channel", "812"]] {
        let out = in_run(args);
        assert!(text(&out.stderr).contains("which an agent's run never does"), "{args:?}: {}", text(&out.stderr));
    }
    assert!(node.cards().is_empty(), "no card");
    let got = core.got();
    assert!(got.iter().all(|g| g.method == "GET" && g.auth == format!("Bearer {TOKEN}")), "{:?}", core.calls());
}
