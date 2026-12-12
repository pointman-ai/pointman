//! MB-1011: `pointman core run`, the real binary with stand-ins for the two cores (sh scripts that say what they were
//! given): the Rust core on the board's folder first, Python's beside it with the node's uv, both on 127.0.0.1 only;
//! when either stops, both do and it exits 1; asked to stop, both stop and it exits 0. `--once` starts the Rust core
//! with `--node-token`, and stops it.

// Unix only: signals and sh stand-ins (MB-359).
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

const RUST: &str = r#"#!/bin/sh
echo "$@" > "$HOME/rust.args"
env > "$HOME/rust.env"
data=$2
mkdir -p "$data"
echo "host='$data' user=postgres dbname=mb" > "$data/database-url"
trap 'echo stopped >> "$HOME/rust.end"; exit 0' TERM
echo "listening http://127.0.0.1:18788"
while :; do sleep 0.05; done
"#;

const UV: &str = r#"#!/bin/sh
echo "$@" > "$HOME/python.args"
env > "$HOME/python.env"
trap 'echo stopped >> "$HOME/python.end"; exit 0' TERM
while [ ! -e "$HOME/python.die" ]; do sleep 0.05; done
exit 3
"#;

fn scratch(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("pointman-uptest-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(d.join("bundle/themes")).unwrap();
    std::fs::create_dir_all(d.join(".config/pointman")).unwrap();
    let d = d.canonicalize().unwrap();
    for (path, body) in [(d.join("bundle/pointman-core-rs"), RUST), (d.join("uv"), UV)] {
        std::fs::write(&path, body).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let toml = format!(
        "server = \"http://127.0.0.1:18787\"\npython_port = 18787\nrust_port = 18788\ndata = \"{0}/board\"\n\
         bundle = \"{0}/bundle\"\npython = \"{0}/checkout\"\nowner = \"ada\"\nmachine = \"box1\"\n",
        d.display()
    );
    std::fs::write(d.join(".config/pointman/core.toml"), toml).unwrap();
    d
}

fn pointman(home: &Path, args: &[&str]) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_pointman"));
    c.args(args)
        .env_clear()
        .env("HOME", home)
        .env("PATH", "/bin:/usr/bin")
        .env("POINTMAN_UV", home.join("uv"))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    c
}

fn read(home: &Path, name: &str) -> String {
    std::fs::read_to_string(home.join(name)).unwrap_or_default()
}

fn wait_for(what: &str, ok: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(10);
    while !ok() {
        assert!(Instant::now() < end, "{what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn exited(child: Child) -> Output {
    let end = Instant::now() + Duration::from_secs(15);
    let mut child = child;
    while child.try_wait().unwrap().is_none() {
        assert!(Instant::now() < end, "core run didn't stop");
        std::thread::sleep(Duration::from_millis(50));
    }
    child.wait_with_output().unwrap()
}

#[test]
fn once_starts_the_rust_core_with_the_node_token_and_its_key_for_secrets_and_stops_it() {
    let home = scratch("once");
    let out = pointman(&home, &["core", "run", "--once"]).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    // the node's key for secrets, made where the node opens it, goes with its token to be approved
    let state = if cfg!(target_os = "macos") { "Library/Application Support" } else { ".local/state" };
    let key_file = home.join(state).join("message-board/agent/secret.key");
    assert_eq!(std::fs::metadata(&key_file).unwrap().permissions().mode() & 0o777, 0o600);
    let key = pointman_vault::MachineKey::load(&key_file).unwrap().public_key();
    let args = read(&home, "rust.args");
    let want = format!(
        "--data {0}/board --listen 127.0.0.1:18788 --themes {0}/bundle/themes --node-token box1 --vault-key {key}",
        home.display()
    );
    assert_eq!(args.trim(), want);
    assert_eq!(read(&home, "rust.end"), "stopped\n");
    assert!(!home.join("python.args").exists());
}

#[test]
fn both_cores_run_on_loopback_and_stop_together() {
    let home = scratch("run");
    let run = pointman(&home, &["core", "run"]).spawn().unwrap();
    wait_for("Python's core started", || home.join("python.env").exists());
    let rust = read(&home, "rust.args");
    assert!(rust.contains("--listen 127.0.0.1:18788") && !rust.contains("--node-token"), "{rust}");
    let renv = read(&home, "rust.env");
    assert!(renv.contains("MB_OWNER=ada\n") && renv.contains("MB_PYTHON_URL=http://127.0.0.1:18787\n"), "{renv}");
    let python = read(&home, "python.args");
    let want = format!(
        "run --project {0}/checkout python -m messageboard.cli core serve --host 127.0.0.1 --port 18787 --data {0}/board",
        home.display()
    );
    assert_eq!(python.trim(), want);
    let penv = read(&home, "python.env");
    for line in [
        format!("MB_DATABASE_URL=host='{}/board' user=postgres dbname=mb", home.display()),
        format!("MB_DATA={}/board", home.display()),
        "MB_STREAM=1".into(),
        "MB_CORE_WAKES=1".into(),
    ] {
        assert!(penv.lines().any(|l| l == line), "{line} not in {penv}");
    }

    // asked to stop (launchd's bootout, systemd's stop): both stop, and it exits 0
    // SAFETY: kill(2) on our own child
    unsafe { libc::kill(run.id() as i32, libc::SIGTERM) };
    let out = exited(run);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert_eq!((read(&home, "python.end"), read(&home, "rust.end")), ("stopped\n".into(), "stopped\n".into()));
}

#[test]
fn when_python_s_core_stops_the_rust_core_does_too_and_it_exits_1() {
    let home = scratch("dies");
    let run = pointman(&home, &["core", "run"]).spawn().unwrap();
    wait_for("Python's core started", || home.join("python.env").exists());
    std::fs::write(home.join("python.die"), "").unwrap();
    let out = exited(run);
    assert_eq!(out.status.code(), Some(1));
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(said.contains("Python's core stopped") && said.contains("so the board stopped"), "{said}");
    assert_eq!(read(&home, "rust.end"), "stopped\n");
}

#[test]
fn without_core_toml_it_says_to_run_up() {
    let home = scratch("none");
    std::fs::remove_file(home.join(".config/pointman/core.toml")).unwrap();
    let out = pointman(&home, &["core", "run"]).output().unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("run `pointman up` first"));
}
