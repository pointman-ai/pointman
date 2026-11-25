//! Panes an agent arranges on this Mac's screen (docs/dev/panes.md, "Agents drive panes"; VEL-85). An agent's
//! `open_pane`, `move_pane` and `close_pane` change this device's layout in core, and core sends the whole layout
//! again as `layout.updated` to the apps that use it (Swift's LayoutSync follows it). Next's panels aren't core's
//! layout (kept.rs keeps them on this Mac), so Next follows only what agents change: a pane that's new in the layout
//! and says who opened it (`opened_by`: an agent's handle, or `board` for a workflow's panel step) opens here, and a
//! pane that's gone from it closes the panel it opened here. What a pane is: its spec without where it's at (`state`,
//! which `set_pane` moves) or its `instructions`, so an agent scrolling a pane doesn't close and open it again.
//!
//! The layout is the API's (proto JSON): `{version, windows: [{tabs: [{title, root}], tab}], updatedBy: {id}}`, a
//! node `{"split": {"axis", "ratio", "children"}}` or `{"pane": {…}}`.

use serde_json::{Map, Value, json};

/// Settings › Agents & Extensions › "Let agents arrange my panes" (PaneSettings.swift): unset is on.
pub const AGENTS_KEY: &str = "app.panes.agents";
/// The agents that may not, by handle (with or without the @).
pub const BLOCKED_KEY: &str = "app.panes.blocked";
/// Who a workflow's panel step opens panes as (docs/dev/workflows.md): the board, not an agent.
pub const BOARD: &str = "board";

/// What an agent changed on this Mac's screen.
#[derive(Clone, Debug, PartialEq)]
pub enum Arranged {
    /// it opened this pane here: show it, beside the thread it names (`thread`), else beside the one in front
    Open { spec: Map<String, Value>, by: String },
    /// this pane is gone from the layout (closed, or moved to another device): close the panel it opened here
    Close { spec: Map<String, Value> },
}

/// Each pane's spec in the layout, in reading order: window by window, tab by tab, depth first.
pub fn panes(layout: &Value) -> Vec<Map<String, Value>> {
    fn walk(node: &Value, out: &mut Vec<Map<String, Value>>) {
        if let Some(p) = node.get("pane").and_then(Value::as_object) {
            out.push(p.clone());
        }
        for c in node.pointer("/split/children").and_then(Value::as_array).into_iter().flatten() {
            walk(c, out);
        }
    }
    let mut out = vec![];
    for w in layout.get("windows").and_then(Value::as_array).into_iter().flatten() {
        for t in w.get("tabs").and_then(Value::as_array).into_iter().flatten() {
            walk(&t["root"], &mut out);
        }
    }
    out
}

/// What a pane is, whatever it's at: its spec without `state` and `instructions`, its keys in order at every depth.
pub fn key(spec: &Map<String, Value>) -> String {
    fn sorted(v: &Value) -> Value {
        match v {
            Value::Object(m) => {
                let mut keys: Vec<&String> = m.keys().collect();
                keys.sort();
                Value::Object(keys.into_iter().map(|k| (k.clone(), sorted(&m[k]))).collect())
            }
            Value::Array(a) => Value::Array(a.iter().map(sorted).collect()),
            other => other.clone(),
        }
    }
    let mut s = spec.clone();
    s.remove("state");
    s.remove("instructions");
    sorted(&Value::Object(s)).to_string()
}

/// Who opened a pane, if the layout says (an agent's handle, or `board`).
pub fn opened_by(spec: &Map<String, Value>) -> Option<&str> {
    spec.get("opened_by").and_then(Value::as_str).map(|h| h.trim_start_matches('@')).filter(|h| !h.is_empty())
}

/// Who saved this layout last: a member's id (`updatedBy.id`).
pub fn updated_by(layout: &Value) -> Option<&str> {
    layout.pointer("/updatedBy/id").and_then(Value::as_str).filter(|s| !s.is_empty())
}

/// The layout's version (0: none saved yet).
pub fn version(layout: &Value) -> i64 {
    match &layout["version"] {
        Value::String(s) => s.parse().unwrap_or(0),
        v => v.as_i64().unwrap_or(0),
    }
}

/// What changed from `before` to `after`, as this Mac follows it: a pane `after` has more of than `before` (by `key`)
/// that says who opened it opens; one it has fewer of closes. With no `before` (this launch couldn't read the layout)
/// every pane someone opened counts as new: the app doesn't open one it already shows. Opens first in reading order,
/// then closes.
pub fn changes(before: Option<&Value>, after: &Value) -> Vec<Arranged> {
    let was = before.map(panes).unwrap_or_default();
    let now = panes(after);
    let count = |list: &[Map<String, Value>], k: &str| list.iter().filter(|s| key(s) == k).count();
    let mut out = vec![];
    let mut seen: Vec<String> = vec![];
    for s in &now {
        let k = key(s);
        if seen.contains(&k) {
            continue;
        }
        seen.push(k.clone());
        let Some(by) = opened_by(s) else { continue };
        let more = count(&now, &k).saturating_sub(count(&was, &k));
        for _ in 0..more {
            out.push(Arranged::Open { spec: s.clone(), by: by.to_string() });
        }
    }
    let mut seen: Vec<String> = vec![];
    for s in &was {
        let k = key(s);
        if seen.contains(&k) {
            continue;
        }
        seen.push(k.clone());
        for _ in 0..count(&was, &k).saturating_sub(count(&now, &k)) {
            out.push(Arranged::Close { spec: s.clone() });
        }
    }
    out
}

/// Whether the person lets `by` arrange their panes (your settings' values, as core reads them: pane_agents.allowed):
/// yes unless `app.panes.agents` is false or `by` is in `app.panes.blocked`. A workflow's panel step (`board`) isn't an
/// agent: always.
pub fn allowed(values: &Map<String, Value>, by: &str) -> bool {
    if by == BOARD {
        return true;
    }
    if values.get(AGENTS_KEY) == Some(&Value::Bool(false)) {
        return false;
    }
    let me = by.trim_start_matches('@').to_lowercase();
    let blocked = values.get(BLOCKED_KEY).and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str);
    !blocked.map(|h| h.trim().trim_start_matches('@').to_lowercase()).any(|h| h == me)
}

/// `layout` with the first pane that is `spec` (by `key`) taken out, as core's close_pane takes one (pane_agents.py
/// `remove`): a split left with one child becomes that child. A tab that was only that pane goes, or, the window's
/// only tab, is left empty (`{}`, as core makes one with nothing in it). None: no such pane.
pub fn without(layout: &Value, spec: &Map<String, Value>) -> Option<Value> {
    let k = key(spec);
    /// the node without the pane: Some(None) when the node was the pane itself, Some(Some(n)) when it was in it
    fn take(node: &Value, k: &str) -> Option<Option<Value>> {
        if let Some(p) = node.get("pane").and_then(Value::as_object) {
            return (key(p) == k).then_some(None);
        }
        let kids = node.pointer("/split/children").and_then(Value::as_array)?;
        for (i, c) in kids.iter().enumerate() {
            let Some(left) = take(c, k) else { continue };
            let mut kids = kids.clone();
            match left {
                None => {
                    kids.remove(i);
                }
                Some(n) => kids[i] = n,
            }
            if kids.len() == 1 {
                return Some(Some(kids.remove(0)));
            }
            let mut n = node.clone();
            n["split"]["children"] = Value::Array(kids);
            return Some(Some(n));
        }
        None
    }
    let mut out = layout.clone();
    let windows = out.get_mut("windows")?.as_array_mut()?;
    for w in windows.iter_mut() {
        let front = w.get("tab").and_then(Value::as_u64).unwrap_or(0) as usize;
        let Some(tabs) = w.get_mut("tabs").and_then(Value::as_array_mut) else { continue };
        for ti in 0..tabs.len() {
            let Some(left) = take(&tabs[ti]["root"], &k) else { continue };
            match left {
                Some(n) => tabs[ti]["root"] = n,
                None if tabs.len() > 1 => {
                    tabs.remove(ti);
                    let front = if front > ti { front - 1 } else { front.min(tabs.len() - 1) };
                    w["tab"] = Value::from(front as u64);
                }
                None => tabs[ti]["root"] = Value::Object(Map::new()),
            }
            return Some(out);
        }
    }
    None
}

/// The windows as UpdatePaneLayout takes them (what's saved: the read-only fields left out).
pub fn windows(layout: &Value) -> Value {
    layout.get("windows").cloned().unwrap_or_else(|| Value::Array(vec![]))
}

/// VEL-103: the tree of the tab in front of the first window (Swift's `front.root`): what this device's panels save as.
pub fn front_root(layout: &Value) -> Option<&Value> {
    let w = layout.get("windows")?.get(0)?;
    let tab = w.get("tab").and_then(Value::as_u64).unwrap_or(0) as usize;
    w.get("tabs")?.get(tab)?.get("root")
}

/// The windows with `root` as the front tab's tree (a first window and tab made when there are none), for
/// UpdatePaneLayout: what this device's own panels say, the other tabs and windows as they were.
pub fn with_front_root(layout: &Value, root: &Value) -> Value {
    let mut windows = windows(layout);
    if windows.as_array().is_none_or(|w| w.is_empty()) {
        return json!([{"tab": 0, "tabs": [{"title": "Panes", "root": root}]}]);
    }
    let tab = windows[0].get("tab").and_then(Value::as_u64).unwrap_or(0) as usize;
    match windows[0].get_mut("tabs").and_then(Value::as_array_mut) {
        Some(tabs) if tab < tabs.len() => tabs[tab]["root"] = root.clone(),
        Some(tabs) => {
            tabs.push(json!({"title": "Panes", "root": root}));
            let n = tabs.len() - 1;
            windows[0]["tab"] = json!(n);
        }
        None => windows[0]["tabs"] = json!([{"title": "Panes", "root": root}]),
    }
    windows
}

// ---------------------------------------------------------------- the fixture's

thread_local! {
    /// what the fixture board's agents arrange next (`fixture_arrange`), taken by its `take_arranged`
    static FIXTURE: std::cell::RefCell<Vec<Arranged>> = const { std::cell::RefCell::new(vec![]) };
    /// the panes the fixture board was told were closed (`arranged_closed`)
    static FIXTURE_CLOSED: std::cell::RefCell<Vec<Map<String, Value>>> = const { std::cell::RefCell::new(vec![]) };
}

/// `POINTMAN_NEXT_FIXTURE_PAGE`: a web link an agent of the fixture board opens beside the panels once, at launch (the
/// page panel's stills; VEL-85)
pub const FIXTURE_PAGE: &str = "POINTMAN_NEXT_FIXTURE_PAGE";

/// What an agent of the fixture board does next (tests): the app takes it with its next poll.
pub fn fixture_arrange(a: Arranged) {
    FIXTURE.with(|f| f.borrow_mut().push(a));
}

/// What the fixture's agents did since last taken, and the page `POINTMAN_NEXT_FIXTURE_PAGE` names the first time.
pub fn fixture_take() -> Vec<Arranged> {
    static PAGE: std::sync::Once = std::sync::Once::new();
    PAGE.call_once(|| {
        if let Ok(url) = std::env::var(FIXTURE_PAGE)
            && !url.trim().is_empty()
        {
            let spec = serde_json::json!({"kind": "page", "url": url.trim(), "opened_by": "velocity"});
            fixture_arrange(Arranged::Open { spec: spec.as_object().cloned().unwrap_or_default(), by: "velocity".into() });
        }
    });
    FIXTURE.with(|f| std::mem::take(&mut *f.borrow_mut()))
}

pub fn fixture_closed_now(spec: &Map<String, Value>) {
    FIXTURE_CLOSED.with(|f| f.borrow_mut().push(spec.clone()));
}

thread_local! {
    /// the fixture board's `app.panes.agents` (its settings are its own fields elsewhere; this one's beside its agents)
    static FIXTURE_AGENTS: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
}

pub fn fixture_agents() -> bool {
    FIXTURE_AGENTS.with(|a| a.get())
}

pub fn fixture_agents_set(on: bool) {
    FIXTURE_AGENTS.with(|a| a.set(on));
}

thread_local! {
    /// VEL-105: the fixture board's `app.panes.blocked`, beside its `app.panes.agents`
    static FIXTURE_BLOCKED: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

pub fn fixture_blocked() -> Vec<String> {
    FIXTURE_BLOCKED.with(|b| b.borrow().clone())
}

pub fn fixture_blocked_set(handles: Vec<String>) {
    FIXTURE_BLOCKED.with(|b| *b.borrow_mut() = handles);
}

/// The panes the fixture board was told the person closed, oldest first (tests).
pub fn fixture_closed() -> Vec<Map<String, Value>> {
    FIXTURE_CLOSED.with(|f| f.borrow().clone())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn spec(v: Value) -> Map<String, Value> {
        v.as_object().cloned().unwrap()
    }

    fn page(url: &str) -> Value {
        json!({"kind": "page", "url": url, "channel": "ch_28818", "opened_by": "velocity"})
    }

    /// One window: the thread beside a split of a page and a shell; a second tab with Linear's board.
    fn layout(version: i64) -> Value {
        json!({"version": version, "updatedBy": {"id": "mem_20805"}, "windows": [{"tab": 0, "tabs": [
            {"title": "Panes", "root": {"split": {"axis": "AXIS_H", "ratio": 0.6, "children": [
                {"pane": {"kind": "channel", "channel": "ch_28818"}},
                {"split": {"axis": "AXIS_V", "children": [
                    {"pane": page("https://github.com/pointman-ai/pointman/pull/42")},
                    {"pane": {"kind": "terminal", "terminal": {"kind": "shell", "machine": "mac-m4", "folder": "~/vel29", "driver": "velocity"}, "ref": "r1", "opened_by": "velocity"}}]}}]}}},
            {"title": "Spark", "root": {"pane": {"kind": "extension", "extension": "linear", "open": "board", "target": {"project": "ALA"}, "opened_by": "cairn"}}}]}]})
    }

    #[test]
    fn this_devices_panels_save_as_the_front_tab_keeping_the_rest() {
        let l = layout(4);
        assert_eq!(front_root(&l).and_then(|r| r.pointer("/split/axis")), Some(&json!("AXIS_H")), "tab 0's tree");
        let mine = json!({"pane": {"kind": "inbox"}});
        let w = with_front_root(&l, &mine);
        assert_eq!(w[0]["tabs"][0]["root"], mine);
        assert_eq!(w[0]["tabs"][1], l["windows"][0]["tabs"][1], "the other tab as it was");
        assert_eq!(with_front_root(&json!({"version": 0}), &mine), json!([{"tab": 0, "tabs": [{"title": "Panes", "root": mine}]}]), "none yet: one made");
    }

    #[test]
    fn the_panes_come_in_reading_order_through_every_split_and_tab() {
        let kinds: Vec<String> = panes(&layout(3)).iter().map(|p| p["kind"].as_str().unwrap().to_string()).collect();
        assert_eq!(kinds, ["channel", "page", "terminal", "extension"]);
        assert_eq!(version(&layout(3)), 3);
        assert_eq!(version(&json!({"version": "7"})), 7, "a string, as protobuf's JSON may send a number");
        assert_eq!(updated_by(&layout(3)), Some("mem_20805"));
    }

    #[test]
    fn a_pane_is_what_it_is_whatever_its_state_or_key_order() {
        let a = spec(json!({"kind": "project", "project": "MB", "state": {"view": "board"}, "opened_by": "x"}));
        let b = spec(json!({"opened_by": "x", "project": "MB", "kind": "project", "state": {"view": "timeline"}, "instructions": "Look"}));
        assert_eq!(key(&a), key(&b));
        assert_ne!(key(&a), key(&spec(json!({"kind": "project", "project": "VEL", "opened_by": "x"}))));
    }

    #[test]
    fn an_agents_new_pane_opens_and_one_gone_closes() {
        let before = layout(3);
        let mut after = layout(4);
        // velocity opens a second page beside the first, cairn's board goes
        after["windows"][0]["tabs"][0]["root"]["split"]["children"][1]["split"]["children"]
            .as_array_mut()
            .unwrap()
            .push(json!({"pane": page("https://spacesheep.dev/@james/x")}));
        after["windows"][0]["tabs"].as_array_mut().unwrap().pop();
        let got = changes(Some(&before), &after);
        assert_eq!(got, vec![
            Arranged::Open { spec: spec(page("https://spacesheep.dev/@james/x")), by: "velocity".into() },
            Arranged::Close { spec: spec(json!({"kind": "extension", "extension": "linear", "open": "board", "target": {"project": "ALA"}, "opened_by": "cairn"})) },
        ]);
    }

    #[test]
    fn nothing_changes_for_the_same_layout_or_a_pane_only_moved_or_scrolled() {
        assert_eq!(changes(Some(&layout(3)), &layout(4)), vec![]);
        // set_pane: the page's anchor moves; move_pane: the board goes into the first tab
        let mut after = layout(5);
        after["windows"][0]["tabs"][0]["root"]["split"]["children"][1]["split"]["children"][0]["pane"]["state"] = json!({"anchor": "files"});
        let board = after["windows"][0]["tabs"].as_array_mut().unwrap().pop().unwrap();
        after["windows"][0]["tabs"][0]["root"]["split"]["children"].as_array_mut().unwrap().push(board["root"].clone());
        assert_eq!(changes(Some(&layout(3)), &after), vec![]);
    }

    #[test]
    fn a_pane_the_person_put_there_isnt_followed_but_its_going_is() {
        let before = layout(3);
        let mut after = layout(4);
        after["windows"][0]["tabs"][0]["root"]["split"]["children"].as_array_mut().unwrap().push(json!({"pane": {"kind": "inbox"}}));
        assert_eq!(changes(Some(&before), &after), vec![], "no opened_by: the person's own app put it there");
        assert_eq!(changes(Some(&after), &before), vec![Arranged::Close { spec: spec(json!({"kind": "inbox"})) }]);
    }

    #[test]
    fn the_same_pane_twice_opens_twice_and_closes_one_at_a_time() {
        let one = json!({"version": 1, "windows": [{"tab": 0, "tabs": [{"root": {"pane": page("https://a.test")}}]}]});
        let two = json!({"version": 2, "windows": [{"tab": 0, "tabs": [{"root": {"split": {"axis": "AXIS_H", "children": [
            {"pane": page("https://a.test")}, {"pane": page("https://a.test")}]}}}]}]});
        assert_eq!(changes(Some(&one), &two), vec![Arranged::Open { spec: spec(page("https://a.test")), by: "velocity".into() }]);
        assert_eq!(changes(Some(&two), &one), vec![Arranged::Close { spec: spec(page("https://a.test")) }]);
    }

    #[test]
    fn with_no_layout_read_before_every_pane_someone_opened_counts_as_new() {
        let got = changes(None, &layout(3));
        let by: Vec<&str> = got.iter().map(|a| match a { Arranged::Open { by, .. } => by.as_str(), Arranged::Close { .. } => "close" }).collect();
        assert_eq!(by, ["velocity", "velocity", "cairn"], "the thread pane says no one: not followed");
    }

    #[test]
    fn agents_may_arrange_unless_turned_off_or_blocked_and_a_workflow_always_may() {
        let none = Map::new();
        assert!(allowed(&none, "velocity"), "unset is on");
        let off = spec(json!({AGENTS_KEY: false}));
        assert!(!allowed(&off, "velocity"));
        assert!(allowed(&off, BOARD), "a workflow's panel step isn't an agent");
        let blocked = spec(json!({BLOCKED_KEY: ["@Cairn", " scene "]}));
        assert!(!allowed(&blocked, "cairn"));
        assert!(!allowed(&blocked, "@scene"));
        assert!(allowed(&blocked, "velocity"));
        assert!(allowed(&spec(json!({AGENTS_KEY: true, BLOCKED_KEY: "cairn"})), "cairn"), "a list only");
    }

    #[test]
    fn without_takes_one_pane_out_and_folds_its_split() {
        let shell = spec(json!({"kind": "terminal", "terminal": {"kind": "shell", "machine": "mac-m4", "folder": "~/vel29", "driver": "velocity"}, "ref": "r1", "opened_by": "velocity"}));
        let got = without(&layout(3), &shell).unwrap();
        // the page's split had two: now the page stands where it was
        assert_eq!(got["windows"][0]["tabs"][0]["root"]["split"]["children"][1], json!({"pane": page("https://github.com/pointman-ai/pointman/pull/42")}));
        assert_eq!(panes(&got).len(), 3);
        assert_eq!(got["version"], json!(3), "saved at the version it was read at");
        assert!(without(&got, &shell).is_none(), "not there now");
    }

    #[test]
    fn without_a_tabs_only_pane_drops_the_tab_or_empties_the_last_one() {
        let board = spec(json!({"kind": "extension", "extension": "linear", "open": "board", "target": {"project": "ALA"}, "opened_by": "cairn"}));
        let mut front_second = layout(3);
        front_second["windows"][0]["tab"] = json!(1);
        let got = without(&front_second, &board).unwrap();
        assert_eq!(got["windows"][0]["tabs"].as_array().unwrap().len(), 1);
        assert_eq!(got["windows"][0]["tab"], json!(0), "the tab in front went: the one before it is");
        let only = json!({"version": 1, "windows": [{"tab": 0, "tabs": [{"title": "Panes", "root": {"pane": page("https://a.test")}}]}]});
        let got = without(&only, &spec(page("https://a.test"))).unwrap();
        assert_eq!(got["windows"][0]["tabs"][0], json!({"title": "Panes", "root": {}}));
        assert_eq!(windows(&got), got["windows"]);
    }
}
