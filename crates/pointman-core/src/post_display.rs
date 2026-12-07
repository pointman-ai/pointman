//! A new post's blocks as CreatePost checks and keeps them (typed/blockrows.py `check`, `words`, `stored` and `write`,
//! through typed/blocks.py `block_dict` and server/post_blocks.py `check`): its words, its files, its display blocks
//! and its decision's marker, as rows. Only what Python surely takes and stores the same is answered here; anything
//! else is None, for Python to check and refuse in its own words.
//!
//! Each block is read as protobuf's JSON (what `stored` keeps, and what says which fields are set), and each family
//! takes only the fields Python reads for it, each as post_blocks checks it. What Python would take but ignore (a
//! table's encoding, a timeline item's title), and every doubt, is None.

use serde_json::{Map, Value};

use pointman_types::pb::Block;

use crate::error::ApiError;
use crate::py;
use crate::today::py_space;
use crate::workspace::decode;
use crate::Timed;

/// A block's row (post_blocks): its family, its body as `stored` writes it, its slot under its parent, its children.
pub(crate) struct Row {
    pub family: String,
    pub body: String,
    pub slot: String,
    pub children: Vec<Row>,
}

/// A post's blocks, checked: its words (blockrows.words), its rows, its files as attachments (asset, pinned version,
/// in order, once) and the image blocks' assets. An Ask is kept as a marker row; its decision is post_extras.rs's.
pub(crate) struct Display {
    pub text: String,
    pub rows: Vec<Row>,
    pub files: Vec<(i64, Option<i64>)>,
    pub images: Vec<i64>,
}

/// A block's id in the post (post_blocks.MAX_ID).
const NAME_MAX: usize = 128;
/// post_blocks.MAX_BYTES is 64 KB of the blocks as today's JSON: this stays well under it, counting each block, row and
/// item at a generous allowance on top of its stored JSON.
const SIZE_MAX: usize = 40 * 1024;
const SIZE_EACH: usize = 96;
/// How deep layouts nest (panes.MAX_DEPTH is 64 levels of JSON).
const DEPTH_MAX: usize = 6;
/// numbers.MAX_WHOLE: every number within ±2^53.
const WHOLE: f64 = 9_007_199_254_740_992.0;
const TONES: [&str; 5] = ["TONE_NEUTRAL", "TONE_GOOD", "TONE_WARN", "TONE_BAD", "TONE_INFO"];

/// The blocks as a new post brings them, checked; None for anything Python must check or refuse.
pub(crate) fn checked(blocks: &[Block]) -> Option<Display> {
    let json: Vec<Value> = blocks.iter().map(serde_json::to_value).collect::<Result<_, _>>().ok()?;
    checked_json(&json)
}

/// [`checked`] for blocks as protobuf's JSON, with no ids (a change's, read from their rows and edited as JSON).
pub(crate) fn checked_json(json: &[Value]) -> Option<Display> {
    if json.is_empty() {
        return None;
    }
    let mut seen = Seen::default();
    let mut rows = vec![];
    for b in json {
        rows.push(block(b, 1, &mut seen)?);
    }
    if seen.asks > 1 {
        return None;
    }
    // names: a given one, else `_n` in walk order (blockrows.check), each unique in the post
    let mut names = std::collections::HashSet::new();
    let mut n = 0;
    for given in &seen.names {
        let name = match given {
            Some(s) => s.clone(),
            None => {
                n += 1;
                format!("_{n}")
            }
        };
        if !names.insert(name) {
            return None;
        }
    }
    let text = words(json).join("\n\n");
    if text.is_empty() && (seen.others || seen.files.is_empty()) {
        return None; // Python's 422: a post with other blocks needs words, and every post words or files
    }
    let first_text = json[0].get("text").is_some_and(|t| t.get("heading").is_none());
    if text.starts_with('/') && (json.len() > 1 || !first_text) {
        return None; // blockrows.commanded's 422
    }
    if seen.size > SIZE_MAX {
        return None;
    }
    Some(Display { text, rows, files: seen.files, images: vec![] })
}

/// Every image block's asset in this workspace (post_blocks._image); false sends the post to Python. A typed post's
/// image is a files block, checked as an attachment, so CreatePost's are none today.
pub(crate) async fn images_here<C: deadpool_postgres::GenericClient>(
    db: &Timed<C>,
    ws: i64,
    images: &[i64],
) -> Result<bool, ApiError> {
    for asset in images {
        let sql =
            "SELECT 1 FROM assets a JOIN projects p ON p.id = a.project_id WHERE a.id = $1 AND p.workspace_id = $2";
        if db.query_opt(sql, &[asset, &ws]).await?.is_none() {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The post's rows, depth first, as blockrows.write puts them: each under its parent (a tab's id its slot, else ''),
/// in its place there.
pub(crate) async fn write(
    tx: &Timed<impl deadpool_postgres::GenericClient>,
    mid: i64,
    rows: &[Row],
) -> Result<(), ApiError> {
    let mut todo: Vec<(&Row, Option<i64>, i32)> =
        rows.iter().enumerate().rev().map(|(i, r)| (r, None, i as i32)).collect();
    while let Some((row, parent, position)) = todo.pop() {
        let n: i64 = tx
            .query_one(
                "INSERT INTO post_blocks (message_id, parent_id, slot, position, family, body) \
                 VALUES ($1, $2, $3, $4, $5, $6) RETURNING id",
                &[&mid, &parent, &row.slot, &position, &row.family, &row.body],
            )
            .await?
            .get(0);
        todo.extend(row.children.iter().enumerate().rev().map(|(i, c)| (c, Some(n), i as i32)));
    }
    Ok(())
}

/// What the walk found: names in walk order (None for one Python names `_n`), files, asks, other blocks than words
/// and files, and the size so far.
#[derive(Default)]
struct Seen {
    names: Vec<Option<String>>,
    files: Vec<(i64, Option<i64>)>,
    asks: usize,
    others: bool,
    size: usize,
}

/// blockrows.word_blocks' words: each text block's that isn't a heading, stripped, depth first through layouts.
fn words(blocks: &[Value]) -> Vec<String> {
    let mut out = vec![];
    for b in blocks {
        if let Some(t) = b.get("text").filter(|t| t.get("heading").is_none()) {
            let w = t.get("markdown").and_then(Value::as_str).unwrap_or("").trim_matches(py_space);
            if !w.is_empty() {
                out.push(w.to_string());
            }
        } else if let Some(children) = b.pointer("/layout/stack/children").and_then(Value::as_array) {
            out.extend(words(children));
        }
    }
    out
}

/// Only these keys.
fn only(v: &Value, keys: &[&str]) -> Option<()> {
    v.as_object()?.keys().all(|k| keys.contains(&k.as_str())).then_some(())
}

fn text(v: Option<&Value>) -> bool {
    v.is_none_or(Value::is_string)
}

/// A number as numbers.problem takes it: finite, within ±2^53 (doubles come as numbers; NaN and ∞ as text).
fn number(v: &Value) -> Option<f64> {
    v.as_f64().filter(|x| x.is_finite() && x.abs() <= WHOLE)
}

fn tone(v: Option<&Value>) -> bool {
    v.is_none_or(|t| t.as_str().is_some_and(|t| TONES.contains(&t)))
}

/// No two the same.
fn unique<'a>(ids: impl Iterator<Item = &'a str>) -> Option<()> {
    let mut seen = std::collections::HashSet::new();
    ids.into_iter().all(|i| seen.insert(i)).then_some(())
}

fn array(v: Option<&Value>) -> Option<&[Value]> {
    match v {
        None => Some(&[]),
        Some(v) => v.as_array().map(Vec::as_slice),
    }
}

/// One block and its children: checked, its row made; None for anything Python must decide.
fn block(b: &Value, depth: usize, seen: &mut Seen) -> Option<Row> {
    let o = b.as_object()?;
    if o.contains_key("id") || depth > DEPTH_MAX {
        return None;
    }
    let name = match o.get("name") {
        None => None,
        Some(n) => Some(n.as_str().filter(|n| (1..=NAME_MAX).contains(&n.chars().count()))?.to_string()),
    };
    seen.names.push(name);
    let mut families = o.iter().filter(|(k, _)| *k != "name");
    let (family, f) = families.next()?;
    if families.next().is_some() {
        return None;
    }
    let mut children = vec![];
    let mut kept = Map::new();
    match family.as_str() {
        "text" => text_block(f)?,
        "chart" => chart(f, seen)?,
        "list" => list(f, seen)?,
        "files" => files(f, seen)?,
        "code" => code(f, seen)?,
        "empty" => only(f, &["title", "note"]).filter(|_| text(f.get("title")) && text(f.get("note")))?,
        "layout" => {
            let s = f.get("stack")?;
            only(f, &["stack"])?;
            only(s, &["children", "horizontal", "gap"])?;
            if s.get("gap").is_some_and(|g| number(g).is_none()) {
                return None;
            }
            for c in array(s.get("children"))? {
                children.push(block(c, depth + 1, seen)?);
            }
            seen.others = true;
        }
        "ask" => {
            // a new post's decision (blockrows.asked): a choice, its options and pick for the decision's own check
            only(f, &["choice"])?;
            only(f.get("choice")?, &["options", "pick"])?;
            if depth > 1 {
                return None;
            }
            seen.asks += 1;
            seen.others = true;
            seen.size += SIZE_EACH;
            let marker = serde_json::json!({"ask": {"choice": {}}});
            return Some(Row { family: "ask".into(), body: py::dumps(&marker, true), slot: String::new(), children });
        }
        _ => return None, // spawn, extension_answer, custom, input, view: Python's to refuse or keep
    }
    // stored(): the block without its id (never given here) and without its children
    for (k, v) in o {
        kept.insert(k.clone(), v.clone());
    }
    if let Some(s) = kept.get_mut("layout").and_then(|l| l.get_mut("stack")).and_then(Value::as_object_mut) {
        s.shift_remove("children");
    }
    let body = py::dumps(&Value::Object(kept), true);
    seen.size += body.len() + SIZE_EACH;
    Some(Row { family: family.clone(), body, slot: String::new(), children })
}

/// A text block, or a heading (level 1 to 3; unset is the app's).
fn text_block(t: &Value) -> Option<()> {
    only(t, &["markdown", "heading"])?;
    if let Some(h) = t.get("heading") {
        only(h, &["level", "subtitle"])?;
        if h.get("level").is_some_and(|l| !l.as_i64().is_some_and(|l| (1..=3).contains(&l))) || !text(h.get("subtitle"))
        {
            return None;
        }
    }
    text(t.get("markdown")).then_some(())
}

/// A table, or a stat, meter or ring (block_dict's chart_dict): no palette, which would make it a chart's spec.
fn chart(c: &Value, seen: &mut Seen) -> Option<()> {
    seen.others = true;
    only(c, &["type", "title", "description", "data", "encoding", "options", "tone", "link"])?;
    if !text(c.get("title")) || !text(c.get("description")) || !tone(c.get("tone")) || !text(c.get("link")) {
        return None;
    }
    let data = c.get("data").cloned().unwrap_or(Value::Object(Map::new()));
    only(&data, &["columns", "rows", "rowIds"])?;
    let columns: Vec<&str> = array(data.get("columns"))?.iter().map(Value::as_str).collect::<Option<_>>()?;
    unique(columns.iter().copied())?;
    let rows: Vec<&[Value]> =
        array(data.get("rows"))?.iter().map(|r| r.as_array().map(Vec::as_slice)).collect::<Option<_>>()?;
    let ids: Vec<&str> = array(data.get("rowIds"))?.iter().map(Value::as_str).collect::<Option<_>>()?;
    // a cell: text, a number, true/false or null (post_blocks._scalar), every number in bounds
    let cell = |v: &Value| v.is_null() || v.is_string() || v.is_boolean() || number(v).is_some();
    if !rows.iter().all(|r| r.iter().all(cell)) {
        return None;
    }
    seen.size += (rows.len() + 1) * SIZE_EACH;
    match c.get("type")?.as_str()? {
        "TYPE_TABLE" => {
            if ["encoding", "options", "tone", "link"].iter().any(|k| c.get(*k).is_some()) || ids.len() != rows.len() {
                return None;
            }
            if ids.iter().any(|i| i.is_empty()) || rows.iter().any(|r| r.len() > columns.len()) {
                return None;
            }
            unique(ids.iter().copied())
        }
        "TYPE_STAT" => {
            let ([row], true) = (rows.as_slice(), ids.is_empty()) else { return None };
            if row.len() != columns.len() {
                return None;
            }
            if let Some(e) = c.get("encoding") {
                only(e, &["x", "y", "series", "size", "label", "x2", "z"])?;
                for ch in e.as_object()?.values() {
                    only(ch, &["field", "type", "label", "timezone", "timeUnit"])?;
                    if !ch.as_object()?.values().all(Value::is_string) {
                        return None;
                    }
                }
            }
            let o = c.get("options").cloned().unwrap_or(Value::Object(Map::new()));
            only(&o, &["max", "ring", "fill"])?;
            let cell: std::collections::HashMap<&str, &Value> = columns.iter().copied().zip(row.iter()).collect();
            let value = cell.get("value")?;
            let shown = |v: &Value| v.is_string() || number(v).is_some();
            let beside = |k: &str, ok: &dyn Fn(&Value) -> bool| cell.get(k).is_none_or(|v| ok(v));
            if o.get("ring").is_some() {
                // a ring: its value and fill, out of `of` (its max) when given, with a detail and a link
                let fill = number(o.get("fill")?)?;
                let of_ok = o.get("max").is_none_or(|m| number(m).is_some());
                let ok = o.get("ring") == Some(&Value::Bool(true)) && (0.0..=1.0).contains(&fill) && of_ok;
                let cols = columns.iter().all(|k| ["value", "detail"].contains(k));
                (ok && cols && shown(value) && beside("detail", &Value::is_string)).then_some(())
            } else if let Some(max) = o.get("max") {
                // a meter: a number against its max, with a note
                let ok = number(max).is_some_and(|m| m > 0.0) && o.get("fill").is_none() && c.get("link").is_none();
                let cols = columns.iter().all(|k| ["value", "note"].contains(k));
                (ok && cols && number(value).is_some() && beside("note", &Value::is_string)).then_some(())
            } else {
                // a stat: its value, and a delta beside it
                let ok = o.get("fill").is_none() && c.get("link").is_none();
                let cols = columns.iter().all(|k| ["value", "delta"].contains(k));
                (ok && cols && shown(value) && beside("delta", &shown)).then_some(())
            }
        }
        _ => None, // a chart/v1 spec: Python's charts check
    }
}

/// A list (rows, cards or lines) or a timeline: no input (tap, more, swipe) and no members named (who).
fn list(l: &Value, seen: &mut Seen) -> Option<()> {
    seen.others = true;
    only(l, &["style", "items", "limit"])?;
    let items = array(l.get("items"))?;
    seen.size += items.len() * SIZE_EACH;
    let timeline = match l.get("style").map(Value::as_str) {
        None => false,
        Some(Some("STYLE_ROWS" | "STYLE_CARDS" | "STYLE_LINES")) => false,
        Some(Some("STYLE_TIMELINE")) => true,
        _ => return None,
    };
    if timeline {
        // block_dict's events: id, at, kind (its badge) and markdown; nothing else of an item is read
        if l.get("limit").is_some() {
            return None;
        }
        for i in items {
            only(i, &["id", "at", "badge", "markdown"])?;
            if !i.as_object()?.values().all(Value::is_string) {
                return None;
            }
        }
    } else {
        if l.get("limit").is_some_and(|n| !n.as_i64().is_some_and(|n| n >= 1)) {
            return None;
        }
        let keys = ["id", "title", "subtitle", "link", "badge", "icon", "tone", "context", "note", "at"];
        for i in items {
            only(i, &keys)?;
            if !tone(i.get("tone")) || !i.as_object()?.iter().all(|(k, v)| k == "tone" || v.is_string()) {
                return None;
            }
        }
    }
    unique(items.iter().map(|i| i.get("id").and_then(Value::as_str).unwrap_or("")))
}

/// A files block: the post's attachments, each a file and its pinned version (checked by CreatePost), and an image's
/// alt and size (blocks.proto's 1 to 4096).
fn files(f: &Value, seen: &mut Seen) -> Option<()> {
    only(f, &["files"])?;
    let refs = array(f.get("files"))?;
    if refs.is_empty() {
        return None;
    }
    for r in refs {
        only(r, &["file", "version", "alt", "width", "height"])?;
        let file = r.get("file")?;
        only(file, &["id"])?;
        let asset = decode("file", "file", file.get("id")?.as_str()?).ok()?;
        let version = match r.get("version") {
            None => None,
            Some(v) => {
                only(v, &["id"])?;
                Some(decode("ver", "version", v.get("id")?.as_str()?).ok()?)
            }
        };
        let side = |k: &str| r.get(k).is_none_or(|s| number(s).is_some_and(|s| (1.0..=4096.0).contains(&s)));
        if !text(r.get("alt")) || !side("width") || !side("height") {
            return None;
        }
        if !seen.files.contains(&(asset, version)) {
            seen.files.push((asset, version));
        }
    }
    seen.size += refs.len() * SIZE_EACH;
    Some(())
}

/// Code (its lines from 1, `to` after `from`) or a diff (counts from 0).
fn code(c: &Value, seen: &mut Seen) -> Option<()> {
    seen.others = true;
    let line = |v: Option<&Value>| v.map(|n| n.as_i64().filter(|n| *n >= 1));
    if let Some(s) = c.get("source") {
        only(c, &["source"])?;
        only(s, &["text", "language", "path", "firstLine", "fromLine", "toLine"])?;
        if !text(s.get("text")) || !text(s.get("language")) || !text(s.get("path")) {
            return None;
        }
        if let Some(first) = line(s.get("firstLine")) {
            first?;
        }
        match (line(s.get("fromLine")), line(s.get("toLine"))) {
            (None, None) => Some(()),
            (Some(Some(_)), None) => Some(()),
            (Some(Some(from)), Some(Some(to))) => (to >= from).then_some(()),
            _ => None,
        }
    } else {
        only(c, &["diff"])?;
        let d = c.get("diff")?;
        only(d, &["files"])?;
        let files = array(d.get("files"))?;
        seen.size += files.len() * SIZE_EACH;
        for f in files {
            only(f, &["path", "previousPath", "status", "additions", "deletions", "patch"])?;
            let count = |k: &str| f.get(k).is_none_or(|n| n.as_i64().is_some_and(|n| n >= 0));
            let texts = ["path", "previousPath", "status", "patch"].iter().all(|k| text(f.get(*k)));
            if !texts || !count("additions") || !count("deletions") {
                return None;
            }
        }
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn blocks(v: Value) -> Vec<Block> {
        pointman_types::install_registry();
        serde_json::from_value(v).unwrap()
    }

    fn bodies(rows: &[Row]) -> Vec<String> {
        let mut out = vec![];
        for r in rows {
            out.push(format!("{} {}", r.family, r.body));
            out.extend(bodies(&r.children).into_iter().map(|b| format!("  {b}")));
        }
        out
    }

    #[test]
    fn display_blocks_are_kept_as_stored() {
        let d = checked(&blocks(json!([
            {"text": {"markdown": " Release 18 "}},
            {"name": "h", "text": {"markdown": "Checks", "heading": {"level": 2}}},
            {"chart": {"type": "TYPE_TABLE", "title": "Checks", "data": {"columns": ["Check", "Result"],
                "rows": [["iOS", 3]], "rowIds": ["ios"]}}},
            {"layout": {"stack": {"horizontal": true, "gap": 8, "children": [
                {"chart": {"type": "TYPE_STAT", "title": "Tests", "data": {"columns": ["value"], "rows": [[1584]]},
                    "encoding": {"y": {"field": "value"}}, "tone": "TONE_GOOD"}},
                {"text": {"markdown": "beside"}}]}}},
            {"ask": {"choice": {"options": ["A", "B"], "pick": 2}}},
            {"files": {"files": [{"file": {"id": "file_7"}, "version": {"id": "ver_9"}}, {"file": {"id": "file_7"}, "version": {"id": "ver_9"}}]}},
        ])))
        .unwrap();
        assert_eq!(d.text, "Release 18\n\nbeside");
        assert_eq!(d.files, vec![(7, Some(9))]);
        assert_eq!(
            bodies(&d.rows),
            [
                r#"text {"text":{"markdown":" Release 18 "}}"#,
                r#"text {"name":"h","text":{"markdown":"Checks","heading":{"level":2}}}"#,
                r#"chart {"chart":{"type":"TYPE_TABLE","title":"Checks","data":{"columns":["Check","Result"],"rows":[["iOS",3.0]],"rowIds":["ios"]}}}"#,
                r#"layout {"layout":{"stack":{"horizontal":true,"gap":8.0}}}"#,
                r#"  chart {"chart":{"type":"TYPE_STAT","title":"Tests","data":{"columns":["value"],"rows":[[1584.0]]},"encoding":{"y":{"field":"value"}},"tone":"TONE_GOOD"}}"#,
                r#"  text {"text":{"markdown":"beside"}}"#,
                r#"ask {"ask":{"choice":{}}}"#,
                r#"files {"files":{"files":[{"file":{"id":"file_7"},"version":{"id":"ver_9"}},{"file":{"id":"file_7"},"version":{"id":"ver_9"}}]}}"#,
            ]
        );
    }

    #[test]
    fn doubts_go_to_python() {
        let words = json!({"text": {"markdown": "words"}});
        for b in [
            json!({"chart": {"type": "TYPE_BAR", "title": "x"}}),
            json!({"chart": {"type": "TYPE_TABLE", "palette": "PALETTE_CATEGORICAL"}}),
            json!({"custom": {"type": "x"}}),
            json!({"spawn": {}}),
            json!({"id": "block_3", "text": {"markdown": "x"}}),
            json!({"ask": {"question": {"text": "x"}}}),
            json!({"list": {"tap": true, "items": []}}),
            json!({"list": {"items": [{"id": "a", "title": "t", "swipe": [{"id": "s"}]}]}}),
            json!({"list": {"items": [{"id": "a", "title": "t", "who": {"id": "mem_1"}}]}}),
            json!({"list": {"items": [{"id": "a"}, {"id": "a"}]}}),
            json!({"layout": {"tabs": {}}}),
            json!({"chart": {"type": "TYPE_TABLE", "data": {"columns": ["a"], "rows": [[1e300]], "rowIds": ["r"]}}}),
            json!({"text": {"markdown": "x", "heading": {"level": 4}}}),
            json!({"code": {"source": {"text": "x", "toLine": 3}}}),
            json!({"name": "_1", "empty": {}}),
        ] {
            assert!(checked(&blocks(json!([words.clone(), b.clone()]))).is_none(), "{b}");
        }
        // two asks, no words beside a display block, a command with blocks
        let ask = json!({"ask": {"choice": {"options": ["A", "B"]}}});
        assert!(checked(&blocks(json!([words.clone(), ask.clone(), ask]))).is_none());
        assert!(checked(&blocks(json!([{"empty": {"title": "x"}}]))).is_none());
        assert!(checked(&blocks(json!([{"text": {"markdown": "/spawn x"}}, {"empty": {}}]))).is_none());
    }
}
