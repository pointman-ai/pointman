//! Antigravity CLI's `agy -p … --output-format stream-json`: one `{"event": <type>, <type>: {…}}` per line.
//!
//! From antigravity.google/docs/cli/headless (read 2026-11-23), checked against agy 1.5.14's own runs: `init` once, with `conversation_id` beside `event`;
//! `step_update`s (`step_type` `user_input`, `agent_response` with `text_delta`, `tool` with `tool_name`, `checkpoint`,
//! and others later); then `result`, the `--output-format json` envelope: `conversation_id`, `status` (`SUCCESS`,
//! `ERROR`, `CANCELED`, `INTERRUPTED`…), `response` (this turn's text), `error` (a string) and `usage` (tokens, no
//! cost). Its conversation id can't be chosen, so the node pairs it with core's (sessions.rs).

use serde_json::Value;

use crate::harnessspec::{Event, Outcome};

/// Its words for an account's quota or credits running out, or a rate limit: Google's own status names included.
const LIMIT: [&str; 6] =
    ["resource_exhausted", "quota", "credits balance is too low", "rate limit", "too many requests", "usage limit"];

pub fn events(line: &str) -> Vec<Event> {
    let Ok(v) = serde_json::from_str::<Value>(line) else { return Vec::new() };
    let Some(kind) = v["event"].as_str() else { return Vec::new() };
    // its payload is under its own name; a flat line is read as it is
    let body = if v[kind].is_object() { &v[kind] } else { &v };
    let string = |v: &Value, key: &str| v[key].as_str().filter(|s| !s.is_empty()).map(str::to_owned);
    let session = string(body, "conversation_id").or_else(|| string(&v, "conversation_id"));
    match kind {
        "init" => vec![Event::Started { session }],
        "step_update" => match body["step_type"].as_str() {
            Some("agent_response") => {
                string(body, "text_delta").map(|text| vec![Event::Message { text }]).unwrap_or_default()
            }
            // a tool's step comes as it starts and again when it's done: said once
            Some("tool") if body["state"] != "DONE" => vec![Event::ToolUse {
                activity: string(body, "tool_name").or_else(|| string(&body["tool_info"], "name")),
            }],
            // its own input, checkpoints and kinds it adds later say nothing to show
            _ => Vec::new(),
        },
        "result" => {
            let Some(status) = body["status"].as_str() else { return Vec::new() };
            let error = status != "SUCCESS" || string(body, "error").is_some();
            let text = if error {
                string(body, "error").unwrap_or_else(|| format!("Antigravity stopped: {}", status.to_lowercase()))
            } else {
                string(body, "response").unwrap_or_default()
            };
            let lower = text.to_ascii_lowercase();
            let mut out = Vec::new();
            if error && LIMIT.iter().any(|w| lower.contains(w)) {
                out.push(Event::Limit { info: body.clone() });
            }
            out.push(Event::Result(Outcome { error, text, cost: None, session }));
            out
        }
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_turn_starts_says_uses_a_tool_and_ends_with_its_conversation() {
        let lines = [
            r#"{"event":"init","conversation_id":"c3b6","init":{"cwd":"/w","tools":["run_command"],"permission_mode":"request-review"}}"#,
            r#"{"event":"step_update","step_update":{"conversation_id":"c3b6","step_index":0,"state":"DONE","step_type":"user_input"}}"#,
            r#"{"event":"step_update","step_update":{"conversation_id":"c3b6","step_index":2,"state":"ACTIVE","step_type":"tool","tool_name":"call_mcp_tool","tool_info":{"name":"call_mcp_tool","parameters":{"Arguments":{},"ServerName":"probe","ToolName":"secret_word"}}}}"#,
            r#"{"event":"step_update","step_update":{"conversation_id":"c3b6","step_index":2,"state":"DONE","step_type":"tool","tool_name":"call_mcp_tool","duration_seconds":0.025783,"tool_info":{"name":"call_mcp_tool","parameters":{"Arguments":{},"ServerName":"probe","ToolName":"secret_word"},"output":"kestrel"}}}"#,
            r#"{"event":"step_update","step_update":{"conversation_id":"c3b6","step_index":3,"state":"DONE","step_type":"system_message","duration_seconds":0.000006}}"#,
            r#"{"event":"step_update","step_update":{"conversation_id":"c3b6","step_index":4,"state":"ACTIVE","step_type":"agent_response","text_delta":"Hel"}}"#,
            r#"{"event":"step_update","step_update":{"conversation_id":"c3b6","step_index":4,"state":"DONE","step_type":"agent_response","text_delta":"lo.","duration_seconds":3.1,"usage":{"input_tokens":2310,"output_tokens":106,"thinking_tokens":95,"cache_read_tokens":7438,"total_tokens":2416}}}"#,
            r#"{"event":"result","result":{"conversation_id":"c3b6","status":"SUCCESS","response":"Hello.","duration_seconds":12.5,"num_turns":1,"usage":{"input_tokens":13814,"output_tokens":590,"thinking_tokens":505,"cache_read_tokens":14344,"total_tokens":14404}}}"#,
        ];
        let decoded: Vec<_> = lines.iter().flat_map(|l| events(l)).collect();
        assert_eq!(
            decoded,
            vec![
                Event::Started { session: Some("c3b6".into()) },
                Event::ToolUse { activity: Some("call_mcp_tool".into()) },
                Event::Message { text: "Hel".into() },
                Event::Message { text: "lo.".into() },
                Event::Result(Outcome {
                    error: false,
                    text: "Hello.".into(),
                    cost: None,
                    session: Some("c3b6".into())
                }),
            ]
        );
    }

    #[test]
    fn failures_keep_their_words_and_a_quota_is_a_limit() {
        let bad = r#"{"event":"result","result":{"conversation_id":"","status":"ERROR","response":"","error":"invalid model selection: x","num_turns":0}}"#;
        assert!(
            matches!(&events(bad)[..], [Event::Result(o)] if o.error && o.text.contains("invalid model") && o.session.is_none())
        );
        let quota = r#"{"event":"result","result":{"conversation_id":"c1","status":"ERROR","error":"Your AI credits balance is too low to continue."}}"#;
        assert!(matches!(&events(quota)[..], [Event::Limit { .. }, Event::Result(o)] if o.error));
        for status in ["CANCELED", "INTERRUPTED", "INVALID", "FUTURE"] {
            let line = format!(r#"{{"event":"result","result":{{"conversation_id":"c1","status":"{status}"}}}}"#);
            assert!(
                matches!(&events(&line)[..], [Event::Result(o)] if o.error && o.text.contains(&status.to_lowercase()))
            );
        }
    }

    #[test]
    fn other_lines_and_shapes_never_fake_an_end() {
        for line in [
            "",
            "noise",
            "{",
            "null",
            r#"{"event":"result","result":{"response":"no status"}}"#,
            r#"{"event":"step_update","step_update":{"step_type":"agent_response","text_delta":4}}"#,
            r#"{"event":"future"}"#,
            r#"{"type":"result","is_error":false,"result":"Claude shape"}"#,
        ] {
            assert!(events(line).is_empty(), "{line}");
        }
    }
}
