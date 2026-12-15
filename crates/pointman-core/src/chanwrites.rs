//! ChannelService's writes and BrowseChannels, and DmService.OpenDm (conversations_service.proto), as Python's core
//! answers them: typed/conversations.py over server/v1/conversations.py (`browse_channels`, `make_channel`,
//! `edit_channel`, `archive_channel`, `join_channel`, `leave_channel`, `move_channel`, `open_dm`) and board.py's
//! channel functions. Each write holds Python's writer lock (`Call::write`); its events are the tables' triggers',
//! the same for either core, and its audit rows are written here as Python writes them.

use std::sync::LazyLock;

use regex::Regex;
use serde_json::{json, Value};

use crate::at_work::member_rules;
use crate::channels::{channel, channel_row, channel_rules, item_of, item_rules, one, prefix, CHANNELS};
use crate::error::ApiError;
use crate::groups::{between, group_rules, groups_out, name_rules, out_of_order, person, squeeze};
use crate::linked::linked;
use crate::workspace::{decode, invalid, not_found, rules, Workspace};
use crate::{now, Call};

/// conversations.py IDEMPOTENT_SECONDS: how long a request_id's first answer is kept.
const IDEMPOTENT_SECONDS: f64 = 86400.0;

/// Python's str.strip(): whitespace off both ends, \x1c-\x1f counted as Python counts them.
fn strip(s: &str) -> &str {
    s.trim_matches(|c: char| c.is_whitespace() || ('\x1c'..='\x1f').contains(&c))
}

/// A string field's max_len rule, as protovalidate words it.
fn at_most(found: &mut Vec<(String, String)>, at: &str, s: Option<&str>, most: usize) {
    if s.is_some_and(|s| s.chars().count() > most) {
        found.push((at.into(), format!("must be at most {most} characters")));
    }
}

/// An ItemRef given by name, looked up before the call runs as refs.py `resolve` does (404 when nothing has it, 422
/// for an id beside it that isn't its own): its item. One by id alone waits for the call (conversations.py `task`).
async fn named_item(
    call: &Call,
    w: &Workspace,
    r: Option<&pointman_types::pb::ItemRef>,
) -> Result<Option<i64>, ApiError> {
    match r {
        Some(i) if !i.name.is_empty() => Ok(Some(item_of(call, w, "item", i).await?)),
        _ => Ok(None),
    }
}

/// A required ChannelRef's rules at `at`: given, its id of its shape.
fn required(found: &mut Vec<(String, String)>, given: &Value, at: &str, r: &pointman_types::pb::ChannelRef) {
    if given.get(at).is_none() {
        found.push((at.into(), "value is required".into()));
    } else {
        channel_rules(found, at, r);
    }
}

/// board.py `channel_name`: one line of at most 200 characters, never shaped like an id (names.py `shaped`).
fn channel_name(name: &str) -> Result<String, ApiError> {
    static ID_SHAPED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[a-z]+_[0-9]+$").unwrap());
    let name = squeeze(name);
    if name.is_empty() {
        return Err(ApiError::bad("a channel needs a name"));
    }
    if name.chars().count() > 200 {
        return Err(ApiError::bad("a channel's name is at most 200 characters"));
    }
    if ID_SHAPED.is_match(&name) {
        return Err(ApiError::bad(format!(
            "{name} looks like an id (letters, _ and digits, like mem_5): a name never does, so the two can't mix"
        )));
    }
    Ok(name)
}

/// The channel as its answer has it, with the cards it links: `{"channel", "linked"}`.
async fn answered(call: &Call, w: &Workspace, id: i64) -> Result<Value, ApiError> {
    let row = one(&call.db, call.p.member_id, w, id).await?.ok_or_else(|| not_found("channel"))?;
    let mut out = json!({"channel": channel(w, &row)});
    out["linked"] = linked(call, w, &[(&out["channel"], "pointman.v1.Channel")]).await?;
    Ok(out)
}

/// An audit row as audit.py writes it: `by` (a request's token with it) or `record` (the member alone).
pub(crate) async fn audit(
    tx: &crate::Tx<'_>,
    call_p: &crate::auth::Principal,
    token: bool,
    ws: i64,
    action: &str,
    target: &str,
    detail: Option<Value>,
) -> Result<(), ApiError> {
    let (token_id, token_kind) = if token { (Some(call_p.token_id), call_p.token_kind.clone()) } else { (None, None) };
    let detail = detail.map(|d| crate::py::dumps(&d, true));
    tx.execute(
        "INSERT INTO audit (at, workspace_id, member_id, token_id, token_kind, action, target, detail) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
        &[&now(), &ws, &call_p.member_id, &token_id, &token_kind, &action, &target, &detail],
    )
    .await?;
    Ok(())
}

/// board.py `join`: in the channel from now (again, if they'd left), what's there already read.
const JOIN: &str = "INSERT INTO channel_members (channel_id, member_id, joined_at, last_read)
    VALUES ($1, $2, $3, COALESCE((SELECT last_post_id FROM channels WHERE id = $1), 0))
    ON CONFLICT (channel_id, member_id) DO UPDATE SET left_at = NULL,
        joined_at = CASE WHEN channel_members.left_at IS NULL THEN channel_members.joined_at
                         ELSE excluded.joined_at END,
        last_read = GREATEST(channel_members.last_read, excluded.last_read)
    WHERE channel_members.left_at IS NOT NULL";

// ---------------------------------------------------------------- BrowseChannels

/// BrowseChannels: the workspace's open channels you're not in, by words in their name or topic, newest post first
/// (50 a page unless given, 1 to 200).
pub async fn browse_channels(call: Call, given: Value) -> Result<Value, ApiError> {
    let req: pointman_types::pb::BrowseChannelsRequest = call.parse(given)?;
    let mut found = vec![];
    rules(&mut found, "workspace", &req.workspace);
    at_most(&mut found, "query", req.query.as_deref(), 500);
    invalid(found)?;
    let w = call.workspace(&req.workspace).await?;
    let limit = req.page.limit.unwrap_or(50);
    if !(1..=200).contains(&limit) {
        return Err(ApiError::new(422, "invalid_request", "page.limit: 1 to 200"));
    }
    let before = match req.page.after.as_deref() {
        None => None,
        Some(a) => {
            let n = a.strip_prefix("cur_").filter(|n| !n.is_empty() && n.chars().all(char::is_numeric));
            let Some(n) = n else { return Err(ApiError::bad("after: pass the `next` of the page before")) };
            Some(n.parse::<i64>().map_err(|_| ApiError::to_python("browse: a cursor past ASCII digits or 64 bits"))?)
        }
    };
    // db.py `contains` over like_escape'd words: each in the name or the topic, any case
    let words: Vec<String> = squeeze(req.query.as_deref().unwrap_or(""))
        .split(' ')
        .filter(|t| !t.is_empty())
        .map(|t| format!("%{}%", t.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_")))
        .collect();
    let sql = "SELECT c.id FROM channels c
        WHERE c.workspace_id = $1 AND c.kind = 'channel' AND c.archived_at IS NULL
          AND NOT EXISTS (SELECT 1 FROM channel_members cm WHERE cm.channel_id = c.id
                          AND cm.member_id = $2 AND cm.left_at IS NULL)
          AND NOT EXISTS (SELECT 1 FROM unnest($3::text[]) t
                          WHERE NOT (LOWER(c.name) LIKE LOWER(t) ESCAPE '\\'
                                     OR LOWER(COALESCE(c.topic, '')) LIKE LOWER(t) ESCAPE '\\'))
          AND ($4::bigint IS NULL OR COALESCE(c.last_post_id, c.id) < $4)
        ORDER BY COALESCE(c.last_post_id, c.id) DESC LIMIT $5";
    let me = call.p.member_id;
    let ids: Vec<i64> = call
        .db
        .query(sql, &[&w.id, &me, &words, &before, &(i64::from(limit) + 1)])
        .await?
        .iter()
        .map(|r| r.get(0))
        .collect();
    let more = ids.len() > limit as usize;
    let within = Some(ids[..ids.len().min(limit as usize)].to_vec());
    let none: (Option<&str>, Option<i64>, Option<i64>) = (None, None, None);
    let rows = call
        .db
        .query(CHANNELS, &[&me, &w.id, &none.0, &none.1, &within, &false, &false, &none.2, &i64::from(limit), &true])
        .await?;
    let channels: Vec<Value> = rows.iter().map(|r| channel(&w, r)).collect();
    let held: Vec<(&Value, &str)> = channels.iter().map(|c| (c, "pointman.v1.Channel")).collect();
    let cards = linked(&call, &w, &held).await?;
    let mut out = json!({"channels": channels, "linked": cards});
    if let (true, Some(last)) = (more, rows.last()) {
        out["page"] = json!({"next": format!("cur_{}", last.get::<_, Option<i64>>(7).unwrap_or(last.get(0)))});
    }
    call.answer::<pointman_types::pb::BrowseChannelsResponse>(out)
}

// ---------------------------------------------------------------- CreateChannel

/// A ChannelOut (models.py) as typed/convert.py `channel_pb` makes a Channel of it: a request_id's kept answer, which
/// either core may have written. None when it isn't one.
async fn from_out(call: &Call, w: &Workspace, o: &Value) -> Result<Option<Value>, ApiError> {
    let (Some(id), Some(kind)) = (o["id"].as_str(), o["kind"].as_str()) else { return Ok(None) };
    let s = |k: &str| o[k].as_str().filter(|v| !v.is_empty());
    let mut c = json!({"id": id, "workspace": {"id": format!("ws_{}", w.id)},
                       "kind": if kind == "dm" { "KIND_DM" } else { "KIND_CHANNEL" },
                       "members": o["members"].as_array().map(|ms| ms.iter().map(|m| json!({"id": m["id"]})).collect::<Vec<_>>())
                                  .unwrap_or_default(),
                       "unread": o["unread"].as_i64().unwrap_or(0), "mentions": o["mentions"].as_i64().unwrap_or(0),
                       "postCount": o["post_count"].as_i64().unwrap_or(0), "joined": o["joined"].as_bool().unwrap_or(false)});
    if let Some(name) = o["name"].as_str() {
        c["name"] = name.into();
    }
    if let Some(topic) = s("topic") {
        c["topic"] = topic.into();
    }
    if let Some(n) = o["item"]["id"].as_str().and_then(|i| i.strip_prefix("item_")).and_then(|n| n.parse::<i64>().ok())
    {
        if let Some(r) = call.db.query_opt("SELECT level FROM items WHERE id = $1", &[&n]).await? {
            let level: String = r.get(0);
            let field = match level.as_str() {
                "epic" | "project" | "initiative" => level.as_str(),
                _ => "task",
            };
            c["item"] = json!({field: {"id": format!("{}_{n}", prefix(&level))}});
        }
    }
    for (k, f) in [("created_by", "createdBy"), ("archived_by", "archivedBy")] {
        if let Some(m) = o[k]["id"].as_str() {
            c[f] = json!({"id": m});
        }
    }
    for (k, f) in [("created_at", "createdAt"), ("last_post_at", "lastPostAt"), ("archived_at", "archivedAt")] {
        if let Some(t) = s(k) {
            c[f] = t.into();
        }
    }
    if let Some(p) = o["last_post"]["id"].as_str().filter(|p| !p.is_empty()) {
        c["lastPost"] = json!({"id": p});
    }
    if let Some(p) = s("read_through") {
        c["readThrough"] = json!({"id": p});
    }
    if let Some(g) = s("group") {
        c["group"] = json!({"id": g});
    }
    if o["sync"].is_object() {
        let mut sync = json!({"path": o["sync"]["path"], "paused": o["sync"]["paused"]});
        if let Some(i) = o["sync"]["id"].as_str().filter(|i| !i.is_empty()) {
            sync["id"] = i.into();
        }
        c["sync"] = sync;
    }
    Ok(Some(c))
}

/// CreateChannel: a new channel (not a guest's), you in it. With a first post (blocks) or what a post carries
/// (needs, waiting_on, expect), Python's: that's CreatePost's whole path.
/// A request_id's first answer, kept a day (conversations.py `once`). Read before the write, for a quick retry, and
/// again under the writer lock: a retry sent while the first call was still writing (a node resending after its
/// stream dropped) waited for that lock, and gets the first answer rather than making a second.
pub(crate) async fn kept<C: deadpool_postgres::GenericClient>(
    db: &crate::Timed<C>,
    me: i64,
    key: &str,
) -> Result<Option<String>, ApiError> {
    let sql = "SELECT response FROM idempotency WHERE member_id = $1 AND key = $2 AND created_at > $3";
    Ok(db.query_opt(sql, &[&me, &key, &(now() - IDEMPOTENT_SECONDS)]).await?.map(|r| r.get(0)))
}

/// CreateChannel's answer from a request_id's kept one.
async fn kept_channel(call: &Call, w: &Workspace, text: &str) -> Result<Value, ApiError> {
    let kept: Option<Value> = serde_json::from_str(text).ok();
    let Some(c) = (match &kept {
        Some(o) => from_out(call, w, o).await?,
        None => None,
    }) else {
        return Err(ApiError::to_python("create channel: a request_id whose first answer isn't a channel"));
    };
    let mut out = json!({"channel": c});
    out["linked"] = linked(call, w, &[(&out["channel"], "pointman.v1.Channel")]).await?;
    call.answer::<pointman_types::pb::CreateChannelResponse>(out)
}

pub async fn create_channel(mut call: Call, given: Value) -> Result<Value, ApiError> {
    let req: pointman_types::pb::CreateChannelRequest = call.parse(given)?;
    if !req.blocks.is_empty() || !req.needs.is_empty() || !req.waiting_on.is_empty() || req.expect.as_option().is_some()
    {
        return Err(ApiError::to_python("create channel: with a first post, or what one carries"));
    }
    let mut found = vec![];
    rules(&mut found, "workspace", &req.workspace);
    name_rules(&mut found, &req.name);
    at_most(&mut found, "topic", req.topic.as_deref(), 500);
    if let Some(i) = req.item.as_option() {
        item_rules(&mut found, "item", i);
    }
    at_most(&mut found, "request_id", req.request_id.as_deref(), 200);
    invalid(found)?;
    let w = call.workspace(&req.workspace).await?;
    let named = named_item(&call, &w, req.item.as_option()).await?;
    if strip(&req.name).is_empty() {
        // models.py NewChannel's own check, as v1bits.py `checked` words a model-wide error
        return Err(ApiError::new(422, "invalid_request", "invalid"));
    }
    if w.role == "guest" {
        return Err(ApiError::forbidden("guests can't make channels"));
    }
    let item = match (named, req.item.as_option()) {
        (Some(n), _) => Some(n),
        (None, Some(i)) => Some(item_of(&call, &w, "item", i).await?),
        (None, None) => None,
    };
    // made once per request_id (conversations.py `once`): a retry within a day gets the first answer
    let me = call.p.member_id;
    let key: Option<String> =
        req.request_id.as_deref().filter(|k| !k.is_empty()).map(|k| k.chars().take(200).collect());
    if let Some(text) = match &key {
        Some(k) => kept(&call.db, me, k).await?,
        None => None,
    } {
        return kept_channel(&call, &w, &text).await;
    }
    let name = channel_name(&req.name)?;
    let topic = req.topic.as_deref().map(strip).filter(|t| !t.is_empty());
    let p = call.p.clone();
    let tx = call.write().await?;
    if let Some(text) = match &key {
        Some(k) => kept(&tx, me, k).await?,
        None => None,
    } {
        drop(tx);
        return kept_channel(&call, &w, &text).await;
    }
    let t = now();
    let id: i64 = tx
        .query_one(
            "INSERT INTO channels (workspace_id, kind, name, topic, item_id, created_by, created_at) \
             VALUES ($1, 'channel', $2, $3, $4, $5, $6) RETURNING id",
            &[&w.id, &name, &topic, &item, &me, &t],
        )
        .await?
        .get(0);
    tx.execute(JOIN, &[&id, &me, &t]).await?;
    audit(&tx, &p, true, w.id, "channel.create", &format!("ch_{id}"), Some(json!({"name": req.name}))).await?;
    if let Some(k) = &key {
        let row = one(&tx, me, &w, id).await?.ok_or_else(|| not_found("channel"))?;
        let kept = kept_out(&tx, &w, &row, &p).await?;
        tx.execute(
            "INSERT INTO idempotency (member_id, key, response, created_at, post_id) VALUES ($1, $2, $3, $4, NULL) \
             ON CONFLICT (member_id, key) DO UPDATE SET response = excluded.response, \
             created_at = excluded.created_at, post_id = excluded.post_id",
            &[&me, k, &kept.to_string(), &now()],
        )
        .await?;
    }
    tx.commit().await?;
    let out = answered(&call, &w, id).await?;
    call.answer::<pointman_types::pb::CreateChannelResponse>(out)
}

/// The ChannelOut (models.py) `once` keeps for a new channel's request_id, as conversations.py `channel_out` dumps
/// it: what a retry on either core answers with (`from_out`).
async fn kept_out(
    tx: &crate::Tx<'_>,
    w: &Workspace,
    row: &tokio_postgres::Row,
    p: &crate::auth::Principal,
) -> Result<Value, ApiError> {
    let c = channel(w, row);
    let item = match row.get::<_, Option<i64>>(17) {
        Some(n) => {
            let r = tx.query_one("SELECT ref, title, state, category FROM items WHERE id = $1", &[&n]).await?;
            json!({"id": format!("item_{n}"), "ref": r.get::<_, Option<String>>(0), "title": r.get::<_, String>(1),
                   "state": r.get::<_, String>(2), "category": r.get::<_, String>(3)})
        }
        None => Value::Null,
    };
    let me = tx.query_one("SELECT handle, name, kind FROM members WHERE id = $1", &[&p.member_id]).await?;
    Ok(json!({"id": c["id"], "kind": "channel", "name": c["name"], "topic": c.get("topic"), "members": null,
              "item": item,
              "created_by": {"id": format!("mem_{}", p.member_id), "handle": me.get::<_, String>(0),
                             "name": me.get::<_, String>(1), "kind": me.get::<_, String>(2), "avatar_url": null},
              "created_at": c.get("createdAt"), "last_post_at": null, "last_post": null, "post_count": 0, "unread": 0,
              "mentions": 0, "read_through": null, "joined": true, "group": null, "sync": null,
              "archived_at": null, "archived_by": null}))
}

// ---------------------------------------------------------------- UpdateChannel

/// UpdateChannel: only what update_mask names changes (name, topic, item); a topic or an item named but not given
/// goes. Whoever made it, or the workspace's owners and admins; never a DM's, nor an archived one's (409).
pub async fn update_channel(mut call: Call, given: Value) -> Result<Value, ApiError> {
    let req: pointman_types::pb::UpdateChannelRequest = call.parse(given.clone())?;
    let mut found = vec![];
    rules(&mut found, "workspace", &req.workspace);
    required(&mut found, &given, "channel", &req.channel);
    if let Some(n) = &req.name {
        name_rules(&mut found, n);
    }
    at_most(&mut found, "topic", req.topic.as_deref(), 500);
    if let Some(i) = req.item.as_option() {
        item_rules(&mut found, "item", i);
    }
    invalid(found)?;
    let w = call.workspace(&req.workspace).await?;
    let named_as = named_item(&call, &w, req.item.as_option()).await?;
    let mut paths: Vec<String> = req.update_mask.as_option().map(|m| m.paths.clone()).unwrap_or_default();
    if paths.is_empty() {
        let given = [("name", req.name.is_some()), ("topic", req.topic.is_some()), ("item", req.item.is_set())];
        paths = given.iter().filter(|(_, g)| *g).map(|(k, _)| k.to_string()).collect();
    }
    if paths.iter().any(|p| !["name", "topic", "item"].contains(&p.as_str())) {
        return Err(ApiError::new(422, "invalid_request", "update_mask: name, topic, item"));
    }
    let named = |k: &str| paths.iter().any(|p| p == k);
    if named("name") && req.name.as_deref().unwrap_or("").is_empty() {
        return Err(ApiError::to_python("update channel: a name named but not given"));
    }
    let name = named("name").then(|| req.name.clone().unwrap_or_default());
    let topic = named("topic").then(|| req.topic.clone().unwrap_or_default());
    let clear_item = named("item") && !req.item.is_set();
    // conversations.py `editable`
    let id = channel_row(&call, &w, &req.channel.id).await?;
    let sql = "SELECT kind, created_by, name FROM channels WHERE id = $1";
    let row = call.db.query_one(sql, &[&id]).await?;
    let (kind, made_by, was): (String, Option<i64>, Option<String>) = (row.get(0), row.get(1), row.get(2));
    if kind == "dm" {
        return Err(ApiError::bad("a DM has no name, topic or item to change"));
    }
    if made_by != Some(call.p.member_id) && !["owner", "admin"].contains(&w.role.as_str()) {
        return Err(ApiError::forbidden(
            "only whoever made a channel, or the workspace's owners and admins, change it",
        ));
    }
    let item = match (named_as, req.item.as_option().filter(|_| named("item"))) {
        (_, None) => None,
        (Some(n), Some(_)) => Some(n),
        (None, Some(i)) => Some(item_of(&call, &w, "item", i).await?),
    };
    let p = call.p.clone();
    let tx = call.write().await?;
    writable(&tx, id).await?;
    if let Some(n) = &name {
        tx.execute("UPDATE channels SET name = $1 WHERE id = $2", &[&channel_name(n)?, &id]).await?;
    }
    if let Some(t) = &topic {
        let t = Some(squeeze(t)).filter(|t| !t.is_empty());
        tx.execute("UPDATE channels SET topic = $1 WHERE id = $2", &[&t, &id]).await?;
    }
    if let Some(i) = item {
        tx.execute("UPDATE channels SET item_id = $1 WHERE id = $2", &[&i, &id]).await?;
    } else if clear_item {
        tx.execute("UPDATE channels SET item_id = NULL WHERE id = $1", &[&id]).await?;
    }
    if let Some(n) = name.filter(|n| Some(n) != was.as_ref()) {
        let detail = json!({"from": was, "to": n});
        audit(&tx, &p, true, w.id, "channel.rename", &format!("ch_{id}"), Some(detail)).await?;
    }
    tx.commit().await?;
    let out = answered(&call, &w, id).await?;
    call.answer::<pointman_types::pb::UpdateChannelResponse>(out)
}

/// board.py `writable`: nothing changes in an archived channel: a 409 naming who archived it.
async fn writable(tx: &crate::Tx<'_>, id: i64) -> Result<(), ApiError> {
    let sql =
        "SELECT c.archived_at, a.handle FROM channels c LEFT JOIN members a ON a.id = c.archived_by WHERE c.id = $1";
    if let Some(r) = tx.query_opt(sql, &[&id]).await? {
        if r.get::<_, Option<f64>>(0).is_some() {
            let by = r.get::<_, Option<String>>(1).map(|h| format!(" by @{h}")).unwrap_or_default();
            let mut e = ApiError::new(
                409,
                "conflict",
                format!(
                    "this channel was archived{by}: nothing can be posted or changed in it until a person restores it"
                ),
            );
            e.more.insert("field".into(), "channel".into());
            return Err(e);
        }
    }
    Ok(())
}

// ---------------------------------------------------------------- ArchiveChannel, RestoreChannel

/// ArchiveChannel's and RestoreChannel's work (MB-638): a person's, anyone in the workspace but guests. Again on one
/// that already is answers it as it is.
async fn archive_or_restore(mut call: Call, given: Value, archive: bool) -> Result<Value, ApiError> {
    let req: pointman_types::pb::ArchiveChannelRequest = call.parse(given.clone())?;
    let mut found = vec![];
    rules(&mut found, "workspace", &req.workspace);
    required(&mut found, &given, "channel", &req.channel);
    invalid(found)?;
    let w = call.workspace(&req.workspace).await?;
    let id = channel_row(&call, &w, &req.channel.id).await?;
    if call.p.kind != "human" {
        return Err(ApiError::forbidden("only a person archives or restores a channel"));
    }
    if w.role == "guest" {
        return Err(ApiError::forbidden("a guest can't archive or restore a channel"));
    }
    let (p, me) = (call.p.clone(), call.p.member_id);
    let tx = call.write().await?;
    let row = tx.query_one("SELECT kind, workspace_id FROM channels WHERE id = $1", &[&id]).await?;
    let (kind, ws): (String, i64) = (row.get(0), row.get(1));
    let changed = if archive {
        if kind == "dm" {
            return Err(ApiError::bad("a DM can't be archived"));
        }
        let sql = "UPDATE channels SET archived_at = $1, archived_by = $2 WHERE id = $3 AND archived_at IS NULL";
        let n = tx.execute(sql, &[&now(), &me, &id]).await?;
        if n > 0 {
            let sql = "UPDATE syncs SET paused = 1, paused_by_archive = true WHERE channel_id = $1 AND paused = 0";
            tx.execute(sql, &[&id]).await?;
        }
        n > 0
    } else {
        let sql =
            "UPDATE channels SET archived_at = NULL, archived_by = NULL WHERE id = $1 AND archived_at IS NOT NULL";
        let n = tx.execute(sql, &[&id]).await?;
        if n > 0 {
            let sql =
                "UPDATE syncs SET paused = 0, paused_by_archive = false WHERE channel_id = $1 AND paused_by_archive";
            tx.execute(sql, &[&id]).await?;
        }
        n > 0
    };
    if changed {
        let action = if archive { "channel.archive" } else { "channel.restore" };
        audit(&tx, &p, false, ws, action, &format!("ch_{id}"), None).await?;
    }
    tx.commit().await?;
    let out = answered(&call, &w, id).await?;
    if archive {
        call.answer::<pointman_types::pb::ArchiveChannelResponse>(out)
    } else {
        call.answer::<pointman_types::pb::RestoreChannelResponse>(out)
    }
}

/// ArchiveChannel: readable, and nothing changes in it until a person restores it; its syncs pause. Never a DM.
pub async fn archive_channel(call: Call, given: Value) -> Result<Value, ApiError> {
    archive_or_restore(call, given, true).await
}

/// RestoreChannel: an archived channel open again, the syncs its archiving paused going again.
pub async fn restore_channel(call: Call, given: Value) -> Result<Value, ApiError> {
    archive_or_restore(call, given, false).await
}

// ---------------------------------------------------------------- JoinChannel, LeaveChannel

/// JoinChannel: in your list, its unread counted; joining again is the same as once. Never a DM.
pub async fn join_channel(mut call: Call, given: Value) -> Result<Value, ApiError> {
    let req: pointman_types::pb::JoinChannelRequest = call.parse(given.clone())?;
    let mut found = vec![];
    rules(&mut found, "workspace", &req.workspace);
    required(&mut found, &given, "channel", &req.channel);
    invalid(found)?;
    let w = call.workspace(&req.workspace).await?;
    let id = channel_row(&call, &w, &req.channel.id).await?;
    let kind: String = call.db.query_one("SELECT kind FROM channels WHERE id = $1", &[&id]).await?.get(0);
    if kind == "dm" {
        return Err(ApiError::bad("a DM's members are always in it"));
    }
    let me = call.p.member_id;
    let tx = call.write().await?;
    tx.execute(JOIN, &[&id, &me, &now()]).await?;
    tx.commit().await?;
    let out = answered(&call, &w, id).await?;
    call.answer::<pointman_types::pb::JoinChannelResponse>(out)
}

/// LeaveChannel: out of your list and your groups until you join or post there again. Never a DM.
pub async fn leave_channel(mut call: Call, given: Value) -> Result<Value, ApiError> {
    let req: pointman_types::pb::LeaveChannelRequest = call.parse(given.clone())?;
    let mut found = vec![];
    rules(&mut found, "workspace", &req.workspace);
    required(&mut found, &given, "channel", &req.channel);
    invalid(found)?;
    let w = call.workspace(&req.workspace).await?;
    let id = channel_row(&call, &w, &req.channel.id).await?;
    let me = call.p.member_id;
    let tx = call.write().await?;
    let kind: String = tx.query_one("SELECT kind FROM channels WHERE id = $1", &[&id]).await?.get(0);
    if kind == "dm" {
        return Err(ApiError::bad("a DM can't be left"));
    }
    let sql = "UPDATE channel_members SET left_at = $1 WHERE channel_id = $2 AND member_id = $3 AND left_at IS NULL";
    tx.execute(sql, &[&now(), &id, &me]).await?;
    tx.execute("DELETE FROM group_channels WHERE member_id = $1 AND channel_id = $2", &[&me, &id]).await?;
    tx.commit().await?;
    call.answer::<pointman_types::pb::LeaveChannelResponse>(json!({}))
}

// ---------------------------------------------------------------- MoveChannel

/// MoveChannel: a channel (or a DM) into one of your groups after another of its channels (or first), or (no group)
/// in none: in at most one of your groups. People only.
pub async fn move_channel(mut call: Call, given: Value) -> Result<Value, ApiError> {
    let req: pointman_types::pb::MoveChannelRequest = call.parse(given.clone())?;
    let mut found = vec![];
    rules(&mut found, "workspace", &req.workspace);
    required(&mut found, &given, "channel", &req.channel);
    if let Some(g) = req.group.as_option() {
        group_rules(&mut found, "group", Some(g));
    }
    if let Some(a) = req.after.as_option() {
        channel_rules(&mut found, "after", a);
    }
    invalid(found)?;
    let w = call.workspace(&req.workspace).await?;
    person(&call)?;
    let id = channel_row(&call, &w, &req.channel.id).await?;
    let group = req.group.as_option().map(|g| g.id.clone()).filter(|g| !g.is_empty());
    let after = req.after.as_option().map(|a| a.id.clone()).filter(|a| !a.is_empty());
    let me = call.p.member_id;
    let tx = call.write().await?;
    tx.execute("DELETE FROM group_channels WHERE member_id = $1 AND channel_id = $2", &[&me, &id]).await?;
    let mut moved = None;
    if let Some(g) = &group {
        // conversations.py `group_row`
        let sql = "SELECT id FROM groups WHERE id = $1 AND member_id = $2 AND workspace_id = $3";
        let gid: i64 = tx
            .query_opt(sql, &[&decode("grp", "group", g)?, &me, &w.id])
            .await?
            .ok_or_else(|| not_found("group"))?
            .get(0);
        let after_rank: Option<String> = match &after {
            Some(a) => {
                let ch = decode("ch", "channel", a)?;
                let sql = "SELECT rank FROM group_channels WHERE group_id = $1 AND channel_id = $2";
                let Some(r) = tx.query_opt(sql, &[&gid, &ch]).await? else {
                    return Err(ApiError::new(422, "invalid_request", format!("after: {a} isn't in that group")));
                };
                Some(r.get(0))
            }
            None => None,
        };
        // conversations.py `rank_after`: just after `after_rank` (None: first) among the group's channels
        let next: Option<String> = tx
            .query_one(
                "SELECT MIN(rank) FROM group_channels WHERE group_id = $1 AND ($2::text IS NULL OR rank > $2)",
                &[&gid, &after_rank],
            )
            .await?
            .get(0);
        let rank = between(after_rank.as_deref(), next.as_deref()).ok_or_else(out_of_order)?;
        let sql = "INSERT INTO group_channels (member_id, channel_id, group_id, rank) VALUES ($1, $2, $3, $4)";
        tx.execute(sql, &[&me, &id, &gid, &rank]).await?;
        moved = Some(gid);
    }
    tx.commit().await?;
    let mut out = json!({});
    if let Some(gid) = moved {
        out["group"] = groups_out(&call, &w, Some(gid)).await?.remove(0);
    }
    out["linked"] = linked(&call, &w, &[(&out, "pointman.v1.MoveChannelResponse")]).await?;
    call.answer::<pointman_types::pb::MoveChannelResponse>(out)
}

// ---------------------------------------------------------------- OpenDm

/// OpenDm: the DM with these people or agents (and you), one per set of people, made the first time. Everyone in it
/// must be in the workspace. Looked up and made under the writer lock, so two at once make one.
pub async fn open_dm(mut call: Call, given: Value) -> Result<Value, ApiError> {
    let req: pointman_types::pb::OpenDmRequest = call.parse(given)?;
    let mut found = vec![];
    rules(&mut found, "workspace", &req.workspace);
    match req.members.len() {
        0 => found.push(("members".into(), "must contain at least 1 item(s)".into())),
        9.. => found.push(("members".into(), "must contain no more than 8 item(s)".into())),
        _ => {}
    }
    for (i, m) in req.members.iter().enumerate() {
        member_rules(&mut found, &format!("members[{i}]"), Some(m));
    }
    invalid(found)?;
    let w = call.workspace(&req.workspace).await?;
    // refs.py `resolve`, before the call: a name (or a handle as shown) as its handle; then typed/conversations.py
    // OpenDm: /v1 takes handles, an id is its member's
    let mut named = vec![];
    for (i, m) in req.members.iter().enumerate() {
        named.push(crate::members::resolve(&call, &format!("members[{i}]"), m).await?);
    }
    let mut handles = vec![];
    for (m, h) in req.members.iter().zip(named) {
        if let Some(h) = h {
            handles.push(h);
            continue;
        }
        let n = decode("mem", "member", &m.id)?;
        let row = call.db.query_opt("SELECT handle FROM members WHERE id = $1", &[&n]).await?;
        handles.push(row.ok_or_else(|| not_found("member"))?.get(0));
    }
    let mut handles: Vec<String> = handles.iter().map(|h| h.trim_start_matches('@').to_lowercase()).collect();
    handles.sort();
    handles.dedup();
    let sql = "SELECT m.id FROM members m JOIN workspace_members wm ON wm.member_id = m.id \
               WHERE wm.workspace_id = $1 AND m.handle = ANY($2)";
    let rows = call.db.query(sql, &[&w.id, &handles]).await?;
    if rows.len() != handles.len() {
        return Err(not_found("member"));
    }
    let me = call.p.member_id;
    let mut ids: Vec<i64> = rows.iter().map(|r| r.get(0)).chain([me]).collect();
    ids.sort();
    ids.dedup();
    if ids.len() < 2 {
        return Err(ApiError::bad("a DM needs someone else in it"));
    }
    let key = ids.iter().map(i64::to_string).collect::<Vec<_>>().join(",");
    let tx = call.write().await?;
    let id = match tx.query_opt("SELECT id, workspace_id FROM channels WHERE dm_key = $1", &[&key]).await? {
        Some(r) => {
            if r.get::<_, i64>(1) != w.id {
                return Err(ApiError::new(409, "conflict", "that DM is in another workspace"));
            }
            r.get(0)
        }
        None => {
            let t = now();
            let sql =
                "INSERT INTO channels (workspace_id, kind, dm_key, created_at) VALUES ($1, 'dm', $2, $3) RETURNING id";
            let id: i64 = tx.query_one(sql, &[&w.id, &key, &t]).await?.get(0);
            for m in &ids {
                let sql = "INSERT INTO channel_members (channel_id, member_id, joined_at) VALUES ($1, $2, $3) \
                           ON CONFLICT DO NOTHING";
                tx.execute(sql, &[&id, m, &t]).await?;
            }
            id
        }
    };
    tx.commit().await?;
    let out = answered(&call, &w, id).await?;
    call.answer::<pointman_types::pb::OpenDmResponse>(out)
}
