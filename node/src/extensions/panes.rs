//! Panes, the node's side (docs/dev/panes.md; MB-340, P2 of MB-338). Core sends `pane.open` for one
//! of an extension's `[[panes]]`; the node asks the extension (`pane.open`, a request), says `opened`,
//! and sends its content as `pane` frames on the stream, as terminals.rs does a terminal's bytes.
//!
//! - **Checked before it leaves the machine:** a `set` against blocks v2 (or a board's shape), block
//!   ids unique in the pane, at most [`MAX_CONTENT`]. A block (or a board's item or state) that doesn't
//!   check is left out, with a log line naming the extension. A block type the node doesn't know goes
//!   as it is: the apps draw it as `empty`. A patch is applied to the content the node keeps, all of it
//!   or none (RFC 6902's add, replace and remove; paths `/b/<block id>/…`, `/i/<item id>/…`, or from the
//!   frame's own object, `/blocks/…` and `/board/…`), and the result checked. One that doesn't apply or
//!   check is dropped whole. The kept content answers `resend`.
//! - **Inputs** become `pane.input` requests, sent in the order they came. An error answer is the apps'
//!   `refused {input, reason}`. `context` and `close` become the `pane.context` and `pane.close`
//!   notifications.
//! - **`seq`:** one counter per pane for the `pane` frames the node sends, from 0. An app's input whose
//!   seq isn't above the last one taken is dropped.
//! - **Fast** (James, 5179 [5216]): nothing on a frame's path touches the disk or waits on another
//!   pane, and a patch goes out as soon as it has applied.
//! - **Pages** (shipwright, 5179 [5267], [5271]): the app asks for each file with `pane_ctl {op: "get",
//!   path, req}`; the node answers with `pane {op: "file", req, path, status, type, part, last, data}`,
//!   `data` base64 in parts of at most [`PART`] bytes. Only regular files under the pane's folder (the
//!   `folder` its open answered, inside the extension's package, state folder or permitted folders;
//!   the package when it gave none), symlinks resolved before that's checked; 404 for anything else,
//!   413 for a file over [`MAX_FILE`]. Files are read off the frame path, and a big one waits while the
//!   stream is backed up, so the pane's patches never queue behind it.
//! - **Closing:** when either side says so, when the extension stops, or when the stream drops (core
//!   closes the pane then too). The job lasts as long as the pane, as `terminal.open`'s does. Logs say
//!   which pane and how many frames, never what's in them.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use serde_json::{json, Map, Value};
use tokio::sync::{mpsc, watch};
use tokio::time::Instant;
use tracing::{debug, info, warn};

use super::host::{Host, PaneNote};
use crate::jobs::Outcome;
use crate::proto::Command;
use crate::stream::{Stream, MAX_FRAME};

/// The command kind this module answers.
pub const OPEN_KIND: &str = "pane.open";
/// A pane's content, as JSON: the stream's frame limit, less room for the frame around it.
pub const MAX_CONTENT: usize = MAX_FRAME - 1024;
/// At most this many panes open on a node at once.
pub const MAX_OPEN: usize = 64;
/// A page's file, at most; and the most of one a `file` frame carries (its base64 under the frame limit).
pub const MAX_FILE: u64 = 64 << 20;
pub const PART: usize = 704 << 10;
/// While this much waits to go to core, a page's file waits to send its next part.
const BACKLOG: usize = 4 << 20;
/// How long an extension has to answer `pane.open`, and an input.
const OPEN_WAIT: Duration = Duration::from_secs(30);
const INPUT_WAIT: Duration = Duration::from_secs(60);
/// How long a pane waits for its extension to be running.
const START_WAIT: Duration = Duration::from_secs(10);
/// The most operations one patch carries (core's too).
const MAX_OPS: usize = 1000;
/// Blocks inside blocks, at most.
const MAX_DEPTH: usize = 32;
const MAX_ID: usize = 128;
/// A board's categories (projects.md): the apps' columns.
const CATEGORIES: [&str; 7] = ["triage", "backlog", "todo", "active", "review", "done", "dropped"];
/// What a form's field may be. Never a secret: `secret-ref` names a vault item for the app's own sheet.
const FIELD_KINDS: [&str; 5] = ["text", "secret-ref", "select", "toggle", "number"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Blocks,
    Board,
    Page,
}

impl Format {
    pub fn parse(s: &str) -> Option<Format> {
        match s {
            "blocks" => Some(Format::Blocks),
            "board" => Some(Format::Board),
            "page" => Some(Format::Page),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Format::Blocks => "blocks",
            Format::Board => "board",
            Format::Page => "page",
        }
    }
}

/// A pane's id as core makes them: `pane_` and its number.
pub fn valid_pane_id(id: &str) -> bool {
    id.strip_prefix("pane_").is_some_and(|n| (1..=18).contains(&n.len()) && n.bytes().all(|b| b.is_ascii_digit()))
}

/// A page's file, under its pane: core's PAGE_PATH, and never `..`.
pub fn valid_page_path(p: &str) -> bool {
    let ok_char = |c: char| c.is_ascii_alphanumeric() || "_./-".contains(c);
    (1..=256).contains(&p.len())
        && p.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
        && p.chars().all(ok_char)
        && !p.split('/').any(|part| part == "..")
}

// ------------------------------------------------------------------------------- blocks v2

fn id_of(v: Option<&Value>) -> Option<&str> {
    v.and_then(Value::as_str).filter(|s| (1..=MAX_ID).contains(&s.len()))
}

fn is_text(v: &Value) -> bool {
    v.is_string()
}

fn is_text_or_number(v: &Value) -> bool {
    v.is_string() || v.is_number()
}

/// One block's own fields, not its children's (the spec's table, "Blocks, version 2").
fn block_fields(b: &Map<String, Value>) -> Result<(), String> {
    let ty = b.get("type").and_then(Value::as_str).ok_or("a block without a type")?;
    let id = id_of(b.get("id")).ok_or_else(|| format!("a {ty} block without an id"))?;
    let bad = |k: &str, want: &str| format!("{ty} block {id:?}: {k} must be {want}");
    let has = |k: &str, ok: fn(&Value) -> bool, want: &str| match b.get(k) {
        Some(v) if ok(v) => Ok(()),
        _ => Err(bad(k, want)),
    };
    let opt = |k: &str, ok: fn(&Value) -> bool, want: &str| match b.get(k) {
        None | Some(Value::Null) => Ok(()),
        Some(v) if ok(v) => Ok(()),
        _ => Err(bad(k, want)),
    };
    // a list of objects, each with an id unique in the list and these text fields
    let rows = |k: &str, need: &[&str], max: usize| -> Result<(), String> {
        let list = b.get(k).and_then(Value::as_array).ok_or_else(|| bad(k, "a list"))?;
        if list.len() > max {
            return Err(bad(k, &format!("at most {max}")));
        }
        let mut seen = HashSet::new();
        for row in list {
            let o = row.as_object().ok_or_else(|| bad(k, "a list of objects"))?;
            let rid = id_of(o.get("id")).ok_or_else(|| bad(k, "a list whose entries each have an id"))?;
            if !seen.insert(rid) {
                return Err(bad(k, &format!("a list without two entries {rid:?}")));
            }
            if let Some(f) = need.iter().find(|f| !o.get(**f).is_some_and(Value::is_string)) {
                return Err(bad(k, &format!("a list whose entries each have a {f}")));
            }
        }
        Ok(())
    };
    match ty {
        "stack" => {
            opt("children", Value::is_array, "a list of blocks")?;
            opt("axis", |v| v == "v" || v == "h", "v or h")?;
            opt("gap", Value::is_number, "a number")
        }
        "tabs" => {
            rows("tabs", &["title"], 100)?;
            let tabs = b["tabs"].as_array().map(Vec::as_slice).unwrap_or_default();
            if !tabs.iter().all(|t| t.get("children").is_none_or(|c| c.is_array() || c.is_null())) {
                return Err(bad("tabs", "tabs whose children are lists of blocks"));
            }
            opt("selected", is_text, "a tab's id")
        }
        "text" => has("markdown", is_text, "text"),
        "heading" => {
            has("text", is_text, "text")?;
            opt("level", |v| v.as_u64().is_some_and(|n| (1..=3).contains(&n)), "1, 2 or 3")?;
            opt("subtitle", is_text, "text")
        }
        "stat" => {
            has("label", is_text, "text")?;
            has("value", is_text_or_number, "text or a number")?;
            opt("delta", is_text_or_number, "text or a number")?;
            opt("tone", is_text, "text")
        }
        "meter" => {
            has("label", is_text, "text")?;
            has("value", Value::is_number, "a number")?;
            opt("max", Value::is_number, "a number")?;
            opt("tone", is_text, "text")?;
            opt("note", is_text, "text")
        }
        "table" => {
            has("columns", Value::is_array, "a list")?;
            rows("rows", &[], 10_000)?;
            opt("tap", Value::is_boolean, "true or false")
        }
        "list" => {
            rows("items", &["title"], 10_000)?;
            opt("tap", Value::is_boolean, "true or false")?;
            opt("more", Value::is_boolean, "true or false")
        }
        "chart" => has("spec", Value::is_object, "a chart (chart/v1)"),
        "code" => {
            has("text", is_text, "text")?;
            opt("language", is_text, "text")?;
            opt("path", is_text, "text")?;
            opt("lines", |v| v.as_array().is_some_and(|l| l.len() == 2 && l.iter().all(Value::is_u64)), "[from, to]")?;
            opt("start", Value::is_u64, "a line number")
        }
        "diff" => {
            let files = b.get("files").and_then(Value::as_array).ok_or_else(|| bad("files", "a list"))?;
            if !files.iter().all(|f| f.get("path").is_some_and(Value::is_string)) {
                return Err(bad("files", "a list of files, each with a path"));
            }
            opt("lines", Value::is_array, "a list")
        }
        "image" => {
            has("file", is_text, "an asset's id or a URL")?;
            opt("alt", is_text, "text")?;
            opt("width", Value::is_number, "a number")
        }
        "timeline" => rows("events", &[], 10_000),
        "actions" => rows("buttons", &["title"], 6),
        "form" => {
            rows("fields", &[], 100)?;
            let fields = b["fields"].as_array().map(Vec::as_slice).unwrap_or_default();
            if let Some(f) =
                fields.iter().find(|f| !f.get("kind").and_then(Value::as_str).is_some_and(|k| FIELD_KINDS.contains(&k)))
            {
                return Err(bad(
                    "fields",
                    &format!(
                        "text, secret-ref, select, toggle or number fields, not {}",
                        f.get("kind").unwrap_or(&Value::Null)
                    ),
                ));
            }
            opt("submit", is_text, "text")
        }
        "empty" => {
            opt("title", is_text, "text")?;
            opt("note", is_text, "text")
        }
        // a newer block than this node knows: the apps draw one they don't know as `empty`
        _ => Ok(()),
    }
}

/// A block's lists of child blocks: a stack's children, each of a tab block's tabs'.
fn child_lists_mut(b: &mut Map<String, Value>) -> Vec<&mut Vec<Value>> {
    match b.get("type").and_then(Value::as_str) {
        Some("stack") => b.get_mut("children").and_then(Value::as_array_mut).into_iter().collect(),
        Some("tabs") => b
            .get_mut("tabs")
            .and_then(Value::as_array_mut)
            .map(|tabs| tabs.iter_mut().filter_map(|t| t.get_mut("children").and_then(Value::as_array_mut)).collect())
            .unwrap_or_default(),
        _ => vec![],
    }
}

fn child_lists(b: &Map<String, Value>) -> Vec<&Vec<Value>> {
    match b.get("type").and_then(Value::as_str) {
        Some("stack") => b.get("children").and_then(Value::as_array).into_iter().collect(),
        Some("tabs") => b
            .get("tabs")
            .and_then(Value::as_array)
            .map(|tabs| tabs.iter().filter_map(|t| t.get("children").and_then(Value::as_array)).collect())
            .unwrap_or_default(),
        _ => vec![],
    }
}

/// Leaves out of `list` each block that doesn't check (and what's in it), saying why in `problems`.
fn clean_list(list: &mut Vec<Value>, ids: &mut HashSet<String>, problems: &mut Vec<String>, depth: usize) {
    list.retain_mut(|b| {
        let Some(o) = b.as_object_mut() else {
            problems.push("a block that isn't an object".into());
            return false;
        };
        if depth > MAX_DEPTH {
            problems.push(format!("blocks nested more than {MAX_DEPTH} deep"));
            return false;
        }
        if let Err(why) = block_fields(o) {
            problems.push(why);
            return false;
        }
        let id = o["id"].as_str().unwrap_or_default().to_string();
        if !ids.insert(id.clone()) {
            problems.push(format!("a second block with the id {id:?}"));
            return false;
        }
        for children in child_lists_mut(o) {
            clean_list(children, ids, problems, depth + 1);
        }
        true
    });
}

/// The first problem in a list of blocks, or none.
fn check_list<'a>(list: &'a [Value], ids: &mut HashSet<&'a str>, depth: usize) -> Result<(), String> {
    for b in list {
        let o = b.as_object().ok_or("a block that isn't an object")?;
        if depth > MAX_DEPTH {
            return Err(format!("blocks nested more than {MAX_DEPTH} deep"));
        }
        block_fields(o)?;
        let id = o["id"].as_str().unwrap_or_default();
        if !ids.insert(id) {
            return Err(format!("a second block with the id {id:?}"));
        }
        for children in child_lists(o) {
            check_list(children, ids, depth + 1)?;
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
    let id = id_of(o.get("id")).ok_or("a board item without an id")?;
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

/// A `set`'s content as the node passes it on: what doesn't check left out, and why. Err when it
/// can't be shown at all (not a list of blocks, not a board, too big).
pub fn clean(format: Format, mut content: Value) -> Result<(Value, Vec<String>), String> {
    let mut problems = vec![];
    match format {
        Format::Blocks => {
            let list = content.as_array_mut().ok_or("blocks must be a list")?;
            clean_list(list, &mut HashSet::new(), &mut problems, 0);
        }
        Format::Board => {
            let o = content.as_object_mut().ok_or("a board must be an object")?;
            board_frame(o)?;
            if let Some(states) = o.get_mut("states").and_then(Value::as_array_mut) {
                states.retain(|s| board_state(s).map_err(|why| problems.push(why)).is_ok());
            }
            let mut ids = HashSet::new();
            if let Some(items) = o.get_mut("items").and_then(Value::as_array_mut) {
                items.retain(|i| match board_item(i) {
                    Ok(id) if ids.insert(id.to_string()) => true,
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
        }
        Format::Page => return Err("a page has no content: its files are served".into()),
    }
    let size = json_size(&content);
    if size > MAX_CONTENT {
        return Err(format!("{size} bytes, over the {MAX_CONTENT} a pane may hold (a pane that needs more is a page)"));
    }
    Ok((content, problems))
}

/// The first problem in content as it is, or none: what a patch's result must pass.
pub fn check(format: Format, content: &Value) -> Result<(), String> {
    match format {
        Format::Blocks => check_list(content.as_array().ok_or("blocks must be a list")?, &mut HashSet::new(), 0)?,
        Format::Board => {
            let o = content.as_object().ok_or("a board must be an object")?;
            board_frame(o)?;
            for s in o.get("states").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default() {
                board_state(s)?;
            }
            let mut ids = HashSet::new();
            for i in o["items"].as_array().map(Vec::as_slice).unwrap_or_default() {
                let id = board_item(i)?;
                if !ids.insert(id) {
                    return Err(format!("a second board item with the id {id:?}"));
                }
            }
        }
        Format::Page => return Err("a page has no content".into()),
    }
    let size = json_size(content);
    if size > MAX_CONTENT {
        return Err(format!("{size} bytes, over the {MAX_CONTENT} a pane may hold"));
    }
    Ok(())
}

/// Bytes `v` takes as compact JSON, counted without building the text.
fn json_size(v: &Value) -> usize {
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
    let _ = serde_json::to_writer(&mut n, v);
    n.0
}

// ------------------------------------------------------------------------------- patches

/// Where the block with this id is, from the top of a list of blocks: indexes, `children`, `tabs`.
fn find_block(list: &[Value], id: &str) -> Option<Vec<String>> {
    for (i, b) in list.iter().enumerate() {
        if b.get("id").and_then(Value::as_str) == Some(id) && b.get("type").is_some() {
            return Some(vec![i.to_string()]);
        }
        if let Some(children) = b.get("children").and_then(Value::as_array) {
            if let Some(mut at) = find_block(children, id) {
                at.splice(0..0, [i.to_string(), "children".into()]);
                return Some(at);
            }
        }
        for (j, tab) in
            b.get("tabs").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default().iter().enumerate()
        {
            if let Some(mut at) = tab.get("children").and_then(Value::as_array).and_then(|c| find_block(c, id)) {
                at.splice(0..0, [i.to_string(), "tabs".into(), j.to_string(), "children".into()]);
                return Some(at);
            }
        }
    }
    None
}

/// A path as plain tokens from the top of the content: `/b/<id>` and `/i/<id>` found by id, or a
/// plain pointer from the frame's own object (`/blocks/…`, `/board/…`).
fn resolve(content: &Value, format: Format, path: &str) -> Result<Vec<String>, String> {
    let rest = path.strip_prefix('/').ok_or("a path that doesn't start with /")?;
    let t: Vec<String> = rest.split('/').map(|x| x.replace("~1", "/").replace("~0", "~")).collect();
    let top = format.as_str();
    let mut at = match (t[0].as_str(), format) {
        ("b", Format::Blocks) if t.len() >= 2 => {
            let list = content.as_array().map(Vec::as_slice).unwrap_or_default();
            find_block(list, &t[1]).ok_or_else(|| format!("no block {:?}", t[1]))?
        }
        ("i", Format::Board) if t.len() >= 2 => {
            let items = content["items"].as_array().map(Vec::as_slice).unwrap_or_default();
            let n = items.iter().position(|i| i["id"].as_str() == Some(t[1].as_str()));
            vec!["items".into(), n.ok_or_else(|| format!("no item {:?}", t[1]))?.to_string()]
        }
        (k, _) if k == top && t.len() >= 2 => return Ok(t[1..].to_vec()),
        _ => {
            let by = if format == Format::Board { "/i/<item id>" } else { "/b/<block id>" };
            return Err(format!("paths go {by}/… or /{top}/… from the top"));
        }
    };
    at.extend(t[2..].iter().cloned());
    Ok(at)
}

/// An array index as RFC 6901 writes them: digits, no leading zero.
fn index(token: &str) -> Option<usize> {
    let ok =
        !token.is_empty() && token.bytes().all(|b| b.is_ascii_digit()) && (token == "0" || !token.starts_with('0'));
    ok.then(|| token.parse().ok()).flatten()
}

fn walk_mut<'a>(mut v: &'a mut Value, path: &[String]) -> Option<&'a mut Value> {
    for t in path {
        v = match v {
            Value::Object(m) => m.get_mut(t)?,
            Value::Array(a) => a.get_mut(index(t)?)?,
            _ => return None,
        };
    }
    Some(v)
}

/// What undoes one operation, so a patch applies whole or not at all.
enum Undo {
    Put(Vec<String>, String, Value),
    Take(Vec<String>, String),
    InsertAt(Vec<String>, usize, Value),
    RemoveAt(Vec<String>, usize),
    SetAt(Vec<String>, usize, Value),
}

fn revert(content: &mut Value, u: Undo) {
    match u {
        Undo::Put(p, k, v) => {
            if let Some(Value::Object(m)) = walk_mut(content, &p) {
                m.insert(k, v);
            }
        }
        Undo::Take(p, k) => {
            if let Some(Value::Object(m)) = walk_mut(content, &p) {
                m.remove(&k);
            }
        }
        Undo::InsertAt(p, i, v) => {
            if let Some(Value::Array(a)) = walk_mut(content, &p) {
                a.insert(i.min(a.len()), v);
            }
        }
        Undo::RemoveAt(p, i) => {
            if let Some(Value::Array(a)) = walk_mut(content, &p) {
                if i < a.len() {
                    a.remove(i);
                }
            }
        }
        Undo::SetAt(p, i, v) => {
            if let Some(Value::Array(a)) = walk_mut(content, &p) {
                if let Some(slot) = a.get_mut(i) {
                    *slot = v;
                }
            }
        }
    }
}

fn apply_one(content: &mut Value, at: Vec<String>, op: &str, value: Option<Value>) -> Result<Undo, String> {
    let Some((last, parent)) = at.split_last() else {
        return Err("a path to the whole content: send a set".into());
    };
    let (last, parent) = (last.clone(), parent.to_vec());
    match walk_mut(content, &parent).ok_or("nothing there")? {
        Value::Object(m) => match (op, value) {
            ("add", Some(v)) => Ok(match m.insert(last.clone(), v) {
                Some(old) => Undo::Put(parent, last, old),
                None => Undo::Take(parent, last),
            }),
            ("replace", Some(v)) => match m.get_mut(&last) {
                Some(slot) => Ok(Undo::Put(parent, last, std::mem::replace(slot, v))),
                None => Err(format!("no {last:?} to replace")),
            },
            ("remove", None) => match m.remove(&last) {
                Some(old) => Ok(Undo::Put(parent, last, old)),
                None => Err(format!("no {last:?} to remove")),
            },
            _ => Err("an operation without its value".into()),
        },
        Value::Array(a) => {
            let i = if last == "-" && op == "add" { Some(a.len()) } else { index(&last) };
            let i = i.ok_or_else(|| format!("{last:?} isn't a place in a list"))?;
            match (op, value) {
                ("add", Some(v)) if i <= a.len() => {
                    a.insert(i, v);
                    Ok(Undo::RemoveAt(parent, i))
                }
                ("replace", Some(v)) if i < a.len() => Ok(Undo::SetAt(parent, i, std::mem::replace(&mut a[i], v))),
                ("remove", None) if i < a.len() => Ok(Undo::InsertAt(parent, i, a.remove(i))),
                _ => Err(format!("no place {i} in a list of {}", a.len())),
            }
        }
        _ => Err("a path through something that isn't a list or an object".into()),
    }
}

/// A patch applied to the content, all of it or none, and the result checked (as [`check`]).
pub fn apply(content: &mut Value, format: Format, ops: Vec<Value>) -> Result<(), String> {
    if ops.is_empty() || ops.len() > MAX_OPS {
        return Err(format!("a patch has 1 to {MAX_OPS} operations"));
    }
    let mut undo = Vec::with_capacity(ops.len());
    let run = || -> Result<(), String> {
        for mut op in ops {
            let kind = op.get("op").and_then(Value::as_str).unwrap_or_default().to_string();
            if !matches!(kind.as_str(), "add" | "replace" | "remove") {
                return Err(format!("{kind:?}: a pane's patches add, replace and remove"));
            }
            let path = op.get("path").and_then(Value::as_str).ok_or("an operation without a path")?.to_string();
            let value = match kind.as_str() {
                "remove" => None,
                _ => {
                    Some(op.get_mut("value").map(Value::take).ok_or_else(|| format!("{kind} {path} without a value"))?)
                }
            };
            let at = resolve(content, format, &path).map_err(|e| format!("{kind} {path}: {e}"))?;
            undo.push(apply_one(content, at, &kind, value).map_err(|e| format!("{kind} {path}: {e}"))?);
        }
        check(format, content)
    };
    let out = run();
    if out.is_err() {
        for u in undo.into_iter().rev() {
            revert(content, u);
        }
    }
    out
}

// ------------------------------------------------------------------------------- one pane

struct Out {
    /// The content now, as the apps have it: blocks (a list) or a board. None for a page.
    content: Option<Value>,
    /// The seq of the next `pane` frame.
    next: u64,
}

struct Live {
    id: String,
    ext: String,
    open: String,
    format: Format,
    host: Arc<Host>,
    /// Held while content changes and its frame is handed to the stream (never across I/O), so frames
    /// leave in seq order and `resend` sends what the apps would have.
    out: Mutex<Out>,
    /// The last input seq taken from the apps.
    last_in: Mutex<Option<u64>>,
    closed: watch::Sender<bool>,
    reason: Mutex<Option<String>>,
    /// A page's folder, resolved: the only place its files come from.
    folder: OnceLock<PathBuf>,
    opened: Instant,
    inputs: AtomicU64,
    sent: AtomicU64,
    dropped: AtomicU64,
}

pub struct Panes {
    stream: Arc<Stream>,
    machine: String,
    open: Mutex<HashMap<String, Arc<Live>>>,
}

/// A page's folder: the one its extension named (absolute, or under its package), or its package. It
/// has to be inside the package, the extension's state folder or a folder its permissions list.
fn page_folder(host: &Host, named: Option<&str>) -> Result<PathBuf, String> {
    let named = named.filter(|f| !f.is_empty()).map(|f| host.root.join(crate::config::expand(Path::new(f))));
    let folder = named.unwrap_or_else(|| host.root.clone());
    let real = folder.canonicalize().ok().filter(|f| f.is_dir());
    let real = real.ok_or_else(|| format!("{}'s page folder {} isn't a folder", host.id, folder.display()))?;
    let mut homes = vec![host.root.clone(), host.state_dir.clone()];
    homes.extend(host.manifest.permissions.folders.iter().map(|f| crate::config::expand(Path::new(f))));
    if homes.iter().filter_map(|h| h.canonicalize().ok()).any(|h| real.starts_with(h)) {
        Ok(real)
    } else {
        Err(format!("{}'s page folder {} isn't one of its own", host.id, folder.display()))
    }
}

/// One of a page's files: its bytes and type, or the status to answer (404, 413).
fn read_page_file(folder: &Path, path: &str) -> Result<(Vec<u8>, &'static str), u16> {
    let rel = path.trim_start_matches('/');
    if !valid_page_path(rel) {
        return Err(404);
    }
    // symlinks resolved first, so none leads out of the folder
    let real = folder.join(rel).canonicalize().map_err(|_| 404u16)?;
    if !real.starts_with(folder) {
        return Err(404);
    }
    let meta = std::fs::metadata(&real).map_err(|_| 404u16)?;
    if !meta.is_file() {
        return Err(404);
    }
    if meta.len() > MAX_FILE {
        return Err(413);
    }
    let bytes = std::fs::read(&real).map_err(|_| 404u16)?;
    Ok((bytes, mime_of(&real)))
}

/// A file's type from its extension, for the web view.
pub fn mime_of(path: &Path) -> &'static str {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase();
    match ext.as_str() {
        "html" | "htm" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" | "map" => "application/json",
        "txt" | "md" => "text/plain; charset=utf-8",
        "xml" => "application/xml",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "ico" => "image/x-icon",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "wasm" => "application/wasm",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "pdf" => "application/pdf",
        _ => "application/octet-stream",
    }
}

/// A `pane` frame around content already JSON.
fn pane_frame(id: &str, seq: u64, op: &str, key: &str, raw: &str) -> String {
    format!(r#"{{"t":"pane","id":{},"seq":{seq},"op":"{op}","{key}":{raw}}}"#, Value::from(id))
}

fn short(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

impl Panes {
    pub fn new(stream: Arc<Stream>, machine: String) -> Arc<Panes> {
        Arc::new(Panes { stream, machine, open: Mutex::default() })
    }

    /// Takes the stream's pane frames, and closes every pane when the stream drops.
    pub fn start(self: &Arc<Self>) {
        let (tx, mut rx) = mpsc::unbounded_channel();
        self.stream.take_pane_frames(tx);
        let me = self.clone();
        tokio::spawn(async move {
            while let Some(frame) = rx.recv().await {
                me.on_frame(frame);
            }
        });
        let me = self.clone();
        tokio::spawn(async move {
            let mut up = me.stream.watch_up();
            while up.changed().await.is_ok() {
                if !*up.borrow_and_update() {
                    let ids: Vec<String> = me.open.lock().unwrap().keys().cloned().collect();
                    for id in ids {
                        me.close(&id, "the node lost its connection to core", false, true);
                    }
                }
            }
        });
    }

    fn ctl(&self, id: &str, op: &str, mut extra: Value) {
        extra["t"] = json!("pane_ctl");
        extra["id"] = json!(id);
        extra["op"] = json!(op);
        if !self.stream.send_frame(extra.to_string()) {
            debug!("pane {id}: {op} not sent (no stream)");
        }
    }

    /// A `pane` frame with the pane's next seq. `out` is the pane's, locked by the caller.
    fn emit(&self, live: &Live, out: &mut Out, frame: impl FnOnce(u64) -> String) {
        let seq = out.next;
        out.next += 1;
        if self.stream.send_frame(frame(seq)) {
            live.sent.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// Closes one: its job ends, the extension is told when `ext`, and the apps when `apps`.
    pub fn close(&self, id: &str, reason: &str, apps: bool, ext: bool) {
        let Some(live) = self.open.lock().unwrap().remove(id) else { return };
        let reason = short(reason, 200);
        *live.reason.lock().unwrap() = Some(reason.clone());
        live.closed.send_replace(true);
        live.host.unwatch_pane(id);
        if ext {
            let _ = live.host.notify("pane.close", json!({"pane": id, "reason": reason}));
        }
        if apps {
            self.ctl(id, "closed", json!({"reason": reason}));
        }
        info!(
            "pane {id} closed ({reason}): {} {}, open {:.0} s, {} inputs, {} frames sent, {} dropped",
            live.ext,
            live.open,
            live.opened.elapsed().as_secs_f64(),
            live.inputs.load(Ordering::Relaxed),
            live.sent.load(Ordering::Relaxed),
            live.dropped.load(Ordering::Relaxed)
        );
    }

    fn drop_one(&self, live: &Live, what: &str, why: &str) {
        live.dropped.fetch_add(1, Ordering::Relaxed);
        warn!("pane {}: {}'s {what} dropped: {why}", live.id, live.ext);
    }

    /// All of its content, checked, kept and sent.
    fn set(&self, live: &Live, content: Value) {
        let (content, problems) = match clean(live.format, content) {
            Ok(c) => c,
            Err(why) => return self.drop_one(live, "set", &why),
        };
        for p in problems.iter().take(5) {
            warn!("pane {}: {} sent {p}; left out", live.id, live.ext);
        }
        let raw = serde_json::to_string(&content).expect("JSON always encodes");
        let key = live.format.as_str();
        let mut out = live.out.lock().unwrap();
        out.content = Some(content);
        self.emit(live, &mut out, |seq| pane_frame(&live.id, seq, "set", key, &raw));
    }

    /// A patch, applied to the kept content and sent as it came, or dropped whole.
    fn patch(&self, live: &Live, ops: Value) {
        let Value::Array(ops) = ops else { return self.drop_one(live, "patch", "it isn't a list") };
        let raw = serde_json::to_string(&ops).expect("JSON always encodes");
        if raw.len() > MAX_CONTENT {
            return self.drop_one(live, "patch", "over the stream's frame limit");
        }
        let mut out = live.out.lock().unwrap();
        let Some(content) = out.content.as_mut() else {
            drop(out);
            return self.drop_one(live, "patch", "there's no content to patch");
        };
        if let Err(why) = apply(content, live.format, ops) {
            drop(out);
            return self.drop_one(live, "patch", &why);
        }
        self.emit(live, &mut out, |seq| pane_frame(&live.id, seq, "patch", "patch", &raw));
    }

    fn resend(&self, live: &Live) {
        let mut out = live.out.lock().unwrap();
        let Some(content) = &out.content else { return };
        let raw = serde_json::to_string(content).expect("JSON always encodes");
        let key = live.format.as_str();
        self.emit(live, &mut out, |seq| pane_frame(&live.id, seq, "set", key, &raw));
    }

    /// A page's file for the app's `get`, read off the frame path and sent in parts.
    fn serve(self: &Arc<Self>, live: Arc<Live>, req: u64, path: String) {
        let me = self.clone();
        tokio::spawn(async move {
            let got = match live.folder.get().cloned() {
                None => Err(404),
                Some(folder) => {
                    let rel = path.clone();
                    tokio::task::spawn_blocking(move || read_page_file(&folder, &rel)).await.unwrap_or(Err(500))
                }
            };
            let (bytes, mime) = match got {
                Ok(file) => file,
                Err(status) => {
                    debug!("pane {}: get {path:?}: {status}", live.id);
                    let mut out = live.out.lock().unwrap();
                    return me.emit(&live, &mut out, |seq| {
                        json!({"t": "pane", "id": live.id, "seq": seq, "op": "file", "req": req, "path": path,
                               "status": status, "type": "text/plain; charset=utf-8", "part": 0, "last": true,
                               "data": ""})
                        .to_string()
                    });
                }
            };
            let parts = bytes.len().div_ceil(PART).max(1);
            for part in 0..parts {
                // a big file waits for the stream, so the pane's patches don't queue behind it
                while me.stream.backlog() > BACKLOG && !*live.closed.borrow() {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
                if *live.closed.borrow() {
                    return;
                }
                let data = B64.encode(&bytes[(part * PART).min(bytes.len())..((part + 1) * PART).min(bytes.len())]);
                let mut out = live.out.lock().unwrap();
                me.emit(&live, &mut out, |seq| {
                    json!({"t": "pane", "id": live.id, "seq": seq, "op": "file", "req": req, "path": path,
                           "status": 200, "type": mime, "part": part, "last": part + 1 == parts, "data": data})
                    .to_string()
                });
            }
        });
    }

    fn refused(&self, live: &Live, input: u64, reason: &str) {
        if *live.closed.borrow() {
            return;
        }
        let reason = short(reason, 200);
        let mut out = live.out.lock().unwrap();
        self.emit(live, &mut out, |seq| {
            json!({"t": "pane", "id": live.id, "seq": seq, "op": "refused", "input": input, "reason": reason})
                .to_string()
        });
    }

    /// One notification from the extension, in the order it sent them.
    fn note(&self, live: &Live, method: &str, mut p: Value) {
        let mut take = |k: &str| p.get_mut(k).map(Value::take).unwrap_or(Value::Null);
        match method {
            "pane.set" if live.format != Format::Page => {
                let content = take(live.format.as_str());
                self.set(live, content)
            }
            "pane.patch" if live.format != Format::Page => {
                let ops = take("patch");
                self.patch(live, ops)
            }
            "pane.title" => {
                let title = take("title");
                self.ctl(&live.id, "title", json!({"title": short(title.as_str().unwrap_or_default(), 200)}));
            }
            "pane.closed" => {
                let reason = take("reason");
                let reason = reason.as_str().filter(|r| !r.is_empty()).unwrap_or("closed");
                self.close(&live.id, reason, true, false);
            }
            other => self.drop_one(live, other, &format!("a {} pane takes no {other}", live.format.as_str())),
        }
    }

    /// One `pane` or `pane_ctl` frame from core: an app's.
    fn on_frame(self: &Arc<Self>, mut f: Value) {
        let id = f["id"].as_str().unwrap_or_default().to_string();
        let Some(live) = self.open.lock().unwrap().get(&id).cloned() else {
            debug!("a {} frame for pane {id:?}, which isn't open here", f["t"]);
            return;
        };
        if f["t"] == "pane" {
            let (Some(seq), true) = (f["seq"].as_u64(), f["op"] == "input" && f["event"].is_object()) else {
                debug!("pane {id}: a pane frame that isn't an input");
                return;
            };
            {
                let mut last = live.last_in.lock().unwrap();
                if last.is_some_and(|l| seq <= l) {
                    debug!("pane {id}: input {seq} again, or out of turn");
                    return;
                }
                *last = Some(seq);
            }
            live.inputs.fetch_add(1, Ordering::Relaxed);
            let event = f["event"].take();
            // asked now, in the order inputs came; answered whenever the extension does
            match live.host.ask("pane.input", json!({"pane": id, "seq": seq, "event": event})) {
                Err(e) => self.refused(&live, seq, &e.message),
                Ok(asked) => {
                    let me = self.clone();
                    tokio::spawn(async move {
                        if let Err(e) = live.host.answer(asked, INPUT_WAIT).await {
                            me.refused(&live, seq, &e.message);
                        }
                    });
                }
            }
            return;
        }
        match f["op"].as_str().unwrap_or_default() {
            "context" => {
                let context = f["context"].take();
                let _ = live.host.notify("pane.context", json!({"pane": id, "context": context}));
            }
            "resend" => self.resend(&live),
            "get" => {
                let (Some(req), Some(path)) = (f["req"].as_u64(), f["path"].as_str()) else {
                    debug!("pane {id}: a get without req or path");
                    return;
                };
                self.serve(live, req, path.to_string());
            }
            "close" => {
                let reason = f["reason"].as_str().filter(|r| !r.is_empty()).unwrap_or("closed").to_string();
                self.close(&id, &reason, false, true);
            }
            other => debug!("pane {id}: control {other:?} ignored"),
        }
    }

    /// One `pane.open`. Its job lasts as long as the pane: done once it's closed, or failed with why
    /// it couldn't open. Cancelling the job closes the pane.
    pub async fn perform(self: &Arc<Self>, host: Option<Arc<Host>>, cmd: &Command) -> Outcome {
        let id = cmd.params["pane"].as_str().unwrap_or_default().to_string();
        let (live, mut notes) = match self.register(host, cmd) {
            Ok(r) => r,
            Err(why) => {
                warn!("pane.open refused: {why}");
                if valid_pane_id(&id) && !self.open.lock().unwrap().contains_key(&id) {
                    self.ctl(&id, "closed", json!({"reason": why}));
                }
                return Outcome { status: "failed", message: why, result: None };
            }
        };
        struct CloseOnDrop<'a>(&'a Panes, &'a str);
        impl Drop for CloseOnDrop<'_> {
            fn drop(&mut self) {
                self.0.close(self.1, "cancelled", true, true); // nothing when it's closed already
            }
        }
        let _guard = CloseOnDrop(self, &id);
        let mut closed = live.closed.subscribe();
        let opened = tokio::select! {
            r = self.open_one(&live, cmd) => r,
            _ = closed.wait_for(|c| *c) => Ok(()),
        };
        if let Err(why) = opened {
            warn!("pane {id} ({} {}) didn't open: {why}", live.ext, live.open);
            self.close(&id, &why, true, true);
            return Outcome { status: "failed", message: why, result: None };
        }
        loop {
            tokio::select! {
                biased;
                _ = closed.wait_for(|c| *c) => break,
                note = notes.recv() => match note {
                    Some(PaneNote::Note(method, p)) => self.note(&live, &method, p),
                    // why names the extension: "github stopped: exited with …"
                    Some(PaneNote::Stopped(why)) => self.close(&id, &why, true, false),
                    None => self.close(&id, &format!("{} stopped", live.ext), true, false),
                }
            }
        }
        let reason = live.reason.lock().unwrap().clone().unwrap_or_else(|| "closed".into());
        let seconds = live.opened.elapsed().as_secs();
        Outcome {
            status: "done",
            message: format!("{} {} closed after {seconds} s: {reason}", live.ext, live.open),
            result: Some(json!({
                "seconds": seconds,
                "inputs": live.inputs.load(Ordering::Relaxed),
                "sent": live.sent.load(Ordering::Relaxed),
                "dropped": live.dropped.load(Ordering::Relaxed),
            })),
        }
    }

    /// The open checked and the pane taken here, watched before the extension is asked, so nothing it
    /// sends while opening is lost.
    fn register(
        &self,
        host: Option<Arc<Host>>,
        cmd: &Command,
    ) -> Result<(Arc<Live>, mpsc::UnboundedReceiver<PaneNote>), String> {
        if let Some(m) = cmd.machine.as_deref().filter(|m| *m != self.machine) {
            return Err(format!("this pane is for machine {m}; this node is on {}", self.machine));
        }
        let p = &cmd.params;
        let id = p["pane"].as_str().unwrap_or_default();
        if !valid_pane_id(id) {
            return Err("pane: an id like pane_12".into());
        }
        let ext = p["extension"].as_str().unwrap_or_default();
        let open = p["open"].as_str().unwrap_or_default();
        let host = host.ok_or_else(|| format!("{ext} doesn't run on {}", self.machine))?;
        let decl = host.manifest.pane(open).ok_or_else(|| format!("{open:?} isn't one of {ext}'s panes"))?;
        let format = Format::parse(&decl.format)
            .ok_or_else(|| format!("{ext}'s {open} pane has the format {:?}: blocks, board or page", decl.format))?;
        let mut map = self.open.lock().unwrap();
        if map.contains_key(id) {
            return Err(format!("pane {id} is already open"));
        }
        if map.len() >= MAX_OPEN {
            return Err(format!("this node has {MAX_OPEN} panes open already: close one first"));
        }
        let notes = host.watch_pane(id);
        let live = Arc::new(Live {
            id: id.to_string(),
            ext: ext.to_string(),
            open: open.to_string(),
            format,
            host,
            out: Mutex::new(Out { content: None, next: 0 }),
            last_in: Mutex::new(None),
            closed: watch::channel(false).0,
            reason: Mutex::new(None),
            folder: OnceLock::new(),
            opened: Instant::now(),
            inputs: AtomicU64::new(0),
            sent: AtomicU64::new(0),
            dropped: AtomicU64::new(0),
        });
        map.insert(id.to_string(), live.clone());
        Ok((live, notes))
    }

    /// Asks the extension for it, then says `opened` and sends its first content.
    async fn open_one(&self, live: &Live, cmd: &Command) -> Result<(), String> {
        let host = &live.host;
        if !host.wait_ready(START_WAIT).await {
            return Err(format!("{} isn't running: {}", live.ext, host.error().unwrap_or_else(|| "starting".into())));
        }
        let p = &cmd.params;
        let ask = json!({"pane": live.id, "open": live.open, "target": p["target"], "context": p["context"],
                         "viewer": p["viewer"]});
        let asked = host.ask("pane.open", ask).map_err(|e| e.message)?;
        let mut answer = host.answer(asked, OPEN_WAIT).await.map_err(|e| e.message)?;
        let format = live.format.as_str();
        if let Some(said) = answer.get("format").and_then(Value::as_str).filter(|f| *f != format) {
            return Err(format!("{} opened it as {said}, and its manifest says {format}", live.ext));
        }
        let title = answer.get("title").and_then(Value::as_str).map(str::to_string);
        let decl_title = host.manifest.pane(&live.open).map(|d| d.title.clone()).unwrap_or_default();
        let title = short(&title.filter(|t| !t.is_empty()).unwrap_or(decl_title), 200);
        if live.format == Format::Page {
            let path = answer.get("path").and_then(Value::as_str).unwrap_or_default();
            if !valid_page_path(path) {
                return Err(format!("{} gave the page {path:?}: a file under the pane, never ..", live.ext));
            }
            let folder = page_folder(host, answer.get("folder").and_then(Value::as_str))?;
            let _ = live.folder.set(folder);
            self.ctl(&live.id, "opened", json!({"format": format, "title": title, "path": path}));
            return Ok(());
        }
        let content = answer.get_mut(format).map(Value::take).unwrap_or(Value::Null);
        // checked before `opened`, so a pane that can't be shown never looks open
        let (content, problems) = clean(live.format, content).map_err(|why| format!("{} sent {why}", live.ext))?;
        for p in problems.iter().take(5) {
            warn!("pane {}: {} sent {p}; left out", live.id, live.ext);
        }
        self.ctl(&live.id, "opened", json!({"format": format, "title": title}));
        let raw = serde_json::to_string(&content).expect("JSON always encodes");
        let mut out = live.out.lock().unwrap();
        out.content = Some(content);
        self.emit(live, &mut out, |seq| pane_frame(&live.id, seq, "set", format, &raw));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn blocks() -> Value {
        json!([
            {"type": "stack", "id": "top", "children": [
                {"type": "stat", "id": "count", "label": "Taps", "value": 0},
                {"type": "tabs", "id": "tabs", "tabs": [
                    {"id": "one", "title": "One", "children": [{"type": "text", "id": "deep", "markdown": "x"}]}]}]},
            {"type": "actions", "id": "plus", "buttons": [{"id": "plus", "title": "+"}]}
        ])
    }

    #[test]
    fn every_type_checks_and_bad_blocks_are_left_out() {
        let all = json!([
            {"type": "stack", "id": "s", "axis": "h", "gap": 8, "children": []},
            {"type": "tabs", "id": "t", "tabs": [{"id": "a", "title": "A", "children": []}], "selected": "a"},
            {"type": "text", "id": "x", "markdown": "**hi**"},
            {"type": "heading", "id": "h", "text": "PR 42", "level": 2, "subtitle": "open"},
            {"type": "stat", "id": "st", "label": "CI", "value": "green", "delta": -2, "tone": "good"},
            {"type": "meter", "id": "m", "label": "5 h", "value": 0.4, "max": 1, "note": "resets 14:00"},
            {"type": "table", "id": "tb", "columns": ["a"], "rows": [{"id": "r1", "a": 1}], "tap": true},
            {"type": "list", "id": "l", "items": [{"id": "i1", "title": "One"}], "more": true},
            {"type": "chart", "id": "c", "spec": {"version": 1}},
            {"type": "code", "id": "cd", "text": "fn x() {}", "language": "rust", "lines": [1, 2], "start": 1},
            {"type": "diff", "id": "d", "files": [{"path": "a.rs", "status": "modified", "patch": "@@"}]},
            {"type": "image", "id": "im", "file": "asset_12", "alt": "a still"},
            {"type": "timeline", "id": "tl", "events": [{"id": "e1", "who": "james", "markdown": "lgtm"}]},
            {"type": "actions", "id": "ac", "buttons": [{"id": "ok", "title": "Approve", "confirm": "Sure?"}]},
            {"type": "form", "id": "f", "fields": [{"id": "k", "kind": "secret-ref", "label": "Key"}], "submit": "Save"},
            {"type": "empty", "id": "e", "title": "Nothing yet"},
            {"type": "hologram", "id": "new", "whatever": 1}
        ]);
        let (out, problems) = clean(Format::Blocks, all.clone()).unwrap();
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(out, all);
        check(Format::Blocks, &out).unwrap();

        let bad = json!([
            {"type": "text", "id": "ok", "markdown": "kept"},
            {"type": "text", "id": "ok", "markdown": "a second ok"},
            {"type": "text", "markdown": "no id"},
            {"id": "notype"},
            {"type": "stack", "id": "s", "children": [{"type": "stat", "id": "bad", "label": "x"}, {"type": "empty", "id": "fine"}]},
            {"type": "actions", "id": "many", "buttons": (0..7).map(|i| json!({"id": format!("b{i}"), "title": "x"})).collect::<Vec<_>>()},
            {"type": "form", "id": "pw", "fields": [{"id": "p", "kind": "password"}]},
            {"type": "list", "id": "dup", "items": [{"id": "a", "title": "x"}, {"id": "a", "title": "y"}]},
            "a string"
        ]);
        let (out, problems) = clean(Format::Blocks, bad).unwrap();
        assert_eq!(
            out,
            json!([{"type": "text", "id": "ok", "markdown": "kept"},
                   {"type": "stack", "id": "s", "children": [{"type": "empty", "id": "fine"}]}])
        );
        assert_eq!(problems.len(), 8, "{problems:?}");
        assert!(problems.iter().any(|p| p.contains("a second block with the id \"ok\"")), "{problems:?}");
        assert!(problems.iter().any(|p| p.contains("password")), "{problems:?}");
        assert!(check(
            Format::Blocks,
            &json!([{"type": "text", "id": "a", "markdown": "x"}, {"type": "empty", "id": "a"}])
        )
        .is_err());
        assert!(clean(Format::Blocks, json!({"type": "stack", "id": "root"})).is_err(), "blocks are a list");
    }

    #[test]
    fn content_over_the_limit_is_refused() {
        let big = json!([{"type": "text", "id": "t", "markdown": "x".repeat(MAX_CONTENT)}]);
        assert!(clean(Format::Blocks, big.clone()).unwrap_err().contains("over the"));
        assert!(check(Format::Blocks, &big).is_err());
    }

    #[test]
    fn boards_keep_their_good_items() {
        let board = json!({
            "project": {"key": "ALA", "title": "Spark", "leading_tool": "linear"},
            "states": [{"name": "In QA", "category": "review"}, {"name": "Doing", "category": "started"}],
            "items": [
                {"id": "lin_1", "ref": "ALA-1", "title": "One", "state": "In QA", "category": "review", "rank": "a0"},
                {"id": "lin_1", "title": "Again"},
                {"id": "lin_2", "title": "Two", "category": "started"},
                {"title": "No id"}],
            "groups": {"sprints": []}});
        let (out, problems) = clean(Format::Board, board).unwrap();
        assert_eq!(out["items"].as_array().unwrap().len(), 1);
        assert_eq!(out["states"], json!([{"name": "In QA", "category": "review"}]));
        assert_eq!(problems.len(), 4, "{problems:?}");
        check(Format::Board, &out).unwrap();
        assert!(clean(Format::Board, json!({"project": {}})).is_err(), "a board has items");
        assert!(clean(Format::Board, json!([])).is_err());
    }

    #[test]
    fn patches_go_by_id_and_apply_whole() {
        let mut c = blocks();
        // a field there before or not (add), deep in tabs, and a plain pointer from the top
        apply(
            &mut c,
            Format::Blocks,
            vec![
                json!({"op": "add", "path": "/b/count/value", "value": 3}),
                json!({"op": "add", "path": "/b/count/tone", "value": "good"}),
                json!({"op": "replace", "path": "/b/deep/markdown", "value": "y"}),
                json!({"op": "add", "path": "/blocks/-", "value": {"type": "empty", "id": "end"}}),
            ],
        )
        .unwrap();
        assert_eq!(c[0]["children"][0]["value"], 3);
        assert_eq!(c[0]["children"][0]["tone"], "good");
        assert_eq!(c[0]["children"][1]["tabs"][0]["children"][0]["markdown"], "y");
        assert_eq!(c[2]["id"], "end");

        // a block by its id alone: replaced, inserted before, removed
        apply(
            &mut c,
            Format::Blocks,
            vec![json!({"op": "replace", "path": "/b/plus", "value": {"type": "empty", "id": "plus"}})],
        )
        .unwrap();
        assert_eq!(c[1], json!({"type": "empty", "id": "plus"}));
        apply(
            &mut c,
            Format::Blocks,
            vec![json!({"op": "add", "path": "/b/plus", "value": {"type": "empty", "id": "before"}})],
        )
        .unwrap();
        assert_eq!(c[1]["id"], "before");
        apply(&mut c, Format::Blocks, vec![json!({"op": "remove", "path": "/b/before"})]).unwrap();
        assert_eq!(c[1]["id"], "plus");

        // all or nothing: a later op that fails, or a result that doesn't check, undoes the earlier ones
        let before = c.clone();
        for ops in [
            vec![
                json!({"op": "add", "path": "/b/count/value", "value": 9}),
                json!({"op": "replace", "path": "/b/missing/x", "value": 1}),
            ],
            vec![json!({"op": "remove", "path": "/b/count/label"})],
            vec![json!({"op": "add", "path": "/b/top/children/0", "value": {"type": "empty", "id": "plus"}})],
            vec![json!({"op": "move", "from": "/b/count", "path": "/b/plus"})],
            vec![json!({"op": "test", "path": "/b/count/value", "value": 3})],
            vec![json!({"op": "replace", "path": "/b/count/nothing", "value": 1})],
            vec![json!({"op": "add", "path": "/b/top/children/9", "value": {"type": "empty", "id": "far"}})],
            vec![json!({"op": "add", "path": "/b/top/children/01", "value": {"type": "empty", "id": "zero"}})],
            vec![json!({"op": "add", "path": "/other/x", "value": 1})],
            vec![json!({"op": "add", "path": "/blocks", "value": []})],
            vec![json!({"op": "add", "path": "/b/count/value"})],
            vec![
                json!({"op": "add", "path": "/b/count/value", "value": 1}),
                json!({"op": "add", "path": "/b/deep/markdown", "value": "x".repeat(MAX_CONTENT)}),
            ],
            vec![],
        ] {
            assert!(apply(&mut c, Format::Blocks, ops.clone()).is_err(), "{ops:?}");
            assert_eq!(c, before, "{ops:?} left a change");
        }
    }

    #[test]
    fn board_patches_go_by_item_and_from_the_top() {
        let mut b = json!({"states": [{"name": "Done", "category": "done"}],
                           "items": [{"id": "lin_1", "title": "One", "state": "In Progress", "category": "active"}]});
        apply(
            &mut b,
            Format::Board,
            vec![
                json!({"op": "add", "path": "/i/lin_1/state", "value": "Done"}),
                json!({"op": "replace", "path": "/i/lin_1/category", "value": "done"}),
                json!({"op": "add", "path": "/board/items/-", "value": {"id": "lin_2", "title": "Two"}}),
            ],
        )
        .unwrap();
        assert_eq!(b["items"][0]["state"], "Done");
        assert_eq!(b["items"][1]["id"], "lin_2");
        let before = b.clone();
        assert!(apply(
            &mut b,
            Format::Board,
            vec![json!({"op": "add", "path": "/i/lin_1/category", "value": "started"})]
        )
        .is_err());
        assert!(
            apply(&mut b, Format::Board, vec![json!({"op": "add", "path": "/b/lin_1/title", "value": "x"})]).is_err()
        );
        assert!(apply(
            &mut b,
            Format::Board,
            vec![json!({"op": "add", "path": "/board/items/-", "value": {"id": "lin_1", "title": "dup"}})]
        )
        .is_err());
        assert_eq!(b, before);
        apply(&mut b, Format::Board, vec![json!({"op": "remove", "path": "/i/lin_2"})]).unwrap();
        assert_eq!(b["items"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn page_files_come_only_from_the_folder() {
        let dir = std::env::temp_dir().join(format!("mbn-pagefiles-{}", std::process::id()));
        let folder = dir.join("pages");
        std::fs::create_dir_all(folder.join("css")).unwrap();
        std::fs::write(folder.join("index.html"), "<p>hi</p>").unwrap();
        std::fs::write(folder.join("css/a.css"), "p{}").unwrap();
        std::fs::write(dir.join("secret.txt"), "no").unwrap();
        let _ = std::os::unix::fs::symlink(dir.join("secret.txt"), folder.join("link.txt"));
        let folder = folder.canonicalize().unwrap();
        assert_eq!(read_page_file(&folder, "index.html").unwrap(), (b"<p>hi</p>".to_vec(), "text/html; charset=utf-8"));
        assert_eq!(read_page_file(&folder, "/css/a.css").unwrap().1, "text/css; charset=utf-8");
        for bad in ["../secret.txt", "css/../../secret.txt", "link.txt", "css", "nope.js", ""] {
            assert_eq!(read_page_file(&folder, bad), Err(404), "{bad}");
        }
        assert_eq!(mime_of(Path::new("a.WOFF2")), "font/woff2");
        assert_eq!(mime_of(Path::new("a")), "application/octet-stream");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ids_and_page_paths() {
        assert!(
            valid_pane_id("pane_12")
                && !valid_pane_id("pane_")
                && !valid_pane_id("pane_1x")
                && !valid_pane_id("term_1")
        );
        assert!(valid_page_path("pages/index.html") && valid_page_path("_a/b.js"));
        assert!(
            !valid_page_path("../x") && !valid_page_path("a/../b") && !valid_page_path("/abs") && !valid_page_path("")
        );
    }
}
