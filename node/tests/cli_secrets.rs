//! P4 (MB-333): `pointman secrets add`, the real binary against a stand-in core, as tests/cli.rs does for the other
//! board commands. The lines it prints are the Python `cmd_secrets`'s (tests/test_secrets_cli.py pins those); `add`
//! seals on this machine, so what core gets opens with the machine's key and never holds the value.
//! node/scripts/e2e_secrets_cli.py does the same against a real local core, beside the Python command.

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
const VALUE: &str = "glc_not_for_core-0123";

#[derive(Debug, Clone)]
struct Got {
    method: String,
    path: String,
    auth: String,
    body: Value,
    raw: String,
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
                let raw = String::from_utf8_lossy(&buf).into_owned();
                let body = serde_json::from_slice(&buf).unwrap_or(Value::Null);
                seen.lock().unwrap().push(Got { method, path, auth, body, raw });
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

/// A HOME of its own for one test, with an agent.toml pointing at `core`, and its node (a stand-in) approving
/// each card, whose calls go to `core` as the person.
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

/// The binary with `stdin` piped in (none: an empty pipe, never this terminal).
fn pointman(dir: &Path, args: &[&str], stdin: &str) -> std::process::Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_pointman"))
        // a person's terminal: an agent's run (MB_RUN_ID) never acts as them
        .env_remove("MB_RUN_ID")
        .env_remove("POINTMAN_RUN_ID")
        .args(args)
        .env("HOME", dir)
        .env("POINTMAN_AGENT_CONFIG", dir.join("agent.toml"))
        .env_remove("MB_AGENT_CONFIG")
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

/// CreateSecretVersion's answer: the version `id` of `name`, to seal to each of `to` (a machine and its key).
fn made(id: &str, name: &str, version: i64, to: &[(&str, String)]) -> (u16, Value) {
    // its references with both halves, as core's answers give them (TYPES-20)
    let seal_to: Vec<Value> =
        to.iter().map(|(m, k)| json!({"machine": {"id": format!("machine_{}", m.len()), "name": m}, "key": k})).collect();
    (
        201,
        json!({"secretVersion": {"id": id, "secret": {"id": "secret_1", "name": name}, "version": version, "status": "STATUS_READING"},
               "sealTo": seal_to}),
    )
}

/// SealSecretVersion's answer.
fn sealed(name: &str, version: i64) -> (u16, Value) {
    (200, json!({"secret": {"name": name, "kind": "KIND_ENV", "version": version}}))
}

/// Two machines' keys, as core lists them in `sealTo`.
fn machine_keys(dir: &Path) -> Vec<(String, pointman_vault::MachineKey)> {
    ["studio", "laptop"]
        .iter()
        .map(|m| (m.to_string(), pointman_vault::MachineKey::load(&dir.join(format!("{m}.key"))).unwrap()))
        .collect()
}

#[test]
fn add_seals_here_to_each_machine_and_core_never_has_the_value() {
    let keys_dir = std::env::temp_dir().join(format!("pointman-p4-keys-{}", std::process::id()));
    std::fs::create_dir_all(&keys_dir).unwrap();
    let keys = machine_keys(&keys_dir);
    let to: Vec<(&str, String)> = keys.iter().map(|(m, k)| (m.as_str(), k.public_key())).collect();
    let core = Core::start(vec![
        me(),
        made("sec_412", "GRAFANA_API_KEY", 3, &to),
        sealed("GRAFANA_API_KEY", 3),
        (200, json!({"reply": "GRAFANA_API_KEY is in the vault"})),
    ]);
    let (dir, node) = scratch(&core);
    let out = pointman(
        &dir,
        &[
            "secrets",
            "add",
            "GRAFANA_API_KEY",
            VALUE,
            "--access",
            "@scene",
            "--access",
            "editor",
            "--note",
            "dashboards",
        ],
        "",
    );
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(
        text(&out.stdout).trim(),
        "Stored GRAFANA_API_KEY (version 3), sealed to studio, laptop. Core never had the value."
    );
    assert_eq!(
        core.calls(),
        [
            "GET /v1/me",
            "POST /v1/workspaces/ws_1/secrets/GRAFANA_API_KEY/versions",
            "POST /v1/workspaces/ws_1/secrets/GRAFANA_API_KEY/versions/sec_412:seal",
            "POST /v1/workspaces/ws_1/commands/secrets:run"
        ]
    );
    let got = core.got();
    assert_eq!(got[0].auth, format!("Bearer {TOKEN}"), "the workspace, as the node");
    assert!(got[1..].iter().all(|g| g.auth == format!("Bearer {PERSON}")), "as the person, not the machine");
    // the card: the command as typed, but never the value
    let cards = node.cards();
    assert_eq!(cards.len(), 1);
    assert_eq!(
        cards[0]["command"],
        "pointman secrets add GRAFANA_API_KEY … --access @scene --access editor --note dashboards"
    );
    assert_eq!(cards[0]["summary"], "Run /secrets add GRAFANA_API_KEY: a new version of it, its value sealed here");
    assert_eq!(
        cards[0]["routes"],
        json!([{"method": "POST", "path": "/v1/workspaces/ws_1/secrets/{secret}/versions"},
               {"method": "POST", "path": "/v1/workspaces/ws_1/secrets/{secret}/versions/{secret_version}:seal"},
               {"method": "POST", "path": "/v1/workspaces/ws_1/commands/secrets:run"}])
    );
    assert_eq!((cards[0]["limit"].clone(), cards[0]["calls"].as_array().unwrap().len()), (json!(3), 3));
    // then said as /secrets add says it, by its pointer (thread 7431 [13774])
    assert_eq!(
        got[3].body,
        json!({"workspace": {"id": "ws_1"}, "command": "secrets",
               "args": "add GRAFANA_API_KEY pointman://secret/GRAFANA_API_KEY"})
    );
    assert!(!cards[0].to_string().contains(VALUE), "the value went on the card");
    let ws = json!({"id": "ws_1"});
    assert_eq!(
        got[1].body,
        json!({"workspace": ws, "secret": {"name": "GRAFANA_API_KEY"}, "access": [{"name": "scene"}, {"name": "editor"}],
               "note": "dashboards"})
    );
    assert_eq!(
        (&got[2].body["workspace"], &got[2].body["secret"], &got[2].body["secretVersion"]),
        (&ws, &json!({"name": "GRAFANA_API_KEY"}), &json!({"id": "sec_412"}))
    );
    let seals = got[2].body["seals"].as_array().unwrap();
    assert_eq!(seals.len(), 2);
    for ((machine, key), seal) in keys.iter().zip(seals) {
        assert_eq!(seal["machine"], json!({"name": machine}));
        let opened = pointman_vault::unseal(seal["sealed"].as_str().unwrap(), key, 412).unwrap();
        assert_eq!(pointman_vault::environment(&opened).unwrap(), [("GRAFANA_API_KEY".to_string(), VALUE.to_string())]);
    }
    for g in &got {
        assert!(!g.raw.contains(VALUE) && !g.path.contains(VALUE), "the value went to core: {} {}", g.method, g.path);
    }
    assert!(!text(&out.stdout).contains(VALUE) && !text(&out.stderr).contains(VALUE));
    std::fs::remove_dir_all(keys_dir).unwrap();
}

#[test]
fn a_value_piped_in_less_one_newline_and_none_stores_nothing() {
    let keys_dir = std::env::temp_dir().join(format!("pointman-p4-pipe-{}", std::process::id()));
    std::fs::create_dir_all(&keys_dir).unwrap();
    let key = pointman_vault::MachineKey::load(&keys_dir.join("studio.key")).unwrap();
    let core = Core::start(vec![
        me(),
        made("sec_9", "PIPED", 1, &[("studio", key.public_key())]),
        sealed("PIPED", 1),
        (200, json!({"reply": ""})),
    ]);
    let (dir, _node) = scratch(&core);
    let out = pointman(&dir, &["secrets", "add", "PIPED"], "from-a-pipe\n\n");
    assert!(out.status.success(), "{}", text(&out.stderr));
    let seal = core.got()[2].body["seals"][0]["sealed"].as_str().unwrap().to_string();
    let opened = pointman_vault::unseal(&seal, &key, 9).unwrap();
    assert_eq!(pointman_vault::environment(&opened).unwrap(), [("PIPED".to_string(), "from-a-pipe\n".to_string())]);
    assert_eq!(
        core.got()[1].body,
        json!({"workspace": {"id": "ws_1"}, "secret": {"name": "PIPED"}, "access": []}),
        "no note: none sent"
    );

    let core = Core::start(vec![]);
    let (dir, node) = scratch(&core);
    let out = pointman(&dir, &["secrets", "add", "EMPTY"], "");
    assert_eq!(out.status.code(), Some(1));
    assert!(text(&out.stderr).contains("pointman secrets add: no value, so nothing stored"), "{}", text(&out.stderr));
    let out = pointman(&dir, &["secrets", "add", "EMPTY", ""], "ignored");
    assert!(text(&out.stderr).contains("no value, so nothing stored"), "{}", text(&out.stderr));
    assert!(core.got().is_empty() && node.cards().is_empty(), "core was never asked, nor the person");
    std::fs::remove_dir_all(keys_dir).unwrap();
}

/// `--channel`: once sealed, `/secrets add NAME pointman://secret/NAME` is said in the channel, the apps' hidden secret
/// (thread 7431 [13774]); what core turns down then is said, the secret stored all the same.
#[test]
fn add_says_it_in_a_channel_by_its_pointer() {
    let keys_dir = std::env::temp_dir().join(format!("pointman-p4-channel-{}", std::process::id()));
    std::fs::create_dir_all(&keys_dir).unwrap();
    let key = pointman_vault::MachineKey::load(&keys_dir.join("studio.key")).unwrap();
    let new_k = || made("sec_5", "K", 1, &[("studio", key.public_key())]);
    let core = Core::start(vec![
        me(),
        new_k(),
        sealed("K", 1),
        (200, json!({"reply": "🔑 **K** is in the vault", "post": {"id": "post_77"}})),
        me(),
        new_k(),
        sealed("K", 1),
        (400, json!({"error": {"code": "invalid_request", "message": "no channel 9"}})),
    ]);
    let (dir, _node) = scratch(&core);
    let out = pointman(&dir, &["secrets", "add", "K", VALUE, "--channel", "ch_812"], "");
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(
        text(&out.stdout),
        "Stored K (version 1), sealed to studio. Core never had the value.\n🔑 K is in the vault\n"
    );
    assert_eq!(
        core.got()[3].body,
        json!({"workspace": {"id": "ws_1"}, "command": "secrets", "args": "add K pointman://secret/K",
               "channel": {"id": "ch_812"}})
    );
    let out = pointman(&dir, &["secrets", "add", "K", VALUE, "--channel", "9"], "");
    assert_eq!(out.status.code(), Some(1));
    assert!(
        text(&out.stderr)
            .contains("it's stored, but `/secrets add K pointman://secret/K` wasn't taken: server: no channel 9"),
        "{}",
        text(&out.stderr)
    );
    // a channel that isn't its id is said before anything's asked or stored
    let out = pointman(&dir, &["secrets", "add", "K", VALUE, "--channel", "general"], "");
    assert!(text(&out.stderr).contains("--channel: a channel's id"), "{}", text(&out.stderr));
    assert_eq!(core.got().len(), 8);
    for g in core.got() {
        assert!(!g.raw.contains(VALUE), "the value went to core: {} {}", g.method, g.path);
    }
    std::fs::remove_dir_all(keys_dir).unwrap();
}

/// Nothing acts as you that your device didn't approve: denied there, it says so, and core is asked nothing as you.
#[test]
fn denied_on_your_device_nothing_is_done() {
    let core = Core::start(vec![me()]);
    let dir = approver::short_home();
    std::fs::write(
        dir.join("agent.toml"),
        format!("server = \"{}\"\ntoken = \"{TOKEN}\"\nname = \"studio\"\n", core.url),
    )
    .unwrap();
    let _node = Approver::denying(&dir);
    let out = pointman(&dir, &["secrets", "add", "K", VALUE], "");
    assert_eq!(out.status.code(), Some(1));
    assert!(text(&out.stderr).contains("this acts as you, and it was denied on your device"), "{}", text(&out.stderr));
    assert_eq!(core.calls(), ["GET /v1/me"]);
    assert_eq!(core.got()[0].auth, format!("Bearer {TOKEN}"));
}

/// With no node here, nothing can be approved: it says so, and no token is asked for or read.
#[test]
fn no_node_running_nothing_acts_as_you() {
    let core = Core::start(vec![me()]);
    let dir = approver::short_home();
    std::fs::write(
        dir.join("agent.toml"),
        format!("server = \"{}\"\ntoken = \"{TOKEN}\"\nname = \"studio\"\n", core.url),
    )
    .unwrap();
    let out = pointman(&dir, &["secrets", "add", "K", VALUE], "");
    assert_eq!(out.status.code(), Some(1));
    let err = text(&out.stderr);
    assert!(
        err.contains("this acts as you: this machine's node asks your device first, and it isn't running"),
        "{err}"
    );
}

#[test]
fn nothing_passes_through_to_python_any_more() {
    let core = Core::start(vec![]);
    let (dir, _node) = scratch(&core);
    let out = Command::new(env!("CARGO_BIN_EXE_pointman"))
        // a person's terminal: an agent's run (MB_RUN_ID) never acts as them
        .env_remove("MB_RUN_ID")
        .env_remove("POINTMAN_RUN_ID")
        .args(["secrets", "rotate", "X"])
        .env("POINTMAN_AGENT_CONFIG", dir.join("agent.toml"))
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2), "clap's own error: {}", text(&out.stderr));
    assert!(text(&out.stderr).contains("unrecognized subcommand"), "{}", text(&out.stderr));
    let help = Command::new(env!("CARGO_BIN_EXE_pointman")).args(["secrets", "--help"]).output().unwrap();
    let help = text(&help.stdout);
    for verb in ["add", "share", "run"] {
        assert!(help.lines().any(|l| l.trim_start().starts_with(verb)), "{verb} in:\n{help}");
    }
}
