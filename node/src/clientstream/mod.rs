//! Turn-at-a-time client streams. Keep the vendor's NDJSON and decode only its documented events.

use std::io::{BufRead, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use serde_json::{json, Value};

use crate::clientspec::{Event, Outcome, Protocol};

pub mod grok;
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
        _ => Vec::new(),
    }
}

/// These clients take the prompt in argv and finish a turn before taking more posts.
/// A missing terminal result is a failure, so an unrecognized stream never looks like a successful run.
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
    let mut read_error = None;
    if let Some(stdout) = child.stdout.take() {
        let mut reader = std::io::BufReader::new(stdout);
        let mut bytes = Vec::new();
        loop {
            match reader.read_until(b'\n', &mut bytes) {
                Ok(0) => break,
                Ok(_) => {
                    let line = String::from_utf8_lossy(&bytes);
                    for event in vendor_events(protocol, &line) {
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
    let mut result = earlier_error.or_else(|| terminal.clone()).unwrap_or(Outcome {
        error: true,
        text: String::new(),
        cost: None,
        session: None,
    });
    if result.session.is_none() {
        result.session = session;
    }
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
        result.text = why;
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
        for protocol in [Protocol::GrokStream, Protocol::ZcodeStream] {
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
        let argv = vec![
            "/bin/sh".into(),
            "-c".into(),
            format!("cat \"$1\"; exit {exit}"),
            "fixture".into(),
            input.to_string_lossy().into_owned(),
        ];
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
}
