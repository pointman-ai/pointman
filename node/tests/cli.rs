//! `pointman`'s board commands, the real binary against a stand-in core: a plain HTTP server that
//! records each request and answers from a script. Core's own side of these calls is tested in the
//! Python suite (tests/test_rust_cli.py checks every path the CLI calls is served).

// Unix only for now: these drive the node through its Unix socket, signals and sh stand-ins (MB-359).
#![cfg(unix)]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};

const TOKEN: &str = "machine-token";

/// A request core got: method, path, the Authorization header, the JSON body.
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

/// A folder of its own for one test, with an agent.toml pointing at `core`.
fn scratch(name: &str, core: &Core) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("pointman-cli-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("agent.toml"),
        format!("server = \"{}\"\ntoken = \"{TOKEN}\"\nroot = \"~\"\nname = \"studio\"\n", core.url),
    )
    .unwrap();
    dir
}

fn pointman(dir: &Path, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_pointman"))
        .args(args)
        .env("POINTMAN_AGENT_CONFIG", dir.join("agent.toml"))
        .env_remove("MB_AGENT_CONFIG")
        .output()
        .unwrap()
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

#[test]
fn post_to_a_channel_and_a_dm() {
    let core = Core::start(vec![
        (
            200,
            json!([{"id": 3, "name": "general", "title": "#general"}, {"id": 4, "name": "scene", "title": "#scene"}]),
        ),
        (201, json!({"id": 41})),
        (200, json!({"id": 9, "title": "Scene"})),
        (201, json!({"id": 42})),
    ]);
    let dir = scratch("post", &core);
    let out = pointman(&dir, &["post", "#scene", "lights", "are", "up", "--reply-to", "7"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(text(&out.stdout).trim(), "posted [41] in #scene");
    let out = pointman(&dir, &["post", "@scene", "a DM"]);
    assert_eq!(text(&out.stdout).trim(), "posted [42] in Scene", "{}", text(&out.stderr));
    let got = core.got();
    let calls: Vec<String> = got.iter().map(|g| format!("{} {}", g.method, g.path)).collect();
    assert_eq!(
        calls,
        [
            "GET /v1/node/channels",
            "POST /v1/node/channels/4/messages",
            "POST /v1/node/dms",
            "POST /v1/node/channels/9/messages"
        ]
    );
    assert!(got.iter().all(|g| g.auth == format!("Bearer {TOKEN}")));
    assert_eq!(got[1].body, json!({"body": "lights are up", "thread_id": 7}));
    assert_eq!(got[2].body, json!({"handle": "scene"}));
    assert_eq!(got[3].body, json!({"body": "a DM", "thread_id": null}));
}

#[test]
fn post_about_a_task() {
    // `--task` says which project item it's about (create_post's task); core says so when there's none
    let core = Core::start(vec![
        (200, json!([{"id": 4, "name": "scene", "title": "#scene"}])),
        (201, json!({"id": 43, "item": {"id": "item_12", "ref": "PFE-12"}})),
        (200, json!([{"id": 4, "name": "scene", "title": "#scene"}])),
        (400, json!({"detail": "no task PFE-999 in this workspace: give a ref like MB-12"})),
    ]);
    let dir = scratch("post-task", &core);
    let out = pointman(&dir, &["post", "#scene", "render queued", "--reply-to", "7", "--task", "PFE-12"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(text(&out.stdout).trim(), "posted [43] in #scene");
    let out = pointman(&dir, &["post", "#scene", "hi", "--task", "PFE-999"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(text(&out.stderr).contains("no task PFE-999 in this workspace"), "{}", text(&out.stderr));
    let got = core.got();
    assert_eq!(got[1].body, json!({"body": "render queued", "thread_id": 7, "item": "PFE-12"}));
    assert_eq!(got[3].body, json!({"body": "hi", "thread_id": null, "item": "PFE-999"}));
}

#[test]
fn post_with_blocks() {
    // `--blocks FILE` sends its blocks with the post, as create_post's blocks (a list, or a pane's
    // `{"blocks": [...]}`); core checks them and says where one's wrong. A file that isn't a list sends nothing.
    let core = Core::start(vec![
        (200, json!([{"id": 4, "name": "scene", "title": "#scene"}])),
        (201, json!({"id": 44})),
        (200, json!([{"id": 4, "name": "scene", "title": "#scene"}])),
        (201, json!({"id": 45})),
        (200, json!([{"id": 4, "name": "scene", "title": "#scene"}])),
        (
            400,
            json!({"error": {"code": "invalid_request", "message": "blocks[0].label: missing: a stat block needs label (text)"}}),
        ),
    ]);
    let dir = scratch("post-blocks", &core);
    let stat = json!([{"type": "stat", "id": "t", "label": "Tests", "value": 1584, "tone": "good"}]);
    let file = |name: &str, v: String| {
        std::fs::write(dir.join(name), v).unwrap();
        dir.join(name).to_string_lossy().into_owned()
    };
    let list = file("list.json", stat.to_string());
    let pane = file("pane.json", json!({"blocks": stat}).to_string());
    let bad = file("bad.json", json!([{"type": "stat", "id": "t", "value": 1}]).to_string());
    let junk = file("junk.json", json!({"type": "stat"}).to_string());
    let out = pointman(&dir, &["post", "#scene", "All green", "--blocks", &list, "--reply-to", "7"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(text(&out.stdout).trim(), "posted [44] in #scene");
    let out = pointman(&dir, &["post", "#scene", "All green", "--blocks", &pane]);
    assert_eq!(text(&out.stdout).trim(), "posted [45] in #scene", "{}", text(&out.stderr));
    let out = pointman(&dir, &["post", "#scene", "All green", "--blocks", &bad]);
    assert_eq!(out.status.code(), Some(1));
    assert!(text(&out.stderr).contains("blocks[0].label: missing"), "{}", text(&out.stderr));
    let out = pointman(&dir, &["post", "#scene", "All green", "--blocks", &junk]);
    assert_eq!(out.status.code(), Some(1));
    assert!(text(&out.stderr).contains("a JSON list of blocks"), "{}", text(&out.stderr));
    let out = pointman(&dir, &["post", "#scene", "All green", "--blocks", "/nowhere/blocks.json"]);
    assert!(text(&out.stderr).contains("--blocks /nowhere/blocks.json"), "{}", text(&out.stderr));
    let got = core.got();
    assert_eq!(got.len(), 6, "the junk and missing files sent nothing");
    assert_eq!(got[1].body, json!({"body": "All green", "thread_id": 7, "blocks": stat}));
    assert_eq!(got[3].body, json!({"body": "All green", "thread_id": null, "blocks": stat}));
}

#[test]
fn says_what_core_refused() {
    let core = Core::start(vec![
        (200, json!([{"id": 3, "name": "general", "title": "#general"}])),
        (403, json!({"error": {"code": "forbidden", "message": "agents use MCP"}})),
        (200, json!([{"id": 3, "name": "general", "title": "#general"}])),
    ]);
    let dir = scratch("refused", &core);
    let out = pointman(&dir, &["post", "general", "hi"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(text(&out.stderr).contains("403 agents use MCP"), "{}", text(&out.stderr));
    let out = pointman(&dir, &["post", "#nowhere", "hi"]);
    assert!(text(&out.stderr).contains("no channel #nowhere"), "{}", text(&out.stderr));
}

/// A machine key in `dir`, and `payload` sealed to it as core hands a ticket's secret over.
fn sealed(dir: &Path, payload: &[u8], secret_id: i64) -> (PathBuf, String) {
    let key_file = dir.join("secret.key");
    let key = pointman_vault::MachineKey::load(&key_file).unwrap();
    (key_file, pointman_vault::seal(payload, &key.public_key(), secret_id, true).unwrap())
}

#[test]
fn vault_run_sets_variables_for_one_command() {
    let dir = std::env::temp_dir().join(format!("pointman-cli-envsrc-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let env_file = dir.join("vars.env");
    std::fs::write(&env_file, "API_KEY=\"s3cr3t value\"\nOTHER=x\n").unwrap();
    let (payload, _) = pointman_vault::read(&env_file, &["API_KEY".into()], Path::new("/nonexistent-home")).unwrap();
    let (key_file, seal) = sealed(&dir, &payload, 12);
    let core = Core::start(vec![(200, json!({"sealed": seal, "secret_id": 12}))]);
    let dir = scratch("env", &core);
    let key = key_file.to_str().unwrap();
    let out = pointman(
        &dir,
        &[
            "secrets",
            "run",
            "tk_1",
            "--key-file",
            key,
            "--",
            "sh",
            "-c",
            "test \"$API_KEY\" = 's3cr3t value' && echo ok; exit 3",
        ],
    );
    assert_eq!(text(&out.stdout).trim(), "ok", "{}", text(&out.stderr));
    assert_eq!(out.status.code(), Some(3), "the command's own exit code");
    assert!(!text(&out.stdout).contains("s3cr3t") && !text(&out.stderr).contains("s3cr3t"));
    let got = core.got();
    assert_eq!((got[0].method.as_str(), got[0].path.as_str()), ("POST", "/v1/node/agent/vault/redeem"));
    assert_eq!(got[0].body, json!({"ticket": "tk_1", "machine": "studio", "command": "sh"}));
}

#[test]
fn vault_run_puts_a_file_in_a_private_folder_and_removes_it() {
    let dir = std::env::temp_dir().join(format!("pointman-cli-filesrc-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("service.json");
    std::fs::write(&file, "{\"k\": 1}").unwrap();
    let (payload, _) = pointman_vault::read(&file, &[], Path::new("/nonexistent-home")).unwrap();
    let (key_file, seal) = sealed(&dir, &payload, 13);
    let core = Core::start(vec![(200, json!({"sealed": seal, "secret_id": 13}))]);
    let dir = scratch("file", &core);
    // GNU's stat first: its -f is "filesystem status", which succeeds; BSD's -c fails, so a Mac falls through
    let script = "cat \"$GCP\"; echo; stat -c '%a' \"$GCP\" 2>/dev/null || stat -f '%Lp' \"$GCP\"; \
                  d=$(dirname \"$GCP\"); stat -c '%a' \"$d\" 2>/dev/null || stat -f '%Lp' \"$d\"; echo \"$GCP\"";
    let out = pointman(
        &dir,
        &[
            "secrets",
            "run",
            "tk_2",
            "--file-var",
            "GCP",
            "--key-file",
            key_file.to_str().unwrap(),
            "--",
            "sh",
            "-c",
            script,
        ],
    );
    assert!(out.status.success(), "{}", text(&out.stderr));
    let stdout = text(&out.stdout);
    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(lines[..3], ["{\"k\": 1}", "600", "700"]);
    assert!(lines[3].ends_with("/service.json"));
    assert!(!Path::new(lines[3]).exists(), "removed afterwards");
}

#[test]
fn vault_run_without_a_key_spends_no_ticket() {
    let core = Core::start(vec![]);
    let dir = scratch("nokey", &core);
    let missing = dir.join("no.key");
    let out = pointman(&dir, &["secrets", "run", "tk_3", "--key-file", missing.to_str().unwrap(), "--", "true"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(text(&out.stderr).contains("no key for secrets"), "{}", text(&out.stderr));
    assert!(!missing.exists(), "no key is made");
    assert!(core.got().is_empty(), "core was never asked");
}

/// Letting a device in from a machine signs with the machine's key, root's alone (thread 8284 [8608], [8628]):
/// without sudo, `devices add` and `machine key` say so, and core is never asked.
#[test]
fn letting_in_from_a_machine_needs_sudo() {
    // SAFETY: geteuid has no preconditions
    if unsafe { libc::geteuid() } == 0 {
        return; // a suite run as root has nothing to refuse
    }
    let core = Core::start(vec![]);
    let dir = scratch("sudo", &core);
    for args in [&["devices", "add", "James's iPad"][..], &["machine", "key"][..]] {
        let out = pointman(&dir, args);
        assert!(!out.status.success());
        assert!(text(&out.stderr).contains("only root reads: run it with sudo"), "{}", text(&out.stderr));
    }
    assert!(core.got().is_empty(), "core was never asked");
}

/// James, thread 4551 [5364]: `pointman devices list` shows core's devices, each in or waiting (thread 8284 [8585]),
/// and `remove` unpins one pinned here.
#[test]
fn devices_list_and_remove() {
    use base64::Engine;
    let b64 = base64::engine::general_purpose::STANDARD;
    let key_of = |seed: u8| {
        let sk = p256::ecdsa::SigningKey::from_slice(&[seed; 32]).unwrap();
        b64.encode(sk.verifying_key().to_encoded_point(false).as_bytes())
    };
    let (mac, phone, ipad) = (key_of(7), key_of(8), key_of(9));
    let fp_of = |k: &str| pointman_fingerprint(k);
    let listed = json!({"ws": "ws_1", "devices": [
        {"fingerprint": "", "key": mac, "name": "Mac", "handle": "james", "state": "root", "approved_by": null,
         "roots_on": ["studio"]},
        {"fingerprint": "", "key": phone, "name": "iPhone", "handle": "james", "state": "joined",
         "approved_by": fp_of(&mac), "roots_on": []},
        {"fingerprint": "", "key": ipad, "name": "iPad", "handle": "james", "state": "waiting",
         "approved_by": null, "roots_on": []}]});
    let core = Core::start(vec![(200, listed)]);
    let dir = scratch("devices", &core);
    let allow = dir.join("allow.toml");
    let a = allow.to_str().unwrap();
    std::fs::write(
        &allow,
        format!(
            "workspace = \"ws_1\"\n[[devices]]\nname = \"Mac\"\nkey = \"{mac}\"\nfingerprint = \"{}\"\nhandle = \"james\"\n",
            fp_of(&mac)
        ),
    )
    .unwrap();
    let out = pointman(&dir, &["devices", "list", "--allow-file", a]);
    let said = text(&out.stdout);
    assert!(said.contains(&format!("{}  Mac (@james)  In, your network's first device", fp_of(&mac))), "{said}");
    assert!(said.contains(&format!("{}  iPhone (@james)  In, let in by Mac", fp_of(&phone))), "{said}");
    assert!(said.contains(&format!("{}  iPad (@james)  Waiting:", fp_of(&ipad))), "{said}");
    assert!(!said.contains("root") && !said.contains("studio"), "{said}");
    let got = core.got();
    assert_eq!((got[0].method.as_str(), got[0].path.as_str()), ("GET", "/v1/node/devices"));
    assert_eq!(got[0].auth, format!("Bearer {TOKEN}"), "asked with this machine's own token");
    let out = pointman(&dir, &["devices", "remove", &fp_of(&mac), "--allow-file", a]);
    assert!(text(&out.stdout).contains("is no longer pinned here (0 left)"), "{}", text(&out.stdout));
    let out = pointman(&dir, &["devices", "remove", &fp_of(&mac), "--allow-file", a]);
    assert!(!out.status.success() && text(&out.stderr).contains("no device"));
}

fn pointman_fingerprint(key: &str) -> String {
    use base64::Engine;
    use sha2::Digest;
    let digest = sha2::Sha256::digest(base64::engine::general_purpose::STANDARD.decode(key).unwrap());
    let hex: String = digest[..8].iter().map(|b| format!("{b:02X}")).collect();
    format!("{}-{}-{}-{}", &hex[..4], &hex[4..8], &hex[8..12], &hex[12..])
}

/// One name per command (James, thread 868 [5730]): an old name is refused here. Nothing is handed to the
/// Python `pointman-py` (MB-379): one on the PATH would say so.
#[test]
fn old_names_and_cores_commands_never_reach_python() {
    let dir = std::env::temp_dir().join(format!("pointman-cli-names-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let py = dir.join("pointman-py");
    std::fs::write(&py, "#!/bin/sh\necho PYTHON \"$@\"\n").unwrap();
    std::fs::set_permissions(&py, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let run = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_pointman"))
            .args(args)
            .env_clear()
            .env("HOME", &dir)
            .env("PATH", format!("{}:/usr/bin:/bin", dir.display()))
            .env("POINTMAN_AGENT_CONFIG", dir.join("agent.toml"))
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr);
        (out.status.success(), said)
    };
    for old in [
        &["node", "upgrade"][..],
        &["node", "add", "rota"],
        &["node", "remove", "rota"],
        &["node", "list"],
        &["node", "run"],
        &["node", "status"],
        &["node", "restart"],
        &["node", "allow", "--folder", "/x"],
        &["node", "open", "scene"],
        &["node", "setup"],
        &["node", "agents", "list"],
        &["node", "service", "install", "--server"],
        &["wake", "list"],
        &["vault", "run", "tk", "--", "env"],
        &["sync", "list"],
        &["integrations"],
        &["ext", "add", "./x"],
        &["serve"],
        &["token", "keep"],
        &["run", "--takeover"],
        &["post", "#general", "hi", "--thread", "5"],
        // a token, a phone's too, is only made where core is (thread 10562 [11241]), or /pair in the apps
        &["pair", "--data", "/x"],
        &["pair"],
        // `agent <handle> add|remove` took their place (thread 7431 [13773])
        &["grant", "linear", "scene"],
        &["revoke", "linear", "scene"],
    ] {
        let (ok, said) = run(old);
        assert!(!ok && !said.contains("PYTHON"), "{old:?}: {said}");
    }
    // here, or where core is (tests/cli_core.rs)
    let (ok, said) = run(&["core", "ext", "list"]);
    assert!(!ok && !said.contains("PYTHON") && said.contains("no agent config"), "{said}");
    for own in [&["core", "serve"][..], &["core", "token", "list"], &["pair"], &["launchd", "install"]] {
        let (ok, said) = run(own);
        assert!(!ok && !said.contains("PYTHON") && said.contains("runs where core is"), "{own:?}: {said}");
    }
    std::fs::remove_dir_all(&dir).ok();
}

/// `pointman projects check` (MB-379): each file through core's own parser with nothing saved
/// (UpdateProjectFile's `dryRun`, no revision), lines as cli.py's offline check printed them.
#[test]
fn projects_check_asks_core_for_a_dry_run() {
    let core = Core::start(vec![
        (200, json!({"me": {"workspaces": [{"id": "ws_1"}]}})),
        (200, json!({"file": {"key": "MB", "revision": 4}})),
        (
            422,
            json!({"error": {"code": "invalid_request", "message": "the file has problems",
                             "problems": [{"line": 2, "column": 1, "message": "unknown key 'colour'"}]}}),
        ),
        (200, json!({"file": {"revision": 2}})),
    ]);
    let dir = scratch("projects-check", &core);
    let body = "[project]\nkey = \"MB\"\nname = \"Message Board\"\n";
    let files = [
        (
            "mb.toml",
            format!("# pointman: MB revision 3 (pointman projects apply sends it back; keep this line)\n{body}"),
        ),
        ("bad.toml", "[project]\ncolour = 1\nkey = \"XY\"\n".to_string()),
        ("old.toml", format!("# pointman: MB revision 3\n{}", body.replace("\"MB\"", "\"QQ\""))),
        ("projects.toml", "[workspace]\n".to_string()),
    ];
    for (name, text) in &files {
        std::fs::write(dir.join(name), text).unwrap();
    }
    let out = Command::new(env!("CARGO_BIN_EXE_pointman"))
        .current_dir(&dir)
        .args(["projects", "check", "mb.toml", "bad.toml", "old.toml", "projects.toml"])
        .env("POINTMAN_AGENT_CONFIG", dir.join("agent.toml"))
        .env("POINTMAN_TOKEN", "person")
        .env_remove("MB_AGENT_CONFIG")
        .env_remove("MB_TOKEN")
        .output()
        .unwrap();
    assert_eq!(
        text(&out.stdout) + &text(&out.stderr),
        "mb.toml: ok\nbad.toml:2:1: unknown key 'colour'\nold.toml: this file was exported from MB, not QQ\n\
         projects.toml: ok\n"
    );
    assert_eq!(out.status.code(), Some(1));
    let got = core.got();
    let checks: Vec<(&str, &str, &Value)> =
        got.iter().filter(|g| g.method == "PATCH").map(|g| (g.path.as_str(), g.auth.as_str(), &g.body)).collect();
    let ws = json!({"id": "ws_1"});
    assert_eq!(
        checks,
        [
            (
                "/v1/workspaces/ws_1/projects/MB/file",
                "Bearer person",
                &json!({"workspace": ws, "project": {"name": "MB"}, "text": body, "dryRun": true})
            ),
            (
                "/v1/workspaces/ws_1/projects/XY/file",
                "Bearer person",
                &json!({"workspace": ws, "project": {"name": "XY"}, "text": files[1].1, "dryRun": true})
            ),
            (
                "/v1/workspaces/ws_1/workspaceFile",
                "Bearer person",
                &json!({"workspace": ws, "text": "[workspace]\n", "dryRun": true})
            ),
        ]
    );
    std::fs::remove_dir_all(dir).ok();
}

/// `pointman projects export`, then `apply` (MB-14): the file comes with its revision line and goes back with that
/// revision, so what changed on the board since is merged, or each conflict is listed; with --force no revision
/// goes, the file wins, and it's written back with its new refs and revision.
#[test]
fn projects_export_and_apply_send_the_revision_back() {
    let me = (200, json!({"me": {"workspaces": [{"id": "ws_1"}]}}));
    let body = "[project]\nkey = \"MB\"\nname = \"Message Board\"\n";
    let applied = format!("{body}\n[[task]]\nref = \"MB-9\"\ntitle = \"Spec\"\n");
    let core = Core::start(vec![
        me.clone(),
        (200, json!({"file": {"key": "MB", "text": body, "revision": 7}, "linked": {}})),
        me.clone(),
        (
            409,
            json!({"error": {"code": "conflict", "message": "changed since revision 7", "revision": 8,
                             "conflicts": [{"ref": "MB-3", "field": "state", "file": "Todo", "current": "Done",
                                            "base": "In progress"}]}}),
        ),
        me.clone(),
        (
            200,
            json!({"file": {"key": "MB", "text": applied, "revision": 9},
                   "changes": [{"op": "OP_CREATE", "ref": "MB-9", "slug": "spec"}, {"op": "OP_UPDATE", "ref": "MB"}],
                   "created": {"spec": "MB-9"}, "saved": true}),
        ),
    ]);
    let dir = scratch("projects-apply", &core);
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_pointman"))
            .current_dir(&dir)
            .args(args)
            .env("POINTMAN_AGENT_CONFIG", dir.join("agent.toml"))
            .env("POINTMAN_TOKEN", "person")
            .env_remove("MB_AGENT_CONFIG")
            .env_remove("MB_TOKEN")
            .output()
            .unwrap()
    };
    let read = || std::fs::read_to_string(dir.join("mb.toml")).unwrap();

    let out = run(&["projects", "export", "mb", "-o", "mb.toml"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    let exported = format!("# pointman: MB revision 7 (pointman projects apply sends it back; keep this line)\n{body}");
    assert_eq!(read(), exported);

    let out = run(&["projects", "apply", "mb.toml"]);
    assert_eq!(out.status.code(), Some(1));
    let err = text(&out.stderr);
    let said = "MB-3 state: the file has 'Todo', the board now has 'Done' (was 'In progress')\nChanged on the board \
                since revision 7: export it again (pointman projects export MB)";
    assert!(err.contains(said), "{err}");
    assert_eq!(read(), exported, "a refused apply leaves the file");

    let out = run(&["projects", "apply", "mb.toml", "--force"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(text(&out.stdout), "MB: 1 create, 1 update; new: MB-9 (spec) (revision 9)\n");
    assert_eq!(
        read(),
        format!("# pointman: MB revision 9 (pointman projects apply sends it back; keep this line)\n{applied}")
    );

    let got = core.got();
    let calls: Vec<(&str, &str, &Value)> =
        got.iter().filter(|g| g.path != "/v1/me").map(|g| (g.method.as_str(), g.path.as_str(), &g.body)).collect();
    let ws = json!({"id": "ws_1"});
    assert_eq!(
        calls,
        [
            ("GET", "/v1/workspaces/ws_1/projects/MB/file", &Value::Null),
            (
                "PATCH",
                "/v1/workspaces/ws_1/projects/MB/file",
                &json!({"workspace": ws, "project": {"name": "MB"}, "text": body, "revision": 7})
            ),
            (
                "PATCH",
                "/v1/workspaces/ws_1/projects/MB/file",
                &json!({"workspace": ws, "project": {"name": "MB"}, "text": body})
            ),
        ]
    );
    std::fs::remove_dir_all(dir).ok();
}
