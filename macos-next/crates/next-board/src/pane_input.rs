//! What a person does in a pane's blocks, on its way to the pane's extension: Swift's `PaneInput` (Pane.swift), every
//! kind of it (VEL-103), and what came of one. On the wire it's the stream's `pane` frame with `input` (stream.proto's
//! PaneInput: its `kind`, the rest as `fields`), numbered by this side's `seq`; the node answers with the pane's
//! content anew (taken) or `refused` and why (docs/dev/panes.md, "Frames").

use serde_json::{Map, Value, json};

/// Something done in a pane's content, naming the block it's on (a board's gestures name a card instead).
#[derive(Clone, Debug, PartialEq)]
pub enum PaneInput {
    /// an `actions` button, or a `table`'s or `list`'s row: `tap {block, value: the button's or row's id}` (a
    /// credential stored: `value: "added"`)
    Tap { block: String, value: String },
    /// a `checklist` row ticked or unticked: `check` or `uncheck {block, item}`
    Check { block: String, item: String, done: bool },
    /// a `form`'s values by field id: `submit {block, value: {…}}`. Text as typed; a choice's or vault item's name
    /// (null with none chosen); true or false; a number (null if it isn't one). A secret is never a value.
    Submit { block: String, values: Map<String, Value> },
    /// a tab, or a list's row picked: `select {block, value}`
    Select { block: String, value: String },
    /// a list with `more` scrolled to its end, to load more: `scroll_end {block, value: null}`
    ScrollEnd { block: String },
    /// a board's card moved to one of the board's `states`, by name: `move {item, to}`
    Move { item: String, to: String },
    /// a board's card put just before or after another: `rank {item, before?, after?}`
    Rank { item: String, before: Option<String>, after: Option<String> },
    /// a board's card opened: `open {item}`
    Open { item: String },
    /// a board's card's fields edited: `edit {item, fields}`
    Edit { item: String, fields: Map<String, Value> },
    /// a new card on a board, its `title`, `state` and anything `edit` takes: `create {fields}`
    Create { fields: Map<String, Value> },
    /// a comment on a board's card: `comment {item, body}`
    Comment { item: String, body: String },
    /// a `checklist` row added, after a row (else at the end): `add {block, text, after?}`
    Add { block: String, text: String, after: Option<String> },
    /// a `checklist` row's text changed: `edit {block, item, text}`
    EditText { block: String, item: String, text: String },
    /// a `checklist` row moved just before or after another: `move {block, item, before?, after?}`
    Reorder { block: String, item: String, before: Option<String>, after: Option<String> },
    /// a `checklist` row deleted: `delete {block, item}`
    Delete { block: String, item: String },
    /// a `list` item swiped, or its menu's action: `swipe {block, item, action}`
    Swipe { block: String, item: String, action: String },
    /// a `waterfall` span's card opened, for the extension to fill in its input and output: `open {block, span}`
    OpenSpan { block: String, span: String },
    /// a `traces` list scrolled to its end: the traces that ended before `before` (ISO 8601): `more {block, before}`
    More { block: String, before: String },
}

impl PaneInput {
    /// The block that sent it. A board's gestures name a card, not a block: "", so a board takes one at a time.
    pub fn block(&self) -> &str {
        match self {
            PaneInput::Tap { block, .. }
            | PaneInput::Check { block, .. }
            | PaneInput::Submit { block, .. }
            | PaneInput::Select { block, .. }
            | PaneInput::ScrollEnd { block }
            | PaneInput::Add { block, .. }
            | PaneInput::EditText { block, .. }
            | PaneInput::Reorder { block, .. }
            | PaneInput::Delete { block, .. }
            | PaneInput::Swipe { block, .. }
            | PaneInput::OpenSpan { block, .. }
            | PaneInput::More { block, .. } => block,
            PaneInput::Move { .. } | PaneInput::Rank { .. } | PaneInput::Open { .. } | PaneInput::Edit { .. } | PaneInput::Create { .. } | PaneInput::Comment { .. } => "",
        }
    }

    /// its kind as the wire has it
    pub fn kind(&self) -> &'static str {
        match self {
            PaneInput::Tap { .. } => "tap",
            PaneInput::Check { done: true, .. } => "check",
            PaneInput::Check { done: false, .. } => "uncheck",
            PaneInput::Submit { .. } => "submit",
            PaneInput::Select { .. } => "select",
            PaneInput::ScrollEnd { .. } => "scroll_end",
            PaneInput::Move { .. } | PaneInput::Reorder { .. } => "move",
            PaneInput::Rank { .. } => "rank",
            PaneInput::Open { .. } | PaneInput::OpenSpan { .. } => "open",
            PaneInput::Edit { .. } | PaneInput::EditText { .. } => "edit",
            PaneInput::Create { .. } => "create",
            PaneInput::Comment { .. } => "comment",
            PaneInput::Add { .. } => "add",
            PaneInput::Delete { .. } => "delete",
            PaneInput::Swipe { .. } => "swipe",
            PaneInput::More { .. } => "more",
        }
    }

    /// The rest of it, as the frame's `fields` (Swift's `event` without its `kind`): an optional `before`, `after`
    /// left out when it's None, as Swift's.
    pub fn fields(&self) -> Map<String, Value> {
        let mut v = match self {
            PaneInput::Tap { block, value } => json!({"block": block, "value": value}),
            PaneInput::Check { block, item, .. } => json!({"block": block, "item": item}),
            PaneInput::Submit { block, values } => json!({"block": block, "value": values}),
            PaneInput::Select { block, value } => json!({"block": block, "value": value}),
            PaneInput::ScrollEnd { block } => json!({"block": block, "value": null}),
            PaneInput::Move { item, to } => json!({"item": item, "to": to}),
            PaneInput::Rank { item, .. } => json!({"item": item}),
            PaneInput::Open { item } => json!({"item": item}),
            PaneInput::Edit { item, fields } => json!({"item": item, "fields": fields}),
            PaneInput::Create { fields } => json!({"fields": fields}),
            PaneInput::Comment { item, body } => json!({"item": item, "body": body}),
            PaneInput::Add { block, text, .. } => json!({"block": block, "text": text}),
            PaneInput::EditText { block, item, text } => json!({"block": block, "item": item, "text": text}),
            PaneInput::Reorder { block, item, .. } => json!({"block": block, "item": item}),
            PaneInput::Delete { block, item } => json!({"block": block, "item": item}),
            PaneInput::Swipe { block, item, action } => json!({"block": block, "item": item, "action": action}),
            PaneInput::OpenSpan { block, span } => json!({"block": block, "span": span}),
            PaneInput::More { block, before } => json!({"block": block, "before": before}),
        };
        let (before, after) = match self {
            PaneInput::Rank { before, after, .. } | PaneInput::Reorder { before, after, .. } => (before.as_ref(), after.as_ref()),
            PaneInput::Add { after, .. } => (None, after.as_ref()),
            _ => (None, None),
        };
        if let Some(b) = before {
            v["before"] = json!(b);
        }
        if let Some(a) = after {
            v["after"] = json!(a);
        }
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

    /// Every kind Swift's PaneInput has (Pane.swift's `event`), as the wire reads it.
    #[test]
    fn every_kind_reads_as_swifts_event_does() {
        let m = |v: Value| v.as_object().cloned().unwrap();
        let s = |v: &str| v.to_string();
        let cases: Vec<(PaneInput, Value)> = vec![
            (PaneInput::Select { block: s("tabs"), value: s("open") }, json!({"kind": "select", "fields": {"block": "tabs", "value": "open"}})),
            (PaneInput::ScrollEnd { block: s("feed") }, json!({"kind": "scroll_end", "fields": {"block": "feed", "value": null}})),
            (PaneInput::Move { item: s("i1"), to: s("Done") }, json!({"kind": "move", "fields": {"item": "i1", "to": "Done"}})),
            (PaneInput::Rank { item: s("i1"), before: Some(s("i2")), after: None }, json!({"kind": "rank", "fields": {"item": "i1", "before": "i2"}})),
            (PaneInput::Rank { item: s("i1"), before: None, after: Some(s("i0")) }, json!({"kind": "rank", "fields": {"item": "i1", "after": "i0"}})),
            (PaneInput::Open { item: s("i1") }, json!({"kind": "open", "fields": {"item": "i1"}})),
            (PaneInput::Edit { item: s("i1"), fields: m(json!({"title": "New"})) }, json!({"kind": "edit", "fields": {"item": "i1", "fields": {"title": "New"}}})),
            (PaneInput::Create { fields: m(json!({"title": "A", "state": "Todo"})) }, json!({"kind": "create", "fields": {"fields": {"title": "A", "state": "Todo"}}})),
            (PaneInput::Comment { item: s("i1"), body: s("Looks right") }, json!({"kind": "comment", "fields": {"item": "i1", "body": "Looks right"}})),
            (PaneInput::Add { block: s("todo"), text: s("Milk"), after: None }, json!({"kind": "add", "fields": {"block": "todo", "text": "Milk"}})),
            (PaneInput::Add { block: s("todo"), text: s("Milk"), after: Some(s("a")) }, json!({"kind": "add", "fields": {"block": "todo", "text": "Milk", "after": "a"}})),
            (PaneInput::EditText { block: s("todo"), item: s("a"), text: s("Oat milk") }, json!({"kind": "edit", "fields": {"block": "todo", "item": "a", "text": "Oat milk"}})),
            (PaneInput::Reorder { block: s("todo"), item: s("a"), before: Some(s("b")), after: None }, json!({"kind": "move", "fields": {"block": "todo", "item": "a", "before": "b"}})),
            (PaneInput::Delete { block: s("todo"), item: s("a") }, json!({"kind": "delete", "fields": {"block": "todo", "item": "a"}})),
            (PaneInput::Swipe { block: s("inbox"), item: s("m1"), action: s("archive") }, json!({"kind": "swipe", "fields": {"block": "inbox", "item": "m1", "action": "archive"}})),
            (PaneInput::OpenSpan { block: s("fall"), span: s("sp_3") }, json!({"kind": "open", "fields": {"block": "fall", "span": "sp_3"}})),
            (PaneInput::More { block: s("traces"), before: s("2026-11-13T19:00:00Z") }, json!({"kind": "more", "fields": {"block": "traces", "before": "2026-11-13T19:00:00Z"}})),
        ];
        for (input, want) in cases {
            assert_eq!(input.typed(), want, "{input:?}");
        }
        assert_eq!(PaneInput::Move { item: s("i1"), to: s("Done") }.block(), "", "a board's gesture names a card");
        assert_eq!(PaneInput::Swipe { block: s("inbox"), item: s("m1"), action: s("archive") }.block(), "inbox");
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
