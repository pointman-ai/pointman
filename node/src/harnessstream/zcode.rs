//! ZCode's `--output-format stream-json` (not app-server framing).
//! Sources: zai-org/ZCode apps/zcode-cli/packages/bootstrap/src/zcode-protocol/session-mapper.ts,
//! packages/shared/src/zcode-protocol/index.ts, and cli/src/prompt-command.ts (read 2026-10-28).
//! Fixtures below follow those schemas; they are not an authenticated model capture.

use serde_json::Value;

use crate::harnessspec::{Event, Outcome};

pub fn events(line: &str) -> Vec<Event> {
    let Ok(v) = serde_json::from_str::<Value>(line) else { return Vec::new() };
    let p = &v["payload"];
    let session = || string(&v["sessionId"]);
    match v["type"].as_str().unwrap_or_default() {
        "session.created" | "session.resumed" => vec![Event::Started { session: session() }],
        // Complete turn text is authoritative. Streaming deltas, message.upserted (which also
        // carries user/system messages), and the final summary must not duplicate it.
        "turn.completed" => {
            let mut out = Vec::new();
            if let Some(text) = string(&p["response"]) {
                out.push(Event::Message { text });
            }
            if let Some(kind) = p["resultType"].as_str().filter(|s| *s != "success") {
                out.push(Event::Result(Outcome {
                    error: true,
                    text: format!("ZCode turn ended: {kind}"),
                    cost: None,
                    session: session(),
                }));
            }
            out
        }
        "tool.updated" if matches!(p["kind"].as_str(), Some("scheduled" | "started")) => {
            vec![Event::ToolUse { activity: string(&p["description"]).or_else(|| string(&p["toolName"])) }]
        }
        "turn.failed" => {
            let error = &p["error"];
            let mut out = Vec::new();
            if is_limit(error) {
                out.push(Event::Limit { info: error.clone() });
            }
            out.push(Event::Result(Outcome {
                error: true,
                text: string(&error["message"]).unwrap_or_else(|| "ZCode turn failed".into()),
                cost: None,
                session: session(),
            }));
            out
        }
        "result" => {
            // The CLI summary does not carry an is_error flag or dollar cost. Require its
            // actual shape; `{type:result}` alone must never count as a successful run.
            let (Some(text), Some(session)) = (v["response"].as_str(), session()) else { return Vec::new() };
            vec![Event::Result(Outcome { error: false, text: text.into(), cost: None, session: Some(session) })]
        }
        _ => Vec::new(),
    }
}

fn string(v: &Value) -> Option<String> {
    v.as_str().filter(|s| !s.is_empty()).map(str::to_owned)
}

fn is_limit(error: &Value) -> bool {
    // Only structured failure fields; do not infer limits from assistant prose or tool output.
    // See docs/bigmodel-business-error-retry.md and start-plan-provider-business-errors.md.
    matches!(error["type"].as_str(), Some("model_rate_limited"))
        || matches!(
            error["code"].as_str(),
            Some("1005" | "1302" | "1303" | "1304" | "1305" | "1308" | "1310" | "1313" | "3008" | "3009" | "3010")
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn event(kind: &str, payload: Value) -> String {
        json!({"type":kind,"eventId":"evt-1","sessionId":"session-test","seq":1,
            "timestamp":1793203200000_u64,"traceId":"trace-test","turnId":"turn-test","payload":payload})
        .to_string()
    }

    #[test]
    fn starts_and_resumes_from_the_envelope() {
        for kind in ["session.created", "session.resumed"] {
            assert_eq!(events(&event(kind, json!({}))), vec![Event::Started { session: Some("session-test".into()) }]);
        }
    }

    #[test]
    fn completed_text_and_summary_keep_newlines_and_session() {
        let text = "first\nwith a newline";
        assert_eq!(
            events(&event(
                "turn.completed",
                json!({"response":text,"tokenCount":12,
            "toolCallCount":0,"duration":1,"resultType":"success"})
            )),
            vec![Event::Message { text: text.into() }]
        );
        assert_eq!(
            events(
                &json!({"type":"result","sessionId":"session-test","traceId":"trace-test",
            "response":text,"eventCount":2,"projection":{"status":"idle","turnCount":1,"totalTokenCount":12}})
                .to_string()
            ),
            vec![Event::Result(Outcome {
                error: false,
                text: text.into(),
                cost: None,
                session: Some("session-test".into())
            })]
        );
    }

    #[test]
    fn tool_activity_has_no_raw_input_or_result() {
        assert_eq!(
            events(&event(
                "tool.updated",
                json!({"kind":"started","toolName":"Bash","toolCallId":"call-1","startedAt":123})
            )),
            vec![Event::ToolUse { activity: Some("Bash".into()) }]
        );
        for kind in ["progress", "result", "error", "batch"] {
            assert!(events(&event("tool.updated", json!({"kind":kind}))).is_empty());
        }
    }

    #[test]
    fn failure_is_not_success_and_preserves_structured_limits() {
        let error = json!({"type":"model_rate_limited","code":"1303","message":"Too many requests","retryable":true});
        let out = events(&event("turn.failed", json!({"error":error,"turnPhase":"model"})));
        assert_eq!(out[0], Event::Limit { info: error });
        assert!(matches!(&out[1], Event::Result(Outcome { error:true,session:Some(s),.. }) if s == "session-test"));
        let ordinary = events(&event(
            "turn.failed",
            json!({"error":{"type":"network_error","message":"Disconnected"},"turnPhase":"model"}),
        ));
        assert_eq!(ordinary.len(), 1);
        for kind in
            ["cancelled", "error_max_turns", "error_max_budget", "error_during_execution", "error_max_tool_calls"]
        {
            assert!(events(&event("turn.completed", json!({"response":"","resultType":kind})))
                .iter()
                .any(|e| matches!(e, Event::Result(Outcome { error: true, .. }))));
        }
    }

    #[test]
    fn ignores_noise_private_text_and_malformed_summaries() {
        for line in [
            "",
            "not json",
            "{",
            "null",
            "[]",
            r#"{"type":"result"}"#,
            r#"{"type":"result","response":"ok","sessionId":5}"#,
        ] {
            assert!(events(line).is_empty(), "{line}");
        }
        for (kind, payload) in [
            ("model.streaming", json!({"kind":"reasoning_delta","delta":"private"})),
            ("model.streaming", json!({"kind":"text_delta","delta":"duplicate"})),
            ("message.upserted", json!({"content":"user prompt"})),
            ("session.updated", json!({"unknown":"future event"})),
        ] {
            assert!(events(&event(kind, payload)).is_empty());
        }
    }
}
