//! PostService's and PostPinService's reads (typed/posts.py, typed/pins.py over v1/conversations.py and v1/pins.py):
//! one post, a channel's or a thread's posts a page at a time, and your pinned posts. The posts are drawn by posts.rs.
//! A task's posts are Python's (v1/items.py `item_posts`) until items move.

use std::collections::HashMap;
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{json, Value};

use crate::engage::visible;
use crate::error::ApiError;
use crate::linked::linked;
use crate::posts::render;
use crate::today::excerpt;
use crate::workspace::{decode, invalid, not_found, pattern, rules, Workspace};
use crate::{stamp, Call};
use pointman_types::pb::list_posts_request::Where;

static POST_ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^post_[1-9][0-9]*$").unwrap());
static CHANNEL_ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^ch_[1-9][0-9]*$").unwrap());

/// A post the caller may read in `w` (conversations.py `post_row`): (its id, its thread's first post), else 404.
pub(crate) async fn post_row(call: &Call, w: &Workspace, post: &str) -> Result<(i64, i64), ApiError> {
    let n = decode("post", "post", post)?;
    let row = call
        .db
        .query_opt("SELECT channel_id, in_thread FROM messages WHERE id = $1 AND deleted = 0", &[&n])
        .await?
        .ok_or_else(|| not_found("post"))?;
    visible(call, w, &format!("ch_{}", row.get::<_, i64>(0))).await?;
    Ok((n, row.get::<_, Option<i64>>(1).filter(|t| *t != 0).unwrap_or(n)))
}

/// GetPost: one post by its id, with what's around it.
pub async fn get_post(call: Call, given: Value) -> Result<Value, ApiError> {
    let req: pointman_types::pb::GetPostRequest = call.parse(given)?;
    let mut found = vec![];
    rules(&mut found, "workspace", &req.workspace);
    if let Some(p) = req.post.as_option() {
        pattern(&mut found, "post.id", &p.id, &POST_ID);
    }
    invalid(found)?;
    let w = call.workspace(&req.workspace).await?;
    let (id, _) = post_row(&call, &w, req.post.as_option().map_or("", |p| p.id.as_str())).await?;
    let (mut posts, mut activity) = render(&call, &w, &[id]).await?;
    let mut out = json!({"post": posts.remove(0), "activity": activity.remove(0)});
    out["linked"] = linked(&call, &w, &[(&out, "pointman.v1.GetPostResponse")]).await?;
    call.answer::<pointman_types::pb::GetPostResponse>(out)
}

/// ListPosts: a channel's own posts (and replies shown in it), or a thread's, oldest first after `after`, or newest
/// first before it (conversations.py `posts_page`).
pub async fn list_posts(call: Call, given: Value) -> Result<Value, ApiError> {
    let req: pointman_types::pb::ListPostsRequest = call.parse(given)?;
    let mut found = vec![];
    rules(&mut found, "workspace", &req.workspace);
    match &req.r#where {
        None => found.push(("where".into(), "exactly one field is required in oneof".into())),
        Some(Where::Channel(c)) => pattern(&mut found, "channel.id", &c.id, &CHANNEL_ID),
        Some(Where::InThread(p)) => pattern(&mut found, "in_thread.id", &p.id, &POST_ID),
        Some(Where::Task(_)) => return Err(ApiError::to_python("a task's posts")),
    }
    invalid(found)?;
    let w = call.workspace(&req.workspace).await?;
    let limit = req.page.limit.unwrap_or(50);
    if !(1..=200).contains(&limit) {
        return Err(ApiError::new(422, "invalid_request", "page.limit: 1 to 200"));
    }
    if req.elsewhere {
        return Err(ApiError::new(422, "invalid_request", "elsewhere: a task's posts, not a channel's"));
    }
    let (cond, at) = match &req.r#where {
        Some(Where::InThread(p)) => ("(id = $1 OR in_thread = $1)", post_row(&call, &w, &p.id).await?.1),
        Some(Where::Channel(c)) => {
            ("channel_id = $1 AND (in_thread IS NULL OR also_in_channel)", visible(&call, &w, &c.id).await?)
        }
        _ => unreachable!(),
    };
    let after = match req.page.after.as_deref().filter(|a| !a.is_empty()) {
        Some(a) => Some(decode("post", "post", a)?),
        None => None,
    };
    let newest = req.order.is_some_and(|o| o.to_i32() == 2);
    let (from, order) =
        if newest { ("($2::bigint IS NULL OR id < $2)", "DESC") } else { ("id > COALESCE($2::bigint, 0)", "") };
    let sql = format!("SELECT id FROM messages WHERE {cond} AND deleted = 0 AND {from} ORDER BY id {order} LIMIT $3");
    // newest: `post_0` pages from the newest, as Python's `if before` reads it
    let after = if newest { after.filter(|n| *n != 0) } else { after };
    let rows = call.db.query(&sql, &[&at, &after, &(i64::from(limit) + 1)]).await?;
    let mut ids: Vec<i64> = rows.iter().map(|r| r.get(0)).collect();
    let more = ids.len() > limit as usize;
    ids.truncate(limit as usize);
    let (posts, activity) = render(&call, &w, &ids).await?;
    let mut out = json!({"posts": posts, "activity": activity});
    out["linked"] = linked(&call, &w, &[(&out, "pointman.v1.ListPostsResponse")]).await?;
    if more {
        out["page"] = json!({"next": format!("post_{}", ids[ids.len() - 1])});
    }
    call.answer::<pointman_types::pb::ListPostsResponse>(out)
}

/// ListPostPins: your pins here that you can see, the newest pin first; a post deleted since stays, missing
/// (post_pins.py `mine` and `out`).
pub async fn list_post_pins(call: Call, given: Value) -> Result<Value, ApiError> {
    let req: pointman_types::pb::ListPostPinsRequest = call.parse(given)?;
    let mut found = vec![];
    rules(&mut found, "workspace", &req.workspace);
    invalid(found)?;
    let w = call.workspace(&req.workspace).await?;
    let limit = req.page.limit.unwrap_or(50);
    if !(1..=200).contains(&limit) {
        return Err(ApiError::new(422, "invalid_request", "page.limit: 1 to 200"));
    }
    let before = match req.page.after.as_deref().filter(|a| !a.is_empty()) {
        Some(a) => Some(decode("pin", "pin", a)?),
        None => None,
    };
    let sql = format!("{PINS_SEEN} AND ($3::bigint IS NULL OR p.id < $3) ORDER BY p.id DESC LIMIT $4");
    let mut rows = call.db.query(&sql, &[&call.p.member_id, &w.id, &before, &(i64::from(limit) + 1)]).await?;
    let more = rows.len() > limit as usize;
    rows.truncate(limit as usize);
    let pins = pins_out(&call, &rows).await?;
    let mut out = json!({"postPins": pins});
    out["linked"] = linked(&call, &w, &[(&out, "pointman.v1.ListPostPinsResponse")]).await?;
    if more {
        out["page"] = json!({"next": format!("pin_{}", rows[rows.len() - 1].get::<_, i64>(0))});
    }
    call.answer::<pointman_types::pb::ListPostPinsResponse>(out)
}

/// Your pins in workspace `$2` that you (`$1`) can see, a deleted post's too (post_pins.py `SEEN`).
pub(crate) const PINS_SEEN: &str =
    "SELECT p.id, p.post_id, p.with_thread, p.pinned_at, m.author_id, m.body, m.deleted, m.channel_id, m.in_thread, \
            m.created_at, m.reply_count, m.last_reply_at \
     FROM post_pins p JOIN messages m ON m.id = p.post_id JOIN channels ch ON ch.id = m.channel_id \
     WHERE p.member_id = $1 AND p.workspace_id = $2 AND ch.workspace_id = p.workspace_id \
       AND (ch.kind = 'channel' OR ch.id IN (SELECT channel_id FROM channel_members WHERE member_id = p.member_id))";

/// PINS_SEEN's rows as PostPins (post_pins.py `out`): `activeAt` and `unread` are their threads' (replies.threads).
pub(crate) async fn pins_out(call: &Call, rows: &[tokio_postgres::Row]) -> Result<Vec<Value>, ApiError> {
    let me = call.p.member_id;
    // each live post's thread: its replies by others past where you've read it (replies.threads)
    let threads: Vec<i64> =
        rows.iter().filter(|r| r.get::<_, i32>(6) == 0 && r.get::<_, i64>(10) != 0).map(|r| r.get(1)).collect();
    let unread: HashMap<i64, i64> = call
        .db
        .query(
            "SELECT s.in_thread, COUNT(*) FROM messages s \
             LEFT JOIN thread_follows f ON f.post_id = s.in_thread AND f.member_id = $1 \
             WHERE s.in_thread = ANY($2) AND s.deleted = 0 AND s.author_id != $1 \
             AND s.id > COALESCE(f.last_read_id, 0) GROUP BY s.in_thread",
            &[&me, &threads],
        )
        .await?
        .iter()
        .map(|r| (r.get(0), r.get(1)))
        .collect();
    let mut pins = vec![];
    for r in rows {
        let (post, deleted, created): (i64, bool, f64) = (r.get(1), r.get::<_, i32>(6) != 0, r.get(9));
        let words = if deleted { String::new() } else { excerpt(r.get::<_, Option<&str>>(5).unwrap_or("")) };
        // its thread's last reply, else when it was posted
        let active = threads.contains(&post).then(|| r.get::<_, Option<f64>>(11)).flatten().unwrap_or(created);
        let mut pin = json!({"post": {"id": format!("post_{post}")},
                             "channel": {"id": format!("ch_{}", r.get::<_, i64>(7))},
                             "withThread": r.get::<_, bool>(2), "pinnedAt": stamp(r.get(3)),
                             "author": {"id": format!("mem_{}", r.get::<_, i64>(4))}, "excerpt": words,
                             "missing": deleted, "activeAt": stamp(active),
                             "unread": unread.get(&post).copied().unwrap_or(0)});
        if let Some(t) = r.get::<_, Option<i64>>(8).filter(|t| *t != 0) {
            pin["inThread"] = json!({"id": format!("post_{t}")});
        }
        pins.push(pin);
    }
    Ok(pins)
}
