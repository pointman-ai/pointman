//! Agents' posts as they write them (MB-1206, docs/dev/stream.md "Drafts"): unless node.toml's `live_posts` is false, a Claude
//! Code run says each piece of its `create_post` calls as the model writes it (`--include-partial-messages`), and the
//! node sends core the text so far, for the apps showing that thread.
//!
//! The run's keeper keeps those pieces out of its log (they'd more than double it): only a `create_post`'s, in
//! `run-<id>.partial` ([`Pieces`]), which goes with the run. The node follows that file ([`follow`]) and sends what
//! each post says so far, its secrets hidden ([`Masker::mask_unfinished`]), at most every [`EVERY`] and less often as
//! it grows. Nothing else a run does is read here: no other tool's arguments, no thinking, no subagent.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{json, Map, Value};
use tokio::sync::oneshot;

use crate::stream::Stream;
use crate::traces::{read_given, Masker};
use crate::types::pointman::v1 as pb;
use pb::draft_frame::{part::Part as P, End, Op, Part, Words};

/// The one tool whose words are shown.
const TOOL: &str = "mcp__pointman__create_post";
/// How often the pieces are read.
const LOOK: Duration = Duration::from_millis(100);
/// How often a draft is sent while it's short; one of [`MAX_TEXT`] bytes waits a second and a half more.
const EVERY: Duration = Duration::from_millis(200);
/// How often a draft is said again while nothing in it changes, so core knows its call is still open.
const AGAIN: Duration = Duration::from_secs(10);
/// A draft's text at most (core refuses more): what's past it waits for the post.
const MAX_TEXT: usize = 32 << 10;
/// And its parts (stream.proto).
const MAX_PARTS: usize = 100;
/// A block's kinds, as blocks.proto names them: any other is said as `block`, never by what the model wrote.
const KINDS: [&str; 9] = ["chart", "list", "files", "code", "layout", "ask", "spawn", "custom", "empty"];
/// Ends a string the model is still writing, inside [`so_far`]'s value.
const OPEN: char = '\u{f8ff}';

// ------------------------------------------------------------------------------------------------- the keeper's side

/// Where a run's pieces are. The node makes it, empty, before the run's keeper starts: that it's there is what tells
/// the keeper to keep them.
pub fn file(logs: &Path, run: i64) -> PathBuf {
    logs.join(format!("run-{run}.partial"))
}

/// Makes a run's pieces file, owner-only.
pub fn make(logs: &Path, run: i64) -> std::io::Result<()> {
    let mut o = std::fs::OpenOptions::new();
    o.create(true).write(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    o.open(file(logs, run)).map(drop)
}

/// What a run says, as its keeper reads it: which lines are pieces, and what's kept of them.
#[derive(Default)]
pub struct Pieces {
    /// The `create_post` calls being written, by their place in the model's message.
    writing: HashMap<u64, String>,
    /// Those not answered yet, being written included.
    going: HashSet<String>,
}

impl Pieces {
    /// Whether a line is a piece (so not for the log), and what the pieces' file says of it.
    pub fn take(&mut self, line: &str) -> (bool, Vec<Value>) {
        if line.contains(r#""type":"stream_event""#) {
            if let Ok(v) = serde_json::from_str::<Value>(line) {
                if v["type"] == "stream_event" {
                    return (true, self.piece(&v));
                }
            }
        }
        if self.going.is_empty() || !line.contains("tool_result") {
            return (false, vec![]);
        }
        let Ok(v) = serde_json::from_str::<Value>(line) else { return (false, vec![]) };
        let results = v["message"]["content"].as_array().map(Vec::as_slice).unwrap_or_default();
        let answered = results.iter().filter(|b| b["type"] == "tool_result").filter_map(|b| b["tool_use_id"].as_str());
        (false, answered.filter(|id| self.going.remove(*id)).map(|id| json!({"done": id})).collect())
    }

    fn piece(&mut self, v: &Value) -> Vec<Value> {
        if !v["parent_tool_use_id"].is_null() {
            return vec![]; // a subagent's
        }
        let e = &v["event"];
        let index = e["index"].as_u64().unwrap_or(u64::MAX);
        match e["type"].as_str() {
            // a new message: one still being written in the last was given up (the model stopped, or was asked again)
            Some("message_start") => {
                let left: Vec<String> = self.writing.drain().map(|(_, id)| id).collect();
                left.iter().filter(|id| self.going.remove(*id)).map(|id| json!({"done": id})).collect()
            }
            Some("content_block_start") => {
                self.writing.remove(&index);
                let b = &e["content_block"];
                match (b["type"].as_str(), b["name"].as_str(), b["id"].as_str()) {
                    (Some("tool_use"), Some(TOOL), Some(id)) => {
                        self.writing.insert(index, id.into());
                        self.going.insert(id.into());
                        vec![json!({"start": id})]
                    }
                    _ => vec![],
                }
            }
            Some("content_block_delta") => match (self.writing.get(&index), e["delta"]["partial_json"].as_str()) {
                (Some(id), Some(json)) if !json.is_empty() => vec![json!({"add": id, "json": json})],
                _ => vec![],
            },
            Some("content_block_stop") => {
                self.writing.remove(&index).map(|id| json!({"whole": id})).into_iter().collect()
            }
            _ => vec![],
        }
    }
}

// --------------------------------------------------------------------------------------------- arguments, so far

/// What a call's arguments say so far: JSON cut off anywhere. A string cut off ends with [`OPEN`]; a key, a number or
/// a word cut off isn't there yet.
fn so_far(json: &str) -> Value {
    Json { s: json, at: 0, depth: 0 }.value().unwrap_or(Value::Null)
}

/// how deep lists and records go, as serde_json's own: `value` calls itself, and a stack that runs out ends the node
const DEEPEST: usize = 128;

struct Json<'a> {
    s: &'a str,
    at: usize,
    depth: usize,
}

impl Json<'_> {
    fn next(&mut self) -> Option<u8> {
        let rest = &self.s.as_bytes()[self.at..];
        self.at += rest.iter().position(|b| !b.is_ascii_whitespace())?;
        Some(self.s.as_bytes()[self.at])
    }

    fn eat(&mut self, b: u8) -> bool {
        let there = self.next() == Some(b);
        self.at += usize::from(there);
        there
    }

    /// The value here; None once there's no more, it isn't JSON, or it's too deep.
    fn value(&mut self) -> Option<Value> {
        if self.depth == DEEPEST {
            return None;
        }
        self.depth += 1;
        let v = self.value_here();
        self.depth -= 1;
        v
    }

    fn value_here(&mut self) -> Option<Value> {
        match self.next()? {
            b'{' => {
                self.at += 1;
                let mut m = Map::new();
                while self.next() == Some(b'"') {
                    let key = self.string();
                    if key.ends_with(OPEN) || !self.eat(b':') {
                        break;
                    }
                    let Some(v) = self.value() else { break };
                    m.insert(key, v);
                    if !self.eat(b',') {
                        break;
                    }
                }
                self.eat(b'}');
                Some(Value::Object(m))
            }
            b'[' => {
                self.at += 1;
                let mut a = vec![];
                while self.next().is_some_and(|b| b != b']') {
                    let Some(v) = self.value() else { break };
                    a.push(v);
                    if !self.eat(b',') {
                        break;
                    }
                }
                self.eat(b']');
                Some(Value::Array(a))
            }
            b'"' => Some(Value::String(self.string())),
            _ => {
                // a number, true, false or null: whole once something comes after it
                let rest = &self.s[self.at..];
                let n = rest.find(|c: char| matches!(c, ',' | '}' | ']') || c.is_ascii_whitespace())?;
                self.at += n;
                serde_json::from_str(&rest[..n]).ok()
            }
        }
    }

    fn string(&mut self) -> String {
        let from = self.at;
        let b = self.s.as_bytes();
        let mut i = from + 1;
        while i < b.len() && b[i] != b'"' {
            i += if b[i] == b'\\' { 2 } else { 1 };
        }
        if i < b.len() {
            self.at = i + 1;
            return serde_json::from_str(&self.s[from..=i]).unwrap_or_default();
        }
        // cut off: up to the last whole character (an escape, or half of a surrogate pair, may be cut too)
        self.at = b.len();
        let mut end = b.len();
        while end > from {
            if self.s.is_char_boundary(end) {
                if let Ok(s) = serde_json::from_str::<String>(&format!("{}\"", &self.s[from..end])) {
                    return s + &OPEN.to_string();
                }
            }
            if b.len() - end > 12 {
                break; // not a cut: it isn't a string
            }
            end -= 1;
        }
        OPEN.to_string()
    }
}

/// Where a post goes and what it says so far, its secrets hidden: None until both are known. A DM given as `@handle`
/// isn't shown as it's written.
fn words(args: &Value, masker: &Masker) -> Option<(Option<String>, Option<String>, Vec<Part>)> {
    // an id, `ch_7` or 7, once it's whole
    let id = |key: &str, prefix: &str| {
        let n = match &args[key] {
            Value::Number(n) => n.to_string(),
            Value::String(s) => s.strip_prefix(prefix).unwrap_or(s).to_string(),
            _ => return None,
        };
        (!n.is_empty() && n.len() < 19 && n.bytes().all(|b| b.is_ascii_digit())).then(|| format!("{prefix}{n}"))
    };
    let thread = id("in_thread", "post_");
    let channel = id("channel", "ch_");
    if thread.is_none() && (channel.is_none() || !args["in_thread"].is_null()) {
        return None;
    }
    let (mut parts, mut left) = (vec![], MAX_TEXT);
    for b in args["blocks"].as_array()? {
        let text = match b {
            Value::String(s) => Some(s.clone()),
            Value::Object(m) => match m.get("text") {
                Some(t) => Some(match (t, &t["markdown"]) {
                    (Value::String(s), _) | (_, Value::String(s)) => s.clone(),
                    _ => continue,
                }),
                None if m.is_empty() => continue,
                None => None,
            },
            _ => continue,
        };
        let part = match text {
            // a block written as JSON in a string, which core reads as that block
            Some(t) if t.trim_start().starts_with('{') => P::Other("block".into()),
            Some(t) => {
                let mut t = match t.strip_suffix(OPEN) {
                    Some(t) => masker.mask_unfinished(t),
                    None => masker.mask(&t),
                };
                if t.len() > left {
                    t.truncate((0..=left).rev().find(|i| t.is_char_boundary(*i)).unwrap_or(0));
                }
                left -= t.len();
                if t.trim().is_empty() {
                    continue;
                }
                P::Text(t)
            }
            None => {
                let kind = b.as_object().and_then(|m| KINDS.iter().find(|k| m.contains_key(**k)));
                P::Other(kind.copied().unwrap_or("block").into())
            }
        };
        parts.push(Part { part: Some(part), ..Default::default() });
        if parts.len() == MAX_PARTS || left == 0 {
            break;
        }
    }
    (!parts.is_empty()).then_some((channel, thread, parts))
}

// ------------------------------------------------------------------------------------------------- the node's side

/// One post being written, and what core was last told of it.
#[derive(Default)]
struct Draft {
    json: String,
    /// Something came since it was last looked at.
    new: bool,
    whole: bool,
    told: Option<(pb::DraftFrame, Instant)>,
}

fn frame(run: i64, call: &str) -> pb::DraftFrame {
    pb::DraftFrame {
        run: pb::RunRef { id: format!("run_{run}"), ..Default::default() }.into(),
        call: call.into(),
        ..Default::default()
    }
}

/// A run's drafts, from its pieces.
struct Drafts {
    run: i64,
    open: BTreeMap<String, Draft>,
}

impl Drafts {
    /// One line of its pieces' file. An answered call's end, if core heard of it.
    fn take(&mut self, line: &str) -> Option<pb::DraftFrame> {
        let v: Value = serde_json::from_str(line).ok()?;
        let id = |k: &str| v[k].as_str().filter(|id| !id.is_empty() && id.len() <= 128);
        if let Some(call) = id("start") {
            self.open.insert(call.into(), Draft::default());
        } else if let Some(d) = id("add").and_then(|call| self.open.get_mut(call)) {
            d.json.push_str(v["json"].as_str().unwrap_or_default());
            d.new = true;
        } else if let Some(d) = id("whole").and_then(|call| self.open.get_mut(call)) {
            d.whole = true;
            d.new = true;
        } else if let Some(call) = id("done") {
            return self.open.remove(call)?.told.map(|_| ended(self.run, call));
        }
        None
    }

    /// The frames due now.
    fn due(&mut self, now: Instant, masker: impl Fn() -> Masker) -> Vec<pb::DraftFrame> {
        let mut out = vec![];
        for (call, d) in &mut self.open {
            let since = d.told.as_ref().map(|(_, at)| now.duration_since(*at));
            // its bytes past the first few hundred slow it: 32 KiB, a second and a half more
            let gap = EVERY + Duration::from_millis(d.json.len().min(MAX_TEXT) as u64 / 22);
            if d.new && (d.whole || since.is_none_or(|s| s >= gap)) {
                d.new = false;
                if let Some((channel, thread, parts)) = words(&so_far(&d.json), &masker()) {
                    let mut f = frame(self.run, call);
                    if let Some(id) = channel {
                        f.channel = pb::ChannelRef { id, ..Default::default() }.into();
                    }
                    if let Some(id) = thread {
                        f.in_thread = pb::PostRef { id, ..Default::default() }.into();
                    }
                    f.op = Some(Op::from(Words { parts, ..Default::default() }));
                    if d.told.as_ref().is_none_or(|(last, _)| *last != f) {
                        d.told = Some((f.clone(), now));
                        out.push(f);
                        continue;
                    }
                }
            }
            if let Some((f, at)) = d.told.as_mut().filter(|(_, at)| now.duration_since(*at) >= AGAIN) {
                *at = now;
                out.push(f.clone());
            }
        }
        out
    }

    /// The run is over: the ends of those core heard of.
    fn end(self) -> Vec<pb::DraftFrame> {
        self.open.into_iter().filter(|(_, d)| d.told.is_some()).map(|(call, _)| ended(self.run, &call)).collect()
    }
}

fn ended(run: i64, call: &str) -> pb::DraftFrame {
    pb::DraftFrame { op: Some(Op::from(End::default())), ..frame(run, call) }
}

/// A run whose drafts are followed, until this is dropped: then they end and its pieces go.
pub struct Following(#[allow(dead_code)] oneshot::Sender<()>);

/// Follows a run's pieces, if it keeps them.
pub fn follow(stream: Arc<Stream>, logs: PathBuf, run: i64) -> Option<Following> {
    let path = file(&logs, run);
    if !path.exists() {
        return None;
    }
    let (tx, mut over) = oneshot::channel::<()>();
    tokio::spawn(async move {
        let mut drafts = Drafts { run, open: BTreeMap::new() };
        let (mut at, mut pending) = (0u64, Vec::<u8>::new());
        loop {
            let more = crate::runs::read_from(&path, at);
            at += more.len() as u64;
            pending.extend_from_slice(&more);
            let whole = pending.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1);
            for line in String::from_utf8_lossy(&pending.drain(..whole).collect::<Vec<_>>()).lines() {
                if let Some(end) = drafts.take(line) {
                    stream.send_draft(end);
                }
            }
            // its secrets as they're known now: it may be given more as it works
            let masker = || {
                let mut m = Masker::default();
                m.add(read_given(&logs, run));
                m
            };
            for f in drafts.due(Instant::now(), masker) {
                stream.send_draft(f);
            }
            if tokio::time::timeout(LOOK, &mut over).await.is_ok() {
                break;
            }
        }
        for f in drafts.end() {
            stream.send_draft(f);
        }
        let _ = std::fs::remove_file(&path);
    });
    Some(Following(tx))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::traces::Hashed;

    fn event(e: Value) -> String {
        json!({"type": "stream_event", "event": e, "parent_tool_use_id": null}).to_string()
    }

    fn start(index: u64, id: &str, name: &str) -> String {
        event(json!({"type": "content_block_start", "index": index,
                     "content_block": {"type": "tool_use", "id": id, "name": name, "input": {}}}))
    }

    fn delta(index: u64, json: &str) -> String {
        event(json!({"type": "content_block_delta", "index": index,
                     "delta": {"type": "input_json_delta", "partial_json": json}}))
    }

    fn parts(f: &pb::DraftFrame) -> Vec<String> {
        let Some(Op::Words(w)) = &f.op else { return vec!["end".into()] };
        w.parts
            .iter()
            .map(|p| match p.part.as_ref().unwrap() {
                P::Text(t) => t.clone(),
                P::Other(k) => format!("<{k}>"),
            })
            .collect()
    }

    /// Only a create_post's pieces are kept, whatever else is written, and none of them goes in the run's log.
    #[test]
    fn only_a_posts_pieces_are_kept() {
        let mut p = Pieces::default();
        let none = |got: (bool, Vec<Value>)| assert_eq!(got, (true, vec![]));
        none(p.take(&start(0, "toolu_b", "Bash")));
        none(p.take(&delta(0, r#"{"command":"export KEY=hunter2"#)));
        none(p.take(&event(json!({"type": "content_block_delta", "index": 0,
                                  "delta": {"type": "thinking_delta", "thinking": "hmm"}}))));
        none(p.take(&start(1, "toolu_x", "mcp__other__create_post")));
        none(p.take(&start(1, "toolu_e", "mcp__pointman__update_post")));
        none(p.take(&delta(1, r#"{"blocks":["#)));
        assert_eq!(p.take(&start(2, "toolu_1", TOOL)), (true, vec![json!({"start": "toolu_1"})]));
        assert_eq!(p.take(&delta(2, "{\"a")), (true, vec![json!({"add": "toolu_1", "json": "{\"a"})]));
        // a subagent's, at the same place
        let sub = delta(2, "theirs").replace(r#""parent_tool_use_id":null"#, r#""parent_tool_use_id":"toolu_9""#);
        none(p.take(&sub));
        let stop = event(json!({"type": "content_block_stop", "index": 2}));
        assert_eq!(p.take(&stop), (true, vec![json!({"whole": "toolu_1"})]));
        none(p.take(&delta(2, "late")));
        // the log's own lines stay in it, and a result ends its call, once
        let result = |id: &str| {
            json!({"type": "user", "message": {"content": [{"type": "tool_result", "tool_use_id": id}]}}).to_string()
        };
        assert_eq!(p.take(&result("toolu_b")), (false, vec![]));
        assert_eq!(p.take(&result("toolu_1")), (false, vec![json!({"done": "toolu_1"})]));
        assert_eq!(p.take(&result("toolu_1")), (false, vec![]));
        // given up halfway: over once the next message starts
        p.take(&start(0, "toolu_2", TOOL));
        assert_eq!(p.take(&event(json!({"type": "message_start"}))), (true, vec![json!({"done": "toolu_2"})]));
        // a line that only talks of one is the log's
        assert!(!p.take(r#"{"type":"assistant","message":{"content":"\"type\":\"stream_event\""}}"#).0);
    }

    #[test]
    fn json_cut_off_anywhere_reads_as_what_is_there() {
        let all = r#"{"in_thread": "post_12", "n": 4, "blocks": ["a \"q\" \u00e9 \ud83d\ude00 é", {"text": {"markdown": "b\nc"}}, {"chart": {"x": [1, true]}}]}"#;
        assert_eq!(so_far(all), serde_json::from_str::<Value>(all).unwrap());
        let text = "a \"q\" é 😀 é";
        for i in (0..all.len()).filter(|i| all.is_char_boundary(*i)) {
            let v = so_far(&all[..i]);
            if let Some(s) = v["blocks"][0].as_str() {
                assert!(text.starts_with(s.trim_end_matches(OPEN)), "{i}: {s}");
                assert_eq!(s.ends_with(OPEN), s != text, "{i}");
            }
        }
        assert_eq!(so_far(r#"{"n": 4"#), json!({}), "a number may go on");
    }

    /// However deep it's nested, it's read to `DEEPEST` and no further: the stack would run out, and the node with it.
    #[test]
    fn json_nested_too_deep_is_left_there() {
        for open in ["[", r#"{"a":"#] {
            let v = so_far(&format!(r#"{{"in_thread": "post_12", "blocks": ["hi", {}"#, open.repeat(200_000)));
            assert_eq!((&v["in_thread"], &v["blocks"][0]), (&json!("post_12"), &json!("hi")));
            let (mut deep, mut at) = (0, &v["blocks"][1]);
            while let Some(next) = at.get(0).or_else(|| at.get("a")) {
                (deep, at) = (deep + 1, next);
            }
            assert!((100..DEEPEST).contains(&deep), "{deep}");
        }
    }

    #[test]
    fn a_post_so_far_is_its_blocks_in_order() {
        let m = Masker::default();
        let said = |v: Value| {
            words(&v, &m).map(|(c, t, p)| {
                (
                    c,
                    t,
                    parts(&pb::DraftFrame {
                        op: Some(Op::from(Words { parts: p, ..Default::default() })),
                        ..Default::default()
                    }),
                )
            })
        };
        let blocks = json!(["One", {"chart": {"title": "secret"}}, {"text": {"markdown": "Two"}}, {"mine_own": 1},
                            "{\"list\": {}}", {}, ""]);
        let want: Vec<String> = ["One", "<chart>", "Two", "<block>", "<block>"].map(String::from).into();
        assert_eq!(said(json!({"channel": 7, "blocks": blocks})), Some((Some("ch_7".into()), None, want.clone())));
        assert_eq!(said(json!({"in_thread": "post_9", "blocks": blocks})), Some((None, Some("post_9".into()), want)));
        // nowhere it can go yet, or ever
        for at in [json!(null), json!("@james"), json!(format!("ch_1{OPEN}")), json!("ch_"), json!({})] {
            assert_eq!(said(json!({"channel": at, "blocks": ["Hi"]})), None, "{at}");
        }
        assert_eq!(said(json!({"channel": 7, "in_thread": format!("post_1{OPEN}"), "blocks": ["Hi"]})), None);
        assert_eq!(said(json!({"channel": 7, "blocks": "Hi"})), None);
        // no more than core takes
        let long = said(json!({"channel": 7, "blocks": ["é".repeat(MAX_TEXT), "more"]})).unwrap().2;
        assert_eq!((long.len(), long[0].len()), (1, MAX_TEXT));
    }

    #[test]
    fn a_draft_is_sent_as_it_grows_said_again_and_ended() {
        let mut d = Drafts { run: 5, open: BTreeMap::new() };
        let t = Instant::now();
        let at = |ms: u64| t + Duration::from_millis(ms);
        let mut m = Masker::default();
        m.add([Hashed::of("open sesame now")]);
        let masker = || m.clone();
        let add = |d: &mut Drafts, json: &str| d.take(&json!({"add": "toolu_1", "json": json}).to_string());
        d.take(r#"{"start":"toolu_1"}"#);
        add(&mut d, r#"{"in_thread":"post_9","blocks":["Say open ses"#);
        let got = d.due(at(0), masker);
        assert_eq!((got.len(), parts(&got[0])), (1, vec!["Say ".to_string()]), "a secret's start waits");
        add(&mut d, "ame now, ok");
        assert!(d.due(at(100), masker).is_empty(), "too soon");
        assert_eq!(parts(&d.due(at(300), masker)[0]), ["Say «secret», "]);
        assert!(d.due(at(5000), masker).is_empty(), "nothing new");
        assert_eq!(parts(&d.due(at(10300), masker)[0]), ["Say «secret», "], "said again, as its call is open");
        add(&mut d, r#"."]}"#);
        d.take(r#"{"whole":"toolu_1"}"#);
        assert_eq!(parts(&d.due(at(10310), masker)[0]), ["Say «secret», ok."], "whole: at once");
        assert_eq!(parts(&d.take(r#"{"done":"toolu_1"}"#).unwrap()), ["end"]);
        // one core never heard of ends quietly; one it did ends with the run
        d.take(r#"{"start":"toolu_2"}"#);
        assert!(d.take(r#"{"done":"toolu_2"}"#).is_none());
        d.take(r#"{"start":"toolu_1"}"#);
        add(&mut d, r#"{"channel":"ch_7","blocks":["Hi there"#);
        assert_eq!(d.due(at(20000), masker).len(), 1);
        assert_eq!(d.end().iter().map(|f| f.call.as_str()).collect::<Vec<_>>(), ["toolu_1"]);
    }
}
