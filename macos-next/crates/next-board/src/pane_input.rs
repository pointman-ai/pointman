//! What a person does in a pane's blocks, on its way to the pane's extension: Swift's `PaneInput` (Pane.swift) for the
//! three inputs Next sends, and what came of one. On the wire it's the stream's `pane` frame with `input` (stream.proto's
//! PaneInput: its `kind`, the rest as `fields`), numbered by this side's `seq`; the node answers with the pane's
//! content anew (taken) or `refused` and why (docs/dev/panes.md, "Frames").

use serde_json::{Map, Value, json};

/// Something done in a pane's content, naming the block it's on.
#[derive(Clone, Debug, PartialEq)]
pub enum PaneInput {
    /// an `actions` button: `tap {block, value: the button's id}`
    Tap { block: String, value: String },
    /// a `checklist` row ticked or unticked: `check` or `uncheck {block, item}`
    Check { block: String, item: String, done: bool },
    /// a `form`'s values by field id: `submit {block, value: {…}}`. Text as typed; a choice's or vault item's name
    /// (null with none chosen); true or false; a number (null if it isn't one). A secret is never a value.
    Submit { block: String, values: Map<String, Value> },
}

impl PaneInput {
    /// the block that sent it
    pub fn block(&self) -> &str {
        match self {
            PaneInput::Tap { block, .. } | PaneInput::Check { block, .. } | PaneInput::Submit { block, .. } => block,
        }
    }

    /// its kind as the wire has it
    pub fn kind(&self) -> &'static str {
        match self {
            PaneInput::Tap { .. } => "tap",
            PaneInput::Check { done: true, .. } => "check",
            PaneInput::Check { done: false, .. } => "uncheck",
            PaneInput::Submit { .. } => "submit",
        }
    }

    /// The rest of it, as the frame's `fields` (Swift's `event` without its `kind`).
    pub fn fields(&self) -> Map<String, Value> {
        let v = match self {
            PaneInput::Tap { block, value } => json!({"block": block, "value": value}),
            PaneInput::Check { block, item, .. } => json!({"block": block, "item": item}),
            PaneInput::Submit { block, values } => json!({"block": block, "value": values}),
        };
        match v {
            Value::Object(m) => m,
            _ => Map::new(),
        }
    }

    /// As stream.proto's PaneInput reads in JSON: `{"kind": "tap", "fields": {"block": …, "value": …}}`.
    pub fn typed(&self) -> Value {
        json!({"kind": self.kind(), "fields": self.fields()})
    }
}

/// What came of an input.
#[derive(Clone, Debug, PartialEq)]
pub enum PaneAnswer {
    /// sent; nothing back yet
    Waiting,
    /// the extension took it: the pane's content came anew with no refusal
    Taken,
    /// it didn't go through, and why: the node's refusal, or the pane closed
    Refused(String),
    /// no answer in time (the node never took it nor refused it): an action or a form quietly stops waiting, and only
    /// a checklist takes its ticks back
    Lapsed,
}

/// Why `pane_input` sends nothing while that pane's block still waits on its last input.
pub const WAITS: &str = "Still waiting for the answer to the last one.";

/// Why a pane closed, in words, from core's or its node's code (`paneCtl closed`'s reason, a Pane's `close_reason`):
/// Swift's `PaneSession.reason` (PaneSession.swift), which falls back to `TermFrame.reason` (Terminals.swift). Next
/// says a pane's close in these words wherever it shows one.
pub fn pane_closed(code: Option<&str>) -> String {
    match code {
        Some("idle") => "Closed after 30 minutes with nothing done in it.".into(),
        Some("too long") => "Closed after 24 hours open.".into(),
        Some("gone" | "app gone" | "app_gone") => "It closed while this app was away.".into(),
        Some("no node took it") => "No machine took it in time.".into(),
        Some("node_gone") => "The machine's node went offline.".into(),
        Some("no_viewer") => "Closed after a minute with no direct path to it.".into(),
        _ => term_closed(code),
    }
}

/// `TermFrame.reason`: core's and the node's reasons are short codes or a sentence; a sentence reads as it came, with
/// a capital and a full stop.
fn term_closed(code: Option<&str>) -> String {
    // Swift trims `.whitespaces`: spaces and tabs, not line breaks
    let code = code.unwrap_or("").trim_matches(|c: char| c == '\t' || (c.is_whitespace() && !c.is_control() && !matches!(c, '\u{2028}' | '\u{2029}')));
    let words = match code.to_lowercase().as_str() {
        "" => "It closed.",
        "idle" => "Closed after 15 minutes with nothing typed or shown.",
        "exited" | "exit" => "The shell exited.",
        "not_allowed" | "not allowed" | "forbidden" => "That machine's node refused it.",
        "no_session" | "no pane" | "not_found" => "That agent has no session open on its machine.",
        "app" | "closed" => "You closed it.",
        "node gone" | "node_gone" | "node offline" | "offline" => "The machine's node went offline.",
        "app gone" | "app_gone" => "This device was away for over 30 seconds, so it was closed.",
        "gone" => "It closed while this device was away.",
        "core restarted" | "restart" => "The board restarted, so it was closed.",
        _ => {
            let mut chars = code.chars();
            let first: String = chars.next().map(|c| c.to_uppercase().collect()).unwrap_or_default();
            return format!("{first}{}{}", chars.as_str(), if code.ends_with('.') { "" } else { "." });
        }
    };
    words.into()
}

/// A form value as a field's `value` holds it (the fixture keeps what was submitted): text, a name, "true"/"false",
/// a number as written; None for null.
pub fn value_text(v: &Value) -> Option<String> {
    match v {
        Value::Null => None,
        Value::String(s) => Some(s.clone()),
        Value::Bool(b) => Some(b.to_string()),
        Value::Number(n) => Some(n.to_string()),
        other => Some(other.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_input_reads_as_swifts_event_does() {
        let tap = PaneInput::Tap { block: "go".into(), value: "ship".into() };
        assert_eq!(tap.typed(), json!({"kind": "tap", "fields": {"block": "go", "value": "ship"}}));
        let tick = PaneInput::Check { block: "todo".into(), item: "s".into(), done: true };
        assert_eq!(tick.typed(), json!({"kind": "check", "fields": {"block": "todo", "item": "s"}}));
        let untick = PaneInput::Check { block: "todo".into(), item: "n".into(), done: false };
        assert_eq!(untick.kind(), "uncheck");
        let mut values = Map::new();
        values.insert("channel".into(), json!("beta"));
        values.insert("notify".into(), json!(true));
        values.insert("count".into(), Value::Null);
        let submit = PaneInput::Submit { block: "form".into(), values };
        assert_eq!(submit.typed(), json!({"kind": "submit", "fields": {"block": "form", "value": {"channel": "beta", "notify": true, "count": null}}}));
        assert_eq!(submit.block(), "form");
    }

    #[test]
    fn a_panes_close_reads_in_swifts_words() {
        // PaneSession.reason's own
        assert_eq!(pane_closed(Some("gone")), "It closed while this app was away.");
        assert_eq!(pane_closed(Some("app gone")), "It closed while this app was away.");
        assert_eq!(pane_closed(Some("app_gone")), "It closed while this app was away.");
        assert_eq!(pane_closed(Some("idle")), "Closed after 30 minutes with nothing done in it.");
        assert_eq!(pane_closed(Some("too long")), "Closed after 24 hours open.");
        assert_eq!(pane_closed(Some("no node took it")), "No machine took it in time.");
        assert_eq!(pane_closed(Some("node_gone")), "The machine's node went offline.");
        assert_eq!(pane_closed(Some("no_viewer")), "Closed after a minute with no direct path to it.");
        // TermFrame.reason's, for the rest
        assert_eq!(pane_closed(None), "It closed.");
        assert_eq!(pane_closed(Some("")), "It closed.");
        assert_eq!(pane_closed(Some("closed")), "You closed it.");
        assert_eq!(pane_closed(Some("app")), "You closed it.");
        assert_eq!(pane_closed(Some("exited")), "The shell exited.");
        assert_eq!(pane_closed(Some("forbidden")), "That machine's node refused it.");
        assert_eq!(pane_closed(Some("not_found")), "That agent has no session open on its machine.");
        assert_eq!(pane_closed(Some("Node Offline")), "The machine's node went offline.", "matched in lower case");
        assert_eq!(pane_closed(Some("core restarted")), "The board restarted, so it was closed.");
        assert_eq!(pane_closed(Some(" IDLE ")), "Closed after 15 minutes with nothing typed or shown.", "trimmed, then the terminal's");
        // a sentence as it came: a capital, a full stop
        assert_eq!(pane_closed(Some("the extension stopped")), "The extension stopped.");
        assert_eq!(pane_closed(Some("  éclair ran out.\t")), "Éclair ran out.");
    }

    #[test]
    fn a_submitted_value_reads_back_as_a_fields_value() {
        assert_eq!(value_text(&json!("beta")), Some("beta".into()));
        assert_eq!(value_text(&json!(false)), Some("false".into()));
        assert_eq!(value_text(&json!(3)), Some("3".into()));
        assert_eq!(value_text(&Value::Null), None);
    }
}
