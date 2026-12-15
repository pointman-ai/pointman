//! EventService.ListEvents (events_service.proto) as Python's core answers it: typed/events.py over v1/events.py
//! `list_events` and `read`. What happened in a workspace since a cursor, oldest first, as the caller may see it; with
//! `wait`, a long poll. Python wakes its polls from its own change feed (app.py `Changes`); here the core's `Feed`
//! (feed.rs) does, from the same `mb_events` notifications, so a waiting poll holds no connection of the pool. A page holding a kind this core doesn't draw yet goes to Python whole,
//! from the request's own `after`: nothing was written, so Python reads the same events again.

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;
use std::time::Duration;

use regex::Regex;
use serde_json::{json, Value};
use tokio::time::Instant;

use crate::error::ApiError;
use crate::feed::Channel;
use crate::linked::{enum_word, linked};
use crate::workspace::{invalid, pattern, rules, Workspace};
use crate::{stamp, Call};

/// Every kind events.proto has a payload for (typed/events.py KINDS); a row of any other kind is passed over.
#[rustfmt::skip]
const KINDS: [&str; 47] = [
    "channel.created", "channel.updated", "channel.archived", "channel.restored", "channel.members", "channel.read",
    "channel.present", "channel.status", "post.created", "post.edited", "post.deleted", "reaction.changed",
    "thread.read", "thread.updated", "follow.updated", "group.updated", "question.updated", "permission.updated",
    "pin.added", "pin.removed", "member.created", "member.updated", "run.updated", "agent.updated", "job.updated",
    "work.updated", "node.updated", "extension.updated", "item.created", "item.updated", "item.moved",
    "project.updated", "project.archived", "project.restored", "needs_you.changed", "today.updated",
    "approval.created", "approval.updated", "layout.updated", "pane.controlled", "config.updated", "themes.updated",
    "device.updated", "call.started", "call.updated", "call.ended", "run.events",
];
/// The kinds drawn here; a visible event of any other goes to Python with its whole request.
#[rustfmt::skip]
const DRAWN: [&str; 15] = [
    "post.created", "post.edited", "post.deleted", "reaction.changed", "channel.read", "channel.status",
    "channel.present", "thread.read", "thread.updated", "follow.updated", "today.updated", "run.updated",
    "job.updated", "work.updated", "node.updated",
];
const POSTS: [&str; 3] = ["post.created", "post.edited", "reaction.changed"]; // (of v1's POSTS, the drawn ones)
const COUNTED: [&str; 3] = ["post.created", "post.deleted", "channel.read"]; // they change the reader's badges
const BY_THREAD: [&str; 3] = ["thread.read", "thread.updated", "follow.updated"]; // their subject: the thread's post
const TODAY: [(&str, i64); 5] = [("rings", 1), ("needs_you", 2), ("todos", 4), ("done", 8), ("pinned", 16)];
const GAP_AFTER: i64 = 20000; // further behind than this (run.events aside): reload (a day away doesn't)
const RUN_EVENTS: &str = "run.events";

// ---------------------------------------------------------------- the call

/// ListEvents: without `after`, no events and the cursor to follow from; with `wait`, it answers as soon as there's
/// something, or, when all there is are `batch` kinds, once they've gathered for `batch_wait` (v1 `list_events`).
pub async fn list_events(call: Call, given: Value) -> Result<Value, ApiError> {
    static EVENT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^evt_[1-9][0-9]*$").unwrap());
    let req: pointman_types::pb::ListEventsRequest = call.parse(given)?;
    let secs =
        |d: Option<&buffa_types::google::protobuf::Duration>| d.map(|d| d.seconds as f64 + f64::from(d.nanos) / 1e9);
    let (wait, batch_wait) = (secs(req.wait.as_option()), secs(req.batch_wait.as_option()));
    let mut found = vec![];
    rules(&mut found, "workspace", &req.workspace);
    if let Some(a) = req.after.as_option() {
        pattern(&mut found, "after.id", &a.id, &EVENT);
    }
    let between = |found: &mut Vec<(String, String)>, at: &str, v: Option<f64>, most: f64| {
        if v.is_some_and(|v| !(0.0..=most).contains(&v)) {
            found.push((at.into(), format!("must be greater than or equal to 0s and less than or equal to {most}s")));
        }
    };
    between(&mut found, "wait", wait, 55.0);
    if req.limit.is_some_and(|n| !(1..=500).contains(&n)) {
        found.push(("limit".into(), "must be greater than or equal to 1 and less than or equal to 500".into()));
    }
    for (at, names) in [("skip", &req.skip), ("batch", &req.batch)] {
        if names.len() > 32 {
            found.push((at.into(), "must contain no more than 32 item(s)".into()));
        }
        for (i, _) in names.iter().enumerate().filter(|(_, n)| n.chars().count() > 64) {
            found.push((format!("{at}[{i}]"), "must be at most 64 characters".into()));
        }
    }
    between(&mut found, "batch_wait", batch_wait, 30.0);
    invalid(found)?;
    let w = call.workspace(&req.workspace).await?;
    // payload names as v1's kinds; one core doesn't know is passed over (typed/events.py `kinds_of`)
    let kinds = |names: &[String]| -> Vec<String> {
        KINDS.iter().filter(|k| names.iter().any(|n| *n == k.replace('.', "_"))).map(|k| k.to_string()).collect()
    };
    let (skip, batch) = (kinds(&req.skip), kinds(&req.batch));
    let mut start = match req.after.as_option() {
        Some(a) => Some(a.id[4..].parse::<i64>().map_err(|_| ApiError::to_python("events: an after past 64 bits"))?),
        None => None,
    };
    let limit = i64::from(req.limit.unwrap_or(100));
    let deadline = Instant::now() + Duration::from_secs_f64(wait.unwrap_or(0.0));
    let feed = call.core.feed.clone();
    let (mut call, mut got, mut due) = (call, vec![], None::<Instant>);
    loop {
        // watched before the read: an event committed while it reads ends the wait at once
        let mut moved = feed.watch_in(Channel::Events, w.id);
        // its own task: a poll its client leaves mid-read still ends its snapshot before the connection goes back
        let (w2, skip2, left) = (w.clone(), skip.clone(), limit - got.len() as i64);
        let (back, page) = tokio::spawn(async move {
            let page = snapshot(&call, &w2, start, left, &skip2).await;
            (call, page)
        })
        .await
        .map_err(|e| ApiError::new(500, "internal", format!("events: {e}")))?;
        call = back;
        let page = page?;
        if page.gap {
            return answer(&call, &w, vec![], page.next, true).await;
        }
        let fresh = page.events.iter().any(|(kind, _)| !batch.contains(kind));
        got.extend(page.events.into_iter().map(|(_, e)| e));
        let now = Instant::now();
        if !got.is_empty() && due.is_none() {
            due = Some(now + Duration::from_secs_f64(batch_wait.unwrap_or(5.0)));
        }
        let ready = !got.is_empty() && (fresh || got.len() as i64 >= limit || due.is_some_and(|d| now >= d));
        if ready || start.is_none() || now >= deadline || feed.closing() {
            return answer(&call, &w, got, page.next, false).await;
        }
        start = Some(page.next); // invisible and skipped events move the cursor on too
                                 // the connection goes back to the pool while it waits, and another is taken after
        let Call { db, p, core, w: checked, waiting, themes, wrote, headers, address } = call;
        let spent = db.spent.clone();
        drop(db);
        let until = due.map_or(deadline, |d| d.min(deadline));
        if !feed.closing() {
            // while the feed reconnects, a second at most: it may miss what's committed meanwhile
            let until = if feed.up() { until } else { until.min(Instant::now() + Duration::from_secs(1)) };
            let _ = tokio::time::timeout_at(until, moved.changed()).await;
        }
        let db = crate::timing::Timed { c: core.pool.get().await?, spent };
        call = Call { db, p, core, w: checked, waiting, themes, wrote, headers, address };
    }
}

async fn answer(call: &Call, w: &Workspace, events: Vec<Value>, next: i64, gap: bool) -> Result<Value, ApiError> {
    let mut out = json!({"events": events, "next": {"id": format!("evt_{next}")}, "gap": gap});
    out["linked"] = linked(call, w, &[(&out, "pointman.v1.ListEventsResponse")]).await?;
    call.answer::<pointman_types::pb::ListEventsResponse>(out)
}

struct Page {
    events: Vec<(String, Value)>, // each kind, and its Event
    next: i64,
    gap: bool,
}

/// v1 `read` in one snapshot, as Python reads it (db.snapshot): a repeatable-read, read-only transaction.
async fn snapshot(
    call: &Call,
    w: &Workspace,
    after: Option<i64>,
    limit: i64,
    skip: &[String],
) -> Result<Page, ApiError> {
    let spent = call.db.spent.clone();
    spent.time(call.db.c.batch_execute("BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY")).await?;
    let page = read(call, w, after, limit, skip).await;
    spent.time(call.db.c.batch_execute(if page.is_ok() { "COMMIT" } else { "ROLLBACK" })).await?;
    page
}

/// (events, next cursor, gap) after `after`, as the caller may see them through their token (v1 `read`).
async fn read(call: &Call, w: &Workspace, after: Option<i64>, limit: i64, skip: &[String]) -> Result<Page, ApiError> {
    let last: i64 = call.db.query_one("SELECT last FROM events_head", &[]).await?.get(0);
    let Some(after) = after else { return Ok(Page { events: vec![], next: last, gap: false }) };
    let oldest: Option<i64> = call.db.query_one("SELECT MIN(id) FROM events", &[]).await?.get(0);
    let pruned = after < last && oldest.is_none_or(|o| after < o - 1);
    let sql = "SELECT COUNT(*) FROM (SELECT 1 FROM events WHERE id > $1 AND kind <> $2 LIMIT $3) AS e";
    let behind: i64 = call.db.query_one(sql, &[&after, &RUN_EVENTS, &(GAP_AFTER + 1)]).await?.get(0);
    if after > last || pruned || behind > GAP_AFTER {
        return Ok(Page { events: vec![], next: last, gap: true });
    }
    // an event in a channel is its viewers' (a DM's members'); a layout.updated only its device's; a run.events never
    // a long poll's (it's for a stream holding its trace)
    let me = call.p.member_id;
    let rows = call
        .db
        .query(
            "SELECT e.id, e.at, e.channel_id, e.kind, e.subject FROM events e LEFT JOIN channels ch ON ch.id = e.channel_id \
             WHERE e.id > $1 AND e.workspace_id = $2 AND (e.member_id IS NULL OR e.member_id = $3) \
               AND (e.channel_id IS NULL OR ch.kind = 'channel' \
                    OR ch.id IN (SELECT channel_id FROM channel_members WHERE member_id = $3)) \
               AND (e.kind <> 'layout.updated' OR e.subject = COALESCE( \
                    (SELECT CASE WHEN d.share_panes THEN 0 ELSE d.id END FROM devices d \
                     WHERE d.member_id = $3 AND d.token_id = $4 ORDER BY d.id DESC LIMIT 1), 0)) \
               AND e.kind <> $5 AND NOT e.kind = ANY($6) ORDER BY e.id LIMIT $7",
            &[&after, &w.id, &me, &call.p.token_id, &RUN_EVENTS, &skip, &limit],
        )
        .await?;
    let next = if rows.len() as i64 == limit { rows.last().map_or(last, |r| r.get(0)) } else { last };
    let rows: Vec<Row> = rows
        .iter()
        .map(|r| Row { id: r.get(0), at: r.get(1), channel: r.get(2), kind: r.get(3), subject: r.get(4) })
        .filter(|r| KINDS.contains(&r.kind.as_str()))
        .collect();
    // decided on what the caller sees, before anything is drawn
    if let Some(r) = rows.iter().find(|r| !DRAWN.contains(&r.kind.as_str())) {
        return Err(ApiError::to_python(&format!("events: a {} isn't drawn here", r.kind)));
    }
    let events = draw(call, w, &rows).await?;
    Ok(Page { events: rows.into_iter().map(|r| r.kind).zip(events).collect(), next, gap: false })
}

struct Row {
    id: i64,
    at: f64,
    channel: Option<i64>,
    kind: String,
    subject: i64,
}

/// Each row as an Event, its kind's payload holding what changed as it is now (v1 `render`, typed/events.py
/// `Events`): a fixed number of reads, however many events.
async fn draw(call: &Call, w: &Workspace, rows: &[Row]) -> Result<Vec<Value>, ApiError> {
    let (db, me) = (&call.db, call.p.member_id);
    let of = |kinds: &[&str]| -> Vec<i64> {
        let found: HashSet<i64> = rows.iter().filter(|r| kinds.contains(&r.kind.as_str())).map(|r| r.subject).collect();
        found.into_iter().collect()
    };
    // the posts events are about: each one's thread and channel, and those still there drawn
    let mut wanted = of(&[&POSTS[..], &["post.deleted"]].concat());
    wanted.extend(rows.iter().filter(|r| COUNTED.contains(&r.kind.as_str()) && r.channel.is_none()).map(|r| r.subject));
    let mut msgs: HashMap<i64, (Option<i64>, i64, bool)> = HashMap::new(); // in_thread, channel, deleted
    for r in db.query("SELECT id, in_thread, channel_id, deleted FROM messages WHERE id = ANY($1)", &[&wanted]).await? {
        msgs.insert(r.get(0), (r.get(1), r.get(2), r.get::<_, i32>(3) != 0));
    }
    let live: Vec<i64> = of(&POSTS).into_iter().filter(|i| msgs.get(i).is_some_and(|m| !m.2)).collect();
    let (posts, activity) = crate::posts::render(call, w, &live).await?;
    let posts: HashMap<i64, (Value, Value)> = live.into_iter().zip(posts.into_iter().zip(activity)).collect();
    // the reader's badges after anything that changes them: each channel's, the inbox's, and Needs you's count
    let counted: HashMap<i64, i64> = rows
        .iter()
        .filter(|r| COUNTED.contains(&r.kind.as_str()))
        .filter_map(|r| r.channel.or_else(|| msgs.get(&r.subject).map(|m| m.1)).map(|ch| (r.id, ch)))
        .collect();
    let (mut badges, mut inbox, mut needs) = (HashMap::new(), 0i64, 0usize);
    if rows.iter().any(|r| COUNTED.contains(&r.kind.as_str())) {
        let chans: Vec<i64> = counted.values().copied().collect::<HashSet<_>>().into_iter().collect();
        for r in db.query(COUNTS, &[&me, &chans]).await? {
            badges.insert(r.get::<_, i64>(0), (r.get::<_, i64>(1), r.get::<_, i64>(2)));
        }
        let seen = "(SELECT inbox_cursor FROM members WHERE id = $1)";
        inbox = db.query_one(&crate::attention::inbox_sql("COUNT(*)", seen, ""), &[&me]).await?.get(0);
        let [asked, _] = crate::attention::waiting(call, me).await?;
        let chans: Vec<i64> = asked.iter().map(|(_, ch, _)| *ch).collect();
        let sql = "SELECT id FROM channels WHERE id = ANY($1) AND workspace_id = $2";
        let here: HashSet<i64> = db.query(sql, &[&chans, &w.id]).await?.iter().map(|r| r.get(0)).collect();
        needs = asked.iter().filter(|(_, ch, _)| here.contains(ch)).count();
    }
    // where the reader has read each channel, and each thread, to
    let sql = "SELECT channel_id, last_read FROM channel_members WHERE member_id = $1 AND channel_id = ANY($2)";
    let read_chans: HashMap<i64, Option<i64>> =
        db.query(sql, &[&me, &of(&["channel.read"])]).await?.iter().map(|r| (r.get(0), r.get(1))).collect();
    let sql = "SELECT post_id, last_read_id FROM thread_follows WHERE member_id = $1 AND post_id = ANY($2)";
    let read_threads: HashMap<i64, Option<i64>> =
        db.query(sql, &[&me, &of(&["thread.read"])]).await?.iter().map(|r| (r.get(0), r.get(1))).collect();
    let threads = crate::posts::threads_of(call, &of(&["thread.updated"])).await?;
    let follows = follows(call, &of(&["follow.updated"])).await?;
    let runs = {
        let found =
            db.query(&format!("{} WHERE r.id = ANY($1)", crate::runs::SELECT), &[&of(&["run.updated"])]).await?;
        let shown: HashSet<i64> = found.iter().map(|r| r.get(2)).collect();
        let ids = found.iter().map(|r| r.get::<_, i64>(0));
        ids.zip(crate::runs::drawn(call, &found, &shown).await?).collect::<HashMap<_, _>>()
    };
    let jobs = crate::jobs::by_id(call, &of(&["job.updated"])).await?;
    let work = crate::at_work::of_agents(call, w.id, &of(&["work.updated"])).await?;
    let nodes = crate::event_nodes::nodes(call, w, &of(&["node.updated"])).await?;
    let (mut status, mut present) = (HashMap::new(), HashMap::new());
    for ch in of(&["channel.status"]) {
        status.insert(ch, json!({"status": crate::status::status(call, ch).await?}));
    }
    for ch in of(&["channel.present"]) {
        present.insert(ch, json!({"present": crate::status::present(call, ch).await?}));
    }
    let mut out = vec![];
    for r in rows {
        let kind = r.kind.as_str();
        let post = |n: i64| format!("post_{n}");
        let in_thread = match kind {
            k if POSTS.contains(&k) => posts.get(&r.subject).and_then(|_| msgs.get(&r.subject)?.0),
            "post.deleted" => msgs.get(&r.subject).and_then(|m| m.0),
            k if BY_THREAD.contains(&k) => Some(r.subject),
            _ => None,
        };
        let mut body = json!({});
        match kind {
            k if POSTS.contains(&k) => match posts.get(&r.subject) {
                Some((p, a)) => body = json!({"post": p, "activity": a}),
                None => {
                    // gone since: which post it was, and nothing of it
                    body["post"] = json!({"id": post(r.subject)});
                    if let Some(ch) = r.channel {
                        body["post"]["channel"] = json!({"id": format!("ch_{ch}")});
                    }
                }
            },
            "post.deleted" => body["post"] = json!({"id": post(r.subject)}),
            "channel.read" | "thread.read" => {
                let through = if kind == "channel.read" { &read_chans } else { &read_threads };
                if let Some(n) = through.get(&r.subject).copied().flatten().filter(|n| *n != 0) {
                    body["readThrough"] = json!({"id": post(n)});
                }
            }
            "thread.updated" => {
                if let Some(t) = threads.get(&r.subject) {
                    body["thread"] = t.clone();
                }
            }
            "follow.updated" => {
                body["root"] = json!({"id": post(r.subject)});
                if let Some(f) = follows.get(&r.subject) {
                    body["follow"] = f.clone();
                }
            }
            "today.updated" => {
                let sections: Vec<&str> =
                    TODAY.iter().filter(|(_, bit)| r.subject & bit != 0).map(|(s, _)| *s).collect();
                if !sections.is_empty() {
                    body["sections"] = json!(sections);
                }
            }
            "run.updated" => {
                if let Some(run) = runs.get(&r.subject) {
                    body["run"] = run.clone();
                }
            }
            "job.updated" => {
                if let Some(job) = jobs.get(&r.subject) {
                    body["job"] = job.clone();
                }
            }
            "work.updated" => {
                body["agent"] = json!({"id": format!("mem_{}", r.subject)});
                body["work"] = json!(work.get(&r.subject).cloned().unwrap_or_default());
            }
            "channel.status" | "channel.present" => {
                let drawn = if kind == "channel.status" { &status } else { &present };
                if let Some(b) = drawn.get(&r.subject) {
                    body = b.clone();
                }
            }
            "node.updated" => {
                body = nodes
                    .get(&r.subject)
                    .cloned()
                    .unwrap_or_else(|| json!({"node": {"id": format!("node_{}", r.subject)}}))
            }
            _ => {}
        }
        if let Some((unread, mentions)) = counted.get(&r.id).and_then(|ch| badges.get(ch)) {
            body["counts"] = json!({"unread": unread, "mentions": mentions, "inbox": inbox, "needsYou": needs});
        }
        let mut e =
            json!({"id": format!("evt_{}", r.id), "time": stamp(r.at), "workspace": {"id": format!("ws_{}", w.id)}});
        if let Some(ch) = r.channel {
            e["channel"] = json!({"id": format!("ch_{ch}")});
        }
        if let Some(t) = in_thread {
            e["inThread"] = json!({"id": post(t)});
        }
        e[camel(kind)] = body;
        out.push(e);
    }
    Ok(out)
}

/// A kind's payload by its JSON name: post.created is postCreated, needs_you.changed needsYouChanged.
fn camel(kind: &str) -> String {
    let mut out = String::new();
    for (i, part) in kind.split(['.', '_']).enumerate() {
        let mut chars = part.chars();
        match (i, chars.next()) {
            (0, Some(c)) => out.extend(std::iter::once(c).chain(chars)),
            (_, Some(c)) => out.extend(c.to_uppercase().chain(chars)),
            _ => {}
        }
    }
    out
}

/// Each channel's (unread, mentioned) for the reader, as their channel list counts them (board.py `channel_counts`).
const COUNTS: &str = "WITH mentioned_in AS MATERIALIZED (
    SELECT r.channel_id, COUNT(*) AS n FROM mentions x JOIN messages r ON r.id = x.message_id
    LEFT JOIN channel_members rm ON rm.member_id = $1 AND rm.channel_id = r.channel_id
    LEFT JOIN thread_follows rf ON rf.member_id = $1 AND rf.post_id = r.in_thread
    WHERE x.member_id = $1 AND r.deleted = 0
      AND r.id > CASE WHEN r.in_thread IS NULL OR r.also_in_channel THEN COALESCE(rm.last_read, 0)
                      ELSE COALESCE(rf.last_read_id, 0) END
    GROUP BY r.channel_id)
  SELECT c.id, (SELECT COUNT(*) FROM messages p WHERE p.channel_id = c.id AND p.deleted = 0
      AND (p.in_thread IS NULL OR p.also_in_channel) AND p.author_id != $1 AND p.id > COALESCE(cm.last_read, 0)),
    COALESCE(mi.n, 0)
  FROM channels c LEFT JOIN channel_members cm ON cm.channel_id = c.id AND cm.member_id = $1
  LEFT JOIN mentioned_in mi ON mi.channel_id = c.id WHERE c.id = ANY($2)";

/// The reader's follow of each thread, by its first post (replies.py `follows`, typed/attention.py `follow_pb`).
async fn follows(call: &Call, posts: &[i64]) -> Result<HashMap<i64, Value>, ApiError> {
    let rows = call
        .db
        .query(
            "SELECT f.post_id, c.id, (SELECT COUNT(*) FROM messages s WHERE s.in_thread = f.post_id AND s.deleted = 0 \
               AND s.author_id != f.member_id AND s.id > COALESCE(f.last_read_id, 0)), f.done_at, f.reason, \
               f.followed_at, r.last_reply_id \
             FROM thread_follows f JOIN messages r ON r.id = f.post_id JOIN channels c ON c.id = r.channel_id \
             WHERE f.member_id = $1 AND r.deleted = 0 AND f.post_id = ANY($2) \
               AND (c.kind = 'channel' OR c.id IN (SELECT channel_id FROM channel_members WHERE member_id = $1))",
            &[&call.p.member_id, &posts],
        )
        .await?;
    let mut out = HashMap::new();
    for r in rows {
        let (id, reason): (i64, Option<String>) = (r.get(0), r.get(4));
        let mut f = json!({"post": {"id": format!("post_{id}")}, "channel": {"id": format!("ch_{}", r.get::<_, i64>(1))},
                           "unread": r.get::<_, i64>(2), "done": r.get::<_, Option<f64>>(3).is_some(),
                           "reason": enum_word("pointman.v1.Follow.Reason", "REASON_", reason.as_deref())
                               .unwrap_or_else(|| "REASON_UNSPECIFIED".into()),
                           "followedAt": stamp(r.get(5))});
        if let Some(n) = r.get::<_, Option<i64>>(6) {
            f["latest"] = json!({"id": format!("post_{n}")});
        }
        out.insert(id, f);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    #[test]
    fn names_each_payload_as_its_json_field() {
        assert_eq!(super::camel("post.created"), "postCreated");
        assert_eq!(super::camel("needs_you.changed"), "needsYouChanged");
        assert_eq!(super::camel("run.events"), "runEvents");
    }
}
