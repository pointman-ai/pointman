//! A pane's content, checked before it leaves the machine (docs/dev/panes.md; TYPES-9). The types already say what a
//! block is; this says what they can't: names unique in the pane, at most [`MAX_CONTENT`], blocks nested at most
//! [`MAX_DEPTH`] deep, and each family's limits (a waterfall's spans each after their parent, at most six buttons,
//! a board's items each with an id).
//!
//! - A `set`'s blocks that don't check are left out, with a line naming why. A block the node doesn't know (a family
//!   of a later version) goes as it is: the apps draw it as `empty`.
//! - Edits ([`apply`]) apply to the content the node keeps, all of them or none (pane_edits.rs), and the result is
//!   checked as a `set` is. One that doesn't apply or check is dropped whole.

use std::collections::HashSet;

use serde_json::{Map, Value};

use super::panes::{Format, MAX_CONTENT};
use super::pane_edits;
use super::wire::{from_struct, PaneContent, PaneEdit};
use crate::types::pointman::v1::{block, chart, input, layout, view, waterfall_view, Block};

/// The most edits one `pane.edit` carries (core's too).
pub const MAX_OPS: usize = 1000;
/// Blocks inside blocks, at most.
pub const MAX_DEPTH: usize = 32;
/// How deep a board or a review nests as JSON, at most (core's MAX_DEPTH): `[]` is 1 deep.
pub const MAX_JSON_DEPTH: usize = 64;
/// A block's name, an item's id: at most this long.
const MAX_ID: usize = 128;
/// A board's categories (projects.md): the apps' columns.
const CATEGORIES: [&str; 7] = ["triage", "backlog", "todo", "active", "review", "done", "dropped"];
/// A waterfall's spans, at most; and how much of its input and output one shows.
const MAX_SPANS: usize = 10_000;
const SPAN_TEXT: usize = 300;

fn id_ok(s: &str) -> bool {
    (1..=MAX_ID).contains(&s.len())
}

/// A number that can't be below 0: a time in ms, a cost, a count.
fn amount(n: f64) -> bool {
    n >= 0.0
}

/// A list of things each with an id unique in the list, at most `max` of them.
fn ids<'a>(what: &str, k: &str, list: impl ExactSizeIterator<Item = &'a str>, max: usize) -> Result<(), String> {
    if list.len() > max {
        return Err(format!("{what}: {k} must be at most {max}"));
    }
    let mut seen = HashSet::new();
    for id in list {
        if !id_ok(id) {
            return Err(format!("{what}: {k} must be a list whose entries each have an id"));
        }
        if !seen.insert(id) {
            return Err(format!("{what}: {k} must be a list without two entries {id:?}"));
        }
    }
    Ok(())
}

/// One of a waterfall's spans, given the ids of the spans before it. Only what the apps' tree and bars rely on:
/// a live trace's spans can start out of order, or end a ms before they start, and an edit that didn't check
/// would leave every later one's place wrong.
fn span(s: &waterfall_view::Span, before: &HashSet<&str>) -> Result<(), String> {
    use waterfall_view::span::{Kind, State};
    if !matches!(s.kind.as_known(), Some(k) if k != Kind::KIND_UNSPECIFIED) {
        return Err("kind must be agent, run, llm, tool or task".into());
    }
    if !matches!(s.state.as_known(), Some(k) if k != State::STATE_UNSPECIFIED) {
        return Err("state must be running, ok or error".into());
    }
    if s.start_ms < 0 {
        return Err("start_ms must be a number of ms, 0 or more".into());
    }
    if s.end_ms.is_some_and(|e| e < 0) {
        return Err("end_ms must be null or a number of ms, 0 or more".into());
    }
    if s.cost_usd.is_some_and(|c| !amount(c)) {
        return Err("cost_usd must be null or a number, 0 or more".into());
    }
    for (k, n) in [("tokens_in", s.tokens_in), ("tokens_out", s.tokens_out), ("tokens_cached", s.tokens_cached)] {
        if n.is_some_and(|n| n < 0) {
            return Err(format!("{k} must be null or a number, 0 or more"));
        }
    }
    for (k, t) in [("input", &s.input), ("output", &s.output)] {
        if t.as_ref().is_some_and(|t| t.chars().count() > SPAN_TEXT) {
            return Err(format!("{k} must be text of at most {SPAN_TEXT} characters"));
        }
    }
    match s.parent.as_deref() {
        None => Ok(()),
        Some(p) if before.contains(p) => Ok(()),
        Some(p) => Err(format!("parent {p:?} must be null or a span before it")),
    }
}

fn waterfall(w: &crate::types::pointman::v1::WaterfallView) -> Result<(), String> {
    use waterfall_view::State;
    if !matches!(w.state.as_known(), Some(State::STATE_LIVE | State::STATE_DONE)) {
        return Err("state must be live or done".into());
    }
    if let Some(t) = w.totals.as_option() {
        let counts = [t.ms, t.tokens, t.tokens_cached, t.llm_calls, t.tool_calls, t.errors];
        if counts.iter().any(|n| *n < 0) || !amount(t.cost_usd) {
            return Err("totals must be an object of numbers, none below 0".into());
        }
    }
    if w.spans.len() > MAX_SPANS {
        return Err(format!("spans must be at most {MAX_SPANS}"));
    }
    let mut before = HashSet::new();
    for (n, s) in w.spans.iter().enumerate() {
        if !id_ok(&s.id) {
            return Err(format!("spans/{n} has no id"));
        }
        span(s, &before).map_err(|why| format!("spans/{n} ({:?}): {why}", s.id))?;
        if !before.insert(s.id.as_str()) {
            return Err(format!("spans/{n}: a second span with the id {:?}", s.id));
        }
    }
    Ok(())
}

/// A review is free-form: its fields as docs/dev/review.md has them (EXT-16).
fn review(r: &Value) -> Result<(), String> {
    let o = r.as_object().ok_or("review must be an object")?;
    let whole = |v: &Value| v.as_f64().is_some_and(|n| n >= 0.0 && n.fract() == 0.0);
    let text = |k: &str| o.get(k).is_some_and(Value::is_string);
    let num = |k: &str| o.get(k).is_some_and(whole);
    if deeper_than(r, MAX_JSON_DEPTH) {
        return Err(format!("content nested more than {MAX_JSON_DEPTH} deep"));
    }
    if !text("review") {
        return Err("review must be text".into());
    }
    // its place: a channel, and a thread in it (its first post) or none
    for k in ["channel", "in_thread"] {
        if o.get(k).is_some_and(|v| !v.is_null() && !whole(v)) {
            return Err(format!("{k} must be a post's or channel's number, or null"));
        }
    }
    for k in ["rev", "files_rev"] {
        if !num(k) {
            return Err(format!("{k} must be a whole number"));
        }
    }
    match o.get("files").and_then(Value::as_array) {
        Some(files) if files.iter().all(|f| f.get("path").is_some_and(Value::is_string)) => {}
        Some(_) => return Err("files must be a list of files, each with a path".into()),
        None => return Err("files must be a list".into()),
    }
    let each = |k: &str, max: usize, ok: &dyn Fn(&Map<String, Value>) -> bool, want: &str| match o.get(k) {
        None | Some(Value::Null) => Ok(()),
        Some(Value::Array(l)) if l.len() <= max && l.iter().all(|x| x.as_object().is_some_and(ok)) => Ok(()),
        _ => Err(format!("{k} must be a list of at most {max} {want}")),
    };
    each(
        "threads",
        10_000,
        &|t| t.get("path").is_some_and(Value::is_string) && ["line", "end"].iter().all(|k| t.get(*k).is_some_and(whole)),
        "threads, each with a path, line and end",
    )?;
    each("rounds", 1_000, &|r| r.get("state").is_some_and(Value::is_string), "rounds, each with a state")?;
    match o.get("waiting") {
        None | Some(Value::Null) => {}
        Some(w) if whole(w) => {}
        Some(_) => return Err("waiting must be a whole number".into()),
    }
    match o.get("outbox") {
        None | Some(Value::Null) => Ok(()),
        // its place is the block's own channel, and the thread there when it has one (docs/dev/review.md)
        Some(v)
            if v.get("key").is_some_and(Value::is_string)
                && v.get("channel").is_some_and(whole)
                && v.get("in_thread").is_none_or(|t| t.is_null() || whole(t))
                && v.get("text").is_some_and(Value::is_string) =>
        {
            Ok(())
        }
        Some(_) => Err("outbox must be null or a post: key, channel, in_thread (or none) and text".into()),
    }
}

/// One block's own fields, not its children's.
fn block_fields(b: &Block) -> Result<(), String> {
    let Some(family) = b.family.as_ref() else {
        return Ok(()); // a newer block than this node knows: the apps draw one they don't know as `empty`
    };
    let name = b.name.as_deref().unwrap_or("");
    if b.name.as_deref().is_some_and(|n| !id_ok(n)) {
        return Err(format!("a block whose name isn't 1 to {MAX_ID} characters"));
    }
    let about = |what: &str| format!("{what} block {name:?}");
    match family {
        block::Family::Text(t) => match t.heading.as_option() {
            Some(h) if !(0..=3).contains(&h.level) => Err(format!("{}: level must be 1, 2 or 3", about("heading"))),
            _ => Ok(()),
        },
        block::Family::Chart(c) => {
            if c.r#type != chart::Type::TYPE_TABLE {
                return Ok(());
            }
            let d = c.data.as_option().cloned().unwrap_or_default();
            if d.rows.len() > 10_000 {
                return Err(format!("{}: rows must be at most 10000", about("table")));
            }
            if !d.row_ids.is_empty() && d.row_ids.len() != d.rows.len() {
                return Err(format!("{}: rows must each have an id, or none", about("table")));
            }
            ids(&about("table"), "rows", d.row_ids.iter().map(String::as_str), 10_000)
        }
        block::Family::List(l) => ids(&about("list"), "items", l.items.iter().map(|i| i.id.as_str()), 10_000),
        block::Family::Layout(l) => match l.kind.as_ref() {
            Some(layout::Kind::Tabs(t)) => ids(&about("tabs"), "tabs", t.tabs.iter().map(|t| t.id.as_str()), 100),
            _ => Ok(()),
        },
        block::Family::Input(i) => match i.kind.as_ref() {
            Some(input::Kind::Actions(a)) => {
                ids(&about("actions"), "buttons", a.buttons.iter().map(|b| b.id.as_str()), 6)
            }
            Some(input::Kind::Form(f)) => {
                use input::form::field::Kind;
                ids(&about("form"), "fields", f.fields.iter().map(|f| f.id.as_str()), 100)?;
                match f.fields.iter().find(|f| !matches!(f.kind.as_known(), Some(k) if k != Kind::KIND_UNSPECIFIED)) {
                    Some(f) => Err(format!(
                        "{}: fields must be text, secret-ref, select, toggle or number fields, not {}",
                        about("form"),
                        f.kind.to_i32()
                    )),
                    None => Ok(()),
                }
            }
            _ => Ok(()),
        },
        block::Family::View(v) => match v.kind.as_ref() {
            Some(view::Kind::Review(r)) => review(&from_struct(r)).map_err(|why| format!("{}: {why}", about("review"))),
            Some(view::Kind::Waterfall(w)) => waterfall(w).map_err(|why| format!("{}: {why}", about("waterfall"))),
            Some(view::Kind::Traces(t)) => {
                ids(&about("traces"), "items", t.items.iter().map(|r| r.id.as_str()), 10_000)
            }
            None => Ok(()),
        },
        _ => Ok(()),
    }
}

/// A block's lists of child blocks: a stack's, each tab's. The same tree an edit finds a block in.
fn child_lists(b: &Block) -> Vec<&Vec<Block>> {
    match b.family.as_ref() {
        Some(block::Family::Layout(l)) => match l.kind.as_ref() {
            Some(layout::Kind::Stack(s)) => vec![&s.children],
            Some(layout::Kind::Tabs(t)) => t.tabs.iter().map(|t| &t.children).collect(),
            None => vec![],
        },
        _ => vec![],
    }
}

fn child_lists_mut(b: &mut Block) -> Vec<&mut Vec<Block>> {
    match b.family.as_mut() {
        Some(block::Family::Layout(l)) => match l.kind.as_mut() {
            Some(layout::Kind::Stack(s)) => vec![&mut s.children],
            Some(layout::Kind::Tabs(t)) => t.tabs.iter_mut().map(|t| &mut t.children).collect(),
            None => vec![],
        },
        _ => vec![],
    }
}

/// Whether `v` nests deeper than `max` as JSON (`[]` and `{}` are 1 deep), looking no further down.
pub fn deeper_than(v: &Value, max: usize) -> bool {
    match v {
        Value::Array(a) => max == 0 || a.iter().any(|x| deeper_than(x, max - 1)),
        Value::Object(o) => max == 0 || o.values().any(|x| deeper_than(x, max - 1)),
        _ => false,
    }
}

/// Leaves out of `list` each block that doesn't check (and what's in it), saying why in `problems`.
fn clean_list(list: &mut Vec<Block>, names: &mut HashSet<String>, problems: &mut Vec<String>, depth: usize) {
    list.retain_mut(|b| {
        if depth > MAX_DEPTH {
            problems.push(format!("blocks nested more than {MAX_DEPTH} deep"));
            return false;
        }
        if let Err(why) = block_fields(b) {
            problems.push(why);
            return false;
        }
        if let Some(name) = b.name.as_deref() {
            if !names.insert(name.to_string()) {
                problems.push(format!("a second block with the name {name:?}"));
                return false;
            }
        }
        for children in child_lists_mut(b) {
            clean_list(children, names, problems, depth + 1);
        }
        true
    });
}

/// The first problem in a list of blocks, or none.
fn check_list<'a>(list: &'a [Block], names: &mut HashSet<&'a str>, depth: usize) -> Result<(), String> {
    for b in list {
        if depth > MAX_DEPTH {
            return Err(format!("blocks nested more than {MAX_DEPTH} deep"));
        }
        block_fields(b)?;
        if let Some(name) = b.name.as_deref() {
            if !names.insert(name) {
                return Err(format!("a second block with the name {name:?}"));
            }
        }
        for children in child_lists(b) {
            check_list(children, names, depth + 1)?;
        }
    }
    Ok(())
}

// ------------------------------------------------------------------------------- boards

fn board_state(s: &Value) -> Result<(), String> {
    let name = s.get("name").and_then(Value::as_str).ok_or("a board state without a name")?;
    match s.get("category").and_then(Value::as_str) {
        Some(c) if CATEGORIES.contains(&c) => Ok(()),
        c => Err(format!(
            "board state {name:?}: category {} isn't one of {}",
            c.unwrap_or("(none)"),
            CATEGORIES.join(", ")
        )),
    }
}

fn board_item(i: &Value) -> Result<&str, String> {
    let o = i.as_object().ok_or("a board item that isn't an object")?;
    let id = o.get("id").and_then(Value::as_str).filter(|s| id_ok(s)).ok_or("a board item without an id")?;
    if !o.get("title").is_some_and(Value::is_string) {
        return Err(format!("board item {id:?} has no title"));
    }
    for k in ["ref", "level", "kind", "state", "owner", "parent", "sprint", "target", "priority", "rank", "url"] {
        if !o.get(k).is_none_or(|v| v.is_string() || v.is_null()) {
            return Err(format!("board item {id:?}: {k} must be text"));
        }
    }
    match o.get("category") {
        None | Some(Value::Null) => Ok(id),
        Some(Value::String(c)) if CATEGORIES.contains(&c.as_str()) => Ok(id),
        Some(c) => Err(format!("board item {id:?}: category {c} isn't one of {}", CATEGORIES.join(", "))),
    }
}

fn board_frame(o: &Map<String, Value>) -> Result<(), String> {
    for k in ["project", "groups"] {
        if !o.get(k).is_none_or(|v| v.is_object() || v.is_null()) {
            return Err(format!("a board's {k} must be an object"));
        }
    }
    if !o.get("states").is_none_or(|v| v.is_array() || v.is_null()) {
        return Err("a board's states must be a list".into());
    }
    if !o.get("items").is_some_and(Value::is_array) {
        return Err("a board without a list of items".into());
    }
    Ok(())
}

// ------------------------------------------------------------------------------- content

/// Bytes `content` takes as compact JSON, counted without building the text.
fn json_size(content: &PaneContent) -> usize {
    struct Count(usize);
    impl std::io::Write for Count {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.0 += b.len();
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut n = Count(0);
    let _ = serde_json::to_writer(&mut n, content);
    n.0
}

fn too_big(size: usize) -> String {
    format!("{size} bytes, over the {MAX_CONTENT} a pane may hold (a pane that needs more is a page)")
}

/// A `set`'s content as the node passes it on: what doesn't check left out, and why. Err when it can't be shown
/// at all (not what the format holds, too big).
pub fn clean(format: Format, mut content: PaneContent) -> Result<(PaneContent, Vec<String>), String> {
    let mut problems = vec![];
    match format {
        Format::Blocks => {
            if content.board.is_set() {
                return Err("blocks must be a list: a blocks pane has no board".into());
            }
            clean_list(&mut content.blocks, &mut HashSet::new(), &mut problems, 0);
        }
        Format::Board => {
            if !content.blocks.is_empty() {
                return Err("a board must be an object: a board pane has no blocks".into());
            }
            let mut board = from_struct(content.board.as_option().ok_or("a board must be an object")?);
            if deeper_than(&board, MAX_JSON_DEPTH) {
                return Err(format!("content nested more than {MAX_JSON_DEPTH} deep"));
            }
            let o = board.as_object_mut().ok_or("a board must be an object")?;
            board_frame(o)?;
            if let Some(states) = o.get_mut("states").and_then(Value::as_array_mut) {
                states.retain(|s| board_state(s).map_err(|why| problems.push(why)).is_ok());
            }
            let mut seen = HashSet::new();
            if let Some(items) = o.get_mut("items").and_then(Value::as_array_mut) {
                items.retain(|i| match board_item(i) {
                    Ok(id) if seen.insert(id.to_string()) => true,
                    Ok(id) => {
                        problems.push(format!("a second board item with the id {id:?}"));
                        false
                    }
                    Err(why) => {
                        problems.push(why);
                        false
                    }
                });
            }
            content.board = Some(super::wire::to_struct(&board)).into();
        }
        Format::Page => return Err("a page has no content: its files are served".into()),
        Format::Video => return Err("a video pane has no content: its frames go direct".into()),
        Format::Call => return Err("a call pane has no content: its sound goes direct".into()),
    }
    let size = json_size(&content);
    if size > MAX_CONTENT {
        return Err(too_big(size));
    }
    Ok((content, problems))
}

/// The first problem in content as it is, or none: what an edit's result must pass.
pub fn check(format: Format, content: &PaneContent) -> Result<(), String> {
    match format {
        Format::Blocks => check_list(&content.blocks, &mut HashSet::new(), 0)?,
        Format::Board => {
            let board = from_struct(content.board.as_option().ok_or("a board must be an object")?);
            if deeper_than(&board, MAX_JSON_DEPTH) {
                return Err(format!("content nested more than {MAX_JSON_DEPTH} deep"));
            }
            let o = board.as_object().ok_or("a board must be an object")?;
            board_frame(o)?;
            for s in o.get("states").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default() {
                board_state(s)?;
            }
            let mut seen = HashSet::new();
            for i in o["items"].as_array().map(Vec::as_slice).unwrap_or_default() {
                let id = board_item(i)?;
                if !seen.insert(id) {
                    return Err(format!("a second board item with the id {id:?}"));
                }
            }
        }
        Format::Page => return Err("a page has no content".into()),
        Format::Video => return Err("a video pane has no content".into()),
        Format::Call => return Err("a call pane has no content".into()),
    }
    let size = json_size(content);
    if size > MAX_CONTENT {
        return Err(format!("{size} bytes, over the {MAX_CONTENT} a pane may hold"));
    }
    Ok(())
}

/// Edits applied to the content, all of them or none, and the result checked (as [`check`]).
pub fn apply(content: &mut PaneContent, format: Format, edits: &[PaneEdit]) -> Result<(), String> {
    if edits.is_empty() || edits.len() > MAX_OPS {
        return Err(format!("a pane.edit has 1 to {MAX_OPS} edits"));
    }
    let mut next = content.clone();
    pane_edits::apply_in_place(&mut next, edits)?;
    check(format, &next)?;
    *content = next;
    Ok(())
}
