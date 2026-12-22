//! Posts as Python's core answers them (typed/posts.py `posts_pb` over v1/conversations.py `posts_out`): each post
//! its blocks from post_blocks, the drawn ones (an Ask, a Spawn card, an extension's answer) filled in from their
//! records (typed/blockrows.py `draw`), and what's around it (PostActivity: reactions, its thread, your pin, what its
//! words name, convert.py `activity_pb`), in a fixed number of reads however many posts. A post naming what only
//! Python resolves (a workflow, its run, a pane, terminal, milestone, sprint or Needs you record) goes to Python.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{json, Map, Value};

use crate::error::ApiError;
use crate::workspace::Workspace;
use crate::{stamp, Call};

/// A post's row, as posts_out reads it.
struct Row {
    id: i64,
    channel: i64,
    author: i64,
    created_at: f64,
    edited_at: Option<f64>,
    kind: String,
    meta: Map<String, Value>,
    item: Option<i64>,
    machine: Option<String>,
    in_thread: Option<i64>,
    reply_to: Option<i64>,
    also_in_channel: bool,
    replies: i64,
    last_reply_at: Option<f64>,
    last_reply: Option<i64>,
}

/// The posts numbered `ids`, in that order, as `call`'s caller reads them in `w`: (Posts, their PostActivity).
pub async fn render(call: &Call, w: &Workspace, ids: &[i64]) -> Result<(Vec<Value>, Vec<Value>), ApiError> {
    if ids.is_empty() {
        return Ok((vec![], vec![]));
    }
    let (db, me) = (&call.db, call.p.member_id);
    let ids = ids.to_vec();
    // the post's machine, else its author's while the author's in a session (conversations.py posts_out)
    let mut rows: HashMap<i64, Row> = HashMap::new();
    for r in db
        .query(
            "SELECT m.id, m.channel_id, m.author_id, m.created_at, m.edited_at, m.kind, m.meta, m.item_id, \
             COALESCE((SELECT name FROM machines WHERE id = m.machine_id), CASE WHEN a.session_id <> '' \
             THEN (SELECT name FROM machines WHERE id = a.machine_id) END), m.in_thread, m.reply_to, \
             m.also_in_channel, m.reply_count, m.last_reply_at, m.last_reply_id \
             FROM messages m JOIN members a ON a.id = m.author_id WHERE m.id = ANY($1)",
            &[&ids],
        )
        .await?
    {
        let meta = match r.get::<_, Option<String>>(6).map(|t| serde_json::from_str::<Value>(&t)) {
            None | Some(Ok(Value::Null)) => Map::new(),
            Some(Ok(Value::Object(o))) => o,
            _ => return Err(ApiError::to_python("a post whose meta isn't an object")),
        };
        rows.insert(
            r.get(0),
            Row {
                id: r.get(0),
                channel: r.get(1),
                author: r.get(2),
                created_at: r.get(3),
                edited_at: r.get(4),
                kind: r.get(5),
                meta,
                item: r.get(7),
                machine: r.get(8),
                in_thread: r.get(9),
                reply_to: r.get(10),
                also_in_channel: r.get(11),
                replies: r.get(12),
                last_reply_at: r.get(13),
                last_reply: r.get(14),
            },
        );
    }
    let rows: Vec<&Row> = ids.iter().filter_map(|i| rows.get(i)).collect();

    // the tasks it was given, the pages it links and the call it's about (one statement, as posts_out reads them)
    let mut given: HashMap<i64, Vec<i64>> = HashMap::new();
    let mut links: HashMap<i64, Vec<String>> = HashMap::new();
    let mut calls: HashMap<i64, i64> = HashMap::new();
    for r in db
        .query(
            "SELECT post_id, item_id, NULL AS url, at, CAST(NULL AS BIGINT) AS call_id FROM post_tasks \
             WHERE post_id = ANY($1) \
             UNION ALL SELECT post_id, NULL, url, at, NULL FROM post_links WHERE post_id = ANY($1) \
             UNION ALL SELECT post_id, NULL, NULL, 0, call_id FROM call_posts WHERE post_id = ANY($1) \
             ORDER BY post_id, at",
            &[&ids],
        )
        .await?
    {
        let post: i64 = r.get(0);
        if let Some(c) = r.get::<_, Option<i64>>(4) {
            calls.insert(post, c);
        } else if let Some(url) = r.get::<_, Option<String>>(2) {
            links.entry(post).or_default().push(url);
        } else if let Some(item) = r.get::<_, Option<i64>>(1) {
            given.entry(post).or_default().push(item);
        }
    }
    // what each one's words name (text_refs.load)
    let mut found: HashMap<i64, Vec<Found>> = HashMap::new();
    for r in db
        .query(
            "SELECT owner_id, start, stop, kind, target, written FROM text_refs \
             WHERE owner = 'post' AND field = 'body' AND owner_id = ANY($1) ORDER BY owner_id, start",
            &[&ids],
        )
        .await?
    {
        found.entry(r.get(0)).or_default().push(Found {
            start: r.get(1),
            stop: r.get(2),
            kind: r.get(3),
            target: r.get(4),
            written: r.get(5),
        });
    }
    // the items each is about: its own, those it was given, those its words name, once each (MB-618)
    let mut about: HashMap<i64, Vec<i64>> = HashMap::new();
    for r in &rows {
        let named = found.get(&r.id).into_iter().flatten().filter(|f| f.kind == "item");
        let mut list = vec![];
        for i in r.item.into_iter().chain(given.get(&r.id).cloned().unwrap_or_default()).chain(
            named
                .map(|f| f.target.parse::<i64>().map_err(|_| ApiError::to_python("an item ref that isn't a number")))
                .collect::<Result<Vec<_>, _>>()?,
        ) {
            if i != 0 && !list.contains(&i) {
                list.push(i);
            }
        }
        about.insert(r.id, list);
    }
    let mut refs = Refs::default();
    for f in found.values().flatten() {
        refs.want(&f.kind, &f.target)?;
    }
    let item_ids: Vec<i64> =
        about.values().flatten().chain(refs.items.iter()).copied().collect::<BTreeSet<_>>().into_iter().collect();
    let items = items_of(call, &item_ids).await?;
    if found.values().any(|f| !f.is_empty()) {
        refs.resolve(call, w).await?;
    }

    // the drawn blocks' records, and the members they name by handle (blockrows.record_handles)
    let questions = questions(call, rows.iter().filter(|r| r.kind == "question").map(|r| r.id).collect()).await?;
    let permissions = permissions(call, rows.iter().filter(|r| r.kind == "permission").map(|r| r.id).collect()).await?;
    let mut handles: BTreeSet<String> = BTreeSet::new();
    for r in &rows {
        let text = |v: Option<&Value>| v.and_then(Value::as_str).map(str::to_string);
        if let Some(d) = r.meta.get("decision").filter(|d| truthy(d)) {
            handles.extend(text(d.get("asker")));
            handles.extend(text(d.get("answer").and_then(|a| a.get("handle"))));
        }
        if let Some(s) = r.meta.get("secret_request").filter(|s| truthy(s)) {
            handles.extend(text(s.get("by")));
            handles.extend(text(s.get("stored_by")));
        }
        if r.kind == "spawn" {
            if let Some(s) = spawn_card(&r.meta) {
                handles.extend(text(s.get("handle")));
            }
        }
        if let Some(e) = r.meta.get("extension").filter(|e| truthy(e)) {
            handles.extend(text(e.get("asked_by")));
            handles.extend(text(e.get("tapped_by")));
        }
    }
    let wanted: Vec<String> = handles
        .iter()
        .filter(|h| !h.is_empty())
        .map(|h| h.trim_start_matches('@').to_lowercase())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let by_handle: HashMap<String, i64> = if wanted.is_empty() {
        HashMap::new()
    } else {
        db.query("SELECT handle, id FROM members WHERE handle = ANY($1)", &[&wanted])
            .await?
            .iter()
            .map(|r| (r.get(0), r.get(1)))
            .collect()
    };

    // the live states of the agents on READY spawn cards (blockrows.spawn_lives)
    let ready: Vec<i64> = rows
        .iter()
        .filter(|r| r.kind == "spawn")
        .filter_map(|r| spawn_card(&r.meta))
        .filter(|s| s.get("status").and_then(Value::as_str) == Some("ready"))
        .filter_map(|s| s.get("handle").and_then(Value::as_str))
        .filter_map(|h| by_handle.get(&h.trim_start_matches('@').to_lowercase()).copied())
        .collect();
    let lives = spawn_lives(call, &ready).await?;

    // blocks, from their rows (blockrows.read)
    let mut blocks = blocks_of(call, &ids).await?;

    // what's around each: reactions, threads, pins (posts_out, replies.threads, post_pins.pinned)
    let mut reactions: HashMap<i64, Vec<Value>> = HashMap::new();
    for r in db
        .query(
            "SELECT r.message_id, r.emoji, string_agg(CAST(m.id AS TEXT), ',') FROM reactions r \
             JOIN members m ON m.id = r.member_id WHERE r.message_id = ANY($1) GROUP BY r.message_id, r.emoji \
             ORDER BY MIN(r.created_at)",
            &[&ids],
        )
        .await?
    {
        let by: Vec<Value> = r
            .get::<_, Option<String>>(2)
            .unwrap_or_default()
            .split(',')
            .filter(|s| !s.is_empty())
            .map(|n| json!({"id": format!("mem_{n}")}))
            .collect();
        reactions.entry(r.get(0)).or_default().push(json!({"emoji": r.get::<_, String>(1), "by": by}));
    }
    let heads: Vec<Head> = rows
        .iter()
        .map(|r| Head {
            id: r.id,
            channel: r.channel,
            replies: r.replies,
            last_reply: r.last_reply,
            last_reply_at: r.last_reply_at,
        })
        .collect();
    let threads = threads(call, &heads).await?;
    let pinned: HashMap<i64, bool> = db
        .query("SELECT post_id, with_thread FROM post_pins WHERE member_id = $1 AND post_id = ANY($2)", &[&me, &ids])
        .await?
        .iter()
        .map(|r| (r.get(0), r.get(1)))
        .collect();

    let mut posts = vec![];
    let mut activity = vec![];
    for r in rows {
        let mut post = json!({
            "id": format!("post_{}", r.id), "channel": {"id": format!("ch_{}", r.channel)},
            "author": {"id": format!("mem_{}", r.author)}, "createdAt": stamp(r.created_at),
            "alsoInChannel": r.also_in_channel,
        });
        if let Some(t) = r.edited_at {
            post["editedAt"] = stamp(t).into();
        }
        if let Some(n) = r.reply_to {
            post["replyTo"] = json!({"id": format!("post_{n}")});
        }
        if let Some(n) = r.in_thread {
            post["inThread"] = json!({"id": format!("post_{n}")});
        }
        if let Some(m) = &r.machine {
            post["machine"] = json!({"name": m});
        }
        // its tasks: the items it's about that exist and are tasks (its own first)
        let tasks: Vec<Value> = about[&r.id]
            .iter()
            .filter_map(|i| items.get(i))
            .filter(|i| i.level == "task" || !LEVELS.iter().any(|(l, _, _)| *l == i.level))
            .map(|i| json!({"id": format!("task_{}", i.id)}))
            .collect();
        post["tasks"] = tasks.into();
        post["links"] = json!(links.get(&r.id).cloned().unwrap_or_default());
        if let Some(c) = calls.get(&r.id) {
            post["call"] = json!({"id": format!("call_{c}")});
        }
        if let Some(i) = r.item.and_then(|i| items.get(&i)) {
            post["item"] = i.object();
        }
        let mut own = blocks.remove(&r.id).unwrap_or_default();
        for b in own.iter_mut() {
            draw(b, r, &questions, &permissions, &by_handle, &lives)?;
        }

        let mut a = json!({"post": {"id": format!("post_{}", r.id)}});
        if let Some(rs) = reactions.remove(&r.id) {
            a["reactions"] = rs.into();
        }
        if let Some(t) = threads.get(&r.id) {
            a["thread"] = t.clone();
        }
        if let Some(with_thread) = pinned.get(&r.id) {
            a["pinned"] = (if *with_thread { "PINNED_THREAD" } else { "PINNED_POST" }).into();
        }
        // what its words name, each placed in the text block it's in (posts.py `placed`)
        let mut spans = vec![];
        let mut at = 0i32;
        for (block, words) in word_blocks(&own) {
            let n = words.encode_utf16().count() as i32;
            spans.push((block, at, at + n));
            at += n + 2;
        }
        let mut text_refs = vec![];
        for f in found.get(&r.id).into_iter().flatten() {
            let mut t = refs.text_ref(f, &items)?;
            if let Some((block, start, _)) = spans.iter().find(|(_, s, e)| *s <= f.start && f.start < *e) {
                t["block"] = json!({"id": block});
                t["start"] = (f.start - start).into();
                t["end"] = (f.stop - start).into();
            }
            text_refs.push(t);
        }
        a["refs"] = text_refs.into();
        post["blocks"] = own.into();
        posts.push(post);
        activity.push(a);
    }
    Ok((posts, activity))
}

// ---------------------------------------------------------------- blocks

/// Each post's blocks from post_blocks, children under their parents in order (blockrows.read): by post.
async fn blocks_of(call: &Call, ids: &[i64]) -> Result<HashMap<i64, Vec<Value>>, ApiError> {
    type Key = (i64, Option<i64>, String);
    let mut under: BTreeMap<Key, Vec<(i32, i64, String)>> = BTreeMap::new();
    for r in call
        .db
        .query(
            "SELECT id, message_id, parent_id, slot, position, body FROM post_blocks WHERE message_id = ANY($1)",
            &[&ids],
        )
        .await?
    {
        under.entry((r.get(1), r.get(2), r.get(3))).or_default().push((r.get(4), r.get(0), r.get(5)));
    }
    for v in under.values_mut() {
        v.sort_by_key(|(at, id, _)| (*at, *id));
    }
    fn block(
        under: &BTreeMap<Key, Vec<(i32, i64, String)>>,
        post: i64,
        id: i64,
        body: &str,
    ) -> Result<Value, ApiError> {
        let mut b: Value =
            serde_json::from_str(body).map_err(|_| ApiError::to_python("a block row that isn't JSON"))?;
        b["id"] = format!("block_{id}").into();
        with_kids(&mut b, &mut |slot, children| {
            for (_, n, text) in under.get(&(post, Some(id), slot.to_string())).into_iter().flatten() {
                children.push(block(under, post, *n, text)?);
            }
            Ok(())
        })?;
        Ok(b)
    }
    let mut out = HashMap::new();
    for ((post, parent, slot), list) in &under {
        if parent.is_some() || !slot.is_empty() {
            continue;
        }
        let mut made = vec![];
        for (_, n, text) in list {
            made.push(block(&under, *post, *n, text)?);
        }
        out.insert(*post, made);
    }
    Ok(out)
}

type Kids<'a> = dyn FnMut(&str, &mut Vec<Value>) -> Result<(), ApiError> + 'a;

/// Calls `f` with each of a block's lists of children and its slot, a tab's id (blockrows.kids).
fn with_kids(b: &mut Value, f: &mut Kids) -> Result<(), ApiError> {
    fn list<'a>(v: &'a mut Value, key: &str) -> &'a mut Vec<Value> {
        if !v.is_object() {
            *v = json!({});
        }
        let l = v.as_object_mut().unwrap().entry(key).or_insert_with(|| json!([]));
        if !l.is_array() {
            *l = json!([]);
        }
        l.as_array_mut().unwrap()
    }
    if let Some(layout) = b.get_mut("layout") {
        if let Some(stack) = layout.get_mut("stack") {
            f("", list(stack, "children"))?;
        } else if let Some(tabs) = layout.pointer_mut("/tabs/tabs").and_then(Value::as_array_mut) {
            for t in tabs {
                let id = t.get("id").and_then(Value::as_str).unwrap_or("").to_string();
                f(&id, list(t, "children"))?;
            }
        }
    } else if let Some(custom) = b.get_mut("custom") {
        f("", list(custom, "fallback"))?;
    }
    Ok(())
}

/// Python's truthiness of a JSON value: null, false, 0, "", [] and {} are false.
pub(crate) fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

/// str() of a JSON value as Python writes it: an object or a list goes to Python.
fn py_str(v: &Value) -> Result<String, ApiError> {
    Ok(match v {
        Value::String(s) => s.clone(),
        Value::Bool(true) => "True".into(),
        Value::Bool(false) => "False".into(),
        Value::Null => "None".into(),
        Value::Number(n) if n.is_f64() => return Err(ApiError::to_python("a record's float that str() writes")),
        Value::Number(n) => n.to_string(),
        _ => return Err(ApiError::to_python("a record's value that isn't text")),
    })
}

/// A text as Python's str.strip() leaves it.
fn strip(s: &str) -> &str {
    s.trim_matches(|c: char| c.is_whitespace() || ('\x1c'..='\x1f').contains(&c))
}

/// The blocks a post's words are in, with their words (blockrows.word_blocks): every text block that isn't a heading,
/// depth first through layouts.
fn word_blocks(blocks: &[Value]) -> Vec<(String, String)> {
    let mut out = vec![];
    for b in blocks {
        if let Some(t) = b.get("text") {
            let words = strip(t.get("markdown").and_then(Value::as_str).unwrap_or(""));
            if t.get("heading").is_none() && !words.is_empty() {
                out.push((b.get("id").and_then(Value::as_str).unwrap_or("").to_string(), words.to_string()));
            }
        } else if let Some(layout) = b.get("layout") {
            if let Some(kids) = layout.pointer("/stack/children").and_then(Value::as_array) {
                out.extend(word_blocks(kids));
            } else if let Some(tabs) = layout.pointer("/tabs/tabs").and_then(Value::as_array) {
                for t in tabs {
                    out.extend(word_blocks(t.get("children").and_then(Value::as_array).map_or(&[][..], |v| v)));
                }
            }
        }
    }
    out
}

// ---------------------------------------------------------------- drawn blocks (blockrows.draw)

fn member_of(by_handle: &HashMap<String, i64>, handle: Option<&Value>) -> Option<Value> {
    let h = handle.and_then(Value::as_str)?.trim_start_matches('@').to_lowercase();
    by_handle.get(&h).map(|n| json!({"id": format!("mem_{n}")}))
}

fn state(word: Option<&str>, map: &[(&str, &str)]) -> Option<String> {
    map.iter().find(|(w, _)| Some(*w) == word).map(|(_, s)| format!("STATE_{s}"))
}

/// A post's drawn block filled in from its records, and the drawn blocks among its children.
fn draw(
    b: &mut Value,
    r: &Row,
    questions: &HashMap<i64, Value>,
    permissions: &HashMap<i64, Value>,
    by_handle: &HashMap<String, i64>,
    lives: &HashMap<i64, &'static str>,
) -> Result<(), ApiError> {
    if b.get("spawn").is_some() {
        b["spawn"] = spawn(r, by_handle, lives);
    } else if b.get("extensionAnswer").is_some() {
        b["extensionAnswer"] = extension_answer(r.meta.get("extension").filter(|e| truthy(e)), by_handle)?;
    } else if let Some(ask) = b.get("ask") {
        let kind = ["choice", "permission", "secret", "question"].into_iter().find(|k| ask.get(*k).is_some());
        b["ask"] = ask_of(kind.unwrap_or("choice"), r, questions, permissions, by_handle)?;
    }
    with_kids(b, &mut |_, kids| {
        for k in kids {
            draw(k, r, questions, permissions, by_handle, lives)?;
        }
        Ok(())
    })
}

fn ask_of(
    kind: &str,
    r: &Row,
    questions: &HashMap<i64, Value>,
    permissions: &HashMap<i64, Value>,
    by_handle: &HashMap<String, i64>,
) -> Result<Value, ApiError> {
    let found = match kind {
        "choice" => {
            r.meta.get("decision").filter(|d| truthy(d)).map(|d| decision(d, &r.meta, by_handle)).transpose()?
        }
        "question" if r.kind == "question" => questions.get(&r.id).map(|q| {
            let mut q = q.clone();
            q["asker"] = json!({"id": format!("mem_{}", r.author)});
            q
        }),
        "permission" if r.kind == "permission" => permissions.get(&r.id).cloned(),
        "secret" => r.meta.get("secret_request").filter(|s| truthy(s)).map(|s| secret(s, by_handle)),
        _ => None,
    };
    Ok(found.unwrap_or_else(|| json!({kind: {}, "state": "STATE_GONE"})))
}

/// The decision in post `meta` as AnswerDecision and SettleDecision give it back (typed/conversations.py `ask_pb`).
pub(crate) async fn decision_ask(call: &Call, meta: &Map<String, Value>) -> Result<Value, ApiError> {
    let d = meta.get("decision").cloned().unwrap_or(Value::Null);
    let handles: Vec<String> = [d.get("asker"), d.get("answer").and_then(|a| a.get("handle"))]
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(|h| h.trim_start_matches('@').to_lowercase())
        .collect();
    let rows = call.db.query("SELECT handle, id FROM members WHERE handle = ANY($1)", &[&handles]).await?;
    decision(&d, meta, &rows.iter().map(|r| (r.get(0), r.get(1))).collect())
}

/// A post's decision (conversations.py decision_out) as its Ask (blockrows.decision_ask).
fn decision(d: &Value, meta: &Map<String, Value>, by_handle: &HashMap<String, i64>) -> Result<Value, ApiError> {
    let states = [("open", "OPEN"), ("answered", "ANSWERED"), ("settled", "SETTLED")];
    let decides: Vec<Value> = d
        .get("for")
        .and_then(Value::as_array)
        .map_or(&[][..], |v| v)
        .iter()
        .map(|m| Ok(json!({"id": format!("mem_{}", py_str(m)?)})))
        .collect::<Result<_, ApiError>>()?;
    let mut out = json!({"decides": decides, "choice": {"options": d.get("options").cloned().unwrap_or(json!([]))}});
    if let Some(s) = state(d.get("status").and_then(Value::as_str), &states) {
        out["state"] = s.into();
    }
    if let Some(pick) = d.get("pick").filter(|p| truthy(p)) {
        out["choice"]["pick"] = pick.clone();
    }
    if let Some(m) = member_of(by_handle, d.get("asker")) {
        out["asker"] = m;
    }
    let access = meta.get("access").filter(|a| truthy(a));
    if access.and_then(|a| a.get("extension")).is_some_and(truthy) {
        let a = access.unwrap();
        out["choice"]["signIn"] = json!({"extension": {"id": a.get("server").cloned().unwrap_or(Value::Null)}});
        if let Some(m) = a.get("machine").filter(|m| truthy(m)) {
            out["choice"]["signIn"]["machine"] = json!({"name": m});
        }
    }
    if let Some(a) = d.get("answer").filter(|a| truthy(a)) {
        let mut answer = json!({"text": a.get("text").cloned().unwrap_or(Value::Null)});
        if let Some(m) = member_of(by_handle, a.get("handle")) {
            answer["by"] = m;
        }
        if let Some(at) = a.get("at").and_then(Value::as_f64) {
            answer["at"] = stamp(at).into();
        }
        if let Some(c) = a.get("choice").filter(|c| !c.is_null()) {
            answer["choice"] = c.clone();
        }
        if let Some(p) = a.get("message_id").and_then(Value::as_i64) {
            answer["post"] = json!({"id": format!("post_{p}")});
        }
        let how = a.get("how").filter(|h| truthy(h)).and_then(Value::as_str).unwrap_or("answer");
        let hows = ["answer", "asker", "reply", "asked_again", "marked"];
        if hows.contains(&how) {
            answer["how"] = format!("HOW_{}", how.to_uppercase()).into();
        }
        out["answer"] = answer;
    }
    Ok(out)
}

/// A post's secret request as its Ask (blockrows.secret_ask).
fn secret(s: &Value, by_handle: &HashMap<String, i64>) -> Value {
    let mut fields = vec![];
    for f in s.get("fields").and_then(Value::as_array).map_or(&[][..], |v| v) {
        let mut field = json!({"name": f.get("name").cloned().unwrap_or(Value::Null),
                               "plain": f.get("plain") == Some(&Value::Bool(true)),
                               "optional": f.get("optional") == Some(&Value::Bool(true))});
        if let Some(t) = f.get("title").filter(|t| truthy(t)) {
            field["title"] = t.clone();
        }
        fields.push(field);
    }
    let mut out = json!({"secret": {"name": s.get("name").cloned().unwrap_or(Value::Null),
                                    "why": s.get("why").cloned().unwrap_or(Value::Null), "fields": fields}});
    if let Some(st) = state(s.get("status").and_then(Value::as_str), &[("open", "OPEN"), ("stored", "ANSWERED")]) {
        out["state"] = st.into();
    }
    if let Some(t) = s.get("title").filter(|t| truthy(t)) {
        out["secret"]["title"] = t.clone();
    }
    if let Some(m) = member_of(by_handle, s.get("by")) {
        out["asker"] = m;
    }
    if let Some(by) = s.get("stored_by").filter(|b| truthy(b)) {
        out["answer"] = json!({});
        if let Some(m) = member_of(by_handle, Some(by)) {
            out["answer"]["by"] = m;
        }
    }
    out
}

/// A spawn post's card as spawning.py keeps it, when it has its agent and state (conversations.py spawn_out).
fn spawn_card(meta: &Map<String, Value>) -> Option<&Map<String, Value>> {
    let card = meta.get("spawn")?.as_object()?;
    (card.get("handle").is_some_and(truthy) && card.get("status").is_some_and(truthy)).then_some(card)
}

/// A /spawn card (blockrows.spawn_pb): a READY one with its agent's live state from `lives`.
fn spawn(r: &Row, by_handle: &HashMap<String, i64>, lives: &HashMap<i64, &'static str>) -> Value {
    let Some(card) = spawn_card(&r.meta).filter(|_| r.kind == "spawn") else { return json!({}) };
    let states = [
        ("spawning", "SPAWNING"),
        ("ready", "READY"),
        ("failed", "FAILED"),
        ("despawned", "DESPAWNED"),
        ("setup", "SETUP"),
    ];
    let mut out = json!({});
    if let Some(s) = state(card.get("status").and_then(Value::as_str), &states) {
        out["state"] = s.into();
    }
    if let Some(m) = member_of(by_handle, card.get("handle")) {
        let id = m["id"].as_str().and_then(|i| i.strip_prefix("mem_")).and_then(|n| n.parse::<i64>().ok());
        if let Some(live) = id.and_then(|i| lives.get(&i)).filter(|_| out["state"] == "STATE_READY") {
            out["live"] = format!("LIVE_{}", live.to_uppercase()).into();
        }
        out["agent"] = m;
    }
    if let Some(m) = card.get("machine").filter(|m| truthy(m)) {
        out["machine"] = json!({"name": m});
    }
    for (field, key) in [("harness", "type"), ("label", "label"), ("folder", "dir"), ("task", "task"), ("note", "note")]
    {
        if let Some(v) = card.get(key).filter(|v| !v.is_null()) {
            out[field] = v.clone();
        }
    }
    out
}

/// These agents' live states, by member id (spawn_live.py `live`): offline, needs_you, working, idle or online.
async fn spawn_lives(call: &Call, ids: &[i64]) -> Result<HashMap<i64, &'static str>, ApiError> {
    use crate::at_work::{OPEN, SESSION_SEEN};
    let mut ids = ids.to_vec();
    ids.sort_unstable();
    ids.dedup();
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    let (db, now) = (&call.db, crate::now());
    let members = db
        .query(
            "SELECT id, session_id, session_status, session_seen, (SELECT name FROM machines \
             WHERE id = COALESCE(wake_machine_id, spawned_machine_id, machine_id)) FROM members WHERE id = ANY($1)",
            &[&ids],
        )
        .await?;
    let names: Vec<String> = members.iter().filter_map(|r| r.get::<_, Option<String>>(4)).collect();
    let seen: HashMap<String, f64> = db
        .query("SELECT name, last_seen FROM agents WHERE name = ANY($1)", &[&names])
        .await?
        .iter()
        .map(|r| (r.get(0), r.get(1)))
        .collect();
    let set = |rows: Vec<tokio_postgres::Row>| rows.iter().map(|r| r.get(0)).collect::<HashSet<i64>>();
    let running = set(db
        .query(
            "SELECT DISTINCT member_id FROM agent_runs WHERE member_id = ANY($1) AND status IN ('running', 'cancelling')",
            &[&ids],
        )
        .await?);
    let asked = set(db
        .query(
            "SELECT member_id FROM questions WHERE member_id = ANY($1) AND state = 'open' UNION \
             SELECT p.asked_by FROM permission_requests p WHERE p.asked_by = ANY($1) AND p.state = 'open' \
             AND p.created_at >= COALESCE((SELECT MAX(started_at) FROM agent_runs r WHERE r.member_id = p.asked_by), 0)",
            &[&ids],
        )
        .await?);
    // its busiest resident pane, on any machine: blocked, working, idle
    let mut resident: HashMap<i64, usize> = HashMap::new();
    for r in db.query("SELECT member_id, state FROM resident_sessions WHERE member_id = ANY($1)", &[&ids]).await? {
        if let Some(i) = ["blocked", "working", "idle"].iter().position(|s| *s == r.get::<_, String>(1)) {
            let e = resident.entry(r.get(0)).or_insert(i);
            *e = (*e).min(i);
        }
    }
    let mut out = HashMap::new();
    for m in &members {
        let id: i64 = m.get(0);
        let (sid, status, session_seen): (Option<String>, Option<String>, Option<f64>) = (m.get(1), m.get(2), m.get(3));
        let session = status.as_deref().filter(|s| {
            sid.as_deref().is_some_and(|s| !s.is_empty())
                && OPEN.contains(s)
                && session_seen.unwrap_or(0.0) > now - SESSION_SEEN
        });
        let pane = resident.get(&id).copied();
        let node = m.get::<_, Option<String>>(4).and_then(|n| seen.get(&n).copied());
        let state = if node.is_some_and(|t| now - t > crate::status::OFFLINE) {
            "offline"
        } else if asked.contains(&id) || pane == Some(0) || session == Some("waiting") {
            "needs_you"
        } else if running.contains(&id) || pane == Some(1) || session == Some("busy") {
            "working"
        } else if session.is_some() || pane == Some(2) {
            "idle"
        } else {
            "online"
        };
        out.insert(id, state);
    }
    Ok(out)
}

/// An extension's answer as ext_commands.py keeps it on the post (blockrows.extension_answer).
fn extension_answer(e: Option<&Value>, by_handle: &HashMap<String, i64>) -> Result<Value, ApiError> {
    let empty = json!({});
    let e = e.unwrap_or(&empty);
    let text = |k: &str| e.get(k).filter(|v| truthy(v)).cloned().unwrap_or(json!(""));
    let problems: Vec<String> = e
        .get("problems")
        .and_then(Value::as_array)
        .map_or(&[][..], |v| v)
        .iter()
        .map(py_str)
        .collect::<Result<_, _>>()?;
    let mut out = json!({"extension": {"id": text("id")}, "name": text("name"), "command": text("command"),
                         "problems": problems});
    let states = [("running", "RUNNING"), ("done", "DONE"), ("failed", "FAILED")];
    if let Some(s) = state(e.get("status").and_then(Value::as_str), &states) {
        out["state"] = s.into();
    }
    if let Some(m) = e.get("machine").filter(|m| truthy(m)) {
        out["machine"] = json!({"name": m});
    }
    for (field, key) in [("askedBy", "asked_by"), ("tappedBy", "tapped_by")] {
        if let Some(n) =
            e.get(key).filter(|h| truthy(h)).and_then(Value::as_str).and_then(|h| by_handle.get(&h.to_lowercase()))
        {
            out[field] = json!({"id": format!("mem_{n}")});
        }
    }
    if let Some(v) = e.get("error").filter(|v| truthy(v)) {
        out["error"] = py_str(v)?.into();
    }
    if let Some(v) = e.get("job").filter(|v| truthy(v)) {
        out["job"] = json!({"id": format!("job_{}", py_str(v)?)});
    }
    if let Some(v) = e.get("tapped").filter(|v| truthy(v)) {
        out["tapped"] = py_str(v)?.into();
    }
    if let Some(v) = e.get("asked_on").filter(|v| truthy(v)) {
        out["askedOn"] = json!({"id": format!("dev_{}", py_str(v)?)});
    }
    if let Some(p) = e.get("pane").and_then(Value::as_object) {
        let s = |k: &str| p.get(k).filter(|v| truthy(v)).map(py_str).transpose().map(Option::unwrap_or_default);
        out["pane"] = json!({"open": s("open")?, "at": s("at")?});
    }
    // a form card's or a verb's (form_cards.py, MB-1190): cancelled and expired stay STATE_FAILED
    for key in ["text", "label", "form"] {
        if let Some(v) = e.get(key).filter(|v| truthy(v)) {
            out[key] = py_str(v)?.into();
        }
    }
    for key in ["cancelled", "expired"] {
        if e.get(key).is_some_and(truthy) {
            out[key] = true.into();
        }
    }
    if let Some(v) = e.get("sign_in").filter(|v| truthy(v)) {
        out["signIn"] = json!({"id": format!("sgn_{}", py_str(v)?)});
    }
    Ok(out)
}

/// The question cards these posts are, as their Asks less who asked (terminals.py questions_out, blockrows.question_ask).
async fn questions(call: &Call, ids: Vec<i64>) -> Result<HashMap<i64, Value>, ApiError> {
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    let mut out = HashMap::new();
    for r in call
        .db
        .query(
            "SELECT q.message_id, q.id, q.text, q.kind, q.options, q.state, q.answer, m.id, q.answered_at, mc.name, \
             q.pane FROM questions q JOIN machines mc ON mc.id = q.machine_id \
             LEFT JOIN members m ON m.id = q.answered_by WHERE q.message_id = ANY($1)",
            &[&ids],
        )
        .await?
    {
        let options: Vec<Value> = serde_json::from_str(&r.get::<_, String>(4))
            .map_err(|_| ApiError::to_python("a question's options that aren't a list"))?;
        let options: Vec<Value> = options
            .iter()
            .map(|o| {
                json!({"key": o.get("key").cloned().unwrap_or(Value::Null),
                            "label": o.get("label").cloned().unwrap_or(Value::Null)})
            })
            .collect();
        let (kind, st, answer, by, at, machine, pane): (
            String,
            String,
            Option<String>,
            Option<i64>,
            Option<f64>,
            String,
            String,
        ) = (r.get(3), r.get(5), r.get(6), r.get(7), r.get(8), r.get(9), r.get(10));
        let mut q =
            json!({"text": r.get::<_, String>(2), "options": options, "id": format!("q_{}", r.get::<_, i64>(1))});
        match kind.as_str() {
            "permission" => q["kind"] = "KIND_PERMISSION".into(),
            "question" => q["kind"] = "KIND_QUESTION".into(),
            _ => {}
        }
        if !machine.is_empty() {
            q["machine"] = json!({"name": machine});
        }
        if !pane.is_empty() {
            q["pane"] = pane.into();
        }
        let mut ask = json!({"question": q});
        if let Some(s) = state(Some(&st), &[("open", "OPEN"), ("answered", "ANSWERED"), ("gone", "GONE")]) {
            ask["state"] = s.into();
        }
        if by.is_some() || answer.is_some() {
            let mut a = json!({});
            if let Some(n) = by {
                a["by"] = json!({"id": format!("mem_{n}")});
            }
            let keys: Vec<&str> = options.iter().map(|o| o["key"].as_str().unwrap_or("")).collect();
            if let Some(i) = answer.as_deref().and_then(|x| keys.iter().position(|k| *k == x)) {
                a["choice"] = (i + 1).into();
                a["text"] = options[i]["label"].clone();
            } else if let Some(x) = answer {
                a["text"] = x.into();
            }
            if let Some(t) = at {
                a["at"] = stamp(t).into();
            }
            ask["answer"] = a;
        }
        out.insert(r.get::<_, i64>(0), ask);
    }
    Ok(out)
}

/// The permission requests these posts are cards of, as their Asks (permissions.py permissions_out,
/// blockrows.permission_ask).
async fn permissions(call: &Call, ids: Vec<i64>) -> Result<HashMap<i64, Value>, ApiError> {
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    let mut out = HashMap::new();
    for r in call
        .db
        .query(
            "SELECT r.message_id, r.id, r.rule, r.list, mc.name, r.file, r.why, a.id, r.state, d.id, r.device, \
             r.result FROM permission_requests r JOIN machines mc ON mc.id = r.machine_id \
             JOIN members a ON a.id = r.asked_by LEFT JOIN members d ON d.id = r.decided_by \
             WHERE r.message_id = ANY($1)",
            &[&ids],
        )
        .await?
    {
        let mut p = json!({"rule": r.get::<_, String>(2), "list": r.get::<_, String>(3),
                           "machine": {"name": r.get::<_, String>(4)}, "why": r.get::<_, String>(6),
                           "id": format!("perm_{}", r.get::<_, i64>(1)), "file": r.get::<_, String>(5)});
        for (field, at) in [("result", 11), ("device", 10)] {
            if let Some(v) = r.get::<_, Option<String>>(at).filter(|v| !v.is_empty()) {
                p[field] = v.into();
            }
        }
        let mut ask = json!({"permission": p, "asker": {"id": format!("mem_{}", r.get::<_, i64>(7))}});
        let states = [
            ("open", "OPEN"),
            ("approved", "ANSWERED"),
            ("added", "ANSWERED"),
            ("failed", "ANSWERED"),
            ("declined", "DECLINED"),
        ];
        if let Some(s) = state(Some(&r.get::<_, String>(8)), &states) {
            ask["state"] = s.into();
        }
        if let Some(n) = r.get::<_, Option<i64>>(9) {
            ask["answer"] = json!({"by": {"id": format!("mem_{n}")}});
        }
        out.insert(r.get::<_, i64>(0), ask);
    }
    Ok(out)
}

// ---------------------------------------------------------------- threads and items

/// A thread's first post, as its line under it needs it.
pub(crate) struct Head {
    pub id: i64,
    pub channel: i64,
    pub replies: i64,
    pub last_reply: Option<i64>,
    pub last_reply_at: Option<f64>,
}

/// Each post's thread as GetThread gives it, replies or not (conversations.py `thread_out`): a thread.updated's.
pub(crate) async fn threads_of(call: &Call, ids: &[i64]) -> Result<HashMap<i64, Value>, ApiError> {
    let sql = "SELECT id, channel_id, reply_count, last_reply_id, last_reply_at FROM messages WHERE id = ANY($1)";
    let heads: Vec<Head> = (call.db.query(sql, &[&ids]).await?.iter())
        .map(|r| Head {
            id: r.get(0),
            channel: r.get(1),
            replies: r.get(2),
            last_reply: r.get(3),
            last_reply_at: r.get(4),
        })
        .collect();
    let mut out = threads(call, &heads).await?;
    let none: Vec<i64> = heads.iter().filter(|h| h.replies == 0).map(|h| h.id).collect();
    let sql = "SELECT post_id FROM thread_follows WHERE member_id = $1 AND post_id = ANY($2)";
    let followed: Vec<i64> = call.db.query(sql, &[&call.p.member_id, &none]).await?.iter().map(|r| r.get(0)).collect();
    for h in heads.iter().filter(|h| h.replies == 0) {
        out.insert(
            h.id,
            json!({"post": {"id": format!("post_{}", h.id)}, "channel": {"id": format!("ch_{}", h.channel)},
                                "following": followed.contains(&h.id)}),
        );
    }
    Ok(out)
}

/// Each post's thread line, for those with replies (replies.threads, conversations.py thread_summary).
pub(crate) async fn threads(call: &Call, rows: &[Head]) -> Result<HashMap<i64, Value>, ApiError> {
    let ids: Vec<i64> = rows.iter().filter(|r| r.replies != 0).map(|r| r.id).collect();
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    let (db, me) = (&call.db, call.p.member_id);
    let mut people: HashMap<i64, Vec<Value>> = HashMap::new();
    for r in db
        .query(
            "SELECT s.in_thread, a.id, MAX(s.id) AS last FROM messages s JOIN members a ON a.id = s.author_id \
             WHERE s.in_thread = ANY($1) AND s.deleted = 0 GROUP BY s.in_thread, a.id ORDER BY last DESC",
            &[&ids],
        )
        .await?
    {
        let list = people.entry(r.get(0)).or_default();
        if list.len() < 5 {
            list.push(json!({"id": format!("mem_{}", r.get::<_, i64>(1))}));
        }
    }
    let follows: HashMap<i64, Option<f64>> = db
        .query("SELECT post_id, done_at FROM thread_follows WHERE member_id = $1 AND post_id = ANY($2)", &[&me, &ids])
        .await?
        .iter()
        .map(|r| (r.get(0), r.get(1)))
        .collect();
    let unread: HashMap<i64, i64> = db
        .query(
            "SELECT s.in_thread, COUNT(*) FROM messages s \
             LEFT JOIN thread_follows f ON f.post_id = s.in_thread AND f.member_id = $1 \
             WHERE s.in_thread = ANY($2) AND s.deleted = 0 AND s.author_id != $1 \
             AND s.id > COALESCE(f.last_read_id, 0) GROUP BY s.in_thread",
            &[&me, &ids],
        )
        .await?
        .iter()
        .map(|r| (r.get(0), r.get(1)))
        .collect();
    let mut out = HashMap::new();
    for r in rows.iter().filter(|r| r.replies != 0) {
        let mut t = json!({"post": {"id": format!("post_{}", r.id)}, "channel": {"id": format!("ch_{}", r.channel)},
                           "replies": r.replies, "people": people.remove(&r.id).unwrap_or_default(),
                           "unread": unread.get(&r.id).copied().unwrap_or(0),
                           "following": follows.contains_key(&r.id)});
        if let Some(n) = r.last_reply {
            t["lastReply"] = json!({"id": format!("post_{n}")});
        }
        if let Some(at) = r.last_reply_at {
            t["lastReplyAt"] = stamp(at).into();
        }
        if let Some(Some(at)) = follows.get(&r.id) {
            t["doneAt"] = stamp(*at).into();
        }
        out.insert(r.id, t);
    }
    Ok(out)
}

/// An item's level as its ObjectRef's field and id prefix (convert.py LEVELS; anything else reads as a task).
const LEVELS: [(&str, &str, &str); 4] = [
    ("task", "task", "task"),
    ("epic", "epic", "epic"),
    ("project", "project", "project"),
    ("initiative", "initiative", "init"),
];

struct Item {
    id: i64,
    workspace: i64,
    level: String,
    closed: bool,
}

impl Item {
    fn object(&self) -> Value {
        let (_, field, prefix) = LEVELS.iter().find(|(l, _, _)| *l == self.level).unwrap_or(&LEVELS[0]);
        json!({*field: {"id": format!("{prefix}_{}", self.id)}})
    }
}

async fn items_of(call: &Call, ids: &[i64]) -> Result<HashMap<i64, Item>, ApiError> {
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    let rows = call
        .db
        .query(
            "SELECT id, workspace_id, level, category IN ('done', 'dropped') OR (level = 'project' AND archived_at IS NOT NULL) \
             FROM items WHERE id = ANY($1)",
            &[&ids],
        )
        .await?;
    Ok(rows
        .iter()
        .map(|r| (r.get(0), Item { id: r.get(0), workspace: r.get(1), level: r.get(2), closed: r.get(3) }))
        .collect())
}

// ---------------------------------------------------------------- what its words name (refs.py `Refs`)

/// One reference a post's words make, as text_refs keeps it.
struct Found {
    start: i32,
    stop: i32,
    kind: String,
    target: String,
    written: String,
}

/// The kinds refs.py resolves that this core does too, beside people, items, posts and channels.
pub(crate) const OTHERS: [&str; 9] =
    ["call", "run", "job", "approval", "machine", "secret", "extension", "workflow", "workflow_run"];

/// What the posts' words name, resolved for the reader: each one's state (open, done, no_access; missing when absent).
#[derive(Default)]
struct Refs {
    members: BTreeSet<i64>,
    items: BTreeSet<i64>,
    posts: BTreeSet<i64>,
    channels: BTreeSet<i64>,
    others: BTreeMap<&'static str, BTreeSet<String>>,
    states: HashMap<(&'static str, String), &'static str>,
    workspace: i64,
}

fn digits(t: &str) -> Option<i64> {
    (!t.is_empty() && t.len() <= 18 && t.bytes().all(|b| b.is_ascii_digit())).then(|| t.parse().ok()).flatten()
}

impl Refs {
    fn want(&mut self, kind: &str, target: &str) -> Result<(), ApiError> {
        let n = digits(target).filter(|n| *n > 0);
        match kind {
            "person" | "agent" => self.members.extend(n),
            "item" => self.items.extend(n),
            "post" => self.posts.extend(n),
            "channel" => self.channels.extend(n),
            "label" | "link" | "file" => {}
            k => match OTHERS.iter().find(|o| **o == k) {
                Some(o) => {
                    self.others.entry(o).or_default().insert(target.to_string());
                }
                None => return Err(ApiError::to_python(&format!("a post naming a {k}, which only Python resolves"))),
            },
        }
        Ok(())
    }

    async fn resolve(&mut self, call: &Call, w: &Workspace) -> Result<(), ApiError> {
        let (db, me, ws) = (&call.db, call.p.member_id, w.id);
        self.workspace = ws;
        let seen = "(ch.workspace_id = $2 AND (ch.kind = 'channel' OR ch.id IN \
                    (SELECT channel_id FROM channel_members WHERE member_id = $3)))";
        let ids = |s: &BTreeSet<i64>| s.iter().copied().collect::<Vec<i64>>();
        let mut put = |kind: &'static str, key: String, st: &'static str| {
            self.states.insert((kind, key), st);
        };
        if !self.members.is_empty() {
            for r in db
                .query(
                    "SELECT id, despawned_at IS NOT NULL AND despawned_at <> 0 FROM members WHERE id = ANY($1)",
                    &[&ids(&self.members)],
                )
                .await?
            {
                put("member", r.get::<_, i64>(0).to_string(), if r.get(1) { "done" } else { "open" });
            }
        }
        if !self.posts.is_empty() {
            let sql = format!(
                "SELECT m.id, {seen}, m.deleted FROM messages m JOIN channels ch ON ch.id = m.channel_id WHERE m.id = ANY($1)"
            );
            for r in db.query(&sql, &[&ids(&self.posts), &ws, &me]).await? {
                let st = if !r.get::<_, bool>(1) {
                    "no_access"
                } else if r.get::<_, i32>(2) != 0 {
                    "missing"
                } else {
                    "open"
                };
                put("post", r.get::<_, i64>(0).to_string(), st);
            }
        }
        if !self.channels.is_empty() {
            let sql =
                format!("SELECT ch.id, {seen}, ch.archived_at IS NOT NULL FROM channels ch WHERE ch.id = ANY($1)");
            for r in db.query(&sql, &[&ids(&self.channels), &ws, &me]).await? {
                let st = if !r.get::<_, bool>(1) {
                    "no_access"
                } else if r.get(2) {
                    "done"
                } else {
                    "open"
                };
                put("channel", r.get::<_, i64>(0).to_string(), st);
            }
        }
        let got = other_states(call, ws, &self.others).await?;
        self.states.extend(got);
        Ok(())
    }

    /// A TextRef for what a post's words name (convert.py text_ref_pb over refs.py `named`), counted from the post's
    /// words' start.
    fn text_ref(&self, f: &Found, items: &HashMap<i64, Item>) -> Result<Value, ApiError> {
        let n = digits(&f.target).unwrap_or(0);
        let state = |kind: &'static str, key: &str| *self.states.get(&(kind, key.to_string())).unwrap_or(&"missing");
        let (st, object, label): (&str, Option<Value>, Option<String>) = match f.kind.as_str() {
            "person" | "agent" => {
                if n == 0 {
                    return Err(ApiError::to_python("a person ref that isn't a number"));
                }
                (state("member", &f.target), Some(json!({"member": {"id": format!("mem_{n}")}})), None)
            }
            "item" => match items.get(&n) {
                None => ("missing", None, None),
                Some(i) if i.workspace != self.workspace => ("no_access", None, None),
                Some(i) => (if i.closed { "done" } else { "open" }, Some(i.object()), None),
            },
            "post" => (state("post", &f.target), Some(json!({"post": {"id": format!("post_{n}")}})), None),
            "channel" => (state("channel", &f.target), Some(json!({"channel": {"id": format!("ch_{n}")}})), None),
            "file" => ("open", Some(json!({"file": {"id": format!("file_{}", f.target)}})), None),
            "label" => ("open", None, Some(f.target.split_once('/').map_or("", |(_, n)| n).to_string())),
            "link" => ("open", Some(json!({"url": f.target})), Some(link_label(&f.target)?)),
            kind => {
                let kind = OTHERS
                    .iter()
                    .find(|o| **o == kind)
                    .copied()
                    .ok_or_else(|| ApiError::to_python("an unknown ref"))?;
                (state(kind, &f.target), Some(other_object(kind, &f.target)), None)
            }
        };
        let mut out = json!({"start": f.start, "end": f.stop, "written": f.written,
                             "state": format!("STATE_{}", st.to_uppercase())});
        if st == "no_access" {
            return Ok(out);
        }
        let is_url = object.as_ref().is_some_and(|o| o.get("url").is_some());
        if let Some(o) = object {
            out["object"] = o;
        }
        if let Some(l) = label.filter(|l| !l.is_empty() && *l != f.written && (is_url || out.get("object").is_none())) {
            out["label"] = l.into();
        }
        Ok(out)
    }
}

/// The reader's view of the other kinds' refs (refs.py `Refs`): (kind, key) to open, done or no_access; one that isn't
/// there is missing. Shared by posts' words and items' bodies.
pub(crate) async fn other_states(
    call: &Call,
    ws: i64,
    others: &BTreeMap<&'static str, BTreeSet<String>>,
) -> Result<HashMap<(&'static str, String), &'static str>, ApiError> {
    let (db, me) = (&call.db, call.p.member_id);
    let mut states = HashMap::new();
    let mut put = |kind: &'static str, key: String, st: &'static str| {
        states.insert((kind, key), st);
    };
    for (kind, keys) in others {
        let keys: Vec<String> = keys.iter().cloned().collect();
        let numbers: Vec<i64> = keys.iter().filter_map(|k| digits(k)).collect();
        // (key, workspace matches and the reader sees it, open)
        let rows: Vec<(String, bool, bool)> = match *kind {
            "call" => db
                .query(
                    "SELECT k.id, k.workspace_id = $2 AND (ch.kind = 'channel' OR EXISTS (SELECT 1 FROM \
                     channel_members cm WHERE cm.channel_id = ch.id AND cm.member_id = $3)), k.state <> 'ended' \
                     FROM calls k JOIN channels ch ON ch.id = k.channel_id WHERE k.id = ANY($1)",
                    &[&numbers, &ws, &me],
                )
                .await?
                .iter()
                .map(|r| (r.get::<_, i64>(0).to_string(), r.get(1), r.get(2)))
                .collect(),
            "run" => db
                .query(
                    "SELECT r.id, ch.workspace_id = $2 AND (ch.kind = 'channel' OR EXISTS (SELECT 1 FROM \
                     channel_members cm WHERE cm.channel_id = ch.id AND cm.member_id = $3)), \
                     r.status NOT IN ('done', 'failed', 'cancelled') FROM agent_runs r \
                     JOIN channels ch ON ch.id = r.channel_id JOIN members m ON m.id = r.member_id WHERE r.id = ANY($1)",
                    &[&numbers, &ws, &me],
                )
                .await?
                .iter()
                .map(|r| (r.get::<_, i64>(0).to_string(), r.get(1), r.get(2)))
                .collect(),
            "job" => db
                .query(
                    &format!(
                        "SELECT id, workspace_id = $2 AND {}, status NOT IN ('done', 'failed', 'cancelled') \
                         FROM requests WHERE id = ANY($1)",
                        crate::jobs::SHOWN
                    ),
                    &[&numbers, &ws],
                )
                .await?
                .iter()
                .map(|r| (r.get::<_, i64>(0).to_string(), r.get(1), r.get(2)))
                .collect(),
            "approval" => {
                let now = crate::now();
                db.query(
                    "SELECT id, workspace_id = $2 AND person_id = $3, state, expires_at FROM approvals \
                     WHERE id = ANY($1)",
                    &[&numbers, &ws, &me],
                )
                .await?
                .iter()
                .map(|r| {
                    let (st, expires): (String, Option<f64>) = (r.get(2), r.get(3));
                    // refkinds.approval_state: open while pending and not past its expiry
                    let pending = st == "pending" && !expires.is_some_and(|e| e != 0.0 && e < now);
                    (r.get::<_, i64>(0).to_string(), r.get(1), pending)
                })
                .collect()
            }
            "machine" => db
                .query(
                    "SELECT m.name, COALESCE(\
                       (SELECT w.workspace_id FROM node_machines n JOIN tokens t ON t.id = n.token_id \
                        JOIN workspace_members w ON w.member_id = t.member_id WHERE n.machine_id = m.id \
                        ORDER BY n.bound_at, w.workspace_id LIMIT 1), \
                       (SELECT w.workspace_id FROM machine_keys k2 JOIN tokens t ON t.name = k2.token_name \
                        JOIN workspace_members w ON w.member_id = t.member_id WHERE k2.machine_id = m.id \
                        ORDER BY w.workspace_id LIMIT 1), 1) = $2, true \
                     FROM machines m LEFT JOIN machine_keys k ON k.machine_id = m.id WHERE m.name = ANY($1) \
                     AND (k.machine_id IS NOT NULL OR EXISTS (SELECT 1 FROM node_machines n WHERE n.machine_id = m.id))",
                    &[&keys, &ws],
                )
                .await?
                .iter()
                .map(|r| (r.get(0), r.get(1), r.get(2)))
                .collect(),
            // refs.py `_workflows`: a workspace's own, a run open until it's done or failed
            "workflow" => db
                .query("SELECT id, workspace_id = $2, true FROM workflows WHERE id = ANY($1)", &[&numbers, &ws])
                .await?
                .iter()
                .map(|r| (r.get::<_, i64>(0).to_string(), r.get(1), r.get(2)))
                .collect(),
            "workflow_run" => db
                .query(
                    "SELECT r.id, w.workspace_id = $2, r.state NOT IN ('done', 'failed') FROM workflow_runs r \
                     JOIN workflows w ON w.id = r.workflow_id WHERE r.id = ANY($1)",
                    &[&numbers, &ws],
                )
                .await?
                .iter()
                .map(|r| (r.get::<_, i64>(0).to_string(), r.get(1), r.get(2)))
                .collect(),
            // refkinds.py `sees`: the reader's own (a task body's; a post's words leave these to Python)
            "terminal" => db
                .query(
                    "SELECT id, workspace_id = $2 AND member_id = $3, closed_at IS NULL FROM terminals \
                     WHERE id = ANY($1)",
                    &[&numbers, &ws, &me],
                )
                .await?
                .iter()
                .map(|r| (r.get::<_, i64>(0).to_string(), r.get(1), r.get(2)))
                .collect(),
            "secret" => db
                .query(
                    "SELECT name, revoked_at IS NULL, true FROM vault_items WHERE workspace_id = $1 AND name = ANY($2)",
                    &[&ws, &keys],
                )
                .await?
                .iter()
                .map(|r| (r.get(0), r.get(1), r.get(2)))
                .collect(),
            _ => {
                let known = crate::extensions::known(call, ws).await?;
                keys.iter().filter(|k| known.contains(*k)).map(|k| (k.clone(), true, true)).collect()
            }
        };
        for (key, sees, open) in rows {
            put(
                kind,
                key,
                if !sees {
                    "no_access"
                } else if open {
                    "open"
                } else {
                    "done"
                },
            );
        }
    }
    Ok(states)
}

/// An ObjectRef for another kind's ref (convert.py `OBJECTS`): by id, or a machine's or a vault item's name.
fn other_object(kind: &'static str, target: &str) -> Value {
    static ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[a-z]+_[0-9]+$").unwrap());
    let field = match kind {
        "machine" | "secret" if !ID.is_match(target) => "name",
        "machine" | "secret" | "extension" => "id",
        _ => "",
    };
    if field.is_empty() {
        // its id's prefix, and its ObjectRef field's JSON name
        let (prefix, key) = match kind {
            "approval" => ("apr", kind),
            "workflow" => ("flow", kind),
            "workflow_run" => ("flowrun", "workflowRun"),
            k => (k, k),
        };
        json!({key: {"id": format!("{prefix}_{}", target)}})
    } else {
        json!({kind: {field: target}})
    }
}

/// A link's words on its pill (refs.py `link`): a GitHub PR, issue or commit by its short name, else its host and
/// path. A board address goes to Python.
fn link_label(url: &str) -> Result<String, ApiError> {
    static GITHUB: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^https://github\.com/([^/\s]+)/([^/\s]+)/(pull|issues|commit)/([0-9A-Za-z]+)").unwrap()
    });
    if ["pointman://", "messageboard://", "dailies://"].iter().any(|s| url.starts_with(s)) {
        return Err(ApiError::to_python("a board address kept as a link"));
    }
    if let Some(m) = GITHUB.captures(url) {
        let (what, short) = match &m[3] {
            "commit" => ("@", m[4].chars().take(8).collect::<String>()),
            _ => ("#", m[4].to_string()),
        };
        return Ok(format!("{}/{}{what}{short}", &m[1], &m[2]));
    }
    // urlsplit: the address after its scheme, to the path's end
    let Some((_, rest)) = url.split_once("://").filter(|(s, _)| s.eq_ignore_ascii_case("https")) else {
        return Err(ApiError::to_python("a link that isn't https"));
    };
    let rest = rest.split(['?', '#']).next().unwrap_or("");
    let shown = rest.trim_end_matches('/');
    Ok(if shown.is_empty() { url.to_string() } else { shown.to_string() })
}
