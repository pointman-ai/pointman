//! A post's small writes (typed/conversations.py's reactions, typed/pins.py, typed/posts.py DeletePost, over
//! v1/conversations.py, post_pins.py and board.py): each one transaction under Python's writer lock, its effects on
//! other devices from the tables' triggers as Python's are. Deleting a post whose runs kept logs goes to Python, which
//! drops the logs' bytes from storage at once (typed/traces.py `collect_logs`).

use std::sync::LazyLock;

use regex::Regex;
use serde_json::{json, Value};

use crate::error::ApiError;
use crate::linked::linked;
use crate::post_reads::{pins_out, post_row, PINS_SEEN};
use crate::today::py_space;
use crate::workspace::{decode, invalid, not_found, pattern, rules, Workspace};
use crate::{now, py, Call, Tx};

static POST_ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^post_[1-9][0-9]*$").unwrap());

/// The request's post, its rule checked: required, shaped as an id.
fn post_rule(found: &mut Vec<(String, String)>, post: Option<&pointman_types::pb::PostRef>) {
    match post {
        Some(p) => pattern(found, "post.id", &p.id, &POST_ID),
        None => found.push(("post".into(), "value is required".into())),
    }
}

/// board.writable: nothing changes in an archived channel (409, naming who archived it).
pub(crate) async fn writable(tx: &Tx<'_>, channel: i64) -> Result<(), ApiError> {
    let sql = "SELECT c.archived_at, a.handle FROM channels c LEFT JOIN members a ON a.id = c.archived_by \
               WHERE c.id = $1";
    if let Some(r) = tx.query_opt(sql, &[&channel]).await? {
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

/// The emoji as Python keeps it (str.strip); one that strips to nothing is Python's to refuse (board.BoardError).
fn emoji_of(given: &str) -> Result<&str, ApiError> {
    let e = given.trim_matches(py_space);
    if e.is_empty() {
        return Err(ApiError::to_python("an emoji of whitespace"));
    }
    Ok(e)
}

/// CreateReaction: your reaction on a post you can see (again: the same as once), and everyone's of that emoji.
pub async fn create_reaction(mut call: Call, given: Value) -> Result<Value, ApiError> {
    let req: pointman_types::pb::CreateReactionRequest = call.parse(given)?;
    let mut found = vec![];
    rules(&mut found, "workspace", &req.workspace);
    post_rule(&mut found, req.post.as_option());
    match req.emoji.chars().count() {
        0 => found.push(("emoji".into(), "must be at least 1 characters".into())),
        17.. => found.push(("emoji".into(), "must be at most 16 characters".into())),
        _ => {}
    }
    invalid(found)?;
    let w = call.workspace(&req.workspace).await?;
    let (id, _) = post_row(&call, &w, &req.post.id).await?;
    let emoji = emoji_of(&req.emoji)?.to_string();
    let me = call.p.member_id;
    let tx = call.write().await?;
    let had = "SELECT 1 FROM reactions WHERE message_id = $1 AND member_id = $2 AND emoji = $3";
    if tx.query_opt(had, &[&id, &me, &emoji]).await?.is_none() {
        let channel: i64 = tx.query_one("SELECT channel_id FROM messages WHERE id = $1", &[&id]).await?.get(0);
        writable(&tx, channel).await?;
        tx.execute(
            "INSERT INTO reactions (message_id, member_id, emoji, created_at) VALUES ($1, $2, $3, $4)",
            &[&id, &me, &emoji, &now()],
        )
        .await?;
    }
    tx.commit().await?;
    let by: Vec<Value> = call
        .db
        .query(
            "SELECT member_id FROM reactions WHERE message_id = $1 AND emoji = $2 ORDER BY created_at, member_id",
            &[&id, &emoji],
        )
        .await?
        .iter()
        .map(|r| json!({"id": format!("mem_{}", r.get::<_, i64>(0))}))
        .collect();
    let mut out = json!({"reaction": {"emoji": emoji, "by": by}});
    out["linked"] = linked(&call, &w, &[(&out, "pointman.v1.CreateReactionResponse")]).await?;
    call.answer::<pointman_types::pb::CreateReactionResponse>(out)
}

/// DeleteReaction: yours taken off (none there: nothing changes).
pub async fn delete_reaction(mut call: Call, given: Value) -> Result<Value, ApiError> {
    let req: pointman_types::pb::DeleteReactionRequest = call.parse(given)?;
    let mut found = vec![];
    rules(&mut found, "workspace", &req.workspace);
    post_rule(&mut found, req.post.as_option());
    match req.emoji.chars().count() {
        0 => found.push(("emoji".into(), "must be at least 1 characters".into())),
        17.. => found.push(("emoji".into(), "must be at most 16 characters".into())),
        _ => {}
    }
    invalid(found)?;
    let w = call.workspace(&req.workspace).await?;
    let (id, _) = post_row(&call, &w, &req.post.id).await?;
    let emoji = req.emoji.trim_matches(py_space).to_string();
    let me = call.p.member_id;
    let tx = call.write().await?;
    tx.execute("DELETE FROM reactions WHERE message_id = $1 AND member_id = $2 AND emoji = $3", &[&id, &me, &emoji])
        .await?;
    tx.commit().await?;
    call.answer::<pointman_types::pb::DeleteReactionResponse>(json!({}))
}

/// PinPost: pin a post you can see, with its thread or not (again: only that changes, and when it was pinned stays).
pub async fn pin_post(mut call: Call, given: Value) -> Result<Value, ApiError> {
    let req: pointman_types::pb::PinPostRequest = call.parse(given)?;
    let mut found = vec![];
    rules(&mut found, "workspace", &req.workspace);
    post_rule(&mut found, req.post.as_option());
    invalid(found)?;
    let w = call.workspace(&req.workspace).await?;
    let (id, _) = post_row(&call, &w, &req.post.id).await?;
    let (me, ws) = (call.p.member_id, w.id);
    let tx = call.write().await?;
    tx.execute(
        "INSERT INTO post_pins (member_id, post_id, workspace_id, with_thread, pinned_at) VALUES ($1, $2, $3, $4, $5) \
         ON CONFLICT (member_id, post_id) DO UPDATE SET with_thread = excluded.with_thread",
        &[&me, &id, &ws, &req.with_thread, &now()],
    )
    .await?;
    tx.commit().await?;
    let rows = call.db.query(&format!("{PINS_SEEN} AND p.post_id = $3"), &[&me, &ws, &id]).await?;
    let pin = pins_out(&call, &rows).await?.pop().ok_or_else(|| not_found("pin"))?;
    let mut out = json!({"pin": pin});
    out["linked"] = linked(&call, &w, &[(&out, "pointman.v1.PinPostResponse")]).await?;
    call.answer::<pointman_types::pb::PinPostResponse>(out)
}

/// UnpinPost: your pin taken off; 404 if you hadn't pinned it.
pub async fn unpin_post(mut call: Call, given: Value) -> Result<Value, ApiError> {
    let req: pointman_types::pb::UnpinPostRequest = call.parse(given)?;
    let mut found = vec![];
    rules(&mut found, "workspace", &req.workspace);
    post_rule(&mut found, req.post.as_option());
    invalid(found)?;
    let w = call.workspace(&req.workspace).await?;
    let id = decode("post", "post", &req.post.id)?;
    let (me, ws) = (call.p.member_id, w.id);
    let tx = call.write().await?;
    let sql = "DELETE FROM post_pins WHERE member_id = $1 AND post_id = $2 AND workspace_id = $3 RETURNING id";
    if tx.query_opt(sql, &[&me, &id, &ws]).await?.is_none() {
        return Err(not_found("pin"));
    }
    tx.commit().await?;
    call.answer::<pointman_types::pb::UnpinPostResponse>(json!({}))
}

/// DeletePost: your own post (a workspace's owner or admin: any), gone with what it held and the runs it woke
/// (board.delete, board.forget_runs).
pub async fn delete_post(mut call: Call, given: Value) -> Result<Value, ApiError> {
    let req: pointman_types::pb::DeletePostRequest = call.parse(given)?;
    let mut found = vec![];
    rules(&mut found, "workspace", &req.workspace);
    if let Some(p) = req.post.as_option() {
        pattern(&mut found, "post.id", &p.id, &POST_ID);
    }
    invalid(found)?;
    let w: Workspace = call.workspace(&req.workspace).await?;
    let (id, _) = post_row(&call, &w, req.post.as_option().map_or("", |p| p.id.as_str())).await?;
    let runs = "SELECT id FROM agent_runs WHERE trigger_message_id = $1";
    if call.db.query_opt(&format!("SELECT 1 FROM run_logs WHERE run_id IN ({runs}) LIMIT 1"), &[&id]).await?.is_some() {
        return Err(ApiError::to_python("a deleted post's runs' logs, whose bytes Python drops at once"));
    }
    let (me, admin) = (call.p.member_id, w.role == "owner" || w.role == "admin");
    let tx = call.write().await?;
    // read again under the lock: a delete that got there first leaves nothing to delete (404, not a second audit row)
    let m = tx
        .query_opt(
            "SELECT m.author_id, m.channel_id, m.in_thread, c.workspace_id FROM messages m \
             JOIN channels c ON c.id = m.channel_id WHERE m.id = $1 AND m.deleted = 0",
            &[&id],
        )
        .await?
        .ok_or_else(|| not_found("post"))?;
    let (author, channel, in_thread, ws): (i64, i64, Option<i64>, i64) = (m.get(0), m.get(1), m.get(2), m.get(3));
    if author != me && !admin {
        return Err(ApiError::bad("you can only delete your own messages"));
    }
    writable(&tx, channel).await?;
    // who deleted whose post and when, not its words: its edits' rows lose theirs too (audit.record, no token)
    let target = format!("post_{id}");
    tx.execute(
        "INSERT INTO audit (at, workspace_id, member_id, token_id, token_kind, action, target, detail) \
         VALUES ($1, $2, $3, NULL, NULL, 'post.delete', $4, $5)",
        &[&now(), &ws, &me, &target, &py::dumps(&json!({"author": author}), true)],
    )
    .await?;
    tx.execute(
        "UPDATE audit SET detail = NULLIF((detail::jsonb - 'was')::text, '{}') \
         WHERE target = $1 AND action = 'post.edit'",
        &[&target],
    )
    .await?;
    tx.execute("UPDATE messages SET deleted = 1, body = '', edited_at = $1 WHERE id = $2", &[&now(), &id]).await?;
    for (table, column) in [
        ("message_attachments", "message_id"),
        ("post_blocks", "message_id"),
        ("mentions", "message_id"),
        ("post_links", "post_id"),
        ("post_tasks", "post_id"),
        ("idempotency", "post_id"),
    ] {
        tx.execute(&format!("DELETE FROM {table} WHERE {column} = $1"), &[&id]).await?;
    }
    match in_thread {
        Some(t) => {
            tx.execute(
                "UPDATE messages SET \
                 reply_count = (SELECT COUNT(*) FROM messages s WHERE s.in_thread = $1 AND s.deleted = 0), \
                 last_reply_id = (SELECT MAX(s.id) FROM messages s WHERE s.in_thread = $1 AND s.deleted = 0), \
                 last_reply_at = (SELECT MAX(s.created_at) FROM messages s WHERE s.in_thread = $1 AND s.deleted = 0) \
                 WHERE id = $1",
                &[&t],
            )
            .await?;
        }
        None => {
            tx.execute("UPDATE channels SET post_count = GREATEST(post_count - 1, 0) WHERE id = $1", &[&channel])
                .await?;
        }
    }
    // the runs it woke: their events, summaries and logs (a log attached since the check above: its bytes are queued
    // for the hourly prune, as a route that doesn't drop them leaves them)
    for table in ["run_events", "run_summaries"] {
        tx.execute(&format!("DELETE FROM {table} WHERE run_id IN ({runs})"), &[&id]).await?;
    }
    tx.execute(
        &format!(
            "INSERT INTO run_logs_gone (blob, at) SELECT blob, $2 FROM run_logs WHERE run_id IN ({runs}) \
             ON CONFLICT (blob) DO NOTHING"
        ),
        &[&id, &now()],
    )
    .await?;
    tx.execute(&format!("DELETE FROM run_logs WHERE run_id IN ({runs})"), &[&id]).await?;
    tx.commit().await?;
    call.answer::<pointman_types::pb::DeletePostResponse>(json!({}))
}
