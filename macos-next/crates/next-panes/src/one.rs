//! An extension's pane in a panel of its own (VEL-89), as the Mac app gives each one (PanelContent `.pane` with its
//! `PaneLayout.Spec`): which of the board's panes a panel's spec is, and the spec a pane is kept as.
//!
//! A spec is Swift's own, `{extension, open, target}`, and Next adds the pane's `id` once it knows it (Swift reads only
//! the other three). A panel shows the board's pane with that id. Failing that, a spec with no target takes the first
//! pane of its extension and open the board lists. A spec with a target (an issue, a display) takes only the pane
//! opened for it: in Swift each pane panel opens its own pane (PanePanel.swift:61, :67, `hub.open(r, in: panel.id)`)
//! and is named by the whole request, target and all (PanelsView.swift:232; PaneRequest, PaneHub.swift:31), and the
//! board's panes don't say their target, so the one that comes after the ask is it (`newly_opened`).

use next_board::Pane;
use serde_json::{Map, Value, json};

/// The extension's id a spec names (`linear`), if it names one: a spec without is no extension's pane (a call's).
pub fn extension(spec: &Map<String, Value>) -> Option<&str> {
    spec.get("extension").and_then(Value::as_str).filter(|e| !e.is_empty())
}

/// The call a call's panel shows (`{kind: call, call, machine}`, Swift's PaneLayout.Spec.call), if it's one.
pub fn call(spec: &Map<String, Value>) -> Option<&str> {
    (spec.get("kind").and_then(Value::as_str) == Some("call")).then(|| spec.get("call").and_then(Value::as_str)).flatten().filter(|c| !c.is_empty())
}

fn open(spec: &Map<String, Value>) -> &str {
    spec.get("open").and_then(Value::as_str).unwrap_or_default()
}

/// Whether a spec names what in its pane (its target isn't empty): an issue, a display.
pub fn has_target(spec: &Map<String, Value>) -> bool {
    match spec.get("target") {
        None | Some(Value::Null) => false,
        Some(Value::Object(o)) => !o.is_empty(),
        Some(_) => true,
    }
}

fn pane_extension(p: &Pane) -> &str {
    p.extension.as_option().map(|e| e.id.as_str()).unwrap_or_default()
}

/// EXT-213: the machine a spec names (by name, or a layout's id), if it names one.
fn machine(spec: &Map<String, Value>) -> Option<&str> {
    spec.get("machine").and_then(Value::as_str).filter(|m| !m.is_empty())
}

/// Whether a pane is on the machine its spec names; any, for a spec that names none.
fn on_machine(spec: &Map<String, Value>, p: &Pane) -> bool {
    machine(spec).is_none_or(|m| p.machine.as_option().is_some_and(|at| at.name == m || at.id == m))
}

/// The pane a spec is, of those the board lists: the one with its id; else, for a spec with no target, the first of
/// its extension and open (on its machine, when it names one). A spec with a target and no pane of its id listed has none here (see `newly_opened`).
pub fn find<'a>(spec: &Map<String, Value>, panes: &'a [Pane]) -> Option<&'a Pane> {
    let ext = extension(spec)?;
    if let Some(id) = spec.get("id").and_then(Value::as_str) {
        if let Some(p) = panes.iter().find(|p| p.id.as_deref() == Some(id)) {
            return Some(p);
        }
    }
    if has_target(spec) {
        return None;
    }
    panes.iter().find(|p| pane_extension(p) == ext && p.open == open(spec) && on_machine(spec, p))
}

/// The pane opened for a spec after it was asked for: the first of its extension and open the board lists now that
/// wasn't listed (`before`, the panes' ids) when it was asked, on its machine when it names one.
pub fn newly_opened<'a>(spec: &Map<String, Value>, panes: &'a [Pane], before: &[String]) -> Option<&'a Pane> {
    let ext = extension(spec)?;
    panes.iter().find(|p| {
        pane_extension(p) == ext && p.open == open(spec) && on_machine(spec, p) && p.id.as_ref().is_some_and(|id| !before.contains(id))
    })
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

/// Whether a spec and the pane it names are the same pane: its id, else (no id kept) its extension, open and machine.
pub fn same(spec: &Map<String, Value>, p: &Pane) -> bool {
    match (spec.get("id").and_then(Value::as_str), p.id.as_deref()) {
        (Some(a), Some(b)) => a == b,
        _ => extension(spec) == Some(pane_extension(p)) && open(spec) == p.open && on_machine(spec, p),
    }
}

/// Whether two specs are the same pane: their ids when both have one, else their extension, open, target (no target is
/// Swift's `[:]`) and machine (EXT-213: one pane on two machines is two panes).
pub fn same_spec(a: &Map<String, Value>, b: &Map<String, Value>) -> bool {
    let id = |s: &Map<String, Value>| s.get("id").and_then(Value::as_str).map(str::to_string);
    let target = |s: &Map<String, Value>| s.get("target").cloned().filter(|t| !t.is_null()).unwrap_or_else(|| json!({}));
    match (id(a), id(b)) {
        (Some(x), Some(y)) => x == y,
        _ => extension(a).is_some() && extension(a) == extension(b) && open(a) == open(b) && target(a) == target(b) && machine(a) == machine(b),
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
    fn a_spec_on_a_machine_is_only_that_machines_pane() {
        let on = |id: &str, m: &str| -> Pane {
            serde_json::from_value(json!({"id": id, "extension": {"id": "screen"}, "open": "live", "machine": {"id": format!("machine_{m}"), "name": m}})).unwrap()
        };
        let panes = [on("pane_1", "mac-m4"), on("pane_2", "nixos")];
        let nixos = spec(json!({"extension": "screen", "open": "live", "target": {}, "machine": "nixos"}));
        assert_eq!(find(&nixos, &panes).and_then(|p| p.id.as_deref()), Some("pane_2"));
        assert!(same(&nixos, &panes[1]) && !same(&nixos, &panes[0]));
        assert_eq!(newly_opened(&nixos, &panes, &["pane_1".into()]).and_then(|p| p.id.as_deref()), Some("pane_2"));
        assert!(newly_opened(&nixos, &panes[..1], &[]).is_none(), "mac-m4's isn't the one asked for");
        let m4 = spec(json!({"extension": "screen", "open": "live", "machine": "mac-m4"}));
        assert!(!same_spec(&nixos, &m4), "one pane on two machines is two panes");
        assert!(same_spec(&nixos, &spec(json!({"extension": "screen", "open": "live", "machine": "nixos"}))));
        assert!(!same_spec(&nixos, &spec(json!({"extension": "screen", "open": "live"}))), "one where core picks isn't one named");
    }

    #[test]
    fn a_spec_with_a_target_is_only_the_pane_opened_for_it() {
        let panes = [pane("pane_1", "linear", "board"), pane("pane_2", "linear", "board")];
        let issue = spec(json!({"extension": "linear", "open": "board", "target": {"issue": "VEL-29"}}));
        assert!(has_target(&issue) && !has_target(&spec(json!({"extension": "linear", "open": "board", "target": {}}))));
        assert!(find(&issue, &panes).is_none(), "another Linear board isn't this issue's");
        let mut kept = issue.clone();
        kept.insert("id".into(), json!("pane_2"));
        assert_eq!(find(&kept, &panes).and_then(|p| p.id.as_deref()), Some("pane_2"), "its own, by its id");
        // asked for while pane_1 was listed: pane_3 is the one that came
        let now = [panes[0].clone(), panes[1].clone(), pane("pane_3", "linear", "board")];
        let before = ["pane_1".to_string(), "pane_2".to_string()];
        assert_eq!(newly_opened(&issue, &now, &before).and_then(|p| p.id.as_deref()), Some("pane_3"));
        assert!(newly_opened(&issue, &panes, &before).is_none(), "nothing new yet");
    }

    #[test]
    fn a_spec_is_called_by_its_extension_before_its_pane_is_listed() {
        assert_eq!(title(&spec(json!({"extension": "linear", "open": "board"}))), "Linear");
        assert_eq!(title(&spec(json!({"kind": "call"}))), "Pane");
    }

    /// dd-calls: a call's panel is known by its spec (Swift's PaneLayout.Spec.call), not by any pane of the board's
    #[test]
    fn a_calls_panel_is_its_call() {
        assert_eq!(call(&spec(json!({"kind": "call", "call": "call_9", "machine": "mac-m4"}))), Some("call_9"));
        assert_eq!(call(&spec(json!({"kind": "call"}))), None);
        assert_eq!(call(&spec(json!({"call": "call_9"}))), None, "a call's panel says its kind");
        assert_eq!(call(&spec(json!({"extension": "linear", "open": "board"}))), None);
    }
}
