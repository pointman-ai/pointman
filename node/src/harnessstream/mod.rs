//! Turn-at-a-time harness streams. Keep the vendor's NDJSON and decode only its documented events.

use std::io::{BufRead, Write};
#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::Path;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::harnessspec::{Event, Outcome, Protocol};

pub mod agy;
pub mod grok;
pub mod opencode;
pub mod sessions;
pub mod vibe;
pub mod zcode;

pub fn events(protocol: Protocol, line: &str) -> Vec<Event> {
    if let Ok(v) = serde_json::from_str::<Value>(line) {
        if v["type"] == "pointman.result" {
            return vec![Event::Result(Outcome::of(&v))];
        }
    }
    vendor_events(protocol, line).into_iter().filter(|e| !matches!(e, Event::Result(_))).collect()
}

fn vendor_events(protocol: Protocol, line: &str) -> Vec<Event> {
    match protocol {
        Protocol::GrokStream => grok::events(line),
        Protocol::ZcodeStream => zcode::events(line),
        Protocol::OpencodeStream => opencode::events(line),
        Protocol::VibeStream => vibe::events(line),
        Protocol::AgyStream => agy::events(line),
        _ => Vec::new(),
    }
}

/// These harnesses take the prompt in argv and finish a turn before taking more posts.
/// OpenCode 2.2.1 can repair completed text from its transcript without a final step.
/// Only a clean exit with completed text from the requested session accepts that path.
/// Vibe's end is the `export.json` it writes in its `--output-dir` on every exit, read once it has exited.
pub fn keep(logs: &Path, run: i64, argv: &[String], protocol: Protocol) -> i32 {
    keep_with_startup_timeout(logs, run, argv, protocol, Duration::from_secs(120))
}

#[cfg(unix)]
fn keep_with_startup_timeout(
    logs: &Path,
    run: i64,
    argv: &[String],
    protocol: Protocol,
    startup_timeout: Duration,
) -> i32 {
    keep_with_environment(logs, run, argv, protocol, startup_timeout, std::env::var_os("POINTMAN_ZCODE_SESSIONS"))
}

#[cfg(unix)]
pub(crate) fn keep_with_environment(
    logs: &Path,
    run: i64,
    argv: &[String],
    protocol: Protocol,
    startup_timeout: Duration,
    pairing_dir: Option<std::ffi::OsString>,
) -> i32 {
    let paired = matches!(protocol, Protocol::ZcodeStream | Protocol::AgyStream);
    let pairs = if paired { pairing_dir.map(std::path::PathBuf::from) } else { None };
    keep_with_pairing(logs, run, argv, protocol, startup_timeout, pairs.as_deref())
}

#[cfg(unix)]
fn keep_with_pairing(
    logs: &Path,
    run: i64,
    argv: &[String],
    protocol: Protocol,
    startup_timeout: Duration,
    zcode_pairs: Option<&Path>,
) -> i32 {
    let path = |ext: &str| logs.join(format!("run-{run}.{ext}"));
    let fail = |why: String| {
        if let Ok(mut out) = std::fs::OpenOptions::new().create(true).append(true).mode(0o600).open(path("json")) {
            let _ = writeln!(out, "{}", json!({"type": "pointman.result", "is_error": true, "result": why}));
        }
        let _ = std::fs::write(path("exit"), "1");
        1
    };
    if matches!(protocol, Protocol::ZcodeStream | Protocol::AgyStream)
        && !zcode_pairs.is_some_and(|dir| dir.is_absolute() && dir.is_dir() && dir.join("woken-session").is_file())
    {
        let label = if protocol == Protocol::ZcodeStream { "ZCode" } else { "Antigravity" };
        return fail(format!("{label} needs POINTMAN_ZCODE_SESSIONS naming the pairing folder prepared by the node"));
    }
    let Some(program) = argv.first() else { return fail("no command to run".into()) };
    let expected_session = argv
        .iter()
        .take_while(|a| a.as_str() != "--")
        .collect::<Vec<_>>()
        .windows(2)
        .find(|pair| matches!(pair[0].as_str(), "--session" | "-s"))
        .map(|pair| pair[1].to_string());
    if protocol == Protocol::OpencodeStream && expected_session.is_none() {
        return fail("OpenCode needs an explicit session for this agent".into());
    }
    let export = match protocol {
        Protocol::VibeStream => match vibe_export(argv) {
            Ok(export) => Some(export),
            Err(why) => return fail(why),
        },
        _ => None,
    };
    let err = match std::fs::OpenOptions::new().create(true).append(true).mode(0o600).open(path("log")) {
        Ok(f) => f,
        Err(e) => return fail(format!("its log: {e}")),
    };
    let mut out = match std::fs::OpenOptions::new().create(true).append(true).mode(0o600).open(path("json")) {
        Ok(f) => f,
        Err(e) => return fail(format!("its output: {e}")),
    };
    let mut child = match std::process::Command::new(program)
        .args(&argv[1..])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::from(err))
        .spawn()
    {
        Ok(c) => c,
        Err(e) => return fail(format!("starting {program}: {e}")),
    };
    let mut terminal = None;
    let mut earlier_error = None;
    let mut session = None;
    let mut said = String::new();
    let mut completed_text = false;
    let mut read_error = None;
    let mut startup_timed_out = false;
    if let Some(mut stdout) = child.stdout.take() {
        let startup = if protocol == Protocol::OpencodeStream {
            first_stdout_byte(&mut child, &mut stdout, startup_timeout)
        } else {
            Ok(Vec::new())
        };
        let prefix = match startup {
            Ok(bytes) => bytes,
            Err(e) => {
                startup_timed_out = e.kind() == std::io::ErrorKind::TimedOut;
                read_error = Some(e.to_string());
                // Keep the inherited keeper group: runs::end_group uses it for stop/despawn.
                // This local failure kills/reaps only the direct child, not its server descendants.
                let _ = child.kill();
                Vec::new()
            }
        };
        // Keep even a partial first line intact; any stdout byte ends the startup deadline.
        let stdout = std::io::Read::chain(std::io::Cursor::new(prefix), stdout);
        let mut reader = std::io::BufReader::new(stdout);
        let mut bytes = Vec::new();
        while read_error.is_none() {
            match reader.read_until(b'\n', &mut bytes) {
                Ok(0) => break,
                Ok(_) => {
                    let line = String::from_utf8_lossy(&bytes);
                    let mut wrong_session = false;
                    if protocol == Protocol::OpencodeStream {
                        if let Ok(v) = serde_json::from_str::<Value>(&line) {
                            if let Some(id) = v["sessionID"].as_str().filter(|s| !s.is_empty()) {
                                wrong_session = Some(id) != expected_session.as_deref();
                                if wrong_session && earlier_error.is_none() {
                                    earlier_error = Some(Outcome {
                                        error: true,
                                        text: "OpenCode returned another session's events".into(),
                                        cost: None,
                                        session: expected_session.clone(),
                                    });
                                }
                                if !wrong_session
                                    && v["type"] == "text"
                                    && v["part"]["type"] == "text"
                                    && v["part"]["text"].as_str().is_some_and(|t| !t.trim().is_empty())
                                {
                                    completed_text = true;
                                    session = expected_session.clone();
                                }
                            }
                        }
                    }
                    for event in vendor_events(protocol, &line) {
                        if wrong_session {
                            continue;
                        }
                        match event {
                            Event::Started { session: Some(id) } => session = Some(id),
                            Event::Message { text } => said.push_str(&text),
                            Event::Result(result) => {
                                if let Some(id) = &result.session {
                                    session = Some(id.clone());
                                }
                                if result.error && earlier_error.is_none() {
                                    earlier_error = Some(result.clone());
                                }
                                terminal = Some(result);
                            }
                            _ => {}
                        }
                    }
                    if let Err(e) = write_line(&mut out, &bytes) {
                        read_error = Some(format!("keeping its output: {e}"));
                        let _ = child.kill();
                        break;
                    }
                    bytes.clear();
                }
                Err(e) => {
                    read_error = Some(format!("reading its output: {e}"));
                    let _ = child.kill();
                    break;
                }
            }
        }
    }
    let mut code = child.wait().ok().and_then(|s| s.code()).unwrap_or(-1);
    // Vibe's end, from the export it wrote as it exited: kept as one line of its own, its config left out.
    if let Some(export) = export.as_deref().and_then(|p| {
        let bytes = std::fs::read(p).ok();
        // read once: it holds Vibe's effective config, its MCP headers too, which the private home has in config.toml
        let _ = std::fs::remove_file(p);
        bytes
    }) {
        match serde_json::from_slice::<Value>(&export) {
            Ok(v) => {
                let line = vibe::export_line(&v).to_string();
                for event in vendor_events(protocol, &line) {
                    if let Event::Result(result) = event {
                        if result.session.is_some() {
                            session = result.session.clone();
                        }
                        // Vibe's own session for the core one this run was woken for, for the next wake to resume
                        // (without it, that wake starts a new session rather than failing)
                        if let Some(dir) = vibe::output_dir(argv) {
                            let _ = match &result.session {
                                Some(own) => vibe::keep_own(&dir, own),
                                None if result.error => vibe::forget_lost(&dir, &result.text),
                                None => Ok(()),
                            };
                        }
                        if result.error && earlier_error.is_none() {
                            earlier_error = Some(result.clone());
                        }
                        terminal = Some(result);
                    }
                }
                if writeln!(out, "{line}").is_err() {
                    read_error = Some("keeping its end".into());
                }
            }
            Err(e) => read_error = Some(format!("reading Vibe's export.json: {e}")),
        }
    }
    // OpenCode's CLI-level startup failures are JSON on stderr, while turn events use stdout.
    // Decode them after exit too, retaining account state and a useful sign-in error.
    if protocol == Protocol::OpencodeStream {
        if let Ok(log) = std::fs::read_to_string(path("log")) {
            for line in log.lines() {
                let Ok(v) = serde_json::from_str::<Value>(line) else { continue };
                if v["type"] != "error" {
                    continue;
                }
                let mut reported = false;
                for event in vendor_events(protocol, line) {
                    if let Event::Result(result) = event {
                        if result.error && earlier_error.is_none() {
                            earlier_error = Some(result);
                        }
                        reported = true;
                    }
                }
                if !reported && earlier_error.is_none() {
                    earlier_error = Some(Outcome {
                        error: true,
                        text: "OpenCode reported an unrecognized error".into(),
                        cost: None,
                        session: expected_session.clone(),
                    });
                }
                if writeln!(out, "{line}").is_err() {
                    read_error = Some("keeping its startup error".into());
                }
            }
        }
    }
    if protocol == Protocol::OpencodeStream
        && terminal.is_none()
        && completed_text
        && code == 0
        && earlier_error.is_none()
        && read_error.is_none()
    {
        terminal = Some(Outcome { error: false, text: said.clone(), cost: None, session: expected_session });
    }
    let reported_error = earlier_error.is_some();
    let mut result = earlier_error.or_else(|| terminal.clone()).unwrap_or(Outcome {
        error: true,
        text: String::new(),
        cost: None,
        session: None,
    });
    if result.session.is_none() {
        result.session = session;
    }
    result.session = result.session.map(|id| protocol.core_session(&id));
    if !result.error && result.text.is_empty() {
        // Vibe's messages are whole, each kept on its own lines: its last line's end isn't part of the answer
        result.text = if protocol == Protocol::VibeStream { said.trim_end().to_string() } else { said };
    }
    if code != 0 || terminal.is_none() || read_error.is_some() {
        let why = read_error.unwrap_or_else(|| {
            if code == 0 {
                "harness ended without a terminal result; its stream format may have changed".into()
            } else {
                let log = std::fs::read_to_string(path("log")).unwrap_or_default();
                let tail = log.lines().rev().take(3).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>();
                if tail.is_empty() {
                    format!("{program} exited {code}")
                } else {
                    tail.join(" | ")
                }
            }
        });
        result.error = true;
        // A CLI commonly exits nonzero after reporting its structured auth/limit error.
        // Keep that actionable diagnosis instead of replacing it with "exited 1".
        if !reported_error || result.text.is_empty() {
            result.text = why;
        } else if startup_timed_out {
            result.text.push_str(&format!("; {why}"));
        }
    }
    if let Some(dir) = zcode_pairs {
        let paired = match result.session.as_deref() {
            Some(own) => sessions::keep_own(dir, own),
            None if result.error => sessions::forget_lost(dir, &result.text),
            None => Ok(()),
        };
        if let Err(error) = paired {
            result.error = true;
            result.text.push_str(&format!("; keeping its own session: {error}"));
        }
    }
    // Vendor terminal events remain in the raw log but are not exposed as Result until the process exits.
    let final_line = json!({"type": "pointman.result", "is_error": result.error, "result": result.text,
        "session_id": result.session, "total_cost_usd": result.cost});
    if writeln!(out, "{final_line}").is_err() || result.error {
        code = if code == 0 { 1 } else { code };
    }
    let _ = std::fs::write(path("exit"), code.to_string());
    code
}

/// Windows: a run's output is owner-only, which isn't there yet (MB-361).
#[cfg(windows)]
fn keep_with_startup_timeout(
    logs: &Path,
    run: i64,
    _argv: &[String],
    _protocol: Protocol,
    _startup_timeout: Duration,
) -> i32 {
    eprintln!("run {run}: {}", crate::compat::not_yet("keeping a run"));
    let _ = std::fs::write(logs.join(format!("run-{run}.exit")), "1");
    1
}

/// Wait for actual stdout, rather than a newline or a vendor event. Polling the pipe avoids
/// leaving a blocked reader thread behind when a silent child (or its descendants) holds it open.
#[cfg(unix)]
fn first_stdout_byte(
    child: &mut std::process::Child,
    stdout: &mut std::process::ChildStdout,
    timeout: Duration,
) -> std::io::Result<Vec<u8>> {
    use std::io::Read;
    use std::os::fd::AsRawFd;

    let deadline = Instant::now() + timeout;
    let mut eof = false;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                format!("OpenCode didn't start: no stdout within {} seconds", timeout.as_secs_f64()),
            ));
        }
        if eof {
            // Closing stdout alone must not turn the following child.wait() into an unbounded wait.
            if child.try_wait()?.is_some() {
                return Ok(Vec::new());
            }
            std::thread::sleep(remaining.min(Duration::from_millis(10)));
            continue;
        }
        let mut fd = libc::pollfd { fd: stdout.as_raw_fd(), events: libc::POLLIN, revents: 0 };
        let millis = remaining.as_millis().max(1).min(i32::MAX as u128) as i32;
        // SAFETY: fd points to one initialized pollfd and stdout remains open throughout this call.
        let ready = unsafe { libc::poll(&mut fd, 1, millis) };
        if ready < 0 {
            let error = std::io::Error::last_os_error();
            if error.kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            return Err(error);
        }
        if ready == 0 {
            continue;
        }
        let mut byte = [0];
        match stdout.read(&mut byte) {
            Ok(0) => eof = true,
            Ok(_) => return Ok(byte.to_vec()),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
}

/// Where Vibe will write its end (`--output-dir`'s export.json), cleared first so an earlier run's is never read.
#[cfg(unix)]
fn vibe_export(argv: &[String]) -> Result<std::path::PathBuf, String> {
    let dir = vibe::output_dir(argv).ok_or("Vibe needs an absolute --output-dir for its end (export.json)")?;
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir)
        .map_err(|e| format!("Vibe's output folder: {e}"))?;
    let export = dir.join("export.json");
    match std::fs::remove_file(&export) {
        Ok(()) => Ok(export),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(export),
        Err(e) => Err(format!("clearing Vibe's last export.json: {e}")),
    }
}

fn write_line(out: &mut impl Write, bytes: &[u8]) -> std::io::Result<()> {
    out.write_all(bytes)?;
    if !bytes.ends_with(b"\n") {
        out.write_all(b"\n")?;
    }
    Ok(())
}

#[cfg(unix)]
#[cfg(test)]
mod tests {
    use super::*;

    /// Supply the pairing state a real ZCode command prepares, without changing the test process's environment.
    fn fixture_pairing(dir: &Path, argv: &mut Vec<String>, protocol: Protocol) -> Option<std::ffi::OsString> {
        if protocol != Protocol::ZcodeStream {
            return None;
        }
        let pairs = dir.join("pairs");
        sessions::woken(&pairs, argv, "--resume", "fixture-core-session").unwrap();
        Some(pairs.into_os_string())
    }

    #[test]
    fn zcode_pairs_first_turn_resumes_and_recovers_only_a_lost_session() {
        let dir = std::env::temp_dir().join(format!("zcode-pair-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let pairs = dir.join("pairs");
        let core = "core-session";
        let own = "sess_00000000-0000-4000-8000-000000000001";
        let mut argv: Vec<String> = vec!["zcode".into(), "--resume".into(), core.into()];
        sessions::woken(&pairs, &mut argv, "--resume", core).unwrap();
        assert_eq!(argv, vec!["zcode"]);
        // A session.created event alone is enough to retain a saved conversation on a failed turn.
        let line = json!({"type":"session.created", "sessionId":own});
        std::fs::write(dir.join("input"), format!("{line}\n")).unwrap();
        // use an absolute input path; tests needn't change their process working directory
        let command = vec![
            "/bin/sh".into(),
            "-c".into(),
            "cat \"$1/input\"; exit 1".into(),
            "fixture".into(),
            dir.to_string_lossy().into_owned(),
        ];
        assert_eq!(
            keep_with_pairing(&dir, 1, &command, Protocol::ZcodeStream, Duration::from_secs(1), Some(&pairs)),
            1
        );
        assert_eq!(sessions::own_session(&pairs, core).as_deref(), Some(own));
        let mut second = vec!["zcode".into(), "--resume".into(), core.into()];
        sessions::woken(&pairs, &mut second, "--resume", core).unwrap();
        assert_eq!(second[2], own);
        // A result id also pairs, even if there is no session.created event.
        std::fs::write(dir.join("input"), format!("{}\n", json!({"type":"result","sessionId":own,"response":"ok"})))
            .unwrap();
        let run = |id, error: &str| {
            let args = vec![
                "/bin/sh".into(),
                "-c".into(),
                "printf '%s\\n' \"$1\" >&2; exit 1".into(),
                "fixture".into(),
                error.into(),
            ];
            keep_with_pairing(&dir, id, &args, Protocol::ZcodeStream, Duration::from_secs(1), Some(&pairs))
        };
        let success = vec![
            "/bin/sh".into(),
            "-c".into(),
            "cat \"$1\"".into(),
            "fixture".into(),
            dir.join("input").to_string_lossy().into_owned(),
        ];
        assert_eq!(
            keep_with_pairing(&dir, 2, &success, Protocol::ZcodeStream, Duration::from_secs(1), Some(&pairs)),
            0
        );
        assert_eq!(run(3, "Provider authentication failed"), 1);
        assert_eq!(sessions::own_session(&pairs, core).as_deref(), Some(own));
        assert_eq!(run(4, &format!("Session not found: {own}")), 1);
        assert!(sessions::own_session(&pairs, core).is_none());
        let mut after = vec!["zcode".into(), "--resume".into(), core.into()];
        sessions::woken(&pairs, &mut after, "--resume", core).unwrap();
        assert_eq!(after, vec!["zcode"]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn opencode_silent_startup_is_bounded_and_the_process_is_reaped() {
        for (case, before_sleep) in [
            ("silent", ""),
            ("closed", "exec 1>&-;"),
            ("stderr", "printf '%s\\n' '{\"type\":\"error\",\"error\":{\"type\":\"provider.auth\",\"message\":\"Sign in\"}}' >&2;"),
        ] {
            let dir = std::env::temp_dir().join(format!("mb-opencode-timeout-{case}-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let argv = vec![
                "/bin/sh".into(),
                "-c".into(),
                format!("echo $$ > \"$1/pid\"; {before_sleep} exec sleep 5"),
                "fixture".into(),
                dir.to_string_lossy().into_owned(),
                "--session".into(),
                "s1".into(),
            ];
            let started = Instant::now();
            assert_ne!(
                keep_with_startup_timeout(&dir, 1, &argv, Protocol::OpencodeStream, Duration::from_millis(100)),
                0
            );
            assert!(started.elapsed() < Duration::from_secs(3));
            let output = std::fs::read_to_string(dir.join("run-1.json")).unwrap();
            let terminal: Vec<_> = output.lines().flat_map(|line| events(Protocol::OpencodeStream, line)).collect();
            assert!(matches!(terminal.as_slice(), [Event::Result(r)]
                if r.error && r.text.contains("OpenCode didn't start: no stdout within 0.1 seconds")));
            if case == "stderr" {
                assert!(matches!(terminal.as_slice(), [Event::Result(r)] if r.text.contains("opencode auth login")));
            }
            assert_ne!(std::fs::read_to_string(dir.join("run-1.exit")).unwrap(), "0");
            let pid: i32 = std::fs::read_to_string(dir.join("pid")).unwrap().trim().parse().unwrap();
            // A zombie still responds to kill(0), so ESRCH checks both termination and reaping.
            // SAFETY: signal 0 only checks whether this fixture's process exists.
            assert_eq!(unsafe { libc::kill(pid, 0) }, -1);
            assert_eq!(std::io::Error::last_os_error().raw_os_error(), Some(libc::ESRCH));
            std::fs::remove_dir_all(dir).unwrap();
        }
    }

    #[test]
    fn first_stdout_byte_disarms_only_the_opencode_startup_timeout() {
        for protocol in [Protocol::OpencodeStream, Protocol::GrokStream, Protocol::ZcodeStream] {
            let dir = std::env::temp_dir().join(format!("mb-startup-output-{protocol:?}-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let line = match protocol {
                Protocol::OpencodeStream => {
                    json!({"type":"text","sessionID":"s1","part":{"type":"text","text":"Done."}})
                }
                Protocol::GrokStream => json!({"type":"end","sessionId":"g1","stopReason":"end_turn"}),
                _ => json!({"type":"result","sessionId":"z1","response":"Done."}),
            };
            // OpenCode emits one byte immediately and completes a line after the deadline.
            // The other protocols stay entirely silent past that same deadline.
            let script = if protocol == Protocol::OpencodeStream {
                "printf '{'; sleep 0.15; cat \"$1/input\""
            } else {
                "sleep 0.15; cat \"$1/input\""
            };
            let serialized = line.to_string();
            std::fs::write(
                dir.join("input"),
                if protocol == Protocol::OpencodeStream { &serialized[1..] } else { &serialized },
            )
            .unwrap();
            let mut argv = vec![
                "/bin/sh".into(),
                "-c".into(),
                script.into(),
                "fixture".into(),
                dir.to_string_lossy().into_owned(),
                "--session".into(),
                "s1".into(),
            ];
            let pairing = fixture_pairing(&dir, &mut argv, protocol);
            assert_eq!(keep_with_environment(&dir, 1, &argv, protocol, Duration::from_millis(50), pairing), 0);
            let output = std::fs::read_to_string(dir.join("run-1.json")).unwrap();
            assert_eq!(output.lines().next().unwrap(), serialized);
            assert!(
                matches!(events(protocol, output.lines().last().unwrap()).as_slice(), [Event::Result(r)] if !r.error)
            );
            std::fs::remove_dir_all(dir).unwrap();
        }
    }

    #[test]
    fn a_keeper_failure_is_a_terminal_error_for_either_harness() {
        let line = r#"{"type":"pointman.result","is_error":true,"result":"harness exited 1"}"#;
        for protocol in [Protocol::GrokStream, Protocol::ZcodeStream, Protocol::OpencodeStream, Protocol::VibeStream] {
            assert_eq!(
                events(protocol, line),
                vec![Event::Result(Outcome { error: true, text: "harness exited 1".into(), cost: None, session: None })]
            );
        }
    }

    #[test]
    fn a_zero_exit_without_a_known_result_is_not_a_success() {
        let dir = std::env::temp_dir().join(format!("mb-stream-missing-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let argv = vec!["/bin/sh".into(), "-c".into(), "printf 'an unfamiliar stream\\n'".into()];
        assert_eq!(keep(&dir, 1, &argv, Protocol::GrokStream), 1);
        let output = std::fs::read_to_string(dir.join("run-1.json")).unwrap();
        assert!(matches!(
            events(Protocol::GrokStream, output.lines().last().unwrap()).as_slice(),
            [Event::Result(Outcome { error: true, .. })]
        ));
        assert_eq!(std::fs::read_to_string(dir.join("run-1.exit")).unwrap(), "1");
        let _ = std::fs::remove_dir_all(dir);
    }
    fn run_fixture(name: &str, protocol: Protocol, lines: &[Value], exit: i32) -> Outcome {
        let dir = std::env::temp_dir().join(format!("mb-stream-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let input = dir.join("input.jsonl");
        std::fs::write(&input, lines.iter().map(Value::to_string).collect::<Vec<_>>().join("\n")).unwrap();
        let mut argv = vec![
            "/bin/sh".into(),
            "-c".into(),
            format!("cat \"$1\"; exit {exit}"),
            "fixture".into(),
            input.to_string_lossy().into_owned(),
        ];
        if protocol == Protocol::OpencodeStream {
            argv.extend(["--session".into(), "s1".into()]);
        }
        let pairing = fixture_pairing(&dir, &mut argv, protocol);
        let code = keep_with_environment(&dir, 1, &argv, protocol, Duration::from_secs(120), pairing);
        let output = std::fs::read_to_string(dir.join("run-1.json")).unwrap();
        let result = match events(protocol, output.lines().last().unwrap()).pop().unwrap() {
            Event::Result(result) => result,
            other => panic!("not terminal: {other:?}"),
        };
        assert_eq!(code == 0, !result.error);
        let _ = std::fs::remove_dir_all(dir);
        result
    }

    /// A fake Vibe: prints `lines`, writes `export` (if any) as its export.json in its --output-dir, exits `exit`.
    fn run_vibe(name: &str, lines: &[Value], export: Option<Value>, exit: i32) -> (i32, Outcome, String) {
        let dir = std::env::temp_dir().join(format!("mb-stream-vibe-{name}-{}", std::process::id()));
        let out = dir.join("out");
        std::fs::create_dir_all(&out).unwrap();
        // an earlier run's end, which must never be read as this one's
        std::fs::write(
            out.join("export.json"),
            json!({"outcome":"finished","exit_code":0,"session_id":"stale"}).to_string(),
        )
        .unwrap();
        let input = dir.join("input.jsonl");
        std::fs::write(&input, lines.iter().map(Value::to_string).collect::<Vec<_>>().join("\n")).unwrap();
        let export_file = dir.join("export.src");
        let write = match export {
            Some(e) => {
                std::fs::write(&export_file, e.to_string()).unwrap();
                "cp \"$2\" \"$3/export.json\";"
            }
            None => "",
        };
        let argv = vec![
            "/bin/sh".into(),
            "-c".into(),
            format!("cat \"$1\"; {write} exit {exit}"),
            "fixture".into(),
            input.to_string_lossy().into_owned(),
            export_file.to_string_lossy().into_owned(),
            out.to_string_lossy().into_owned(),
            "--output-dir".into(),
            out.to_string_lossy().into_owned(),
        ];
        let code = keep(&dir, 1, &argv, Protocol::VibeStream);
        assert!(!out.join("export.json").exists(), "an export is read once, then gone");
        let log = std::fs::read_to_string(dir.join("run-1.json")).unwrap();
        let result = match events(Protocol::VibeStream, log.lines().last().unwrap()).pop().unwrap() {
            Event::Result(result) => result,
            other => panic!("not terminal: {other:?}"),
        };
        assert_eq!(code == 0, !result.error);
        let _ = std::fs::remove_dir_all(dir);
        (code, result, log)
    }

    fn vibe_turn() -> Vec<Value> {
        let s = "d6b3268a-9bcc-754f-d11e-5cac6d663ca2";
        vec![
            json!({"type":"message","role":"user","source":"turn_start","sessionId":s,"generationStatus":"completed",
                "content":[{"type":"text","text":"What word?"}]}),
            json!({"type":"reasoning","sessionId":s,"generationStatus":"completed","text":"private"}),
            json!({"type":"message","role":"assistant","sessionId":s,"generationStatus":"completed",
                "content":[{"type":"text","text":"walnut"}]}),
            json!({"type":"effect","sessionId":s,"generationStatus":"completed","title":"file_system.bash",
                "detail":{"toolName":"file_system.bash"},"state":{"status":"completed"}}),
            json!({"type":"message","role":"assistant","sessionId":s,"generationStatus":"completed",
                "content":[{"type":"text","text":"It printed: hi"}]}),
        ]
    }

    #[test]
    fn vibe_ends_with_its_own_export_never_an_earlier_one() {
        let s = "d6b3268a-9bcc-754f-d11e-5cac6d663ca2";
        let export = json!({"outcome":"finished","stop_reason":null,"error":null,"session_id":s,"cost_usd":0.0104,
            "exit_code":0,"config":{"mcp_servers":[{"auth":{"headers":{"Authorization":"Bearer secret"}}}]}});
        let (code, result, log) = run_vibe("ok", &vibe_turn(), Some(export), 0);
        assert_eq!(code, 0);
        assert_eq!(result.text, "walnut\nIt printed: hi");
        assert_eq!(result.session.as_deref(), Some(s));
        assert_eq!(result.cost, Some(0.0104));
        assert!(!log.contains("Bearer secret"), "Vibe's effective config stays out of the run's log");
        assert!(log.lines().any(|l| l.contains("\"vibe.export\"")));
        // no export this time: the earlier run's success must not stand in for it
        let (code, result, _) = run_vibe("missing", &vibe_turn(), None, 0);
        assert_ne!(code, 0);
        assert!(result.error && result.text.contains("without a terminal result"));
    }

    #[test]
    fn vibe_failures_keep_their_words_and_session_and_a_limit_is_reported() {
        let error = json!({"message":"Rate limit exceeded","code":"resource_exhausted"});
        let export = json!({"outcome":"infrastructure_failure","error":error,
            "session_id":"d6b3268a-9bcc-754f-d11e-5cac6d663ca2","exit_code":1});
        let (code, result, log) = run_vibe("limit", &vibe_turn(), Some(export), 1);
        assert_eq!(code, 1);
        assert_eq!(result.text, "Rate limit exceeded");
        assert!(result.session.is_some());
        assert!(log.lines().flat_map(|l| events(Protocol::VibeStream, l)).any(|e| matches!(e, Event::Limit { .. })));
        let export = json!({"outcome":"config_error","error":{"message":"Missing MISTRAL_API_KEY environment variable for mistral provider","code":null},"session_id":null,"exit_code":1});
        let (_, result, _) = run_vibe("key", &[], Some(export), 1);
        assert!(result.error && result.text.contains("/vibe add"));
        // a finished export can't hide a failed process
        let export = json!({"outcome":"finished","error":null,"session_id":"s","exit_code":0});
        let (code, result, _) = run_vibe("exit", &vibe_turn(), Some(export), 3);
        assert_eq!(code, 3);
        assert!(result.error);
    }

    #[test]
    fn vibe_needs_an_output_dir_for_its_end() {
        let dir = std::env::temp_dir().join(format!("mb-stream-vibe-nodir-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let argv = vec!["/bin/sh".into(), "-c".into(), "exit 0".into()];
        assert_eq!(keep(&dir, 1, &argv, Protocol::VibeStream), 1);
        let log = std::fs::read_to_string(dir.join("run-1.json")).unwrap();
        assert!(log.contains("--output-dir"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn grok_chunks_are_concatenated_without_extra_spaces_or_lines() {
        let result = run_fixture(
            "chunks",
            Protocol::GrokStream,
            &[
                json!({"type":"text","data":"Hello"}),
                json!({"type":"text","data":" world.\n"}),
                json!({"type":"end","sessionId":"g1","stopReason":"end_turn"}),
            ],
            0,
        );
        assert_eq!(result.text, "Hello world.\n");
        assert_eq!(result.session.as_deref(), Some("g1"));
    }

    #[test]
    fn a_later_summary_cannot_hide_a_failed_zcode_turn() {
        let result = run_fixture(
            "failed-turn",
            Protocol::ZcodeStream,
            &[
                json!({"type":"turn.failed","sessionId":"z1","payload":{"error":{"message":"account exhausted","code":"1302"}}}),
                json!({"type":"result","sessionId":"z1","response":""}),
            ],
            0,
        );
        assert!(result.error);
        assert_eq!(result.text, "account exhausted");
    }

    #[test]
    fn a_successful_vendor_result_cannot_hide_a_failed_process() {
        let line = json!({"type":"end","sessionId":"g1","stopReason":"end_turn"});
        assert!(!events(Protocol::GrokStream, &line.to_string()).iter().any(|e| matches!(e, Event::Result(_))));
        let result = run_fixture("exit", Protocol::GrokStream, &[line], 3);
        assert!(result.error);
        assert!(result.text.contains("exited 3"));
    }

    #[test]
    fn opencode_text_parts_are_joined_and_tool_steps_are_not_terminal() {
        let result = run_fixture(
            "opencode-parts",
            Protocol::OpencodeStream,
            &[
                json!({"type":"step_start","sessionID":"s1","part":{"type":"step-start"}}),
                json!({"type":"text","sessionID":"s1","part":{"type":"text","text":"Checking.\n"}}),
                json!({"type":"tool_use","sessionID":"s1","part":{"type":"tool","tool":"bash","state":{"status":"completed"}}}),
                json!({"type":"step_finish","sessionID":"s1","part":{"type":"step-finish","reason":"tool-calls"}}),
                json!({"type":"text","sessionID":"s1","part":{"type":"text","text":"Done.\n"}}),
                json!({"type":"step_finish","sessionID":"s1","part":{"type":"step-finish","reason":"stop","cost":0.2}}),
            ],
            0,
        );
        assert!(!result.error);
        assert_eq!(result.text, "Checking.\nDone.\n");
        assert_eq!(result.session.as_deref(), Some("s1"));
        assert_eq!(result.cost, None);
        let result = run_fixture(
            "opencode-tool-only",
            Protocol::OpencodeStream,
            &[json!({"type":"step_finish","sessionID":"s1","part":{"type":"step-finish","reason":"tool-calls"}})],
            0,
        );
        assert!(result.error);
    }

    #[test]
    fn opencode_auth_limit_and_truncation_failures_survive_later_success_and_nonzero_exit() {
        for (name, error) in [
            ("auth", json!({"type":"provider.auth","message":"Sign in to provider"})),
            ("limit", json!({"type":"provider.quota","message":"Account exhausted"})),
        ] {
            let result = run_fixture(
                &format!("opencode-{name}"),
                Protocol::OpencodeStream,
                &[
                    json!({"type":"error","sessionID":"s1","error":error}),
                    json!({"type":"step_finish","sessionID":"s1","part":{"type":"step-finish","reason":"stop"}}),
                ],
                1,
            );
            assert!(result.error);
            assert!(result.text.contains(error["message"].as_str().unwrap()));
            assert_eq!(result.session.as_deref(), Some("s1"));
        }
        let result = run_fixture(
            "opencode-truncated",
            Protocol::OpencodeStream,
            &[
                json!({"type":"step_finish","sessionID":"s1","part":{"type":"step-finish","reason":"length"}}),
                json!({"type":"step_finish","sessionID":"s1","part":{"type":"step-finish","reason":"stop"}}),
            ],
            0,
        );
        assert!(result.error && result.text.contains("length"));
        let result = run_fixture(
            "opencode-bad-exit",
            Protocol::OpencodeStream,
            &[json!({"type":"step_finish","sessionID":"s1","part":{"type":"step-finish","reason":"stop"}})],
            4,
        );
        assert!(result.error && result.text.contains("exited 4"));
    }

    #[test]
    fn opencode_startup_errors_on_stderr_keep_limits_and_sign_in_actions() {
        for kind in ["provider.auth", "provider.quota", "unknown"] {
            let dir = std::env::temp_dir().join(format!("mb-opencode-stderr-{kind}-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let line = json!({"type":"error","sessionID":"","error":{"type":kind,"message":"Not ready","status":429}});
            std::fs::write(dir.join("error"), format!("{line}\n")).unwrap();
            let argv = vec![
                "/bin/sh".into(),
                "-c".into(),
                "cat \"$1/error\" >&2; exit 1".into(),
                "fixture".into(),
                dir.to_string_lossy().into_owned(),
                "--session".into(),
                "s1".into(),
            ];
            assert_eq!(keep(&dir, 1, &argv, Protocol::OpencodeStream), 1);
            let output = std::fs::read_to_string(dir.join("run-1.json")).unwrap();
            let events: Vec<_> = output.lines().flat_map(|line| events(Protocol::OpencodeStream, line)).collect();
            assert!(matches!(events.last(),Some(Event::Result(r)) if r.error && r.text.contains("Not ready")));
            if kind == "provider.auth" {
                assert!(matches!(events.last(),Some(Event::Result(r)) if r.text.contains("opencode auth login")));
            }
            if kind == "provider.quota" {
                assert!(events.iter().any(|e| matches!(e, Event::Limit { .. })));
            }
            std::fs::remove_dir_all(dir).unwrap();
        }
    }

    #[test]
    fn opencode_transcript_repair_requires_matching_completed_text_and_a_clean_exit() {
        let text = json!({"type":"text","sessionID":"s1","part":{"type":"text","text":"Done."}});
        let result = run_fixture("opencode-repair", Protocol::OpencodeStream, &[text.clone()], 0);
        assert!(!result.error && result.text == "Done." && result.session.as_deref() == Some("s1"));
        let result = run_fixture("opencode-repair-exit", Protocol::OpencodeStream, &[text.clone()], 4);
        assert!(result.error);
        let result = run_fixture(
            "opencode-repair-error",
            Protocol::OpencodeStream,
            &[text, json!({"type":"error","sessionID":"s1","error":{"type":"provider.auth","message":"Sign in"}})],
            0,
        );
        assert!(result.error && result.text.contains("Sign in"));
        for (case, line) in [
            ("other-session", json!({"type":"text","sessionID":"s2","part":{"type":"text","text":"Other."}})),
            ("empty", json!({"type":"text","sessionID":"s1","part":{"type":"text","text":" "}})),
            ("unknown", json!({"type":"future","sessionID":"s1","part":{"text":"Unknown."}})),
            ("tool-only", json!({"type":"tool_use","sessionID":"s1","part":{"type":"tool","tool":"bash"}})),
        ] {
            assert!(run_fixture(&format!("opencode-repair-{case}"), Protocol::OpencodeStream, &[line], 0).error);
        }
    }

    #[test]
    fn opencode_terminal_result_is_held_until_the_fake_process_exits() {
        let dir = std::env::temp_dir().join(format!("mb-stream-opencode-gate-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let line = json!({"type":"step_finish","sessionID":"s1","part":{"type":"step-finish","reason":"stop"}});
        std::fs::write(dir.join("input"), format!("{line}\n")).unwrap();
        let argv = vec![
            "/bin/sh".into(),
            "-c".into(),
            "cat \"$1/input\"; while [ ! -f \"$1/release\" ]; do sleep 0.01; done".into(),
            "fixture".into(),
            dir.to_string_lossy().into_owned(),
            "--session".into(),
            "s1".into(),
        ];
        let kept = dir.clone();
        let task = std::thread::spawn(move || keep(&kept, 1, &argv, Protocol::OpencodeStream));
        let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let observed = loop {
            let output = std::fs::read_to_string(dir.join("run-1.json")).unwrap_or_default();
            if !output.is_empty() || std::time::Instant::now() >= until {
                break output;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        };
        // Always release and join the fake process, even when an assertion would fail.
        let exited_early = dir.join("run-1.exit").exists();
        std::fs::write(dir.join("release"), "").unwrap();
        let code = task.join().unwrap();
        assert!(!observed.is_empty());
        assert!(!exited_early);
        assert!(!observed
            .lines()
            .flat_map(|l| events(Protocol::OpencodeStream, l))
            .any(|e| matches!(e, Event::Result(_))));
        assert_eq!(code, 0);
        let output = std::fs::read_to_string(dir.join("run-1.json")).unwrap();
        assert_eq!(
            output
                .lines()
                .flat_map(|l| events(Protocol::OpencodeStream, l))
                .filter(|e| matches!(e, Event::Result(_)))
                .count(),
            1
        );
        let _ = std::fs::remove_dir_all(dir);
    }
}
