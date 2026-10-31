//! PT-4: plain `pm` opens the view only on a terminal and outside agents' sessions; anywhere else it prints
//! help, as before (cairn, thread 2800 [16840]). The real binary, on a PTY of the test's own.

// Unix only for now: these drive the node through its Unix socket, signals and sh stand-ins (MB-359).
#![cfg(unix)]

use std::io::{Read, Write};
use std::os::fd::{FromRawFd, OwnedFd};
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// `pointman` with a HOME and an agent config of its own (none there: it never reaches a core).
fn pm(name: &str) -> Command {
    let home: PathBuf = std::env::temp_dir().join(format!("pm-view-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).unwrap();
    let mut c = Command::new(env!("CARGO_BIN_EXE_pointman"));
    c.env("HOME", &home)
        .env("POINTMAN_AGENT_CONFIG", home.join("agent.toml"))
        .env_remove("MB_AGENT_CONFIG")
        .env_remove("POINTMAN_VIEW");
    c
}

/// A terminal, 100 × 30: its master and its slave.
fn pty() -> (OwnedFd, OwnedFd) {
    let (mut m, mut s) = (0, 0);
    let mut size = libc::winsize { ws_row: 30, ws_col: 100, ws_xpixel: 0, ws_ypixel: 0 };
    // SAFETY: openpty writes the two descriptors, and reads only `size`
    let r = unsafe {
        libc::openpty(&mut m, &mut s, std::ptr::null_mut(), std::ptr::null_mut::<libc::termios>(), &mut size)
    };
    assert_eq!(r, 0, "openpty: {}", std::io::Error::last_os_error());
    // SAFETY: both just opened, owned here alone
    unsafe { (OwnedFd::from_raw_fd(m), OwnedFd::from_raw_fd(s)) }
}

/// `c` on a terminal of its own, as a person's shell runs it: the terminal is its input, its output and its
/// controlling terminal. Its master, what it has written so far, and the child.
fn on_a_terminal(mut c: Command) -> (std::fs::File, Arc<Mutex<Vec<u8>>>, Child) {
    let (master, slave) = pty();
    let fd = || Stdio::from(slave.try_clone().unwrap());
    c.stdin(fd()).stdout(fd()).stderr(fd());
    // SAFETY: only async-signal-safe calls between fork and exec
    unsafe {
        c.pre_exec(|| {
            libc::setsid();
            libc::ioctl(0, libc::TIOCSCTTY as _, 0);
            Ok(())
        });
    }
    let child = c.spawn().unwrap();
    drop(slave);
    let mut r = std::fs::File::from(master.try_clone().unwrap());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let into = seen.clone();
    std::thread::spawn(move || {
        let mut buf = [0u8; 4096];
        while let Ok(n) = r.read(&mut buf) {
            if n == 0 {
                return;
            }
            into.lock().unwrap().extend_from_slice(&buf[..n]);
        }
    });
    (std::fs::File::from(master), seen, child)
}

fn wait_for(seen: &Mutex<Vec<u8>>, what: &str) -> String {
    let until = Instant::now() + Duration::from_secs(20);
    loop {
        let got = String::from_utf8_lossy(&seen.lock().unwrap()).into_owned();
        if got.contains(what) {
            return got;
        }
        assert!(Instant::now() < until, "no {what:?} in {got:?}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn exit_of(child: &mut Child) -> Option<i32> {
    let until = Instant::now() + Duration::from_secs(20);
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            return status.code();
        }
        if Instant::now() > until {
            let _ = child.kill();
            panic!("still running");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn plain_pm_through_a_pipe_prints_help() {
    let out = pm("pipe").stdin(Stdio::null()).output().unwrap();
    assert_eq!(out.status.code(), Some(2));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("Usage: pointman <COMMAND>"), "{err}");
    assert!(out.stdout.is_empty());
}

#[test]
fn plain_pm_on_a_terminal_in_an_agents_session_prints_help() {
    let mut c = pm("off");
    // plain help: on a terminal clap colours it for any TERM but dumb (irohnix, thread 15619 [19140])
    c.env("POINTMAN_VIEW", "off").env("NO_COLOR", "1");
    let (_master, seen, mut child) = on_a_terminal(c);
    assert_eq!(exit_of(&mut child), Some(2));
    let got = wait_for(&seen, "Usage: pointman <COMMAND>");
    assert!(!got.contains("\x1b[?1049h"), "no view: {got:?}");
}

#[test]
fn plain_pm_on_a_terminal_opens_the_view_and_q_quits_it() {
    let (mut master, seen, mut child) = on_a_terminal(pm("on"));
    // the alternate screen, the tabs, and why there are no machines yet
    wait_for(&seen, "\x1b[?1049h");
    wait_for(&seen, "Overview");
    wait_for(&seen, "no agent config");
    master.write_all(b"q").unwrap();
    assert_eq!(exit_of(&mut child), Some(0));
    // the terminal as it was: off the alternate screen
    wait_for(&seen, "\x1b[?1049l");
}

/// This machine's node, as Chat reads it (PT-12): its socket in `home`, answering session.list, session.screen
/// and session.keys as the node does, its session `exited` once `ends` is set. What's typed into the session, as
/// it came.
fn standin_node(home: &std::path::Path, ends: Arc<std::sync::atomic::AtomicBool>) -> Arc<Mutex<String>> {
    use std::io::{BufRead, BufReader};
    use std::sync::atomic::Ordering;
    let dir = home.join(".local/state/message-board");
    std::fs::create_dir_all(&dir).unwrap();
    let listener = std::os::unix::net::UnixListener::bind(dir.join("node.sock")).unwrap();
    let typed = Arc::new(Mutex::new(String::new()));
    let into = typed.clone();
    std::thread::spawn(move || {
        for conn in listener.incoming() {
            let Ok(conn) = conn else { return };
            let (into, ends) = (into.clone(), ends.clone());
            std::thread::spawn(move || {
                let mut w = conn.try_clone().unwrap();
                for line in BufReader::new(conn).lines() {
                    let Ok(line) = line else { return };
                    let asked: serde_json::Value = serde_json::from_str(&line).unwrap();
                    let answer = match asked["op"].as_str() {
                        Some("session.list") => serde_json::json!({"id": asked["id"], "ok": true, "sessions": [
                            {"agent": {"id": "mem_7", "name": "loupe"}, "pane": "loupe-mvr8", "state": "idle",
                             "since": 1793170000.0}]}),
                        Some("session.screen") => {
                            assert_eq!(asked["pane"], "loupe-mvr8");
                            let state = if ends.load(Ordering::SeqCst) { "exited" } else { "idle" };
                            serde_json::json!({"id": asked["id"], "ok": true, "state": state, "cols": 120, "rows": 40,
                                               "paste": true, "screen": "\u{1b}[1mhello from loupe\u{1b}[0m\n> "})
                        }
                        Some("session.keys") => {
                            into.lock().unwrap().push_str(asked["keys"].as_str().unwrap());
                            serde_json::json!({"id": asked["id"], "ok": true, "state": "idle"})
                        }
                        other => serde_json::json!({"id": asked["id"], "error": format!("no op {other:?}")}),
                    };
                    if writeln!(w, "{answer}").is_err() {
                        return;
                    }
                }
            });
        }
    });
    typed
}

/// Chat with no core at all (no agent config: the machines can't be asked): this machine's sessions from its node,
/// Enter opens one live, keys go into it as they are, and Ctrl-] then . comes back to the view (PT-12).
#[test]
fn chat_opens_a_session_from_the_node_alone_and_ctrl_bracket_dot_comes_back() {
    // a short HOME: the node's socket path must fit a sockaddr_un
    let home = PathBuf::from("/tmp").join(format!("pmc{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).unwrap();
    let typed = standin_node(&home, Arc::default());
    let mut c = Command::new(env!("CARGO_BIN_EXE_pointman"));
    c.env("HOME", &home)
        .env("POINTMAN_AGENT_CONFIG", home.join("agent.toml"))
        .env_remove("MB_AGENT_CONFIG")
        .env_remove("POINTMAN_VIEW");
    let (mut master, seen, mut child) = on_a_terminal(c);
    wait_for(&seen, "no agent config");
    master.write_all(b"\t\t").unwrap();
    wait_for(&seen, "Sessions on");
    wait_for(&seen, "@loupe");
    master.write_all(b"\r").unwrap();
    // its screen, drawn here: rows cut at the edge, not wrapped
    wait_for(&seen, "hello from loupe");
    wait_for(&seen, "\x1b[?7l");
    master.write_all("hi /model ü\x1b[A\r".as_bytes()).unwrap();
    let until = Instant::now() + Duration::from_secs(10);
    while typed.lock().unwrap().as_str() != "hi /model ü\x1b[A\r" {
        assert!(Instant::now() < until, "typed into the session: {:?}", typed.lock().unwrap());
        std::thread::sleep(Duration::from_millis(50));
    }
    // a paste of two lines, which this terminal brackets now (the session's program takes it as one)
    wait_for(&seen, "\x1b[?2004h");
    typed.lock().unwrap().clear();
    master.write_all(b"\x1b[200~one\ntwo\x1b[201~").unwrap();
    while typed.lock().unwrap().as_str() != "\x1b[200~one\ntwo\x1b[201~" {
        assert!(Instant::now() < until, "the paste: {:?}", typed.lock().unwrap());
        std::thread::sleep(Duration::from_millis(50));
    }
    typed.lock().unwrap().clear();
    // Ctrl-] twice types one; Ctrl-] then . comes back, and nothing more is typed
    master.write_all(b"\x1d\x1d").unwrap();
    while !typed.lock().unwrap().ends_with('\x1d') {
        assert!(Instant::now() < until, "Ctrl-] typed: {:?}", typed.lock().unwrap());
        std::thread::sleep(Duration::from_millis(50));
    }
    // back in the view: the session's rows wrap again, and the view is drawn anew, with why it closed (ratatui skips
    // the blank cells between words, so its words are looked for one at a time)
    let before = seen.lock().unwrap().len();
    master.write_all(b"\x1d.").unwrap();
    let until = Instant::now() + Duration::from_secs(10);
    loop {
        let since = String::from_utf8_lossy(&seen.lock().unwrap()[before..]).into_owned();
        if ["\x1b[?7h", "Overview", "back", "@loupe"].iter().all(|w| since.contains(w)) {
            break;
        }
        assert!(Instant::now() < until, "not back in the view: {since:?}");
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(typed.lock().unwrap().as_str(), "\x1d");
    // the terminal as it was: its title back, and bracketed paste off again
    let after = String::from_utf8_lossy(&seen.lock().unwrap()[before..]).into_owned();
    assert!(after.contains("\x1b[?2004l") && after.contains("\x1b[23;0t"), "{after:?}");
    master.write_all(b"q").unwrap();
    assert_eq!(exit_of(&mut child), Some(0));
    wait_for(&seen, "\x1b[?1049l");
    let _ = std::fs::remove_dir_all(&home);
}

/// A session that ends while it's open: back in the view, which says so (pm-cli's review, thread 4555 [25757]).
#[test]
fn chat_comes_back_when_the_open_session_ends() {
    let home = PathBuf::from("/tmp").join(format!("pme{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).unwrap();
    let ends: Arc<std::sync::atomic::AtomicBool> = Arc::default();
    let _typed = standin_node(&home, ends.clone());
    let mut c = Command::new(env!("CARGO_BIN_EXE_pointman"));
    c.env("HOME", &home)
        .env("POINTMAN_AGENT_CONFIG", home.join("agent.toml"))
        .env_remove("MB_AGENT_CONFIG")
        .env_remove("POINTMAN_VIEW");
    let (mut master, seen, mut child) = on_a_terminal(c);
    wait_for(&seen, "no agent config");
    master.write_all(b"\t\t").unwrap();
    wait_for(&seen, "@loupe");
    master.write_all(b"\r").unwrap();
    wait_for(&seen, "hello from loupe");
    let before = seen.lock().unwrap().len();
    ends.store(true, std::sync::atomic::Ordering::SeqCst);
    let until = Instant::now() + Duration::from_secs(10);
    loop {
        let since = String::from_utf8_lossy(&seen.lock().unwrap()[before..]).into_owned();
        if ["\x1b[?7h", "Overview", "session", "ended"].iter().all(|w| since.contains(w)) {
            break;
        }
        assert!(Instant::now() < until, "not back in the view: {since:?}");
        std::thread::sleep(Duration::from_millis(50));
    }
    master.write_all(b"q").unwrap();
    assert_eq!(exit_of(&mut child), Some(0));
    let _ = std::fs::remove_dir_all(&home);
}
