//! OpenCode v2.2.1 `run --standalone --format json`.
//!
//! Checked against the installed official Homebrew binary's bundled runNonInteractive emitter
//! and SessionExecution error mapper (2026-10-29), and https://opencode.ai/v2/docs/cli/commands/.
//! Text events contain completed text parts, not deltas. tool_use is emitted after a tool
//! finishes, including recoverable tool errors. Reasoning and raw tool inputs/results stay private.

use serde_json::{json, Value};

use crate::harnessspec::{Event, Outcome, Protocol};

pub fn events(line: &str) -> Vec<Event> {
    let Ok(v) = serde_json::from_str::<Value>(line) else { return Vec::new() };
    let p = &v["part"];
    let session = || string(&v["sessionID"]).map(|id| Protocol::OpencodeStream.core_session(&id));
    match v["type"].as_str() {
        Some("step_start") if p["type"] == "step-start" && session().is_some() => {
            vec![Event::Started { session: session() }]
        }
        Some("text") if p["type"] == "text" && session().is_some() => {
            string(&p["text"]).map(|text| vec![Event::Message { text }]).unwrap_or_default()
        }
        Some("tool_use") if p["type"] == "tool" && session().is_some() => {
            vec![Event::ToolUse { activity: string(&p["tool"]) }]
        }
        Some("step_finish") if p["type"] == "step-finish" && session().is_some() => {
            let Some(reason) = string(&p["reason"]) else { return Vec::new() };
            let mut out = Vec::new();
            // Context is the input to this step, including cache reads/writes, not its output.
            if let Some(input) = p["tokens"]["input"].as_u64() {
                let read = p["tokens"]["cache"]["read"].as_u64().unwrap_or(0);
                let write = p["tokens"]["cache"]["write"].as_u64().unwrap_or(0);
                out.push(Event::Context { tokens: input.saturating_add(read).saturating_add(write) });
            }
            // Each model step ends here; a tool-calls finish is not the run's terminal result.
            if reason != "tool-calls" {
                let error = reason != "stop";
                out.push(Event::Result(Outcome {
                    error,
                    text: if error { format!("OpenCode stopped: {reason}") } else { String::new() },
                    // part.cost is per step, not a session total.
                    cost: None,
                    session: session(),
                }));
            }
            out
        }
        Some("error") => {
            let error = &v["error"];
            let Some(kind) = string(&error["type"]) else { return Vec::new() };
            let Some(message) = string(&error["message"]) else { return Vec::new() };
            let mut out = Vec::new();
            if matches!(
                kind.as_str(),
                "provider.rate-limit"
                    | "provider.quota"
                    | "provider.free-limit"
                    | "provider.budget-limit"
                    | "provider.model-budget-limit"
            ) {
                // Do not copy the optional provider response body into account state.
                out.push(Event::Limit {
                    // The common account-state reader expects rejected, not the HTTP status.
                    info: json!({"type":kind,"rateLimitType":kind,"status":"rejected","message":message,
                    "providerStatus":error["status"],"retryAfterMs":error["retryAfterMs"]}),
                });
            }
            let text = if kind == "provider.auth" {
                format!("OpenCode sign-in required (opencode auth login): {message}")
            } else {
                message
            };
            out.push(Event::Result(Outcome { error: true, text, cost: None, session: session() }));
            out
        }
        _ => Vec::new(),
    }
}

fn string(v: &Value) -> Option<String> {
    v.as_str().filter(|s| !s.is_empty()).map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(kind: &str, p: Value) -> String {
        json!({"type":kind,"timestamp":1793272273690_u64,"sessionID":"session-test","part":p}).to_string()
    }

    #[test]
    fn complete_text_and_tool_names_are_public_but_reasoning_and_tool_payloads_are_not() {
        assert_eq!(
            events(&part("step_start", json!({"type":"step-start"}))),
            vec![Event::Started { session: Some("session-test".into()) }]
        );
        assert_eq!(
            events(&part("text", json!({"type":"text","text":"first\nsecond\n"}))),
            vec![Event::Message { text: "first\nsecond\n".into() }]
        );
        for status in ["completed", "error"] {
            assert_eq!(
                events(&part(
                    "tool_use",
                    json!({"type":"tool","tool":"bash",
                "state":{"status":status,"input":{"secret":"private"},"output":"private","error":"private"}})
                )),
                vec![Event::ToolUse { activity: Some("bash".into()) }]
            );
        }
        assert!(events(&part("reasoning", json!({"type":"reasoning","text":"private"}))).is_empty());
    }

    #[test]
    fn only_a_final_step_can_end_a_run_and_step_spend_is_not_session_cost() {
        let step = |reason| {
            part(
                "step_finish",
                json!({"type":"step-finish","reason":reason,"cost":0.1,
            "tokens":{"input":20,"output":8,"reasoning":3,"cache":{"read":10,"write":5}}}),
            )
        };
        assert_eq!(events(&step("tool-calls")), vec![Event::Context { tokens: 35 }]);
        assert_eq!(
            events(&step("stop")),
            vec![
                Event::Context { tokens: 35 },
                Event::Result(Outcome {
                    error: false,
                    text: String::new(),
                    cost: None,
                    session: Some("session-test".into())
                })
            ]
        );
        for reason in ["length", "content-filter", "error", "other", "future"] {
            assert!(matches!(events(&step(reason)).last(), Some(Event::Result(o)) if o.error));
        }
    }

    #[test]
    fn structured_limits_and_auth_are_failures_without_provider_bodies() {
        for kind in [
            "provider.rate-limit",
            "provider.quota",
            "provider.free-limit",
            "provider.budget-limit",
            "provider.model-budget-limit",
            "provider.auth",
            "provider.transport",
            "unknown",
        ] {
            let line = json!({"type":"error","sessionID":"session-test","error":{
                "type":kind,"message":"Please retry","status":429,"retryAfterMs":1000,"response":{"body":"private"}}});
            let out = events(&line.to_string());
            if kind.contains("limit") || kind == "provider.quota" {
                assert!(matches!(&out[0], Event::Limit { info } if info["type"] == kind
                        && info["status"] == "rejected" && info["providerStatus"] == 429
                        && info.get("response").is_none()));
                let Event::Limit { info } = &out[0] else { unreachable!() };
                let limit = crate::limits::of_run("opencode", Some("Please retry"), Some(info), 0).unwrap();
                assert_eq!(limit.harness, "opencode");
                assert_eq!(limit.resets_at, None, "a retry delay is not an account reset time");
            } else {
                assert_eq!(out.len(), 1);
            }
            assert!(
                matches!(out.last(), Some(Event::Result(o)) if o.error && o.session.as_deref() == Some("session-test"))
            );
            if kind == "provider.auth" {
                assert!(matches!(out.last(), Some(Event::Result(o)) if o.text.contains("opencode auth login")));
            }
        }
        // Startup errors have an empty session ID in the installed CLI.
        let out = events(r#"{"type":"error","sessionID":"","error":{"type":"unknown","message":"Server failed"}}"#);
        assert!(matches!(out.as_slice(), [Event::Result(o)] if o.error && o.session.is_none()));
    }

    #[test]
    fn malformed_unknown_or_other_harness_events_do_not_fake_success() {
        for line in [
            "",
            "noise",
            "{",
            "null",
            "[]",
            r#"{"type":"step_finish"}"#,
            r#"{"type":"step_finish","sessionID":"s","part":{"type":"step-finish"}}"#,
            r#"{"type":"text","sessionID":"s","part":{"type":"text","text":4}}"#,
            r#"{"type":"error","error":{"message":"missing type"}}"#,
            r#"{"type":"result","is_error":false,"result":"another harness"}"#,
        ] {
            assert!(events(line).is_empty(), "{line}");
        }
    }

    const CAPTURES: [(&str, &str, &str, bool); 6] = [
        ("run3", include_str!("../../tests/goldens/harnesses/streams/opencode-run3.jsonl"), "hi", false),
        ("run4", include_str!("../../tests/goldens/harnesses/streams/opencode-run4.jsonl"), "hi", false),
        ("s1", include_str!("../../tests/goldens/harnesses/streams/opencode-s1.jsonl"), "OK", false),
        ("s2", include_str!("../../tests/goldens/harnesses/streams/opencode-s2.jsonl"), "walnut", false),
        (
            "e1",
            include_str!("../../tests/goldens/harnesses/streams/opencode-e1.jsonl"),
            "Model unavailable: zai-coding-plan/no-such-model",
            true,
        ),
        (
            "e2",
            include_str!("../../tests/goldens/harnesses/streams/opencode-e2.jsonl"),
            "Model unavailable: nosuchprovider/x",
            true,
        ),
    ];

    #[test]
    fn real_captures_decode_text_without_inventing_terminal_events_or_usage() {
        for (name, fixture, text, error) in CAPTURES {
            let first: Value = serde_json::from_str(fixture.lines().next().unwrap()).unwrap();
            let session = Protocol::OpencodeStream.core_session(first["sessionID"].as_str().unwrap());
            let decoded: Vec<_> = fixture.lines().flat_map(events).collect();
            let expected = if error {
                vec![Event::Result(Outcome { error: true, text: text.into(), cost: None, session: Some(session) })]
            } else {
                let mut expected = Vec::new();
                if name != "run4" {
                    expected.push(Event::Started { session: Some(session) });
                }
                expected.push(Event::Message { text: text.into() });
                expected
            };
            assert_eq!(decoded, expected, "{name}");
        }
    }

    #[test]
    fn real_captures_finish_through_the_keeper_on_a_clean_process_exit() {
        // The JSONL captures contain no process exit metadata. Replay with exit 0:
        // completed text repairs success, while explicit no-route errors still fail.
        for (name, fixture, text, error) in CAPTURES {
            let dir = std::env::temp_dir().join(format!("mb-opencode-capture-{name}-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let source = dir.join("capture.jsonl");
            std::fs::write(&source, fixture).unwrap();
            let first: Value = serde_json::from_str(fixture.lines().next().unwrap()).unwrap();
            let session = first["sessionID"].as_str().unwrap();
            let argv = vec![
                "/bin/sh".into(),
                "-c".into(),
                "cat \"$1\"".into(),
                "capture".into(),
                source.to_string_lossy().into_owned(),
                "--session".into(),
                session.into(),
            ];
            assert_eq!(super::super::keep(&dir, 1, &argv, Protocol::OpencodeStream), i32::from(error), "{name}");
            let output = std::fs::read_to_string(dir.join("run-1.json")).unwrap();
            let results: Vec<_> = output
                .lines()
                .flat_map(|line| super::super::events(Protocol::OpencodeStream, line))
                .filter_map(|e| if let Event::Result(o) = e { Some(o) } else { None })
                .collect();
            assert_eq!(
                results,
                vec![Outcome {
                    error,
                    text: text.into(),
                    cost: None,
                    session: Some(Protocol::OpencodeStream.core_session(session)),
                }],
                "{name}"
            );
            std::fs::remove_dir_all(dir).unwrap();
        }
    }
}
