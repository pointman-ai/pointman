//! A post's small writes (typed/conversations.py's reactions, typed/pins.py, typed/posts.py DeletePost, over
//! v1/conversations.py, post_pins.py and board.py): each one transaction under Python's writer lock, its effects on
//! other devices from the tables' triggers as Python's are. Deleting a post whose runs kept logs goes to Python, which
//! drops the logs' bytes from storage at once (typed/traces.py `collect_logs`).

use std::sync::LazyLock;

use regex::Regex;
use serde_json::{json, Value};

use crate::channels::post_row;
use crate::engage::{by_ref, task_rules};
use crate::error::ApiError;
use crate::extensions::truthy;
use crate::linked::linked;
use crate::machines::audit;
use crate::post_reads::{pins_out, PINS_SEEN};
use crate::posts::render;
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
    let (id, _, _) = post_row(&call, &w, &req.post.id).await?;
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
    let (id, _, _) = post_row(&call, &w, &req.post.id).await?;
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
    let (id, _, _) = post_row(&call, &w, &req.post.id).await?;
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
    let (id, _, _) = post_row(&call, &w, req.post.as_option().map_or("", |p| p.id.as_str())).await?;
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

/// The task a LinkPost or UnlinkPost names (typed/posts.py `task_of`, after refs.resolve): a ref looks it up in the
/// workspace, a past one too (404 if none has it or it's another level's; 422 if the id beside it is another's), an id
/// alone must be the workspace's (404 in projects.task_id's words).
async fn task_of(call: &Call, w: &Workspace, t: &pointman_types::pb::TaskRef) -> Result<i64, ApiError> {
    if !t.name.is_empty() {
        let Some((n, level)) = by_ref(call, w.id, &t.name).await? else {
            return Err(ApiError::new(404, "not_found", format!("task: no task {}", t.name)));
        };
        let prefix = match level.as_str() {
            "initiative" => "init",
            "project" | "epic" => level.as_str(),
            _ => "task",
        };
        if prefix != "task" {
            return Err(ApiError::new(404, "not_found", format!("task: no task {} (it's {prefix}_{n})", t.name)));
        }
        if !t.id.is_empty() && t.id != format!("task_{n}") {
            invalid(vec![("task".into(), format!("{} is task_{n}, not {}", t.name, t.id))])?;
        }
        return Ok(n);
    }
    let n = decode("task", "task", &t.id)?;
    let sql = "SELECT id FROM items WHERE id = $1 AND workspace_id = $2";
    call.db.query_opt(sql, &[&n, &w.id]).await?.map(|r| r.get(0)).ok_or_else(|| {
        let say = format!("no task item_{n} in this workspace: give a ref like MB-12 (list_tasks(query=…) finds one by its words or number)");
        ApiError::new(404, "not_found", say)
    })
}

/// A post's tasks as post_tasks.py reads them under the lock: its own, the others it was given (in order) and the ones
/// its words name; a change to an archived channel's post (409) or to auto mode's alert that a task is ready (409)
/// refused first (`changeable`).
async fn tasks_of(tx: &Tx<'_>, id: i64) -> Result<(Option<i64>, Vec<i64>, Vec<i64>), ApiError> {
    let row = tx
        .query_opt("SELECT channel_id, item_id, meta FROM messages WHERE id = $1 AND deleted = 0", &[&id])
        .await?
        .ok_or_else(|| not_found("post"))?;
    writable(tx, row.get(0)).await?;
    let meta: Option<String> = row.get(2);
    let ready = meta.and_then(|m| serde_json::from_str::<Value>(&m).ok()).and_then(|m| m.get("ready").cloned());
    if ready.is_some_and(|r| truthy(&r)) {
        return Err(ApiError::new(
            409,
            "conflict",
            "this is @board's alert that a task is ready: its task says who has heard about it, so it can't change",
        ));
    }
    let given = tx.query("SELECT item_id FROM post_tasks WHERE post_id = $1 ORDER BY at", &[&id]).await?;
    let named = tx
        .query(
            "SELECT target FROM text_refs WHERE owner = 'post' AND field = 'body' AND owner_id = $1 AND kind = 'item' \
             ORDER BY start",
            &[&id],
        )
        .await?;
    Ok((
        row.get(1),
        given.iter().map(|r| r.get(0)).collect(),
        named.iter().filter_map(|r| r.get::<_, String>(0).parse().ok()).collect(),
    ))
}

/// One more of a post's other tasks, last (post_tasks.py `_give`): 409 past GIVEN_MAX.
async fn give(tx: &Tx<'_>, id: i64, item: i64) -> Result<(), ApiError> {
    const GIVEN_MAX: i64 = 10;
    let r = tx.query_one("SELECT COUNT(*), COALESCE(MAX(at), -1) FROM post_tasks WHERE post_id = $1", &[&id]).await?;
    let (n, at): (i64, i32) = (r.get(0), r.get(1));
    if n >= GIVEN_MAX {
        let say = format!("a post has {GIVEN_MAX} other tasks at most: take one off first");
        return Err(ApiError::new(409, "conflict", say));
    }
    let sql = "INSERT INTO post_tasks (post_id, item_id, at) VALUES ($1, $2, $3) ON CONFLICT DO NOTHING";
    tx.execute(sql, &[&id, &item, &(at + 1)]).await?;
    Ok(())
}

/// LinkPost and UnlinkPost: the post you can see (404 first), the task, the change in one transaction (`post.edited`
/// from the messages trigger on `updated_at`, and its audit row with the caller's token), then the post read back.
async fn relink(mut call: Call, given: Value, link: bool) -> Result<Value, ApiError> {
    let (ws_ref, post, task, own) = if link {
        let r: pointman_types::pb::LinkPostRequest = call.parse(given)?;
        (r.workspace, r.post, r.task, r.own)
    } else {
        let r: pointman_types::pb::UnlinkPostRequest = call.parse(given)?;
        (r.workspace, r.post, r.task, false)
    };
    let mut found = vec![];
    rules(&mut found, "workspace", &ws_ref);
    post_rule(&mut found, post.as_option());
    match task.as_option() {
        Some(t) => task_rules(&mut found, "task", t),
        None => found.push(("task".into(), "value is required".into())),
    }
    invalid(found)?;
    let w = call.workspace(&ws_ref).await?;
    let (id, _, _) = post_row(&call, &w, &post.id).await?;
    let item = task_of(&call, &w, &task).await?;
    let p = call.p.clone();
    let tx = call.write().await?;
    let (was, given, named) = tasks_of(&tx, id).await?;
    let detail = if link {
        if Some(item) == was || (!own && (given.contains(&item) || named.contains(&item))) {
            None
        } else {
            if own || was.is_none() {
                tx.execute("DELETE FROM post_tasks WHERE post_id = $1 AND item_id = $2", &[&id, &item]).await?;
                if let Some(was) = was {
                    give(&tx, id, was).await?;
                }
                tx.execute("UPDATE messages SET item_id = $1 WHERE id = $2", &[&item, &id]).await?;
            } else {
                give(&tx, id, item).await?;
            }
            Some(("post.link", json!({"task": format!("item_{item}"), "own": own || was.is_none()})))
        }
    } else if named.contains(&item) {
        let r = tx.query_opt("SELECT ref FROM items WHERE id = $1", &[&item]).await?;
        let name = r.and_then(|r| r.get::<_, Option<String>>(0)).filter(|r| !r.is_empty());
        let say = format!("its words name {}: edit the post to drop it", name.as_deref().unwrap_or("it"));
        return Err(ApiError::new(409, "conflict", say));
    } else if Some(item) == was {
        tx.execute("UPDATE messages SET item_id = NULL WHERE id = $1", &[&id]).await?;
        Some(("post.unlink", json!({"task": format!("item_{item}")})))
    } else if given.contains(&item) {
        tx.execute("DELETE FROM post_tasks WHERE post_id = $1 AND item_id = $2", &[&id, &item]).await?;
        Some(("post.unlink", json!({"task": format!("item_{item}")})))
    } else {
        None
    };
    if let Some((action, detail)) = detail {
        tx.execute("UPDATE messages SET updated_at = $1 WHERE id = $2", &[&now(), &id]).await?;
        audit(&tx, &p, w.id, action, &format!("post_{id}"), Some(detail)).await?;
    }
    tx.commit().await?;
    let (mut posts, _) = render(&call, &w, &[id]).await?;
    let mut out = json!({"post": posts.remove(0)});
    if link {
        out["linked"] = linked(&call, &w, &[(&out, "pointman.v1.LinkPostResponse")]).await?;
        call.answer::<pointman_types::pb::LinkPostResponse>(out)
    } else {
        out["linked"] = linked(&call, &w, &[(&out, "pointman.v1.UnlinkPostResponse")]).await?;
        call.answer::<pointman_types::pb::UnlinkPostResponse>(out)
    }
}

/// LinkPost: give a post you can see a task, its own when it has none or with `own` (post_tasks.py `link`).
pub async fn link_post(call: Call, given: Value) -> Result<Value, ApiError> {
    relink(call, given, true).await
}

/// UnlinkPost: take a task off a post you can see, its own or another; not one its words name (post_tasks.py `unlink`).
pub async fn unlink_post(call: Call, given: Value) -> Result<Value, ApiError> {
    relink(call, given, false).await
}
