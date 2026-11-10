//! An extension's pane in a panel of its own (VEL-89), as the Mac app gives each one (PanelContent `.pane` with its
//! `PaneLayout.Spec`): which of the board's panes a panel's spec is, and the spec a pane is kept as.
//!
//! A spec is Swift's own, `{extension, open, target}`, and Next adds the pane's `id` once it knows it (Swift reads only
//! the other three). A panel shows the board's pane with that id; else the first with the same extension and open, as
//! Swift's pane hub matches a panel's request.

use next_board::Pane;
use serde_json::{Map, Value, json};

/// The extension's id a spec names (`linear`), if it names one: a spec without is no extension's pane (a call's).
pub fn extension(spec: &Map<String, Value>) -> Option<&str> {
    spec.get("extension").and_then(Value::as_str).filter(|e| !e.is_empty())
}

fn open(spec: &Map<String, Value>) -> &str {
    spec.get("open").and_then(Value::as_str).unwrap_or_default()
}

fn pane_extension(p: &Pane) -> &str {
    p.extension.as_option().map(|e| e.id.as_str()).unwrap_or_default()
}

/// The pane a spec is, of those the board lists: the one with its id, else the first of its extension and open.
pub fn find<'a>(spec: &Map<String, Value>, panes: &'a [Pane]) -> Option<&'a Pane> {
    let ext = extension(spec)?;
    if let Some(id) = spec.get("id").and_then(Value::as_str) {
        if let Some(p) = panes.iter().find(|p| p.id.as_deref() == Some(id)) {
            return Some(p);
        }
    }
    panes.iter().find(|p| pane_extension(p) == ext && p.open == open(spec))
}

/// The spec a pane is kept as: Swift's `.ext(extension, open: open, target: [:])`, with the pane's id.
pub fn spec_of(p: &Pane) -> Map<String, Value> {
    let mut s = Map::new();
    s.insert("extension".into(), json!(pane_extension(p)));
    s.insert("open".into(), json!(p.open));
    s.insert("target".into(), json!({}));
    if let Some(id) = p.id.as_deref().filter(|i| !i.is_empty()) {
        s.insert("id".into(), json!(id));
    }
    s
}

/// A spec's panel's name before its pane is listed: its extension's, capitalized (Swift's paneTitle), else "Pane".
pub fn title(spec: &Map<String, Value>) -> String {
    match extension(spec) {
        Some(e) => {
            let mut c = e.chars();
            c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
        }
        None => "Pane".into(),
    }
}

/// Whether a spec and the pane it names are the same pane: its id, else (no id kept) its extension and open.
pub fn same(spec: &Map<String, Value>, p: &Pane) -> bool {
    match (spec.get("id").and_then(Value::as_str), p.id.as_deref()) {
        (Some(a), Some(b)) => a == b,
        _ => extension(spec) == Some(pane_extension(p)) && open(spec) == p.open,
    }
}

/// Whether two specs are the same pane: their ids when both have one, else their extension, open and target (no
/// target is Swift's `[:]`).
pub fn same_spec(a: &Map<String, Value>, b: &Map<String, Value>) -> bool {
    let id = |s: &Map<String, Value>| s.get("id").and_then(Value::as_str).map(str::to_string);
    let target = |s: &Map<String, Value>| s.get("target").cloned().filter(|t| !t.is_null()).unwrap_or_else(|| json!({}));
    match (id(a), id(b)) {
        (Some(x), Some(y)) => x == y,
        _ => extension(a).is_some() && extension(a) == extension(b) && open(a) == open(b) && target(a) == target(b),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pane(id: &str, ext: &str, open: &str) -> Pane {
        serde_json::from_value(json!({"id": id, "extension": {"id": ext}, "open": open, "title": format!("{ext} {open}")})).unwrap()
    }

    fn spec(v: Value) -> Map<String, Value> {
        v.as_object().cloned().unwrap()
    }

    #[test]
    fn a_spec_finds_its_pane_by_id_first_then_by_extension_and_open() {
        let panes = [pane("pane_1", "linear", "board"), pane("pane_2", "github", "view"), pane("pane_3", "linear", "board")];
        // Swift's spec: no id, so the first of its extension and open
        assert_eq!(find(&spec(json!({"extension": "linear", "open": "board", "target": {}})), &panes).and_then(|p| p.id.as_deref()), Some("pane_1"));
        // Next's, with the id: that one, though another of the same extension and open comes first
        assert_eq!(find(&spec(json!({"extension": "linear", "open": "board", "id": "pane_3"})), &panes).and_then(|p| p.id.as_deref()), Some("pane_3"));
        // an id no longer listed (the pane closed and opened again): its extension and open
        assert_eq!(find(&spec(json!({"extension": "github", "open": "view", "id": "pane_9"})), &panes).and_then(|p| p.id.as_deref()), Some("pane_2"));
        assert!(find(&spec(json!({"extension": "github", "open": "board"})), &panes).is_none());
        // a call's spec names no extension: no pane of the board's is it
        assert!(find(&spec(json!({"kind": "call", "call": "call_9"})), &panes).is_none());
    }

    #[test]
    fn a_pane_is_kept_as_swifts_spec_with_its_id_and_found_again_from_it() {
        let panes = [pane("pane_1", "linear", "board"), pane("pane_2", "linear", "board")];
        let s = spec_of(&panes[1]);
        assert_eq!(Value::Object(s.clone()), json!({"extension": "linear", "open": "board", "target": {}, "id": "pane_2"}));
        assert_eq!(find(&s, &panes).and_then(|p| p.id.as_deref()), Some("pane_2"));
        assert!(same(&s, &panes[1]) && !same(&s, &panes[0]));
        assert!(same(&spec(json!({"extension": "linear", "open": "board"})), &panes[0]));
    }

    #[test]
    fn two_specs_are_one_pane_by_their_ids_else_by_what_they_open() {
        let a = spec(json!({"extension": "linear", "open": "board", "target": {}, "id": "pane_1"}));
        assert!(same_spec(&a, &spec(json!({"extension": "linear", "open": "board", "id": "pane_1"}))));
        assert!(!same_spec(&a, &spec(json!({"extension": "linear", "open": "board", "target": {}, "id": "pane_3"}))), "another pane of the same kind");
        assert!(same_spec(&a, &spec(json!({"extension": "linear", "open": "board"}))), "no id: no target is Swift's [:]");
        assert!(!same_spec(&a, &spec(json!({"extension": "linear", "open": "board", "target": {"issue": "VEL-29"}}))));
        assert!(!same_spec(&spec(json!({"kind": "call"})), &spec(json!({"kind": "call"}))), "no extension: no pane");
    }

    #[test]
    fn a_spec_is_called_by_its_extension_before_its_pane_is_listed() {
        assert_eq!(title(&spec(json!({"extension": "linear", "open": "board"}))), "Linear");
        assert_eq!(title(&spec(json!({"kind": "call"}))), "Pane");
    }
}
