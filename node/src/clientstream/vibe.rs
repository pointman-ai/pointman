//! Mistral Vibe's headless `--output streaming` (vibe 3.x): one journal entry per line, each with its `sessionId`.
//!
//! Sampled from mistral-vibe 3.1.0 on mac-m4 (5 Nov 2026: a new turn, a resumed turn with a bash call, a missing key,
//! an unknown model and an unknown agent). The stream has no end event: Vibe writes its end to `export.json` in
//! `--output-dir` on every exit (outcome, error, session, cost), and the keeper adds that as one `vibe.export` line
//! after the process exits. Only the fields below are kept from it: the file also holds Vibe's effective config,
//! MCP headers included, which never goes into a run's log.
//!
//! Outcomes in vibe-rs 3.1.0: finished, usage_error, config_error, infrastructure_failure, turn_limit, token_limit,
//! price_limit, deadline, terminated. Error codes are gRPC's words (`resource_exhausted` for a provider's limit).

use serde_json::{json, Value};

use crate::clientspec::{Event, Outcome};

/// The keeper's line for an `export.json`: its end and nothing else.
pub fn export_line(export: &Value) -> Value {
    let field = |key: &str| export.get(key).cloned().unwrap_or(Value::Null);
    json!({
        "type": "vibe.export",
        "outcome": field("outcome"),
        "stop_reason": field("stop_reason"),
        "error": field("error"),
        "session_id": field("session_id"),
        "cost_usd": field("cost_usd"),
        "exit_code": field("exit_code"),
    })
}

pub fn events(line: &str) -> Vec<Event> {
    let Ok(v) = serde_json::from_str::<Value>(line) else { return Vec::new() };
    match (v["type"].as_str().unwrap_or_default(), v["role"].as_str()) {
        ("message", Some("user")) if v["source"] == "turn_start" => {
            vec![Event::Started { session: string(&v["sessionId"]) }]
        }
        ("message", Some("assistant")) if v["generationStatus"] == "completed" => {
            let text: String = v["content"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|c| c["type"] == "text")
                .filter_map(|c| c["text"].as_str())
                .collect();
            if text.trim().is_empty() {
                return Vec::new();
            }
            // Messages before and after a tool call are separate lines: keep them apart.
            let text = if text.ends_with('\n') { text } else { format!("{text}\n") };
            vec![Event::Message { text }]
        }
        // A tool call, by its tool's name: never its input or output.
        ("effect", _) => {
            vec![Event::ToolUse { activity: string(&v["detail"]["toolName"]).or_else(|| string(&v["title"])) }]
        }
        ("vibe.export", _) => export(&v),
        // reasoning is private; callback is an approval Vibe asks for (headless skips it); unknown lines stay in the log
        _ => Vec::new(),
    }
}

/// The run's end from its `vibe.export` line. A shape it doesn't know is no end at all, never a success.
fn export(v: &Value) -> Vec<Event> {
    let Some(outcome) = v["outcome"].as_str().filter(|s| !s.is_empty()) else { return Vec::new() };
    let session = string(&v["session_id"]);
    let error = &v["error"];
    let stop = string(&v["stop_reason"]);
    let failed = outcome != "finished" || !error.is_null() || v["exit_code"].as_i64() != Some(0) || stop.is_some();
    let mut out = Vec::new();
    if error["code"] == "resource_exhausted" {
        out.push(Event::Limit { info: error.clone() });
    }
    let text = if !failed {
        String::new()
    } else if let Some(message) = string(&error["message"]) {
        if message.contains("MISTRAL_API_KEY") {
            format!("{message}: add a Mistral API key with /vibe add")
        } else {
            message
        }
    } else if let Some(stop) = stop {
        format!("Vibe stopped: {stop}")
    } else {
        format!("Vibe ended: {outcome}")
    };
    let cost = if failed { None } else { v["cost_usd"].as_f64() };
    out.push(Event::Result(Outcome { error: failed, text, cost, session }));
    out
}

fn string(v: &Value) -> Option<String> {
    v.as_str().filter(|s| !s.is_empty()).map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SESSION: &str = "d6b3268a-9bcc-754f-d11e-5cac6d663ca2";

    fn entry(fields: Value) -> String {
        let mut v = json!({"id":"x","sessionId":SESSION,"turnId":"turn-1","generationStatus":"completed"});
        v.as_object_mut().unwrap().extend(fields.as_object().unwrap().clone());
        v.to_string()
    }

    #[test]
    fn a_turn_starts_with_its_session_and_says_its_messages_apart() {
        let user = entry(json!({"type":"message","role":"user","source":"turn_start",
            "content":[{"type":"text","text":"Remember walnut."}]}));
        assert_eq!(events(&user), vec![Event::Started { session: Some(SESSION.into()) }]);
        let said = entry(json!({"type":"message","role":"assistant","source":"harness",
            "content":[{"type":"text","text":"OK"}]}));
        assert_eq!(events(&said), vec![Event::Message { text: "OK\n".into() }]);
        let kept = entry(json!({"type":"message","role":"assistant","content":[{"type":"text","text":"walnut\n"}]}));
        assert_eq!(events(&kept), vec![Event::Message { text: "walnut\n".into() }]);
    }

    #[test]
    fn reasoning_approvals_unfinished_and_unknown_lines_say_nothing() {
        for line in [
            entry(json!({"type":"reasoning","text":"private thoughts"})),
            entry(json!({"type":"callback","detail":{"toolName":"file_system.bash"}})),
            entry(json!({"type":"message","role":"assistant","generationStatus":"streaming",
                "content":[{"type":"text","text":"half"}]})),
            entry(json!({"type":"message","role":"assistant","content":[{"type":"text","text":"  "}]})),
            entry(json!({"type":"future","text":"unknown"})),
            "not json".into(),
            String::new(),
        ] {
            assert!(events(&line).is_empty(), "{line}");
        }
    }

    #[test]
    fn a_tool_call_is_its_tool_never_its_input_or_output() {
        let effect = entry(json!({"type":"effect","title":"file_system.bash",
            "detail":{"toolName":"file_system.bash","input":{"command":"echo secret"}},
            "state":{"status":"completed","outputText":"secret\n"}}));
        assert_eq!(events(&effect), vec![Event::ToolUse { activity: Some("file_system.bash".into()) }]);
    }

    #[test]
    fn export_finished_is_a_success_with_its_cost_and_session() {
        let line = export_line(&json!({"outcome":"finished","stop_reason":null,"error":null,"session_id":SESSION,
            "cost_usd":0.0079,"exit_code":0,"config":{"mcp_servers":[{"auth":{"headers":{"Authorization":"Bearer t"}}}]}}));
        assert!(!line.to_string().contains("Bearer"), "the effective config never reaches the log");
        assert_eq!(
            events(&line.to_string()),
            vec![Event::Result(Outcome {
                error: false,
                text: String::new(),
                cost: Some(0.0079),
                session: Some(SESSION.into())
            })]
        );
    }

    #[test]
    fn export_errors_fail_with_their_words_and_a_limit_is_a_limit() {
        let missing = export_line(&json!({"outcome":"config_error","error":{"message":
            "Missing MISTRAL_API_KEY environment variable for mistral provider","code":null},"session_id":null,"exit_code":1}));
        assert!(matches!(events(&missing.to_string()).as_slice(),
            [Event::Result(Outcome { error: true, text, .. })] if text.contains("/vibe add")));
        let limit = json!({"message":"Rate limit exceeded","code":"resource_exhausted"});
        let out = events(
            &export_line(&json!({"outcome":"infrastructure_failure","error":limit,"session_id":SESSION,"exit_code":1}))
                .to_string(),
        );
        assert_eq!(out[0], Event::Limit { info: limit });
        assert!(
            matches!(&out[1], Event::Result(Outcome { error: true, text, session: Some(_), .. }) if text == "Rate limit exceeded")
        );
        for (outcome, stop, exit) in [
            ("turn_limit", None, 0),
            ("deadline", None, 3),
            ("terminated", None, 0),
            ("finished", Some("length"), 0),
            ("finished", None, 1),
        ] {
            let out = events(
                &export_line(
                    &json!({"outcome":outcome,"stop_reason":stop,"error":null,"session_id":SESSION,"exit_code":exit}),
                )
                .to_string(),
            );
            assert!(matches!(out.as_slice(), [Event::Result(Outcome { error: true, cost: None, .. })]), "{outcome}");
        }
    }

    #[test]
    fn an_export_without_an_outcome_is_no_end() {
        assert!(events(&export_line(&json!({"session_id":SESSION,"exit_code":0})).to_string()).is_empty());
        assert!(events(r#"{"type":"vibe.export","outcome":""}"#).is_empty());
    }
}
