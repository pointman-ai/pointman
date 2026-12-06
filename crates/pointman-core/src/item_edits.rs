//! TaskService's and EpicService's Create and Update (projects_service.proto) as Python's core makes them:
//! typed/projects.py `created` and `updated` over server/v1/items.py `new_item` and `edit_item` and server/projects.py
//! `create` and `update`, row for row. The Rust core makes only what Python would make: a request Python refuses, or
//! one with a field only Python's takes (a sprint, a milestone, `x`), or words only Python's reads (text_refs), goes
//! to Python, decided before the writer lock from what Python reads before its transaction. What only the lock shows
//! (a slug taken since, a parent that would put it under itself) is handed over there, before anything is written.

use std::collections::HashSet;
use std::sync::LazyLock;

use deadpool_postgres::GenericClient;
use regex::Regex;
use serde_json::{json, Map, Value};
use tokio_postgres::types::ToSql;

use crate::error::ApiError;
use crate::groups::between;
use crate::item_writes::{next_ref, read, taken, touched, transfer, writer, Item};
use crate::machines::audit;
use crate::tasks::{answered, found, item, key_for, level_rules, named};
use crate::workspace::{invalid, rules, Workspace};
use crate::{now, py, text_refs, Call, Timed, Tx};

use pointman_types::pb;

type Arg = Box<dyn ToSql + Sync + Send>;

static REF: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Z][A-Z0-9]{0,9}-[1-9][0-9]{0,8}$").unwrap());
static KEY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Z][A-Z0-9]{1,9}$").unwrap());
static HANDLE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[a-z0-9][a-z0-9_-]{0,31}$").unwrap());
static SLUG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[a-z0-9][a-z0-9_-]*$").unwrap());
static ID_SHAPED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[a-z]+_[0-9]+$").unwrap());
static ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(mem|task|epic|project|init)_([1-9][0-9]{0,17})$").unwrap());

// a Task's and an Epic's fields /v1 takes (typed/projects.py WORK and OWN), as the standard JSON names them
const WORK: &[&str] = &[
    "title", "body", "kind", "owner", "doers", "reviewers", "labels", "needs", "relates", "links", "doneWhen", "start",
    "target", "deadline", "why", "held", "slug", "appetite", "hill",
];
const OWN_TASK: &[&str] = &["epic", "parentTask", "duplicateOf", "priority", "estimate"];
const OWN_EPIC: &[&str] = &["parentEpic", "priority", "estimate"];

fn python<T>(what: &str) -> Result<T, ApiError> {
    Err(ApiError::to_python(&format!("item edits: {what}")))
}

fn own(level: &str) -> &'static [&'static str] {
    if level == "task" {
        OWN_TASK
    } else {
        OWN_EPIC
    }
}

/// A Ref's id and name in the standard JSON.
fn halves(r: &Value) -> (&str, &str) {
    (r["id"].as_str().unwrap_or(""), r["name"].as_str().unwrap_or(""))
}

/// A MemberRef as the member it names here, when Python finds the same one (refs.resolve, Names.handle, then items.py
/// `member_id`): a handle as written, or an id of the workspace's.
async fn member(call: &Call, ws: i64, r: &Value) -> Result<i64, ApiError> {
    let sql = "SELECT m.id FROM members m JOIN workspace_members wm ON wm.member_id = m.id \
               WHERE wm.workspace_id = $1 AND ";
    let row = match halves(r) {
        ("", name) if HANDLE.is_match(name) => {
            call.db.query_opt(&format!("{sql}m.handle = $2"), &[&ws, &name]).await?
        }
        (id, "") => match ID.captures(id).filter(|c| &c[1] == "mem").and_then(|c| c[2].parse::<i64>().ok()) {
            Some(n) => call.db.query_opt(&format!("{sql}m.id = $2"), &[&ws, &n]).await?,
            None => None,
        },
        _ => None,
    };
    match row {
        Some(r) => Ok(r.get(0)),
        None => python("a member Python names otherwise, or refuses"),
    }
}

/// A Ref to an item (a level's, or any for an ItemRef) as the item it names here, when Python finds the same one.
async fn item_of(call: &Call, ws: i64, r: &Value, level: Option<&str>) -> Result<i64, ApiError> {
    let got = match halves(r) {
        (id, "") => match ID.captures(id).filter(|c| &c[1] != "mem") {
            Some(c) => {
                let lvl = if &c[1] == "init" { "initiative" } else { &c[1] };
                let n: i64 = c[2].parse().unwrap_or(0);
                let sql = "SELECT level FROM items WHERE id = $1 AND workspace_id = $2";
                let row = call.db.query_opt(sql, &[&n, &ws]).await?;
                row.filter(|r| r.get::<_, String>(0) == lvl).map(|_| (n, lvl.to_string()))
            }
            None => None,
        },
        ("", name) if REF.is_match(name) || KEY.is_match(name) => item(call, ws, name).await?,
        _ => None,
    };
    match got {
        Some((n, lvl)) if level.is_none_or(|l| l == lvl) => Ok(n),
        _ => python("an item Python names otherwise, or refuses"),
    }
}

/// A google.type.Date as YYYY-MM-DD (typed/projects.py `ymd`), when it's a day on the calendar.
fn ymd(d: &Value) -> Option<String> {
    let part = |k: &str| d.get(k).map_or(Some(0), Value::as_i64);
    let (y, m, day) = (part("year")?, part("month")?, part("day")?);
    let leap = y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
    let days = [31, if leap { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    let ok = (1..=9999).contains(&y) && (1..=12).contains(&m) && day >= 1 && day <= days[(m - 1) as usize];
    ok.then(|| format!("{y:04}-{m:02}-{day:02}"))
}

/// An enum's value as /v1's word (typed/projects.py `word`): PRIORITY_HIGH as high, its zero as none.
fn word(v: &Value, prefix: &str) -> Result<Option<String>, ApiError> {
    match v.as_str().and_then(|s| s.strip_prefix(prefix)) {
        Some("UNSPECIFIED") => Ok(None),
        Some(w) => Ok(Some(w.to_lowercase())),
        None => python("an enum value its words haven't"),
    }
}

/// What a Task's or Epic's message gives, as typed/projects.py `v1_fields` hands /v1 it: `None` clears.
#[derive(Default)]
struct Fields {
    cols: Vec<(&'static str, Arg)>,
    texts: Map<String, Value>, // title, kind, slug and body as given, for the checks
    people: Vec<(&'static str, Vec<i64>)>,
    relations: Vec<(&'static str, Vec<i64>)>,
    links: Option<Vec<String>>,
    parent: Option<Option<i64>>,
    owner: Option<i64>,
}

impl Fields {
    fn has(&self, col: &str) -> bool {
        self.cols.iter().any(|(c, _)| *c == col)
    }
    fn relation(&self, kind: &str) -> bool {
        self.relations.iter().any(|(k, _)| *k == kind)
    }
    /// The items and members it names (its links' targets, its owner and people).
    fn named(&self) -> (Vec<i64>, Vec<i64>) {
        let people = self.people.iter().flat_map(|(_, ids)| ids.iter().copied());
        (self.relations.iter().flat_map(|(_, ts)| ts.iter().copied()).collect(), self.owner.into_iter().chain(people).collect())
    }
}

type Kind = (String, Vec<(String, String)>);

/// What a create or an update read before the writer lock, which Python reads under its own: the item's revision (an
/// update's), its parent and the project that's in, a project it moves to still open, the items and members it names
/// still here, its kind's level and states.
#[derive(Default)]
struct Read {
    revision: Option<(i64, i64)>,
    parent: Option<(i64, Option<i64>)>,
    open: Option<i64>,
    items: Vec<i64>,
    members: Vec<i64>,
    kind: Option<(String, Kind)>,
}

impl Read {
    /// Whether it all holds under the lock: when it doesn't, the call is handed to Python (`tx.hand_over`), which
    /// reads it all there.
    async fn holds(&self, tx: &Tx<'_>, ws: i64) -> Result<bool, ApiError> {
        let one = |sql: &'static str, n: i64| async move { tx.query_opt(sql, &[&n]).await };
        if let Some((n, rev)) = self.revision {
            if one("SELECT revision FROM items WHERE id = $1", n).await?.map(|r| r.get::<_, i64>(0)) != Some(rev) {
                return Ok(false);
            }
        }
        if let Some((p, project)) = self.parent {
            if one("SELECT project_id FROM items WHERE id = $1", p).await?.map(|r| r.get::<_, Option<i64>>(0)) != Some(project) {
                return Ok(false);
            }
        }
        if let Some(n) = self.open {
            if one("SELECT 1 FROM items WHERE id = $1 AND archived_at IS NULL", n).await?.is_none() {
                return Ok(false);
            }
        }
        let (items, members) = (dedup(&self.items), dedup(&self.members));
        let sql = "SELECT COUNT(*) FROM items WHERE workspace_id = $1 AND id = ANY($2)";
        if tx.query_one(sql, &[&ws, &items]).await?.get::<_, i64>(0) != items.len() as i64 {
            return Ok(false);
        }
        let sql = "SELECT COUNT(*) FROM workspace_members WHERE workspace_id = $1 AND member_id = ANY($2)";
        if tx.query_one(sql, &[&ws, &members]).await?.get::<_, i64>(0) != members.len() as i64 {
            return Ok(false);
        }
        Ok(match &self.kind {
            Some((name, k)) => kind_of(tx, ws, name).await?.as_ref() == Some(k),
            None => true,
        })
    }
}

fn json_list(v: &[String]) -> Option<String> {
    (!v.is_empty()).then(|| py::dumps(&json!(v), true))
}

/// v1_fields: the fields `names` names in `msg` (with `work` under it), each as /v1 takes it, its own checks (_check's,
/// protovalidate's, pydantic's) passed or the call goes to Python.
async fn fields(call: &Call, ws: i64, _level: &str, msg: &Value, names: &[String]) -> Result<Fields, ApiError> {
    let mut f = Fields::default();
    let strs = |v: Option<&Value>| -> Vec<String> {
        v.and_then(Value::as_array).map_or(vec![], |a| a.iter().filter_map(|s| s.as_str().map(String::from)).collect())
    };
    for name in names {
        let holder = if WORK.contains(&name.as_str()) { &msg["work"] } else { msg };
        let v = holder.get(name.as_str());
        let text = |v: Option<&Value>| v.and_then(Value::as_str).map(String::from);
        match name.as_str() {
            "owner" => {
                let id = match v {
                    Some(r) => Some(member(call, ws, r).await?),
                    None => None,
                };
                f.owner = id;
                f.cols.push(("owner_id", Box::new(id)));
            }
            "doers" | "reviewers" => {
                let mut ids = vec![];
                for r in v.and_then(Value::as_array).into_iter().flatten() {
                    ids.push(member(call, ws, r).await?);
                }
                f.people.push((if name == "doers" { "doer" } else { "reviewer" }, ids));
            }
            "needs" | "relates" => {
                let mut ids = vec![];
                for r in v.and_then(Value::as_array).into_iter().flatten() {
                    ids.push(item_of(call, ws, r, None).await?);
                }
                f.relations.push((if name == "needs" { "needs" } else { "relates" }, ids));
            }
            "duplicateOf" => {
                let ids = match v {
                    Some(r) => vec![item_of(call, ws, r, Some("task")).await?],
                    None => vec![],
                };
                f.relations.push(("duplicates", ids));
            }
            "epic" | "parentTask" | "parentEpic" => match v {
                Some(r) => {
                    let lvl = if name == "parentTask" { "task" } else { "epic" };
                    f.parent = Some(Some(item_of(call, ws, r, Some(lvl)).await?));
                }
                None if f.parent.is_none() => f.parent = Some(None),
                None => {}
            },
            "start" | "target" | "deadline" => {
                let day = match v {
                    Some(d) => match ymd(d) {
                        Some(day) => Some(day),
                        None => return python("a date that's no day"),
                    },
                    None => None,
                };
                f.cols.push((if name == "start" { "start" } else if name == "target" { "target" } else { "deadline" },
                             Box::new(day)));
            }
            "hill" | "priority" => {
                let w = match v {
                    Some(v) => word(v, if name == "hill" { "HILL_" } else { "PRIORITY_" })?,
                    None => None,
                };
                f.cols.push((if name == "hill" { "hill" } else { "priority" }, Box::new(w)));
            }
            "estimate" => {
                let e = v.map(|e| e.as_f64().filter(|e| (0.0..=1000.0).contains(e)));
                if e.is_some_and(|e| e.is_none()) {
                    return python("an estimate protovalidate refuses");
                }
                f.cols.push(("estimate", Box::new(e.flatten())));
            }
            "labels" | "doneWhen" => {
                let list = strs(v);
                f.cols.push((if name == "labels" { "labels" } else { "done_when" }, Box::new(json_list(&list))));
            }
            "links" => f.links = Some(strs(v)),
            "title" | "kind" => {
                f.texts.insert(name.clone(), text(v).unwrap_or_default().into());
            }
            "body" | "slug" | "why" | "held" | "appetite" => {
                let t = text(v);
                if matches!(name.as_str(), "body" | "slug") {
                    f.texts.insert(name.clone(), t.clone().map_or(Value::Null, Value::from));
                }
                if name != "slug" {
                    let col = match name.as_str() {
                        "body" => "body",
                        "why" => "why",
                        "held" => "held",
                        _ => "appetite",
                    };
                    f.cols.push((col, Box::new(t)));
                }
            }
            _ => return python("a field only Python's core takes, or refuses"),
        }
    }
    // pydantic's limits and _check's rules (title 1–300, body up to 100 000, a slug's shape)
    let chars = |k: &str| f.texts.get(k).and_then(Value::as_str).map(|s| s.chars().count());
    if f.texts.contains_key("title") && !chars("title").is_some_and(|n| (1..=300).contains(&n)) {
        return python("a title pydantic refuses");
    }
    if chars("body").is_some_and(|n| n > 100_000) {
        return python("a body pydantic refuses");
    }
    if let Some(slug) = f.texts.get("slug") {
        match slug.as_str() {
            Some(s) if SLUG.is_match(s) && s.len() <= 64 && !ID_SHAPED.is_match(s) => {}
            _ => return python("a slug _check refuses"),
        }
    }
    if f.texts.get("kind").is_some_and(|k| k.as_str().is_some_and(str::is_empty)) {
        return python("no kind: _check refuses it");
    }
    if let Some(body) = f.texts.get("body").and_then(Value::as_str) {
        if let Some(why) = text_refs::python_only(body) {
            return python(why);
        }
    }
    Ok(f)
}

/// projects.py `kind`, `like` worked out: its level and its states (name, category); none where Python refuses it.
pub(crate) async fn kind_of<C: GenericClient>(db: &Timed<C>, ws: i64, name: &str) -> Result<Option<(String, Vec<(String, String)>)>, ApiError> {
    let task = json!({"level": "task", "states": [
        {"name": "Triage", "category": "triage"}, {"name": "Backlog", "category": "backlog"},
        {"name": "Todo", "category": "todo"}, {"name": "In progress", "category": "active"},
        {"name": "In review", "category": "review"}, {"name": "Done", "category": "done"},
        {"name": "Canceled", "category": "dropped"}]});
    let epic = json!({"level": "epic", "states": [
        {"name": "Shaping", "category": "backlog"}, {"name": "Planned", "category": "todo"},
        {"name": "Building", "category": "active"}, {"name": "Done", "category": "done"},
        {"name": "Dropped", "category": "dropped"}]});
    let (mut spec, mut seen, mut next) = (Map::new(), HashSet::new(), Some(name.to_string()));
    while let Some(name) = next.take().filter(|n| !n.is_empty() && seen.insert(n.clone())) {
        let row = db.query_opt("SELECT spec FROM kinds WHERE workspace_id = $1 AND name = $2", &[&ws, &name]).await?;
        let mine = match row {
            Some(r) => serde_json::from_str(&r.get::<_, String>(0)).unwrap_or(Value::Null),
            None => match name.as_str() {
                "task" => task.clone(),
                "bug" | "feature" => json!({"like": "task"}),
                "epic" => epic.clone(),
                _ => return Ok(None), // (a project's or an initiative's: never a task's or an epic's)
            },
        };
        let Value::Object(mine) = mine else { return Ok(None) };
        next = match mine.get("like") {
            Some(Value::String(s)) => Some(s.clone()),
            None | Some(Value::Null) => None,
            _ => return Ok(None),
        };
        for (k, v) in mine {
            spec.entry(k).or_insert(v);
        }
    }
    let level = spec.get("level").and_then(Value::as_str).map(String::from);
    let states: Option<Vec<(String, String)>> = spec.get("states").and_then(Value::as_array).map(|a| {
        a.iter().filter_map(|s| Some((s["name"].as_str()?.to_string(), s["category"].as_str()?.to_string()))).collect()
    });
    match (level, states) {
        (Some(l), Some(s)) if !s.is_empty() && spec["states"].as_array().is_some_and(|a| a.len() == s.len()) => {
            Ok(Some((l, s)))
        }
        _ => Ok(None),
    }
}

/// The JSON names a Task's or Epic's message gives (typed/projects.py `given` with no mask), in /v1's order.
fn given(level: &str, msg: &Value) -> Vec<String> {
    WORK.iter()
        .filter(|n| msg["work"].get(**n).is_some())
        .chain(own(level).iter().filter(|n| msg.get(**n).is_some()))
        .map(|n| n.to_string())
        .collect()
}

/// Whether the message names anything outside /v1's fields (an output's field set on the way in, a sprint): Python's.
fn strays(level: &str, msg: &Value) -> bool {
    let off = |o: &Value, known: &[&str]| o.as_object().is_some_and(|o| o.keys().any(|k| !known.contains(&k.as_str())));
    off(&msg["work"], WORK) || off(msg, &[own(level), &["work"]].concat())
}

/// _relations: each kind's links replaced, then the links' URLs, as projects.py writes them.
async fn relations(tx: &Tx<'_>, n: i64, f: &Fields) -> Result<(), ApiError> {
    for kind in ["needs", "relates", "duplicates"] {
        let Some((_, targets)) = f.relations.iter().find(|(k, _)| *k == kind) else { continue };
        tx.execute("DELETE FROM item_links WHERE item_id = $1 AND kind = $2", &[&n, &kind]).await?;
        for t in dedup(targets) {
            tx.execute(
                "INSERT INTO item_links (item_id, kind, target_id, created_at) VALUES ($1, $2, $3, $4)",
                &[&n, &kind, &t, &now()],
            )
            .await?;
        }
    }
    if let Some(links) = &f.links {
        tx.execute("DELETE FROM item_links WHERE item_id = $1 AND kind = 'link'", &[&n]).await?;
        for url in dedup(links) {
            let url: String = url.chars().take(2000).collect();
            tx.execute(
                "INSERT INTO item_links (item_id, kind, url, created_at) VALUES ($1, 'link', $2, $3)",
                &[&n, &url, &now()],
            )
            .await?;
        }
    }
    Ok(())
}

/// _people: each role given replaced, as projects.py writes them.
async fn people(tx: &Tx<'_>, n: i64, f: &Fields) -> Result<(), ApiError> {
    for role in ["doer", "reviewer"] {
        let Some((_, ids)) = f.people.iter().find(|(r, _)| *r == role) else { continue };
        tx.execute("DELETE FROM item_people WHERE item_id = $1 AND role = $2", &[&n, &role]).await?;
        for m in dedup(ids) {
            tx.execute("INSERT INTO item_people (item_id, member_id, role) VALUES ($1, $2, $3)", &[&n, &m, &role])
                .await?;
        }
    }
    Ok(())
}

/// Python's dict.fromkeys: each once, first place kept.
fn dedup<T: Clone + Eq + std::hash::Hash>(v: &[T]) -> Vec<T> {
    let mut seen = HashSet::new();
    v.iter().filter(|x| seen.insert((*x).clone())).cloned().collect()
}

/// A create's or update's workspace, and the caller's writer check (a guest's goes to Python, which refuses it).
async fn start(call: &Call, ws: &pb::WorkspaceRef) -> Result<Workspace, ApiError> {
    let mut broken = vec![];
    rules(&mut broken, "workspace", ws);
    invalid(broken)?;
    let w = call.workspace(ws).await?;
    if writer(&w).is_err() {
        return python("a guest's change: Python refuses it");
    }
    Ok(w)
}

// ---------------------------------------------------------------- create

/// typed `created` over items.py `new_item` and projects.py `create`: a task or epic under its project (or an epic or
/// task there), the next ref there, its kind's first state (or `state`); then `relates`, in a second transaction.
async fn created(mut call: Call, level: &'static str, j: Value, ws: &pb::WorkspaceRef) -> Result<Value, ApiError> {
    let w = start(&call, ws).await?;
    let msg = j.get(level).cloned().unwrap_or_else(|| json!({}));
    if strays(level, &msg) || (msg.get("epic").is_some() && msg.get("parentTask").is_some()) {
        return python("a field Python's core takes alone, or refuses");
    }
    let Some(project) = j.get("project") else { return python("no project: protovalidate refuses it") };
    let project = item_of(&call, w.id, project, Some("project")).await?;
    let mut f = fields(&call, w.id, level, &msg, &given(level, &msg)).await?;
    let Some(title) = f.texts.get("title").and_then(Value::as_str).map(String::from) else {
        return python("no title: pydantic refuses it");
    };
    let relates = f.relations.iter().position(|(k, _)| *k == "relates").map(|i| f.relations.remove(i).1);
    f.relations.retain(|(k, _)| *k != "duplicates");
    let parent = match f.parent.flatten() {
        Some(p) => {
            let under = read(&call, p).await?;
            if under.project != Some(project) {
                return python("a parent in another project");
            }
            p
        }
        None => project,
    };
    let kind = f.texts.get("kind").and_then(Value::as_str).unwrap_or(level).to_string();
    let Some((lvl, states)) = kind_of(&call.db, w.id, &kind).await? else { return python("a kind Python refuses") };
    let (mut items, members) = f.named();
    items.extend(relates.iter().flatten().copied().chain([project]));
    let read = Read {
        parent: (parent != project).then_some((parent, Some(project))),
        items,
        members,
        kind: Some((kind.clone(), (lvl.clone(), states.clone()))),
        ..Read::default()
    };
    let state = match j.get("state").and_then(Value::as_str) {
        Some(to) => states
            .iter()
            .find(|s| s.0.to_lowercase() == to.to_lowercase())
            .or_else(|| states.iter().find(|s| s.1 == to)),
        None => ["backlog", "todo"].iter().find_map(|c| states.iter().find(|s| s.1 == *c)).or(states.first()),
    };
    let (Some((state, category)), true) = (state.cloned(), lvl == level) else {
        return python("a state or kind Python refuses");
    };
    let key: String = call.db.query_one("SELECT ref FROM items WHERE id = $1", &[&project]).await?.get(0);
    let slug = f.texts.get("slug").and_then(Value::as_str).map(String::from);
    let body = f.texts.get("body").and_then(Value::as_str).filter(|b| !b.is_empty()).map(String::from);
    let (me, wrote) = (call.p.member_id, call.wrote.clone());
    let tx = call.write().await?;
    if !read.holds(&tx, w.id).await? {
        return Err(tx.hand_over(&wrote, "item edits: what it names changed before the lock").await);
    }
    let slug = match slug {
        Some(s) if taken(&tx, w.id, level, project, &s, 0).await? => {
            return Err(tx.hand_over(&wrote, &format!("item edits: slug {s} is taken")).await);
        }
        Some(s) => s,
        None => slug_for(&tx, w.id, level, project, &title).await?,
    };
    let reference = next_ref(&tx, w.id, project, &key).await?;
    let max: Option<String> = tx.query_one("SELECT MAX(rank) FROM items WHERE workspace_id = $1", &[&w.id]).await?.get(0);
    let rank = between(max.as_deref(), None).unwrap_or_default();
    let t = now();
    let mut cols: Vec<(&str, Arg)> = vec![];
    for col in ["body", "owner_id", "priority", "estimate", "start", "target", "deadline", "why", "appetite", "hill",
                "held", "labels", "done_when"] {
        match f.cols.iter().position(|(c, _)| *c == col) {
            Some(i) => cols.push((col, f.cols.remove(i).1)),
            None if col == "owner_id" => cols.push((col, Box::new(None::<i64>))),
            None if col == "estimate" => cols.push((col, Box::new(None::<f64>))),
            None => cols.push((col, Box::new(None::<String>))),
        }
    }
    for col in ["lead_id", "sprint_id", "milestone_id"] {
        cols.push((col, Box::new(None::<i64>)));
    }
    for col in ["team", "goal", "extra"] {
        cols.push((col, Box::new(None::<String>)));
    }
    cols.push(("parent_id", Box::new(Some(parent))));
    if category == "done" || category == "dropped" {
        cols.push(("outcome", Box::new(if category == "done" { "completed" } else { "not_planned" })));
        cols.push(("closed_at", Box::new(now())));
    }
    if category == "todo" {
        cols.push(("todo_at", Box::new(t)));
    }
    let fixed: Vec<Arg> = vec![
        Box::new(w.id), Box::new(level), Box::new(kind), Box::new(reference), Box::new(slug), Box::new(project),
        Box::new(title), Box::new(state), Box::new(category), Box::new(rank), Box::new(me), Box::new(t), Box::new(t),
    ];
    let names: Vec<&str> = cols.iter().map(|(c, _)| *c).collect();
    let marks: Vec<String> = (1..=fixed.len() + cols.len()).map(|i| format!("${i}")).collect();
    let sql = format!(
        "INSERT INTO items (workspace_id, level, kind, ref, slug, project_id, title, state, category, rank, \
         created_by, created_at, updated_at, {}) VALUES ({}) RETURNING id",
        names.join(", "),
        marks.join(", ")
    );
    let args: Vec<&(dyn ToSql + Sync)> =
        fixed.iter().chain(cols.iter().map(|(_, a)| a)).map(|a| a.as_ref() as &(dyn ToSql + Sync)).collect();
    let n: i64 = tx.query_one(&sql, &args).await?.get(0);
    let mut f = f;
    for role in ["doer", "reviewer"] {
        if !f.people.iter().any(|(r, _)| *r == role) {
            f.people.push((role, vec![]));
        }
    }
    people(&tx, n, &f).await?;
    if !f.relation("needs") {
        f.relations.push(("needs", vec![]));
    }
    if f.links.is_none() {
        f.links = Some(vec![]);
    }
    relations(&tx, n, &f).await?;
    if let Some(body) = &body {
        text_refs::store_refs(&tx, w.id, "item", n, body).await?;
    }
    touched(&tx, me, &[n]).await?;
    tx.commit().await?;
    if let Some(targets) = relates.filter(|r| !r.is_empty()) {
        // items.py `edit_item(relates=…)`, as typed `created` makes it: its own transaction
        let tx = call.write().await?;
        let f = Fields { relations: vec![("relates", targets)], ..Fields::default() };
        relations(&tx, n, &f).await?;
        tx.execute("UPDATE items SET revision = revision + 1, updated_at = $1 WHERE id = $2", &[&now(), &n]).await?;
        touched(&tx, me, &[n]).await?;
        tx.commit().await?;
    }
    answered(&call, &w, level, n).await
}

/// projects.py `_slug_for`: a slug from the title, free in its project ("Core model" as core-model, then -2…).
async fn slug_for(tx: &Tx<'_>, ws: i64, level: &str, project: i64, title: &str) -> Result<String, ApiError> {
    static NOT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[^a-z0-9]+").unwrap());
    let lower = NOT.replace_all(&title.to_lowercase(), "-").trim_matches('-').to_string();
    let cut: String = lower.chars().take(40).collect();
    let base = match cut.trim_matches('-') {
        "" => level.to_string(),
        b => b.to_string(),
    };
    let (mut slug, mut k) = (base.clone(), 1);
    while taken(tx, ws, level, project, &slug, 0).await? {
        k += 1;
        slug = format!("{base}-{k}");
    }
    Ok(slug)
}

/// CreateTask: a task in a project, under an epic or a task there if one's given.
pub async fn create_task(call: Call, given: Value) -> Result<Value, ApiError> {
    let req: pb::CreateTaskRequest = call.parse(given)?;
    let j = serde_json::to_value(&req).unwrap_or_default();
    created(call, "task", j, &req.workspace).await
}

/// CreateEpic: an epic in a project, under another epic there if one's given.
pub async fn create_epic(call: Call, given: Value) -> Result<Value, ApiError> {
    let req: pb::CreateEpicRequest = call.parse(given)?;
    let j = serde_json::to_value(&req).unwrap_or_default();
    created(call, "epic", j, &req.workspace).await
}

// ---------------------------------------------------------------- update

/// The paths an update changes (typed `given`): its mask's, each without `work.`, else the fields it gives.
fn paths(level: &str, j: &Value, msg: &Value) -> Option<Vec<String>> {
    match j.get("updateMask").and_then(Value::as_str).filter(|m| !m.is_empty()) {
        Some(mask) => {
            let all: Vec<String> = mask.split(',').map(|p| p.strip_prefix("work.").unwrap_or(p).to_string()).collect();
            let names = dedup(&all); // (Python's dict: a field named twice is one)
            let known = |n: &String| WORK.contains(&n.as_str()) || own(level).contains(&n.as_str());
            names.iter().all(known).then_some(names)
        }
        None => Some(given(level, msg)),
    }
}

/// typed `updated` over items.py `edit_item` and projects.py `update`: the fields given (or the mask's, cleared where
/// unset), lists changed by their adds and removes against what it has now; a parent in another project moves it
/// there with everything under it (`transfer`).
async fn updated(mut call: Call, level: &'static str, j: Value, ws: &pb::WorkspaceRef) -> Result<Value, ApiError> {
    let w = start(&call, ws).await?;
    let (id, name) = halves(&j[level]);
    let mut broken = vec![];
    let ids = format!("^{level}_[1-9][0-9]*$");
    level_rules(&mut broken, level, id, name, &ids, r"^[A-Z][A-Z0-9]{0,9}-[1-9][0-9]{0,8}$");
    if !broken.is_empty() {
        return python("a Ref protovalidate refuses");
    }
    let msg = j.get("changes").cloned().unwrap_or_else(|| json!({}));
    let Some(names) = paths(level, &j, &msg) else { return python("a mask path /v1 refuses") };
    let both = ["epic", "parentTask"].iter().all(|k| names.iter().any(|n| n == k) && msg.get(*k).is_some());
    if strays(level, &msg) || both {
        return python("a field Python's core takes alone, or refuses");
    }
    // every other Ref resolved first (refs.resolve), so what Python refuses goes to it whole
    let mut f = fields(&call, w.id, level, &msg, &names).await?;
    let mut adds: Vec<(&str, Vec<Value>, Vec<Value>)> = vec![];
    for base in ["links", "labels", "doers", "reviewers", "needs", "relates"] {
        let list = |k: String| j.get(&k).and_then(Value::as_array).cloned().unwrap_or_default();
        let (add, remove) = (list(format!("{base}Add")), list(format!("{base}Remove")));
        if add.is_empty() && remove.is_empty() {
            continue;
        }
        let replaced = match base {
            "links" => f.links.is_some(),
            "labels" => f.has("labels"),
            "doers" => f.people.iter().any(|(r, _)| *r == "doer"),
            "reviewers" => f.people.iter().any(|(r, _)| *r == "reviewer"),
            _ => f.relation(base),
        };
        if replaced {
            return python("a list replaced and changed at once: /v1 refuses it");
        }
        adds.push((base, add, remove));
    }
    let mut resolved: Vec<(Vec<i64>, HashSet<i64>)> = vec![];
    for (base, add, remove) in &adds {
        let (mut adding, mut taking) = (vec![], HashSet::new());
        for (list, into_add) in [(add, true), (remove, false)] {
            for r in list {
                let got = match *base {
                    "doers" | "reviewers" => member(&call, w.id, r).await?,
                    "needs" | "relates" => item_of(&call, w.id, r, None).await?,
                    _ => continue,
                };
                if into_add {
                    adding.push(got);
                } else {
                    taking.insert(got);
                }
            }
        }
        resolved.push((adding, taking));
    }
    let id = named(&call, w.id, level, level, id, name).await?;
    let n = found(&call, w.id, level, &key_for(&call, w.id, level, &id).await?).await?;
    let it = read(&call, n).await?; // (its revision, before the lists it has are read)
    // the lists' adds and removes, against what it has now (typed `changes`)
    let strs = |v: &[Value]| v.iter().filter_map(|s| s.as_str().map(String::from)).collect::<Vec<_>>();
    let mut links_add: Option<(Vec<String>, Vec<String>)> = None;
    for ((base, add, remove), (adding, taking)) in adds.iter().zip(resolved) {
        match *base {
            "links" => links_add = Some((strs(add), strs(remove))),
            "labels" => {
                let row = call.db.query_one("SELECT labels FROM items WHERE id = $1", &[&n]).await?;
                let have: Vec<String> = match row.get::<_, Option<String>>(0) {
                    Some(t) => match serde_json::from_str::<Vec<String>>(&t) {
                        Ok(v) => v,
                        Err(_) => return python("labels that aren't a list of words"),
                    },
                    None => vec![],
                };
                let gone: HashSet<String> = strs(remove).into_iter().collect();
                let all: Vec<String> = have.into_iter().chain(strs(add)).collect();
                let kept: Vec<String> = dedup(&all).into_iter().filter(|l| !gone.contains(l)).collect();
                f.cols.push(("labels", Box::new(json_list(&kept))));
            }
            "doers" | "reviewers" => {
                let role = if *base == "doers" { "doer" } else { "reviewer" };
                let sql = "SELECT p.member_id, wm.member_id FROM item_people p JOIN members m ON m.id = p.member_id \
                           LEFT JOIN workspace_members wm ON wm.member_id = m.id AND wm.workspace_id = $3 \
                           WHERE p.item_id = $1 AND p.role = $2 ORDER BY m.handle";
                let rows = call.db.query(sql, &[&n, &role, &w.id]).await?;
                if rows.iter().any(|r| r.get::<_, Option<i64>>(1).is_none()) {
                    return python("a doer or reviewer no longer in the workspace");
                }
                let all: Vec<i64> = rows.iter().map(|r| r.get::<_, i64>(0)).chain(adding).collect();
                f.people.push((role, dedup(&all).into_iter().filter(|m| !taking.contains(m)).collect()));
            }
            _ => {
                let sql = "SELECT l.target_id, t.id FROM item_links l \
                           LEFT JOIN items t ON t.id = l.target_id AND t.workspace_id = $3 \
                           WHERE l.item_id = $1 AND l.kind = $2 ORDER BY l.id";
                let rows = call.db.query(sql, &[&n, base, &w.id]).await?;
                if rows.iter().any(|r| r.get::<_, Option<i64>>(1).is_none()) {
                    return python("a link to an item that isn't here");
                }
                let all: Vec<i64> = rows.iter().map(|r| r.get::<_, i64>(0)).chain(adding).collect();
                let kind = if *base == "needs" { "needs" } else { "relates" };
                f.relations.push((kind, dedup(&all).into_iter().filter(|t| !taking.contains(t)).collect()));
            }
        }
    }
    // edit_item's and pj.update's checks, from what Python reads before its transaction
    let row = call.db.query_one("SELECT kind, slug, category FROM items WHERE id = $1", &[&n]).await?;
    let (kind_now, slug_now, category): (String, Option<String>, String) = (row.get(0), row.get(1), row.get(2));
    if f.texts.get("slug").is_some_and(Value::is_null) {
        return python("a slug cleared: _check refuses it");
    }
    if f.relations.iter().any(|(_, ts)| ts.contains(&n)) {
        return python("an item relating to itself");
    }
    if let Some(k) = f.texts.get("kind").and_then(Value::as_str).map(String::from) {
        if k != kind_now && !kind_of(&call.db, w.id, &k).await?.is_some_and(|(l, _)| l == level) {
            return python("a kind Python refuses");
        }
        f.cols.push(("kind", Box::new(k)));
    }
    let revision = j.get("revision").and_then(Value::as_i64).filter(|r| *r >= 0);
    if revision.is_some_and(|r| r != it.revision) {
        return python("a stale revision: Python answers its conflict");
    }
    let mut dest: Option<Item> = None;
    let mut parent = None;
    if let Some(Some(p)) = f.parent {
        let under = read(&call, p).await?.project;
        parent = Some((p, under));
        if let Some(there) = under.filter(|t| Some(*t) != it.project) {
            let to = read(&call, there).await?;
            if to.archived || f.texts.contains_key("slug") {
                return python("a move that Python refuses, or a slug changed with it");
            }
            dest = Some(to);
        }
    }
    if let (None, Some(parent)) = (&dest, f.parent) {
        f.cols.push(("parent_id", Box::new(parent)));
    }
    let new_slug = f.texts.get("slug").and_then(Value::as_str).filter(|s| Some(*s) != slug_now.as_deref()).map(String::from);
    for k in ["slug", "title"] {
        if let Some(t) = f.texts.get(k).and_then(Value::as_str) {
            f.cols.push((if k == "slug" { "slug" } else { "title" }, Box::new(t.to_string())));
        }
    }
    let body = f.texts.get("body").map(|b| b.as_str().unwrap_or("").to_string());
    let (items, members) = f.named();
    let new_kind = f.texts.get("kind").and_then(Value::as_str).filter(|k| *k != kind_now);
    let kind = match new_kind {
        Some(k) => kind_of(&call.db, w.id, k).await?.map(|got| (k.to_string(), got)),
        None => None,
    };
    let open = dest.as_ref().map(|d| d.id);
    let read = Read { revision: Some((n, it.revision)), parent, open, items, members, kind };
    let (p, wrote) = (call.p.clone(), call.wrote.clone());
    let tx = call.write().await?;
    if !read.holds(&tx, w.id).await? {
        return Err(tx.hand_over(&wrote, "item edits: it, or what it names, changed before the lock").await);
    }
    // what only the lock shows: a slug taken since, a parent that would put it under itself
    if let Some(s) = &new_slug {
        if taken(&tx, w.id, level, it.project.unwrap_or(0), s, n).await? {
            return Err(tx.hand_over(&wrote, &format!("item edits: slug {s} is taken")).await);
        }
    }
    if let (None, Some(Some(mut up))) = (&dest, f.parent) {
        for _ in 0..100 {
            if up == n {
                return Err(tx.hand_over(&wrote, "item edits: that would put it under itself").await);
            }
            match tx.query_opt("SELECT parent_id FROM items WHERE id = $1", &[&up]).await?.and_then(|r| r.get(0)) {
                Some(next) => up = next,
                None => break,
            }
        }
    }
    if let Some(to) = &dest {
        let moved = transfer(&tx, w.id, &it, to, f.parent.flatten(), p.member_id).await?;
        let refs: Map<String, Value> =
            moved.into_iter().map(|(from, to)| (from.unwrap_or_else(|| "None".into()), to.into())).collect();
        audit(&tx, &p, w.id, "item.transfer", &format!("item_{n}"), Some(json!({"to": to.reference, "refs": refs})))
            .await?;
    }
    if let Some((add, remove)) = links_add {
        tx.execute("SELECT id FROM items WHERE id = $1 FOR UPDATE", &[&n]).await?;
        let sql = "SELECT url FROM item_links WHERE item_id = $1 AND kind = 'link' ORDER BY id";
        let have: Vec<String> = tx.query(sql, &[&n]).await?.iter().map(|r| r.get(0)).collect();
        let gone: HashSet<String> = remove.into_iter().collect();
        let all: Vec<String> = have.into_iter().chain(add).collect();
        f.links = Some(dedup(&all).into_iter().filter(|u| !gone.contains(u)).collect());
    }
    if !f.cols.is_empty() {
        let sets: Vec<String> = f.cols.iter().enumerate().map(|(i, (c, _))| format!("{c} = ${}", i + 1)).collect();
        let sql = format!("UPDATE items SET {} WHERE id = ${}", sets.join(", "), f.cols.len() + 1);
        let mut args: Vec<&(dyn ToSql + Sync)> = f.cols.iter().map(|(_, a)| a.as_ref() as &(dyn ToSql + Sync)).collect();
        args.push(&n);
        tx.execute(&sql, &args).await?;
    }
    people(&tx, n, &f).await?;
    relations(&tx, n, &f).await?;
    if !f.cols.is_empty() || !f.people.is_empty() || !f.relations.is_empty() || f.links.is_some() {
        tx.execute("UPDATE items SET revision = revision + 1, updated_at = $1 WHERE id = $2", &[&now(), &n]).await?;
    }
    if let Some(body) = &body {
        text_refs::store_refs(&tx, w.id, "item", n, body).await?;
    }
    if category == "todo" && (!f.people.is_empty() || f.has("owner_id") || f.relation("needs")) {
        tx.execute("UPDATE items SET todo_at = $1 WHERE id = $2", &[&now(), &n]).await?;
    }
    touched(&tx, p.member_id, &[n]).await?;
    tx.commit().await?;
    answered(&call, &w, level, n).await
}

/// UpdateTask: a task's fields.
pub async fn update_task(call: Call, given: Value) -> Result<Value, ApiError> {
    let req: pb::UpdateTaskRequest = call.parse(given)?;
    let j = serde_json::to_value(&req).unwrap_or_default();
    updated(call, "task", j, &req.workspace).await
}

/// UpdateEpic: an epic's fields.
pub async fn update_epic(call: Call, given: Value) -> Result<Value, ApiError> {
    let req: pb::UpdateEpicRequest = call.parse(given)?;
    let j = serde_json::to_value(&req).unwrap_or_default();
    updated(call, "epic", j, &req.workspace).await
}
