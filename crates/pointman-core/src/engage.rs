//! EngagementService (attention_service.proto) as Python's core answers it: typed/attention.py over
//! server/v1/engage.py and engage.py. A person opens a channel or a task (a visit starts), then closes it with how
//! long it was on screen; the close counts the visit good or bad for its subject in nav_counters, overall and, from a
//! search, for that search's words, at most one good and one bad a person a day (nav_votes).

use std::sync::LazyLock;

use regex::Regex;
use serde_json::{json, Value};

use crate::error::ApiError;
use crate::workspace::{decode, invalid, not_found, pattern, rules, Workspace};
use crate::{now, Call};
use pointman_types::pb::create_engagement_request::Subject;

const SOURCES: [&str; 6] = ["mention", "search", "list", "push", "link", "other"];
const GOOD_DWELL: f64 = 20.0;
const MENTION_DWELL: f64 = 5.0;
const BAD_DWELL: f64 = 5.0;
const BAD_SOURCES: [&str; 3] = ["mention", "push", "search"];
const VOTE_EVERY: f64 = 86400.0;
/// rank.py HALF_LIFE["nav"]: a count halves in 30 days.
const HALF_LIFE: f64 = 30.0 * 86400.0;
const QUERY_MAX: usize = 500;

static CHANNEL_ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^ch_[1-9][0-9]*$").unwrap());
static ENGAGEMENT_ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^eng_[1-9][0-9]*$").unwrap());

/// refs.proto's TaskRef rules, at `at`.
pub(crate) fn task_rules(found: &mut Vec<(String, String)>, at: &str, r: &pointman_types::pb::TaskRef) {
    static ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^task_[1-9][0-9]*$").unwrap());
    static NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Z][A-Z0-9]{0,9}-[1-9][0-9]{0,8}$").unwrap());
    static ID_SHAPED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[a-z]+_[0-9]+$").unwrap());
    if r.id.is_empty() && r.name.is_empty() {
        return found.push((at.into(), "give its id or its name".into()));
    }
    if !r.id.is_empty() {
        pattern(found, &format!("{at}.id"), &r.id, &ID);
    }
    if !r.name.is_empty() {
        // the field's own rule first, as protovalidate checks them, then its pattern
        if ID_SHAPED.is_match(&r.name) {
            found.push((format!("{at}.name"), "a name is never shaped like an id".into()));
        }
        pattern(found, &format!("{at}.name"), &r.name, &NAME);
    }
}

/// str.strip's whitespace: Unicode's, and the four separators Python counts too.
fn strip(s: &str) -> &str {
    s.trim_matches(|c: char| c.is_whitespace() || ('\x1c'..='\x1f').contains(&c))
}

/// search.py `query_key`, for a query in ASCII (else None: Python keys it, its \w being Unicode's): its filters
/// (from:, has:, …) taken out, lower case, its words joined by single spaces.
fn query_key(q: &str) -> Option<String> {
    // board.py SEARCH_FILTER, whose (?<!\S) is the start or a space before it: kept, as Python's lookbehind keeps it
    static FILTER: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"(?i)(^|\s)(from|has|is|before|after):("[^"]*"|\S+)"#).unwrap());
    static WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[A-Za-z0-9_]+").unwrap());
    if !q.is_ascii() {
        return None;
    }
    let rest = FILTER.replace_all(q, "$1 ").to_lowercase();
    Some(WORD.find_iter(&rest).map(|m| m.as_str()).collect::<Vec<_>>().join(" "))
}

/// engage.py `verdict`: good, bad or neither for a closed visit.
fn verdict(source: &str, dwell: f64, read_to_end: bool, posted: bool, had_unread: bool) -> Option<&'static str> {
    if posted
        || dwell >= GOOD_DWELL
        || (read_to_end && dwell >= BAD_DWELL)
        || (source == "mention" && dwell >= MENTION_DWELL)
    {
        return Some("good");
    }
    (dwell < BAD_DWELL && (BAD_SOURCES.contains(&source) || had_unread)).then_some("bad")
}

/// CreateEngagement: a person has opened a channel they may read, or a task, from `source`; the visit's id, to close it.
pub async fn create_engagement(mut call: Call, given: Value) -> Result<Value, ApiError> {
    let req: pointman_types::pb::CreateEngagementRequest = call.parse(given)?;
    let mut found = vec![];
    rules(&mut found, "workspace", &req.workspace);
    match &req.subject {
        None => found.push(("subject".into(), "exactly one field is required in oneof".into())),
        Some(Subject::Channel(c)) => pattern(&mut found, "channel.id", &c.id, &CHANNEL_ID),
        Some(Subject::Task(t)) => task_rules(&mut found, "task", t),
    }
    let source = req.source.to_i32();
    match source {
        0 => found.push(("source".into(), "value is required".into())),
        1..=6 => {}
        _ => found.push(("source".into(), "value must be one of the defined enum values".into())),
    }
    if req.query.as_ref().is_some_and(|q| q.chars().count() > QUERY_MAX) {
        found.push(("query".into(), format!("must be at most {QUERY_MAX} characters")));
    }
    invalid(found)?;
    let w = call.workspace(&req.workspace).await?;
    let (kind, id, subject) = match req.subject.as_ref() {
        Some(Subject::Channel(c)) => ("channel", visible(&call, &w, &c.id).await?, ("channel", json!({"id": c.id}))),
        Some(Subject::Task(t)) => {
            let (r, n) = task(&call, &w, t).await?;
            ("item", n, ("task", r))
        }
        None => unreachable!("refused above"),
    };
    let human = call.db.query_opt("SELECT kind FROM members WHERE id = $1", &[&call.p.member_id]).await?;
    if human.is_none_or(|r| r.get::<_, String>(0) != "human") {
        return Err(ApiError::forbidden("only people's visits are logged"));
    }
    let word = SOURCES[source as usize - 1];
    let kept = (word == "search")
        .then(|| strip(req.query.as_deref().unwrap_or("")).chars().take(QUERY_MAX).collect::<String>())
        .filter(|q| !q.is_empty());
    let member = call.p.member_id;
    let tx = call.write().await?;
    let had_unread = kind == "channel" && {
        let r = tx
            .query_one(
                "SELECT c.last_post_id, r.last_read FROM channels c LEFT JOIN channel_members r \
                 ON r.channel_id = c.id AND r.member_id = $1 WHERE c.id = $2",
                &[&member, &id],
            )
            .await?;
        let (last_post, last_read): (Option<i64>, Option<i64>) = (r.get(0), r.get(1));
        last_read.is_none_or(|read| last_post.unwrap_or(0) > read)
    };
    let eid: i64 = tx
        .query_one(
            "INSERT INTO engagement (workspace_id, member_id, subject_kind, subject_id, source, query, opened_at, \
             had_unread) VALUES ($1, $2, $3, $4, $5, $6, $7, $8) RETURNING id",
            &[&w.id, &member, &kind, &id, &word, &kept, &now(), &i32::from(had_unread)],
        )
        .await?
        .get(0);
    tx.commit().await?;
    let mut out = json!({"id": format!("eng_{eid}"), "source": format!("SOURCE_{}", word.to_uppercase())});
    out[subject.0] = subject.1;
    if let (Some(q), true) = (&req.query, word == "search") {
        out["query"] = q.clone().into();
    }
    call.answer::<pointman_types::pb::CreateEngagementResponse>(json!({"engagement": out}))
}

/// conversations.py `visible` for a channel by its id: one in the workspace the caller may read (a channel, or a DM
/// they're in), else 404.
pub(crate) async fn visible(call: &Call, w: &Workspace, ch: &str) -> Result<i64, ApiError> {
    let n = decode("ch", "channel", ch)?;
    let row = call
        .db
        .query_opt(
            "SELECT id FROM channels WHERE id = $1 AND workspace_id = $2 AND (kind = 'channel' OR id IN \
             (SELECT channel_id FROM channel_members WHERE member_id = $3))",
            &[&n, &w.id, &call.p.member_id],
        )
        .await?;
    row.map(|r| r.get(0)).ok_or_else(|| not_found("channel"))
}

/// A task named by its ref in the workspace (projects.py `item`): a live ref before one it had (item_refs), with its
/// level.
pub(crate) async fn by_ref(call: &Call, ws: i64, name: &str) -> Result<Option<(i64, String)>, ApiError> {
    let r = name.to_uppercase();
    let live =
        call.db.query_opt("SELECT id, level FROM items WHERE ref = $1 AND workspace_id = $2", &[&r, &ws]).await?;
    let row = match live {
        Some(row) => Some(row),
        None => {
            let sql = "SELECT i.id, i.level FROM item_refs r JOIN items i ON i.id = r.item_id \
                       WHERE r.workspace_id = $1 AND r.ref = $2";
            call.db.query_opt(sql, &[&ws, &r]).await?
        }
    };
    Ok(row.map(|r| (r.get(0), r.get(1))))
}

/// The task a visit opens, as Python reaches it: typed/refs.py `resolve` (a ref given finds its task, 404 when none
/// has it or it's another level's, 422 when an id beside it is another's; an id alone gets its ref), then
/// v1/items.py `item_row` (by that ref, else by its id; 404 for none in the workspace). The TaskRef as resolved, and
/// the task's number.
async fn task(call: &Call, w: &Workspace, t: &pointman_types::pb::TaskRef) -> Result<(Value, i64), ApiError> {
    let (mut id, mut name) = (t.id.clone(), t.name.clone());
    if !name.is_empty() {
        let Some((n, level)) = by_ref(call, w.id, &name).await? else {
            return Err(ApiError::new(404, "not_found", format!("task: no task {name}")));
        };
        let prefix = match level.as_str() {
            "initiative" => "init",
            "project" | "epic" => level.as_str(),
            _ => "task",
        };
        if prefix != "task" {
            return Err(ApiError::new(404, "not_found", format!("task: no task {name} (it's {prefix}_{n})")));
        }
        let want = format!("task_{n}");
        if !id.is_empty() && id != want {
            return invalid(vec![("task".into(), format!("{name} is {want}, not {id}"))]).map(|_| (Value::Null, 0));
        }
        id = want;
    } else {
        let n = id.trim_start_matches("task_");
        if n.len() > 18 {
            return Err(ApiError::to_python("a task id past 64 bits"));
        }
        let n: i64 = n.parse().map_err(|_| not_found("item"))?;
        let sql = "SELECT CASE WHEN level = 'initiative' THEN slug ELSE ref END FROM items \
                   WHERE id = $1 AND workspace_id = $2";
        if let Some(r) = call.db.query_opt(sql, &[&n, &w.id]).await? {
            name = r.get::<_, Option<String>>(0).unwrap_or_default();
        }
    }
    let item = if name.is_empty() {
        let n: i64 = id.trim_start_matches("task_").parse().map_err(|_| not_found("item"))?;
        let sql = "SELECT id FROM items WHERE id = $1 AND workspace_id = $2";
        call.db.query_opt(sql, &[&n, &w.id]).await?.map(|r| r.get(0))
    } else {
        by_ref(call, w.id, &name).await?.map(|(n, _)| n)
    };
    let item = item.ok_or_else(|| not_found("item"))?;
    let mut r = json!({"id": id});
    if !name.is_empty() {
        r["name"] = name.into();
    }
    Ok((r, item))
}

/// CloseEngagement: the visit ends, no longer than it was open, and counts. Closing it twice counts it once.
pub async fn close_engagement(mut call: Call, given: Value) -> Result<Value, ApiError> {
    let req: pointman_types::pb::CloseEngagementRequest = call.parse(given)?;
    let mut found = vec![];
    rules(&mut found, "workspace", &req.workspace);
    if !req.engagement.is_set() {
        found.push(("engagement".into(), "value is required".into()));
    } else {
        pattern(&mut found, "engagement.id", &req.engagement.id, &ENGAGEMENT_ID);
    }
    let d = &*req.dwell;
    if !req.dwell.is_set() {
        found.push(("dwell".into(), "value is required".into()));
    } else if d.seconds < 0 || (d.seconds == 0 && d.nanos < 0) {
        found.push(("dwell".into(), "must be greater than or equal to 0s".into()));
    }
    invalid(found)?;
    call.workspace(&req.workspace).await?;
    let eid = decode("eng", "engagement", &req.engagement.id)?;
    let (member, read_to_end) = (call.p.member_id, req.read_to_end);
    let dwell = d.seconds as f64 + f64::from(d.nanos) / 1e9;
    const ROW: &str = "SELECT subject_kind, subject_id, source, query, opened_at, closed_at, posted, had_unread \
                       FROM engagement WHERE id = $1 AND member_id = $2";
    // a search's words keyed as Python keys them: a query past ASCII is Python's to count, decided before any write
    if let Some(r) = call.db.query_opt(ROW, &[&eid, &member]).await? {
        let (source, query, closed): (String, Option<String>, Option<f64>) = (r.get(2), r.get(3), r.get(5));
        if closed.is_none() && source == "search" && query.as_deref().is_some_and(|q| query_key(q).is_none()) {
            return Err(ApiError::to_python("a search's words past ASCII"));
        }
    }
    let tx = call.write().await?;
    let Some(r) = tx.query_opt(ROW, &[&eid, &member]).await? else {
        return Err(not_found("engagement"));
    };
    if r.get::<_, Option<f64>>(5).is_none() {
        let (kind, subject, source, query): (String, i64, String, Option<String>) =
            (r.get(0), r.get(1), r.get(2), r.get(3));
        let (opened, posted, had_unread): (f64, i32, i32) = (r.get(4), r.get(6), r.get(7));
        let t = now();
        let dwell = dwell.min(t - opened).max(0.0);
        tx.execute(
            "UPDATE engagement SET closed_at = $1, dwell = $2, read_to_end = $3 WHERE id = $4",
            &[&t, &dwell, &i32::from(read_to_end), &eid],
        )
        .await?;
        if let Some(which) = verdict(&source, dwell, read_to_end, posted != 0, had_unread != 0) {
            let mut keys = vec![String::new()];
            if source == "search" {
                keys.extend(query.as_deref().and_then(query_key).filter(|k| !k.is_empty()));
            }
            for key in keys {
                bump(&tx, member, &kind, subject, &key, which, t).await?;
            }
        }
    }
    tx.commit().await?;
    call.answer::<pointman_types::pb::CloseEngagementResponse>(json!({}))
}

/// engage.py `bump`: one more good or bad for a subject under a query key ('' overall), both counts decayed to now
/// first; none when this member gave it one in the last day.
async fn bump(
    tx: &crate::Tx<'_>,
    member: i64,
    kind: &str,
    subject: i64,
    key: &str,
    which: &str,
    t: f64,
) -> Result<(), ApiError> {
    let voted = tx
        .query_opt(
            "SELECT 1 FROM nav_votes WHERE member_id = $1 AND subject_kind = $2 AND subject_id = $3 \
             AND query_key = $4 AND which = $5 AND at > $6",
            &[&member, &kind, &subject, &key, &which, &(t - VOTE_EVERY)],
        )
        .await?;
    if voted.is_some() {
        return Ok(());
    }
    tx.execute(
        "INSERT INTO nav_votes (member_id, subject_kind, subject_id, query_key, which, at) \
         VALUES ($1, $2, $3, $4, $5, $6) ON CONFLICT (member_id, subject_kind, subject_id, query_key, which) \
         DO UPDATE SET at = excluded.at",
        &[&member, &kind, &subject, &key, &which, &t],
    )
    .await?;
    let row = tx
        .query_opt(
            "SELECT good, bad, updated_at FROM nav_counters WHERE subject_kind = $1 AND subject_id = $2 \
             AND query_key = $3",
            &[&kind, &subject, &key],
        )
        .await?;
    let (good, bad, at): (f64, f64, f64) = row.map_or((0.0, 0.0, t), |r| (r.get(0), r.get(1), r.get(2)));
    let decay = |v: f64| v * 2f64.powf(-(t - at) / HALF_LIFE);
    let good = decay(good) + f64::from(u8::from(which == "good"));
    let bad = decay(bad) + f64::from(u8::from(which == "bad"));
    tx.execute(
        "INSERT INTO nav_counters (subject_kind, subject_id, query_key, good, bad, updated_at) \
         VALUES ($1, $2, $3, $4, $5, $6) ON CONFLICT (subject_kind, subject_id, query_key) DO UPDATE SET \
         good = excluded.good, bad = excluded.bad, updated_at = excluded.updated_at",
        &[&kind, &subject, &key, &good, &bad, &t],
    )
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_a_query_as_search_py_does() {
        // search.query_key's own answers
        assert_eq!(query_key("Deploy  from:@boardsmith has:file Notes").unwrap(), "deploy notes");
        assert_eq!(query_key("from:\"a b\" x").unwrap(), "x");
        assert_eq!(query_key("FROM:a from:b c-d").unwrap(), "c d");
        assert_eq!(query_key("xfrom:a").unwrap(), "xfrom a");
        assert_eq!(query_key("").unwrap(), "");
        assert!(query_key("café").is_none());
    }

    #[test]
    fn judges_a_visit_as_engage_py_does() {
        assert_eq!(verdict("list", 25.0, false, false, false), Some("good"));
        assert_eq!(verdict("mention", 6.0, false, false, false), Some("good"));
        assert_eq!(verdict("search", 2.0, false, false, false), Some("bad"));
        assert_eq!(verdict("list", 2.0, false, false, true), Some("bad"));
        assert_eq!(verdict("list", 2.0, false, false, false), None);
        assert_eq!(verdict("link", 10.0, false, false, false), None);
        assert_eq!(verdict("push", 1.0, false, true, false), Some("good"));
    }
}
