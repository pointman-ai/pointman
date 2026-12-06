//! TaskService's and EpicService's Rank, Delete, Move and Discuss (projects_service.proto) as Python's core makes
//! them: typed/projects.py `ranked`, `deleted`, `discussed`, MoveTask and MoveEpic over server/v1/items.py and
//! server/projects.py, row for row, so both cores' triggers send the same events. The Rust core never posts or wakes
//! anyone: a first Discuss (making the item's channel posts in it) is Python's. What's Python's is decided before the
//! writer lock, from what Python reads before its transaction too.

use serde_json::{json, Map, Value};

use crate::error::ApiError;
use crate::groups::between;
use crate::machines::audit;
use crate::tasks::{answered, found, item, key_for, level_rules, named};
use crate::workspace::{invalid, not_found, rules, Workspace};
use crate::{now, Call, Tx};

use pointman_types::pb;

type Pair<'a> = Option<(&'a str, &'a str)>;

fn to_python(what: &str) -> ApiError {
    ApiError::to_python(&format!("item writes: {what}"))
}

fn bad(message: String) -> ApiError {
    ApiError::new(400, "invalid_request", message)
}

/// A Ref's protovalidate rules at `at` (refs.proto): a required one that's missing, or its id's or name's shape.
fn ref_rules(found: &mut Vec<(String, String)>, at: &str, level: &str, r: Pair<'_>, required: bool) {
    match r {
        None if required => found.push((at.into(), "value is required".into())),
        None => {}
        Some((id, name)) if level == "project" => {
            level_rules(found, at, id, name, r"^project_[1-9][0-9]*$", r"^[A-Z][A-Z0-9]{1,9}$")
        }
        Some((id, name)) => level_rules(
            found,
            at,
            id,
            name,
            &format!("^{level}_[1-9][0-9]*$"),
            r"^[A-Z][A-Z0-9]{0,9}-[1-9][0-9]{0,8}$",
        ),
    }
}

/// The Refs' ids, their names looked up in field order as refs.py fills a request before the call (`at`, level, Ref).
async fn resolved(call: &Call, ws: i64, refs: &[(&str, &str, Pair<'_>)]) -> Result<Vec<Option<String>>, ApiError> {
    let mut out = vec![];
    for &(at, level, r) in refs {
        out.push(match r {
            Some((id, name)) => Some(named(call, ws, at, level, id, name).await?),
            None => None,
        });
    }
    Ok(out)
}

/// The request's rules, its workspace, and its Refs resolved: `refs[0]` is the item the call is on, found (its number).
async fn start(
    call: &Call,
    ws: &pb::WorkspaceRef,
    refs: &[(&str, &str, Pair<'_>, bool)],
) -> Result<(Workspace, i64, Vec<Option<String>>), ApiError> {
    let mut broken = vec![];
    rules(&mut broken, "workspace", ws);
    for &(at, level, r, required) in refs {
        ref_rules(&mut broken, at, level, r, required);
    }
    invalid(broken)?;
    let w = call.workspace(ws).await?;
    let pairs: Vec<_> = refs.iter().map(|&(at, level, r, _)| (at, level, r)).collect();
    let ids = resolved(call, w.id, &pairs).await?;
    let level = refs[0].1;
    let key = key_for(call, w.id, level, ids[0].as_deref().unwrap_or_default()).await?;
    let n = found(call, w.id, level, &key).await?;
    let mut keys = vec![];
    for (&(_, level, _, _), id) in refs.iter().zip(&ids).skip(1) {
        keys.push(match id {
            Some(id) => Some(key_for(call, w.id, level, id).await?),
            None => None,
        });
    }
    Ok((w, n, keys))
}

/// items.py `writer`: guests read projects.
pub(crate) fn writer(w: &Workspace) -> Result<(), ApiError> {
    if w.role == "guest" {
        return Err(ApiError::new(403, "forbidden", "guests read projects; members and agents change them"));
    }
    Ok(())
}

/// items.py `item_row` for a key a Ref gave: its number, 404 when there's no such item.
async fn row(call: &Call, ws: i64, key: &str) -> Result<i64, ApiError> {
    Ok(item(call, ws, key).await?.ok_or_else(|| not_found("item"))?.0)
}

/// projects.py `touched`: an agent with a live run that changed these items is at work on them (item_runs).
pub(crate) async fn touched(tx: &Tx<'_>, member: i64, items: &[i64]) -> Result<(), ApiError> {
    let runs = tx.query("SELECT id FROM agent_runs WHERE member_id = $1 AND status = 'running'", &[&member]).await?;
    for run in runs {
        let run: i64 = run.get(0);
        for n in items {
            tx.execute(
                "INSERT INTO item_runs (item_id, run_id, at) VALUES ($1, $2, $3) ON CONFLICT (item_id, run_id) DO NOTHING",
                &[n, &run, &now()],
            )
            .await?;
        }
    }
    Ok(())
}

fn pair<T: Default>(r: &buffa::MessageField<T, buffa::Inline<T>>, id: fn(&T) -> &str, name: fn(&T) -> &str) -> Pair<'_> {
    r.as_option().map(|r| (id(r), name(r)))
}

fn task(r: &buffa::MessageField<pb::TaskRef, buffa::Inline<pb::TaskRef>>) -> Pair<'_> {
    pair(r, |r| &r.id, |r| &r.name)
}

fn epic(r: &buffa::MessageField<pb::EpicRef, buffa::Inline<pb::EpicRef>>) -> Pair<'_> {
    pair(r, |r| &r.id, |r| &r.name)
}

fn project(r: &buffa::MessageField<pb::ProjectRef, buffa::Inline<pb::ProjectRef>>) -> Pair<'_> {
    pair(r, |r| &r.id, |r| &r.name)
}

// ---------------------------------------------------------------- rank

/// typed `ranked` over items.py `rank_item`: just before `before`, or else just after `after`, in the workspace's one
/// order (projects.py `rank_near`).
async fn ranked(
    mut call: Call,
    level: &'static str,
    ws: &pb::WorkspaceRef,
    it: Pair<'_>,
    before: Pair<'_>,
    after: Pair<'_>,
) -> Result<Value, ApiError> {
    let refs = [(level, level, it, true), ("before", level, before, false), ("after", level, after, false)];
    let (w, n, keys) = start(&call, ws, &refs).await?;
    writer(&w)?;
    let mut near = vec![];
    for key in &keys {
        near.push(match key {
            Some(k) => Some(row(&call, w.id, k).await?),
            None => None,
        });
    }
    let rank_of = "SELECT rank FROM items WHERE id = $1";
    let mut marks = vec![];
    for m in &near {
        marks.push(match m {
            Some(m) => Some(call.db.query_one(rank_of, &[m]).await?.get::<_, String>(0)),
            None => None,
        });
    }
    let me = call.p.member_id;
    let tx = call.write().await?;
    let (lo, hi) = match (&marks[0], &marks[1]) {
        (Some(b), _) => {
            let sql = "SELECT MAX(rank) FROM items WHERE workspace_id = $1 AND rank < $2 AND id != $3";
            (tx.query_one(sql, &[&w.id, b, &n]).await?.get::<_, Option<String>>(0), Some(b.clone()))
        }
        (None, Some(a)) => {
            let sql = "SELECT MIN(rank) FROM items WHERE workspace_id = $1 AND rank > $2 AND id != $3";
            (Some(a.clone()), tx.query_one(sql, &[&w.id, a, &n]).await?.get::<_, Option<String>>(0))
        }
        (None, None) => return Err(bad("say before or after which item".into())),
    };
    if hi.as_deref().is_some_and(|hi| lo.as_deref().unwrap_or("") >= hi) {
        return Err(bad("ranks out of order".into()));
    }
    // (a place that isn't one of DIGITS: Python's ValueError, which only a hand-made rank could hold)
    let rank = between(lo.as_deref(), hi.as_deref()).ok_or_else(|| bad("ranks out of order".into()))?;
    tx.execute(
        "UPDATE items SET rank = $1, revision = revision + 1, updated_at = $2 WHERE id = $3",
        &[&rank, &now(), &n],
    )
    .await?;
    touched(&tx, me, &[n]).await?;
    tx.commit().await?;
    answered(&call, &w, level, n).await
}

/// RankTask: a task just before or after another.
pub async fn rank_task(call: Call, given: Value) -> Result<Value, ApiError> {
    let req: pb::RankTaskRequest = call.parse(given)?;
    ranked(call, "task", &req.workspace, task(&req.task), task(&req.before), task(&req.after)).await
}

/// RankEpic: an epic just before or after another.
pub async fn rank_epic(call: Call, given: Value) -> Result<Value, ApiError> {
    let req: pb::RankEpicRequest = call.parse(given)?;
    ranked(call, "epic", &req.workspace, epic(&req.epic), epic(&req.before), epic(&req.after)).await
}

// ---------------------------------------------------------------- delete

/// typed `deleted` over items.py `delete_item` and projects.py `delete`: gone for good with its moves, evidence,
/// people and links (owners and admins, through an app; audited). Its channels stay, linked to no item.
async fn deleted(mut call: Call, level: &'static str, ws: &pb::WorkspaceRef, it: Pair<'_>) -> Result<Value, ApiError> {
    let (w, n, _) = start(&call, ws, &[(level, level, it, true)]).await?;
    if !matches!(w.role.as_str(), "owner" | "admin") || call.p.token_kind.as_deref() != Some("app") {
        return Err(ApiError::new(403, "forbidden", "a workspace's owners and admins delete items, through an app"));
    }
    let r = call.db.query_one("SELECT ref, title FROM items WHERE id = $1", &[&n]).await?;
    let detail = json!({"ref": r.get::<_, Option<String>>(0), "title": r.get::<_, String>(1)});
    let p = call.p.clone();
    let tx = call.write().await?;
    if tx.query_opt("SELECT 1 FROM items WHERE parent_id = $1 LIMIT 1", &[&n]).await?.is_some() {
        return Err(bad("it has items under it: move or delete those first".into()));
    }
    for sql in [
        "DELETE FROM item_people WHERE item_id = $1",
        "DELETE FROM item_links WHERE item_id = $1 OR target_id = $1",
        "DELETE FROM item_moves WHERE item_id = $1",
        "DELETE FROM item_evidence WHERE item_id = $1",
        "DELETE FROM item_runs WHERE item_id = $1",
        "UPDATE channels SET item_id = NULL WHERE item_id = $1",
        "DELETE FROM items WHERE id = $1",
    ] {
        tx.execute(sql, &[&n]).await?;
    }
    audit(&tx, &p, w.id, "item.delete", &format!("item_{n}"), Some(detail)).await?;
    tx.commit().await?;
    Ok(json!({}))
}

/// DeleteTask: a task, for good.
pub async fn delete_task(call: Call, given: Value) -> Result<Value, ApiError> {
    let req: pb::DeleteTaskRequest = call.parse(given)?;
    deleted(call, "task", &req.workspace, task(&req.task)).await
}

/// DeleteEpic: an epic, for good.
pub async fn delete_epic(call: Call, given: Value) -> Result<Value, ApiError> {
    let req: pb::DeleteEpicRequest = call.parse(given)?;
    deleted(call, "epic", &req.workspace, epic(&req.epic)).await
}

// ---------------------------------------------------------------- discuss

/// typed `discussed` over items.py `item_channel`: the item's own channel. One it has already is only read; making one
/// posts its first post, which is Python's.
async fn discussed(call: Call, level: &'static str, ws: &pb::WorkspaceRef, it: Pair<'_>) -> Result<Value, ApiError> {
    let (w, n, _) = start(&call, ws, &[(level, level, it, true)]).await?;
    let sql = "SELECT 1 FROM items i JOIN channels c ON c.id = i.channel_id WHERE i.id = $1";
    if call.db.query_opt(sql, &[&n]).await?.is_none() {
        return Err(to_python("an item with no channel yet: making one posts in it"));
    }
    answered(&call, &w, level, n).await
}

/// DiscussTask: a task's own channel.
pub async fn discuss_task(call: Call, given: Value) -> Result<Value, ApiError> {
    let req: pb::DiscussTaskRequest = call.parse(given)?;
    discussed(call, "task", &req.workspace, task(&req.task)).await
}

/// DiscussEpic: an epic's own channel.
pub async fn discuss_epic(call: Call, given: Value) -> Result<Value, ApiError> {
    let req: pb::DiscussEpicRequest = call.parse(given)?;
    discussed(call, "epic", &req.workspace, epic(&req.epic)).await
}

// ---------------------------------------------------------------- move to another project

/// An item's row, as the move reads it.
pub(crate) struct Item {
    pub(crate) id: i64,
    pub(crate) level: String,
    pub(crate) reference: Option<String>,
    pub(crate) project: Option<i64>,
    pub(crate) revision: i64,
    pub(crate) archived: bool,
}

pub(crate) async fn read(call: &Call, n: i64) -> Result<Item, ApiError> {
    let r = call
        .db
        .query_one("SELECT id, level, ref, project_id, revision, archived_at IS NOT NULL FROM items WHERE id = $1", &[&n])
        .await?;
    Ok(Item {
        id: r.get(0),
        level: r.get(1),
        reference: r.get(2),
        project: r.get(3),
        revision: r.get(4),
        archived: r.get(5),
    })
}

/// Python's f-string of a ref that may be None.
pub(crate) fn said(r: &Option<String>) -> String {
    r.clone().unwrap_or_else(|| "None".into())
}

/// typed MoveTask / MoveEpic over items.py `edit_item` with `project` (and `parent`), then projects.py `transfer`: the
/// item and everything under it to another project, each keeping its id and getting a ref there (MB-625). An epic
/// given in the project it's in already only changes its parent: that's an update, Python's.
async fn moved(
    mut call: Call,
    level: &'static str,
    ws: &pb::WorkspaceRef,
    it: Pair<'_>,
    to: Pair<'_>,
    under: Pair<'_>,
    revision: Option<i32>,
) -> Result<Value, ApiError> {
    let refs = [(level, level, it, true), ("to", "project", to, true), ("epic", "epic", under, false)];
    let (w, n, keys) = start(&call, ws, &refs).await?;
    writer(&w)?;
    let it = read(&call, n).await?;
    let dest = read(&call, row(&call, w.id, keys[0].as_deref().unwrap_or_default()).await?).await?;
    let mut parent = None;
    if let Some(k) = &keys[1] {
        let p = read(&call, row(&call, w.id, k).await?).await?;
        if let Some(there) = p.project {
            if there != dest.id {
                return Err(bad(format!("parent: {} isn't in {}", said(&p.reference), said(&dest.reference))));
            }
        }
        parent = Some(p);
    }
    let moving = Some(dest.id) != it.project;
    if !moving && parent.is_some() {
        return Err(to_python("an epic in the project it's in already: a parent change"));
    }
    // If-Match: a revision that's digits (not a negative one) is checked
    if let Some(r) = revision.filter(|r| *r >= 0).map(i64::from).filter(|r| *r != it.revision) {
        let cur = it.revision;
        let mut e = ApiError::new(409, "conflict", format!("changed since revision {r}: it's at {cur} (revision {cur})"));
        e.headers.push(("etag", cur.to_string()));
        return Err(e);
    }
    if moving {
        if dest.archived {
            return Err(bad(format!("{} is archived: restore it first", said(&dest.reference))));
        }
        if let Some(p) = &parent {
            if p.level == "project" || p.project != Some(dest.id) {
                return Err(bad(format!("{} isn't an epic or task in {}", said(&p.reference), said(&dest.reference))));
            }
        }
    }
    let p = call.p.clone();
    let tx = call.write().await?;
    if moving {
        let refs = transfer(&tx, w.id, &it, &dest, parent.as_ref().map(|p| p.id), p.member_id).await?;
        let refs: Map<String, Value> = refs.into_iter().map(|(from, to)| (said(&from), to.into())).collect();
        let detail = json!({"to": dest.reference, "refs": refs});
        audit(&tx, &p, w.id, "item.transfer", &format!("item_{n}"), Some(detail)).await?;
    }
    touched(&tx, p.member_id, &[n]).await?;
    tx.commit().await?;
    answered(&call, &w, level, n).await
}

/// projects.py `transfer`, inside the transaction: the item and everything under it to `to`, each with the next ref
/// there (its old one kept in item_refs), its slug made free there, its sprint and milestone cleared, let go by the old
/// project's mirror, and a move in its history with its refs before and after. Each one's (ref before, ref after),
/// the item first.
pub(crate) async fn transfer(
    tx: &Tx<'_>,
    ws: i64,
    it: &Item,
    to: &Item,
    parent: Option<i64>,
    by: i64,
) -> Result<Vec<(Option<String>, String)>, ApiError> {
    let t = now();
    let old = match it.project {
        Some(pid) => tx.query_opt("SELECT ref FROM items WHERE id = $1", &[&pid]).await?,
        None => None,
    };
    let old = old.map_or("?".to_string(), |r| said(&r.get(0)));
    let to_ref = said(&to.reference);
    let reason: String = format!("Moved from {old} to {to_ref}").chars().take(1000).collect();
    let under = tx
        .query(
            "WITH RECURSIVE under(id, depth) AS (
                 SELECT CAST($1 AS BIGINT), 0
                 UNION ALL SELECT i.id, u.depth + 1 FROM items i JOIN under u ON i.parent_id = u.id WHERE u.depth < 100)
             SELECT id FROM under ORDER BY depth, id",
            &[&it.id],
        )
        .await?;
    let mut moved = vec![];
    for u in under {
        let n: i64 = u.get(0);
        let r = tx
            .query_one(
                "SELECT ref, slug, level, parent_id, state, category FROM items WHERE id = $1 FOR UPDATE",
                &[&n],
            )
            .await?;
        let (was, slug, lvl): (Option<String>, Option<String>, String) = (r.get(0), r.get(1), r.get(2));
        let (up, state, category): (Option<i64>, String, String) = (r.get(3), r.get(4), r.get(5));
        let reference = next_ref(tx, ws, to.id, &to_ref).await?;
        let mut free = slug.clone();
        if let Some(s) = &slug {
            let mut k = 1;
            while taken(tx, ws, &lvl, to.id, free.as_deref().unwrap_or(s), n).await? {
                k += 1;
                free = Some(format!("{s}-{k}"));
            }
        }
        if let Some(was) = was.as_deref().filter(|w| !w.is_empty()) {
            tx.execute(
                "INSERT INTO item_refs (workspace_id, ref, item_id, until) VALUES ($1, $2, $3, $4) \
                 ON CONFLICT (workspace_id, ref) DO UPDATE SET item_id = excluded.item_id, until = excluded.until",
                &[&ws, &was, &n, &now()],
            )
            .await?;
        }
        let up = if n == it.id { Some(parent.unwrap_or(to.id)) } else { up };
        tx.execute(
            "UPDATE items SET project_id = $1, ref = $2, slug = $3, parent_id = $4, sprint_id = NULL, \
             milestone_id = NULL, revision = revision + 1, updated_at = $5 WHERE id = $6",
            &[&to.id, &reference, &free, &up, &t, &n],
        )
        .await?;
        for m in tx.query("SELECT tool, remote_id FROM mirror_items WHERE item_id = $1", &[&n]).await? {
            let (tool, remote): (String, String) = (m.get(0), m.get(1));
            tx.execute(
                "INSERT INTO mirror_released (tool, remote_id, item_id, at) VALUES ($1, $2, $3, $4) \
                 ON CONFLICT (tool, remote_id) DO NOTHING",
                &[&tool, &remote, &n, &t],
            )
            .await?;
        }
        tx.execute("DELETE FROM mirror_items WHERE item_id = $1", &[&n]).await?;
        tx.execute("DELETE FROM mirror_pending WHERE item_id = $1", &[&n]).await?;
        tx.execute(
            "INSERT INTO item_moves (workspace_id, item_id, from_state, to_state, from_category, to_category, by_id, \
             reason, at, from_ref, to_ref) VALUES ($1, $2, $3, $3, $4, $4, $5, $6, $7, $8, $9)",
            &[&ws, &n, &state, &category, &by, &reason, &t, &was, &reference],
        )
        .await?;
        moved.push((was, reference));
    }
    Ok(moved)
}

/// projects.py `_next_ref`: the project's next ref, past any an item has or had (a ref is handed out once).
pub(crate) async fn next_ref(tx: &Tx<'_>, ws: i64, project: i64, key: &str) -> Result<String, ApiError> {
    loop {
        let sql = "UPDATE items SET counter = counter + 1 WHERE id = $1 RETURNING counter";
        let n: i64 = tx.query_one(sql, &[&project]).await?.get(0);
        let r = format!("{key}-{n}");
        let sql = "SELECT 1 FROM items WHERE workspace_id = $1 AND ref = $2 \
                   UNION ALL SELECT 1 FROM item_refs WHERE workspace_id = $1 AND ref = $2";
        if tx.query(sql, &[&ws, &r]).await?.is_empty() {
            return Ok(r);
        }
    }
}

/// projects.py `_taken`: a slug names one item in its file (an epic or task in its project).
pub(crate) async fn taken(tx: &Tx<'_>, ws: i64, level: &str, project: i64, slug: &str, but: i64) -> Result<bool, ApiError> {
    let row = if level == "epic" || level == "task" {
        let sql = "SELECT 1 FROM items WHERE project_id = $1 AND level IN ('epic', 'task') AND slug = $2 AND id != $3 LIMIT 1";
        tx.query_opt(sql, &[&project, &slug, &but]).await?
    } else {
        let sql = "SELECT 1 FROM items WHERE workspace_id = $1 AND level = $2 AND slug = $3 AND id != $4 LIMIT 1";
        tx.query_opt(sql, &[&ws, &level, &slug, &but]).await?
    };
    Ok(row.is_some())
}

/// MoveTask: a task to another project, under an epic there if one's given.
pub async fn move_task(call: Call, given: Value) -> Result<Value, ApiError> {
    let req: pb::MoveTaskRequest = call.parse(given)?;
    moved(call, "task", &req.workspace, task(&req.task), project(&req.to), epic(&req.epic), req.revision).await
}

/// MoveEpic: an epic to another project, with every task under it.
pub async fn move_epic(call: Call, given: Value) -> Result<Value, ApiError> {
    let req: pb::MoveEpicRequest = call.parse(given)?;
    moved(call, "epic", &req.workspace, epic(&req.epic), project(&req.to), None, req.revision).await
}
