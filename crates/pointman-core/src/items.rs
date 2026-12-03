//! Items of any level as their typed Work (projects.proto), as Python's core makes them: v1/items.py `items_out`, then
//! typed/projects.py `Typed.work`, in a fixed number of statements however many items. Attention, readiness, who's at
//! work, posts about each, when work began, and progress (epics: their tasks however deep; projects: their tasks;
//! initiatives: their projects). What a body names (text_refs) is resolved for the reader as refs.py `Refs` does:
//! people, items, posts, channels, files, labels and links; calls, runs, jobs, approvals, machines, secrets, workflows
//! and their runs by their words only (refkinds.py). A body naming anything else (an extension, terminal…), or a row
//! Python's types would refuse, goes to Python (lib.rs `to_python`).

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use serde_json::{json, Map, Value};
use tokio_postgres::Row;

use crate::auditlog::struct_safe;
use crate::error::ApiError;
use crate::linked::enum_word;
use crate::posts::{other_states, OTHERS};
use crate::workspace::{channel_seen, Workspace};
use crate::{now, stamp, Call};

/// The items columns `typed` reads, over items `i`: a call selects these (and its level's own) and passes the rows.
pub const COLUMNS: &str = "i.id, i.level, i.ref, i.kind, i.title, i.body, i.state, i.category, i.outcome, i.held, \
     i.owner_id, i.lead_id, i.parent_id, i.project_id, i.channel_id, i.team, i.goal, i.priority, i.start, i.target, \
     i.deadline, i.why, i.appetite, i.hill, i.slug, i.labels, i.done_when, i.extra, i.rank, i.auto, i.revision, \
     i.created_at, i.updated_at, i.closed_at, i.archived_at";

/// What `typed` makes of the rows.
pub struct Typed {
    /// Each row's Work, in the rows' order.
    pub works: Vec<Value>,
    /// Each epic's, project's and initiative's Progress (items.py `_progress`): `{}` for none under it.
    pub progress: HashMap<i64, Map<String, Value>>,
    /// The level of each row and of every item they're under, link or name (Typed.levels).
    pub levels: HashMap<i64, String>,
}

impl Typed {
    /// An item as a Ref of its level, `{"id": "epic_12"}`, with the Ref's field (projects.py `item_id`); one of no
    /// level read is a task's, as `item_ref` takes it.
    pub fn item(&self, n: i64) -> Result<(&'static str, Value), ApiError> {
        let (field, id) = level_ref(self.levels.get(&n).map_or("task", String::as_str), n)?;
        Ok((field, json!({"id": id})))
    }
}

/// projects.py OPEN and CATEGORIES.
const OPEN: [&str; 5] = ["triage", "backlog", "todo", "active", "review"];
const CATEGORIES: [&str; 7] = ["triage", "backlog", "todo", "active", "review", "done", "dropped"];

pub(crate) fn to_python(what: &str) -> ApiError {
    ApiError::to_python(&format!("items: {what}"))
}

/// Python's bool() of a JSON value.
pub(crate) fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

/// db.loads: a column's JSON (None: null); what serde can't read is Python's (NaN and the like).
pub(crate) fn loads(text: Option<String>) -> Result<Value, ApiError> {
    text.map_or(Ok(Value::Null), |t| serde_json::from_str(&t).map_err(|_| to_python("JSON serde can't read")))
}

/// A list ItemOut takes as strings (labels, done_when): `v or []`, else Python's types refuse it.
fn strings(v: Value) -> Result<Value, ApiError> {
    match v {
        v if !truthy(&v) => Ok(json!([])),
        Value::Array(a) if a.iter().all(Value::is_string) => Ok(Value::Array(a)),
        _ => Err(to_python("a list that isn't words")),
    }
}

/// An enum's value for a word (projects.py `enum_of`): none for no word, Python's ValueError for one it hasn't.
pub(crate) fn word(full: &str, prefix: &str, w: &str) -> Result<Option<String>, ApiError> {
    if w.is_empty() {
        return Ok(None);
    }
    enum_word(full, prefix, Some(w)).map(Some).ok_or_else(|| to_python("a word its enum hasn't"))
}

/// projects.py `days`: "5d", "2w", "36h" as days.
fn days(span: &Value) -> Result<Option<f64>, ApiError> {
    let span = match span {
        v if !truthy(v) => return Ok(None),
        Value::String(s) if s.is_ascii() => s,
        _ => return Err(to_python("a stale_after that isn't ASCII words")),
    };
    let space = |c: char| c.is_ascii_whitespace() || c == '\x0b' || ('\x1c'..='\x1f').contains(&c);
    let s = span.trim_matches(space);
    let Some(unit) =
        s.chars().last().and_then(|u| [('h', 1.0 / 24.0), ('d', 1.0), ('w', 7.0)].into_iter().find(|x| x.0 == u))
    else {
        return Ok(None);
    };
    let n = s[..s.len() - 1].trim_end_matches(space);
    let (whole, frac) = n.split_once('.').unwrap_or((n, "1"));
    let digits = |p: &str| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit());
    Ok((digits(whole) && digits(frac)).then(|| n.parse::<f64>().ok()).flatten().map(|d| d * unit.1))
}

/// projects.py `kind`, as items_out reads it: its done_when and stale_after, `like` worked out; none for a kind that
/// isn't one (ProjectError).
async fn kind_spec(call: &Call, ws: i64, name: &str) -> Result<(Value, Value), ApiError> {
    let none = (Value::Null, Value::Null);
    let (mut spec, mut seen, mut next) = (Map::new(), HashSet::new(), Some(name.to_string()));
    while let Some(name) = next.take().filter(|n| !n.is_empty() && seen.insert(n.clone())) {
        let row =
            call.db.query_opt("SELECT spec FROM kinds WHERE workspace_id = $1 AND name = $2", &[&ws, &name]).await?;
        let mine = match row {
            Some(r) => loads(r.get(0))?,
            // model.py KINDS: only whether a kind has states is read here
            None => match name.as_str() {
                "task" => json!({"level": "task", "states": true, "stale_after": "5d", "done_when": ["pr.merged"]}),
                "bug" => json!({"like": "task", "done_when": ["pr.merged"]}),
                "feature" => json!({"like": "task", "done_when": ["pr.merged", "deploy.succeeded"]}),
                "epic" => json!({"level": "epic", "states": true, "done_when": ["children.closed"]}),
                "project" | "initiative" => json!({"level": name, "states": true}),
                _ => Value::Null,
            },
        };
        let mine = match mine {
            Value::Null => return Ok(none),
            Value::Object(o) => o,
            _ => return Err(to_python("a kind that isn't an object")),
        };
        next = match mine.get("like") {
            Some(Value::String(s)) => Some(s.clone()),
            v if !v.is_some_and(truthy) => None,
            _ => return Err(to_python("a kind's like that isn't a name")),
        };
        for (k, v) in mine {
            spec.entry(k).or_insert(v);
        }
    }
    let level = spec.get("level").and_then(Value::as_str);
    if !level.is_some_and(|l| ["initiative", "project", "epic", "task"].contains(&l))
        || !spec.get("states").is_some_and(truthy)
    {
        return Ok(none);
    }
    Ok((spec.remove("done_when").unwrap_or_default(), spec.remove("stale_after").unwrap_or_default()))
}

/// A positive whole number as text (a text ref's target), else Python's int() reads it otherwise or names nothing.
fn target_number(t: &str) -> Result<i64, ApiError> {
    t.bytes()
        .all(|b| b.is_ascii_digit())
        .then(|| t.parse::<i64>().ok())
        .flatten()
        .filter(|n| *n > 0)
        .ok_or_else(|| to_python("a text ref's target that isn't a number"))
}

/// refs.py `link`'s label for an https:// address: a GitHub PR, issue or commit by its short name, else urlsplit's
/// host and path.
fn link_label(url: &str) -> Result<String, ApiError> {
    static GITHUB: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"^https://github\.com/([^/\s]+)/([^/\s]+)/(pull|issues|commit)/([0-9A-Za-z]+)").unwrap()
    });
    if let Some(m) = GITHUB.captures(url) {
        let (what, short) = if &m[3] == "commit" { ("@", &m[4][..m[4].len().min(8)]) } else { ("#", &m[4]) };
        return Ok(format!("{}/{}{what}{short}", &m[1], &m[2]));
    }
    let rest = url.strip_prefix("https://").ok_or_else(|| to_python("a link that isn't https"))?;
    let at = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (netloc, path) = rest.split_at(at);
    if !netloc.is_ascii() || netloc.contains(['[', ']']) {
        return Err(to_python("a link's host urlsplit checks"));
    }
    let path = &path[..path.find(['?', '#']).unwrap_or(path.len())];
    let label = format!("{netloc}{path}").trim_end_matches('/').to_string();
    Ok(if label.is_empty() { url.to_string() } else { label })
}

/// An item's level as its Ref's field and id prefix (typed/projects.py FIELD, PREFIX).
fn level_ref(level: &str, n: i64) -> Result<(&'static str, String), ApiError> {
    Ok(match level {
        "task" => ("task", format!("task_{n}")),
        "epic" => ("epic", format!("epic_{n}")),
        "project" => ("project", format!("project_{n}")),
        "initiative" => ("initiative", format!("init_{n}")),
        _ => return Err(to_python("an item of no level")),
    })
}

/// The kinds a body names by their words only (refkinds.py): a post's others, and a terminal; not an extension, whose
/// name is core's registry's, not a row's.
fn other_kind(k: &str) -> Option<&'static str> {
    OTHERS.into_iter().chain(["terminal"]).find(|o| *o == k && k != "extension")
}

/// refkinds.py `ref_of`'s labels (refs.py's for workflows) of the ones a body names, by (kind, key): what a task
/// body says for them, as projects.py `text_ref` gives these no card.
async fn labels(
    call: &Call,
    others: &BTreeMap<&'static str, BTreeSet<String>>,
) -> Result<HashMap<(&'static str, String), String>, ApiError> {
    let mut out = HashMap::new();
    for (kind, keys) in others {
        let numbers: Vec<i64> = keys.iter().filter_map(|k| k.parse().ok()).collect();
        // (id, the words) by kind; a secret's and a machine's label is its key
        let (sql, words): (&str, fn(&Row) -> String) = match *kind {
            "call" => (
                "SELECT k.id, ch.name FROM calls k JOIN channels ch ON ch.id = k.channel_id WHERE k.id = ANY($1)",
                |r| {
                    format!(
                        "Call in {}",
                        r.get::<_, Option<String>>(1).filter(|n| !n.is_empty()).as_deref().unwrap_or("a DM")
                    )
                },
            ),
            "run" => (
                "SELECT r.id, m.handle FROM agent_runs r JOIN members m ON m.id = r.member_id WHERE r.id = ANY($1)",
                |r| format!("@{}'s run", r.get::<_, String>(1)),
            ),
            "job" => ("SELECT id, kind FROM requests WHERE id = ANY($1)", |r| format!("{} job", r.get::<_, String>(1))),
            "approval" => ("SELECT id, summary FROM approvals WHERE id = ANY($1)", |r| r.get(1)),
            "workflow" => ("SELECT id, name, text FROM workflows WHERE id = ANY($1)", |r| {
                crate::linked::workflow_title(r.get(1), r.get(2))
            }),
            "workflow_run" => (
                "SELECT r.id, w.name, w.text FROM workflow_runs r JOIN workflows w ON w.id = r.workflow_id \
                 WHERE r.id = ANY($1)",
                |r| format!("{} · run {}", crate::linked::workflow_title(r.get(1), r.get(2)), r.get::<_, i64>(0)),
            ),
            "terminal" => (
                "SELECT t.id, COALESCE(NULLIF(a.handle, ''), NULLIF(t.folder, ''), 'a terminal') || ' on ' || mc.name \
                 FROM terminals t JOIN machines mc ON mc.id = t.machine_id LEFT JOIN members a ON a.id = t.agent_id \
                 WHERE t.id = ANY($1)",
                |r| r.get(1),
            ),
            _ => {
                out.extend(keys.iter().map(|k| ((*kind, k.clone()), k.clone())));
                continue;
            }
        };
        for r in call.db.query(sql, &[&numbers]).await? {
            out.insert((*kind, r.get::<_, i64>(0).to_string()), words(&r));
        }
    }
    Ok(out)
}

/// The rows' Work (each row has `COLUMNS`), progress and levels, for the reader `call.p` in workspace `w`.
pub async fn typed(call: &Call, w: &Workspace, rows: &[Row]) -> Result<Typed, ApiError> {
    let db = &call.db;
    let ids: Vec<i64> = rows.iter().map(|r| r.get("id")).collect();
    let as_texts: Vec<String> = ids.iter().map(i64::to_string).collect();
    let mem = |id: i64| json!({"id": format!("mem_{id}")});

    let mut people: HashMap<(i64, String), Vec<Value>> = HashMap::new();
    let sql = "SELECT p.item_id, p.role, p.member_id FROM item_people p JOIN members m ON m.id = p.member_id \
               WHERE p.item_id = ANY($1) ORDER BY m.handle";
    for r in db.query(sql, &[&ids]).await? {
        people.entry((r.get(0), r.get(1))).or_default().push(mem(r.get(2)));
    }
    let mut targets: HashMap<(i64, String), Vec<i64>> = HashMap::new();
    let mut urls: HashMap<i64, Vec<String>> = HashMap::new();
    let sql = "SELECT item_id, kind, target_id, url FROM item_links WHERE item_id = ANY($1) ORDER BY id";
    for r in db.query(sql, &[&ids]).await? {
        let (id, kind, target, url): (i64, String, Option<i64>, Option<String>) =
            (r.get(0), r.get(1), r.get(2), r.get(3));
        if kind == "link" {
            urls.entry(id).or_default().push(url.ok_or_else(|| to_python("a link with no address"))?);
        } else if let Some(t) = target {
            targets.entry((id, kind)).or_default().push(t);
        }
    }
    // who's at work on each: a live run that changed it, or one in its own channel (items.py `_working`)
    let mut working: HashMap<i64, BTreeMap<String, i64>> = HashMap::new();
    let sql = "SELECT ir.item_id, m.handle, m.id FROM item_runs ir JOIN agent_runs r ON r.id = ir.run_id \
               JOIN members m ON m.id = r.member_id WHERE r.status = 'running' AND ir.item_id = ANY($1)";
    for r in db.query(sql, &[&ids]).await? {
        working.entry(r.get(0)).or_default().insert(r.get(1), r.get(2));
    }
    let channels: HashMap<i64, i64> =
        rows.iter().filter_map(|r| Some((r.get::<_, Option<i64>>("channel_id")?, r.get("id")))).collect();
    let in_channels: Vec<i64> = channels.keys().copied().collect();
    let sql = "SELECT r.channel_id, m.handle, m.id FROM agent_runs r JOIN members m ON m.id = r.member_id \
               WHERE r.status = 'running' AND r.channel_id = ANY($1)";
    for r in db.query(sql, &[&in_channels]).await? {
        working.entry(channels[&r.get::<_, i64>(0)]).or_default().insert(r.get(1), r.get(2));
    }
    // when work began (items.py `_started`)
    let (mut made_in, mut started): (HashMap<i64, Option<String>>, HashMap<i64, f64>) = Default::default();
    let sql = "SELECT item_id, from_category, to_category, undone_at, undo_of, at FROM item_moves \
               WHERE item_id = ANY($1) AND to_ref IS NULL ORDER BY item_id, id";
    for r in db.query(sql, &[&ids]).await? {
        let id: i64 = r.get(0);
        made_in.entry(id).or_insert(r.get(1));
        let (to, undone, undo_of): (Option<String>, Option<f64>, Option<i64>) = (r.get(2), r.get(3), r.get(4));
        if to.is_some_and(|t| ["active", "review", "done"].contains(&t.as_str()))
            && undone.is_none()
            && undo_of.is_none()
        {
            started.entry(id).or_insert(r.get(5));
        }
    }
    // what's under each epic (its tasks, however deep), project (its tasks) and initiative (its projects)
    let mut progress: HashMap<i64, Map<String, Value>> = HashMap::new();
    let sql = "WITH RECURSIVE tree(root, id, depth) AS (SELECT parent_id, id, 1 FROM items WHERE parent_id = ANY($1) \
               UNION ALL SELECT t.root, i.id, t.depth + 1 FROM items i JOIN tree t ON i.parent_id = t.id WHERE t.depth < 50) \
               SELECT t.root, i.category, COUNT(*) FROM tree t JOIN items i ON i.id = t.id WHERE i.level = 'task' \
               GROUP BY t.root, i.category";
    let of = |level: &str| -> Vec<i64> {
        rows.iter().filter(|r| r.get::<_, &str>("level") == level).map(|r| r.get("id")).collect()
    };
    let under = [
        (sql.to_string(), of("epic")),
        ("SELECT project_id, category, COUNT(*) FROM items WHERE project_id = ANY($1) AND level = 'task' GROUP BY 1, 2".to_string(), of("project")),
        ("SELECT parent_id, category, COUNT(*) FROM items WHERE parent_id = ANY($1) AND level = 'project' GROUP BY 1, 2".to_string(), of("initiative")),
    ];
    for (sql, ids) in under.iter().filter(|(_, ids)| !ids.is_empty()) {
        for r in db.query(sql, &[ids]).await? {
            let cat: String = r.get(1);
            if CATEGORIES.contains(&cat.as_str()) {
                progress.entry(r.get(0)).or_default().insert(cat, r.get::<_, i64>(2).into());
            }
        }
    }
    for r in rows.iter().filter(|r| r.get::<_, &str>("level") != "task") {
        progress.entry(r.get("id")).or_default();
    }
    // posts about each outside its own channel (projects.py `post_counts`)
    let sql = "SELECT i.id, COUNT(*) FROM (SELECT item_id, id AS post_id FROM messages WHERE item_id = ANY($1) \
               UNION SELECT item_id, post_id FROM post_tasks WHERE item_id = ANY($1) \
               UNION SELECT CAST(target AS BIGINT), owner_id FROM text_refs \
               WHERE owner = 'post' AND field = 'body' AND kind = 'item' AND target = ANY($2)) a \
               JOIN messages m ON m.id = a.post_id JOIN items i ON i.id = a.item_id \
               WHERE m.deleted = 0 AND m.channel_id IN (SELECT id FROM channels WHERE kind = 'channel') \
               AND m.channel_id IS DISTINCT FROM i.channel_id GROUP BY i.id";
    let posts: HashMap<i64, i64> =
        db.query(sql, &[&ids, &as_texts]).await?.iter().map(|r| (r.get(0), r.get(1))).collect();
    let open: Vec<&str> = OPEN.to_vec();
    let sql = "SELECT DISTINCT l.item_id FROM item_links l JOIN items t ON t.id = l.target_id \
               WHERE l.item_id = ANY($1) AND l.kind = 'needs' AND t.category = ANY($2)";
    let blocked: HashSet<i64> = db.query(sql, &[&ids, &open]).await?.iter().map(|r| r.get(0)).collect();

    // what each body names (text_refs.load), and the reader's view of it (refs.py Refs)
    let sql = "SELECT owner_id, start, stop, kind, target, written FROM text_refs \
               WHERE owner = 'item' AND field = 'body' AND owner_id = ANY($1) ORDER BY owner_id, start";
    let named = db.query(sql, &[&ids]).await?;
    let mut want: HashMap<&str, Vec<i64>> = HashMap::new();
    let mut others: BTreeMap<&'static str, BTreeSet<String>> = BTreeMap::new();
    for r in &named {
        let kind: &str = r.get(3);
        match kind {
            "person" | "agent" => want.entry("member").or_default().push(target_number(r.get(4))?),
            "item" | "post" | "channel" => want.entry(kind).or_default().push(target_number(r.get(4))?),
            "file" | "label" | "link" => {}
            // jobs, runs, workflows, calls, machines, terminals… as a post's words resolve them
            k => match other_kind(k) {
                Some(o) => {
                    others.entry(o).or_default().insert(r.get::<_, String>(4));
                }
                None => return Err(to_python("a body naming a kind refs.py looks up otherwise")),
            },
        }
    }
    let named_others = other_states(call, w.id, &others).await?;
    let other_labels = labels(call, &others).await?;
    let members: HashMap<i64, bool> = db
        .query(
            "SELECT id, despawned_at IS NOT NULL FROM members WHERE id = ANY($1)",
            &[&want.remove("member").unwrap_or_default()],
        )
        .await?
        .iter()
        .map(|r| (r.get(0), r.get(1)))
        .collect();
    let seen = channel_seen("$2", "$3");
    let me = call.p.member_id;
    let sql = format!("SELECT m.id, m.deleted <> 0, {seen} FROM messages m JOIN channels ch ON ch.id = m.channel_id WHERE m.id = ANY($1)");
    let posts_named: HashMap<i64, (bool, bool)> = db
        .query(&sql, &[&want.remove("post").unwrap_or_default(), &w.id, &me])
        .await?
        .iter()
        .map(|r| (r.get(0), (r.get(1), r.get(2))))
        .collect();
    let sql = format!("SELECT ch.id, ch.archived_at IS NOT NULL, {seen} FROM channels ch WHERE ch.id = ANY($1)");
    let channels_named: HashMap<i64, (bool, bool)> = db
        .query(&sql, &[&want.remove("channel").unwrap_or_default(), &w.id, &me])
        .await?
        .iter()
        .map(|r| (r.get(0), (r.get(1), r.get(2))))
        .collect();
    // every item these name, by level (Typed.levels), with what its Ref's state reads (Refs.resolve)
    let mut linked_ids: Vec<i64> = want.remove("item").unwrap_or_default();
    linked_ids.extend(rows.iter().filter_map(|r| r.get::<_, Option<i64>>("parent_id")));
    linked_ids.extend(targets.values().flatten());
    let sql = "SELECT id, level, workspace_id, category IN ('done', 'dropped') OR (level = 'project' AND archived_at IS NOT NULL) \
               FROM items WHERE id = ANY($1)";
    let items: HashMap<i64, (String, i64, bool)> =
        db.query(sql, &[&linked_ids]).await?.iter().map(|r| (r.get(0), (r.get(1), r.get(2), r.get(3)))).collect();
    let mut levels: HashMap<i64, String> = items.iter().map(|(n, i)| (*n, i.0.clone())).collect();
    levels.extend(rows.iter().map(|r| (r.get("id"), r.get("level"))));
    let item_ref = |t: i64| -> Result<Value, ApiError> {
        Ok(json!({"id": level_ref(levels.get(&t).map_or("task", String::as_str), t)?.1}))
    };
    let mut refs_of: HashMap<i64, Vec<Value>> = HashMap::new();
    for r in &named {
        let (kind, target, written): (&str, &str, String) = (r.get(3), r.get(4), r.get(5));
        let n = || target_number(target);
        let state = |ok: bool, done: bool| {
            if !ok {
                "no_access"
            } else if done {
                "done"
            } else {
                "open"
            }
        };
        let (state, object, label) = match kind {
            "person" | "agent" => (
                members.get(&n()?).map_or("missing", |gone| state(true, *gone)),
                Some(json!({"member": mem(n()?)})),
                None,
            ),
            "item" => match items.get(&n()?) {
                None => ("missing", None, None),
                Some((level, ws, closed)) => {
                    let (field, id) = level_ref(level, n()?)?;
                    (state(*ws == w.id, *closed), Some(json!({field: {"id": id}})), None)
                }
            },
            "post" | "channel" => {
                let (table, id) = if kind == "post" {
                    (&posts_named, format!("post_{}", n()?))
                } else {
                    (&channels_named, format!("ch_{}", n()?))
                };
                let got = table.get(&n()?).map_or("missing", |(gone, seen)| match (kind, *seen, *gone) {
                    ("post", true, true) => "missing",
                    _ => state(*seen, *gone),
                });
                (got, Some(json!({kind: {"id": id}})), None)
            }
            "file" => ("open", Some(json!({"file": {"id": format!("file_{target}")}})), None),
            k if other_kind(k).is_some() => {
                let k = other_kind(k).unwrap_or_default();
                // projects.py `text_ref`: no object for these, only refkinds.py's label (the words when it's gone)
                let st = *named_others.get(&(k, target.to_string())).unwrap_or(&"missing");
                let label = (st != "missing").then(|| other_labels.get(&(k, target.to_string())).cloned()).flatten();
                (st, None, label)
            }
            "label" => ("open", None, Some(target.split_once('/').map_or("", |(_, name)| name).to_string())),
            _ => ("open", Some(json!({"url": target})), Some(link_label(target)?)),
        };
        let mut t = json!({"start": r.get::<_, i32>(1), "end": r.get::<_, i32>(2), "written": written,
                           "state": format!("STATE_{}", state.to_uppercase())});
        if state != "no_access" {
            if let Some(o) = object {
                t["object"] = o;
            }
            // convert.py `labelled`: where no card says it, unless it's the words
            if let Some(l) = label.filter(|l| !l.is_empty() && *l != t["written"]) {
                t["label"] = l.into();
            }
        }
        refs_of.entry(r.get(0)).or_default().push(t);
    }

    let mut kinds: HashMap<String, (Value, Value)> = HashMap::new();
    let mut works = vec![];
    for r in rows {
        let id: i64 = r.get("id");
        let (kind_name, category): (String, String) = (r.get("kind"), r.get("category"));
        if !kinds.contains_key(&kind_name) {
            let k = kind_spec(call, w.id, &kind_name).await?;
            kinds.insert(kind_name.clone(), k);
        }
        let (kind_done_when, stale_after) = &kinds[&kind_name];
        let held: Option<String> = r.get("held");
        let is_open = OPEN.contains(&category.as_str());
        let mut attention = vec![];
        if held.as_deref().is_some_and(|h| !h.is_empty()) {
            attention.push("ATTENTION_HELD");
        }
        if is_open && blocked.contains(&id) {
            attention.push("ATTENTION_BLOCKED");
        }
        if category == "review" {
            attention.push("ATTENTION_WAITING");
        }
        let updated: f64 = r.get("updated_at");
        if let Some(d) = days(stale_after)?.filter(|d| *d != 0.0) {
            if (category == "active" || category == "review") && now() - updated > d * 86400.0 {
                attention.push("ATTENTION_STALE");
            }
        }
        let at_work = working.remove(&id).unwrap_or_default();
        if !at_work.is_empty() {
            attention.push("ATTENTION_WORKING");
        }
        let ready =
            is_open && !held.as_deref().is_some_and(|h| !h.is_empty()) && !attention.contains(&"ATTENTION_BLOCKED");
        let done_when = match loads(r.get("done_when"))? {
            v if truthy(&v) => strings(v)?,
            _ => strings(kind_done_when.clone())?,
        };
        let refs = |kind: &str| -> Result<Vec<Value>, ApiError> {
            targets.get(&(id, kind.to_string())).into_iter().flatten().map(|t| item_ref(*t)).collect()
        };
        let mut work = json!({
            "title": r.get::<_, String>("title"), "kind": kind_name,
            "state": {"kind": kind_name, "name": r.get::<_, String>("state")},
            "doers": people.remove(&(id, "doer".into())).unwrap_or_default(),
            "reviewers": people.remove(&(id, "reviewer".into())).unwrap_or_default(),
            "labels": strings(loads(r.get("labels"))?)?, "needs": refs("needs")?, "relates": refs("relates")?,
            "links": urls.remove(&id).unwrap_or_default(), "doneWhen": done_when,
            "createdAt": stamp(r.get("created_at")), "updatedAt": stamp(updated), "revision": r.get::<_, i64>("revision"),
            "ready": ready, "postCount": posts.get(&id).copied().unwrap_or(0), "attention": attention,
            "working": at_work.values().map(|m| mem(*m)).collect::<Vec<_>>(),
            "bodyRefs": refs_of.remove(&id).unwrap_or_default(),
        });
        if let Some(c) = word("pointman.v1.Category", "CATEGORY_", &category)? {
            work["state"]["category"] = c.into();
        }
        for (col, field) in
            [("body", "body"), ("why", "why"), ("held", "held"), ("slug", "slug"), ("appetite", "appetite")]
        {
            if let Some(v) = r.get::<_, Option<String>>(col) {
                work[field] = v.into();
            }
        }
        for (col, full, prefix) in
            [("outcome", "pointman.v1.Outcome", "OUTCOME_"), ("hill", "pointman.v1.Hill", "HILL_")]
        {
            if let Some(e) = word(full, prefix, &r.get::<_, Option<String>>(col).unwrap_or_default())? {
                work[col] = e.into();
            }
        }
        if let Some(o) = r.get::<_, Option<i64>>("owner_id") {
            work["owner"] = mem(o);
        }
        for col in ["start", "target", "deadline"] {
            if let Some(d) = r.get::<_, Option<String>>(col).filter(|d| !d.is_empty()) {
                let parts: Option<Vec<i32>> = d
                    .split('-')
                    .map(|p| p.bytes().all(|b| b.is_ascii_digit()).then(|| p.parse().ok()).flatten())
                    .collect();
                let Some([y, m, dd]) = parts.as_deref().and_then(|p| <[i32; 3]>::try_from(p).ok()) else {
                    return Err(to_python("a date Python reads otherwise"));
                };
                work[col] = json!({"year": y, "month": m, "day": dd});
            }
        }
        match loads(r.get("extra"))? {
            x if !truthy(&x) => {}
            x @ Value::Object(_) if struct_safe(&x) => work["x"] = x,
            _ => return Err(to_python("an item's x a Struct holds otherwise")),
        }
        if let Some(t) = r.get::<_, Option<f64>>("closed_at") {
            work["closedAt"] = stamp(t).into();
        }
        let begun = match made_in.get(&id) {
            Some(from) => from.as_deref(),
            None => Some(category.as_str()),
        };
        if begun.is_some_and(|c| c == "active" || c == "review") {
            started.insert(id, r.get("created_at"));
        }
        if let Some(t) = started.get(&id) {
            work["startedAt"] = stamp(*t).into();
        }
        if let Some(c) = r.get::<_, Option<i64>>("channel_id") {
            work["channel"] = json!({"id": format!("ch_{c}")});
        }
        works.push(work);
    }
    Ok(Typed { works, progress, levels })
}
