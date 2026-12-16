//! InboxService.ListUnreadMentions and ReadStateService's three writes (attention_service.proto) as Python's core
//! answers them: typed/attention.py over v1/conversations.py `channel_mentions`, `inbox_seen`,
//! `update_thread_read_state` and `update_channel_read_state`. The writes hold Python's writer lock (`Call::write`);
//! the events they make are their tables' triggers', the same for either core.

use serde_json::{json, Value};

use crate::attention::inbox_sql;
use crate::channels::{channel_row, channel_rules, post_row, post_rules};
use crate::error::ApiError;
use crate::workspace::{decode, invalid, rules};
use crate::Call;

/// board.py UNREAD_MENTION's posts in one channel, with `$1` the member: one in the channel itself past what they've
/// read of it, a reply past what they've read of its thread; oldest first.
const UNREAD_MENTIONS: &str = "SELECT r.id, r.in_thread FROM mentions x JOIN messages r ON r.id = x.message_id
    LEFT JOIN channel_members rm ON rm.member_id = $1 AND rm.channel_id = r.channel_id
    LEFT JOIN thread_follows rf ON rf.member_id = $1 AND rf.post_id = r.in_thread
    WHERE x.member_id = $1 AND r.deleted = 0
      AND r.id > CASE WHEN r.in_thread IS NULL OR r.also_in_channel THEN COALESCE(rm.last_read, 0)
                      ELSE COALESCE(rf.last_read_id, 0) END
      AND r.channel_id = $2 AND ($3::bigint IS NULL OR r.id > $3)
    ORDER BY r.id LIMIT $4";

/// ListUnreadMentions: your unread posts that @mention you in a channel, oldest first, the ones its `mentions` counts;
/// 50 a page unless given (1 to 200), the next after `cur_<post>`.
pub async fn list_unread_mentions(call: Call, given: Value) -> Result<Value, ApiError> {
    let req: pointman_types::pb::ListUnreadMentionsRequest = call.parse(given)?;
    let mut found = vec![];
    rules(&mut found, "workspace", &req.workspace);
    channel_rules(&mut found, "channel", &req.channel);
    invalid(found)?;
    let w = call.workspace(&req.workspace).await?;
    let limit = req.page.limit.unwrap_or(50);
    if !(1..=200).contains(&limit) {
        return Err(ApiError::new(422, "invalid_request", "page.limit: 1 to 200"));
    }
    let ch = channel_row(&call, &w, &req.channel.id).await?;
    // conversations.py `cursor`: cur_ and digits, as Python's isdigit() and int() read them
    let after = match req.page.after.as_deref() {
        None => None,
        Some(a) => match a.split_once('_') {
            Some(("cur", n)) if !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) => {
                Some(n.parse::<i64>().map_err(|_| ApiError::to_python("unread mentions: a cursor past 64 bits"))?)
            }
            Some(("cur", n)) if !n.is_empty() && n.chars().all(char::is_numeric) => {
                return Err(ApiError::to_python("unread mentions: a cursor's digits past ASCII"));
            }
            _ => return Err(ApiError::bad("after: pass the `next` of the page before")),
        },
    };
    let rows = call.db.query(UNREAD_MENTIONS, &[&call.p.member_id, &ch, &after, &(i64::from(limit) + 1)]).await?;
    let more = rows.len() > limit as usize;
    let rows = &rows[..rows.len().min(limit as usize)];
    let mentions: Vec<Value> = rows
        .iter()
        .map(|r| {
            let mut m = json!({"post": {"id": format!("post_{}", r.get::<_, i64>(0))},
                               "channel": {"id": req.channel.id}});
            if let Some(t) = r.get::<_, Option<i64>>(1) {
                m["inThread"] = json!({"id": format!("post_{t}")});
            }
            m
        })
        .collect();
    let mut out = json!({"unreadMentions": mentions});
    if let (true, Some(last)) = (more, rows.last()) {
        out["page"] = json!({"next": format!("cur_{}", last.get::<_, i64>(0))});
    }
    call.answer::<pointman_types::pb::ListUnreadMentionsResponse>(out)
}

/// UpdateInboxReadState: you've seen your inbox up to this post (board.py `advance_inbox`: it only moves on), and how
/// many are still past it, in every workspace.
pub async fn update_inbox_read_state(call: Call, given: Value) -> Result<Value, ApiError> {
    let set = given.get("through").is_some();
    let req: pointman_types::pb::UpdateInboxReadStateRequest = call.parse(given)?;
    let mut found = vec![];
    rules(&mut found, "workspace", &req.workspace);
    if set {
        post_rules(&mut found, "through", &req.through);
    } else {
        found.push(("through".into(), "value is required".into()));
    }
    invalid(found)?;
    call.workspace(&req.workspace).await?;
    let through = decode("post", "post", &req.through.id)?;
    let me = call.p.member_id;
    call.mark("UPDATE members SET inbox_cursor = GREATEST(inbox_cursor, $1::bigint) WHERE id = $2", &[&through, &me])
        .await?;
    let seen = "(SELECT inbox_cursor FROM members WHERE id = $1)";
    let counted = call.db.query_one(&inbox_sql(&format!("COUNT(*), {seen}"), seen, ""), &[&me]).await?;
    let (unread, cursor): (i64, Option<i64>) = (counted.get(0), counted.get(1));
    let mut state = json!({"unread": unread});
    if let Some(n) = cursor.filter(|n| *n != 0) {
        state["through"] = json!({"id": format!("post_{n}")});
    }
    call.answer::<pointman_types::pb::UpdateInboxReadStateResponse>(json!({"readState": state}))
}

/// UpdateThreadReadState: a post's thread read up to a reply, or all of it (replies.py `read`), when you follow it.
pub async fn update_thread_read_state(call: Call, given: Value) -> Result<Value, ApiError> {
    let req: pointman_types::pb::UpdateThreadReadStateRequest = call.parse(given)?;
    let mut found = vec![];
    rules(&mut found, "workspace", &req.workspace);
    post_rules(&mut found, "post", &req.post);
    if let Some(t) = req.through.as_option() {
        post_rules(&mut found, "through", t);
    }
    invalid(found)?;
    let w = call.workspace(&req.workspace).await?;
    let (_, _, first) = post_row(&call, &w, &req.post.id).await?;
    let through = match req.through.as_option().filter(|t| !t.id.is_empty()) {
        Some(t) => decode("post", "post", &t.id)?,
        None => {
            let sql = "SELECT COALESCE(last_reply_id, id) FROM messages WHERE id = $1";
            call.db.query_opt(sql, &[&first]).await?.map_or(first, |r| r.get(0))
        }
    };
    let me = call.p.member_id;
    call.mark(
        "UPDATE thread_follows SET last_read_id = GREATEST(COALESCE(last_read_id, 0), $1::bigint) \
         WHERE member_id = $2 AND post_id = $3",
        &[&through, &me, &first],
    )
    .await?;
    call.answer::<pointman_types::pb::UpdateThreadReadStateResponse>(json!({}))
}

/// UpdateChannelReadState: a channel's posts read up to a post, or all of them (board.py `read_channel`), when you're
/// in it; with `threads` (and no post), every thread of it you follow too, to its newest reply, in the same statement.
pub async fn update_channel_read_state(call: Call, given: Value) -> Result<Value, ApiError> {
    let req: pointman_types::pb::UpdateChannelReadStateRequest = call.parse(given)?;
    let mut found = vec![];
    rules(&mut found, "workspace", &req.workspace);
    channel_rules(&mut found, "channel", &req.channel);
    if let Some(t) = req.read_through.as_option() {
        post_rules(&mut found, "read_through", t);
    }
    invalid(found)?;
    let w = call.workspace(&req.workspace).await?;
    let ch = channel_row(&call, &w, &req.channel.id).await?;
    let (through, threads) = match req.read_through.as_option().filter(|t| !t.id.is_empty()) {
        Some(t) => (decode("post", "post", &t.id)?, false),
        None => {
            let sql = "SELECT COALESCE(last_post_id, 0) FROM channels WHERE id = $1";
            (call.db.query_one(sql, &[&ch]).await?.get(0), req.threads == Some(true))
        }
    };
    let me = call.p.member_id;
    let read = "UPDATE channel_members SET last_read = GREATEST(last_read, $1::bigint) WHERE channel_id = $2 AND member_id = $3";
    let sql = match threads {
        true => format!(
            "WITH read AS ({read}) UPDATE thread_follows f SET last_read_id = COALESCE(m.last_reply_id, m.id) \
             FROM messages m WHERE m.id = f.post_id AND m.channel_id = $2 AND f.member_id = $3 \
             AND COALESCE(f.last_read_id, 0) < COALESCE(m.last_reply_id, m.id)"
        ),
        false => read.to_string(),
    };
    call.mark(&sql, &[&through, &ch, &me]).await?;
    call.answer::<pointman_types::pb::UpdateChannelReadStateResponse>(json!({}))
}
