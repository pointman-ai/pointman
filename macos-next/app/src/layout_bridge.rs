//! VEL-103: the window's panels as core's layout and back, as Swift's PanelLayoutBridge (Panes/PanelLayoutBridge.swift;
//! docs/dev/panes.md, "Layouts"). A panel's content is kept in Swift's PanelContent shape (kept.rs); core's layout is a
//! tab's tree of panes, each a spec (`{kind: "channel", channel: "ch_40"}`, an extension's `{extension, open, target}`).
//! The panels split in two; core's splits take several, so a longer row reads as nested halves with the room shared
//! out evenly. Core's layout has no ids: one read back keeps the panels it can match (the same spec, in reading order),
//! so an open terminal or thread stays open.

use serde_json::{Map, Value, json};

use crate::kept::{SAxis, SNode, SPanel};

/// The least share a split gives either side (PanelNode.minRatio)
pub const MIN_RATIO: f64 = 0.12;

/// A spec's kind: its `kind`, else `extension` for an extension's pane (Swift's `Spec.kind`).
pub fn kind_of(spec: &Map<String, Value>) -> &str {
    match spec.get("kind").and_then(Value::as_str) {
        Some(k) => k,
        None if spec.contains_key("extension") => "extension",
        None => "",
    }
}

fn int(c: &Map<String, Value>, key: &str) -> Option<i64> {
    c.get(key).and_then(Value::as_i64)
}

fn text<'a>(c: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    c.get(key).and_then(Value::as_str)
}

fn obj(v: Value) -> Map<String, Value> {
    match v {
        Value::Object(m) => m,
        _ => Map::new(),
    }
}

/// How to open a panel's content again, as core's layout says it (never what's open in it now). No content: a thread
/// panel asking what goes in it. What core added to it before (an agent's `opened_by`) stays while the panel still
/// shows the same thing, so a layout read back matches it and nothing opens again.
pub fn spec(content: Option<&Map<String, Value>>) -> Map<String, Value> {
    let Some(c) = content else { return obj(json!({"kind": "channel"})) };
    let made = computed(c);
    if text(c, "kind") != Some("pane")
        && let Some(kept) = c.get("pane").and_then(Value::as_object)
        && *kept != made
        && covers(kept, &made)
    {
        return kept.clone();
    }
    made
}

/// `kept` says everything `made` does, and maybe more.
pub fn covers(kept: &Map<String, Value>, made: &Map<String, Value>) -> bool {
    made.iter().all(|(k, v)| kept.get(k) == Some(v))
}

fn computed(c: &Map<String, Value>) -> Map<String, Value> {
    let mut r = Map::new();
    match text(c, "kind").unwrap_or("thread") {
        // a panel keeps a channel as its `thread` and a thread in it as its `root` (kept.rs); core's layout says
        // `channel`, and `thread` for the post whose thread is open beside it
        "thread" => {
            r.insert("kind".into(), json!("channel"));
            if let Some(t) = int(c, "thread") {
                r.insert("channel".into(), json!(format!("ch_{t}")));
            }
            if let Some(root) = int(c, "root") {
                r.insert("thread".into(), json!(format!("post_{root}")));
            }
        }
        "terminal" => return c.get("pane").and_then(Value::as_object).cloned().unwrap_or_else(|| obj(json!({"kind": "terminal", "terminal": {}}))),
        "accounts" => {
            let target = match text(c, "source") {
                Some(s) => json!({"source": s}),
                None => json!({}),
            };
            return obj(json!({"extension": "rota", "open": "accounts", "target": target}));
        }
        "inbox" => {
            r.insert("kind".into(), json!("inbox"));
            if let Some(l) = text(c, "list").filter(|l| *l != "inbox") {
                r.insert("list".into(), json!(l));
            }
        }
        "extensions" => {
            r.insert("kind".into(), json!("extensions"));
            if let Some(l) = text(c, "listing") {
                r.insert("listing".into(), json!(l));
            }
        }
        "project" => {
            r.insert("kind".into(), json!("project"));
            if let Some(p) = text(c, "project") {
                r.insert("project".into(), json!(p));
            }
            if c.get("roadmap") == Some(&Value::Bool(true)) {
                r.insert("roadmap".into(), json!(true));
            }
        }
        k @ ("file" | "artifact") => {
            r.insert("kind".into(), json!("asset"));
            r.insert("as".into(), json!(k));
            if let Some(a) = int(c, "asset") {
                r.insert("asset".into(), json!(format!("asset_{a}")));
            }
            if let Some(v) = c.get("version").filter(|v| !v.is_null()) {
                r.insert("version".into(), v.clone());
            }
            if let Some(t) = text(c, "title") {
                r.insert("title".into(), json!(t));
            }
            if let Some(t) = int(c, "thread") {
                r.insert("channel".into(), json!(format!("ch_{t}")));
            }
            if let Some(s) = c.get("seek").filter(|v| !v.is_null()) {
                r.insert("seek".into(), s.clone());
            }
        }
        "page" => {
            r.insert("kind".into(), json!("page"));
            if let Some(u) = text(c, "url") {
                r.insert("url".into(), json!(u));
            }
            if let Some(t) = int(c, "thread") {
                r.insert("channel".into(), json!(format!("ch_{t}")));
            }
        }
        "profile" => return obj(json!({"kind": "profile", "handle": text(c, "handle").unwrap_or("")})),
        "item" => return obj(json!({"kind": "item", "item": text(c, "item").unwrap_or("")})),
        "attachments" => return obj(json!({"kind": "attachments", "message": format!("post_{}", int(c, "message").unwrap_or(0))})),
        // a pane (an extension's, Next's own trace panels), or a kind for later: its spec as it is, without the pane's id
        // (core's layout says how to open a pane, never which: VEL-229)
        _ => {
            let mut s = c.get("pane").and_then(Value::as_object).cloned().unwrap_or_else(|| obj(json!({"kind": "channel"})));
            s.remove("id");
            return s;
        }
    }
    r
}

/// A number a spec gives as text with its prefix (`ch_40`), or as a number.
fn number(s: &Map<String, Value>, key: &str, prefix: &str) -> Option<i64> {
    match s.get(key)? {
        Value::String(t) => t.strip_prefix(prefix).unwrap_or(t).parse().ok(),
        Value::Number(n) => n.as_i64(),
        _ => None,
    }
}

/// A layout pane as a panel's content, in Swift's PanelContent shape. A thread with none named is a panel asking what
/// goes in it (None). Whatever core says beyond what the panel shows (who opened it) is kept with it, as `pane`.
pub fn content(s: &Map<String, Value>) -> Option<Map<String, Value>> {
    let mut c = mapped(s)?;
    let kind = text(&c, "kind").unwrap_or_default().to_string();
    if kind != "pane" && kind != "terminal" && computed(&c) != *s {
        c.insert("pane".into(), Value::Object(s.clone()));
    }
    Some(c)
}

fn pane_content(s: &Map<String, Value>) -> Map<String, Value> {
    obj(json!({"kind": "pane", "pane": s}))
}

fn mapped(s: &Map<String, Value>) -> Option<Map<String, Value>> {
    let mut c = Map::new();
    match kind_of(s) {
        "channel" => {
            let channel = number(s, "channel", "ch_")?;
            c.insert("kind".into(), json!("thread"));
            c.insert("thread".into(), json!(channel));
            if let Some(root) = number(s, "thread", "post_") {
                c.insert("root".into(), json!(root));
            }
        }
        "terminal" => return Some(obj(json!({"kind": "terminal", "pane": s}))),
        "inbox" => {
            // a list Swift doesn't know reads as the inbox (and is kept, as `pane`)
            c.insert("kind".into(), json!("inbox"));
            if let Some(l) = text(s, "list").filter(|l| ["needs_you", "machines", "usage", "pinned", "workflows"].contains(l)) {
                c.insert("list".into(), json!(l));
            }
        }
        "extensions" => {
            c.insert("kind".into(), json!("extensions"));
            if let Some(l) = text(s, "listing").filter(|l| l.split('/').count() == 2 && !l.contains("..")) {
                c.insert("listing".into(), json!(l));
            }
        }
        "project" if s.get("roadmap") == Some(&Value::Bool(true)) => {
            c.insert("kind".into(), json!("project"));
            c.insert("roadmap".into(), json!(true));
        }
        "project" => {
            c.insert("kind".into(), json!("project"));
            if let Some(p) = text(s, "project") {
                c.insert("project".into(), json!(p));
            }
        }
        "asset" => {
            c.insert("kind".into(), json!(if text(s, "as") == Some("artifact") { "artifact" } else { "file" }));
            if let Some(t) = number(s, "channel", "ch_") {
                c.insert("thread".into(), json!(t));
            }
            if let Some(a) = number(s, "asset", "asset_") {
                c.insert("asset".into(), json!(a));
            }
            for k in ["version", "title", "seek"] {
                if let Some(v) = s.get(k).filter(|v| !v.is_null()) {
                    c.insert(k.into(), v.clone());
                }
            }
        }
        "profile" => match text(s, "handle").filter(|h| !h.is_empty()) {
            Some(h) => return Some(obj(json!({"kind": "profile", "handle": h}))),
            None => return Some(pane_content(s)),
        },
        "item" => match text(s, "item").filter(|i| !i.is_empty()) {
            Some(i) => return Some(obj(json!({"kind": "item", "item": i}))),
            None => return Some(pane_content(s)),
        },
        "attachments" => match number(s, "message", "post_") {
            Some(m) => return Some(obj(json!({"kind": "attachments", "message": m}))),
            None => return Some(pane_content(s)),
        },
        "page" => {
            c.insert("kind".into(), json!("page"));
            if let Some(t) = number(s, "channel", "ch_") {
                c.insert("thread".into(), json!(t));
            }
            if let Some(u) = text(s, "url") {
                c.insert("url".into(), json!(u));
            }
        }
        // github's view pane is gone: its link opens as a page
        "extension" if text(s, "extension") == Some("github") && text(s, "open") == Some("view") => {
            match s.get("target").and_then(|t| t.get("url")).and_then(Value::as_str) {
                Some(u) => return Some(obj(json!({"kind": "page", "url": u}))),
                None => return Some(pane_content(s)),
            }
        }
        "extension" if text(s, "extension") == Some("rota") && text(s, "open") == Some("accounts") => {
            c.insert("kind".into(), json!("accounts"));
            if let Some(src) = s.get("target").and_then(|t| t.get("source")).and_then(Value::as_str) {
                c.insert("source".into(), json!(src));
            }
        }
        _ => return Some(pane_content(s)),
    }
    Some(c)
}

/// Core's own pane kinds (panes.py's `NATIVE`). Core refuses a whole layout with any other pane (VEL-229).
pub const CORE_KINDS: [&str; 9] = ["channel", "project", "terminal", "inbox", "asset", "page", "extensions", "traces", "trace"];

/// Whether core's layout can hold this pane (panes.py's `check_tree`): one of its own kinds, or an extension's
/// (`extension` and `open` named), and never with its id.
pub fn core_holds(s: &Map<String, Value>) -> bool {
    let named = |k: &str| text(s, k).is_some_and(|n| !n.is_empty() && n.len() <= 64 && n.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-') && !n.starts_with(['_', '-']));
    !s.contains_key("id") && (text(s, "kind").is_some_and(|k| CORE_KINDS.contains(&k)) || (named("extension") && named("open")))
}

/// The panels' tree as core's: a leaf is a pane, a split's two halves are its children. Panels core can't hold (Today,
/// an extension's settings, the Mac app's profile, task and files panels) stay in Next's own layout, not core's; with
/// none it can, an empty panel.
pub fn node(tree: &SNode) -> Value {
    held(tree).unwrap_or_else(|| json!({"pane": spec(None)}))
}

fn held(tree: &SNode) -> Option<Value> {
    match tree {
        SNode::Leaf { panel } => Some(spec(panel.content.as_ref())).filter(core_holds).map(|s| json!({"pane": s})),
        SNode::Split { axis, ratio, first, second } => {
            let axis = match axis {
                SAxis::H => "AXIS_H",
                SAxis::V => "AXIS_V",
            };
            match (held(first), held(second)) {
                (Some(a), Some(b)) => Some(json!({"split": {"axis": axis, "ratio": ratio, "children": [a, b]}})),
                (a, b) => a.or(b),
            }
        }
    }
}

/// The kinds of the panels `node` leaves out of core's layout, for the log (never what's in them).
pub fn left_out(tree: &SNode) -> Vec<String> {
    let mut all = vec![];
    leaves(tree, &mut all);
    all.iter().map(|p| spec(p.content.as_ref())).filter(|s| !core_holds(s)).map(|s| kind_of(&s).to_string()).collect()
}

/// The panels of `tree`, in reading order.
pub(crate) fn leaves(tree: &SNode, out: &mut Vec<SPanel>) {
    match tree {
        SNode::Leaf { panel } => out.push(panel.clone()),
        SNode::Split { first, second, .. } => {
            leaves(first, out);
            leaves(second, out);
        }
    }
}

/// Core's tree as the panels', keeping the panels of `old` it can match (the same spec, first unused in reading order),
/// so they keep their ids; a new panel gets `fresh()`'s.
pub fn tree(node: &Value, old: Option<&SNode>, fresh: &mut dyn FnMut() -> String) -> SNode {
    let mut unused = vec![];
    if let Some(o) = old {
        leaves(o, &mut unused);
    }
    build(node, &mut unused, fresh)
}

fn build(n: &Value, unused: &mut Vec<SPanel>, fresh: &mut dyn FnMut() -> String) -> SNode {
    if let Some(s) = n.get("pane").and_then(Value::as_object) {
        if let Some(i) = unused.iter().position(|p| spec(p.content.as_ref()) == *s) {
            return SNode::Leaf { panel: unused.remove(i) };
        }
        return SNode::Leaf { panel: SPanel { id: fresh(), content: content(s) } };
    }
    let split = n.get("split");
    let children: Vec<Value> = split.and_then(|s| s.get("children")).and_then(Value::as_array).cloned().unwrap_or_default();
    let Some(first) = children.first() else { return SNode::Leaf { panel: SPanel { id: fresh(), content: None } } };
    if children.len() == 1 {
        return build(first, unused, fresh);
    }
    let axis = match split.and_then(|s| s.get("axis")).and_then(Value::as_str) {
        Some("AXIS_V") | Some("v") => SAxis::V,
        _ => SAxis::H,
    };
    let share = split.and_then(|s| s.get("ratio")).and_then(Value::as_f64).unwrap_or(1.0 / children.len() as f64);
    let rest = if children.len() == 2 {
        children[1].clone()
    } else {
        json!({"split": {"axis": if axis == SAxis::V { "AXIS_V" } else { "AXIS_H" }, "ratio": 1.0 / (children.len() - 1) as f64, "children": children[1..]}})
    };
    let a = build(first, unused, fresh);
    let b = build(&rest, unused, fresh);
    SNode::Split { axis, ratio: share.clamp(MIN_RATIO, 1.0 - MIN_RATIO), first: Box::new(a), second: Box::new(b) }
}

/// Whether this app saves its panels to core as this device's layout, unless `POINTMAN_NEXT_CORE_LAYOUT` says (`1`/`on`:
/// yes; `0`/`off`: no). On: your own panels go to core, and an agent's pane still opens beside (VEL-85); core's layout
/// isn't followed here. Core keys a layout by the device the token registered (panes.py's `device_of`); a token with
/// none reads the shared layout the CLI and nodes use, and next-live's save never goes over that one (`a_devices`), so
/// only a layout core reads as this app's device is saved. Each save's device is in the log (next-live `saved_to`).
pub const CORE_SAVE: bool = true;

thread_local! {
    /// a test's own choice, whatever the launch's (`force_save`)
    static FORCED: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// Saving to core on or off on this thread, whatever the switch says (tests of the save).
pub fn force_save(on: Option<bool>) {
    FORCED.with(|f| f.set(on));
}

/// `CORE_SAVE`, unless the variable's value says otherwise.
pub fn save_on_from(value: Option<&str>) -> bool {
    match value.map(|v| v.trim().to_ascii_lowercase()) {
        Some(v) if ["0", "off", "false", "no"].contains(&v.as_str()) => false,
        Some(v) if ["1", "on", "true", "yes"].contains(&v.as_str()) => true,
        _ => CORE_SAVE,
    }
}

/// Whether this launch saves its panels to core (read once).
pub fn save_on() -> bool {
    if let Some(on) = FORCED.with(|f| f.get()) {
        return on;
    }
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| save_on_from(std::env::var("POINTMAN_NEXT_CORE_LAYOUT").ok().as_deref()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(v: Value) -> Map<String, Value> {
        obj(v)
    }

    fn leaf(id: &str, c: Value) -> SNode {
        SNode::Leaf { panel: SPanel { id: id.into(), content: Some(m(c)) } }
    }

    #[test]
    fn each_panel_reads_as_swifts_spec_and_back() {
        let cases = [
            (json!({"kind": "thread", "thread": 40}), json!({"kind": "channel", "channel": "ch_40"})),
            (json!({"kind": "thread", "thread": 40, "root": 7}), json!({"kind": "channel", "channel": "ch_40", "thread": "post_7"})),
            (json!({"kind": "inbox", "list": "machines"}), json!({"kind": "inbox", "list": "machines"})),
            (json!({"kind": "inbox"}), json!({"kind": "inbox"})),
            (json!({"kind": "project", "project": "VEL"}), json!({"kind": "project", "project": "VEL"})),
            (json!({"kind": "project", "roadmap": true}), json!({"kind": "project", "roadmap": true})),
            (json!({"kind": "accounts", "source": "rota/accounts@mac-m4"}), json!({"extension": "rota", "open": "accounts", "target": {"source": "rota/accounts@mac-m4"}})),
            (json!({"kind": "file", "asset": 12, "thread": 40}), json!({"kind": "asset", "as": "file", "asset": "asset_12", "channel": "ch_40"})),
            (json!({"kind": "page", "url": "https://a.test/", "thread": 40}), json!({"kind": "page", "url": "https://a.test/", "channel": "ch_40"})),
            (json!({"kind": "profile", "handle": "velocity"}), json!({"kind": "profile", "handle": "velocity"})),
        ];
        for (c, s) in cases {
            assert_eq!(Value::Object(spec(Some(&m(c.clone())))), s, "{c} as a spec");
            assert_eq!(content(&m(s.clone())).map(Value::Object), Some(c.clone()), "{s} as a panel");
        }
        assert_eq!(Value::Object(spec(None)), json!({"kind": "channel"}), "an empty panel asks what goes here");
        assert_eq!(content(&m(json!({"kind": "channel"}))), None);
    }

    /// VEL-229: a window with every panel Next keeps goes to core as a layout core's check takes (core's kinds, as
    /// panes.py has them; an extension's pane without its id), the rest staying here. Today beside a channel was
    /// refused whole, so nothing saved from 1 Dec.
    #[test]
    fn every_panel_kind_goes_to_core_as_a_layout_it_takes() {
        use crate::kept::What;
        let py = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../src/messageboard/server/panes.py")).unwrap();
        let native = py.lines().find_map(|l| l.strip_prefix("NATIVE = (")).expect("panes.py's NATIVE");
        let native: Vec<&str> = native.trim_end_matches(')').split(',').map(|k| k.trim().trim_matches('"')).collect();
        assert_eq!(native, CORE_KINDS, "core's own kinds, as panes.py says them");

        let pane = m(json!({"extension": "linear", "open": "board", "target": {}, "id": "pane_2"}));
        let whats = [
            What::Thread(Some("ch_40".into())), What::Side("ch_40".into(), "post_7".into()), What::Project(Some("VEL".into())), What::Project(None),
            What::Roadmap, What::Workflows, What::Today, What::Todos, What::Pinned, What::Machines, What::Telemetry, What::Rota(None), What::Inbox,
            What::NeedsYou, What::Extensions(None), What::Traces, What::Trace("ch_40".into()), What::Terminal(None),
            What::Page(m(json!({"kind": "page", "url": "https://a.test/"}))), What::Pane(pane, Some(40)), What::Settings("ambient".into()),
        ];
        let mut contents: Vec<Option<Map<String, Value>>> = whats.iter().map(crate::kept::content).collect();
        // the Mac app's own panels, kept as it wrote them
        contents.extend([json!({"kind": "profile", "handle": "velocity"}), json!({"kind": "item", "item": "VEL-229"}), json!({"kind": "attachments", "message": 7})].map(|c| Some(m(c))));
        let tree = contents.into_iter().enumerate().fold(None, |t: Option<SNode>, (i, content)| {
            let l = SNode::Leaf { panel: SPanel { id: format!("p{i}"), content } };
            Some(match t {
                None => l,
                Some(t) => SNode::Split { axis: SAxis::H, ratio: 0.5, first: Box::new(t), second: Box::new(l) },
            })
        });
        let tree = tree.unwrap();
        let core = node(&tree);
        let mut panes = vec![];
        fn walk(n: &Value, out: &mut Vec<Map<String, Value>>) {
            match n.get("pane").and_then(Value::as_object) {
                Some(p) => out.push(p.clone()),
                None => n["split"]["children"].as_array().unwrap().iter().for_each(|c| walk(c, out)),
            }
        }
        walk(&core, &mut panes);
        for p in &panes {
            assert!(core_holds(p), "core takes {p:?}");
        }
        assert!(panes.iter().any(|p| p.get("extension") == Some(&json!("linear")) && !p.contains_key("id")), "an extension's pane goes, without its id");
        assert_eq!(left_out(&tree), ["next.today", "next.settings", "profile", "item", "attachments"], "Next's own panels and the Mac app's stay here");

        // James's window: a channel beside Today
        let window = SNode::Split {
            axis: SAxis::H,
            ratio: 0.7743,
            first: Box::new(leaf("A", json!({"kind": "thread", "thread": 2604}))),
            second: Box::new(leaf("B", json!({"kind": "pane", "pane": {"kind": "next.today"}}))),
        };
        assert_eq!(node(&window), json!({"pane": {"kind": "channel", "channel": "ch_2604"}}));
        assert_eq!(node(&leaf("B", json!({"kind": "pane", "pane": {"kind": "next.today"}}))), json!({"pane": {"kind": "channel"}}), "nothing core holds: an empty panel");
    }

    #[test]
    fn what_core_added_stays_and_an_extensions_pane_is_kept_whole() {
        // an agent's page: opened_by stays with the panel, and is said again, so nothing opens twice
        let s = m(json!({"kind": "page", "url": "https://a.test/", "opened_by": "velocity"}));
        let c = content(&s).expect("a page");
        assert_eq!(c.get("pane"), Some(&Value::Object(s.clone())));
        assert_eq!(spec(Some(&c)), s);
        let linear = m(json!({"extension": "linear", "open": "board", "target": {"project": "ALA"}}));
        assert_eq!(content(&linear), Some(m(json!({"kind": "pane", "pane": linear.clone()}))));
        assert_eq!(spec(content(&linear).as_ref()), linear);
        let gh = m(json!({"extension": "github", "open": "view", "target": {"url": "https://github.com/x"}}));
        assert_eq!(content(&gh).and_then(|c| c.get("kind").cloned()), Some(json!("page")), "github's old view: its link as a page");
    }

    #[test]
    fn the_tree_goes_to_core_and_back_keeping_the_panels_it_matches() {
        let here = SNode::Split {
            axis: SAxis::H,
            ratio: 0.6,
            first: Box::new(leaf("A", json!({"kind": "thread", "thread": 40}))),
            second: Box::new(leaf("B", json!({"kind": "inbox", "list": "machines"}))),
        };
        let core = node(&here);
        assert_eq!(core, json!({"split": {"axis": "AXIS_H", "ratio": 0.6, "children": [
            {"pane": {"kind": "channel", "channel": "ch_40"}}, {"pane": {"kind": "inbox", "list": "machines"}}]}}));
        // core's, three across: nested halves, the panels it can match kept, a new one made
        let three = json!({"split": {"axis": "AXIS_V", "children": [
            {"pane": {"kind": "inbox", "list": "machines"}}, {"pane": {"kind": "channel", "channel": "ch_40"}}, {"pane": {"kind": "inbox"}}]}});
        let mut n = 0;
        let mut fresh = || {
            n += 1;
            format!("new-{n}")
        };
        let t = tree(&three, Some(&here), &mut fresh);
        let mut got = vec![];
        leaves(&t, &mut got);
        assert_eq!(got.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), ["B", "A", "new-1"], "matched panels keep their ids");
        let SNode::Split { axis, ratio, second, .. } = &t else { panic!("a split") };
        assert_eq!((*axis, *ratio), (SAxis::V, 1.0 / 3.0));
        assert!(matches!(**second, SNode::Split { ratio: r, .. } if r == 0.5), "the rest as halves");
        let lone = tree(&json!({"split": {"axis": "AXIS_H", "children": [{"pane": {"kind": "inbox"}}]}}), None, &mut || String::from("x"));
        assert!(matches!(lone, SNode::Leaf { .. }), "a split of one is its child");
        let squeezed = tree(&json!({"split": {"axis": "AXIS_H", "ratio": 0.01, "children": [{"pane": {"kind": "inbox"}}, {"pane": {"kind": "channel"}}]}}), None, &mut || String::from("y"));
        assert!(matches!(squeezed, SNode::Split { ratio, .. } if ratio == MIN_RATIO), "never thinner than the least share");
    }

    #[test]
    fn saving_to_core_is_on_unless_the_variable_says() {
        assert!(save_on_from(None), "on: your panels go to core, an agent's still open beside");
        assert!(!save_on_from(Some("0")));
        assert!(save_on_from(Some(" On ")));
        assert!(save_on_from(Some("1")));
        assert!(!save_on_from(Some("off")));
        assert_eq!(save_on_from(Some("maybe")), CORE_SAVE, "not a word it knows: the default");
    }
}
