//! Turn-at-a-time client streams. Keep the vendor's NDJSON and decode only its documented events.

use std::io::{BufRead, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use serde_json::{json, Value};

use crate::clientspec::{Event, Outcome, Protocol};

pub mod grok;
pub mod opencode;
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
        _ => Vec::new(),
    }
}

/// These clients take the prompt in argv and finish a turn before taking more posts.
/// OpenCode 2.2.1 can repair completed text from its transcript without a final step.
/// Only a clean exit with completed text from the requested session accepts that path.
pub fn keep(logs: &Path, run: i64, argv: &[String], protocol: Protocol) -> i32 {
    let path = |ext: &str| logs.join(format!("run-{run}.{ext}"));
    let fail = |why: String| {
        if let Ok(mut out) = std::fs::OpenOptions::new().create(true).append(true).mode(0o600).open(path("json")) {
            let _ = writeln!(out, "{}", json!({"type": "pointman.result", "is_error": true, "result": why}));
        }
        let _ = std::fs::write(path("exit"), "1");
        1
    };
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
    if let Some(stdout) = child.stdout.take() {
        let mut reader = std::io::BufReader::new(stdout);
        let mut bytes = Vec::new();
        loop {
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
        result.text = said;
    }
    if code != 0 || terminal.is_none() || read_error.is_some() {
        let why = read_error.unwrap_or_else(|| {
            if code == 0 {
                "client ended without a terminal result; its stream format may have changed".into()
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

fn write_line(out: &mut impl Write, bytes: &[u8]) -> std::io::Result<()> {
    out.write_all(bytes)?;
    if !bytes.ends_with(b"\n") {
        out.write_all(b"\n")?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_keeper_failure_is_a_terminal_error_for_either_client() {
        let line = r#"{"type":"pointman.result","is_error":true,"result":"client exited 1"}"#;
        for protocol in [Protocol::GrokStream, Protocol::ZcodeStream, Protocol::OpencodeStream] {
            assert_eq!(
                events(protocol, line),
                vec![Event::Result(Outcome { error: true, text: "client exited 1".into(), cost: None, session: None })]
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
        let code = keep(&dir, 1, &argv, protocol);
        let output = std::fs::read_to_string(dir.join("run-1.json")).unwrap();
        let result = match events(protocol, output.lines().last().unwrap()).pop().unwrap() {
            Event::Result(result) => result,
            other => panic!("not terminal: {other:?}"),
        };
        assert_eq!(code == 0, !result.error);
        let _ = std::fs::remove_dir_all(dir);
        result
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
