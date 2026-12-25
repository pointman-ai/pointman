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

/// board.py `channels_for`'s rows, with what channels_out adds that a Channel shows: newest post first. `$10`: the
/// channels in `$5` whatever they are (GetChannel's one), archived or a DM with no posts too.
pub(crate) const CHANNELS: &str = "WITH mentioned_in AS MATERIALIZED (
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
    AND ($10 OR ((c.archived_at IS NOT NULL) = $7 AND (c.kind <> 'dm' OR c.last_post_id IS NOT NULL)))
    AND ($8::bigint IS NULL OR COALESCE(c.last_post_id, c.id) < $8)
  ORDER BY COALESCE(c.last_post_id, c.id) DESC LIMIT $9";

/// A channels row as typed/convert.py `channel_pb` writes it.
pub(crate) fn channel(w: &Workspace, r: &tokio_postgres::Row) -> Value {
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
    // (a node's own member posts without joining: it lists those it may see)
    let joined = item.is_none() && !archived && !call.p.is_node();
    let rows = call
        .db
        .query(
            CHANNELS,
            &[
                &call.p.member_id,
                &w.id,
                &kind,
                &group,
                &within,
                &joined,
                &archived,
                &before,
                &i64::from(limit + 1),
                &false,
            ],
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

// ---------------------------------------------------------------- one channel's reads, and a thread's (MB-1079)

/// refs.proto's ChannelRef rule at `at`: its id's shape.
pub(crate) fn channel_rules(found: &mut Vec<(String, String)>, at: &str, r: &pointman_types::pb::ChannelRef) {
    static ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^ch_[1-9][0-9]*$").unwrap());
    pattern(found, &format!("{at}.id"), &r.id, &ID);
}

/// refs.proto's PostRef rule at `at`: its id's shape.
pub(crate) fn post_rules(found: &mut Vec<(String, String)>, at: &str, r: &pointman_types::pb::PostRef) {
    static ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^post_[1-9][0-9]*$").unwrap());
    pattern(found, &format!("{at}.id"), &r.id, &ID);
}

/// conversations.py `visible`: a channel in the workspace the caller may read (a channel, or a DM they're in,
/// archived ones too), by its number; 404 otherwise.
pub(crate) async fn visible(call: &Call, w: &Workspace, id: i64) -> Result<i64, ApiError> {
    let sql = "SELECT id FROM channels WHERE id = $1 AND workspace_id = $2 \
               AND (kind = 'channel' OR id IN (SELECT channel_id FROM channel_members WHERE member_id = $3))";
    let row = call.db.query_opt(sql, &[&id, &w.id, &call.p.member_id]).await?;
    row.map(|r| r.get(0)).ok_or_else(|| crate::workspace::not_found("channel"))
}

/// conversations.py `channel_row`: `visible` for a channel by its id (ch_N).
pub(crate) async fn channel_row(call: &Call, w: &Workspace, id: &str) -> Result<i64, ApiError> {
    visible(call, w, decode("ch", "channel", id)?).await
}

/// conversations.py `post_row`: a post that isn't deleted, in a channel the caller may read: (its number, its
/// channel's, its thread's first post: `row["in_thread"] or row["id"]`), else 404.
pub(crate) async fn post_row(call: &Call, w: &Workspace, id: &str) -> Result<(i64, i64, i64), ApiError> {
    let n = decode("post", "post", id)?;
    let sql = "SELECT channel_id, in_thread FROM messages WHERE id = $1 AND deleted = 0";
    let row = call.db.query_opt(sql, &[&n]).await?.ok_or_else(|| crate::workspace::not_found("post"))?;
    visible(call, w, row.get(0)).await?;
    Ok((n, row.get(0), row.get::<_, Option<i64>>(1).filter(|t| *t != 0).unwrap_or(n)))
}

/// CHANNELS' row for one channel the member may see, whatever it is (archived, or a DM with no posts), read on `db`
/// (a write's own transaction, for what it's just made).
pub(crate) async fn one(
    db: &crate::Timed<impl deadpool_postgres::GenericClient>,
    me: i64,
    w: &Workspace,
    id: i64,
) -> Result<Option<tokio_postgres::Row>, ApiError> {
    let within = Some(vec![id]);
    let none: (Option<&str>, Option<i64>, Option<i64>) = (None, None, None);
    let rows =
        db.query(CHANNELS, &[&me, &w.id, &none.0, &none.1, &within, &false, &false, &none.2, &1i64, &true]).await?;
    Ok(rows.into_iter().next())
}

/// GetThread: a post's thread (a reply's id means the thread it's in), replies or not: how many, who replied, what's
/// unread for you and whether you follow it (conversations.py `thread_out`).
pub async fn get_thread(call: Call, given: Value) -> Result<Value, ApiError> {
    let req: pointman_types::pb::GetThreadRequest = call.parse(given)?;
    let mut found = vec![];
    rules(&mut found, "workspace", &req.workspace);
    post_rules(&mut found, "post", &req.post);
    invalid(found)?;
    let w = call.workspace(&req.workspace).await?;
    let (_, _, first) = post_row(&call, &w, &req.post.id).await?;
    let sql = "SELECT id, channel_id, reply_count, last_reply_id, last_reply_at FROM messages WHERE id = $1";
    let r = call.db.query_one(sql, &[&first]).await?;
    let head = crate::posts::Head {
        id: r.get(0),
        channel: r.get(1),
        replies: r.get(2),
        last_reply: r.get(3),
        last_reply_at: r.get(4),
    };
    let thread = match crate::posts::threads(&call, std::slice::from_ref(&head)).await?.remove(&first) {
        Some(t) => t,
        None => {
            let sql = "SELECT 1 FROM thread_follows WHERE member_id = $1 AND post_id = $2";
            let following = call.db.query_opt(sql, &[&call.p.member_id, &first]).await?.is_some();
            json!({"post": {"id": format!("post_{first}")}, "channel": {"id": format!("ch_{}", head.channel)},
                   "replies": 0, "people": [], "unread": 0, "following": following})
        }
    };
    let mut out = json!({"thread": thread});
    out["linked"] = linked(&call, &w, &[(&out, "pointman.v1.GetThreadResponse")]).await?;
    call.answer::<pointman_types::pb::GetThreadResponse>(out)
}

/// ListChannelMembers: who's in a channel now (a DM: its members), by handle, each with when they joined; 200 a page
/// unless given (1 to 500), the next after `cur_<handle>`.
pub async fn list_channel_members(call: Call, given: Value) -> Result<Value, ApiError> {
    let req: pointman_types::pb::ListChannelMembersRequest = call.parse(given)?;
    let mut found = vec![];
    rules(&mut found, "workspace", &req.workspace);
    channel_rules(&mut found, "channel", &req.channel);
    invalid(found)?;
    let w = call.workspace(&req.workspace).await?;
    let limit = req.page.limit.unwrap_or(200);
    if !(1..=500).contains(&limit) {
        return Err(ApiError::new(422, "invalid_request", "page.limit: 1 to 500"));
    }
    let ch = channel_row(&call, &w, &req.channel.id).await?;
    // any other cursor starts from the first, as Python's does; handles compared as Python compares them
    let since = req.page.after.as_deref().and_then(|a| a.strip_prefix("cur_")).unwrap_or("");
    let sql = "SELECT m.id, m.handle, cm.joined_at FROM channel_members cm JOIN members m ON m.id = cm.member_id \
               WHERE cm.channel_id = $1 AND cm.left_at IS NULL ORDER BY m.handle";
    let rows = call.db.query(sql, &[&ch]).await?;
    let people: Vec<_> = rows.iter().filter(|r| r.get::<_, &str>(1) > since).collect();
    let more = people.len() > limit as usize;
    let people = &people[..people.len().min(limit as usize)];
    let members: Vec<Value> = people
        .iter()
        .map(|r| json!({"member": {"id": format!("mem_{}", r.get::<_, i64>(0))}, "joinedAt": stamp(r.get(2))}))
        .collect();
    let mut out = json!({"members": members});
    out["linked"] = linked(&call, &w, &[(&out, "pointman.v1.ListChannelMembersResponse")]).await?;
    if let (true, Some(last)) = (more, people.last()) {
        out["page"] = json!({"next": format!("cur_{}", last.get::<_, &str>(1))});
    }
    call.answer::<pointman_types::pb::ListChannelMembersResponse>(out)
}

/// A channel's pinned links, first first (pins.py `listing`, typed/conversations.py `pins_pb`).
pub(crate) async fn pins(call: &Call, ch: i64) -> Result<Vec<Value>, ApiError> {
    let sql = "SELECT p.url, p.title, p.created_at, (SELECT id FROM members WHERE handle = lower(m.handle)) \
               FROM channel_pins p JOIN members m ON m.id = p.pinned_by WHERE p.channel_id = $1 \
               ORDER BY p.created_at, p.id";
    Ok(call
        .db
        .query(sql, &[&ch])
        .await?
        .iter()
        .map(|r| {
            let mut pin = json!({"url": r.get::<_, String>(0), "pinnedAt": stamp(r.get(2))});
            if let Some(t) = r.get::<_, Option<String>>(1).filter(|t| !t.is_empty()) {
                pin["title"] = t.into();
            }
            if let Some(m) = r.get::<_, Option<i64>>(3) {
                pin["pinnedBy"] = json!({"id": format!("mem_{m}")});
            }
            pin
        })
        .collect())
}

/// ListChannelPins: links pinned to a channel, first first.
pub async fn list_channel_pins(call: Call, given: Value) -> Result<Value, ApiError> {
    let req: pointman_types::pb::ListChannelPinsRequest = call.parse(given)?;
    let mut found = vec![];
    rules(&mut found, "workspace", &req.workspace);
    channel_rules(&mut found, "channel", &req.channel);
    invalid(found)?;
    let w = call.workspace(&req.workspace).await?;
    let ch = channel_row(&call, &w, &req.channel.id).await?;
    let mut out = json!({"channelPins": pins(&call, ch).await?});
    out["linked"] = linked(&call, &w, &[(&out, "pointman.v1.ListChannelPinsResponse")]).await?;
    call.answer::<pointman_types::pb::ListChannelPinsResponse>(out)
}

/// ListChannelFiles: every file posted in a channel and its threads, first to last, each version once
/// (conversations.py `list_channel_files` over `attached`): a note's timecode with it.
pub async fn list_channel_files(call: Call, given: Value) -> Result<Value, ApiError> {
    let req: pointman_types::pb::ListChannelFilesRequest = call.parse(given)?;
    let mut found = vec![];
    rules(&mut found, "workspace", &req.workspace);
    channel_rules(&mut found, "channel", &req.channel);
    invalid(found)?;
    let w = call.workspace(&req.workspace).await?;
    let ch = channel_row(&call, &w, &req.channel.id).await?;
    // each post's files in their order, the version it gives or the file's latest, with its number when there's one
    let sql = "SELECT m.id, m.kind, m.meta, x.asset_id, v.id, v.number FROM messages m \
               JOIN message_attachments x ON x.message_id = m.id JOIN assets a ON a.id = x.asset_id \
               LEFT JOIN versions v ON v.id = COALESCE(x.version_id, a.latest_version_id) \
               WHERE m.channel_id = $1 AND m.deleted = 0 ORDER BY m.id, x.position";
    let mut seen = std::collections::HashSet::new();
    let mut files = vec![];
    for r in call.db.query(sql, &[&ch]).await? {
        let (post, asset, version): (i64, i64, Option<i64>) = (r.get(0), r.get(3), r.get(4));
        if !seen.insert((asset, version)) {
            continue;
        }
        let mut f = json!({"post": {"id": format!("post_{post}")}, "file": {"id": format!("file_{asset}")}});
        if let Some(v) = version {
            f["version"] = json!({"id": format!("ver_{v}")});
        }
        if let Some(n) = r.get::<_, Option<i64>>(5) {
            f["number"] = n.into();
        }
        if r.get::<_, String>(1) == "note" {
            let meta: Option<String> = r.get(2);
            let meta: Value = meta.and_then(|m| serde_json::from_str(&m).ok()).unwrap_or(Value::Null);
            match meta.get("timecode") {
                None | Some(Value::Null) => {}
                Some(Value::Number(t)) if t.as_f64().is_some_and(f64::is_finite) => {
                    f["timecode"] = crate::linked::duration(t.as_f64().unwrap_or_default()).into();
                }
                Some(_) => return Err(ApiError::to_python("channel files: a note's timecode that isn't a number")),
            }
        }
        files.push(f);
    }
    let mut out = json!({"channelFiles": files});
    out["linked"] = linked(&call, &w, &[(&out, "pointman.v1.ListChannelFilesResponse")]).await?;
    call.answer::<pointman_types::pb::ListChannelFilesResponse>(out)
}

/// GetChannel: a channel with what's unread for you and how far you've read, who's in it now and what's going on in
/// it; its newest posts (oldest first), its pins and the runs going on in it when asked (conversations.py
/// `get_channel`). Whom the reply box suggests (`include_available`) is Python's.
pub async fn get_channel(call: Call, given: Value) -> Result<Value, ApiError> {
    let req: pointman_types::pb::GetChannelRequest = call.parse(given)?;
    let mut found = vec![];
    rules(&mut found, "workspace", &req.workspace);
    channel_rules(&mut found, "channel", &req.channel);
    if req.limit.is_some_and(|l| !(1..=200).contains(&l)) {
        found.push(("limit".into(), "must be greater than or equal to 1 and less than or equal to 200".into()));
    }
    invalid(found)?;
    if req.include_available {
        return Err(ApiError::to_python("channel: whom the reply box suggests (include_available)"));
    }
    let w = call.workspace(&req.workspace).await?;
    let id = decode("ch", "channel", &req.channel.id)?;
    let row = one(&call.db, call.p.member_id, &w, id).await?.ok_or_else(|| crate::workspace::not_found("channel"))?;
    let mut out = json!({"channel": channel(&w, &row), "present": crate::status::present(&call, id).await?,
                         "status": crate::status::status(&call, id).await?});
    if req.include_posts {
        let limit = i64::from(req.limit.unwrap_or(50));
        let sql = "SELECT id FROM messages WHERE channel_id = $1 AND (in_thread IS NULL OR also_in_channel) \
                   AND deleted = 0 ORDER BY id DESC LIMIT $2";
        let mut ids: Vec<i64> = call.db.query(sql, &[&id, &(limit + 1)]).await?.iter().map(|r| r.get(0)).collect();
        let more = ids.len() as i64 > limit;
        ids.truncate(limit as usize);
        if let (true, Some(n)) = (more, ids.last()) {
            out["earlier"] = format!("post_{n}").into();
        }
        ids.reverse();
        let (posts, activity) = crate::posts::render(&call, &w, &ids).await?;
        out["posts"] = posts.into();
        out["activity"] = activity.into();
    }
    if req.include_pins {
        out["pins"] = pins(&call, id).await?.into();
    }
    if req.include_runs {
        let sql = format!(
            "{} WHERE r.channel_id = $1 AND r.status IN ('running', 'cancelling') ORDER BY r.id DESC LIMIT 20",
            crate::runs::SELECT
        );
        let rows = call.db.query(&sql, &[&id]).await?;
        out["runs"] = crate::runs::drawn(&call, &rows, &std::collections::HashSet::from([id])).await?.into();
    }
    out["linked"] = linked(&call, &w, &[(&out, "pointman.v1.GetChannelResponse")]).await?;
    call.answer::<pointman_types::pb::GetChannelResponse>(out)
}
