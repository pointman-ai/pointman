//! ChannelService.ListChannels (conversations_service.proto) as Python's core answers it: typed/conversations.py over
//! server/v1/conversations.py `list_channels`, board.py `channels_for` and `channels_out`. The channels a member is in
//! (or a group's of theirs, or an item's whole set), newest post first, each with what's unread for them.

use std::sync::LazyLock;

use regex::Regex;
use serde_json::{json, Value};

use crate::error::ApiError;
use crate::linked::linked;
use crate::workspace::{decode, invalid, pattern, rules, Workspace};
use crate::{stamp, Call};

/// refs.proto's ItemRef rules at `at`: an id or a name, each of its shape, a name never shaped like an id.
pub(crate) fn item_rules(found: &mut Vec<(String, String)>, at: &str, r: &pointman_types::pb::ItemRef) {
    static ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(init|project|epic|task)_[1-9][0-9]*$").unwrap());
    static NAME: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^([A-Z][A-Z0-9]{1,9}|[A-Z][A-Z0-9]{0,9}-[1-9][0-9]{0,8}|[a-z0-9][a-z0-9_-]{0,63})$").unwrap()
    });
    static ID_SHAPED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[a-z]+_[0-9]+$").unwrap());
    if !r.id.is_empty() {
        pattern(found, &format!("{at}.id"), &r.id, &ID);
    }
    if !r.name.is_empty() {
        pattern(found, &format!("{at}.name"), &r.name, &NAME);
        if ID_SHAPED.is_match(&r.name) {
            found.push((format!("{at}.name"), "a name is never shaped like an id".into()));
        }
    }
    if r.id.is_empty() && r.name.is_empty() {
        found.push((at.into(), "give its id or its name".into()));
    }
}

/// An item's typed id prefix by its level (refs.py LEVEL_PREFIX; any other is a task's).
pub(crate) fn prefix(level: &str) -> &'static str {
    match level {
        "initiative" => "init",
        "project" => "project",
        "epic" => "epic",
        _ => "task",
    }
}

/// A request's ItemRef as core's item number (refs.py `resolve`, then typed/posts.py `item_key` and projects.py
/// `task_id`): a name looked up in the workspace (a ref, a past ref, an initiative's slug; 404 when nothing has it), a
/// pair checked (422), then the item by its id in the workspace (400 when it's another's).
pub(crate) async fn item_of(
    call: &Call,
    w: &Workspace,
    at: &str,
    r: &pointman_types::pb::ItemRef,
) -> Result<i64, ApiError> {
    let mut id = r.id.clone();
    if !r.name.is_empty() {
        let upper = r.name.to_uppercase();
        let sql = "SELECT id, level FROM items WHERE ref = $1 AND workspace_id = $2 \
                   UNION ALL (SELECT i.id, i.level FROM item_refs r JOIN items i ON i.id = r.item_id \
                              WHERE r.workspace_id = $2 AND r.ref = $1 LIMIT 1) \
                   UNION ALL (SELECT id, 'initiative' FROM items WHERE level = 'initiative' AND workspace_id = $2 \
                              AND slug = $3 LIMIT 1) LIMIT 1";
        let row = call.db.query_opt(sql, &[&upper, &w.id, &r.name]).await?;
        let Some(row) = row else {
            return Err(ApiError::new(404, "not_found", format!("{at}: no item {}", r.name)));
        };
        let want = format!("{}_{}", prefix(row.get(1)), row.get::<_, i64>(0));
        if !id.is_empty() && id != want {
            let said = format!("{} is {want}, not {id}", r.name);
            let mut e = ApiError::new(422, "invalid_request", format!("{at}: {said}"));
            e.more.insert("violations".into(), json!([{"field": at, "message": said}]));
            return Err(e);
        }
        id = want;
    }
    let raw = format!("item_{}", id.split_once('_').map_or("", |(_, n)| n));
    let n: i64 = raw[5..].parse().unwrap_or(0);
    let row = call.db.query_opt("SELECT id FROM items WHERE id = $1 AND workspace_id = $2", &[&n, &w.id]).await?;
    row.map(|r| r.get(0)).ok_or_else(|| {
        ApiError::bad(format!(
            "no task {raw} in this workspace: give a ref like MB-12 (list_tasks(query=…) finds one by its words or number)"
        ))
    })
}

/// board.py `item_channels`: an item's whole set, those linked to it or any item under it, and every channel with a
/// post about one of them (projects.py `about`).
async fn item_channels(call: &Call, item: i64) -> Result<Vec<i64>, ApiError> {
    let sql = "WITH RECURSIVE under(id) AS (SELECT $1::bigint \
                 UNION SELECT i.id FROM items i JOIN under u ON i.parent_id = u.id OR i.project_id = u.id), \
               about(post_id) AS (SELECT id FROM messages WHERE item_id IN (SELECT id FROM under) \
                 UNION SELECT post_id FROM post_tasks WHERE item_id IN (SELECT id FROM under) \
                 UNION SELECT owner_id FROM text_refs WHERE owner = 'post' AND field = 'body' AND kind = 'item' \
                   AND target IN (SELECT id::text FROM under)) \
               SELECT id FROM channels WHERE item_id IN (SELECT id FROM under) \
               UNION SELECT m.channel_id FROM about a JOIN messages m ON m.id = a.post_id WHERE m.deleted = 0";
    Ok(call.db.query(sql, &[&item]).await?.iter().map(|r| r.get(0)).collect())
}

/// board.py `channels_for`'s rows, with what channels_out adds that a Channel shows: newest post first.
const CHANNELS: &str = "WITH mentioned_in AS MATERIALIZED (
    SELECT r.channel_id, COUNT(*) AS n FROM mentions x JOIN messages r ON r.id = x.message_id
    LEFT JOIN channel_members rm ON rm.member_id = $1 AND rm.channel_id = r.channel_id
    LEFT JOIN thread_follows rf ON rf.member_id = $1 AND rf.post_id = r.in_thread
    WHERE x.member_id = $1 AND r.deleted = 0
      AND r.id > CASE WHEN r.in_thread IS NULL OR r.also_in_channel THEN COALESCE(rm.last_read, 0)
                      ELSE COALESCE(rf.last_read_id, 0) END
    GROUP BY r.channel_id)
  SELECT c.id, c.kind, c.name, c.topic, c.created_by, c.created_at, c.last_post_at, c.last_post_id, c.post_count,
    c.archived_at, c.archived_by, cm.member_id IS NOT NULL AS member_row, cm.left_at IS NULL AS stayed, cm.last_read,
    (SELECT COUNT(*) FROM messages p WHERE p.channel_id = c.id AND p.deleted = 0
      AND (p.in_thread IS NULL OR p.also_in_channel) AND p.author_id != $1 AND p.id > COALESCE(cm.last_read, 0)),
    COALESCE(mi.n, 0), gc.group_id,
    (SELECT i.id FROM items i WHERE i.id = c.item_id), (SELECT i.level FROM items i WHERE i.id = c.item_id),
    EXISTS (SELECT 1 FROM messages lm JOIN members a ON a.id = lm.author_id WHERE lm.id = c.last_post_id),
    s.id,
    ARRAY(SELECT m.id FROM channel_members o JOIN members m ON m.id = o.member_id
          WHERE c.kind = 'dm' AND o.channel_id = c.id AND o.member_id != $1 ORDER BY m.handle), s.path, s.paused
  FROM channels c LEFT JOIN channel_members cm ON cm.channel_id = c.id AND cm.member_id = $1
  LEFT JOIN mentioned_in mi ON mi.channel_id = c.id
  LEFT JOIN group_channels gc ON gc.member_id = $1 AND gc.channel_id = c.id
  LEFT JOIN LATERAL (SELECT id, path, paused FROM syncs WHERE channel_id = c.id AND in_thread IS NULL
                     ORDER BY id DESC LIMIT 1) s ON TRUE
  WHERE (c.workspace_id IN (SELECT workspace_id FROM workspace_members WHERE member_id = $1) AND
         (c.kind = 'channel' OR c.id IN (SELECT channel_id FROM channel_members WHERE member_id = $1)))
    AND c.workspace_id = $2
    AND ($3::text IS NULL OR c.kind = $3)
    AND ($4::bigint IS NULL OR gc.group_id = $4)
    AND ($5::bigint[] IS NULL OR c.id = ANY($5))
    AND (NOT $6 OR (cm.member_id IS NOT NULL AND cm.left_at IS NULL))
    AND ((c.archived_at IS NOT NULL) = $7)
    AND (c.kind <> 'dm' OR c.last_post_id IS NOT NULL)
    AND ($8::bigint IS NULL OR COALESCE(c.last_post_id, c.id) < $8)
  ORDER BY COALESCE(c.last_post_id, c.id) DESC LIMIT $9";

/// A channels row as typed/convert.py `channel_pb` writes it.
fn channel(w: &Workspace, r: &tokio_postgres::Row) -> Value {
    let (id, kind): (i64, String) = (r.get(0), r.get(1));
    let others: Vec<i64> = r.get(21);
    let mut o = json!({"id": format!("ch_{id}"), "workspace": {"id": format!("ws_{}", w.id)},
                       "kind": if kind == "dm" { "KIND_DM" } else { "KIND_CHANNEL" },
                       "members": others.iter().map(|m| json!({"id": format!("mem_{m}")})).collect::<Vec<_>>(),
                       "postCount": r.get::<_, i64>(8), "mentions": r.get::<_, i64>(15)});
    if let Some(name) = r.get::<_, Option<String>>(2) {
        o["name"] = name.into();
    }
    if let Some(topic) = r.get::<_, Option<String>>(3).filter(|t| !t.is_empty()) {
        o["topic"] = topic.into();
    }
    if let (Some(item), Some(level)) = (r.get::<_, Option<i64>>(17), r.get::<_, Option<String>>(18)) {
        let field = match level.as_str() {
            "epic" | "project" | "initiative" => level.as_str(),
            _ => "task",
        };
        o["item"] = json!({field: {"id": format!("{}_{item}", prefix(&level))}});
    }
    if let Some(m) = r.get::<_, Option<i64>>(4) {
        o["createdBy"] = json!({"id": format!("mem_{m}")});
    }
    for (i, f) in [(5, "createdAt"), (6, "lastPostAt"), (9, "archivedAt")] {
        if let Some(t) = r.get::<_, Option<f64>>(i).filter(|t| *t != 0.0) {
            o[f] = stamp(t).into();
        }
    }
    if let (Some(p), true) = (r.get::<_, Option<i64>>(7), r.get::<_, bool>(19)) {
        o["lastPost"] = json!({"id": format!("post_{p}")});
    }
    if r.get::<_, bool>(11) {
        o["unread"] = r.get::<_, i64>(14).into();
        if let Some(n) = r.get::<_, Option<i64>>(13).filter(|n| *n != 0) {
            o["readThrough"] = json!({"id": format!("post_{n}")});
        }
        o["joined"] = r.get::<_, Option<bool>>(12).unwrap_or(false).into();
    }
    if let Some(g) = r.get::<_, Option<i64>>(16) {
        o["group"] = json!({"id": format!("grp_{g}")});
    }
    if let Some(s) = r.get::<_, Option<i64>>(20) {
        o["sync"] =
            json!({"id": format!("sync_{s}"), "path": r.get::<_, String>(22), "paused": r.get::<_, i32>(23) != 0});
    }
    if let Some(m) = r.get::<_, Option<i64>>(10) {
        o["archivedBy"] = json!({"id": format!("mem_{m}")});
    }
    o
}

/// ListChannels: yours, a group's of yours or an item's whole set, newest post first (200 a page unless given, 1 to
/// 500); archived ones only with `archived`.
pub async fn list_channels(call: Call, given: Value) -> Result<Value, ApiError> {
    static GROUP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^grp_[1-9][0-9]*$").unwrap());
    let req: pointman_types::pb::ListChannelsRequest = call.parse(given)?;
    use pointman_types::pb::list_channels_request::Where;
    let mut found = vec![];
    rules(&mut found, "workspace", &req.workspace);
    match &req.r#where {
        Some(Where::Group(g)) => pattern(&mut found, "group.id", &g.id, &GROUP),
        Some(Where::Item(i)) => item_rules(&mut found, "item", i),
        None => {}
    }
    let kind = req.kind.as_ref().map(|k| k.to_i32());
    if kind.is_some_and(|k| !(0..=2).contains(&k)) {
        found.push(("kind".into(), "value must be one of the defined enum values".into()));
    }
    invalid(found)?;
    let w = call.workspace(&req.workspace).await?;
    let item = match &req.r#where {
        Some(Where::Item(i)) if !i.name.is_empty() => Some(item_of(&call, &w, "item", i).await),
        _ => None,
    };
    let item = item.transpose()?;
    let limit = req.page.limit.unwrap_or(200);
    if !(1..=500).contains(&limit) {
        return Err(ApiError::new(422, "invalid_request", "page.limit: 1 to 500"));
    }
    let group = match &req.r#where {
        Some(Where::Group(g)) => Some(decode("grp", "group", &g.id)?),
        _ => None,
    };
    let item = match (&req.r#where, item) {
        (_, Some(n)) => Some(n),
        (Some(Where::Item(i)), None) => Some(item_of(&call, &w, "item", i).await?),
        _ => None,
    };
    let before = match req.page.after.as_deref() {
        None => None,
        Some(a) => {
            let n = a.strip_prefix("cur_").filter(|n| !n.is_empty() && n.chars().all(char::is_numeric));
            let Some(n) = n else { return Err(ApiError::bad("after: pass the `next` of the page before")) };
            Some(n.parse::<i64>().map_err(|_| ApiError::to_python("channels: a cursor past ASCII digits or 64 bits"))?)
        }
    };
    let kind = match kind {
        Some(1) => Some("channel"),
        Some(2) => Some("dm"),
        _ => None,
    };
    let within = match item {
        Some(n) => Some(item_channels(&call, n).await?),
        None => None,
    };
    let archived = req.archived.unwrap_or(false);
    let joined = item.is_none() && !archived;
    let rows = call
        .db
        .query(
            CHANNELS,
            &[&call.p.member_id, &w.id, &kind, &group, &within, &joined, &archived, &before, &i64::from(limit + 1)],
        )
        .await?;
    let more = rows.len() > limit as usize;
    let rows = &rows[..rows.len().min(limit as usize)];
    let channels: Vec<Value> = rows.iter().map(|r| channel(&w, r)).collect();
    let held: Vec<(&Value, &str)> = channels.iter().map(|c| (c, "pointman.v1.Channel")).collect();
    let cards = linked(&call, &w, &held).await?;
    let mut out = json!({"channels": channels, "linked": cards});
    if let (true, Some(last)) = (more, rows.last()) {
        out["page"] = json!({"next": format!("cur_{}", last.get::<_, Option<i64>>(7).unwrap_or(last.get(0)))});
    }
    call.answer::<pointman_types::pb::ListChannelsResponse>(out)
}
