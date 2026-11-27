//! Grok's native `--output-format streaming-json`, not `streaming-messages-json`.
//!
//! Verified against xai-org/grok-build's headless/reducer/acp.rs and headless guide,
//! read 2026-10-29. Text is incremental; the keeper must concatenate Message.text
//! verbatim and fill an empty successful Outcome.text with that buffer. No init is
//! emitted; sessionId appears on end. Unknown lines remain in the raw log.

use serde_json::Value;

use crate::harnessspec::{Event, Outcome};

pub fn events(line: &str) -> Vec<Event> {
    let Ok(v) = serde_json::from_str::<Value>(line) else { return Vec::new() };
    let string = |key: &str| v[key].as_str().filter(|s| !s.is_empty()).map(str::to_owned);
    match v["type"].as_str() {
        Some("text") => string("data").map(|text| vec![Event::Message { text }]).unwrap_or_default(),
        Some("tool_call") => vec![Event::ToolUse { activity: string("title").or_else(|| string("toolName")) }],
        // Updates carry output, not necessarily a human title. Never promote rawOutput.
        Some("tool_call_update") => vec![Event::ToolUse { activity: None }],
        Some("end") => {
            // A malformed/future terminal shape must not silently report success.
            let Some(reason) = string("stopReason") else { return Vec::new() };
            let Some(session) = string("sessionId") else { return Vec::new() };
            let error = reason != "end_turn" || string("structuredOutputError").is_some();
            let text = string("structuredOutputError").unwrap_or_else(|| {
                if error {
                    format!("Grok stopped: {reason}")
                } else {
                    String::new()
                }
            });
            vec![
                Event::Started { session: Some(session.clone()) },
                Event::Result(Outcome { error, text, cost: cost(&v), session: Some(session) }),
            ]
        }
        Some("error") => {
            let text = string("message").unwrap_or_else(|| "Grok reported an error".into());
            let mut out = Vec::new();
            // No fabricated account windows: pass the actual error as limit info.
            let lower = text.to_ascii_lowercase();
            if ["rate limit", "rate_limit", "too many requests", "quota exceeded", "usage limit"]
                .iter()
                .any(|word| lower.contains(word))
            {
                out.push(Event::Limit { info: v.clone() });
            }
            out.push(Event::Result(Outcome { error: true, text, cost: cost(&v), session: None }));
            out
        }
        // thought is private reasoning, usage is per-response spend (not context
        // size), max_turns_reached is a marker; the terminal end/error follows.
        _ => Vec::new(),
    }
}

fn cost(v: &Value) -> Option<f64> {
    if v["cost_is_partial"] == true || v["usage_is_incomplete"] == true {
        None
    } else {
        v["total_cost_usd"].as_f64().filter(|n| n.is_finite() && *n >= 0.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_fixture_preserves_chunks_tools_and_terminal_metadata() {
        let lines = include_str!("../../tests/goldens/harnesses/streams/grok-native.jsonl");
        let decoded: Vec<_> = lines.lines().flat_map(events).collect();
        assert_eq!(decoded.len(), 6);
        assert_eq!(decoded[0], Event::ToolUse { activity: Some("Read source".into()) });
        assert_eq!(decoded[1], Event::ToolUse { activity: None });
        assert_eq!(decoded[2], Event::Message { text: "Hello".into() });
        assert_eq!(decoded[3], Event::Message { text: " world.\n".into() });
        assert_eq!(decoded[4], Event::Started { session: Some("11111111-2222-4333-8444-555555555555".into()) });
        assert_eq!(
            decoded[5],
            Event::Result(Outcome {
                error: false,
                text: String::new(),
                cost: Some(0.0123),
                session: Some("11111111-2222-4333-8444-555555555555".into()),
            })
        );
    }

    #[test]
    fn account_limit_keeps_original_error_and_is_terminal() {
        let decoded = events(r#"{"type":"error","message":"Rate limit exceeded; retry later"}"#);
        assert!(matches!(&decoded[0], Event::Limit { info } if info["message"] == "Rate limit exceeded; retry later"));
        assert!(matches!(&decoded[1], Event::Result(o) if o.error && o.cost.is_none()));
        assert_eq!(events(r#"{"type":"error","message":"Not signed in"}"#).len(), 1);
    }

    #[test]
    fn truncation_refusal_cancellation_and_unknown_reasons_are_failures() {
        for reason in ["max_tokens", "max_turn_requests", "refusal", "cancelled", "future_reason"] {
            let v = serde_json::json!({"type":"end", "stopReason":reason, "sessionId":"saved"});
            assert!(matches!(&events(&v.to_string())[1], Event::Result(o) if o.error && o.text.contains(reason)));
        }
    }

    #[test]
    fn missing_and_partial_cost_are_unknown() {
        for extra in
            ["", ",\"cost_is_partial\":true,\"total_cost_usd\":1", ",\"usage_is_incomplete\":true,\"total_cost_usd\":1"]
        {
            let line = format!(r#"{{"type":"end","stopReason":"end_turn","sessionId":"saved"{extra}}}"#);
            assert!(matches!(&events(&line)[1], Event::Result(o) if o.cost.is_none()));
        }
    }

    #[test]
    fn malformed_future_and_other_protocol_lines_do_not_fake_success() {
        for line in [
            "",
            "noise",
            "{",
            "null",
            "[]",
            r#"{"type":"text","data":4}"#,
            r#"{"type":"end"}"#,
            r#"{"type":"end","stopReason":"end_turn"}"#,
            r#"{"type":"thought","data":"private"}"#,
            r#"{"type":"usage","usage":{"output_tokens":1}}"#,
            r#"{"type":"max_turns_reached"}"#,
            r#"{"type":"future"}"#,
            r#"{"type":"result","is_error":false,"result":"Claude shape"}"#,
        ] {
            assert!(events(line).is_empty(), "{line}");
        }
    }

    #[test]
    fn structured_output_failure_is_not_a_successful_end() {
        let v =
            r#"{"type":"end","stopReason":"end_turn","sessionId":"saved","structuredOutputError":"invalid output"}"#;
        assert!(matches!(&events(v)[1], Event::Result(o) if o.error && o.text == "invalid output"));
    }
}
