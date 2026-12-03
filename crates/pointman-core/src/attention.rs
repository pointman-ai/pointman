//! InboxService's ListInbox (attention_service.proto) as Python's core answers it: typed/attention.py over
//! v1/conversations.py `list_inbox`. It lists posts, rendered as posts.rs renders them, with what's around them and
//! what they link. It only reads.

use serde_json::{json, Value};

use crate::error::ApiError;
use crate::linked::linked;
use crate::posts::render;
use crate::workspace::{decode, invalid, rules};
use crate::Call;

/// What's for a member (board.INBOX_RULES), by rank, with `$1` the member and `{c}` the cursor: the first rule that
/// has a post is why it's there.
const INBOX_RULES: [(&str, &str); 6] = [
    (
        "job",
        "SELECT j.id FROM messages j WHERE j.id > {c} AND j.author_id = $1 \
             AND (j.meta::jsonb #> '{job,for}') IS NOT NULL \
             AND (j.meta::jsonb -> 'job') @> jsonb_build_object('for', CAST($1 AS BIGINT))",
    ),
    (
        "needs",
        "SELECT n.id FROM messages n WHERE n.id > {c} AND (n.meta::jsonb #>> '{needs}') IS NOT NULL \
               AND (n.meta::jsonb -> 'needs') @> jsonb_build_array(CAST($1 AS BIGINT)) \
               UNION SELECT n.id FROM messages n WHERE n.id > {c} AND (n.meta::jsonb #> '{decision,for}') IS NOT NULL \
               AND (n.meta::jsonb #> '{decision,for}') @> jsonb_build_array(CAST($1 AS BIGINT))",
    ),
    ("mention", "SELECT x.message_id AS id FROM mentions x WHERE x.member_id = $1 AND x.message_id > {c}"),
    (
        "dm",
        "SELECT d.id FROM channel_members cm JOIN channels dc ON dc.id = cm.channel_id AND dc.kind = 'dm' \
            JOIN messages d ON d.channel_id = dc.id AND d.id > {c} WHERE cm.member_id = $1",
    ),
    (
        "reply",
        "SELECT r.id FROM messages mine JOIN messages r ON r.reply_to = mine.id AND r.id > {c} \
               WHERE mine.author_id = $1",
    ),
    (
        "thread",
        "SELECT s.id FROM thread_follows f JOIN messages s ON s.in_thread = f.post_id AND s.id > {c} \
                AND s.created_at >= f.followed_at WHERE f.member_id = $1",
    ),
];

/// The reasons an inbox post notifies its member (alerts.py POSTS).
const ALERTS: [&str; 3] = ["needs", "mention", "dm"];

/// board.py `_inbox_sql`: `what` over the inbox's posts past `cursor` (SQL), `more` its own conditions.
fn inbox_sql(what: &str, cursor: &str, more: &str) -> String {
    let hits: Vec<String> = INBOX_RULES
        .iter()
        .enumerate()
        .map(|(rank, (_, sql))| format!("SELECT id, {rank} AS rank FROM ({}) AS r{rank}", sql.replace("{c}", cursor)))
        .collect();
    format!(
        "WITH hits AS ({}), found AS (SELECT id, MIN(rank) AS rank FROM hits GROUP BY id) SELECT {what} \
         FROM found f JOIN messages m ON m.id = f.id JOIN channels c ON c.id = m.channel_id \
         WHERE m.id > {cursor} AND (m.author_id != $1 OR f.rank = 0) AND m.deleted = 0{more}",
        hits.join(" UNION ALL ")
    )
}

/// ListInbox: what's for you in the workspace, newest first, a page at a time, each saying why and whether it's past
/// where you've seen your inbox to; and how many are, in every workspace.
pub async fn list_inbox(call: Call, given: Value) -> Result<Value, ApiError> {
    let req: pointman_types::pb::ListInboxRequest = call.parse(given)?;
    let mut found = vec![];
    rules(&mut found, "workspace", &req.workspace);
    invalid(found)?;
    let w = call.workspace(&req.workspace).await?;
    let limit = req.page.limit.unwrap_or(50);
    if !(1..=200).contains(&limit) {
        return Err(ApiError::new(422, "invalid_request", "page.limit: 1 to 200"));
    }
    let before = match req.page.after.as_deref().filter(|a| !a.is_empty()) {
        Some(a) => Some(decode("post", "post", a)?),
        None => None,
    };
    // `since` as timings.when reads it: whole microseconds
    let posted = req.since.as_option().map(|t| (t.seconds * 1_000_000 + i64::from(t.nanos / 1000)) as f64 / 1e6);
    let me = call.p.member_id;
    let sql = inbox_sql(
        "m.id, f.rank",
        "0",
        " AND ($2::bigint IS NULL OR m.id < $2) AND c.workspace_id = $3 AND ($4::float8 IS NULL OR m.created_at >= $4) \
         ORDER BY m.id DESC LIMIT $5",
    );
    let rows = call.db.query(&sql, &[&me, &before, &w.id, &posted, &(i64::from(limit) + 1)]).await?;
    let seen = "(SELECT inbox_cursor FROM members WHERE id = $1)";
    let counted = call.db.query_one(&inbox_sql(&format!("COUNT(*), {seen}"), seen, ""), &[&me]).await?;
    let (unread, seen): (i64, i64) = (counted.get(0), counted.get(1));
    let more = rows.len() > limit as usize;
    let rows = &rows[..rows.len().min(limit as usize)];
    let ids: Vec<i64> = rows.iter().map(|r| r.get(0)).collect();
    let (posts, activity) = render(&call, &w, &ids).await?;
    let mut items = vec![];
    for (r, post) in rows.iter().zip(posts) {
        let why = INBOX_RULES[r.get::<_, i32>(1) as usize].0;
        let (word, alert) = (if why == "thread" { "FOLLOW".into() } else { why.to_uppercase() }, ALERTS.contains(&why));
        items.push(
            json!({"post": post, "why": format!("WHY_{word}"), "unread": r.get::<_, i64>(0) > seen, "alert": alert}),
        );
    }
    let mut out = json!({"items": items, "unread": unread, "activity": activity});
    if more {
        out["page"] = json!({"next": format!("post_{}", ids[ids.len() - 1])});
    }
    out["linked"] = linked(&call, &w, &[(&out, "pointman.v1.ListInboxResponse")]).await?;
    call.answer::<pointman_types::pb::ListInboxResponse>(out)
}
