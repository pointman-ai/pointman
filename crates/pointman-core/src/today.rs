//! TodayService.GetToday (today_service.proto) as Python's core answers it: typed/today.py over server/v1/today.py
//! `build`. Today's sections in the person's order (app.today.sections): core's as blocks (the rings, what's waiting on
//! them, their todos, what's done today, their pins), an extension's as the pane its node reports. It only reads.
//!
//! The day is the person's, in their `tz`, from jiff's own copy of the tz database (never the machine's files); a zone
//! that copy hasn't got goes to Python's core, which decides it from its own.

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use jiff::civil::{Date, Time};
use jiff::tz::TimeZone;
use regex::Regex;
use serde_json::{json, Value};

use crate::attention::waiting_in;
use crate::error::ApiError;
use crate::extensions::truthy;
use crate::linked::linked;
use crate::workspace::{invalid, pattern, rules, Workspace};
use crate::{now, stamp, Call};

/// Core's sections, and those Today shows when the person chose none (Pinned is theirs to add).
const CORE: [&str; 5] = ["rings", "needs_you", "todos", "done", "pinned"];
const DEFAULT: [&str; 4] = ["rings", "needs_you", "todos", "done"];
const SETTING: &str = "app.today.sections";
const PINS: i64 = 10; // post_pins.TODAY: the newest this many
const EXCERPT: usize = 200; // post_pins.EXCERPT
const ONLINE_SECONDS: f64 = 90.0; // v1/people.py: a node heard from this recently is online
const FRESH: f64 = 120.0; // a node_streams row counts while its node's heartbeat is this fresh (extensions.rs)

/// A section's title (today.py TITLES); the rings have none.
fn title(sid: &str) -> Option<&'static str> {
    match sid {
        "needs_you" => Some("Waiting on you"),
        "todos" => Some("Todos"),
        "done" => Some("Done today"),
        "pinned" => Some("Pinned"),
        _ => None,
    }
}

/// An extension's section, as a node on the stream reports it.
struct Ext {
    extension: String,
    title: Value,
    pane: Value,
    target: Value,
}

/// GetToday: Today for the caller, its version read first, then the sections asked for (all of theirs without
/// `sections`), in their order.
pub async fn get_today(call: Call, given: Value) -> Result<Value, ApiError> {
    static SECTION: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^(rings|needs_you|todos|done|pinned|ext:[a-z0-9][a-z0-9_-]{0,63}/[a-z0-9][a-z0-9_-]{0,63})$")
            .unwrap()
    });
    let req: pointman_types::pb::GetTodayRequest = call.parse(given)?;
    let mut found = vec![];
    rules(&mut found, "workspace", &req.workspace);
    match req.tz.chars().count() {
        0 => found.push(("tz".into(), "must be at least 1 characters".into())),
        65.. => found.push(("tz".into(), "must be at most 64 characters".into())),
        _ => {}
    }
    for s in &req.sections {
        pattern(&mut found, "sections", s, &SECTION); // protovalidate names the list, not the item
    }
    invalid(found)?;
    let w = call.workspace(&req.workspace).await?;
    // a zone jiff's copy hasn't got (or has under another case) is Python's to decide: its own zones, or a 422
    let z = jiff::tz::db()
        .get(&req.tz)
        .ok()
        .filter(|z| z.iana_name() == Some(req.tz.as_str()))
        .ok_or_else(|| ApiError::to_python("a time zone jiff's tz database hasn't got"))?;
    let me = call.p.member_id;
    let version: Option<i64> = call
        .db
        .query_one(
            "SELECT MAX(e.id) FROM events e LEFT JOIN channels ch ON ch.id = e.channel_id \
             WHERE e.workspace_id = $1 AND e.kind = 'today.updated' AND (e.member_id IS NULL OR e.member_id = $2) \
             AND (e.channel_id IS NULL OR ch.kind = 'channel' \
                  OR ch.id IN (SELECT channel_id FROM channel_members WHERE member_id = $2))",
            &[&w.id, &me],
        )
        .await?
        .get(0);
    let exts = extension_sections(&call, w.id).await?;
    let mut order = chosen(&call, &exts).await?;
    if !req.sections.is_empty() {
        let wanted: HashSet<&str> = req.sections.iter().map(|s| s.trim()).filter(|s| !s.is_empty()).collect();
        order.retain(|s| wanted.contains(s.as_str()));
    }
    let today = jiff::Timestamp::now().to_zoned_datetime(z.clone()).date();
    let tomorrow = today.tomorrow().map_err(time_error)?;
    let mut d = Day { start: midnight(today, &z)?, end: midnight(tomorrow, &z)?, w, waiting: None };
    let mut sections = vec![];
    for sid in &order {
        let mut s = json!({"id": sid});
        if let Some(e) = exts.iter().find(|(id, _)| id == sid).map(|(_, e)| e) {
            s["title"] = e.title.clone();
            s["pane"] = json!({"extension": {"id": e.extension}, "pane": e.pane, "target": e.target});
        } else {
            if let Some(t) = title(sid) {
                s["title"] = t.into();
            }
            s["blocks"] = match sid.as_str() {
                "rings" => rings(&call, &mut d).await?,
                "needs_you" => needs_you(&call, &mut d).await?,
                "todos" => todo_list(&call, &d).await?,
                "done" => done_today(&call, &d).await?,
                _ => pinned(&call, &d).await?,
            }
            .into();
        }
        sections.push(s);
    }
    // each card's avatar (a handle) as its member, when there is one (convert.members_by_handle)
    let mut handles = vec![];
    collect_handles(&Value::Array(sections.clone()), &mut handles);
    handles.sort();
    handles.dedup();
    let ids: HashMap<String, i64> = if handles.is_empty() {
        HashMap::new()
    } else {
        let rows = call.db.query("SELECT handle, id FROM members WHERE handle = ANY($1)", &[&handles]).await?;
        rows.iter().map(|r| (r.get(0), r.get(1))).collect()
    };
    sections.iter_mut().for_each(|s| set_who(s, &ids));
    let mut today = json!({"day": day_json(today), "sections": sections});
    if let Some(v) = version.filter(|v| *v != 0) {
        today["version"] = json!({"id": format!("evt_{v}")});
    }
    let mut out = json!({"today": today});
    if req.available {
        let mut avail: Vec<Value> =
            CORE.iter().map(|s| json!({"id": s, "title": title(s).unwrap_or("Rings")})).collect();
        avail.extend(exts.iter().map(|(id, e)| json!({"id": id, "title": e.title, "extension": {"id": e.extension}})));
        out["available"] = avail.into();
    }
    // what Today itself links (typed/today.py `linked(x, today)`): not what `available` names
    out["linked"] = linked(&call, &d.w, &[(&out["today"], "pointman.v1.Today")]).await?;
    call.answer::<pointman_types::pb::GetTodayResponse>(out)
}

fn time_error(e: jiff::Error) -> ApiError {
    eprintln!("today: {e}");
    ApiError::new(500, "internal", "core couldn't work out the day")
}

/// When `day` starts in the zone (todos.midnight): a midnight a clock change skips is the moment after the gap, and one
/// it repeats the first, as Python's fold=0 reads them.
fn midnight(day: Date, z: &TimeZone) -> Result<f64, ApiError> {
    Ok(day.to_datetime(Time::midnight()).to_zoned_datetime(z.clone()).map_err(time_error)?.timestamp().as_second()
        as f64)
}

fn day_json(d: Date) -> Value {
    json!({"year": d.year(), "month": d.month(), "day": d.day()})
}

/// What the sections are built from: the day's bounds, and Needs you and Asked of you, read once whichever ask.
struct Day {
    start: f64,
    end: f64,
    w: Workspace,
    waiting: Option<crate::WaitingLists>,
}

impl Day {
    async fn waiting(&mut self, call: &Call) -> Result<&crate::WaitingLists, ApiError> {
        if self.waiting.is_none() {
            self.waiting = Some(waiting_in(call, &self.w).await?);
        }
        Ok(self.waiting.as_ref().unwrap())
    }
}

/// `ext:<extension>/<id>` → what the workspace's nodes on the stream that take pane.open and run that extension report
/// of it (today.py `extension_sections`), the first machine's by name where two say it.
async fn extension_sections(call: &Call, ws: i64) -> Result<Vec<(String, Ext)>, ApiError> {
    let rows = call
        .db
        .query(
            "SELECT s.extensions, s.kinds FROM node_streams s JOIN agents a ON a.name = s.token_name \
             AND a.last_seen > $2 WHERE s.machine IS NOT NULL AND s.machine <> '' AND s.bound <> 0 \
             AND s.workspace_id = $1 ORDER BY s.machine, s.since",
            &[&ws, &(now() - FRESH)],
        )
        .await?;
    let mut out: Vec<(String, Ext)> = vec![];
    for r in rows {
        let list = |t: String| serde_json::from_str::<Vec<Value>>(&t).unwrap_or_default();
        let (exts, kinds) = (list(r.get(0)), list(r.get(1)));
        if !kinds.iter().any(|k| k == "pane.open") {
            continue;
        }
        for e in &exts {
            let Some(id) = e["id"].as_str() else { continue };
            // panes.runs_extension: running, ready, or said with no state
            let runs = |x: &Value| x["id"] == id && matches!(x["state"].as_str(), Some("" | "running" | "ready"));
            if !exts.iter().any(runs) {
                continue;
            }
            for t in e["today"].as_array().into_iter().flatten() {
                let sid = format!("ext:{id}/{}", t["id"].as_str().unwrap_or_default());
                if !out.iter().any(|(s, _)| *s == sid) {
                    let ext = Ext {
                        extension: id.into(),
                        title: t["title"].clone(),
                        pane: t["pane"].clone(),
                        target: t["target"].clone(),
                    };
                    out.push((sid, ext));
                }
            }
        }
    }
    Ok(out)
}

/// The person's sections in their order (app.today.sections as this device ends up with it; not set: core's first
/// four), each once, those there are now.
async fn chosen(call: &Call, exts: &[(String, Ext)]) -> Result<Vec<String>, ApiError> {
    let ids: Vec<String> = match crate::config::value_of(call, SETTING).await? {
        Some(Value::Array(got)) => got.iter().filter_map(|v| v.as_str().map(String::from)).collect(),
        _ => DEFAULT.iter().map(|s| s.to_string()).collect(),
    };
    let mut out: Vec<String> = vec![];
    for s in ids {
        if !out.contains(&s) && (CORE.contains(&s.as_str()) || exts.iter().any(|(id, _)| *id == s)) {
            out.push(s);
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------- core's sections, as blocks.proto's

/// A stat drawn as a ring (typed/today.py `ring_pb`): its detail beneath, against `of`, or filled by its own fill
/// where it has none.
#[allow(clippy::too_many_arguments)] // a ring's eight words, as today.py writes each ring's dict
fn ring(name: &str, value: i64, fill: f64, tone: &str, title: &str, detail: String, link: &str, of: i64) -> Value {
    let mut options = json!({"ring": true});
    if of != 0 {
        options["max"] = of.into();
    }
    if of == 0 || (fill - value as f64 / of as f64).abs() > 1e-9 {
        options["fill"] = fill.into();
    }
    json!({"name": name, "chart": {
        "type": "TYPE_STAT", "title": title,
        "data": {"columns": ["value", "detail"], "rows": [[value, detail]]},
        "encoding": {"y": {"field": "value", "type": "FIELD_TYPE_QUANTITATIVE"},
                     "label": {"field": "detail", "type": "FIELD_TYPE_NOMINAL"}},
        "options": options, "tone": tone, "link": link}})
}

fn count(n: usize, noun: &str) -> String {
    format!("{n} {noun}{}", if n == 1 { "" } else { "s" })
}

/// A ring's line (today.py `tally`): "nothing", "decision, stuck run" (one of each), or "2 decisions, 1 stuck run".
fn tally(counts: &[(usize, &str)]) -> String {
    let counts: Vec<&(usize, &str)> = counts.iter().filter(|(k, _)| *k > 0).collect();
    if counts.is_empty() {
        return "nothing".into();
    }
    if counts.len() > 1 && counts.iter().all(|(k, _)| *k == 1) {
        return counts.iter().map(|(_, noun)| *noun).collect::<Vec<_>>().join(", ");
    }
    counts.iter().map(|(k, noun)| count(*k, noun)).collect::<Vec<_>>().join(", ")
}

/// Needs you, Asked, agents at work and nodes, as Today's four rings count them.
async fn rings(call: &Call, d: &mut Day) -> Result<Vec<Value>, ApiError> {
    let me = call.p.member_id;
    let waiting = d.waiting(call).await?;
    let (needs, asks) = (&waiting[0], &waiting[1]);
    let n = needs.len();
    let decided = needs.iter().filter(|i| i.2 == "decision").count();
    let a = asks.len();
    let questions = asks.iter().filter(|i| i.2 == "question").count();
    let needs_ring = ring(
        "ring.needs_you",
        n as i64,
        (n as f64 / 3.0).min(1.0),
        "TONE_BAD",
        "Needs you",
        tally(&[(decided, "decision"), (n - decided, "stuck run")]),
        "messageboard://inbox",
        0,
    );
    let asked = ring(
        "ring.asked",
        a as i64,
        (a as f64 / 3.0).min(1.0),
        "TONE_WARN",
        "Asked",
        tally(&[(a - questions, "request"), (questions, "question")]),
        "messageboard://asked",
        0,
    );
    // agents at work now, of those at work today (started since midnight, or still going)
    let (mut busy, mut today) = (HashSet::new(), HashSet::new());
    for r in call
        .db
        .query(
            "SELECT m.handle, r.status IN ('running', 'cancelling') FROM agent_runs r \
             JOIN members m ON m.id = r.member_id JOIN channels c ON c.id = r.channel_id \
             WHERE c.workspace_id = $1 AND c.workspace_id IN \
               (SELECT workspace_id FROM workspace_members WHERE member_id = $2) \
             AND (c.kind = 'channel' OR c.id IN (SELECT channel_id FROM channel_members WHERE member_id = $2)) \
             AND (r.status IN ('running', 'cancelling') OR r.started_at >= $3)",
            &[&d.w.id, &me, &d.start],
        )
        .await?
    {
        let handle: String = r.get(0);
        if r.get::<_, bool>(1) {
            busy.insert(handle.clone());
        }
        today.insert(handle);
    }
    let working = ring(
        "ring.working",
        busy.len() as i64,
        if today.is_empty() { 0.0 } else { busy.len() as f64 / today.len() as f64 },
        "TONE_INFO",
        "Agents",
        if busy.is_empty() { "none right now".into() } else { format!("{} busy", busy.len()) },
        "messageboard://working",
        today.len() as i64,
    );
    // the nodes online, of all the workspace's (v1/people.py `nodes_out`: a row each, on the stream or heard lately)
    let t = now();
    let row = call
        .db
        .query_one(
            "SELECT COUNT(*), COUNT(*) FILTER (WHERE EXISTS (SELECT 1 FROM node_streams s \
                 JOIN agents sa ON sa.name = s.token_name AND sa.last_seen > $2 WHERE s.token_name = t.name) \
               OR (a.last_seen IS NOT NULL AND a.last_seen <> 0 AND $3 - a.last_seen < $4)) \
             FROM tokens t JOIN workspace_members m ON m.member_id = t.member_id AND m.workspace_id = $1 \
             LEFT JOIN agents a ON a.name = t.name \
             LEFT JOIN machine_keys k ON k.token_name = t.name LEFT JOIN machines mc ON mc.id = k.machine_id \
             LEFT JOIN node_machines nm ON nm.token_id = t.id \
             LEFT JOIN machines host ON host.id = COALESCE(nm.machine_id, k.machine_id) \
             LEFT JOIN node_health h ON h.machine_id = host.id AND h.workspace_id = $1 \
             WHERE t.kind = 'node'",
            &[&d.w.id, &(t - FRESH), &t, &ONLINE_SECONDS],
        )
        .await?;
    let (every, online): (i64, i64) = (row.get(0), row.get(1));
    let nodes = ring(
        "ring.nodes",
        online,
        if every == 0 { 0.0 } else { online as f64 / every as f64 },
        "TONE_GOOD",
        "Nodes",
        if every == 0 { "none yet".into() } else { format!("{online} of {every} online") },
        "messageboard://machines",
        every,
    );
    Ok(vec![json!({"name": "rings", "layout": {"stack": {"horizontal": true,
        "children": [needs_ring, asked, working, nodes]}}})])
}

/// board_links.post_link: a post in its channel, or a reply in its thread.
fn post_link(channel: i64, post: i64, in_thread: Option<i64>) -> String {
    match in_thread.filter(|t| *t != post) {
        Some(t) => format!("pointman://channel/{channel}?thread={t}&post={post}"),
        None => format!("pointman://channel/{channel}?post={post}"),
    }
}

/// Each channel's words (refs.channel_label): its bare name, a DM's people besides the reader (only them when it's
/// theirs alone), by handle.
async fn labels(call: &Call, chans: &[(i64, String, Option<String>)]) -> Result<HashMap<i64, String>, ApiError> {
    let dms: Vec<i64> = chans.iter().filter(|(_, kind, _)| kind == "dm").map(|(id, _, _)| *id).collect();
    let mut people: HashMap<i64, Vec<(i64, String)>> = HashMap::new();
    if !dms.is_empty() {
        for r in call
            .db
            .query(
                "SELECT cm.channel_id, m.id, m.name FROM channel_members cm JOIN members m ON m.id = cm.member_id \
                 WHERE cm.channel_id = ANY($1) AND cm.left_at IS NULL ORDER BY m.handle",
                &[&dms],
            )
            .await?
        {
            people.entry(r.get(0)).or_default().push((r.get(1), r.get(2)));
        }
    }
    Ok(chans
        .iter()
        .map(|(id, kind, name)| {
            let label = if kind == "dm" {
                let them = people.get(id).cloned().unwrap_or_default();
                let others: Vec<String> =
                    them.iter().filter(|(m, _)| *m != call.p.member_id).map(|(_, n)| n.clone()).collect();
                let names = if others.is_empty() { them.into_iter().map(|(_, n)| n).collect() } else { others };
                if names.is_empty() {
                    "a DM".into()
                } else {
                    names.join(", ")
                }
            } else {
                name.clone().filter(|n| !n.is_empty()).unwrap_or_else(|| format!("channel {id}"))
            };
            (*id, label)
        })
        .collect())
}

/// The first three things waiting on the person, as Waiting on you's cards, each swiped to Done.
async fn needs_you(call: &Call, d: &mut Day) -> Result<Vec<Value>, ApiError> {
    let shown: Vec<(i64, &'static str)> = d.waiting(call).await?[0].iter().take(3).map(|i| (i.0, i.2)).collect();
    if shown.is_empty() {
        return Ok(vec![json!({"name": "needs_you", "empty": {"title": "Nothing's waiting on you."}})]);
    }
    let ids: Vec<i64> = shown.iter().map(|s| s.0).collect();
    let rows = call
        .db
        .query(
            "SELECT m.id, m.channel_id, m.in_thread, m.body, m.created_at, a.handle, m.meta, c.kind, c.name \
             FROM messages m JOIN members a ON a.id = m.author_id JOIN channels c ON c.id = m.channel_id \
             WHERE m.id = ANY($1)",
            &[&ids],
        )
        .await?;
    let chans: Vec<(i64, String, Option<String>)> = rows.iter().map(|r| (r.get(1), r.get(7), r.get(8))).collect();
    let names = labels(call, &chans).await?;
    let mut items = vec![];
    for (id, kind) in shown {
        let Some(r) = rows.iter().find(|r| r.get::<_, i64>(0) == id) else { continue };
        let (icon, badge) = match kind {
            "decision" => ("hand.point.up.left.fill", "Decision"),
            "stuck" => ("hourglass", "Stuck"),
            "offline" => ("wifi.slash", "Offline"),
            _ => ("questionmark.bubble.fill", "Question"),
        };
        let (channel, in_thread): (i64, Option<i64>) = (r.get(1), r.get(2));
        let mut item = json!({
            "id": format!("post_{id}"), "title": names[&channel], "subtitle": r.get::<_, String>(3),
            "avatar": r.get::<_, String>(5), "at": stamp(r.get(4)), "icon": icon, "tone": "TONE_BAD", "badge": badge,
            "link": post_link(channel, id, in_thread),
            "swipe": [{"id": "done", "title": "Done", "tone": "TONE_GOOD"}]});
        let meta: Value =
            r.get::<_, Option<String>>(6).and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null);
        let decision = &meta["decision"];
        if truthy(decision) {
            let mut note = vec![];
            for (k, o) in decision["options"].as_array().into_iter().flatten().enumerate() {
                let Some(o) = o.as_str() else { return Err(ApiError::to_python("a decision option that isn't text")) };
                note.push(format!("{}. {o}", k + 1));
            }
            item["note"] = note.join("   ").into();
        }
        items.push(item);
    }
    Ok(vec![json!({"name": "needs_you", "list": {"style": "STYLE_CARDS", "items": items}})])
}

/// The person's todos today: every open one, whenever it was made, then those done today, each in their order.
async fn todo_list(call: &Call, d: &Day) -> Result<Vec<Value>, ApiError> {
    let rows = call
        .db
        .query(
            "SELECT id, text, link, done_at FROM todos WHERE member_id = $1 AND created_at < $2 \
             AND (done_at IS NULL OR done_at >= $3) ORDER BY position, id",
            &[&call.p.member_id, &d.end, &d.start],
        )
        .await?;
    let done = |r: &tokio_postgres::Row| r.get::<_, Option<f64>>(3).is_some_and(|at| at < d.end);
    let mut items = vec![];
    for r in rows.iter().filter(|r| !done(r)).chain(rows.iter().filter(|r| done(r))) {
        let mut item = json!({"id": format!("todo_{}", r.get::<_, i64>(0)), "text": r.get::<_, String>(1),
                              "done": r.get::<_, Option<f64>>(3).is_some()});
        if let Some(link) = r.get::<_, Option<String>>(2).filter(|l| !l.is_empty()) {
            item["link"] = link.into();
        }
        items.push(item);
    }
    Ok(vec![json!({"name": "todos", "input": {"checklist": {
        "items": items, "add": true, "placeholder": "Add a todo", "reorder": true}}})])
}

/// The first line of a post that has text (today.py `first_line`).
fn first_line(body: &str) -> &str {
    body.split('\n').find(|l| !l.is_empty()).unwrap_or("")
}

/// A result leads its first line with ✅, after any @mentions or bold (today.py `is_result`).
fn is_result(body: &str) -> bool {
    static LEAD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(\s|\*|_|@[A-Za-z0-9_-]+[,:]?)*").unwrap());
    let line = first_line(body);
    LEAD.replace(line, "").starts_with('✅')
}

/// Today's ✅ results to the person and the tasks closed today, newest first.
async fn done_today(call: &Call, d: &Day) -> Result<Vec<Value>, ApiError> {
    let sql = crate::attention::inbox_sql(
        "m.id, m.body, m.created_at, m.channel_id, m.in_thread, (SELECT handle FROM members WHERE id = m.author_id)",
        "0",
        " AND c.workspace_id = $2 AND m.created_at >= $3 ORDER BY m.id DESC LIMIT 500",
    );
    let mut found: Vec<(f64, Value)> = vec![];
    let mut seen = HashSet::new();
    for r in call.db.query(&sql, &[&call.p.member_id, &d.w.id, &d.start]).await? {
        let (id, body, at): (i64, String, f64) = (r.get(0), r.get(1), r.get(2));
        if !is_result(&body) || !seen.insert(id) {
            continue;
        }
        let mut item = json!({"id": format!("post_{id}"), "title": first_line(&body).chars().take(500).collect::<String>(),
                              "at": stamp(at), "link": post_link(r.get(3), id, r.get(4))});
        if let Some(h) = r.get::<_, Option<String>>(5) {
            item["avatar"] = h.into();
        }
        found.push((at, item));
    }
    for r in call
        .db
        .query(
            "SELECT i.id, i.ref, i.title, i.closed_at, m.handle FROM items i LEFT JOIN members m ON m.id = i.owner_id \
             WHERE i.workspace_id = $1 AND i.level = 'task' AND i.category = 'done' AND i.closed_at >= $2 \
             ORDER BY i.closed_at DESC LIMIT 500",
            &[&d.w.id, &d.start],
        )
        .await?
    {
        let (id, key, name, at): (i64, Option<String>, String, f64) = (r.get(0), r.get(1), r.get(2), r.get(3));
        let key = key.filter(|k| !k.is_empty());
        let mut item = json!({
            "id": format!("item_{id}"),
            "title": key.as_ref().map_or(name.clone(), |k| format!("{k} · {name}")),
            "icon": "checkmark.circle.fill", "tone": "TONE_GOOD", "at": stamp(at),
            "link": format!("messageboard://item/{}", key.clone().unwrap_or(format!("item_{id}")))});
        if let Some(h) = r.get::<_, Option<String>>(4).filter(|h| !h.is_empty()) {
            item["avatar"] = h.into();
        }
        found.push((at, item));
    }
    found.sort_by(|a, b| b.0.total_cmp(&a.0));
    let items: Vec<Value> = found.into_iter().map(|(_, i)| i).collect();
    Ok(vec![json!({"name": "done", "list": {"style": "STYLE_LINES", "limit": 5, "items": items}})])
}

/// Python's str.split()'s whitespace: Unicode's, and the four separators \x1c to \x1f.
pub(crate) fn py_space(c: char) -> bool {
    c.is_whitespace() || ('\x1c'..='\x1f').contains(&c)
}

/// The post's text on one line, at most EXCERPT characters (post_pins.excerpt).
pub(crate) fn excerpt(body: &str) -> String {
    let line = body.split(py_space).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ");
    if line.chars().count() <= EXCERPT {
        return line;
    }
    let cut: String = line.chars().take(EXCERPT - 1).collect();
    format!("{}…", cut.trim_end_matches(py_space))
}

/// The person's newest pins, each opening its post (or its thread, for a pin with it), swiped to unpin; then All
/// pinned.
async fn pinned(call: &Call, d: &Day) -> Result<Vec<Value>, ApiError> {
    let rows = call
        .db
        .query(
            "SELECT p.post_id, p.with_thread, p.pinned_at, m.body, m.deleted, m.channel_id, m.in_thread, a.handle, \
                    ch.kind, ch.name \
             FROM post_pins p JOIN messages m ON m.id = p.post_id JOIN channels ch ON ch.id = m.channel_id \
             LEFT JOIN members a ON a.id = m.author_id \
             WHERE p.member_id = $1 AND p.workspace_id = $2 AND ch.workspace_id = p.workspace_id \
               AND (ch.kind = 'channel' OR ch.id IN (SELECT channel_id FROM channel_members WHERE member_id = p.member_id)) \
             ORDER BY p.id DESC LIMIT $3",
            &[&call.p.member_id, &d.w.id, &PINS],
        )
        .await?;
    if rows.is_empty() {
        return Ok(vec![json!({"name": "pinned", "empty": {
            "title": "Nothing pinned yet.", "note": "Pin a post from its menu to keep it here."}})]);
    }
    let chans: Vec<(i64, String, Option<String>)> = rows.iter().map(|r| (r.get(5), r.get(8), r.get(9))).collect();
    let names = labels(call, &chans).await?;
    let mut items = vec![];
    for r in &rows {
        let (post, with_thread, at, body, deleted): (i64, bool, f64, Option<String>, i32) =
            (r.get(0), r.get(1), r.get(2), r.get(3), r.get(4));
        let (channel, in_thread): (i64, Option<i64>) = (r.get(5), r.get(6));
        let text = if deleted != 0 { String::new() } else { excerpt(body.as_deref().unwrap_or("")) };
        let title = if !text.is_empty() {
            text
        } else if deleted != 0 {
            "Deleted post".into()
        } else {
            "A post with no text".into()
        };
        // post_pins.link: a reply in its thread, and a pin with its thread with that thread open
        let thread = in_thread.filter(|t| *t != 0).or(with_thread.then_some(post));
        let link = match thread {
            Some(t) => format!("pointman://channel/{channel}?thread={t}&post={post}"),
            None => format!("pointman://channel/{channel}?post={post}"),
        };
        let mut item = json!({"id": format!("post_{post}"), "title": title, "subtitle": names[&channel],
                              "icon": "pin.fill", "at": stamp(at), "link": link,
                              "swipe": [{"id": "unpin", "title": "Unpin", "tone": "TONE_BAD"}]});
        if let Some(h) = r.get::<_, Option<String>>(7) {
            item["avatar"] = h.into();
        }
        items.push(item);
    }
    Ok(vec![
        json!({"name": "pinned", "list": {"style": "STYLE_ROWS", "items": items}}),
        json!({"name": "pinned.all", "text": {"markdown": "[All pinned](pointman://pinned)"}}),
    ])
}

// ---------------------------------------------------------------- cards' avatars as members

/// Every avatar the blocks show, in stacks too, lowercased without its @.
fn collect_handles(v: &Value, out: &mut Vec<String>) {
    match v {
        Value::Object(o) => {
            if let Some(h) = o.get("avatar").and_then(Value::as_str).filter(|h| !h.is_empty()) {
                out.push(h.trim_start_matches('@').to_lowercase());
            }
            o.values().for_each(|v| collect_handles(v, out));
        }
        Value::Array(a) => a.iter().for_each(|v| collect_handles(v, out)),
        _ => {}
    }
}

/// Each card's `avatar` made its `who`: the member of that handle, when there is one.
fn set_who(v: &mut Value, ids: &HashMap<String, i64>) {
    match v {
        Value::Object(o) => {
            if let Some(Value::String(h)) = o.remove("avatar") {
                if let Some(id) = ids.get(&h) {
                    o.insert("who".into(), json!({"id": format!("mem_{id}")}));
                }
            }
            o.values_mut().for_each(|v| set_who(v, ids));
        }
        Value::Array(a) => a.iter_mut().for_each(|v| set_who(v, ids)),
        _ => {}
    }
}
