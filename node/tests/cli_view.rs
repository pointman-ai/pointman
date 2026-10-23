//! PT-4: plain `pm` opens the view only on a terminal and outside agents' sessions; anywhere else it prints
//! help, as before (cairn, thread 2800 [16840]). The real binary, on a PTY of the test's own.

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
