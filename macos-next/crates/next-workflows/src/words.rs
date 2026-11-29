//! The words a workflow, a run or a value is shown in, as the SwiftUI app has them (ios/MessageBoard/Support/
//! Workflows.swift, WorkflowEditor.swift's WorkflowList). Nothing here draws.

use next_board::pb::{WorkflowTriggerKind, workflow_run::State};
use next_board::{Workflow, iso};
use serde_json::Value;

/// each step's line at most (core's STEP_SHOWN): past it, cut and marked
pub const STEP_SHOWN: usize = 200;

/// A name as the apps show it: on one line, and every `@` followed by a word joiner, so a name an agent wrote can't
/// look like it mentions anyone or add a line of its own.
pub fn name(text: &str) -> String {
    one_line(text).replace('@', "@\u{2060}")
}

/// A step's line: one line, its `@`s broken, and cut at 200 characters.
pub fn step_line(text: &str) -> String {
    cut(&name(text), STEP_SHOWN)
}

/// At most `n` characters: past that, the first n-1 and "… (cut short)".
pub fn cut(text: &str, n: usize) -> String {
    if text.chars().count() <= n { text.to_string() } else { text.chars().take(n - 1).collect::<String>() + "… (cut short)" }
}

/// Whitespace and line breaks collapsed to single spaces.
pub fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn trigger(w: &Workflow) -> Option<WorkflowTriggerKind> {
    w.trigger.as_known().filter(|k| *k != WorkflowTriggerKind::WORKFLOW_TRIGGER_KIND_UNSPECIFIED)
}

/// A trigger's kind in words.
pub fn trigger_name(kind: Option<WorkflowTriggerKind>) -> &'static str {
    use WorkflowTriggerKind as K;
    match kind {
        Some(K::WORKFLOW_TRIGGER_KIND_WEBHOOK) => "Webhook",
        Some(K::WORKFLOW_TRIGGER_KIND_CANARY) => "Canary",
        Some(K::WORKFLOW_TRIGGER_KIND_SCHEDULE) => "Schedule",
        Some(K::WORKFLOW_TRIGGER_KIND_EVENT) => "Board event",
        Some(K::WORKFLOW_TRIGGER_KIND_MANUAL) => "Started by hand",
        _ => "No trigger",
    }
}

/// A trigger's SF Symbol (Workflows.swift:51-59 `triggerSymbol`).
pub fn trigger_symbol(kind: Option<WorkflowTriggerKind>) -> &'static str {
    use WorkflowTriggerKind as K;
    match kind {
        Some(K::WORKFLOW_TRIGGER_KIND_WEBHOOK) => "arrow.down.forward.circle",
        Some(K::WORKFLOW_TRIGGER_KIND_CANARY) => "bird",
        Some(K::WORKFLOW_TRIGGER_KIND_SCHEDULE) => "clock",
        Some(K::WORKFLOW_TRIGGER_KIND_EVENT) => "sparkle",
        _ => "circle.dashed",
    }
}

/// A node's SF Symbol (WorkflowGraphView.swift:29-41 `nodeSymbol`, Workflows.swift:79-90 `stepSymbol`).
pub fn node_symbol(kind: &str) -> &'static str {
    match kind.strip_prefix("trigger.") {
        Some("webhook") => "arrow.down.forward.circle",
        Some("canary") => "bird",
        Some("schedule") => "clock",
        Some("event") => "sparkle",
        Some(_) => "circle.dashed",
        None => match kind {
            "if" => "arrow.triangle.branch",
            "join" => "arrow.triangle.merge",
            "foreach" => "repeat",
            "call" => "terminal",
            "field" => "text.magnifyingglass",
            "const" => "number",
            "template" => "text.badge.plus",
            "post" => "text.bubble",
            "wake" => "sparkle",
            "panel" => "rectangle.on.rectangle",
            "needs_you" => "flag",
            "ask" => "questionmark.bubble",
            "wait" => "hourglass",
            "stop" => "stop.circle",
            _ => "circle",
        },
    }
}

/// A trigger node's kind (`trigger.schedule`) in words.
fn trigger_word(kind: &str) -> &'static str {
    match kind {
        "webhook" => "Webhook",
        "canary" => "Canary",
        "schedule" => "Schedule",
        "event" => "Board event",
        "manual" => "Started by hand",
        _ => "Trigger",
    }
}

/// A node's kind in words: the trigger's, the step's, or the graph's own.
pub fn node_name(kind: &str) -> String {
    if let Some(t) = kind.strip_prefix("trigger.") {
        return trigger_word(t).into();
    }
    match kind {
        "post" => "Post",
        "wake" => "Wake an agent",
        "panel" => "Open a panel",
        "needs_you" => "Needs you",
        "ask" => "Ask",
        "wait" => "Wait",
        "stop" => "Stop",
        "call" => "Run a command",
        "run" => "Run a script",
        "if" => "If",
        "join" => "Join",
        "foreach" => "For each",
        "field" => "Field",
        "const" => "Value",
        "template" => "Template",
        other => return other.to_string(),
    }
    .into()
}

pub fn state(s: Option<State>) -> &'static str {
    match s {
        Some(State::STATE_QUEUED) => "Queued",
        Some(State::STATE_RUNNING) => "Running",
        Some(State::STATE_WAITING) => "Waiting",
        Some(State::STATE_DONE) => "Done",
        Some(State::STATE_FAILED) => "Failed",
        _ => "Never run",
    }
}

/// "just now", "14 min ago", "3 h ago", "2 days ago"
pub fn ago(at: i64, now: i64) -> String {
    let d = (now - at).max(0);
    match d {
        0..60 => "just now".into(),
        60..3600 => format!("{} min ago", d / 60),
        3600..86_400 => format!("{} h ago", d / 3600),
        _ if d < 2 * 86_400 => "yesterday".into(),
        _ => format!("{} days ago", d / 86_400),
    }
}

const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/// "22:00" today (UTC, as the fixtures are), else "6 Nov 22:00".
pub fn when(at: i64, now: i64) -> String {
    let t = iso(at);
    let hm = &t[11..16];
    if at.div_euclid(86_400) == now.div_euclid(86_400) {
        return hm.to_string();
    }
    let month = t[5..7].parse::<usize>().unwrap_or(1);
    let day = t[8..10].trim_start_matches('0');
    format!("{day} {} {hm}", MONTHS[month - 1])
}

/// "22:00:16", for a step's line
pub fn clock(at: i64) -> String {
    iso(at)[11..19].to_string()
}

/// An agent's draft waits beside the revision that runs: neither it nor turned down.
pub fn draft_waiting(w: &Workflow) -> bool {
    w.live_revision.is_some_and(|live| live != w.revision && w.rejected_revision != Some(w.revision))
}

pub fn last_state(w: &Workflow) -> Option<State> {
    w.last_run.as_ref().and_then(|s| s.as_known())
}

/// The row's last run: "Done · 14 min ago", "Never run".
pub fn last_run(w: &Workflow, now: i64) -> String {
    match (last_state(w), w.last_run_at.as_option()) {
        (None, _) => "Never run".into(),
        (Some(s), Some(at)) => format!("{} · {}", state(Some(s)), ago(at.seconds, now)),
        (Some(s), None) => state(Some(s)).into(),
    }
}

/// "14 workflows · 12 on · 1 draft waiting · 1 failed last time"
pub fn summary(rows: &[Workflow]) -> String {
    let n = rows.len();
    let mut parts = vec![format!("{n} {}", if n == 1 { "workflow" } else { "workflows" }), format!("{} on", rows.iter().filter(|w| w.on).count())];
    let drafts = rows.iter().filter(|w| draft_waiting(w)).count();
    if drafts > 0 {
        parts.push(format!("{drafts} {} waiting", if drafts == 1 { "draft" } else { "drafts" }));
    }
    let failed = rows.iter().filter(|w| last_state(w) == Some(State::STATE_FAILED)).count();
    if failed > 0 {
        parts.push(format!("{failed} failed last time"));
    }
    parts.join(" · ")
}

/// Whether a search finds it: in its name, its title or its trigger's words.
pub fn found(w: &Workflow, search: &str) -> bool {
    let q = search.trim().to_lowercase();
    q.is_empty()
        || w.name.contains(&q)
        || w.title.to_lowercase().contains(&q)
        || trigger_name(trigger(w)).to_lowercase().contains(&q)
}

/// The API's free JSON (a Struct or a Value) as JSON: a record's keys sorted (a Struct's come in no order) and a
/// whole number as one (a Struct's numbers are all floats: post 39568, not 39568.0).
pub fn json<T: serde::Serialize>(v: &T) -> Value {
    fn tidy(v: Value) -> Value {
        match v {
            Value::Object(o) => {
                let mut kv: Vec<(String, Value)> = o.into_iter().collect();
                kv.sort_by(|a, b| a.0.cmp(&b.0));
                Value::Object(kv.into_iter().map(|(k, v)| (k, tidy(v))).collect())
            }
            Value::Array(a) => Value::Array(a.into_iter().map(tidy).collect()),
            Value::Number(n) => match n.as_f64() {
                Some(f) if n.is_f64() && f.fract() == 0. && f.abs() < 9.0e15 => Value::from(f as i64),
                _ => Value::Number(n),
            },
            other => other,
        }
    }
    tidy(serde_json::to_value(v).unwrap_or(Value::Null))
}

/// A value on one line, as a wire's label or a port's: text as it is, a list's items, a record's field count.
pub fn value(v: &Value, n: usize) -> String {
    let line = match v {
        Value::Object(o) if o.is_empty() => "{}".into(),
        Value::Object(o) => format!("{{{} {}}}", o.len(), if o.len() == 1 { "field" } else { "fields" }),
        Value::Array(a) => format!("[{}]", a.iter().map(|x| value(x, n)).collect::<Vec<_>>().join(", ")),
        Value::String(s) => name(s),
        Value::Number(x) => x.to_string(),
        other => other.to_string(),
    };
    if line.chars().count() <= n { line } else { line.chars().take(n - 1).collect::<String>() + "…" }
}

/// A record as lines to read: `key: value`, nested ones indented.
pub fn lines(v: &Value) -> Vec<String> {
    fn walk(v: &Value, depth: usize, key: Option<&str>, out: &mut Vec<String>) {
        let pad = "  ".repeat(depth);
        let head = key.map(|k| format!("{pad}{k}: ")).unwrap_or_else(|| pad.clone());
        match v {
            Value::Object(o) if !o.is_empty() => {
                if key.is_some() {
                    out.push(head.trim_end().to_string());
                }
                for (k, x) in o {
                    walk(x, depth + usize::from(key.is_some()), Some(k), out);
                }
            }
            Value::Array(a) if a.iter().any(|x| x.is_object() || x.is_array()) => {
                out.push(head.trim_end().to_string());
                for x in a {
                    walk(x, depth + 1, Some("-"), out);
                }
            }
            Value::String(s) => out.push(format!("{head}{}", step_line(s))),
            other => out.push(format!("{head}{}", value(other, STEP_SHOWN))),
        }
    }
    let mut out = vec![];
    walk(v, 0, None, &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn names_cut_and_break_mentions() {
        assert_eq!(name("ping\n @james  now"), "ping @\u{2060}james now");
        assert_eq!(cut("abcdef", 4), "abc… (cut short)");
        assert_eq!(cut("abc", 4), "abc");
        assert_eq!(step_line(&"x".repeat(300)).chars().count(), 199 + "… (cut short)".chars().count());
    }

    #[test]
    fn times() {
        let now = 1_794_000_000; // 2026-11-07T…
        assert_eq!(ago(now - 30, now), "just now");
        assert_eq!(ago(now - 14 * 60, now), "14 min ago");
        assert_eq!(ago(now - 3 * 3600, now), "3 h ago");
        assert_eq!(ago(now - 30 * 3600, now), "yesterday");
        assert_eq!(ago(now - 5 * 86_400, now), "5 days ago");
        assert_eq!(when(now, now), iso(now)[11..16]);
        assert_eq!(when(1_793_000_000, now), "26 Oct 07:33");
    }

    #[test]
    fn the_list_from_the_fixture() {
        let b = next_board::FixtureBoard::new();
        use next_board::Board;
        let rows = b.workflows();
        assert_eq!(summary(&rows), "14 workflows · 12 on · 1 draft waiting · 1 failed last time");
        let gtm = rows.iter().find(|w| w.name == "gtm-traffic-refresh").unwrap();
        assert!(draft_waiting(gtm));
        let off = rows.iter().find(|w| w.name == "spark-invoice-monthly").unwrap();
        assert!(!draft_waiting(off), "off, so nothing runs for a draft to wait beside");
        assert_eq!(last_run(off, 0), "Never run");
        let cve = rows.iter().find(|w| w.name == "cve-scan-fix").unwrap();
        let at = cve.last_run_at.as_option().unwrap().seconds;
        assert_eq!(last_run(cve, at + 3 * 3600), "Failed · 3 h ago");
        assert_eq!(trigger_name(trigger(cve)), "Schedule");
        assert_eq!(rows.iter().filter(|w| found(w, "release")).count(), 6);
        assert_eq!(rows.iter().filter(|w| found(w, "board event")).count(), 2);
        assert!(found(rows.iter().find(|w| w.name == "canary").unwrap(), "Canary FIRED"));
    }

    #[test]
    fn values_on_one_line_and_records_as_lines() {
        assert_eq!(value(&json!({"a": 1, "b": 2}), 28), "{2 fields}");
        assert_eq!(value(&json!(["a", 2]), 28), "[a, 2]");
        assert_eq!(value(&json!("x".repeat(40)), 10), "xxxxxxxxx…");
        assert_eq!(value(&json!(true), 28), "true");
        let l = lines(&json!({"at": "2026-11-06T22:00:00+00:00", "push": {"sha": "abc", "parts": ["a", "b"]}}));
        assert_eq!(l, vec!["at: 2026-11-06T22:00:00+00:00", "push:", "  sha: abc", "  parts: [a, b]"], "in the order it has them");
        let tidy = json(&json!({"b": 39568.0, "a": [1.5, 2.0]}));
        assert_eq!(tidy.to_string(), r#"{"a":[1.5,2],"b":39568}"#);
    }
}
