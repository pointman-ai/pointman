//! `pointman channel`, the real binary, as Claude Code runs it: a child of a "Claude Code" process (a
//! shell whose command line loads it as a channel, with an entry in a session registry under a HOME of
//! the test's own), against a stand-in core. Nothing real is touched: ~/.claude is the test's folder.

// Unix only for now: these drive the node through its Unix socket, signals and sh stand-ins (MB-359).
#![cfg(unix)]

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

const NAME: &str = "pointman-agent-channel";

/// A stand-in core: each request's first line is kept; the channel's long poll is answered with nothing
/// new after a short wait, a detach with ok.
fn fake_core() -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let lines = seen.clone();
    std::thread::spawn(move || {
        for conn in listener.incoming() {
            let Ok(mut conn) = conn else { continue };
            let lines = lines.clone();
            std::thread::spawn(move || {
                let mut req = Vec::new();
                let mut b = [0u8; 4096];
                while !req.windows(4).any(|w| w == b"\r\n\r\n") {
                    match conn.read(&mut b) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => req.extend_from_slice(&b[..n]),
                    }
                }
                let line = String::from_utf8_lossy(&req).lines().next().unwrap_or("").to_string();
                lines.lock().unwrap().push(line.clone());
                let body = if line.starts_with("GET /v1/node/channel/next") {
                    std::thread::sleep(Duration::from_millis(100));
                    json!({"handle": "scene", "cursor": 5, "items": []})
                } else {
                    json!({"ok": true})
                };
                let body = body.to_string();
                let _ = conn.write_all(
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    )
                    .as_bytes(),
                );
            });
        }
    });
    (url, seen)
}

fn home(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("pointman-channel-it-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(d.join(".claude/sessions")).unwrap();
    d
}

/// "Claude Code": a shell started with the channel flag, running `pointman channel` as its child and
/// staying while it runs (so it's the channel's parent, as Claude Code is). Its registry entry names
/// session S1 in `cwd`.
fn claude(home: &Path, url: &str, cwd: &str) -> Child {
    let mut cmd = Command::new("/bin/sh");
    cmd.args(["-c", "\"$0\" channel --name \"$1\"; :", env!("CARGO_BIN_EXE_pointman"), NAME])
        .args(["--dangerously-load-development-channels", &format!("server:{NAME}")])
        .env("HOME", home)
        .env("POINTMAN_BOARD_URL", url)
        .env("POINTMAN_BOARD_TOKEN", "agent-token")
        .env("POINTMAN_AGENT_CONFIG", home.join("no-agent.toml"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for k in ["MB_BOARD_URL", "MB_BOARD_TOKEN", "MB_AGENT_CONFIG", "DAILIES_BOARD_URL", "DAILIES_BOARD_TOKEN"] {
        cmd.env_remove(k);
    }
    let child = cmd.spawn().unwrap();
    let entry = json!({"pid": child.id(), "sessionId": "S1", "name": "board @scene", "cwd": cwd});
    std::fs::write(home.join(format!(".claude/sessions/{}.json", child.id())), entry.to_string()).unwrap();
    child
}

/// Claude Code's half of the handshake, written to the channel's stdin.
fn handshake(child: &mut Child) {
    let stdin = child.stdin.as_mut().unwrap();
    for m in [
        json!({"jsonrpc": "2.0", "id": 0, "method": "initialize", "params": {"protocolVersion": "2025-06-18"}}),
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
    ] {
        writeln!(stdin, "{m}").unwrap();
    }
    stdin.flush().unwrap();
}

fn until(what: &str, secs: u64, ok: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(secs);
    while !ok() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// The shell's child: the channel itself.
fn channel_pid(shell: u32) -> i32 {
    let out = Command::new("pgrep").args(["-P", &shell.to_string()]).output().unwrap();
    String::from_utf8_lossy(&out.stdout).lines().next().and_then(|l| l.trim().parse().ok()).expect("the channel's pid")
}

fn wait_exit(child: &mut Child, secs: u64) -> std::process::ExitStatus {
    let deadline = Instant::now() + Duration::from_secs(secs);
    loop {
        if let Some(s) = child.try_wait().unwrap() {
            return s;
        }
        if Instant::now() > deadline {
            let _ = child.kill();
            panic!("the channel didn't exit");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn ctrl_c_detaches_the_session_like_sigterm() {
    // SIGINT and SIGHUP (a session's Ctrl-C, a closed terminal) killed it without detaching: the lease ran
    // on with nobody taking the session's posts (#board-eng [7940])
    for (n, sig) in [("int", libc::SIGINT), ("hup", libc::SIGHUP), ("term", libc::SIGTERM)] {
        let dir = home(n);
        let (url, seen) = fake_core();
        let mut child = claude(&dir, &url, "/p/scene");
        handshake(&mut child);
        until("the first poll", 20, || seen.lock().unwrap().iter().any(|l| l.starts_with("GET /v1/node/channel/next")));
        let pid = channel_pid(child.id());
        assert_eq!(unsafe { libc::kill(pid, sig) }, 0);
        let status = wait_exit(&mut child, 10);
        assert!(status.success(), "{n}: {status:?}");
        let got = seen.lock().unwrap().clone();
        assert!(got.iter().any(|l| l.starts_with("DELETE /v1/node/channel/S1 ")), "{n}: {got:?}");
        let mut out = String::new();
        child.stdout.take().unwrap().read_to_string(&mut out).unwrap();
        let first: Value = serde_json::from_str(out.lines().next().unwrap()).unwrap();
        assert_eq!(first["result"]["capabilities"]["experimental"]["claude/channel"], json!({}));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
