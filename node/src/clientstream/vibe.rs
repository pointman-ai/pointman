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
//!
//! Vibe names its own sessions: it has no flag to start one under a given id, and core gives every agent's session
//! its own (waking.py `start_session`). So the node pairs them in the run's `--output-dir`, in the agent's home:
//! before each run, the core session it was woken for ([`woken`]); after it, the keeper pairs that with the session
//! Vibe's export names ([`keep_own`]). A resume wake resumes Vibe's session; with none kept, it starts a new one.

use std::io::Write;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::clientspec::{Event, Outcome};

/// The core session the run in this folder was woken for, for its keeper.
const WOKEN: &str = "woken-session";
/// Each core session and Vibe's own for it, `[[core, vibe], …]`, newest last.
const SESSIONS: &str = "sessions.json";
/// The pairs kept: an agent's core session changes only when it starts afresh.
const KEPT: usize = 16;

/// The run's `--output-dir`, where Vibe writes its end and the node pairs its sessions.
pub fn output_dir(argv: &[String]) -> Option<PathBuf> {
    argv.windows(2).find(|p| p[0] == "--output-dir").map(|p| PathBuf::from(&p[1])).filter(|d| d.is_absolute())
}

/// Before a run: the core session `core` it was woken for, kept for its keeper, and its `flag` (`--resume`) given
/// Vibe's own session for that one, or taken out (a new session) when no run kept one.
pub fn woken(argv: &mut Vec<String>, flag: &str, core: &str) -> Result<(), String> {
    let dir = output_dir(argv).ok_or("Vibe needs an absolute --output-dir")?;
    write_private(&dir, WOKEN, core)?;
    if let Some(i) = argv.windows(2).position(|p| p[0] == flag && p[1] == core) {
        match own_session(&dir, core) {
            Some(own) => argv[i + 1] = own,
            None => drop(argv.drain(i..i + 2)),
        }
    }
    Ok(())
}

/// After a run: Vibe's session `own`, paired with the core session the run in `dir` was woken for.
pub fn keep_own(dir: &Path, own: &str) -> Result<(), String> {
    let core = std::fs::read_to_string(dir.join(WOKEN)).unwrap_or_default();
    let core = core.trim();
    if core.is_empty() || own.is_empty() {
        return Ok(());
    }
    let mut pairs = pairs(dir);
    pairs.retain(|(c, _)| c != core);
    pairs.push((core.to_string(), own.to_string()));
    let from = pairs.len().saturating_sub(KEPT);
    write_private(dir, SESSIONS, &json!(pairs[from..]).to_string())
}

/// After a failed run that ended with no session of Vibe's: when its `error` names the session it resumed (3.1.0:
/// "Session not found: <id>"), that pair goes, so the next wake for its core session starts a new one rather than
/// failing the same way. The id decides, not Vibe's words, which a later Vibe may change; a missing key, an unknown
/// model or a network failure don't name the session, so they never lose one.
pub fn forget_lost(dir: &Path, error: &str) -> Result<(), String> {
    let core = std::fs::read_to_string(dir.join(WOKEN)).unwrap_or_default();
    let mut pairs = pairs(dir);
    let before = pairs.len();
    pairs.retain(|(c, own)| c != core.trim() || !error.contains(own.as_str()));
    if pairs.len() == before {
        return Ok(());
    }
    write_private(dir, SESSIONS, &json!(pairs).to_string())
}

/// Vibe's session for core's `core`, if a run kept one.
pub fn own_session(dir: &Path, core: &str) -> Option<String> {
    pairs(dir).into_iter().rev().find(|(c, _)| c == core).map(|(_, own)| own)
}

fn pairs(dir: &Path) -> Vec<(String, String)> {
    std::fs::read(dir.join(SESSIONS))
        .ok()
        .and_then(|b| serde_json::from_slice::<Vec<(String, String)>>(&b).ok())
        .unwrap_or_default()
}

/// `name` in `dir`, owner-only, the folder made owner-only if it isn't there.
fn write_private(dir: &Path, name: &str, text: &str) -> Result<(), String> {
    let mut folder = std::fs::DirBuilder::new();
    folder.recursive(true);
    let mut file = std::fs::OpenOptions::new();
    file.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
        folder.mode(0o700);
        file.mode(0o600);
    }
    folder.create(dir).map_err(|e| format!("Vibe's output folder: {e}"))?;
    let path = dir.join(name);
    file.open(&path).and_then(|mut f| f.write_all(text.as_bytes())).map_err(|e| format!("{}: {e}", path.display()))
}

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
        // a key Mistral refused (HTTP 401) isn't a missing one: Vibe says "Invalid API key (from env var …)"
        if error["code"] == "invalid_api_key" || message.starts_with("Invalid API key") {
            format!(
                "Mistral refused the saved API key: add a working one from Mistral Studio's API Keys page with \
                 /vibe add ({message})"
            )
        } else if message.contains("MISTRAL_API_KEY") {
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
    fn a_refused_key_says_mistral_refused_it_not_that_none_was_added() {
        // Vibe 3.1.0's answer to a key Mistral refuses (captured 5 Nov 2026): config_error, coded invalid_api_key
        let refused = export_line(&json!({"outcome":"config_error","error":{"message":
            "Invalid API key (from env var MISTRAL_API_KEY). Please check your API key and try again.",
            "code":"invalid_api_key"},"session_id":SESSION,"exit_code":1}));
        let out = events(&refused.to_string());
        let [Event::Result(Outcome { error: true, text, session, .. })] = out.as_slice() else { panic!("a failure") };
        assert!(text.starts_with("Mistral refused the saved API key"), "{text}");
        assert!(text.contains("/vibe add") && !text.contains("add a Mistral API key"), "{text}");
        assert_eq!(session.as_deref(), Some(SESSION), "a refused key's run still saved its session");
    }

    #[test]
    fn a_resume_is_of_vibes_own_session_for_cores_and_none_kept_is_a_new_one() {
        let dir = std::env::temp_dir().join(format!("pointman-vibe-sessions-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let out = dir.join("run").to_string_lossy().into_owned();
        let core = "03f34556-0441-5571-bee2-32bf433ad907";
        let argv = |session: &[&str]| -> Vec<String> {
            ["vibe", "-p", "Hi.", "--output-dir", out.as_str(), "--trust"]
                .iter()
                .chain(session)
                .chain(&["--agent", "auto-approve"])
                .map(|s| s.to_string())
                .collect()
        };
        // a resume of core's session with nothing kept for it: Vibe starts a new one, and the run says which it's for
        let mut first = argv(&["--resume", core]);
        woken(&mut first, "--resume", core).unwrap();
        assert_eq!(first, argv(&[]));
        assert_eq!(std::fs::read_to_string(dir.join("run/woken-session")).unwrap(), core);
        keep_own(&dir.join("run"), SESSION).unwrap();
        // the next resumes Vibe's own
        let mut second = argv(&["--resume", core]);
        woken(&mut second, "--resume", core).unwrap();
        assert_eq!(second, argv(&["--resume", SESSION]));
        // a new core session is a new Vibe one; its pair takes its place beside the old
        let mut fresh = argv(&[]);
        woken(&mut fresh, "--resume", "a2b2c3d4-0000-5000-8000-000000000001").unwrap();
        assert_eq!(fresh, argv(&[]));
        keep_own(&dir.join("run"), "bff20bc9-fcb6-1c4a-246b-28d652f28a1b").unwrap();
        assert_eq!(own_session(&dir.join("run"), core).as_deref(), Some(SESSION));
        assert_eq!(
            own_session(&dir.join("run"), "a2b2c3d4-0000-5000-8000-000000000001").as_deref(),
            Some("bff20bc9-fcb6-1c4a-246b-28d652f28a1b")
        );
        // a failed resume whose error doesn't name the session (a missing key, an unknown model) keeps its pair
        woken(&mut argv(&["--resume", core]), "--resume", core).unwrap();
        forget_lost(&dir.join("run"), "Missing MISTRAL_API_KEY environment variable for mistral provider").unwrap();
        forget_lost(&dir.join("run"), "Model 'nope' not found").unwrap();
        assert_eq!(own_session(&dir.join("run"), core).as_deref(), Some(SESSION));
        // Vibe lost the session since, however it words it: its pair goes, the other stays, and the next resume of
        // it is a new session
        forget_lost(&dir.join("run"), &format!("Could not load session {SESSION}")).unwrap();
        assert!(own_session(&dir.join("run"), core).is_none());
        assert!(own_session(&dir.join("run"), "a2b2c3d4-0000-5000-8000-000000000001").is_some());
        let mut after = argv(&["--resume", core]);
        woken(&mut after, "--resume", core).unwrap();
        assert_eq!(after, argv(&[]));
        // only the newest are kept
        for n in 0..20 {
            woken(&mut argv(&[]), "--resume", &format!("core-{n}")).unwrap();
            keep_own(&dir.join("run"), &format!("vibe-{n}")).unwrap();
        }
        assert_eq!(pairs(&dir.join("run")).len(), KEPT);
        assert_eq!(own_session(&dir.join("run"), "core-19").as_deref(), Some("vibe-19"));
        assert!(own_session(&dir.join("run"), core).is_none());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |p: &str| std::fs::metadata(dir.join(p)).unwrap().permissions().mode() & 0o777;
            assert_eq!((mode("run"), mode("run/sessions.json"), mode("run/woken-session")), (0o700, 0o600, 0o600));
        }
        assert!(woken(&mut vec!["vibe".into(), "--output-dir".into(), "run".into()], "--resume", core).is_err());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn an_export_without_an_outcome_is_no_end() {
        assert!(events(&export_line(&json!({"session_id":SESSION,"exit_code":0})).to_string()).is_empty());
        assert!(events(r#"{"type":"vibe.export","outcome":""}"#).is_empty());
    }
}
