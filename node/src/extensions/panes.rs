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
//!   Ids are unique and blocks checked wherever `/b/<id>` can reach them (every block's `children`
//!   and its `tabs`' `children`, whatever its type), and content nests at most [`MAX_JSON_DEPTH`] deep.
//! - **Opening:** the extension's answer to `pane.open` comes in order with what it sends, so what came
//!   before it, older than its content, is dropped (a title stands in for an answer without one).
//! - **Inputs** become `pane.input` requests, sent in the order they came. An error answer is the apps'
//!   `refused {input, reason}`. `context` and `close` become the `pane.context` and `pane.close`
//!   notifications.
//! - **`seq`:** one counter per pane for the `pane` frames the node sends, from 0. An app's input whose
//!   seq isn't above the last one taken is dropped.
//! - **Fast** (James, 5179 [5216]): nothing on a frame's path touches the disk or waits on another
//!   pane, and a patch goes out as soon as it has applied.
//! - **Never piling up** (shipwright, 5179 [5294]): while more than [`BACKLOG`] waits to go to core, a
//!   pane's sets and patches change only the content it keeps, and one `set` goes once there's room. A
//!   pane holds a few of its extension's notifications; past that the node reads no more of the
//!   extension's output until it's taken them. Dropped frames are logged once every few seconds.
//! - **Pages** (shipwright, 5179 [5267], [5271]): the app asks for each file with `pane_ctl {op: "get",
//!   path, req}`; the node answers with `pane {op: "file", req, path, status, type, part, last, data}`,
//!   `data` base64 in parts of at most [`PART`] bytes. Only regular files under the pane's folder (the
//!   `folder` its open answered: in the extension's package, a folder its permissions list, relative
//!   ones the package's, or a folder inside its state folder; the package when it gave none), symlinks
//!   resolved before that's checked and none followed after, no part of the path starting with `.`;
//!   404 for anything else, 413 for a file over [`MAX_FILE`]. Files are read off the frame path a part
//!   at a time, [`SERVES`] at once, and wait while the stream is backed up (sooner than a pane's changes
//!   do), so the pane's patches never queue behind them.
//! - **Closing:** when either side says so, when the extension stops, or when the stream drops (core
//!   closes the pane then too). The job lasts as long as the pane, as `terminal.open`'s does. Logs say
//!   which pane and how many frames, never what's in them.
//! - **Video** (docs/dev/video.md; James, #extensions "Cam", thread 11576): opens only with a key of its own,
//!   from an open one of the person's devices signed (checked by terminals.rs, which keeps the key from the
//!   extension). The extension answers `{format: "video", title, video: {codec, width, height, fps}}`;
//!   `opened` carries `video` and where the node can be reached (`direct`, as a terminal's), and `pane_ctl
//!   direct` follows once iroh is up or its relay changes, and with `on` when the first path attaches and the
//!   last one goes. Its `pane.frame`s go sealed on its direct paths only (video.rs), the newest of them, never
//!   through core; one over 4 MiB is dropped and logged once. The extension hears `pane.viewers {attached}`
//!   when the paths attached change, and the app's hints as `pane.input {kind: "hint"}`. With no path attached
//!   for 60 s it closes (`no_viewer`), and every close says `bytes_down` to core.
//! - **Call** (docs/dev/call.md; VOICE-5): opens as a video pane does, its key of kind `call`. The extension
//!   answers `{format: "call", title, call: {down, up}}`, each `{codec: "opus", rate, channels}` with a rate
//!   Opus takes; `opened` carries `call` and `direct`. Its `pane.audio`, `pane.flush` and `pane.event` go
//!   sealed on its direct paths only (call.rs, from the extension's reading task), and the app's mic and
//!   controls come back to it as `pane.mic` and `pane.input`; `pane.viewers` and `no_viewer` as a video
//!   pane's, and every close says `bytes_down` and `bytes_up` to core.

use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use serde_json::{json, Map, Value};
use tokio::sync::{mpsc, watch, Notify, Semaphore};
use tokio::time::Instant;
use tracing::{debug, info, warn};

use super::host::{Host, PaneNote};
use crate::call::Call;
use crate::jobparams;
use crate::jobs::Outcome;
use crate::proto::Command;
use crate::stream::{Stream, MAX_FRAME};
use crate::types::pointman::v1::{PaneOpenParams, PaneOpenResult};
use crate::video::{self, Video};

/// The command kind this module answers.
pub const OPEN_KIND: &str = "pane.open";
/// A pane's content, as JSON: the stream's frame limit, less room for the frame around it.
pub const MAX_CONTENT: usize = MAX_FRAME - 1024;
/// At most this many panes open on a node at once.
pub const MAX_OPEN: usize = 64;
/// A page's file, at most; and the most of one a `file` frame carries (its base64 under the frame limit).
pub const MAX_FILE: u64 = 64 << 20;
pub const PART: usize = 704 << 10;
/// While this much waits to go to core, a pane's changes are kept and not sent: one `set` goes once it's
/// below (terminals' output waits at the same).
const BACKLOG: usize = 4 << 20;
/// A page's file waits to send its next part at this, lower, so a pane's changes always go first.
const FILE_BACKLOG: usize = 1 << 20;
/// A page's files read at once: each holds one part in memory, never the whole file.
const SERVES: usize = 4;
/// How often a pane whose changes wait looks for room on the stream.
const FLUSH_EVERY: Duration = Duration::from_millis(20);
/// A pane's dropped frames are logged at most this often.
const WARN_EVERY: Duration = Duration::from_secs(5);
/// How long an extension has to answer `pane.open`, and an input.
const OPEN_WAIT: Duration = Duration::from_secs(30);
const INPUT_WAIT: Duration = Duration::from_secs(60);
/// How long a pane waits for its extension to be running.
const START_WAIT: Duration = Duration::from_secs(10);
/// The rates Opus takes, the only ones a call's sound may have (docs/dev/call.md).
const OPUS_RATES: [u64; 5] = [8000, 12000, 16000, 24000, 48000];
/// Remote control's input (docs/dev/panes.md, "Remote control"; EXT-58): the pointer, scrolling, keys and pasted
/// text, passed on only while a grant holds, a video pane's too.
const CONTROL_INPUTS: [&str; 4] = ["pointer", "scroll", "key", "text"];
/// How long an extension has to say whether it can take control (`pane.control`).
const CONTROL_WAIT: Duration = Duration::from_secs(10);
/// Each grant's number, so its end ends only it.
static GRANTS: AtomicU64 = AtomicU64::new(0);

/// The most operations one patch carries (core's too).
const MAX_OPS: usize = 1000;
/// Blocks inside blocks, at most.
const MAX_DEPTH: usize = 32;
/// How deep a pane's content nests as JSON, at most (core's MAX_DEPTH): `[]` is 1 deep.
const MAX_JSON_DEPTH: usize = 64;
const MAX_ID: usize = 128;
/// A board's categories (projects.md): the apps' columns.
const CATEGORIES: [&str; 7] = ["triage", "backlog", "todo", "active", "review", "done", "dropped"];
/// What a form's field may be. Never a secret: `secret-ref` names a vault item for the app's own sheet.
const FIELD_KINDS: [&str; 5] = ["text", "secret-ref", "select", "toggle", "number"];
/// A waterfall's spans: what each is, how it's going, how many, and how much of its input and output it shows.
const SPAN_KINDS: [&str; 5] = ["agent", "run", "llm", "tool", "task"];
const SPAN_STATES: [&str; 3] = ["running", "ok", "error"];
const MAX_SPANS: usize = 10_000;
const SPAN_TEXT: usize = 300;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Blocks,
    Board,
    Page,
    Video,
    Call,
}

impl Format {
    pub fn parse(s: &str) -> Option<Format> {
        match s {
            "blocks" => Some(Format::Blocks),
            "board" => Some(Format::Board),
            "page" => Some(Format::Page),
            "video" => Some(Format::Video),
            "call" => Some(Format::Call),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Format::Blocks => "blocks",
            Format::Board => "board",
            Format::Page => "page",
            Format::Video => "video",
            Format::Call => "call",
        }
    }
}

/// A pane's id as core makes them: `pane_` and its number.
pub fn valid_pane_id(id: &str) -> bool {
    id.strip_prefix("pane_").is_some_and(|n| (1..=18).contains(&n.len()) && n.bytes().all(|b| b.is_ascii_digit()))
}

/// A page's file, under its pane: core's PAGE_PATH, no leading `/` (core never forwards one), and no
/// part that starts with `.` (`..`, `.env`) or is empty.
pub fn valid_page_path(p: &str) -> bool {
    let ok_char = |c: char| c.is_ascii_alphanumeric() || "_./-".contains(c);
    (1..=256).contains(&p.len())
        && p.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
        && p.chars().all(ok_char)
        && p.split('/').all(|part| !part.is_empty() && !part.starts_with('.'))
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

/// A number that can't be below 0: a time in ms, a cost, a count.
fn is_amount(v: &Value) -> bool {
    v.as_f64().is_some_and(|n| n >= 0.0)
}

/// One of a waterfall's spans, given the ids of the spans before it. Only what the apps' tree and bars rely on:
/// a live trace's spans can start out of order, or end a ms before they start, and a patch that didn't check
/// would leave every later one's index wrong.
fn span(s: &Map<String, Value>, before: &HashSet<&str>) -> Result<(), String> {
    let field = |k: &str, ok: fn(&Value) -> bool, need: bool, want: &str| match s.get(k) {
        None | Some(Value::Null) if !need => Ok(()),
        Some(v) if ok(v) => Ok(()),
        _ => Err(format!("{k} must be {want}")),
    };
    field("kind", |v| v.as_str().is_some_and(|k| SPAN_KINDS.contains(&k)), true, "agent, run, llm, tool or task")?;
    field("name", is_text, true, "text")?;
    field("state", |v| v.as_str().is_some_and(|k| SPAN_STATES.contains(&k)), true, "running, ok or error")?;
    field("start_ms", is_amount, true, "a number of ms, 0 or more")?;
    field("end_ms", is_amount, false, "null or a number of ms, 0 or more")?;
    for k in ["detail", "agent", "model", "service"] {
        field(k, is_text, false, "text")?;
    }
    for k in ["cost_usd", "tokens_in", "tokens_out", "tokens_cached"] {
        field(k, is_amount, false, "null or a number, 0 or more")?;
    }
    for k in ["input", "output"] {
        field(
            k,
            |v| v.as_str().is_some_and(|t| t.chars().count() <= SPAN_TEXT),
            false,
            "text of at most 300 characters",
        )?;
    }
    match s.get("parent") {
        None | Some(Value::Null) => Ok(()),
        Some(Value::String(p)) if before.contains(p.as_str()) => Ok(()),
        Some(p) => Err(format!("parent {p} must be null or a span before it")),
    }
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
    // a diff's (or a review's) files, each with its path
    let files = || match b.get("files").and_then(Value::as_array) {
        Some(files) if files.iter().all(|f| f.get("path").is_some_and(Value::is_string)) => Ok(()),
        Some(_) => Err(bad("files", "a list of files, each with a path")),
        None => Err(bad("files", "a list")),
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
            files()?;
            opt("lines", Value::is_array, "a list")
        }
        // the diff block's files, with the review's comments as threads on their lines, its rounds, and what a
        // send posts (docs/dev/review.md, "The review block"; EXT-16)
        "review" => {
            has("review", is_text, "text")?;
            has("rev", Value::is_u64, "a whole number")?;
            has("files_rev", Value::is_u64, "a whole number")?;
            files()?;
            let each = |k: &str, max: usize, ok: fn(&Map<String, Value>) -> bool, want: &str| match b.get(k) {
                None | Some(Value::Null) => Ok(()),
                Some(Value::Array(l)) if l.len() <= max && l.iter().all(|x| x.as_object().is_some_and(ok)) => Ok(()),
                _ => Err(bad(k, &format!("a list of at most {max} {want}"))),
            };
            each(
                "threads",
                10_000,
                |t| {
                    t.get("path").is_some_and(Value::is_string)
                        && ["line", "end"].iter().all(|k| t.get(*k).is_some_and(Value::is_u64))
                },
                "threads, each with a path, line and end",
            )?;
            each("rounds", 1_000, |r| r.get("state").is_some_and(Value::is_string), "rounds, each with a state")?;
            opt("waiting", Value::is_u64, "a whole number")?;
            opt(
                "outbox",
                |v| {
                    v.get("key").is_some_and(Value::is_string)
                        && v.get("thread").is_some_and(Value::is_u64)
                        && v.get("text").is_some_and(Value::is_string)
                },
                "null or a post: key, thread and text",
            )
        }
        // agents' work as timed spans, live: a tree of agents, runs, model and tool calls (docs/dev/panes.md, "The
        // waterfall block"; EXT-54). Spans only append, each after its parent
        "waterfall" => {
            has("title", is_text, "text")?;
            has("state", |v| v == "live" || v == "done", "live or done")?;
            opt("started", is_text, "an ISO time")?;
            opt("compact", Value::is_boolean, "true or false")?;
            opt("thread", Value::is_u64, "a thread's id")?;
            opt(
                "totals",
                |v| v.as_object().is_some_and(|t| t.values().all(|n| n.is_null() || is_amount(n))),
                "an object of numbers, none below 0",
            )?;
            let spans = b.get("spans").and_then(Value::as_array).ok_or_else(|| bad("spans", "a list"))?;
            if spans.len() > MAX_SPANS {
                return Err(bad("spans", &format!("at most {MAX_SPANS}")));
            }
            let mut before = HashSet::new();
            for (n, s) in spans.iter().enumerate() {
                let o = s.as_object().ok_or_else(|| bad("spans", "a list of objects"))?;
                let sid = id_of(o.get("id")).ok_or_else(|| format!("{ty} block {id:?}: spans/{n} has no id"))?;
                span(o, &before).map_err(|why| format!("{ty} block {id:?}: spans/{n} ({sid:?}): {why}"))?;
                if !before.insert(sid) {
                    return Err(format!("{ty} block {id:?}: spans/{n}: a second span with the id {sid:?}"));
                }
            }
            Ok(())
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
        "credential" => {
            has("form", is_text, "one of the extension's [[credentials]] forms")?;
            opt("title", is_text, "text")?;
            opt("label", is_text, "text")
        }
        "empty" => {
            opt("title", is_text, "text")?;
            opt("note", is_text, "text")
        }
        // a newer block than this node knows: the apps draw one they don't know as `empty`
        _ => Ok(()),
    }
}

/// A block's lists of child blocks, whatever its type: its `children`, and each of its `tabs`'
/// `children`. The same tree `/b/<id>` searches ([`find_block`]), so ids are unique and blocks checked
/// wherever a patch can reach them, in a block type the node doesn't know too (shipwright, 5179 [5294]).
fn child_lists_mut(b: &mut Map<String, Value>) -> Vec<&mut Vec<Value>> {
    let mut lists = vec![];
    for (k, v) in b.iter_mut() {
        match (k.as_str(), v) {
            ("children", Value::Array(children)) => lists.push(children),
            ("tabs", Value::Array(tabs)) => {
                lists.extend(tabs.iter_mut().filter_map(|t| t.get_mut("children").and_then(Value::as_array_mut)))
            }
            _ => {}
        }
    }
    lists
}

fn child_lists(b: &Map<String, Value>) -> impl Iterator<Item = &Vec<Value>> {
    let tabs = b.get("tabs").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
    let in_tabs = tabs.iter().filter_map(|t| t.get("children").and_then(Value::as_array));
    b.get("children").and_then(Value::as_array).into_iter().chain(in_tabs)
}

/// Whether `v` nests deeper than `max` as JSON (`[]` and `{}` are 1 deep), looking no further down.
fn deeper_than(v: &Value, max: usize) -> bool {
    match v {
        Value::Array(a) => max == 0 || a.iter().any(|x| deeper_than(x, max - 1)),
        Value::Object(o) => max == 0 || o.values().any(|x| deeper_than(x, max - 1)),
        _ => false,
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
    if deeper_than(&content, MAX_JSON_DEPTH) {
        return Err(format!("content nested more than {MAX_JSON_DEPTH} deep"));
    }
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
        Format::Video => return Err("a video pane has no content: its frames go direct".into()),
        Format::Call => return Err("a call pane has no content: its sound goes direct".into()),
    }
    let size = json_size(&content);
    if size > MAX_CONTENT {
        return Err(format!("{size} bytes, over the {MAX_CONTENT} a pane may hold (a pane that needs more is a page)"));
    }
    Ok((content, problems))
}

/// The first problem in content as it is, or none: what a patch's result must pass.
pub fn check(format: Format, content: &Value) -> Result<(), String> {
    if deeper_than(content, MAX_JSON_DEPTH) {
        return Err(format!("content nested more than {MAX_JSON_DEPTH} deep"));
    }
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
        Format::Video => return Err("a video pane has no content".into()),
        Format::Call => return Err("a call pane has no content".into()),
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

/// A pane's content as its own task keeps it (no other task touches it): what the apps have, or will
/// once the stream has room.
#[derive(Default)]
struct View {
    /// Blocks (a list) or a board. None for a page, and until it's opened.
    content: Option<Value>,
    /// Changed since the apps last had all of it: one `set` goes once the stream has room.
    dirty: bool,
}

struct Live {
    id: String,
    ext: String,
    open: String,
    /// What it was opened on, and for whom: what the node claims it by when the stream comes back.
    target: Value,
    person: Value,
    /// The stream dropped and it's waiting for it to come back: nothing of it is sent until it's resumed.
    held: AtomicBool,
    format: Format,
    host: Arc<Host>,
    /// The seq of the next `pane` frame. Held only while a built frame is handed to the stream, so
    /// frames leave in seq order.
    next: Mutex<u64>,
    /// The apps asked for all of it again: the pane's task sends it, woken by `wake`.
    resend: AtomicBool,
    wake: Notify,
    /// The last input seq taken from the apps.
    last_in: Mutex<Option<u64>>,
    closed: watch::Sender<bool>,
    reason: Mutex<Option<String>>,
    /// A page's folder, resolved: the only place its files come from.
    folder: OnceLock<PathBuf>,
    /// A page's files being read now, at most [`SERVES`].
    serving: Semaphore,
    /// When a line about its dropped frames was last logged, and how many weren't since.
    warned: Mutex<(Option<Instant>, u64)>,
    opened: Instant,
    inputs: AtomicU64,
    sent: AtomicU64,
    dropped: AtomicU64,
    /// A video pane's frames and paths, once its key checked.
    video: OnceLock<Arc<Video>>,
    /// A call pane's sound and paths, the same.
    call: OnceLock<Arc<Call>>,
    /// The thread its open named (`context.thread`, `thr_<id>`): a call's agents join in it (VOICE-6).
    thread: Option<u64>,
    /// Said once: the extension sent a frame over 4 MiB.
    too_big: AtomicBool,
    /// Who controls it now, until when (EXT-58).
    control: Mutex<Option<Grant>>,
}

/// A grant to control a pane, as its node keeps it.
struct Grant {
    until: i64,
    by: String,
    device: String,
    n: u64,
}

fn unix_now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

impl Live {
    fn controlled(&self) -> bool {
        self.control.lock().unwrap().as_ref().is_some_and(|g| g.until > unix_now())
    }
}

/// Whether the Pointman app is open on this machine (its process, or POINTMAN_APP_PROCESS's in tests): a pane is
/// controlled only then, so whoever's at it sees it is.
#[cfg(not(test))]
fn pointman_open() -> bool {
    let name = crate::config::env("APP_PROCESS").map(|n| n.to_string_lossy().into_owned());
    let name = name.filter(|n| !n.is_empty()).unwrap_or_else(|| "Pointman".into());
    crate::footprint::processes().iter().any(|p| p.name == name)
}

#[cfg(test)]
static TEST_APP_OPEN: AtomicBool = AtomicBool::new(true);

#[cfg(test)]
fn pointman_open() -> bool {
    TEST_APP_OPEN.load(Ordering::Relaxed)
}

pub struct Panes {
    stream: Arc<Stream>,
    machine: String,
    open: Mutex<HashMap<String, Arc<Live>>>,
    /// Video and call panes' keys, listener and iroh: terminals' ([`Panes::set_terminals`]).
    terminals: OnceLock<Arc<crate::terminals::Terminals>>,
    /// How long a video or call pane stays with no path attached (60 s; tests say less).
    no_viewer: OnceLock<Duration>,
    /// Told each call pane that closes: its agents' live sessions leave (VOICE-6).
    call_closed: OnceLock<CallClosed>,
}

/// What's told a call pane's id as it closes.
pub type CallClosed = Arc<dyn Fn(&str) + Send + Sync>;

/// A thread's id as a pane's context names it: `thr_<id>`, or the number.
fn thread_id(v: Option<&str>) -> Option<u64> {
    v?.strip_prefix("thr_")?.parse().ok().filter(|t| *t > 0)
}

/// What a video or call pane's task keeps of its paths.
struct Watching {
    events: mpsc::UnboundedReceiver<video::Event>,
    /// Paths attached, as last heard.
    viewers: usize,
    /// When it closes for want of a viewer, while none is attached.
    alone_until: Option<Instant>,
    /// The next hint's seq, the node's own count for the pane.
    hints: u64,
}

/// Forgets a request to the extension once nothing waits for its answer (a pane closed while opening).
struct Forget<'a>(&'a Host, u64);

impl Drop for Forget<'_> {
    fn drop(&mut self) {
        self.0.forget(self.1);
    }
}

/// A page's folder: the one its extension named, or its package. It has to be inside the package, a
/// folder its permissions list, or a folder inside its state folder (never that folder itself, where the
/// node keeps its log and checkpoints). Relative names, the folder's and the permissions', are under
/// the package, never the node's working folder (`/` under launchd; shipwright, 5179 [5296]).
fn page_folder(host: &Host, named: Option<&str>) -> Result<PathBuf, String> {
    let in_package = |f: &str| host.root.join(crate::config::expand(Path::new(f)));
    let folder = named.filter(|f| !f.is_empty()).map(in_package).unwrap_or_else(|| host.root.clone());
    let real = folder.canonicalize().ok().filter(|f| f.is_dir());
    let real = real.ok_or_else(|| format!("{}'s page folder {} isn't a folder", host.id, folder.display()))?;
    let mut homes = vec![host.root.clone()];
    homes.extend(host.manifest.permissions.folders.iter().map(|f| in_package(f)));
    let in_state = host.state_dir.canonicalize().is_ok_and(|s| real.starts_with(&s) && real != s);
    if in_state || homes.iter().filter_map(|h| h.canonicalize().ok()).any(|h| real.starts_with(h)) {
        Ok(real)
    } else {
        Err(format!("{}'s page folder {} isn't one of its own", host.id, folder.display()))
    }
}

/// One of a page's files, open: read a part at a time, and never past the size it had when opened.
struct PageFile {
    file: std::io::Take<std::fs::File>,
    mime: &'static str,
}

impl PageFile {
    /// The file, or the status to answer (404, 413).
    fn open(folder: &Path, path: &str) -> Result<PageFile, u16> {
        use std::os::unix::fs::OpenOptionsExt;
        if !valid_page_path(path) {
            return Err(404);
        }
        // symlinks resolved first, so none leads out of the folder
        let real = folder.join(path).canonicalize().map_err(|_| 404u16)?;
        if !real.starts_with(folder) {
            return Err(404);
        }
        // the path checked, as it is now: a link put there since isn't followed, and a FIFO isn't waited on
        let file = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(&real)
            .map_err(|_| 404u16)?;
        // what's checked is what's open
        let meta = file.metadata().map_err(|_| 404u16)?;
        if !meta.is_file() {
            return Err(404);
        }
        if meta.len() > MAX_FILE {
            return Err(413);
        }
        Ok(PageFile { file: file.take(meta.len()), mime: mime_of(&real) })
    }

    /// The next part, at most [`PART`] bytes, and whether it's the last: short when the file shrank.
    fn next_part(&mut self) -> std::io::Result<(Vec<u8>, bool)> {
        let mut part = Vec::with_capacity(PART.min(self.file.limit() as usize));
        (&mut self.file).take(PART as u64).read_to_end(&mut part)?;
        let last = part.len() < PART || self.file.limit() == 0;
        Ok((part, last))
    }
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

/// A `pane` frame but its seq, which [`Panes::emit`] adds last as it's sent: `{"t":"pane","id":…,
/// "op":…,"<key>":<value>,"seq":`. Built outside the pane's lock: a set can be a megabyte.
fn frame(id: &str, op: &str, key: &str, value: &impl serde::Serialize) -> String {
    let mut f = format!(r#"{{"t":"pane","id":{},"op":"{op}","{key}":"#, Value::from(id)).into_bytes();
    serde_json::to_writer(&mut f, value).expect("JSON always encodes");
    f.extend_from_slice(br#","seq":"#);
    f.reserve(24);
    String::from_utf8(f).expect("JSON is UTF-8")
}

/// The same for a frame of several fields (`refused`, `file`), given as an object.
fn frame_of(id: &str, op: &str, fields: Value) -> String {
    let mut f = json!({"t": "pane", "id": id, "op": op});
    if let (Some(f), Value::Object(more)) = (f.as_object_mut(), fields) {
        f.extend(more);
    }
    let mut f = f.to_string();
    f.pop(); // its closing brace: the seq goes last
    f.push_str(r#","seq":"#);
    f.reserve(24);
    f
}

fn short(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// A video pane's `video`, as its extension answered `pane.open`: `{codec: "mjpeg", width, height, fps}` and,
/// when it has sound, `audio: {codec: "aac", rate, channels}`, each checked, nothing else passed on.
fn video_shape(v: Option<&Value>) -> Result<Value, String> {
    let v = v.filter(|v| v.is_object()).ok_or("no video: {codec, width, height, fps}")?;
    if v["codec"] != "mjpeg" {
        return Err(format!("the codec {}: mjpeg is the one", v["codec"]));
    }
    let dim = |k: &str| v[k].as_u64().filter(|n| (1..=u64::from(u16::MAX)).contains(n));
    let (Some(width), Some(height)) = (dim("width"), dim("height")) else {
        return Err("a video's width and height: 1–65535".into());
    };
    if !v["fps"].as_f64().is_some_and(|f| f > 0.0 && f <= 240.0) {
        return Err("a video's fps: above 0, at most 240".into());
    }
    let mut shape = json!({"codec": "mjpeg", "width": width, "height": height, "fps": v["fps"]});
    match v.get("audio").filter(|a| !a.is_null()) {
        None => {}
        Some(a) => {
            let rate = a["rate"].as_u64().filter(|r| (8000..=96000).contains(r));
            let channels = a["channels"].as_u64().filter(|c| matches!(c, 1 | 2));
            match (a["codec"].as_str(), rate, channels) {
                (Some("aac"), Some(rate), Some(channels)) => {
                    shape["audio"] = json!({"codec": "aac", "rate": rate, "channels": channels})
                }
                _ => return Err("a video's audio: {codec: \"aac\", rate 8000–96000, channels 1 or 2}".into()),
            }
        }
    }
    Ok(shape)
}

/// A call pane's `call`, as its extension answered `pane.open`: `{down, up}`, each `{codec: "opus", rate,
/// channels}` with a rate Opus takes (8, 12, 16, 24 or 48 kHz) and 1 or 2 channels, nothing else passed on.
fn call_shape(v: Option<&Value>) -> Result<Value, String> {
    let v = v.filter(|v| v.is_object()).ok_or("no call: {down, up}")?;
    let way = |k: &str| {
        let a = &v[k];
        let rate = a["rate"].as_u64().filter(|r| OPUS_RATES.contains(r));
        let channels = a["channels"].as_u64().filter(|c| matches!(c, 1 | 2));
        match (a["codec"].as_str(), rate, channels) {
            (Some("opus"), Some(rate), Some(channels)) => {
                Ok(json!({"codec": "opus", "rate": rate, "channels": channels}))
            }
            _ => Err(format!(
                "a call's {k}: {{codec: \"opus\", rate 8000, 12000, 16000, 24000 or 48000, channels 1 or 2}}"
            )),
        }
    };
    Ok(json!({"down": way("down")?, "up": way("up")?}))
}

impl Panes {
    pub fn new(stream: Arc<Stream>, machine: String) -> Arc<Panes> {
        Arc::new(Panes {
            stream,
            machine,
            open: Mutex::default(),
            terminals: OnceLock::new(),
            no_viewer: OnceLock::new(),
            call_closed: OnceLock::new(),
        })
    }

    /// What's told each call pane that closes (once: the extensions' live sessions).
    pub fn on_call_closed(&self, f: CallClosed) {
        let _ = self.call_closed.set(f);
    }

    /// The thread of `ext`'s open call pane `pane`, for its agents to join a call in (VOICE-6): only its own, only
    /// a call whose key checked, only one whose open named a thread.
    pub fn call_thread(&self, pane: &str, ext: &str) -> Result<u64, String> {
        let live =
            self.open.lock().unwrap().get(pane).cloned().ok_or_else(|| format!("no pane {pane:?} is open here"))?;
        if live.ext != ext {
            return Err(format!("pane {pane} is {}'s, not {ext}'s", live.ext));
        }
        if live.format != Format::Call || live.call.get().is_none() || *live.closed.borrow() {
            return Err(format!("pane {pane} isn't an open call"));
        }
        live.thread.ok_or_else(|| format!("pane {pane}'s call names no thread (context.thread)"))
    }

    /// Video and call panes take terminals' keys, listener and iroh endpoint, and close after `no_viewer` without
    /// a path attached. A node without them opens neither.
    pub fn set_terminals(&self, terminals: Arc<crate::terminals::Terminals>, no_viewer: Duration) {
        let _ = self.terminals.set(terminals);
        let _ = self.no_viewer.set(no_viewer);
    }

    /// Takes the stream's pane frames. When the stream drops, every pane is held for as long as core said
    /// it holds them (its welcome's `pane_resume`): back within that, to a core that takes them back, core
    /// is told which panes this node still has and each sends all of its content again; else they close,
    /// as they all did before (thread 6216: 18 drops on 9 Oct closed 92 panes, most core restarts of
    /// 1–6 s, and every one was opened and fetched again).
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
            let lost = "the node lost its connection to core";
            loop {
                if up.wait_for(|u| !*u).await.is_err() {
                    return;
                }
                match me.stream.pane_resume() {
                    Some(hold) if me.hold() > 0 => {
                        tokio::select! {
                            back = up.wait_for(|u| *u) => {
                                if back.is_err() {
                                    return;
                                }
                                drop(back);
                                // the core that's back says whether it takes them back (one rolled back may not)
                                match me.stream.pane_resume() {
                                    Some(_) => me.resume(),
                                    None => me.release(lost),
                                }
                                continue;
                            }
                            _ = tokio::time::sleep(hold) => me.release(lost),
                        }
                    }
                    _ => {
                        me.hold();
                        me.release(lost);
                    }
                }
                if up.wait_for(|u| *u).await.is_err() {
                    return;
                }
            }
        });
    }

    /// Every open pane held, the stream being down: how many.
    fn hold(&self) -> usize {
        let open = self.open.lock().unwrap();
        for live in open.values() {
            live.held.store(true, Ordering::Relaxed);
        }
        open.len()
    }

    /// The stream is back within the hold: core is told which panes this node still has, before any of
    /// their frames (`pane_ctl {op: "resume"}`), with the last input each took (`up`, so core counts the
    /// apps' inputs on from there). Core asks each pane it takes back for all of its content (`resend`)
    /// and closes the rest.
    fn resume(&self) {
        let held: Vec<Arc<Live>> =
            self.open.lock().unwrap().values().filter(|l| l.held.load(Ordering::Relaxed)).cloned().collect();
        if held.is_empty() {
            return;
        }
        let panes: Vec<Value> = held
            .iter()
            .map(|l| {
                json!({"id": l.id, "extension": l.ext, "open": l.open, "target": l.target, "person": l.person,
                       "up": *l.last_in.lock().unwrap()})
            })
            .collect();
        let sent = self.stream.send_frame(json!({"t": "pane_ctl", "op": "resume", "panes": panes}).to_string());
        for live in &held {
            live.held.store(false, Ordering::Relaxed);
            // core forgot which were direct (vidcore, thread 11576 [11672]): one watched still is, so it isn't
            // taken for idle
            if live.video.get().is_some_and(|v| v.attached() > 0) || live.call.get().is_some_and(|c| c.attached() > 0) {
                self.ctl_of(live, "direct", json!({"on": true}));
            }
        }
        info!("the stream is back: {} pane(s) resumed{}", held.len(), if sent { "" } else { ", but core wasn't told" });
    }

    /// The hold ran out with the stream still down: what's still held closes.
    fn release(&self, reason: &str) {
        let ids: Vec<String> = self
            .open
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, l)| l.held.load(Ordering::Relaxed))
            .map(|(id, _)| id.clone())
            .collect();
        for id in ids {
            self.close(&id, reason, false, true);
        }
    }

    fn ctl(&self, id: &str, op: &str, mut extra: Value) {
        extra["t"] = json!("pane_ctl");
        extra["id"] = json!(id);
        extra["op"] = json!(op);
        if !self.stream.send_frame(extra.to_string()) {
            debug!("pane {id}: {op} not sent (no stream)");
        }
    }

    /// A `pane_ctl` of an open pane (`opened`, `title`): never after its `closed`, as [`Panes::emit`].
    fn ctl_of(&self, live: &Live, op: &str, extra: Value) {
        let _next = live.next.lock().unwrap();
        if !*live.closed.borrow() && !live.held.load(Ordering::Relaxed) {
            self.ctl(&live.id, op, extra);
        }
    }

    /// Sends a frame from [`frame`] or [`frame_of`] as the pane's next seq. Under the seq's lock, which
    /// [`Panes::close`] takes to mark it closed: no frame of a pane leaves after its `closed`, whichever
    /// thread sends it.
    fn emit(&self, live: &Live, mut frame: String) {
        use std::fmt::Write;
        let mut next = live.next.lock().unwrap();
        // held: its frames wait for the resume, which sends all of its content again
        if *live.closed.borrow() || live.held.load(Ordering::Relaxed) {
            return;
        }
        let _ = write!(frame, "{}}}", *next);
        *next += 1;
        if self.stream.send_frame(frame) {
            live.sent.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// Whether the stream has room for a pane's changes.
    fn room(&self) -> bool {
        self.stream.backlog() <= BACKLOG
    }

    /// Closes one: its job ends, the extension is told when `ext`, and the apps when `apps`. A video pane always
    /// tells core, with the bytes its paths carried (`bytes_down`), which core records; a call pane with both
    /// ways' (`bytes_down`, `bytes_up`).
    pub fn close(&self, id: &str, reason: &str, apps: bool, ext: bool) {
        let Some(live) = self.open.lock().unwrap().remove(id) else { return };
        let reason = short(reason, 200);
        *live.reason.lock().unwrap() = Some(reason.clone());
        {
            // under the seq's lock, so a frame another thread is sending goes before `closed` or not at all
            let _next = live.next.lock().unwrap();
            live.closed.send_replace(true);
        }
        live.host.unwatch_pane(id);
        if ext {
            let _ = live.host.notify("pane.close", json!({"pane": id, "reason": reason}));
        }
        if live.format == Format::Call {
            if let Some(f) = self.call_closed.get() {
                f(id);
            }
        }
        let video = live.video.get().map(|v| {
            v.close();
            json!({"reason": reason, "bytes_down": v.bytes_down()})
        });
        let call = live.call.get().map(|c| {
            c.close();
            json!({"reason": reason, "bytes_down": c.bytes_down(), "bytes_up": c.bytes_up()})
        });
        if let (Some(_), Some(t)) = (video.as_ref().or(call.as_ref()), self.terminals.get()) {
            t.pane_closed(id);
        }
        match video.or(call) {
            Some(counts) => self.ctl(id, "closed", counts),
            None if apps => self.ctl(id, "closed", json!({"reason": reason})),
            None => {}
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

    /// A line about what the extension sent, at most once every [`WARN_EVERY`] for each pane: the next
    /// says how many weren't logged.
    fn warn(&self, live: &Live, line: impl FnOnce() -> String) {
        let quiet = {
            let mut w = live.warned.lock().unwrap();
            if w.0.is_some_and(|t| t.elapsed() < WARN_EVERY) {
                w.1 += 1;
                return;
            }
            w.0 = Some(Instant::now());
            std::mem::take(&mut w.1)
        };
        match quiet {
            0 => warn!("pane {}: {}", live.id, line()),
            n => warn!("pane {}: {} ({n} more since, not logged)", live.id, line()),
        }
    }

    fn drop_one(&self, live: &Live, what: &str, why: &str) {
        live.dropped.fetch_add(1, Ordering::Relaxed);
        self.warn(live, || format!("{}'s {what} dropped: {why}", live.ext));
    }

    fn left_out(&self, live: &Live, problems: &[String]) {
        if let Some(first) = problems.first() {
            let more = match problems.len() - 1 {
                0 => String::new(),
                n => format!(" (and {n} more)"),
            };
            self.warn(live, || format!("{} sent {first}; left out{more}", live.ext));
        }
    }

    /// All of its content: checked, kept, and sent as soon as the stream has room.
    fn set(&self, live: &Live, view: &mut View, content: Value) {
        let (content, problems) = match clean(live.format, content) {
            Ok(c) => c,
            Err(why) => return self.drop_one(live, "set", &why),
        };
        self.left_out(live, &problems);
        view.content = Some(content);
        view.dirty = true;
        self.flush(live, view);
    }

    /// A patch, applied to the kept content or dropped whole. It goes as it came while the apps have
    /// the rest and the stream has room; else the pane sends all of it as one `set` once there's room,
    /// so an extension's flood never piles up on the stream (shipwright, 5179 [5294]).
    fn patch(&self, live: &Live, view: &mut View, ops: Value) {
        let Value::Array(ops) = ops else { return self.drop_one(live, "patch", "it isn't a list") };
        let Some(content) = view.content.as_mut() else {
            return self.drop_one(live, "patch", "there's no content to patch");
        };
        let now = (!view.dirty && self.room()).then(|| frame(&live.id, "patch", "patch", &ops));
        if let Err(why) = apply(content, live.format, ops) {
            return self.drop_one(live, "patch", &why);
        }
        match now {
            Some(f) if f.len() + 24 <= MAX_FRAME => self.emit(live, f),
            _ => view.dirty = true,
        }
    }

    /// All of the kept content as one `set`, when it changed since the apps had all of it (or they
    /// asked for it again) and the stream has room.
    fn flush(&self, live: &Live, view: &mut View) {
        if live.resend.swap(false, Ordering::Relaxed) {
            view.dirty = true;
        }
        if !view.dirty || !self.room() {
            return;
        }
        view.dirty = false;
        if let Some(content) = &view.content {
            self.emit(live, frame(&live.id, "set", live.format.as_str(), content));
        }
    }

    /// A page's file for the app's `get`, read off the frame path a part at a time, a few files at once.
    /// Each part waits while the stream is backed up, sooner than a pane's changes do, so the pane's
    /// patches never queue behind it.
    fn serve(self: &Arc<Self>, live: Arc<Live>, req: u64, path: String) {
        let me = self.clone();
        tokio::spawn(async move {
            let mut closed = live.closed.subscribe();
            let _turn = tokio::select! {
                turn = live.serving.acquire() => turn,
                _ = closed.wait_for(|c| *c) => return,
            };
            let opened = match live.folder.get().cloned() {
                None => Err(404),
                Some(folder) => {
                    let rel = path.clone();
                    tokio::task::spawn_blocking(move || PageFile::open(&folder, &rel)).await.unwrap_or(Err(500))
                }
            };
            let mut file = match opened {
                Ok(file) => file,
                Err(status) => {
                    debug!("pane {}: get {path:?}: {status}", live.id);
                    let fields = json!({"req": req, "path": path, "status": status,
                                        "type": "text/plain; charset=utf-8", "part": 0, "last": true, "data": ""});
                    return me.emit(&live, frame_of(&live.id, "file", fields));
                }
            };
            for part in 0u64.. {
                while me.stream.backlog() > FILE_BACKLOG && !*closed.borrow() {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
                if *closed.borrow() {
                    return;
                }
                let (id, p) = (live.id.clone(), path.clone());
                let read = tokio::task::spawn_blocking(move || {
                    let built = file.next_part().map(|(data, last)| {
                        let mut fields = json!({"req": req, "path": p, "status": 200, "type": file.mime,
                                                "part": part, "last": last});
                        fields["data"] = Value::String(B64.encode(&data));
                        (frame_of(&id, "file", fields), last)
                    });
                    (file, built)
                });
                let Ok((back, built)) = read.await else { return };
                file = back;
                // a file that can't be read on: what came of it, and the end
                let (frame, last) = built.unwrap_or_else(|e| {
                    debug!("pane {}: get {path:?}: {e}", live.id);
                    let fields = json!({"req": req, "path": path, "status": 200, "type": file.mime,
                                        "part": part, "last": true, "data": ""});
                    (frame_of(&live.id, "file", fields), true)
                });
                me.emit(&live, frame);
                if last {
                    return;
                }
            }
        });
    }

    fn refused(&self, live: &Live, input: u64, reason: &str) {
        if *live.closed.borrow() {
            return;
        }
        self.emit(live, frame_of(&live.id, "refused", json!({"input": input, "reason": short(reason, 200)})));
    }

    /// One notification from the extension, in the order it sent them.
    fn note(&self, live: &Live, view: &mut View, method: &str, mut p: Value) {
        let mut take = |k: &str| p.get_mut(k).map(Value::take).unwrap_or(Value::Null);
        match method {
            "pane.set" if !matches!(live.format, Format::Page | Format::Video | Format::Call) => {
                let content = take(live.format.as_str());
                self.set(live, view, content)
            }
            "pane.patch" if !matches!(live.format, Format::Page | Format::Video | Format::Call) => {
                let ops = take("patch");
                self.patch(live, view, ops)
            }
            "pane.title" => match take("title") {
                Value::String(title) => self.ctl_of(live, "title", json!({"title": short(&title, 200)})),
                _ => self.drop_one(live, "title", "it isn't text"),
            },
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
        let control_input = f["t"] == "pane"
            && f["op"] == "input"
            && f["event"]["kind"].as_str().is_some_and(|k| CONTROL_INPUTS.contains(&k));
        // a video pane's frames and hints go on its direct paths, never through core: only its context, close and
        // remote control come this way
        if live.format == Format::Video
            && !control_input
            && (f["t"] == "pane" || !matches!(f["op"].as_str(), Some("context" | "close" | "control")))
        {
            debug!("pane {id}: a {} {} for a video pane, dropped", f["t"], f["op"]);
            return;
        }
        // a call pane's sound and controls go on its direct paths: only its context and close come this way
        if live.format == Format::Call && (f["t"] == "pane" || !matches!(f["op"].as_str(), Some("context" | "close"))) {
            debug!("pane {id}: a {} {} for a call pane, dropped", f["t"], f["op"]);
            return;
        }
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
            if control_input && !live.controlled() {
                self.refused(&live, seq, "control is off");
                return;
            }
            live.inputs.fetch_add(1, Ordering::Relaxed);
            let event = f["event"].take();
            // asked now, in the order inputs came; answered whenever the extension does, or not at all
            // once the pane's closed
            match live.host.ask("pane.input", json!({"pane": id, "seq": seq, "event": event})) {
                Err(e) => self.refused(&live, seq, &e.message),
                Ok(asked) => {
                    let me = self.clone();
                    tokio::spawn(async move {
                        let mut closed = live.closed.subscribe();
                        tokio::select! {
                            answer = live.host.answer(asked, INPUT_WAIT) => {
                                if let Err(e) = answer {
                                    me.refused(&live, seq, &e.message);
                                }
                            }
                            _ = closed.wait_for(|c| *c) => {}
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
            // a megabyte to encode: the pane's own task sends it, not this one, which takes every pane's frames
            "resend" => {
                live.resend.store(true, Ordering::Relaxed);
                live.wake.notify_one();
            }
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
            "control" => {
                let signed = f["signed"].take();
                let me = self.clone();
                tokio::spawn(async move { me.control(live, signed).await });
            }
            other => debug!("pane {id}: control {other:?} ignored"),
        }
    }

    /// A grant to control the pane, or its end (`signed` null), from one of the person's apps through core
    /// (docs/dev/panes.md, "Remote control"; EXT-58). Checked as a terminal's open is, for exactly this pane and at
    /// most an hour, and refused unless Pointman is open on this Mac, so whoever's at it sees it's being controlled.
    /// The extension says whether it can (`pane.control`, a request), and core hears who controls the pane now
    /// (`controlled`), or why nobody does.
    async fn control(self: &Arc<Self>, live: Arc<Live>, signed: Value) {
        if signed.is_null() {
            self.end_control(&live, None, "stopped");
            return;
        }
        let person = live.person.as_str().unwrap_or_default().to_string();
        let granted = if !pointman_open() {
            Err(format!("Pointman isn't open on {}, so it couldn't show it's being controlled", self.machine))
        } else {
            match self.terminals.get() {
                Some(t) => t.control_grant(&signed, &live.ext, &live.id).await,
                None => Err("this node can't check a device's signature yet".to_string()),
            }
        };
        let granted = granted.and_then(|g| match g.by.is_empty() || person.is_empty() || g.by == person {
            true => Ok(g),
            false => Err(format!("{}'s device can't control {person}'s pane", g.by)),
        });
        let g = match granted {
            Ok(g) => g,
            Err(why) => {
                warn!("pane {}: control refused: {why}", live.id);
                self.ctl(&live.id, "controlled", json!({"until": null, "by": null, "reason": short(&why, 200)}));
                return;
            }
        };
        let by = if g.by.is_empty() { person } else { g.by };
        let ask = json!({"pane": live.id, "until": g.until, "by": by, "device": g.device});
        let answer = match live.host.ask("pane.control", ask) {
            Ok(asked) => live.host.answer(asked, CONTROL_WAIT).await.map_err(|e| e.message),
            Err(e) => Err(e.message),
        };
        if let Err(why) = answer {
            info!("pane {}: {} can't be controlled: {why}", live.id, live.ext);
            self.ctl(&live.id, "controlled", json!({"until": null, "by": null, "reason": short(&why, 200)}));
            return;
        }
        let n = GRANTS.fetch_add(1, Ordering::Relaxed) + 1;
        let until = g.until;
        info!("pane {}: controlled by {by} from {} until {until}", live.id, g.device);
        let shown = json!({"person": by, "device": g.device});
        *live.control.lock().unwrap() = Some(Grant { until, by, device: g.device, n });
        self.ctl(&live.id, "controlled", json!({"until": until, "by": shown}));
        // its end, unless a stop, another grant or the pane's close comes first
        let me = self.clone();
        tokio::spawn(async move {
            let left = Duration::from_secs(u64::try_from(until - unix_now()).unwrap_or(0));
            let mut closed = live.closed.subscribe();
            tokio::select! {
                _ = tokio::time::sleep(left) => me.end_control(&live, Some(n), "its time ran out"),
                _ = closed.wait_for(|c| *c) => {}
            }
        });
    }

    /// Nobody controls the pane now (`only`: unless another grant than that one holds): the extension hears it, as
    /// `pane.control` with `until` null, and core, so the switch goes off and the banner goes.
    fn end_control(&self, live: &Arc<Live>, only: Option<u64>, reason: &str) {
        let ended = {
            let mut held = live.control.lock().unwrap();
            if held.as_ref().is_some_and(|g| only.is_none_or(|n| g.n == n)) {
                held.take()
            } else if only.is_some() {
                return; // a newer grant holds
            } else {
                None
            }
        };
        if let Some(g) = ended {
            info!("pane {}: control by {} ended: {reason}", live.id, g.by);
            let ask = json!({"pane": live.id, "until": null, "by": g.by, "device": g.device});
            if let Ok(asked) = live.host.ask("pane.control", ask) {
                let host = live.host.clone();
                tokio::spawn(async move {
                    let _ = host.answer(asked, CONTROL_WAIT).await;
                });
            }
        }
        self.ctl(&live.id, "controlled", json!({"until": null, "by": null, "reason": reason}));
    }

    /// One `pane.open`. Its job lasts as long as the pane: done once it's closed, or failed with why
    /// it couldn't open. Cancelling the job closes the pane.
    pub async fn perform(self: &Arc<Self>, host_of: impl FnOnce(&str) -> Option<Arc<Host>>, cmd: &Command) -> Outcome {
        let p = match jobparams::params::<PaneOpenParams>(&cmd.params) {
            Ok(p) => p,
            Err(why) => {
                warn!("pane.open refused: {why}");
                return Outcome { status: "failed", message: why, result: None };
            }
        };
        let id = p.pane.value.clone();
        let host = host_of(&p.extension.value);
        let (live, mut notes) = match self.register(host, cmd, &p) {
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
        let mut view = View::default();
        let mut watching = None;
        // a close while it opens wins: it drops the pane's notes, which the open would take for its
        // extension stopping (on the node's several threads either can come first; shipwright, 5179 [5337])
        let opened = tokio::select! {
            biased;
            _ = closed.wait_for(|c| *c) => Ok(()),
            r = async {
                // a video or call pane's key, checked before its extension hears of it
                match live.format {
                    Format::Video => watching = Some(self.video_key(&live, &p).await?),
                    Format::Call => watching = Some(self.call_key(&live, &p).await?),
                    _ => {}
                }
                self.open_one(&live, &p, &mut notes, &mut view).await
            } => r,
        };
        if let Err(why) = opened.or_else(|why| if *live.closed.borrow() { Ok(()) } else { Err(why) }) {
            warn!("pane {id} ({} {}) didn't open: {why}", live.ext, live.open);
            // a video or call pane whose key was refused never reached its extension, so it hears nothing of it
            let asked = match live.format {
                Format::Video => live.video.get().is_some(),
                Format::Call => live.call.get().is_some(),
                _ => true,
            };
            self.close(&id, &why, true, asked);
            return Outcome { status: "failed", message: why, result: None };
        }
        let frames = live.video.get().map(|v| v.frames.clone()).unwrap_or_default();
        let sound = live.video.get().map(|v| v.sound.clone()).unwrap_or_default();
        loop {
            let alone_until = watching.as_ref().and_then(|w| w.alone_until);
            let (mut new_frame, mut new_sound) = (false, false);
            tokio::select! {
                biased;
                _ = closed.wait_for(|c| *c) => break,
                note = notes.recv() => match note {
                    Some(PaneNote::Note(method, p)) => self.note(&live, &mut view, &method, p),
                    // why names the extension: "github stopped: exited with …"
                    Some(PaneNote::Stopped(why)) => self.close(&id, &why, true, false),
                    Some(PaneNote::Answer(_)) => {}
                    None => self.close(&id, &format!("{} stopped", live.ext), true, false),
                },
                Some(e) = async {
                    match watching.as_mut() {
                        Some(w) => w.events.recv().await,
                        None => std::future::pending().await,
                    }
                } => {
                    if let Some(w) = watching.as_mut() {
                        self.video_event(&live, w, e);
                    }
                }
                _ = sound.wait(), if watching.is_some() => new_sound = true,
                _ = frames.wait(), if watching.is_some() => new_frame = true,
                _ = tokio::time::sleep_until(alone_until.unwrap_or_else(Instant::now)), if alone_until.is_some() => {
                    self.close(&id, "no_viewer", true, true);
                }
                _ = live.wake.notified() => {}
                _ = tokio::time::sleep(FLUSH_EVERY), if view.dirty => {}
            }
            if new_sound {
                self.video_sound(&live);
            }
            if new_frame {
                self.video_frame(&live, &frames).await;
            }
            self.flush(&live, &mut view);
        }
        let reason = live.reason.lock().unwrap().clone().unwrap_or_else(|| "closed".into());
        let seconds = live.opened.elapsed().as_secs();
        let mut result = PaneOpenResult {
            seconds: Some(buffa_types::google::protobuf::Duration { seconds: seconds as i64, ..Default::default() })
                .into(),
            inputs: Some(live.inputs.load(Ordering::Relaxed)),
            sent: Some(live.sent.load(Ordering::Relaxed)),
            dropped: Some(live.dropped.load(Ordering::Relaxed)),
            ..Default::default()
        };
        if let Some(v) = live.video.get() {
            result.bytes_down = Some(v.bytes_down());
            // sound that went before a slow path could write it
            result.sound_dropped = Some(v.sound_dropped());
        }
        if let Some(c) = live.call.get() {
            (result.bytes_down, result.bytes_up) = (Some(c.bytes_down()), Some(c.bytes_up()));
            result.sound_dropped = Some(c.sound_dropped());
        }
        Outcome {
            status: "done",
            message: format!("{} {} closed after {seconds} s: {reason}", live.ext, live.open),
            result: Some(jobparams::value(&result)),
        }
    }

    // --------------------------------------------------------------------------- video panes

    /// A video pane's key from its signed open (terminals.rs checks both), and its frames and paths from now
    /// on: findable by an app attaching, and fed by the extension's `pane.frame`s.
    async fn video_key(&self, live: &Live, p: &PaneOpenParams) -> Result<Watching, String> {
        let terminals = self.terminals.get().ok_or("this node has no direct paths for video")?;
        let key = terminals.pane_key(p, "video").await?;
        let (video, events) = Video::new(&live.id, &key);
        live.host.watch_video(&live.id, video.clone());
        terminals.videos().add(video.clone());
        let _ = live.video.set(video);
        let alone_until = Some(Instant::now() + self.no_viewer());
        Ok(Watching { events, viewers: 0, alone_until, hints: 0 })
    }

    /// A call pane's key from its signed open, as a video pane's, and its sound and paths from now on: findable
    /// by an app attaching, and fed by the extension's `pane.audio`, `pane.flush` and `pane.event`.
    async fn call_key(&self, live: &Live, p: &PaneOpenParams) -> Result<Watching, String> {
        let terminals = self.terminals.get().ok_or("this node has no direct paths for calls")?;
        let key = terminals.pane_key(p, "call").await?;
        let (call, events) = Call::new(&live.id, &key);
        live.host.watch_call(&live.id, call.clone());
        terminals.calls().add(call.clone());
        let _ = live.call.set(call);
        let alone_until = Some(Instant::now() + self.no_viewer());
        Ok(Watching { events, viewers: 0, alone_until, hints: 0 })
    }

    fn no_viewer(&self) -> Duration {
        self.no_viewer.get().copied().unwrap_or(video::NO_VIEWER)
    }

    /// What a video or call pane's paths said: how many are attached (the extension hears, core hears when the
    /// first attaches and the last goes, and with none the pane's time alone starts), the app's hint (the
    /// extension's `pane.input`), where the node can be reached now, or a call's mic (`pane.mic`) and control
    /// (`pane.input`, under the app's seq).
    fn video_event(&self, live: &Arc<Live>, w: &mut Watching, e: video::Event) {
        match e {
            video::Event::Viewers(n) => {
                if n == w.viewers {
                    return;
                }
                let _ = live.host.notify("pane.viewers", json!({"pane": live.id, "attached": n}));
                if (n == 0) != (w.viewers == 0) {
                    self.ctl_of(live, "direct", json!({"on": n > 0}));
                }
                w.alone_until = (n == 0).then(|| Instant::now() + self.no_viewer());
                w.viewers = n;
            }
            video::Event::Hint(event) => {
                let seq = w.hints;
                w.hints += 1;
                live.inputs.fetch_add(1, Ordering::Relaxed);
                match live.host.ask("pane.input", json!({"pane": live.id, "seq": seq, "event": event})) {
                    Err(e) => debug!("pane {}: a hint not sent to {}: {e}", live.id, live.ext),
                    Ok(asked) => {
                        let live = live.clone();
                        tokio::spawn(async move {
                            let mut closed = live.closed.subscribe();
                            tokio::select! {
                                answer = live.host.answer(asked, INPUT_WAIT) => {
                                    if let Err(e) = answer {
                                        debug!("pane {}: {} didn't take a hint: {e}", live.id, live.ext);
                                    }
                                }
                                _ = closed.wait_for(|c| *c) => {}
                            }
                        });
                    }
                }
            }
            video::Event::Reach(direct) => self.ctl_of(live, "direct", json!({"direct": direct})),
            video::Event::Mic(mut mic) => {
                mic["pane"] = json!(live.id);
                if let Err(e) = live.host.notify("pane.mic", mic) {
                    debug!("pane {}: the mic not sent to {}: {e}", live.id, live.ext);
                }
            }
            video::Event::Control(seq, event) => {
                live.inputs.fetch_add(1, Ordering::Relaxed);
                match live.host.ask("pane.input", json!({"pane": live.id, "seq": seq, "event": event})) {
                    Err(e) => debug!("pane {}: a control not sent to {}: {e}", live.id, live.ext),
                    Ok(asked) => {
                        let live = live.clone();
                        tokio::spawn(async move {
                            let mut closed = live.closed.subscribe();
                            tokio::select! {
                                answer = live.host.answer(asked, INPUT_WAIT) => {
                                    if let Err(e) = answer {
                                        debug!("pane {}: {} didn't take a control: {e}", live.id, live.ext);
                                    }
                                }
                                _ = closed.wait_for(|c| *c) => {}
                            }
                        });
                    }
                }
            }
        }
    }

    /// The extension's sound, all that waits, in order, sealed onto the paths that want it. It's small (at most
    /// 64 KiB, about every 20–100 ms), so it's sealed here.
    fn video_sound(&self, live: &Live) {
        let Some(video) = live.video.get() else { return };
        while let Some(p) = video.sound.pop() {
            if let Err(video::Dropped::Bad(why)) = video.send_sound(&p) {
                self.drop_one(live, "audio", &why);
            }
        }
    }

    /// The extension's newest frame, sealed onto the pane's paths. One over 4 MiB is said once; others that
    /// can't go are logged as any dropped change is. Decoding and sealing megabytes is CPU work, done off the
    /// node's async threads: inline, a frame held its thread long enough that the path woken to write the last
    /// one waited behind the next (tokio's LIFO slot isn't stolen), and frames were skipped on a reader that kept up.
    async fn video_frame(&self, live: &Live, frames: &crate::direct::Latest<Value>) {
        let (Some(p), Some(video)) = (frames.take(), live.video.get().cloned()) else { return };
        let Ok(sent) = tokio::task::spawn_blocking(move || video.send(&p)).await else { return };
        match sent {
            Ok(Some(_)) => {
                live.sent.fetch_add(1, Ordering::Relaxed);
            }
            Ok(None) => {}
            Err(video::Dropped::TooBig(n)) => {
                live.dropped.fetch_add(1, Ordering::Relaxed);
                if !live.too_big.swap(true, Ordering::Relaxed) {
                    warn!(
                        "pane {}: {}'s frames over 4 MiB are dropped ({n} bytes sealed; said once)",
                        live.id, live.ext
                    );
                }
            }
            Err(video::Dropped::Bad(why)) => self.drop_one(live, "frame", &why),
        }
    }

    /// The open checked and the pane taken here, watched before the extension is asked, so nothing it
    /// sends while opening is lost.
    fn register(
        &self,
        host: Option<Arc<Host>>,
        cmd: &Command,
        p: &PaneOpenParams,
    ) -> Result<(Arc<Live>, mpsc::Receiver<PaneNote>), String> {
        if let Some(m) = cmd.machine.as_deref().filter(|m| *m != self.machine) {
            return Err(format!("this pane is for machine {m}; this node is on {}", self.machine));
        }
        let id = p.pane.value.as_str();
        if !valid_pane_id(id) {
            return Err("pane: an id like pane_12".into());
        }
        let (ext, open) = (p.extension.value.as_str(), p.open.as_str());
        let host = host.ok_or_else(|| format!("{ext} doesn't run on {}", self.machine))?;
        let decl = host.manifest.pane(open).ok_or_else(|| format!("{open:?} isn't one of {ext}'s panes"))?;
        let format = Format::parse(&decl.format).ok_or_else(|| {
            format!("{ext}'s {open} pane has the format {:?}: blocks, board, page, video or call", decl.format)
        })?;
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
            // the target as the app sent it
            target: jobparams::value(p)["target"].take(),
            person: Some(&p.viewer.person).filter(|h| !h.is_empty()).map_or(Value::Null, |h| json!(h)),
            thread: thread_id(p.context.thread.as_deref()),
            held: AtomicBool::new(false),
            format,
            host,
            next: Mutex::new(0),
            resend: AtomicBool::new(false),
            wake: Notify::new(),
            last_in: Mutex::new(None),
            closed: watch::channel(false).0,
            reason: Mutex::new(None),
            folder: OnceLock::new(),
            serving: Semaphore::new(SERVES),
            warned: Mutex::new((None, 0)),
            opened: Instant::now(),
            inputs: AtomicU64::new(0),
            sent: AtomicU64::new(0),
            dropped: AtomicU64::new(0),
            video: OnceLock::new(),
            call: OnceLock::new(),
            too_big: AtomicBool::new(false),
            control: Mutex::new(None),
        });
        map.insert(id.to_string(), live.clone());
        Ok((live, notes))
    }

    /// Asks the extension for it, then says `opened` and sends its first content. Its answer comes in
    /// order with what it sends, and what came first is older than the answer's content (shipwright,
    /// 5179 [5294]): a set or patch then is dropped, a title stands in for an answer without one, and
    /// its closing it stands.
    async fn open_one(
        &self,
        live: &Live,
        p: &PaneOpenParams,
        notes: &mut mpsc::Receiver<PaneNote>,
        view: &mut View,
    ) -> Result<(), String> {
        let host = &live.host;
        if !host.wait_ready(START_WAIT).await {
            return Err(format!("{} isn't running: {}", live.ext, host.error().unwrap_or_else(|| "starting".into())));
        }
        // the open as the app sent it, typed and written as today's JSON
        let p = jobparams::value(p);
        let ask = json!({"pane": live.id, "open": live.open, "target": p["target"], "context": p["context"],
                         "viewer": p["viewer"]});
        let asked = host.ask_pane(&live.id, "pane.open", ask).map_err(|e| e.message)?;
        let _forget = Forget(host, asked);
        let mut early_title = None;
        let answered = async {
            loop {
                match notes.recv().await {
                    Some(PaneNote::Answer(answer)) => return answer.map_err(|e| e.message),
                    Some(PaneNote::Note(method, mut p)) => match method.as_str() {
                        "pane.title" => early_title = p.get_mut("title").map(Value::take),
                        "pane.closed" => {
                            return Err(p["reason"].as_str().filter(|r| !r.is_empty()).unwrap_or("closed").to_string())
                        }
                        _ => debug!(
                            "pane {}: {}'s {method} came before its open answer, which replaces it",
                            live.id, live.ext
                        ),
                    },
                    Some(PaneNote::Stopped(why)) => return Err(why),
                    None => return Err(format!("{} stopped", live.ext)),
                }
            }
        };
        let waited = tokio::time::timeout(OPEN_WAIT, answered).await;
        let mut answer = waited
            .unwrap_or_else(|_| Err(format!("{} didn't answer pane.open in {} s", live.ext, OPEN_WAIT.as_secs())))?;
        let format = live.format.as_str();
        if let Some(said) = answer.get("format").and_then(Value::as_str).filter(|f| *f != format) {
            return Err(format!("{} opened it as {said}, and its manifest says {format}", live.ext));
        }
        let text = |v: Option<&Value>| v.and_then(Value::as_str).filter(|t| !t.is_empty()).map(str::to_string);
        let title = text(answer.get("title"))
            .or_else(|| text(early_title.as_ref()))
            .or_else(|| host.manifest.pane(&live.open).map(|d| d.title.clone()))
            .unwrap_or_default();
        let title = short(&title, 200);
        if let Some(video) = live.video.get() {
            let shape = video_shape(answer.get("video")).map_err(|why| format!("{} sent {why}", live.ext))?;
            video.set_sound(shape.get("audio").is_some());
            let mut opened = json!({"format": format, "title": title, "video": shape});
            let terminals = self.terminals.get().ok_or("this node has no direct paths for video")?;
            if let Some(d) = terminals.pane_opened(video.clone()).await {
                opened["direct"] = d;
            }
            self.ctl_of(live, "opened", opened);
            return Ok(());
        }
        if let Some(call) = live.call.get() {
            let shape = call_shape(answer.get("call")).map_err(|why| format!("{} sent {why}", live.ext))?;
            let mut opened = json!({"format": format, "title": title, "call": shape});
            let terminals = self.terminals.get().ok_or("this node has no direct paths for calls")?;
            if let Some(d) = terminals.pane_opened(call.clone()).await {
                opened["direct"] = d;
            }
            self.ctl_of(live, "opened", opened);
            return Ok(());
        }
        if live.format == Format::Page {
            let path = answer.get("path").and_then(Value::as_str).unwrap_or_default();
            if !valid_page_path(path) {
                return Err(format!("{} gave the page {path:?}: a file under the pane, never ..", live.ext));
            }
            let folder = page_folder(host, answer.get("folder").and_then(Value::as_str))?;
            let _ = live.folder.set(folder);
            self.ctl_of(live, "opened", json!({"format": format, "title": title, "path": path}));
            return Ok(());
        }
        let content = answer.get_mut(format).map(Value::take).unwrap_or(Value::Null);
        // checked before `opened`, so a pane that can't be shown never looks open
        let (content, problems) = clean(live.format, content).map_err(|why| format!("{} sent {why}", live.ext))?;
        self.left_out(live, &problems);
        self.ctl_of(live, "opened", json!({"format": format, "title": title}));
        view.content = Some(content);
        view.dirty = true;
        self.flush(live, view);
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
            review_block(),
            {"type": "image", "id": "im", "file": "asset_12", "alt": "a still"},
            {"type": "timeline", "id": "tl", "events": [{"id": "e1", "who": "james", "markdown": "lgtm"}]},
            {"type": "actions", "id": "ac", "buttons": [{"id": "ok", "title": "Approve", "confirm": "Sure?"}]},
            {"type": "form", "id": "f", "fields": [{"id": "k", "kind": "secret-ref", "label": "Key"}], "submit": "Save"},
            {"type": "credential", "id": "cr", "form": "account", "title": "Add an account", "label": "work"},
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
            {"type": "credential", "id": "noform", "title": "Add one"},
            {"type": "list", "id": "dup", "items": [{"id": "a", "title": "x"}, {"id": "a", "title": "y"}]},
            "a string"
        ]);
        let (out, problems) = clean(Format::Blocks, bad).unwrap();
        assert_eq!(
            out,
            json!([{"type": "text", "id": "ok", "markdown": "kept"},
                   {"type": "stack", "id": "s", "children": [{"type": "empty", "id": "fine"}]}])
        );
        assert_eq!(problems.len(), 9, "{problems:?}");
        assert!(problems.iter().any(|p| p.contains("[[credentials]]")), "{problems:?}");
        assert!(problems.iter().any(|p| p.contains("a second block with the id \"ok\"")), "{problems:?}");
        assert!(problems.iter().any(|p| p.contains("password")), "{problems:?}");
        assert!(check(
            Format::Blocks,
            &json!([{"type": "text", "id": "a", "markdown": "x"}, {"type": "empty", "id": "a"}])
        )
        .is_err());
        assert!(clean(Format::Blocks, json!({"type": "stack", "id": "root"})).is_err(), "blocks are a list");
    }

    /// The gc review's block, as docs/dev/review.md draws it.
    fn review_block() -> Value {
        json!({"type": "review", "id": "rv", "review": "rv_7", "rev": 12, "files_rev": 9, "machine": "mac-m4",
               "folder": "/x/mb-gc", "thread": 15864, "title": "shipwright's gc fix", "uncommitted": true,
               "source": "agent's copy · origin/main…HEAD · uncommitted too",
               "files": [{"path": "node/src/gc.rs", "previous_path": null, "status": "modified", "additions": 19,
                          "deletions": 1, "patch": "@@"}],
               "threads": [{"id": "c1", "path": "node/src/gc.rs", "side": "new", "line": 503, "end": 503,
                            "state": "sent", "outdated": false, "key": "k_81f2",
                            "events": [{"id": "c1", "at": "…", "who": "james", "markdown": "quiet?", "state": "sent"}]}],
               "rounds": [{"id": "r2", "n": 2, "title": "Round 2", "answers": ["c1"], "files": [], "state": "proposed",
                           "reason": null}],
               "waiting": 0, "outbox": {"key": "k_send_14", "thread": 15864, "text": "…"}})
    }

    #[test]
    fn a_review_block_checks_its_files_threads_rounds_and_outbox() {
        let whole = review_block();
        assert!(block_fields(whole.as_object().unwrap()).is_ok());
        let without = |k: &str| {
            let mut b = whole.clone();
            b.as_object_mut().unwrap().remove(k);
            block_fields(b.as_object().unwrap())
        };
        let with = |k: &str, v: Value| {
            let mut b = whole.clone();
            b[k] = v;
            block_fields(b.as_object().unwrap())
        };
        for k in ["threads", "rounds", "waiting", "outbox"] {
            assert!(without(k).is_ok(), "{k} is optional");
        }
        assert!(with("outbox", Value::Null).is_ok());
        assert!(without("files").unwrap_err().contains("files must be a list"));
        assert!(with("rev", json!("12")).unwrap_err().contains("rev must be a whole number"));
        for (k, v) in [
            ("review", json!(7)),
            ("files_rev", json!(-1)),
            ("files", json!([{"status": "added"}])),
            ("threads", json!([{"path": "a.rs", "line": 3}])),
            ("threads", json!([{"path": "a.rs", "line": "3", "end": 3}])),
            ("threads", json!((0..10_001).map(|_| json!({"path": "a", "line": 1, "end": 1})).collect::<Vec<_>>())),
            ("rounds", json!([{"id": "r1"}])),
            ("rounds", json!((0..1_001).map(|_| json!({"state": "proposed"})).collect::<Vec<_>>())),
            ("waiting", json!(1.5)),
            ("outbox", json!({"key": "k", "thread": 1})),
            ("outbox", json!("post this")),
        ] {
            assert!(with(k, v.clone()).unwrap_err().contains(&format!("{k} must be")), "{k}: {v}");
        }
    }

    /// A trace as the trace extension sends it (loupe's shape, 17979 [18057]): an agent, its run, a model call
    /// and the tool call it asked for.
    fn waterfall_block() -> Value {
        json!({"type": "waterfall", "id": "tr", "title": "Security check, 22 Oct", "state": "live",
               "started": "2026-10-22T02:18:00Z",
               "totals": {"ms": 6100, "cost_usd": 0.12, "tokens": 1414, "tokens_cached": 649_347, "llm_calls": 1,
                          "tool_calls": 1, "errors": 0},
               "spans": [
                   {"id": "a:pm-cli", "parent": null, "kind": "agent", "name": "@pm-cli", "detail": "", "agent": "pm-cli",
                    "model": "claude-opus-5-5", "start_ms": 0, "end_ms": null, "cost_usd": 0.12, "state": "running"},
                   {"id": "r:5220", "parent": "a:pm-cli", "kind": "run", "name": "Run 5220", "agent": "pm-cli",
                    "start_ms": 10, "end_ms": null, "state": "running"},
                   {"id": "l:1", "parent": "r:5220", "kind": "llm", "name": "Model call", "detail": "Bash, Read",
                    "agent": "pm-cli", "model": "claude-opus-5-5", "start_ms": 842, "end_ms": 6184.5, "cost_usd": null,
                    "tokens_in": 1407, "tokens_out": 7, "tokens_cached": 649_347, "state": "ok", "output": null},
                   {"id": "t:1", "parent": "r:5220", "kind": "tool", "name": "Bash", "detail": "git log -3",
                    "agent": "pm-cli", "service": "shell", "start_ms": 6190, "end_ms": null, "state": "running"}]})
    }

    #[test]
    fn a_waterfall_block_checks_its_spans_tree() {
        let whole = waterfall_block();
        assert!(block_fields(whole.as_object().unwrap()).is_ok());
        let with = |k: &str, v: Value| {
            let mut b = whole.clone();
            b[k] = v;
            block_fields(b.as_object().unwrap())
        };
        let span_with = |n: usize, k: &str, v: Value| {
            let mut b = whole.clone();
            b["spans"][n][k] = v;
            block_fields(b.as_object().unwrap())
        };
        assert!(with("compact", json!(true)).is_ok() && with("thread", json!(17856)).is_ok());
        for k in ["started", "totals", "compact", "thread"] {
            let mut b = whole.clone();
            b.as_object_mut().unwrap().remove(k);
            assert!(block_fields(b.as_object().unwrap()).is_ok(), "{k} is optional");
        }
        assert!(with("spans", json!([])).is_ok());
        assert!(with("state", json!("done")).is_ok());
        // what a live trace does: a span that starts before the one above it, one that ends a ms before it starts
        assert!(span_with(3, "start_ms", json!(5)).is_ok());
        assert!(span_with(2, "end_ms", json!(841)).is_ok());
        assert!(span_with(3, "input", json!("é".repeat(300))).is_ok());
        for (k, v, says) in [
            ("title", json!(null), "title must be text"),
            ("state", json!("running"), "state must be live or done"),
            ("compact", json!("yes"), "compact must be true or false"),
            ("thread", json!("17856"), "thread must be a thread's id"),
            ("totals", json!({"ms": -1}), "totals must be"),
            ("totals", json!([1]), "totals must be"),
            ("spans", json!({"a": 1}), "spans must be a list"),
            ("spans", json!([1]), "spans must be a list of objects"),
            ("spans", json!((0..10_001).map(|n| json!({"id": n.to_string()})).collect::<Vec<_>>()), "at most 10000"),
        ] {
            let why = with(k, v.clone()).unwrap_err();
            assert!(why.contains(says), "{k}: {v}: {why}");
        }
        for (n, k, v, says) in [
            (2, "id", json!(null), "spans/2 has no id"),
            (2, "id", json!("r:5220"), "a second span with the id \"r:5220\""),
            (1, "parent", json!("l:1"), "parent \"l:1\" must be null or a span before it"),
            (1, "parent", json!("r:5220"), "must be null or a span before it"),
            (1, "parent", json!(7), "parent 7 must be"),
            (2, "kind", json!("handoff"), "kind must be agent, run, llm, tool or task"),
            (2, "kind", json!(null), "kind must be"),
            (2, "name", json!(5), "name must be text"),
            (2, "state", json!("done"), "state must be running, ok or error"),
            (2, "start_ms", json!(null), "start_ms must be a number of ms"),
            (2, "start_ms", json!(-3), "start_ms must be"),
            (2, "end_ms", json!("6184"), "end_ms must be null or a number"),
            (2, "cost_usd", json!(-0.5), "cost_usd must be null or a number, 0 or more"),
            (2, "tokens_out", json!("7"), "tokens_out must be"),
            (3, "service", json!(["shell"]), "service must be text"),
            (3, "output", json!("x".repeat(301)), "output must be text of at most 300 characters"),
        ] {
            let why = span_with(n, k, v.clone()).unwrap_err();
            assert!(why.contains(says) && why.starts_with("waterfall block \"tr\": spans/"), "{n} {k}: {v}: {why}");
        }
    }

    #[test]
    fn a_waterfall_grows_by_patches_and_one_that_breaks_its_tree_changes_nothing() {
        let mut content = json!([waterfall_block()]);
        let add = |id: &str, parent: &str| {
            json!({"op": "add", "path": "/b/tr/spans/-", "value": {"id": id, "parent": parent, "kind": "tool",
                   "name": "Read", "start_ms": 7000, "end_ms": null, "state": "running"}})
        };
        // the tool call ends, a new one starts, the totals and the trace's state move: the shape's own patches
        apply(
            &mut content,
            Format::Blocks,
            vec![
                json!({"op": "replace", "path": "/b/tr/spans/3/end_ms", "value": 6950}),
                json!({"op": "replace", "path": "/b/tr/spans/3/state", "value": "error"}),
                add("t:2", "r:5220"),
                json!({"op": "replace", "path": "/b/tr/totals", "value": {"ms": 7000, "tool_calls": 2, "errors": 1}}),
                json!({"op": "replace", "path": "/b/tr/spans/2/cost_usd", "value": 0.04}),
            ],
        )
        .unwrap();
        assert_eq!(content[0]["spans"].as_array().unwrap().len(), 5);
        assert_eq!((&content[0]["spans"][3]["state"], &content[0]["spans"][4]["id"]), (&json!("error"), &json!("t:2")));
        // an input shown once asked for, then the trace done
        apply(
            &mut content,
            Format::Blocks,
            vec![
                json!({"op": "add", "path": "/b/tr/spans/4/input", "value": "{\"file_path\": \"node/src/gc.rs\"}"}),
                json!({"op": "replace", "path": "/b/tr/state", "value": "done"}),
            ],
        )
        .unwrap();
        let before = content.clone();
        for ops in [
            vec![add("t:3", "nobody")],
            vec![add("t:2", "r:5220")],
            vec![add("t:3", "r:5220"), json!({"op": "replace", "path": "/b/tr/spans/5/state", "value": "stuck"})],
            vec![json!({"op": "add", "path": "/b/tr/spans/4/output", "value": "x".repeat(301)})],
        ] {
            let why = apply(&mut content, Format::Blocks, ops.clone()).unwrap_err();
            assert!(why.contains("spans/"), "{ops:?}: {why}");
            assert_eq!(content, before, "{ops:?} changed nothing");
        }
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

    /// All of a page's file, as the parts come.
    fn read_all(folder: &Path, path: &str) -> Result<(Vec<u8>, &'static str), u16> {
        let mut file = PageFile::open(folder, path)?;
        let mut all = vec![];
        loop {
            let (part, last) = file.next_part().unwrap();
            all.extend(part);
            if last {
                return Ok((all, file.mime));
            }
        }
    }

    #[test]
    fn page_files_come_only_from_the_folder() {
        let dir = std::env::temp_dir().join(format!("mbn-pagefiles-{}", std::process::id()));
        let folder = dir.join("pages");
        std::fs::create_dir_all(folder.join("css")).unwrap();
        std::fs::write(folder.join("index.html"), "<p>hi</p>").unwrap();
        std::fs::write(folder.join("css/a.css"), "p{}").unwrap();
        std::fs::write(folder.join(".env"), "TOKEN=x").unwrap();
        std::fs::write(dir.join("secret.txt"), "no").unwrap();
        let _ = std::os::unix::fs::symlink(dir.join("secret.txt"), folder.join("link.txt"));
        // a FIFO: refused, and never waited on for a writer
        let fifo = std::ffi::CString::new(folder.join("fifo").to_str().unwrap()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
        let folder = folder.canonicalize().unwrap();
        assert_eq!(read_all(&folder, "index.html").unwrap(), (b"<p>hi</p>".to_vec(), "text/html; charset=utf-8"));
        assert_eq!(read_all(&folder, "css/a.css").unwrap().1, "text/css; charset=utf-8");
        for bad in
            ["../secret.txt", "css/../../secret.txt", "link.txt", "css", "nope.js", "", "/css/a.css", ".env", "fifo"]
        {
            assert_eq!(read_all(&folder, bad).err(), Some(404), "{bad}");
        }
        assert_eq!(mime_of(Path::new("a.WOFF2")), "font/woff2");
        assert_eq!(mime_of(Path::new("a")), "application/octet-stream");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_page_file_is_read_as_it_was_opened() {
        use std::io::Write;
        let dir = std::env::temp_dir().join(format!("mbn-pagegrow-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let folder = dir.canonicalize().unwrap();
        let path = folder.join("log.txt");
        // in parts of PART, the last one short
        std::fs::write(&path, vec![b'a'; 2 * PART + 5]).unwrap();
        let mut file = PageFile::open(&folder, "log.txt").unwrap();
        let (first, last) = file.next_part().unwrap();
        assert_eq!((first.len(), last), (PART, false));
        // it grows while it's read: the rest is what it had when opened
        std::fs::OpenOptions::new().append(true).open(&path).unwrap().write_all(&[b'b'; 3 * PART]).unwrap();
        assert_eq!(file.next_part().unwrap().0.len(), PART);
        let (end, last) = file.next_part().unwrap();
        assert_eq!((end, last), (b"aaaaa".to_vec(), true));
        // it shrinks: it ends where the file does
        std::fs::write(&path, vec![b'c'; 2 * PART]).unwrap();
        let mut file = PageFile::open(&folder, "log.txt").unwrap();
        assert!(!file.next_part().unwrap().1);
        std::fs::OpenOptions::new().write(true).open(&path).unwrap().set_len(PART as u64).unwrap();
        assert_eq!(file.next_part().unwrap(), (vec![], true));
        // an empty file is one empty last part
        std::fs::write(&path, "").unwrap();
        assert_eq!(PageFile::open(&folder, "log.txt").unwrap().next_part().unwrap(), (vec![], true));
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
        assert!(valid_page_path("pages/index.html") && valid_page_path("_a/b.js") && valid_page_path("a/b.c.js"));
        for bad in ["../x", "a/../b", "/abs", "", ".env", "pages/.env", "a//b", "a/", "./a", "a/./b"] {
            assert!(!valid_page_path(bad), "{bad}");
        }
    }

    #[test]
    fn ids_are_unique_in_blocks_the_node_doesnt_know() {
        // `/b/x` would find the first, inside the unknown block: the second is the one left out
        let shadow = json!([
            {"type": "hologram", "id": "h", "children": [{"type": "text", "id": "x", "markdown": "inside"}],
             "tabs": [{"id": "t", "title": "T", "children": [{"type": "stat", "id": "bad"}]}]},
            {"type": "text", "id": "x", "markdown": "outside"}
        ]);
        let (out, problems) = clean(Format::Blocks, shadow.clone()).unwrap();
        assert_eq!(out.as_array().unwrap().len(), 1, "{out}");
        assert_eq!(out[0]["children"][0]["markdown"], "inside");
        assert_eq!(out[0]["tabs"][0]["children"], json!([]), "what's in an unknown block is checked too");
        assert_eq!(problems.len(), 2, "{problems:?}");
        assert!(check(Format::Blocks, &shadow).unwrap_err().contains("stat block"));
        assert!(check(Format::Blocks, &json!([shadow[0]["children"][0], shadow[1]])).is_err());
        // and a patch can't make one
        let mut c = out.clone();
        let ops = vec![json!({"op": "add", "path": "/blocks/-", "value": {"type": "empty", "id": "x"}})];
        assert!(apply(&mut c, Format::Blocks, ops).is_err());
        assert_eq!(c, out);
    }

    #[test]
    fn depth_is_capped_however_its_built() {
        let nested = |n: usize| (0..n).fold(json!(1), |v, _| json!({"x": v}));
        // the set's own JSON, past 64
        let deep = json!([{"type": "chart", "id": "c", "spec": nested(63)}]);
        assert!(clean(Format::Blocks, deep.clone()).unwrap_err().contains("nested more than 64"));
        assert!(check(Format::Blocks, &deep).is_err());
        let fine = json!([{"type": "chart", "id": "c", "spec": nested(62)}]);
        clean(Format::Blocks, fine.clone()).unwrap();
        check(Format::Blocks, &fine).unwrap();
        // patches that each nest a little, until the next would pass it: that one's dropped whole
        let mut c = json!([{"type": "chart", "id": "c", "spec": {}}]);
        let mut path = "/b/c/spec".to_string();
        let mut added = 0;
        loop {
            let before = c.clone();
            let ops = vec![json!({"op": "add", "path": format!("{path}/y"), "value": nested(9)})];
            if apply(&mut c, Format::Blocks, ops).is_err() {
                assert_eq!(c, before);
                break;
            }
            added += 1;
            path += "/y";
            path += &"/x".repeat(8);
        }
        assert!(!deeper_than(&c, MAX_JSON_DEPTH) && deeper_than(&c, MAX_JSON_DEPTH - 10), "{added} patches");
        // a board too
        let board = json!({"items": [{"id": "a", "title": "A", "extra": nested(63)}]});
        assert!(check(Format::Board, &board).is_err());
    }

    // ---------------------------------------------------------------- a pane on a test stream

    struct NoMethods;

    impl super::super::host::NodeMethods for NoMethods {
        fn answer<'a>(
            &'a self,
            _: &'a super::super::manifest::Manifest,
            _: &'a str,
            _: Value,
        ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Value, String>> + Send + 'a>> {
            Box::pin(async { Err("nothing here".to_string()) })
        }
    }

    /// A blocks pane on an extension that isn't running, its frames on a test stream.
    fn test_pane(name: &str) -> (Arc<Panes>, Arc<Live>, Arc<Stream>, PathBuf) {
        test_pane_for(name, json!({"pane": "pane_1", "extension": "demo", "open": "counter"}))
    }

    /// [`test_pane`], opened with `params`.
    fn test_pane_for(name: &str, params: Value) -> (Arc<Panes>, Arc<Live>, Arc<Stream>, PathBuf) {
        let dir = std::env::temp_dir().join(format!("mbn-{name}-{}", std::process::id()));
        let root = dir.join("package");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(
            root.join("extension.toml"),
            "[extension]\nid = \"demo\"\nname = \"Demo\"\nversion = \"0.1.0\"\n\n[run]\ncommand = [\"true\"]\nruntime = \"binary\"\n\n\
             [[panes]]\nid = \"counter\"\ntitle = \"Counter\"\nformat = \"blocks\"\nopens = [\"command\"]\n",
        )
        .unwrap();
        let manifest = super::super::manifest::Manifest::load(&root).unwrap();
        let launch = super::super::host::Launch {
            node: "n".into(),
            machine: "m".into(),
            settings: json!({}),
            config_dir: dir.join("config/demo"),
            roots: vec![],
            env: vec![],
            python: None,
            sdk: None,
            uv: crate::uv::Uv::none("none in tests"),
        };
        let host = Host::new(root, manifest, &dir.join("state"), launch, Arc::new(NoMethods), None);
        let stream = Stream::new(crate::proto::Offer::default());
        let panes = Panes::new(stream.clone(), "m".into());
        let cmd = Command { id: 1, kind: OPEN_KIND.into(), params, machine: None, created_by: None };
        let (live, _notes) = panes.register(Some(host), &cmd, &jobparams::params(&cmd.params).unwrap()).unwrap();
        (panes, live, stream, dir)
    }

    /// core's open as the fixture has it, read through PaneOpenParams: what the pane keeps of it; and what it gives
    /// back once it's closed, as PaneOpenResult.
    #[tokio::test]
    async fn the_fixtures_open() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../proto/fixtures/jobs/pane.open.json");
        let job: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        let mut params = job["params"].clone();
        params["open"] = json!("counter"); // the stand-in's pane
        let (panes, live, _stream, dir) = test_pane_for("fixture-open", params);
        assert_eq!((live.id.as_str(), live.ext.as_str(), live.open.as_str()), ("pane_42", "resolve", "counter"));
        assert_eq!(live.target, json!({"project": "Episode 12", "timeline": 2}));
        assert_eq!((&live.person, live.thread), (&json!("james"), Some(5918)));
        let closed = PaneOpenResult {
            seconds: Some(buffa_types::google::protobuf::Duration { seconds: 900, ..Default::default() }).into(),
            inputs: Some(12),
            sent: Some(840),
            dropped: Some(0),
            ..Default::default()
        };
        assert_eq!(jobparams::value(&closed), job["result"]);
        // an open of the wrong shape fails, naming the field
        let bad = Command {
            id: 2,
            kind: OPEN_KIND.into(),
            params: json!({"pane": "pane_43", "open": ["counter"]}),
            machine: None,
            created_by: None,
        };
        let out = panes.perform(|_| None, &bad).await;
        assert_eq!((out.status, out.message.as_str()), ("failed", r#"open: ["counter"] isn't text"#));
        assert_eq!((thread_id(Some("thr_0")), thread_id(Some("5918")), thread_id(None)), (None, None, None));
        let _ = std::fs::remove_dir_all(dir);
    }

    fn frames(rx: &mut mpsc::UnboundedReceiver<String>) -> Vec<Value> {
        std::iter::from_fn(|| rx.try_recv().ok()).map(|f| serde_json::from_str(&f).unwrap()).collect()
    }

    #[tokio::test]
    async fn a_flood_waits_in_the_pane_not_on_the_stream() {
        let (panes, live, stream, dir) = test_pane("flood");
        let mut rx = stream.connect_for_test();
        let mut view = View::default();
        let big = |n: usize| {
            json!([{"type": "text", "id": "t", "markdown": format!("{n} {}", "x".repeat(900 << 10))},
                                    {"type": "stat", "id": "n", "label": "n", "value": 0}])
        };
        // nothing drains the stream: it stops taking sets once the backlog's high, and the pane keeps
        // up with what the extension sends
        for n in 0..60 {
            panes.note(&live, &mut view, "pane.set", json!({"pane": "pane_1", "blocks": big(n)}));
            panes.flush(&live, &mut view);
        }
        let sent = frames(&mut rx);
        assert!(stream.backlog() <= BACKLOG + MAX_FRAME, "{} bytes waiting", stream.backlog());
        assert!((4..=6).contains(&sent.len()), "{} sets sent", sent.len());
        assert!(view.dirty);
        // patches while it's behind apply to what's kept, and aren't sent
        panes.note(
            &live,
            &mut view,
            "pane.patch",
            json!({"pane": "pane_1", "patch": [{"op": "add", "path": "/b/n/value", "value": 7}]}),
        );
        assert!(frames(&mut rx).is_empty());
        // it drains: one set, all of it, the next seq
        let mut rx = stream.connect_for_test();
        panes.flush(&live, &mut view);
        let after = frames(&mut rx);
        assert_eq!(after.len(), 1);
        assert_eq!((after[0]["op"].as_str(), after[0]["seq"].as_u64()), (Some("set"), Some(sent.len() as u64)));
        assert!(after[0]["blocks"][0]["markdown"].as_str().unwrap().starts_with("59 "));
        assert_eq!(after[0]["blocks"][1]["value"], 7);
        // then patches go as they come again
        panes.note(
            &live,
            &mut view,
            "pane.patch",
            json!({"pane": "pane_1", "patch": [{"op": "add", "path": "/b/n/value", "value": 8}]}),
        );
        let patch = frames(&mut rx);
        assert_eq!((patch[0]["op"].as_str(), patch[0]["seq"].as_u64()), (Some("patch"), Some(sent.len() as u64 + 1)));
        assert!(!view.dirty);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The pane's frames to core, after `f` ran and any task it spawned had a moment.
    async fn after(rx: &mut mpsc::UnboundedReceiver<String>, f: impl FnOnce()) -> Vec<Value> {
        f();
        tokio::time::sleep(Duration::from_millis(50)).await;
        frames(rx)
    }

    fn pointer(seq: u64) -> Value {
        json!({"t": "pane", "id": "pane_1", "seq": seq, "op": "input",
               "event": {"kind": "pointer", "x": 0.5, "y": 0.5, "phase": "down", "button": "left", "clicks": 1}})
    }

    #[tokio::test]
    async fn remote_controls_input_passes_only_while_a_grant_holds() {
        let (panes, live, stream, dir) = test_pane("control");
        let mut rx = stream.connect_for_test();
        let reasons = |got: Vec<Value>| -> Vec<String> {
            got.iter().filter(|f| f["op"] == "refused").map(|f| f["reason"].as_str().unwrap().to_string()).collect()
        };
        // no grant: refused here, never asked of the extension
        assert_eq!(reasons(after(&mut rx, || panes.on_frame(pointer(0))).await), ["control is off"]);
        // a grant: it reaches the extension (which isn't running here, so the host says no)
        *live.control.lock().unwrap() =
            Some(Grant { until: unix_now() + 60, by: "james".into(), device: "iPhone".into(), n: 1 });
        let got = reasons(after(&mut rx, || panes.on_frame(pointer(1))).await);
        assert!(got.len() == 1 && got[0] != "control is off", "{got:?}");
        for kind in ["scroll", "key", "text"] {
            let mut f = pointer(2);
            f["event"] = json!({"kind": kind});
            f["seq"] = json!(match kind {
                "scroll" => 2,
                "key" => 3,
                _ => 4,
            });
            let got = reasons(after(&mut rx, || panes.on_frame(f)).await);
            assert!(got.len() == 1 && got[0] != "control is off", "{kind}: {got:?}");
        }
        // its time passed: refused again; a tap needs no grant
        live.control.lock().unwrap().as_mut().unwrap().until = unix_now() - 1;
        assert_eq!(reasons(after(&mut rx, || panes.on_frame(pointer(5))).await), ["control is off"]);
        let tap = json!({"t": "pane", "id": "pane_1", "seq": 6, "op": "input", "event": {"kind": "tap", "block": "b"}});
        let got = reasons(after(&mut rx, || panes.on_frame(tap)).await);
        assert!(got.len() == 1 && got[0] != "control is off", "{got:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn control_ends_on_a_stop_or_its_own_time_and_core_hears_it() {
        let (panes, live, stream, dir) = test_pane("uncontrol");
        let mut rx = stream.connect_for_test();
        let controlled = |got: Vec<Value>| -> Vec<Value> {
            got.into_iter().filter(|f| f["op"] == "controlled").map(|f| json!([f["until"], f["reason"]])).collect()
        };
        *live.control.lock().unwrap() =
            Some(Grant { until: unix_now() + 60, by: "james".into(), device: "iPhone".into(), n: 7 });
        // an older grant's end leaves a newer one alone
        assert!(controlled(after(&mut rx, || panes.end_control(&live, Some(6), "its time ran out")).await).is_empty());
        assert!(live.controlled());
        assert_eq!(
            controlled(after(&mut rx, || panes.end_control(&live, Some(7), "its time ran out")).await),
            [json!([null, "its time ran out"])]
        );
        assert!(live.control.lock().unwrap().is_none());
        // a stop from an app, through core: said whether or not a grant held, so the switch is right
        *live.control.lock().unwrap() =
            Some(Grant { until: unix_now() + 60, by: "james".into(), device: "iPhone".into(), n: 8 });
        let stop = json!({"t": "pane_ctl", "id": "pane_1", "op": "control", "signed": null});
        assert_eq!(controlled(after(&mut rx, || panes.on_frame(stop.clone())).await), [json!([null, "stopped"])]);
        assert_eq!(controlled(after(&mut rx, || panes.on_frame(stop)).await), [json!([null, "stopped"])]);
        assert!(!live.controlled());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_grant_is_refused_without_pointman_open_or_a_signature_check() {
        let (panes, _live, stream, dir) = test_pane("grant");
        let mut rx = stream.connect_for_test();
        let grant = json!({"t": "pane_ctl", "id": "pane_1", "op": "control",
                           "signed": {"device": "1A2B-3C4D-5E6F-7A8B", "payload": "{}", "signature": "x"}});
        let reason = |got: Vec<Value>| got.into_iter().find(|f| f["op"] == "controlled").map(|f| f["reason"].clone());
        TEST_APP_OPEN.store(false, Ordering::Relaxed);
        let got = reason(after(&mut rx, || panes.on_frame(grant.clone())).await);
        TEST_APP_OPEN.store(true, Ordering::Relaxed);
        assert_eq!(got, Some(json!("Pointman isn't open on m, so it couldn't show it's being controlled")));
        let got = reason(after(&mut rx, || panes.on_frame(grant)).await);
        assert_eq!(got, Some(json!("this node can't check a device's signature yet")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn resend_and_titles_go_through_the_panes_task() {
        let (panes, live, stream, dir) = test_pane("resend");
        let mut rx = stream.connect_for_test();
        let mut view = View::default();
        panes.note(&live, &mut view, "pane.set", json!({"pane": "pane_1", "blocks": [{"type": "empty", "id": "e"}]}));
        assert_eq!(frames(&mut rx).len(), 1);
        // the frames task only marks it; the pane's task sends it
        panes.on_frame(json!({"t": "pane_ctl", "id": "pane_1", "op": "resend"}));
        panes.on_frame(json!({"t": "pane_ctl", "id": "pane_1", "op": "resend"}));
        assert!(frames(&mut rx).is_empty());
        panes.flush(&live, &mut view);
        let again = frames(&mut rx);
        assert_eq!(again.len(), 1, "two asks, one set");
        assert_eq!((again[0]["op"].as_str(), again[0]["seq"].as_u64()), (Some("set"), Some(1)));
        // a title that isn't text is dropped, not sent empty
        panes.note(&live, &mut view, "pane.title", json!({"pane": "pane_1", "title": 3}));
        assert!(frames(&mut rx).is_empty());
        assert_eq!(live.dropped.load(Ordering::Relaxed), 1);
        panes.note(&live, &mut view, "pane.title", json!({"pane": "pane_1", "title": "Three"}));
        assert_eq!(frames(&mut rx)[0], json!({"t": "pane_ctl", "id": "pane_1", "op": "title", "title": "Three"}));
        // a get on a blocks pane: 404
        panes.on_frame(json!({"t": "pane_ctl", "id": "pane_1", "op": "get", "req": 4, "path": "index.html"}));
        tokio::time::sleep(Duration::from_millis(100)).await;
        let f = frames(&mut rx);
        assert_eq!(
            (f[0]["op"].as_str(), f[0]["status"].as_u64(), f[0]["seq"].as_u64()),
            (Some("file"), Some(404), Some(2))
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn page_folders_are_the_extensions_own() {
        let (_panes, live, _stream, dir) = test_pane("folders");
        let host = &live.host;
        std::fs::create_dir_all(dir.join("package/pages")).unwrap();
        std::fs::create_dir_all(dir.join("state/demo/pages")).unwrap();
        let root = dir.join("package").canonicalize().unwrap();
        assert_eq!(page_folder(host, None).unwrap(), root);
        assert_eq!(page_folder(host, Some("pages")).unwrap(), root.join("pages"));
        // inside its state folder, never that folder itself (its log, its checkpoints)
        let state = dir.join("state/demo");
        assert!(page_folder(host, Some(state.join("pages").to_str().unwrap())).is_ok());
        assert!(page_folder(host, Some(state.to_str().unwrap())).unwrap_err().contains("isn't one of its own"));
        // out of its package, or the node's working folder: never
        assert!(page_folder(host, Some("..")).is_err());
        assert!(page_folder(host, Some("/")).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn relative_permitted_folders_are_the_packages() {
        let dir = std::env::temp_dir().join(format!("mbn-permfolders-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("shared")).unwrap();
        std::fs::write(
            dir.join("extension.toml"),
            "[extension]\nid = \"demo\"\nname = \"Demo\"\nversion = \"0.1.0\"\n\n[run]\ncommand = [\"true\"]\nruntime = \"binary\"\n\n\
             [permissions]\nfolders = [\".\", \"shared\"]\n",
        )
        .unwrap();
        let manifest = super::super::manifest::Manifest::load(&dir).unwrap();
        assert_eq!(manifest.permissions.folders, [".", "shared"]);
        let launch = super::super::host::Launch {
            node: "n".into(),
            machine: "m".into(),
            settings: json!({}),
            config_dir: dir.join("config/demo"),
            roots: vec![],
            env: vec![],
            python: None,
            sdk: None,
            uv: crate::uv::Uv::none("none in tests"),
        };
        let host = Host::new(dir.clone(), manifest, &dir.join("state"), launch, Arc::new(NoMethods), None);
        // "." is the package, not the node's working folder (`/` under launchd)
        let cwd = std::env::current_dir().unwrap();
        assert!(page_folder(&host, Some(cwd.to_str().unwrap())).unwrap_err().contains("isn't one of its own"));
        assert!(page_folder(&host, Some("shared")).is_ok());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
