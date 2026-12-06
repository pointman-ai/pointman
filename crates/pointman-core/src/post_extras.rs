//! What CreatePost writes beyond a post's words, files and blocks (typed/posts.py `extras`): its decision (its Ask
//! block's choice: blockrows.asked, decisions.check and attach, which settles the author's earlier open plain decision
//! in the channel "Asked again below"), whom it needs, when its author will report and whom they're waiting on
//! (thread_status.promise), and the other tasks and pages it links (post_tasks, post_links). Everything Python checks
//! is checked read-only before the write (`extras`); what it writes is written in the post's own transaction, in
//! Python's order (`then`). A ref by name that refs.resolve would refuse, and a promise Python would refuse after its
//! write, go to Python before anything is written, so its answer and its order of refusals are Python's.

use std::sync::LazyLock;

use pointman_types::pb::block::Family;
use regex::Regex;
use serde_json::{json, Value};

use crate::error::ApiError;
use crate::today::py_space;
use crate::workspace::Workspace;
use crate::{now, py, Call};

/// decisions.MAX_OPTIONS and MAX_OPTION.
const MAX_OPTIONS: usize = 4;
const MAX_OPTION: usize = 80;

/// A decision's options, checked, and its pick.
type Choice = (Vec<String>, Option<i32>);

/// What a new post has beyond its words, files and blocks, checked.
pub(crate) struct Extras {
    /// Its decision: the options as decisions.check gives them, and the pick.
    choice: Option<Choice>,
    /// The people it needs (member ids), in the order given.
    needs: Vec<i64>,
    /// Whom its author is waiting on, by handle.
    waiting: Vec<String>,
    /// When its author will report, as thread_status keeps it (1h30m), and in seconds.
    expect: Option<(String, i64)>,
    /// The tasks it was given, once each, in order.
    tasks: Vec<i64>,
    /// The pages it links, once each, in order.
    links: Vec<String>,
}

/// Python's 422 in its words.
fn refused(why: String) -> ApiError {
    ApiError::new(422, "invalid_request", why)
}

/// The request's own protovalidate rules for these fields: any broken is Python's 422 to say, with the rest.
fn rules_broken(req: &pointman_types::pb::CreatePostRequest) -> bool {
    static LINK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^https://\S+$").unwrap());
    let mut found = vec![];
    for (i, r) in req.needs.iter().enumerate() {
        crate::at_work::member_rules(&mut found, &format!("needs[{i}]"), Some(r));
    }
    for (i, r) in req.waiting_on.iter().enumerate() {
        crate::at_work::member_rules(&mut found, &format!("waiting_on[{i}]"), Some(r));
    }
    for (i, t) in req.tasks.iter().enumerate() {
        crate::engage::task_rules(&mut found, &format!("tasks[{i}]"), t);
    }
    let expect_off = req.expect.as_option().is_some_and(|d| !((60, 0)..=(86_400, 0)).contains(&(d.seconds, d.nanos)));
    let links_off = req.links.len() > 10 || req.links.iter().any(|l| l.chars().count() > 2048 || !LINK.is_match(l));
    !found.is_empty() || req.tasks.len() > 10 || expect_off || links_off
}

/// blockrows.walk: every block, depth first, with where it is in the request (blocks[0].layout.stack.children[1]).
fn walk<'a>(blocks: &'a [pointman_types::pb::Block], at: &str, out: &mut Vec<(&'a pointman_types::pb::Block, String)>) {
    use pointman_types::pb::layout::Kind;
    for (i, b) in blocks.iter().enumerate() {
        let here = format!("{at}[{i}]");
        out.push((b, here.clone()));
        match &b.family {
            Some(Family::Layout(l)) => match &l.kind {
                Some(Kind::Stack(s)) => walk(&s.children, &format!("{here}.layout.stack.children"), out),
                Some(Kind::Tabs(t)) => {
                    for (j, tab) in t.tabs.iter().enumerate() {
                        walk(&tab.children, &format!("{here}.layout.tabs.tabs[{j}].children"), out);
                    }
                }
                None => {}
            },
            Some(Family::Custom(c)) => walk(&c.fallback, &format!("{here}.custom.fallback"), out),
            _ => {}
        }
    }
}

/// Python's str.split() then " ".join: runs of whitespace closed up, none at either end.
fn closed_up(s: &str) -> String {
    s.split(py_space).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ")
}

/// decisions.check: the options as given, spaces closed up, or what's wrong with them; pick counts from 1.
fn check(options: &[String], pick: Option<i32>) -> Result<Choice, String> {
    if !(2..=MAX_OPTIONS).contains(&options.len()) {
        return Err(format!("a decision has 2 to {MAX_OPTIONS} options: short labels (the post says why)"));
    }
    let opts: Vec<String> = options.iter().map(|o| closed_up(o)).collect();
    if opts.iter().any(|o| o.is_empty() || o.chars().count() > MAX_OPTION) {
        return Err(format!("each option is a short label, 1 to {MAX_OPTION} characters"));
    }
    // str.lower, character by character (Rust's str::to_lowercase reads a final sigma in context; Python's doesn't)
    let mut lower: Vec<String> = opts.iter().map(|o| o.chars().flat_map(char::to_lowercase).collect()).collect();
    lower.sort();
    lower.dedup();
    if lower.len() != opts.len() {
        return Err("the options must differ".into());
    }
    if pick.is_some_and(|p| !(1..=opts.len() as i32).contains(&p)) {
        return Err(format!("pick is your recommended option's number, 1 to {}", opts.len()));
    }
    Ok((opts, pick))
}

/// blockrows.asked: the post's decision, its Ask block's options checked (422 saying where), or None. Two Asks, or
/// one that isn't a choice, are Python's to refuse.
fn asked(blocks: &[pointman_types::pb::Block]) -> Result<Option<Choice>, ApiError> {
    use pointman_types::pb::ask::Kind;
    let mut all = vec![];
    walk(blocks, "blocks", &mut all);
    let found: Vec<_> = all.into_iter().filter(|(b, _)| matches!(b.family, Some(Family::Ask(_)))).collect();
    let [(b, at)] = found.as_slice() else {
        return if found.is_empty() { Ok(None) } else { Err(ApiError::to_python("a post that asks two decisions")) };
    };
    let Some(Family::Ask(a)) = &b.family else { unreachable!() };
    let Some(Kind::Choice(c)) = &a.kind else {
        return Err(ApiError::to_python("an Ask that isn't a choice"));
    };
    check(&c.options, c.pick).map(Some).map_err(|e| refused(format!("{at}.ask.choice: {e}")))
}

/// board.member_by_handle: (id, kind) of the member with this handle.
async fn by_handle<C: deadpool_postgres::GenericClient>(
    db: &crate::Timed<C>,
    handle: &str,
) -> Result<Option<(i64, String)>, ApiError> {
    let h = handle.trim_start_matches('@').to_lowercase();
    let row = db.query_opt("SELECT id, kind FROM members WHERE handle = $1", &[&h]).await?;
    Ok(row.map(|r| (r.get(0), r.get(1))))
}

/// refs.resolve and fill, then typed/posts.py `handle_of`: a MemberRef as its handle. A name refs.resolve would
/// refuse (nobody has it, an id beside it naming another) is Python's; an id alone nobody has is `field`'s 422.
async fn handle_of(call: &Call, r: &pointman_types::pb::MemberRef, at: &str, field: &str) -> Result<String, ApiError> {
    if !r.name.is_empty() {
        return match crate::members::resolve(call, at, r).await {
            Ok(Some(h)) => Ok(h),
            _ => Err(ApiError::to_python("a member's name refs.resolve refuses")),
        };
    }
    let n: i64 = r.id.split_once('_').and_then(|(_, n)| n.parse().ok()).unwrap_or(0);
    let row = call.db.query_opt("SELECT handle FROM members WHERE id = $1", &[&n]).await?;
    row.map(|r| r.get(0)).ok_or_else(|| refused(format!("{field}: {} isn't anyone here", r.id)))
}

/// refs.resolve, then v1/conversations.py `task` over typed/posts.py `item_key`: a TaskRef's item in this workspace (a
/// ref by name refs.resolve refuses is Python's; an id that isn't the workspace's, projects.task_id's 400).
async fn task_of(call: &Call, w: &Workspace, t: &pointman_types::pb::TaskRef) -> Result<i64, ApiError> {
    if !t.name.is_empty() {
        let found = crate::engage::by_ref(call, w.id, &t.name).await?;
        let ok = found.filter(|(n, level)| {
            !matches!(level.as_str(), "initiative" | "project" | "epic")
                && (t.id.is_empty() || t.id == format!("task_{n}"))
        });
        return ok.map(|(n, _)| n).ok_or_else(|| ApiError::to_python("a task's ref refs.resolve refuses"));
    }
    let n: i64 = t.id.split_once('_').and_then(|(_, n)| n.parse().ok()).unwrap_or(0);
    let sql = "SELECT id FROM items WHERE id = $1 AND workspace_id = $2";
    call.db.query_opt(sql, &[&n, &w.id]).await?.map(|r| r.get(0)).ok_or_else(|| {
        let say = format!(
            "no task item_{n} in this workspace: give a ref like MB-12 (list_tasks(query=…) finds one by its words or \
             number)"
        );
        ApiError::new(400, "invalid_request", say)
    })
}

/// typed/posts.py `expect_words`: a Duration in whole hours and minutes (1h30m), and those in seconds
/// (thread_status.seconds).
fn expect_words(seconds: i64) -> (String, i64) {
    let (hours, minutes) = ((seconds / 60) / 60, (seconds / 60) % 60);
    let words = if hours > 0 { format!("{hours}h") } else { String::new() }
        + &if minutes > 0 { format!("{minutes}m") } else { String::new() };
    (words, hours * 3600 + minutes * 60)
}

/// Read-only, before the write opens: what extras() checks (needs are people, handles and ids resolved, tasks via v1
/// `task`, the Ask's options as decisions.check takes them). Err for Python's own error in Python's exact status and
/// words, or ApiError::to_python(why) for anything not ported.
pub(crate) async fn extras(
    call: &Call,
    w: &Workspace,
    req: &pointman_types::pb::CreatePostRequest,
) -> Result<Extras, ApiError> {
    if rules_broken(req) {
        return Err(ApiError::to_python("a request protovalidate refuses"));
    }
    let choice = asked(&req.blocks)?;
    let mut needs = vec![];
    for (i, r) in req.needs.iter().enumerate() {
        let h = handle_of(call, r, &format!("needs[{i}]"), "needs").await?;
        match by_handle(&call.db, &h).await? {
            Some((id, kind)) if kind == "human" => needs.push(id),
            _ => return Err(refused(format!("needs is people (@handles or ids), and @{h} isn't one here"))),
        }
    }
    let mut waiting = vec![];
    for (i, r) in req.waiting_on.iter().enumerate() {
        waiting.push(handle_of(call, r, &format!("waiting_on[{i}]"), "waiting_on").await?);
    }
    // thread_status.promise refuses these after Python's write, with the rest of its checks before it
    for h in &waiting {
        if by_handle(&call.db, h).await?.is_none_or(|(id, _)| id == call.p.member_id) {
            return Err(ApiError::to_python("waiting_on naming its author or nobody (Python's 422 after its write)"));
        }
    }
    let expect = req.expect.as_option().map(|d| expect_words(d.seconds)).filter(|(w, _)| !w.is_empty());
    let mut tasks = vec![];
    for t in &req.tasks {
        let n = task_of(call, w, t).await?;
        if !tasks.contains(&n) {
            tasks.push(n);
        }
    }
    let mut links: Vec<String> = vec![];
    for l in &req.links {
        if !links.contains(l) {
            links.push(l.clone());
        }
    }
    Ok(Extras { choice, needs, waiting, expect, tasks, links })
}

/// A post's meta, read as Python's db.loads reads it (none: {}); None for one serde can't read.
fn meta_of(meta: Option<String>) -> Option<Value> {
    match meta {
        None => Some(json!({})),
        Some(m) => serde_json::from_str::<Value>(&m).ok().map(|v| if v.is_null() { json!({}) } else { v }),
    }
}

/// decisions.subject: whether an ask is for one thing (a secret, an MCP server, a permission rule, a workflow).
fn has_subject(meta: &Value) -> bool {
    [
        ("secret_access", "name"),
        ("access", "server"),
        ("permission", "rule"),
        ("workflow_ask", "run"),
        ("workflow_enable", "workflow"),
    ]
    .iter()
    .any(|(k, f)| meta.get(k).and_then(|v| v.get(f)).is_some_and(crate::extensions::truthy))
}

/// decisions.deciders: the people the post @mentions, else the people who've posted in its channel, else the board's
/// owner (None: one Python would make first).
async fn deciders<C: deadpool_postgres::GenericClient>(
    tx: &crate::Timed<C>,
    mid: i64,
    channel: i64,
) -> Result<Option<Vec<i64>>, ApiError> {
    let sql = "SELECT x.member_id FROM mentions x JOIN members p ON p.id = x.member_id \
               WHERE x.message_id = $1 AND p.kind = 'human' ORDER BY x.member_id";
    let mentioned: Vec<i64> = tx.query(sql, &[&mid]).await?.iter().map(|r| r.get(0)).collect();
    if !mentioned.is_empty() {
        return Ok(Some(mentioned));
    }
    let sql = "SELECT DISTINCT x.author_id FROM messages x JOIN members p ON p.id = x.author_id \
               WHERE x.channel_id = $1 AND p.kind = 'human' AND x.deleted = 0 ORDER BY x.author_id";
    let posted: Vec<i64> = tx.query(sql, &[&channel]).await?.iter().map(|r| r.get(0)).collect();
    if !posted.is_empty() {
        return Ok(Some(posted));
    }
    // db.owner_member: MB_OWNER's handle, else the first person
    let owner = match std::env::var("MB_OWNER").ok().map(|h| h.trim_start_matches('@').to_lowercase()) {
        Some(h) if !h.is_empty() => tx.query_opt("SELECT id FROM members WHERE handle = $1", &[&h]).await?,
        _ => tx.query_opt("SELECT id FROM members WHERE kind = 'human' ORDER BY id LIMIT 1", &[]).await?,
    };
    Ok(owner.map(|r| vec![r.get(0)]))
}

/// In the post's transaction, after its rows and mentions (deciders read mentions): `then(mid)`, in Python's order
/// (tasks, links, attach, needs, promise). Some(why) means hand it to Python (tx.hand_over); never to_python after the
/// write.
pub(crate) async fn then(
    tx: &crate::Timed<impl deadpool_postgres::GenericClient>,
    mid: i64,
    x: &Extras,
) -> Result<Option<&'static str>, ApiError> {
    let sql = "SELECT channel_id, author_id, item_id, created_at, meta FROM messages WHERE id = $1";
    let r = tx.query_one(sql, &[&mid]).await?;
    let (channel, author, own, created): (i64, i64, Option<i64>, f64) = (r.get(0), r.get(1), r.get(2), r.get(3));
    let Some(mut meta) = meta_of(r.get(4)) else { return Ok(Some("a post's meta serde can't read")) };
    for (at, item) in x.tasks.iter().filter(|&&i| Some(i) != own).enumerate() {
        tx.execute(
            "INSERT INTO post_tasks (post_id, item_id, at) VALUES ($1, $2, $3) ON CONFLICT DO NOTHING",
            &[&mid, item, &(at as i32)],
        )
        .await?;
    }
    for (at, url) in x.links.iter().enumerate() {
        tx.execute(
            "INSERT INTO post_links (post_id, url, at) VALUES ($1, $2, $3) ON CONFLICT DO NOTHING",
            &[&mid, url, &(at as i32)],
        )
        .await?;
    }
    if let Some((options, pick)) = &x.choice {
        // its Ask block's row is part A's marker (blockrows.carded finds it there and writes nothing)
        let sql = "SELECT 1 FROM post_blocks WHERE message_id = $1 AND family = 'ask' LIMIT 1";
        if tx.query_opt(sql, &[&mid]).await?.is_none() {
            return Ok(Some("a decision whose Ask block has no row (blockrows.carded writes one)"));
        }
        let Some(deciders) = deciders(tx, mid, channel).await? else {
            return Ok(Some("a decision for the board's owner Python would make first"));
        };
        let handle: String = tx.query_one("SELECT handle FROM members WHERE id = $1", &[&author]).await?.get(0);
        meta["decision"] = json!({"options": options, "pick": pick, "for": deciders, "asker": handle,
                                  "status": "open"});
        tx.execute("UPDATE messages SET meta = $1 WHERE id = $2", &[&py::dumps(&meta, true), &mid]).await?;
        // asking again in the channel settles the author's earlier open plain decision (an ask for one thing stands)
        let sql = "SELECT id, meta, author_id FROM messages WHERE channel_id = $1 AND id < $2 AND deleted = 0 \
                   AND (meta::jsonb #>> '{decision,status}') = 'open' ORDER BY id";
        for row in tx.query(sql, &[&channel, &mid]).await? {
            let (id, was): (i64, Option<String>) = (row.get(0), row.get(1));
            let Some(mut was) = meta_of(was) else { return Ok(Some("a decision's meta serde can't read")) };
            if row.get::<_, i64>(2) != author || has_subject(&was) {
                continue;
            }
            if let Some(why) = crate::post_thread::python_settles(tx, id, &was).await? {
                return Ok(Some(why));
            }
            let d = &mut was["decision"];
            let mine = d.get("asker").and_then(Value::as_str) == Some(handle.as_str())
                || d.get("for").and_then(Value::as_array).is_some_and(|f| f.iter().any(|m| m.as_i64() == Some(author)));
            if !d.is_object() || !mine {
                return Ok(Some("asking again over a decision its author may not settle (Python's refusal)"));
            }
            d["status"] = json!("settled");
            d["answer"] = json!({"member_id": author, "handle": handle, "choice": null, "text": "Asked again below",
                                 "at": now(), "message_id": mid, "how": "asked_again"});
            tx.execute(
                "UPDATE messages SET meta = $1, updated_at = $2 WHERE id = $3",
                &[&py::dumps(&was, true), &now(), &id],
            )
            .await?;
        }
    }
    if !x.needs.is_empty() {
        let mut needs = x.needs.clone();
        needs.sort_unstable();
        needs.dedup();
        meta["needs"] = json!(needs);
        tx.execute("UPDATE messages SET meta = $1 WHERE id = $2", &[&py::dumps(&meta, true), &mid]).await?;
    }
    // thread_status.promise
    if x.expect.is_some() || !x.waiting.is_empty() {
        if let Some((words, secs)) = &x.expect {
            meta["expect"] = json!(words.trim_matches(py_space));
            meta["expect_by"] = json!(created + *secs as f64);
        }
        if !x.waiting.is_empty() {
            let mut who = vec![];
            for h in &x.waiting {
                match by_handle(tx, h).await? {
                    Some((id, _)) if id != author => who.push(id),
                    _ => return Ok(Some("waiting_on naming its author or nobody (Python's 422)")),
                }
            }
            who.sort_unstable();
            who.dedup();
            meta["waiting_on"] = json!(who);
        }
        tx.execute("UPDATE messages SET meta = $1 WHERE id = $2", &[&py::dumps(&meta, true), &mid]).await?;
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(o: &[&str]) -> Vec<String> {
        o.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn options_checked_as_python_checks_them() {
        assert_eq!(check(&s(&["  SDXL   on nixos ", "FLUX"]), Some(2)), Ok((s(&["SDXL on nixos", "FLUX"]), Some(2))));
        assert!(check(&s(&["one"]), None).unwrap_err().starts_with("a decision has 2 to 4"));
        assert!(check(&s(&["a", "b", "c", "d", "e"]), None).is_err());
        assert!(check(&s(&["a", "   "]), None).unwrap_err().starts_with("each option"));
        assert_eq!(check(&s(&["Go", "go"]), None).unwrap_err(), "the options must differ");
        assert_eq!(check(&s(&["ΟΔΟΣ", "οδοσ"]), None).unwrap_err(), "the options must differ");
        assert_eq!(check(&s(&["a", "b"]), Some(3)).unwrap_err(), "pick is your recommended option's number, 1 to 2");
        assert!(check(&s(&["a", "b"]), Some(0)).is_err());
        assert!(check(&s(&["a", &"x".repeat(81)]), None).is_err());
    }

    #[test]
    fn expect_in_hours_and_minutes() {
        assert_eq!(expect_words(5400), ("1h30m".into(), 5400));
        assert_eq!(expect_words(3600), ("1h".into(), 3600));
        assert_eq!(expect_words(119), ("1m".into(), 60));
        assert_eq!(expect_words(86_400), ("24h".into(), 86_400));
    }

    #[test]
    fn a_decision_meta_in_pythons_order() {
        let mut meta = json!({});
        meta["decision"] = json!({"options": ["A", "B"], "pick": null, "for": [2], "asker": "scene", "status": "open"});
        meta["needs"] = json!([2]);
        meta["expect"] = json!("1h");
        meta["expect_by"] = json!(1.5);
        meta["waiting_on"] = json!([3]);
        assert_eq!(
            py::dumps(&meta, true),
            r#"{"decision":{"options":["A","B"],"pick":null,"for":[2],"asker":"scene","status":"open"},"needs":[2],"expect":"1h","expect_by":1.5,"waiting_on":[3]}"#
        );
    }
}
