//! TaskService's and EpicService's reads (projects_service.proto) as Python's core answers them: typed/projects.py
//! `listed` over server/v1/items.py `list_items`, tasks or epics in the manual order (rank), or with `query` the best
//! matches first in one page; and `got`, one by id or ref. Each as items.rs writes it.

use std::collections::HashMap;
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{json, Value};
use tokio_postgres::types::ToSql;

use crate::at_work::member_rules;
use crate::channels::prefix;
use crate::error::ApiError;
use crate::items::{typed, word, COLUMNS};
use crate::linked::linked;
use crate::workspace::{invalid, not_found, pattern, rules, Workspace};
use crate::Call;

type Arg = Box<dyn ToSql + Sync + Send>;
const OPEN: &str = "('triage', 'backlog', 'todo', 'active', 'review')"; // spec.OPEN_CATEGORIES
const LIVE: &str = "NOT EXISTS (SELECT 1 FROM items a WHERE a.id = i.project_id AND a.archived_at IS NOT NULL)";

/// A level's Ref rules (refs.proto TaskRef, EpicRef, ProjectRef) at `at`: an id or a name, each of its shape.
pub(crate) fn level_rules(found: &mut Vec<(String, String)>, at: &str, id: &str, name: &str, ids: &str, names: &str) {
    static ID_SHAPED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[a-z]+_[0-9]+$").unwrap());
    if !id.is_empty() {
        pattern(found, &format!("{at}.id"), id, &Regex::new(ids).unwrap());
    }
    if !name.is_empty() {
        pattern(found, &format!("{at}.name"), name, &Regex::new(names).unwrap());
        if ID_SHAPED.is_match(name) {
            found.push((format!("{at}.name"), "a name is never shaped like an id".into()));
        }
    }
    if id.is_empty() && name.is_empty() {
        found.push((at.into(), "give its id or its name".into()));
    }
}

/// projects.py `item`: an item of the workspace by `item_<n>` or by its ref (a past ref after live ones): its id
/// and level.
pub(crate) async fn item(call: &Call, ws: i64, key: &str) -> Result<Option<(i64, String)>, ApiError> {
    let digits = key.strip_prefix("item_").filter(|n| !n.is_empty() && n.chars().all(char::is_numeric));
    if digits.is_some_and(|n| !n.is_ascii()) {
        return Err(ApiError::to_python("tasks: an item number in digits past ASCII"));
    }
    let row = match digits {
        Some(n) => {
            let n: i64 = n.parse().map_err(|_| ApiError::to_python("tasks: an item number past 64 bits"))?;
            call.db.query_opt("SELECT id, level FROM items WHERE id = $1 AND workspace_id = $2", &[&n, &ws]).await?
        }
        None => {
            let sql = "SELECT id, level FROM items WHERE ref = $1 AND workspace_id = $2 \
                       UNION ALL (SELECT i.id, i.level FROM item_refs r JOIN items i ON i.id = r.item_id \
                                  WHERE r.workspace_id = $2 AND r.ref = $1 LIMIT 1) LIMIT 1";
            call.db.query_opt(sql, &[&key.to_uppercase(), &ws]).await?
        }
    };
    Ok(row.map(|r| (r.get(0), r.get(1))))
}

/// A level's Ref in the request as /v1's item key (refs.py `resolve`, then projects.py `Names.item`): a name looked
/// up first (404 when nothing has it or it's another level's, 422 for a pair that disagrees), then the key by its id,
/// a 404 when it's another level's item.
pub(crate) async fn key_of(
    call: &Call,
    ws: i64,
    at: &str,
    level: &str,
    id: &str,
    name: &str,
) -> Result<String, ApiError> {
    let id = named(call, ws, at, level, id, name).await?;
    key_for(call, ws, level, &id).await
}

/// refs.py `resolve` for one Ref: its id, from its name when it has one (404 when nothing has it or it's another
/// level's, 422 for a pair that disagrees).
pub(crate) async fn named(call: &Call, ws: i64, at: &str, level: &str, id: &str, name: &str) -> Result<String, ApiError> {
    let mut id = id.to_string();
    if !name.is_empty() {
        let Some((n, lvl)) = item(call, ws, name).await? else {
            return Err(ApiError::new(404, "not_found", format!("{at}: no {level} {name}")));
        };
        if prefix(&lvl) != prefix(level) {
            let it = format!("{}_{n}", prefix(&lvl));
            return Err(ApiError::new(404, "not_found", format!("{at}: no {level} {name} (it's {it})")));
        }
        let want = format!("{}_{n}", prefix(level));
        if !id.is_empty() && id != want {
            let said = format!("{name} is {want}, not {id}");
            let mut e = ApiError::new(422, "invalid_request", format!("{at}: {said}"));
            e.more.insert("violations".into(), json!([{"field": at, "message": said}]));
            return Err(e);
        }
        id = want;
    }
    Ok(id)
}

/// projects.py `Names.item` for a resolved id: the item's /v1 key, a 404 when it's another level's item.
pub(crate) async fn key_for(call: &Call, ws: i64, level: &str, id: &str) -> Result<String, ApiError> {
    let key = format!("item_{}", id.rsplit_once('_').map_or("", |(_, n)| n));
    if let Some((_, lvl)) = item(call, ws, &key).await? {
        if lvl != level {
            return Err(not_found(level));
        }
    }
    Ok(key)
}

/// items.py `search`: a number or ref matches refs as typed, words match titles, refs, labels and bodies; open first.
/// (where, its args, order by, its args)
fn search(q: &str) -> (Vec<String>, Vec<String>, String, Vec<String>) {
    static NUMBER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(?:([A-Za-z][A-Za-z0-9]*)-)?([0-9]+)$").unwrap());
    static WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[A-Za-z0-9_]+").unwrap());
    let open_first = format!("CASE WHEN i.category IN {OPEN} THEN 0 ELSE 1 END");
    let like = |w: &str| format!("%{}%", w.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_"));
    if let Some(m) = NUMBER.captures(q) {
        let n = &m[2];
        if let Some(key) = m.get(1) {
            let r = format!("{}-{n}", key.as_str().to_uppercase());
            let past =
                "i.id IN (SELECT r.item_id FROM item_refs r WHERE r.workspace_id = i.workspace_id AND r.ref = ?)";
            return (
                vec![format!("(UPPER(i.ref) LIKE ? OR {past})")],
                vec![format!("{r}%"), r.clone()],
                format!(
                    "CASE WHEN UPPER(i.ref) = ? OR {past} THEN 0 ELSE 1 END, {open_first}, LENGTH(i.ref), i.ref, i.id"
                ),
                vec![r.clone(), r],
            );
        }
        return (
            vec!["i.ref LIKE ?".into()],
            vec![format!("%-{n}%")],
            format!("CASE WHEN i.ref LIKE ? THEN 0 ELSE 1 END, {open_first}, LENGTH(i.ref), i.ref, i.id"),
            vec![format!("%-{n}")],
        );
    }
    let lower = q.to_lowercase();
    let words: Vec<&str> = WORD.find_iter(&lower).map(|m| m.as_str()).take(8).collect();
    if words.is_empty() {
        return (vec![], vec![], "i.rank, i.id".into(), vec![]);
    }
    let (mut wh, mut args, mut in_title) = (vec![], vec![], vec![]);
    for w in &words {
        wh.push(
            "(i.title ILIKE ? OR COALESCE(i.ref, '') ILIKE ? OR COALESCE(i.labels, '') ILIKE ? \
             OR COALESCE(i.body, '') ILIKE ?)"
                .to_string(),
        );
        args.extend(std::iter::repeat_n(like(w), 4));
        in_title.push("CASE WHEN i.title ILIKE ? THEN 1 ELSE 0 END");
    }
    let order = format!("{open_first}, ({}) DESC, i.updated_at DESC, i.id", in_title.join(" + "));
    (wh, args, order, words.iter().map(|w| like(w)).collect())
}

/// What one of list_items' runs adds for `member`: theirs as owner, as doer, or the caller's own.
#[derive(Default)]
struct Filters {
    owner: Option<String>,
    doer: Option<String>,
    mine: bool,
}

/// The filters every run shares, read from the request once.
struct Query {
    level: &'static str,
    kind: Option<String>,
    category: Option<&'static str>,
    sprint: Option<String>,
    milestone: Option<String>,
    project: Option<String>,
    parent: Option<String>,
    ready: bool,
    open: bool,
    closed_since: Option<f64>,
    q: Option<String>,
}

/// A member of the workspace by handle (items.py `member_id`): 400 when they aren't in it.
async fn member_in(call: &Call, w: &Workspace, handle: &str) -> Result<i64, ApiError> {
    let h = handle.trim_start_matches('@');
    let row = call
        .db
        .query_opt(
            "SELECT m.id FROM members m JOIN workspace_members wm ON wm.member_id = m.id \
             WHERE wm.workspace_id = $1 AND m.handle = $2",
            &[&w.id, &h.to_lowercase()],
        )
        .await?;
    row.map(|r| r.get(0)).ok_or_else(|| ApiError::bad(format!("no member @{h} in this workspace")))
}

/// items.py `list_items` for one level: a page of item ids in rank order (with `q`, the best first), and whether there's
/// more.
async fn list_items(
    call: &Call,
    w: &Workspace,
    q: &Query,
    f: &Filters,
    after: Option<&str>,
    limit: i64,
) -> Result<(Vec<(i64, String)>, bool), ApiError> {
    let mut wh: Vec<String> = vec!["i.workspace_id = ?".into()];
    let mut args: Vec<Arg> = vec![Box::new(w.id)];
    if q.project.is_none() && q.parent.is_none() {
        wh.push(LIVE.into());
    }
    if let Some(p) = &q.project {
        let (n, _) = item(call, w.id, p).await?.ok_or_else(|| not_found("item"))?;
        wh.push("i.project_id = ?".into());
        args.push(Box::new(n));
    }
    wh.push("i.level = ?".into());
    args.push(Box::new(q.level));
    for (col, v) in [("i.kind", q.kind.clone()), ("i.category", q.category.map(String::from))] {
        if let Some(v) = v.filter(|v| !v.is_empty()) {
            wh.push(format!("{col} = ?"));
            args.push(Box::new(v));
        }
    }
    if let Some(h) = f.owner.as_deref().filter(|h| !h.is_empty()) {
        wh.push("i.owner_id = ?".into());
        args.push(Box::new(member_in(call, w, h).await?));
    }
    if let Some(h) = f.doer.as_deref().filter(|h| !h.is_empty()) {
        wh.push("i.id IN (SELECT item_id FROM item_people WHERE role = 'doer' AND member_id = ?)".into());
        args.push(Box::new(member_in(call, w, h).await?));
    }
    if f.mine {
        wh.push(
            "(i.owner_id = ? OR i.id IN (SELECT item_id FROM item_people WHERE role = 'doer' AND member_id = ?))"
                .into(),
        );
        args.push(Box::new(call.p.member_id));
        args.push(Box::new(call.p.member_id));
    }
    if let Some(name) = q.sprint.as_deref().filter(|s| !s.is_empty()) {
        let sql = "SELECT id FROM sprints WHERE workspace_id = $1 AND name = $2 ORDER BY id DESC";
        let row = call.db.query(sql, &[&w.id, &name]).await?;
        let Some(row) = row.first() else { return Err(ApiError::bad(format!("no sprint {}", crate::py::repr(name)))) };
        wh.push("i.sprint_id = ?".into());
        args.push(Box::new(row.get::<_, i64>(0)));
    }
    if let Some(slug) = q.milestone.clone().filter(|s| !s.is_empty()) {
        wh.push("i.milestone_id IN (SELECT id FROM milestones WHERE slug = ? AND workspace_id = ?)".into());
        args.push(Box::new(slug));
        args.push(Box::new(w.id));
    }
    if let Some(p) = &q.parent {
        let (n, _) = item(call, w.id, p).await?.ok_or_else(|| not_found("item"))?;
        wh.push("i.parent_id = ?".into());
        args.push(Box::new(n));
    }
    if q.ready {
        wh.push(format!(
            "i.category IN {OPEN} AND i.held IS NULL AND NOT EXISTS (SELECT 1 FROM item_links l \
             JOIN items t ON t.id = l.target_id WHERE l.item_id = i.id AND l.kind = 'needs' AND t.category IN {OPEN})"
        ));
    }
    if q.open {
        wh.push(format!("i.category IN {OPEN}"));
    }
    if let Some(t) = q.closed_since {
        wh.push("i.closed_at >= ?".into());
        args.push(Box::new(t));
    }
    let (order, take) = if let Some(text) = q.q.as_deref().filter(|t| !t.trim().is_empty()) {
        let (found, found_args, order, order_args) = search(text.trim());
        wh.extend(found);
        args.extend(found_args.into_iter().chain(order_args).map(|a| Box::new(a) as Arg));
        (order, limit)
    } else {
        if let Some(a) = after {
            let (n, _) = item(call, w.id, a).await?.ok_or_else(|| not_found("item"))?;
            let rank: String = call.db.query_one("SELECT rank FROM items WHERE id = $1", &[&n]).await?.get(0);
            wh.push("(i.rank > ? OR (i.rank = ? AND i.id > ?))".into());
            args.extend([Box::new(rank.clone()) as Arg, Box::new(rank), Box::new(n)]);
        }
        ("i.rank, i.id".to_string(), limit + 1)
    };
    // `?` as Postgres' $n, in order
    let mut sql = format!("SELECT i.id, i.rank FROM items i WHERE {} ORDER BY {order} LIMIT {take}", wh.join(" AND "));
    let mut n = 0;
    while let Some(at) = sql.find('?') {
        n += 1;
        sql.replace_range(at..at + 1, &format!("${n}"));
    }
    let params: Vec<&(dyn ToSql + Sync)> = args.iter().map(|a| a.as_ref() as &(dyn ToSql + Sync)).collect();
    let mut rows: Vec<(i64, String)> =
        call.db.query(&sql, &params).await?.iter().map(|r| (r.get(0), r.get(1))).collect();
    let more = q.q.as_deref().is_none_or(|t| t.trim().is_empty()) && rows.len() as i64 > limit;
    rows.truncate(limit as usize);
    Ok((rows, more))
}

/// These tasks or epics as typed/projects.py `Typed.task` and `Typed.epic` write them, in this order: items.rs's Work,
/// and the level's own fields.
async fn items_out(call: &Call, w: &Workspace, level: &str, ids: &[i64]) -> Result<Vec<Value>, ApiError> {
    let sql = format!("SELECT {COLUMNS}, i.sprint_id, i.milestone_id, i.estimate FROM items i WHERE i.id = ANY($1)");
    let mut rows = call.db.query(&sql, &[&ids]).await?;
    rows.sort_by_key(|r| ids.iter().position(|n| *n == r.get::<_, i64>("id")));
    let mut t = typed(call, w, &rows).await?;
    let (mut past, mut dups) = (HashMap::<i64, Vec<String>>::new(), HashMap::<i64, i64>::new());
    for r in call.db.query("SELECT item_id, ref FROM item_refs WHERE item_id = ANY($1) ORDER BY until", &[&ids]).await?
    {
        past.entry(r.get(0)).or_default().push(r.get(1));
    }
    let sql = "SELECT item_id, target_id FROM item_links WHERE item_id = ANY($1) AND kind = 'duplicates' \
               AND target_id IS NOT NULL ORDER BY id";
    for r in call.db.query(sql, &[&ids]).await? {
        dups.entry(r.get(0)).or_insert(r.get(1));
    }
    let mut out = vec![];
    for (r, work) in rows.iter().zip(t.works.drain(..)) {
        let n: i64 = r.get("id");
        let mut o = json!({"id": format!("{level}_{n}"), "ref": r.get::<_, Option<String>>("ref").unwrap_or_default(),
                           "work": work, "rank": r.get::<_, String>("rank"), "pastRefs": past.remove(&n).unwrap_or_default()});
        if level == "epic" {
            o["progress"] = t.progress.remove(&n).unwrap_or_default().into();
        }
        if let Some(p) = r.get::<_, Option<i64>>("project_id") {
            o["project"] = json!({"id": format!("project_{p}")});
        }
        if let Some(parent) = r.get::<_, Option<i64>>("parent_id") {
            match (level, t.levels.get(&parent).map(String::as_str)) {
                ("task", Some("epic")) => o["epic"] = json!({"id": format!("epic_{parent}")}),
                ("task", Some("task")) => o["parentTask"] = json!({"id": format!("task_{parent}")}),
                ("epic", Some("epic")) => o["parentEpic"] = json!({"id": format!("epic_{parent}")}),
                _ => {}
            }
        }
        if let Some(s) = r.get::<_, Option<i64>>("sprint_id") {
            o["sprint"] = json!({"id": format!("sprint_{s}")});
        }
        if let Some(m) = r.get::<_, Option<i64>>("milestone_id") {
            o["milestone"] = json!({"id": format!("ms_{m}")});
        }
        if let Some(d) = dups.get(&n).filter(|_| level == "task") {
            o["duplicateOf"] = json!({"id": format!("task_{d}")});
        }
        let priority = r.get::<_, Option<String>>("priority").unwrap_or_default();
        if let Some(e) = word("pointman.v1.Task.Priority", "PRIORITY_", &priority)? {
            o["priority"] = e.into();
        }
        if let Some(e) = r.get::<_, Option<f64>>("estimate") {
            o["estimate"] = e.into();
        }
        out.push(o);
    }
    Ok(out)
}

/// What ListTasks and ListEpics ask, as one: each Ref as (field, level, id, name), in the request's field order.
struct Asked<'a> {
    level: &'static str,
    query: Option<String>,
    project: Option<(&'a str, &'a str)>,
    member: Option<Option<&'a pointman_types::pb::MemberRef>>,
    parents: Vec<(&'static str, &'static str, &'a str, &'a str)>,
    sprint: Option<&'a str>,
    milestone: Option<&'a str>,
    category: Option<i32>,
    closed: bool,
    kind: Option<String>,
    ready: bool,
    closed_since: Option<(i64, i32)>,
    after: Option<&'a str>,
    limit: Option<i32>,
}

/// ListTasks: the workspace's tasks, 100 a page unless given (1 to 500).
pub async fn list_tasks(call: Call, given: Value) -> Result<Value, ApiError> {
    let req: pointman_types::pb::ListTasksRequest = call.parse(given)?;
    let mut parents = vec![];
    if let Some(r) = req.epic.as_option() {
        parents.push(("epic", "epic", r.id.as_str(), r.name.as_str()));
    }
    if let Some(r) = req.parent_task.as_option() {
        parents.push(("parent_task", "task", r.id.as_str(), r.name.as_str()));
    }
    let asked = Asked {
        level: "task",
        query: req.query.clone(),
        project: req.project.as_option().map(|r| (r.id.as_str(), r.name.as_str())),
        member: req.member.is_set().then(|| req.member.as_option()),
        parents,
        sprint: req.sprint.as_option().map(|r| r.id.as_str()),
        milestone: req.milestone.as_option().map(|r| r.id.as_str()),
        category: req.category.as_ref().map(|c| c.to_i32()),
        closed: req.closed,
        kind: req.kind.clone(),
        ready: req.ready,
        closed_since: req.closed_since.as_option().map(|t| (t.seconds, t.nanos)),
        after: req.page.after.as_deref(),
        limit: req.page.limit,
    };
    listed(&call, &req.workspace, asked).await
}

/// ListEpics: the workspace's epics, 100 a page unless given (1 to 500).
pub async fn list_epics(call: Call, given: Value) -> Result<Value, ApiError> {
    let req: pointman_types::pb::ListEpicsRequest = call.parse(given)?;
    let asked = Asked {
        level: "epic",
        query: req.query.clone(),
        project: req.project.as_option().map(|r| (r.id.as_str(), r.name.as_str())),
        member: req.member.is_set().then(|| req.member.as_option()),
        parents: req
            .parent_epic
            .as_option()
            .map(|r| ("parent_epic", "epic", r.id.as_str(), r.name.as_str()))
            .into_iter()
            .collect(),
        sprint: None,
        milestone: req.milestone.as_option().map(|r| r.id.as_str()),
        category: req.category.as_ref().map(|c| c.to_i32()),
        closed: req.closed,
        kind: None,
        ready: false,
        closed_since: None,
        after: req.page.after.as_deref(),
        limit: req.page.limit,
    };
    listed(&call, &req.workspace, asked).await
}

/// typed/projects.py `listed(level)`.
async fn listed(call: &Call, ws: &pointman_types::pb::WorkspaceRef, a: Asked<'_>) -> Result<Value, ApiError> {
    let mut found = vec![];
    rules(&mut found, "workspace", ws);
    if a.query.as_ref().is_some_and(|q| q.chars().count() > 200) {
        found.push(("query".into(), "must be at most 200 characters".into()));
    }
    let item = r"^[A-Z][A-Z0-9]{0,9}-[1-9][0-9]{0,8}$";
    if let Some((id, name)) = a.project {
        level_rules(&mut found, "project", id, name, r"^project_[1-9][0-9]*$", r"^[A-Z][A-Z0-9]{1,9}$");
    }
    if let Some(m) = a.member {
        member_rules(&mut found, "member", m);
    }
    for (field, level, id, name) in &a.parents {
        level_rules(&mut found, field, id, name, &format!("^{level}_[1-9][0-9]*$"), item);
    }
    if let Some(id) = a.sprint {
        pattern(&mut found, "sprint.id", id, &Regex::new(r"^sprint_[1-9][0-9]*$").unwrap());
    }
    if let Some(id) = a.milestone {
        pattern(&mut found, "milestone.id", id, &Regex::new(r"^ms_[1-9][0-9]*$").unwrap());
    }
    invalid(found)?;
    let w = call.workspace(ws).await?;
    if a.query.as_deref().is_some_and(|q| !q.is_ascii()) {
        return Err(ApiError::to_python("tasks: a query past ASCII (Python's \\w and lower())"));
    }
    // refs.py `resolve`: names in the request looked up, by kind in the request's field order
    let project = match a.project {
        Some((id, name)) if !name.is_empty() => Some(key_of(call, w.id, "project", "project", id, name).await?),
        _ => None,
    };
    let member = match a.member.flatten() {
        Some(r) if !r.name.is_empty() => crate::members::resolve(call, "member", r).await?,
        _ => None,
    };
    let mut named = vec![];
    for (field, level, id, name) in &a.parents {
        named.push(if name.is_empty() { None } else { Some(key_of(call, w.id, field, level, id, name).await?) });
    }
    // typed/projects.py `page_of`
    let limit = i64::from(a.limit.unwrap_or(100));
    if !(1..=500).contains(&limit) {
        let mut e = ApiError::new(422, "invalid_request", "page.limit: 1 to 500");
        e.more.insert("violations".into(), json!([{"field": "page.limit", "message": "1 to 500"}]));
        return Err(e);
    }
    let category = a.category.map(|c| {
        ["", "triage", "backlog", "todo", "active", "review", "done", "dropped"].get(c as usize).copied().unwrap_or("")
    });
    // typed/projects.py `Names`: each by its id, as /v1 names it
    let mut q = Query {
        level: a.level,
        kind: a.kind.clone(),
        category: category.filter(|c| !c.is_empty()),
        sprint: None,
        milestone: None,
        project: None,
        parent: None,
        ready: a.ready,
        open: !a.closed && a.category.is_none() && a.closed_since.is_none(),
        closed_since: None,
        q: a.query.clone(),
    };
    if let Some((id, _)) = a.project {
        q.project = Some(match project {
            Some(k) => k,
            None => key_of(call, w.id, "project", "project", id, "").await?,
        });
    }
    for ((field, level, id, _), named) in a.parents.iter().zip(named) {
        q.parent = Some(match named {
            Some(k) => k,
            None => key_of(call, w.id, field, level, id, "").await?,
        });
    }
    let number = |id: &str| id.rsplit_once('_').and_then(|(_, n)| n.parse::<i64>().ok()).unwrap_or(0);
    if let Some(id) = a.sprint {
        let sql = "SELECT name FROM sprints WHERE id = $1 AND workspace_id = $2";
        let row = call.db.query_opt(sql, &[&number(id), &w.id]).await?;
        q.sprint = Some(row.ok_or_else(|| ApiError::bad(format!("no sprint {id}")))?.get(0));
    }
    if let Some((seconds, nanos)) = a.closed_since {
        let micros = seconds.checked_mul(1_000_000).map(|s| s + i64::from(nanos / 1000));
        let Some(start) = micros.filter(|m| m.unsigned_abs() <= 1 << 53).map(|m| m as f64 / 1e6) else {
            return Err(ApiError::to_python("tasks: a closed_since past what an f64 holds to the microsecond"));
        };
        q.closed_since = Some(start);
    }
    if let Some(id) = a.milestone {
        let sql = "SELECT slug FROM milestones WHERE id = $1 AND workspace_id = $2";
        let row = call.db.query_opt(sql, &[&number(id), &w.id]).await?;
        q.milestone = Some(row.ok_or_else(|| ApiError::bad(format!("no milestone {id}")))?.get(0));
    }
    let runs = match a.member {
        None => vec![Filters::default()],
        Some(r) => {
            let handle = match member {
                Some(h) => h,
                None => {
                    let id = r.map_or("", |r| r.id.as_str());
                    let sql = "SELECT m.handle FROM members m JOIN workspace_members wm ON wm.member_id = m.id \
                               WHERE m.id = $1 AND wm.workspace_id = $2";
                    let row = call.db.query_opt(sql, &[&number(id), &w.id]).await?;
                    let no = || ApiError::bad(format!("no member mem_{} in this workspace", number(id)));
                    row.ok_or_else(no)?.get(0)
                }
            };
            if handle == call.p.handle {
                vec![Filters { mine: true, ..Default::default() }]
            } else {
                vec![
                    Filters { owner: Some(handle.clone()), ..Default::default() },
                    Filters { doer: Some(handle), ..Default::default() },
                ]
            }
        }
    };
    let searching = q.q.is_some();
    let (mut rows, mut more) = (Vec::<(i64, String)>::new(), false);
    for f in &runs {
        let (got, next) = list_items(call, &w, &q, f, a.after, limit).await?;
        more |= next;
        for r in got {
            if !rows.iter().any(|(n, _)| *n == r.0) {
                rows.push(r);
            }
        }
    }
    if runs.len() > 1 && !searching {
        rows.sort_by(|a, b| a.1.as_bytes().cmp(b.1.as_bytes()).then(a.0.cmp(&b.0)));
    }
    more |= rows.len() as i64 > limit;
    rows.truncate(limit as usize);
    let ids: Vec<i64> = rows.iter().map(|r| r.0).collect();
    let items = items_out(call, &w, a.level, &ids).await?;
    let message = if a.level == "task" { "pointman.v1.Task" } else { "pointman.v1.Epic" };
    let held: Vec<(&Value, &str)> = items.iter().map(|t| (t, message)).collect();
    let cards = linked(call, &w, &held).await?;
    let mut out = json!({format!("{}s", a.level): items, "linked": cards});
    if let (true, false, Some(last)) = (more, searching, ids.last()) {
        out["page"] = json!({"next": format!("item_{last}")});
    }
    if a.level == "task" {
        call.answer::<pointman_types::pb::ListTasksResponse>(out)
    } else {
        call.answer::<pointman_types::pb::ListEpicsResponse>(out)
    }
}

/// projects.py `found`: the item `key` names, 404 when there's none, or it's another level's.
pub(crate) async fn found(call: &Call, ws: i64, level: &str, key: &str) -> Result<i64, ApiError> {
    match item(call, ws, key).await? {
        None => Err(not_found("item")),
        Some((_, lvl)) if lvl != level => Err(not_found(level)),
        Some((n, _)) => Ok(n),
    }
}

/// typed/projects.py `got(level)`: one task or epic by its id or ref, with what it links.
async fn got(
    call: &Call,
    ws: &pointman_types::pb::WorkspaceRef,
    level: &'static str,
    r: Option<(&str, &str)>,
) -> Result<Value, ApiError> {
    let mut found_ = vec![];
    rules(&mut found_, "workspace", ws);
    match r {
        None => found_.push((level.into(), "value is required".into())),
        Some((id, name)) => level_rules(
            &mut found_,
            level,
            id,
            name,
            &format!("^{level}_[1-9][0-9]*$"),
            r"^[A-Z][A-Z0-9]{0,9}-[1-9][0-9]{0,8}$",
        ),
    }
    invalid(found_)?;
    let w = call.workspace(ws).await?;
    let (id, name) = r.unwrap_or_default();
    let key = key_of(call, w.id, level, level, id, name).await?;
    let n = found(call, w.id, level, &key).await?;
    answered(call, &w, level, n).await
}

/// Item `n` as its level's message.
pub(crate) async fn item_out(call: &Call, w: &Workspace, level: &str, n: i64) -> Result<Value, ApiError> {
    items_out(call, w, level, &[n]).await?.pop().ok_or_else(|| not_found("item"))
}

/// typed/projects.py `one`: a task or epic as its level's Get answers it, with what it links (each call that changes
/// one answers it so).
pub(crate) async fn answered(call: &Call, w: &Workspace, level: &str, n: i64) -> Result<Value, ApiError> {
    let one = item_out(call, w, level, n).await?;
    let message = if level == "task" { "pointman.v1.Task" } else { "pointman.v1.Epic" };
    let cards = linked(call, w, &[(&one, message)]).await?;
    let out = json!({level: one, "linked": cards});
    if level == "task" {
        call.answer::<pointman_types::pb::GetTaskResponse>(out)
    } else {
        call.answer::<pointman_types::pb::GetEpicResponse>(out)
    }
}

/// GetTask: one task, by id or ref.
pub async fn get_task(call: Call, given: Value) -> Result<Value, ApiError> {
    let req: pointman_types::pb::GetTaskRequest = call.parse(given)?;
    got(&call, &req.workspace, "task", req.task.as_option().map(|r| (r.id.as_str(), r.name.as_str()))).await
}

/// GetEpic: one epic, by id or ref.
pub async fn get_epic(call: Call, given: Value) -> Result<Value, ApiError> {
    let req: pointman_types::pb::GetEpicRequest = call.parse(given)?;
    got(&call, &req.workspace, "epic", req.epic.as_option().map(|r| (r.id.as_str(), r.name.as_str()))).await
}
