//! Where a new post goes and what posting it changes beside its own rows (replies.py `place`, `on_reply`;
//! board.post after the rows; agentrank.on_post; engage.on_post; decisions.on_reply), each inside the caller's write
//! transaction, in Python's SQL. A reply that would settle a decision whose settling runs Python (`on_decided`: a
//! secret, an MCP server, a permission, a workflow) is found read-only before the write (`decision_python_only`), so
//! nothing here hands a call to Python once its write is open.

use std::sync::LazyLock;

use regex::Regex;
use serde_json::{json, Value};

use crate::error::ApiError;
use crate::extensions::truthy;
use crate::today::py_space;
use crate::{now, py, Call, Tx};

/// replies.Misplaced: where a post was asked to go can't be (v1 post_in's 422).
fn misplaced(why: String) -> ApiError {
    ApiError::new(422, "invalid_request", why)
}

/// replies.place: where a new post in `channel` goes, checked: (in_thread, reply_to, also_in_channel). in_thread: a
/// post whose thread it goes in (a reply's own id means the thread it's in); reply_to: the post it answers, in that
/// thread, or in the channel for a post in the channel.
pub async fn place(
    tx: &Tx<'_>,
    channel: i64,
    in_thread: Option<i64>,
    reply_to: Option<i64>,
    also: bool,
) -> Result<(Option<i64>, Option<i64>, bool), ApiError> {
    const ROW: &str = "SELECT id, channel_id, in_thread, deleted FROM messages WHERE id = $1";
    let mut thread = None;
    if let Some(t) = in_thread {
        let first = tx.query_opt(ROW, &[&t]).await?.filter(|r| r.get::<_, i64>(1) == channel);
        let Some(mut first) = first else {
            return Err(misplaced(format!("in_thread: post {t} isn't in this channel")));
        };
        if let Some(root) = first.get::<_, Option<i64>>(2) {
            first = tx.query_one(ROW, &[&root]).await?;
        }
        let id: i64 = first.get(0);
        if first.get::<_, i32>(3) != 0 {
            return Err(misplaced(format!("in_thread: post {id} was deleted")));
        }
        thread = Some(id);
    } else if also {
        return Err(misplaced("also_in_channel: only for a reply in a thread (in_thread)".into()));
    }
    if let Some(r) = reply_to {
        let target = tx.query_opt(ROW, &[&r]).await?.filter(|t| t.get::<_, i64>(1) == channel);
        let Some(target) = target else {
            return Err(misplaced(format!("reply_to: post {r} isn't in this channel")));
        };
        if target.get::<_, i32>(3) != 0 {
            return Err(misplaced(format!("reply_to: post {r} was deleted")));
        }
        let where_ = target.get::<_, Option<i64>>(2).or(thread.map(|_| target.get::<_, i64>(0)));
        if where_ != thread {
            let place = thread.map_or("the channel itself".into(), |t| format!("post {t}'s thread"));
            return Err(misplaced(format!("reply_to: post {r} isn't in {place}")));
        }
    }
    Ok((thread, reply_to, also))
}

/// board.thread_of: the first post of the thread `post` is in (itself, when it's a post in the channel).
pub async fn thread_of(tx: &Tx<'_>, post: i64) -> Result<i64, ApiError> {
    let row = tx.query_opt("SELECT COALESCE(in_thread, id) FROM messages WHERE id = $1", &[&post]).await?;
    row.map(|r| r.get(0)).ok_or_else(|| ApiError::bad(format!("no post post_{post}")))
}

/// replies.follow: they follow `post`'s thread (once: a follow keeps its first reason and when it began), read up to
/// `read_to` (else up to its first post, so all of it is new to them).
async fn follow(
    tx: &Tx<'_>,
    member: i64,
    post: i64,
    reason: &str,
    at: f64,
    read_to: Option<i64>,
) -> Result<(), ApiError> {
    let read = read_to.filter(|&r| r != 0).unwrap_or(post);
    tx.execute(
        "INSERT INTO thread_follows (member_id, post_id, last_read_id, followed_at, reason) \
         VALUES ($1, $2, $3, $4, $5) \
         ON CONFLICT (member_id, post_id) DO UPDATE SET last_read_id = \
             GREATEST(COALESCE(thread_follows.last_read_id, 0), excluded.last_read_id)",
        &[&member, &post, &read, &at, &reason],
    )
    .await?;
    Ok(())
}

/// replies.on_reply: `reply` went into `post`'s thread: the first post's count and newest reply, and who follows it
/// now: the first post's author when this starts it, the author (read up to here), and whoever it @mentions. Anyone
/// else's done goes, since something new has come.
pub async fn on_reply(
    tx: &Tx<'_>,
    reply: i64,
    post: i64,
    author: i64,
    at: f64,
    mentioned: &[i64],
) -> Result<(), ApiError> {
    let row = tx
        .query_one(
            "UPDATE messages SET reply_count = reply_count + 1, last_reply_at = $1, last_reply_id = $2 \
             WHERE id = $3 RETURNING author_id, reply_count",
            &[&at, &reply, &post],
        )
        .await?;
    let (starter, count): (i64, i64) = (row.get(0), row.get(1));
    if count == 1 && starter != author {
        follow(tx, starter, post, "started", at, None).await?;
    }
    let reason = if starter == author { "started" } else { "replied" };
    follow(tx, author, post, reason, at, Some(reply)).await?;
    let mut others: Vec<i64> = mentioned.iter().copied().filter(|&m| m != author).collect();
    others.sort_unstable();
    others.dedup();
    for m in others {
        follow(tx, m, post, "mentioned", at, None).await?;
    }
    tx.execute(
        "UPDATE thread_follows SET done_at = NULL WHERE post_id = $1 AND member_id != $2 AND done_at IS NOT NULL",
        &[&post, &author],
    )
    .await?;
    Ok(())
}

/// board.may_post_in: a channel is open to its workspace; a DM only to its members.
pub async fn may_post_in(tx: &Tx<'_>, channel: i64, member: i64) -> Result<bool, ApiError> {
    let kind = tx.query_opt("SELECT kind FROM channels WHERE id = $1", &[&channel]).await?;
    let kind: String = kind.ok_or_else(|| ApiError::bad(format!("no channel ch_{channel}")))?.get(0);
    if kind != "dm" {
        return Ok(true);
    }
    let sql = "SELECT 1 FROM channel_members WHERE channel_id = $1 AND member_id = $2";
    Ok(tx.query_opt(sql, &[&channel, &member]).await?.is_some())
}

/// board.post after the post's rows, in its order (replies.on_reply and decisions.on_reply are the caller's, in
/// Python's place): posting puts its author in the channel (not in a DM, nor a robot: it posts everywhere), the
/// channel's newest post and count, the author's read of it (a reply's is in its thread: on_reply), when they were
/// last seen, who mentions and answers whom (agentrank), and a visit of theirs to the channel marked posted (engage).
#[allow(clippy::too_many_arguments)]
pub async fn after_post(
    tx: &Tx<'_>,
    mid: i64,
    channel: i64,
    author: i64,
    in_thread: Option<i64>,
    also: bool,
    dm: bool,
    robot: bool,
) -> Result<(), ApiError> {
    if !dm && !robot {
        join(tx, channel, author).await?;
    }
    let at: f64 = tx.query_one("SELECT created_at FROM messages WHERE id = $1", &[&mid]).await?.get(0);
    tx.execute(
        "UPDATE channels SET last_post_id = $1, last_post_at = $2, \
             post_count = post_count + CASE WHEN CAST($3 AS BIGINT) IS NULL THEN 1 ELSE 0 END \
         WHERE id = $4",
        &[&mid, &at, &in_thread, &channel],
    )
    .await?;
    if in_thread.is_none() || also {
        tx.execute(
            "UPDATE channel_members SET last_read = GREATEST(last_read, CAST($1 AS BIGINT)) \
             WHERE channel_id = $2 AND member_id = $3",
            &[&mid, &channel, &author],
        )
        .await?;
    }
    tx.execute("UPDATE members SET last_seen = $1 WHERE id = $2", &[&now(), &author]).await?;
    agentrank(tx, mid).await?;
    tx.execute(
        "UPDATE engagement SET posted = 1 WHERE member_id = $1 AND subject_kind = 'channel' \
         AND subject_id = $2 AND closed_at IS NULL AND posted = 0 AND opened_at > $3",
        &[&author, &channel, &(now() - STILL_OPEN)],
    )
    .await?;
    Ok(())
}

/// engage.STILL_OPEN: a visit open longer than this is the janitor's, not a post's.
const STILL_OPEN: f64 = 6.0 * 3600.0;

/// board.join: they're in the channel from now (again, if they'd left), what's there already read.
async fn join(tx: &Tx<'_>, channel: i64, member: i64) -> Result<(), ApiError> {
    tx.execute(
        "INSERT INTO channel_members (channel_id, member_id, joined_at, last_read) \
         VALUES ($1, $2, $3, COALESCE((SELECT last_post_id FROM channels WHERE id = $1), 0)) \
         ON CONFLICT (channel_id, member_id) DO UPDATE SET left_at = NULL, \
             joined_at = CASE WHEN channel_members.left_at IS NULL THEN channel_members.joined_at \
                              ELSE excluded.joined_at END, \
             last_read = GREATEST(channel_members.last_read, excluded.last_read) \
         WHERE channel_members.left_at IS NOT NULL",
        &[&channel, &member, &now()],
    )
    .await?;
    Ok(())
}

/// agentrank.LEFT_OUT: who makes no edges and gets none (robots, @board, the machines' daemons).
const LEFT_OUT: &str =
    "SELECT id FROM members WHERE kind = 'robot' OR handle = 'board' OR LOWER(name) LIKE 'board @%' \
                        OR id IN (SELECT member_id FROM tokens WHERE role = 'daemon')";
/// agentrank.HALF_LIFE["edge"] (rank.py), seconds.
const EDGE_HALF_LIFE: i64 = 14 * 86400;

/// agentrank.on_post: a new post's edges, in its channel's workspace: its author → each member it mentions, and the
/// channel's previous poster → its author.
async fn agentrank(tx: &Tx<'_>, mid: i64) -> Result<(), ApiError> {
    let counted = format!("m.deleted = 0 AND m.kind IN ('message', 'chart') AND m.author_id NOT IN ({LEFT_OUT})");
    let sql = format!(
        "SELECT m.author_id, m.channel_id, m.created_at, c.workspace_id FROM messages m \
         JOIN channels c ON c.id = m.channel_id WHERE m.id = $1 AND {counted}"
    );
    let Some(m) = tx.query_opt(&sql, &[&mid]).await? else {
        return Ok(());
    };
    let (author, channel, at, ws): (i64, i64, f64, i64) = (m.get(0), m.get(1), m.get(2), m.get(3));
    let sql = format!("SELECT member_id FROM mentions WHERE message_id = $1 AND member_id NOT IN ({LEFT_OUT})");
    let dsts: Vec<i64> = tx.query(&sql, &[&mid]).await?.iter().map(|r| r.get(0)).collect();
    let sql = format!(
        "SELECT m.author_id FROM messages m WHERE m.channel_id = $1 AND m.id < $2 AND {counted} \
         ORDER BY m.id DESC LIMIT 1"
    );
    let prev: Option<i64> = tx.query_opt(&sql, &[&channel, &mid]).await?.map(|r| r.get(0));
    let mut rows: Vec<(i64, i64, &str)> =
        dsts.into_iter().filter(|&d| d != author).map(|d| (author, d, "mention")).collect();
    if let Some(p) = prev.filter(|&p| p != author) {
        rows.push((p, author, "follows"));
    }
    let upsert = format!(
        "INSERT INTO agent_edges (workspace_id, src_member_id, dst_member_id, kind, weight, updated_at) \
         VALUES ($1, $2, $3, $4, 1, $5) \
         ON CONFLICT (workspace_id, src_member_id, dst_member_id, kind) DO UPDATE \
         SET weight = agent_edges.weight * power(2, -(excluded.updated_at - agent_edges.updated_at) / {EDGE_HALF_LIFE}) + 1, \
             updated_at = excluded.updated_at"
    );
    for (src, dst, kind) in rows {
        tx.execute(&upsert, &[&ws, &src, &dst, &kind, &at]).await?;
    }
    Ok(())
}

// ------------------------------------------------------------------------------------------ decisions.on_reply

/// The keys of an ask for one thing (decisions.subject) and those `on_decided` reads (mcp_access, secret_requests,
/// workflow_runs): a decision with any of them runs Python when it's settled.
const SUBJECTS: [&str; 5] = ["secret_access", "access", "permission", "workflow_ask", "workflow_enable"];

/// decisions.open_in_channel: the open decisions in a channel before a post (`before`: none, every one so far).
async fn open_decisions<C: deadpool_postgres::GenericClient>(
    db: &crate::Timed<C>,
    channel: i64,
    before: Option<i64>,
) -> Result<Vec<(i64, Option<String>)>, ApiError> {
    let rows = db
        .query(
            "SELECT id, meta FROM messages WHERE channel_id = $1 AND ($2::bigint IS NULL OR id < $2) \
             AND deleted = 0 AND (meta::jsonb #>> '{decision,status}') = 'open' ORDER BY id",
            &[&channel, &before],
        )
        .await?;
    Ok(rows.iter().map(|r| (r.get(0), r.get(1))).collect())
}

/// The option of decision `meta`'s that a post by `author` saying `body` settles: one it's for, naming an option.
fn settles(meta: &Value, author: i64, body: &str) -> Option<usize> {
    let d = meta.get("decision").filter(|d| truthy(d))?;
    let for_ = d.get("for").and_then(Value::as_array)?;
    if !for_.iter().any(|f| f.as_i64() == Some(author)) {
        return None;
    }
    let options: Vec<String> = match d.get("options") {
        Some(Value::Array(o)) => o.iter().map(|o| o.as_str().map_or_else(|| o.to_string(), str::to_string)).collect(),
        _ => vec![],
    };
    option_named(&options, body)
}

/// Why settling decision `id` (its `meta`) runs Python (`on_decided`): an ask for one thing, or a workflow run waiting
/// on it; None for a plain decision.
pub(crate) async fn python_settles<C: deadpool_postgres::GenericClient>(
    db: &crate::Timed<C>,
    id: i64,
    meta: &Value,
) -> Result<Option<&'static str>, ApiError> {
    if SUBJECTS.iter().any(|k| meta.get(k).is_some_and(truthy)) {
        return Ok(Some("a reply settling a decision for a secret, an MCP server, a permission or a workflow"));
    }
    if db.query_opt("SELECT 1 FROM workflow_waits WHERE ask = $1 LIMIT 1", &[&id]).await?.is_some() {
        return Ok(Some("a reply settling a decision a workflow run waits on"));
    }
    Ok(None)
}

/// Read-only, before the write: why a reply by `author` saying `body` in `channel` is Python's to post, because it
/// settles a decision whose settling runs Python (decisions.settle's `on_decided`: a secret, an MCP server, a
/// permission, a workflow); None when it settles only plain decisions or none. A reply in a thread settles decisions
/// anywhere in its channel, as Python's does, so `in_thread` doesn't narrow it. A post whose meta is an answer or a
/// decision settles nothing (decisions.on_reply): CreatePost's words and files carry neither.
pub async fn decision_python_only(
    call: &Call,
    channel: i64,
    _in_thread: Option<i64>,
    author: i64,
    body: &str,
) -> Result<Option<&'static str>, ApiError> {
    for (id, meta) in open_decisions(&call.db, channel, None).await? {
        let Ok(meta) = meta.as_deref().map_or(Ok(json!({})), serde_json::from_str::<Value>) else {
            return Ok(Some("a decision's meta serde can't read"));
        };
        if settles(&meta, author, body).is_none() {
            continue;
        }
        if let Some(why) = python_settles(&call.db, id, &meta).await? {
            return Ok(Some(why));
        }
    }
    Ok(None)
}

/// decisions.on_reply for plain decisions: post `mid`, naming an option of an open decision before it that it's for,
/// settles it (how "reply"). Under the lock it checks again what `decision_python_only` checked before the write: a
/// decision whose settling runs Python that came in between gives `Some(why)` with nothing written, for the caller to
/// hand the call over (`tx.hand_over`), as Python would settle it. Only for a post of kind "message" (board.post's
/// rule: the caller's).
pub async fn decide_on_reply(tx: &Tx<'_>, mid: i64) -> Result<Option<&'static str>, ApiError> {
    let r = tx.query_one("SELECT channel_id, author_id, body, meta FROM messages WHERE id = $1", &[&mid]).await?;
    let (channel, author, body, meta): (i64, i64, String, Option<String>) = (r.get(0), r.get(1), r.get(2), r.get(3));
    let own: Value = meta.as_deref().and_then(|m| serde_json::from_str(m).ok()).unwrap_or(json!({}));
    if own.get("answer").is_some_and(truthy) || own.get("decision").is_some_and(truthy) {
        return Ok(None);
    }
    let mut settling = vec![];
    for (id, meta) in open_decisions(tx, channel, Some(mid)).await? {
        let Ok(meta) = meta.as_deref().map_or(Ok(json!({})), serde_json::from_str::<Value>) else {
            return Ok(Some("a decision's meta serde can't read"));
        };
        let Some(n) = settles(&meta, author, &body) else {
            continue;
        };
        if let Some(why) = python_settles(tx, id, &meta).await? {
            return Ok(Some(why));
        }
        settling.push((id, meta, n));
    }
    if settling.is_empty() {
        return Ok(None);
    }
    let handle: String = tx.query_one("SELECT handle FROM members WHERE id = $1", &[&author]).await?.get(0);
    for (id, mut meta, n) in settling {
        let d = &mut meta["decision"];
        let text = d["options"][n - 1].as_str().map_or_else(|| d["options"][n - 1].to_string(), str::to_string);
        let at = now();
        d["status"] = json!("settled");
        d["answer"] = json!({"member_id": author, "handle": handle, "choice": n, "text": text, "at": at,
                             "message_id": mid, "how": "reply"});
        tx.execute(
            "UPDATE messages SET meta = $1, updated_at = $2 WHERE id = $3",
            &[&py::dumps(&meta, true), &at, &id],
        )
        .await?;
    }
    Ok(None)
}

/// board.ANY_SCHEME's links, and the web's (decisions._URL): left out of a reply before it's read for an option.
static URL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"https?://\S+|(?:pointman|messageboard|dailies)://\S+").unwrap());
static MENTIONS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(?:@[\w.-]+[\s,:]*)+").unwrap());
static NAMED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?:option\s*([1-4])\b|#([1-4])\b|([1-4])[.):](?:\s|$)|([1-4])$)").unwrap());

/// decisions.option_named: the option (from 1) a reply names at its start: "option 2", "#2", "2.", "2" alone, or its
/// label.
fn option_named(options: &[String], body: &str) -> Option<usize> {
    let t = URL.replace_all(body, " ");
    let t = t.split(py_space).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ").to_lowercase();
    let t = MENTIONS.replace(&t, "");
    let t = t.trim_matches(py_space);
    if let Some(c) = NAMED.captures(t) {
        let n: usize = c.iter().skip(1).flatten().next()?.as_str().parse().ok()?;
        return (n <= options.len()).then_some(n);
    }
    for (i, o) in options.iter().enumerate() {
        let label = o.to_lowercase();
        if t == label {
            return Some(i + 1);
        }
        if let Some(rest) = t.strip_prefix(label.as_str()) {
            if !rest.chars().next().is_some_and(char::is_alphanumeric) {
                return Some(i + 1);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opts(o: &[&str]) -> Vec<String> {
        o.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn options_named_as_python_reads_them() {
        let o = opts(&["FLUX on this Mac", "Wait", "Ship"]);
        assert_eq!(option_named(&o, "option 2"), Some(2));
        assert_eq!(option_named(&o, "Option2 please"), Some(2));
        assert_eq!(option_named(&o, "#3"), Some(3));
        assert_eq!(option_named(&o, "1. go"), Some(1));
        assert_eq!(option_named(&o, "1) go"), Some(1));
        assert_eq!(option_named(&o, "1:"), Some(1));
        assert_eq!(option_named(&o, "3"), Some(3));
        assert_eq!(option_named(&o, "4"), None);
        assert_eq!(option_named(&o, "option 4"), None);
        assert_eq!(option_named(&o, "12"), None);
        assert_eq!(option_named(&o, "1.5 is better"), None);
        assert_eq!(option_named(&o, "@rustpanes @c1thread, 2."), Some(2));
        assert_eq!(option_named(&o, "  flux   ON this mac, thanks"), Some(1));
        assert_eq!(option_named(&o, "waiting is better"), None);
        assert_eq!(option_named(&o, "Wait"), Some(2));
        assert_eq!(option_named(&o, "https://x.dev/2 2"), Some(2));
        assert_eq!(option_named(&o, "pointman://asset/3 ship it"), Some(3));
        assert_eq!(option_named(&o, "I think 2"), None);
        assert_eq!(option_named(&o, ""), None);
    }

    #[test]
    fn settles_only_for_whom_it_is() {
        let meta = json!({"decision": {"options": ["A", "B"], "for": [7], "status": "open"}});
        assert_eq!(settles(&meta, 7, "B"), Some(2));
        assert_eq!(settles(&meta, 8, "B"), None);
        assert_eq!(settles(&json!({}), 7, "B"), None);
    }

    #[test]
    fn a_settled_decision_writes_as_python_does() {
        let mut meta: Value = serde_json::from_str(
            r#"{"decision":{"options":["A","B"],"pick":1,"for":[7],"asker":"x","status":"open"}}"#,
        )
        .unwrap();
        let d = &mut meta["decision"];
        d["status"] = json!("settled");
        d["answer"] = json!({"member_id": 7, "handle": "james", "choice": 2, "text": "B", "at": 1.5,
                             "message_id": 9, "how": "reply"});
        assert_eq!(
            py::dumps(&meta, true),
            r#"{"decision":{"options":["A","B"],"pick":1,"for":[7],"asker":"x","status":"settled","answer":{"member_id":7,"handle":"james","choice":2,"text":"B","at":1.5,"message_id":9,"how":"reply"}}}"#
        );
    }
}
