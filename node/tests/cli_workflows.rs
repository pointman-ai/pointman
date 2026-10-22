//! `pointman workflows` (FLOW-5; docs/dev/workflows.md), the real binary against a stand-in core, as
//! tests/cli_mcp_servers.rs does. What matters most (patchbay, #security 18010 [18640]): a person's save switches a
//! workflow on and runs it as them, so a save never goes out on agent.toml's `projects_token` (a person's), only on
//! a token given to it; an agent's comes back a draft, and says so.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};

const MACHINE: &str = "machine-token";
const PERSON: &str = "person-token";
const AGENT: &str = "agent-token";

#[derive(Debug, Clone)]
struct Got {
    method: String,
    path: String,
    auth: String,
    if_match: String,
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
                let (mut len, mut auth, mut if_match) = (0usize, String::new(), String::new());
                loop {
                    let mut h = String::new();
                    r.read_line(&mut h).unwrap();
                    if h.trim().is_empty() {
                        break;
                    }
                    let (k, v) = h.split_once(':').unwrap();
                    match k.to_ascii_lowercase().as_str() {
                        "content-length" => len = v.trim().parse().unwrap(),
                        "authorization" => auth = v.trim().trim_start_matches("Bearer ").to_string(),
                        "if-match" => if_match = v.trim().to_string(),
                        _ => {}
                    }
                }
                let mut buf = vec![0; len];
                r.read_exact(&mut buf).unwrap();
                let body = serde_json::from_slice(&buf).unwrap_or(Value::Null);
                seen.lock().unwrap().push(Got { method, path, auth, if_match, body });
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

/// A HOME of its own, with an agent.toml pointing at `core` whose `projects_token` is a person's, as on James's Mac.
fn home(core: &Core) -> PathBuf {
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = PathBuf::from("/tmp").join(format!("pmwf-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("agent.toml"),
        format!("server = \"{}\"\ntoken = \"{MACHINE}\"\nprojects_token = \"{PERSON}\"\nname = \"studio\"\n", core.url),
    )
    .unwrap();
    dir
}

fn pointman(home: &Path, args: &[&str], env: &[(&str, &str)]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_pointman"))
        .args(args)
        .env("HOME", home)
        .env("TMPDIR", home)
        .env("POINTMAN_AGENT_CONFIG", home.join("agent.toml"))
        .env_remove("MB_AGENT_CONFIG")
        .env_remove("POINTMAN_TOKEN")
        .env_remove("MB_TOKEN")
        .env_remove("POINTMAN_SERVER")
        .env_remove("MB_SERVER")
        .envs(env.iter().copied())
        .stdin(Stdio::null())
        .output()
        .unwrap()
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

fn me(handle: &str) -> (u16, Value) {
    (200, json!({"handle": handle, "workspaces": [{"id": "ws_1"}]}))
}

const CANARY: &str = "name = \"Canary fired\"\non = true\n\n[trigger]\nkind = \"canary\"\n\n[[step]]\nid = \"say\"\n\
                      post = { channel = \"#security\", text = \"Decoy {{ event.memo }}\" }\n";

/// canary, on and running revision 4, with an agent's draft (revision 5) beside it.
fn canary_file() -> Value {
    json!({"name": "canary", "revision": 5, "text": CANARY, "on": true, "live_revision": 4, "saved_by": "pm-cli",
           "has_secret": true})
}

#[test]
fn reads_go_as_this_machine_and_say_what_runs() {
    let core = Core::start(vec![
        me("studio"),
        (
            200,
            json!([{"name": "canary", "title": "Canary fired", "on": true, "trigger": "canary", "revision": 5,
                      "live_revision": 4, "updated_at": "2026-10-22T09:00:00.000Z", "last_run": "done",
                      "last_run_at": "2026-10-22T13:05:00.000Z"},
                     {"name": "ci-failed", "title": "CI", "on": false, "trigger": "webhook", "revision": 1,
                      "live_revision": null, "updated_at": "2026-10-22T09:00:00.000Z", "last_run": null,
                      "last_run_at": null}]),
        ),
        me("studio"),
        (200, canary_file()),
    ]);
    let home = home(&core);
    let out = pointman(&home, &["workflows", "list"], &[]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(
        text(&out.stdout),
        "canary               canary    on, running revision 4; revision 5 is a draft  last run done 22 Oct 13:05 UTC\n\
         ci-failed            webhook   off, revision 1  no runs yet\n"
    );
    let out = pointman(&home, &["workflows", "show", "canary"], &[]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(
        text(&out.stdout),
        format!(
            "# pointman: workflow canary revision 5 · saved by @pm-cli · on, running revision 4; revision 5 is a \
             draft (pointman workflows edit sends this line back; keep it)\n{CANARY}"
        )
    );
    let got = core.got();
    assert_eq!(got[1].path, "/v1/workspaces/ws_1/workflows");
    assert_eq!(got[3].path, "/v1/workspaces/ws_1/workflows/canary/toml");
    assert!(got.iter().all(|g| g.auth == MACHINE), "reads go as this machine: {got:?}");
}

#[test]
fn a_save_never_goes_out_on_agent_tomls_persons_token() {
    let core = Core::start(vec![]);
    let home = home(&core);
    std::fs::write(home.join("canary.toml"), CANARY).unwrap();
    let out = pointman(&home, &["workflows", "edit", "canary", home.join("canary.toml").to_str().unwrap()], &[]);
    assert!(!out.status.success());
    let err = text(&out.stderr);
    assert!(
        err.contains(
            "a person's save switches a workflow on and runs it as them, so it takes --token or \
                          $POINTMAN_TOKEN, never agent.toml's projects_token"
        ),
        "{err}"
    );
    let out = pointman(&home, &["workflows", "test", "canary"], &[]);
    assert!(!out.status.success());
    assert!(text(&out.stderr).contains("pointman workflows test needs --token or $POINTMAN_TOKEN"));
    assert!(core.got().is_empty(), "nothing reached core: {:?}", core.got());
}

#[test]
fn an_agents_edit_is_a_draft_and_says_so() {
    let core = Core::start(vec![
        me("pm-cli"),
        (200, json!({"name": "canary", "revision": 6, "on": true, "draft": true, "live_revision": 4, "saved": true})),
        me("pm-cli"),
        (200, json!({"name": "canary", "revision": 7, "on": true, "draft": true, "live_revision": 4, "saved": true})),
    ]);
    let home = home(&core);
    let file = home.join("canary.toml");
    let shown = "# pointman: workflow canary revision 5 · on, running revision 4; revision 5 is a draft (keep it)\n";
    std::fs::write(&file, format!("{shown}{}", CANARY.replace("Decoy", "A decoy"))).unwrap();
    let out = pointman(&home, &["workflows", "edit", "canary", file.to_str().unwrap(), "--token", AGENT], &[]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(
        text(&out.stdout),
        "Saved canary revision 6 as @pm-cli, a draft: it switches nothing, and revision 4 keeps running. A person \
         switches it on in the apps, or by saving it with their own token.\n"
    );
    let put = &core.got()[1];
    assert_eq!((put.method.as_str(), put.path.as_str()), ("PUT", "/v1/workspaces/ws_1/workflows/canary/toml"));
    assert_eq!((put.auth.as_str(), put.if_match.as_str()), (AGENT, "5"));
    assert_eq!(put.body, json!({"text": CANARY.replace("Decoy", "A decoy")}), "the revision line stays here");
    // the file has its new revision line, so the next edit sends 6; $POINTMAN_TOKEN works as --token does
    let again = std::fs::read_to_string(&file).unwrap();
    assert!(again.starts_with("# pointman: workflow canary revision 6 · on, running revision 4; revision 6 is a draft"));
    let out = pointman(&home, &["workflows", "edit", "canary", file.to_str().unwrap()], &[("POINTMAN_TOKEN", AGENT)]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    let put = &core.got()[3];
    assert_eq!((put.auth.as_str(), put.if_match.as_str()), (AGENT, "6"));
}

#[test]
fn problems_and_a_change_since_stop_it_keeping_the_edit() {
    let core = Core::start(vec![
        me("james"),
        (
            422,
            json!({"error": {"code": "invalid_request", "message": "…", "problems": [
            {"at": "step[1].post.channel", "message": "a channel: #name"},
            {"message": "Expected ']' at the end of a table declaration (at line 6, column 7)"}]}}),
        ),
        me("james"),
        (409, json!({"error": {"code": "conflict", "message": "changed", "revision": 8}})),
    ]);
    let home = home(&core);
    let file = home.join("canary.toml");
    std::fs::write(&file, format!("# pointman: workflow canary revision 5 · off, revision 5 (keep it)\n{CANARY}"))
        .unwrap();
    let f = file.to_str().unwrap();
    let out = pointman(&home, &["workflows", "edit", "canary", f, "--token", PERSON], &[]);
    assert!(!out.status.success());
    assert_eq!(
        text(&out.stderr),
        format!(
            "Error: {f}: step[1].post.channel: a channel: #name\n\
             {f}: Expected ']' at the end of a table declaration (at line 7, column 7)\n\
             Nothing was saved. Your edit is in {f}: `pointman workflows edit canary {f}` sends it again.\n"
        )
    );
    let out = pointman(&home, &["workflows", "edit", "canary", f, "--token", PERSON], &[]);
    assert!(!out.status.success());
    let err = text(&out.stderr);
    assert!(err.contains("canary changed since revision 5 (it's at 8 now): nothing was saved."), "{err}");
    assert!(err.contains("--force saves yours over it."), "{err}");
    assert!(std::fs::read_to_string(&file).unwrap().contains("revision 5"), "the file is as it was");
    // a file that's another workflow's is refused here, before core
    let out = pointman(&home, &["workflows", "edit", "ci-failed", f, "--token", PERSON], &[]);
    assert!(text(&out.stderr).contains("this file is workflow canary's, not ci-failed's"));
}

#[test]
fn edit_in_your_editor_and_a_new_one_from_a_starter() {
    let core = Core::start(vec![
        me("james"),
        (200, canary_file()),
        (200, json!({"name": "canary", "revision": 6, "on": true, "draft": false, "live_revision": 6, "saved": true})),
        me("james"),
        (404, json!({"error": {"code": "not_found", "message": "no such workflow"}})),
    ]);
    let home = home(&core);
    // an editor that changes the text; then one that leaves a new workflow's starter as it was
    let edits = home.join("edits.sh");
    std::fs::write(&edits, "#!/bin/sh\nsed -i.bak 's/Decoy/A decoy/' \"$1\"\n").unwrap();
    let out = pointman(
        &home,
        &["workflows", "edit", "canary", "--token", PERSON],
        &[("VISUAL", &format!("sh {}", edits.display()))],
    );
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(text(&out.stdout), "Saved canary revision 6 as @james: it's on, and runs as @james.\n");
    let put = &core.got()[2];
    assert_eq!((put.method.as_str(), put.if_match.as_str()), ("PUT", "5"));
    assert_eq!(put.body["text"], json!(CANARY.replace("Decoy", "A decoy")));
    let out = pointman(&home, &["workflows", "edit", "ci-failed", "--token", PERSON], &[("VISUAL", "true")]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(text(&out.stdout), "No change: nothing saved.\n");
    assert_eq!(core.got().len(), 5, "nothing was sent for it");
    let left: Vec<_> = std::fs::read_dir(home.join("pointman-workflows"))
        .unwrap()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "toml"))
        .collect();
    assert!(left.is_empty(), "the editor's files are gone: {left:?}");
}

#[test]
fn a_dry_run_and_runs_step_by_step() {
    let core = Core::start(vec![
        me("pm-cli"),
        (
            200,
            json!({"event": {"memo": "aws", "src_ip": "203.0.113.9"}, "steps": [
            {"id": "say", "kind": "post", "would": "post in #security: Decoy aws"},
            {"id": "check", "kind": "wake", "would": "wake @shipwright: A decoy fired."}]}),
        ),
        me("studio"),
        (
            200,
            json!([
            {"id": 12, "state": "waiting", "step": 2, "revision": 4, "started_at": "2026-10-22T13:05:00.000Z",
             "updated_at": "2026-10-22T13:05:02.000Z", "error": null, "skipped": 0,
             "waiting": {"ask": 99, "step": "ask"}, "event": {"memo": "aws"},
             "log": [{"id": "say", "kind": "post", "at": 1_792_674_300.0, "did": "posted post 98"},
                     {"id": "ask", "kind": "ask", "at": 1_792_674_302.0, "did": "asked @james in post 99"}]},
            {"id": 11, "state": "failed", "step": 0, "revision": 3, "started_at": "2026-10-21T08:00:00.000Z",
             "updated_at": "2026-10-21T08:03:00.000Z", "error": "no channel #securty", "skipped": 2,
             "waiting": null, "event": {}, "log": [{"id": "say", "kind": "post", "at": 1_792_574_400.0,
                                                    "error": "no channel #securty"}]}]),
        ),
        me("studio"),
        (
            200,
            json!([{"id": 12, "state": "waiting", "step": 2, "revision": 4,
                      "started_at": "2026-10-22T13:05:00.000Z", "updated_at": "2026-10-22T13:05:02.000Z",
                      "error": null, "skipped": 0, "waiting": {"ask": 99, "step": "ask"}, "event": {"memo": "aws"},
                      "log": [{"id": "say", "kind": "post", "at": 1_792_674_300.0, "did": "posted post 98"}]}]),
        ),
    ]);
    let home = home(&core);
    std::fs::write(home.join("e.json"), r#"{"memo": "aws", "src_ip": "203.0.113.9"}"#).unwrap();
    std::fs::write(home.join("draft.toml"), format!("# pointman: workflow canary revision 5 · x\n{CANARY}")).unwrap();
    let out = pointman(
        &home,
        &[
            "workflows",
            "test",
            "canary",
            "--event",
            home.join("e.json").to_str().unwrap(),
            "--file",
            home.join("draft.toml").to_str().unwrap(),
            "--token",
            AGENT,
        ],
        &[],
    );
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(
        text(&out.stdout),
        "Dry run of canary, doing none of it, with the event {\"memo\":\"aws\",\"src_ip\":\"203.0.113.9\"}\n\
         1. say (post): post in #security: Decoy aws\n\
         2. check (wake): wake @shipwright: A decoy fired.\n"
    );
    let post = &core.got()[1];
    assert_eq!((post.method.as_str(), post.path.as_str()), ("POST", "/v1/workspaces/ws_1/workflows/canary/test"));
    assert_eq!(post.body, json!({"event": {"memo": "aws", "src_ip": "203.0.113.9"}, "text": CANARY}));
    let out = pointman(&home, &["workflows", "runs", "canary"], &[]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(
        text(&out.stdout),
        "#12     waiting  22 Oct 13:05 UTC  revision 4 on ask\n\
         #11     failed   21 Oct 08:00 UTC  revision 3: no channel #securty (2 firings skipped)\n"
    );
    assert_eq!(core.got()[3].path, "/v1/workspaces/ws_1/workflows/canary/runs?limit=20");
    let out = pointman(&home, &["workflows", "runs", "canary", "12"], &[]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(
        text(&out.stdout),
        "Run 12 of canary: waiting on ask, revision 4, from 22 Oct 13:05 UTC\n\
         Its event: {\"memo\":\"aws\"}\n\
         1. say (post) 13:05:00 UTC: posted post 98\n"
    );
}
