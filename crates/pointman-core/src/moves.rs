//! MoveService.ListMoves (projects_service.proto) as Python's core answers it: typed/projects.py `ListMoves` over
//! server/v1/items.py `evidence`, every move an item made, newest first, each as `Moves.move` writes it.

use std::collections::HashMap;

use serde_json::{json, Map, Value};
use tokio_postgres::Row;

use crate::auditlog::struct_safe;
use crate::error::ApiError;
use crate::linked::{enum_word, linked};
use crate::tasks::{found, key_of, level_rules};
use crate::workspace::{invalid, rules};
use crate::{stamp, Call};

fn to_python(what: &str) -> ApiError {
    ApiError::to_python(&format!("moves: {what}"))
}

/// A State as projects.py writes one: its item's kind, the state's name, its category (`enum_of`).
fn state(kind: &str, name: &str, category: Option<&str>) -> Result<Value, ApiError> {
    let mut s = json!({"kind": kind, "name": name});
    if let Some(c) = category.filter(|c| !c.is_empty()) {
        s["category"] = enum_word("pointman.v1.Category", "CATEGORY_", Some(c))
            .ok_or_else(|| to_python("a category its enum hasn't"))?
            .into();
    }
    Ok(s)
}

/// projects.py `ref_key`: a ref's project key (MB-12's MB).
fn ref_key(r: &str) -> &str {
    r.rsplit_once('-').map_or(r, |(k, _)| if k.is_empty() { r } else { k })
}

/// ListMoves: the moves of the task, epic, project or initiative named.
pub async fn list_moves(call: Call, given: Value) -> Result<Value, ApiError> {
    use pointman_types::pb::list_moves_request::Item;
    let req: pointman_types::pb::ListMovesRequest = call.parse(given)?;
    let item = r"^[A-Z][A-Z0-9]{0,9}-[1-9][0-9]{0,8}$";
    let (level, id, name, ids, names) = match &req.item {
        Some(Item::Task(r)) => ("task", &r.id, &r.name, r"^task_[1-9][0-9]*$", item),
        Some(Item::Epic(r)) => ("epic", &r.id, &r.name, r"^epic_[1-9][0-9]*$", item),
        Some(Item::Project(r)) => ("project", &r.id, &r.name, r"^project_[1-9][0-9]*$", r"^[A-Z][A-Z0-9]{1,9}$"),
        // an initiative's name is its slug, which /v1 doesn't look items up by
        Some(Item::Initiative(r)) if r.name.is_empty() => ("initiative", &r.id, &r.name, r"^init_[1-9][0-9]*$", ""),
        Some(Item::Initiative(_)) => return Err(to_python("an initiative by its name")),
        None => ("", &String::new(), &String::new(), "", ""),
    };
    let mut found_ = vec![];
    rules(&mut found_, "workspace", &req.workspace);
    if level.is_empty() {
        found_.push(("item".into(), "exactly one field is required in oneof".into()));
    } else {
        level_rules(&mut found_, level, id, name, ids, names);
    }
    invalid(found_)?;
    let w = call.workspace(&req.workspace).await?;
    let key = key_of(&call, w.id, level, level, id, name).await?;
    let n = found(&call, w.id, level, &key).await?;
    let it = call.db.query_one("SELECT kind, workspace_id FROM items WHERE id = $1", &[&n]).await?;
    let (kind, ws): (String, i64) = (it.get::<_, Option<String>>(0).unwrap_or_default(), it.get(1));
    let rows = call.db.query(&format!("{MOVES} WHERE m.item_id = $1 ORDER BY m.id DESC"), &[&n]).await?;
    let prefix = if level == "initiative" { "init" } else { level };
    let moves = shaped(&call, ws, prefix, n, &kind, &rows).await?;
    let held: Vec<(&Value, &str)> = moves.iter().map(|m| (m, "pointman.v1.Move")).collect();
    let cards = linked(&call, &w, &held).await?;
    call.answer::<pointman_types::pb::ListMovesResponse>(json!({"moves": moves, "linked": cards}))
}

/// The moves' columns Moves.move reads, with who made each (`m`: item_moves).
const MOVES: &str = "SELECT m.id, m.from_state, m.to_state, m.from_category, m.to_category, m.reason, m.evidence, \
                            m.at, m.undone_at, m.undo_of, m.from_ref, m.to_ref, b.id AS by FROM item_moves m \
                     LEFT JOIN members b ON b.id = m.by_id";

/// One move, as a Transition or an UndoMove answers it: item `n` (its level's id `prefix`) moved by move `id`.
pub(crate) async fn made(call: &Call, ws: i64, prefix: &str, n: i64, id: i64) -> Result<Value, ApiError> {
    let kind: Option<String> = call.db.query_one("SELECT kind FROM items WHERE id = $1", &[&n]).await?.get(0);
    let rows = call.db.query(&format!("{MOVES} WHERE m.id = $1"), &[&id]).await?;
    Ok(shaped(call, ws, prefix, n, &kind.unwrap_or_default(), &rows).await?.remove(0))
}

/// Moves.move: item `n`'s moves (`rows`, MOVES' columns) as typed ones.
async fn shaped(call: &Call, ws: i64, prefix: &str, n: i64, kind: &str, rows: &[Row]) -> Result<Vec<Value>, ApiError> {
    // a move to another project (MB-625): the projects its refs before and after are under, by their keys
    let mut keys: Vec<String> = vec![];
    for r in rows {
        for col in ["from_ref", "to_ref"] {
            if let Some(x) = r.get::<_, Option<String>>(col).filter(|x| !x.is_empty()) {
                keys.push(ref_key(&x).to_string());
            }
        }
    }
    let projects: HashMap<String, i64> = call
        .db
        .query(
            "SELECT ref, id FROM items WHERE level = 'project' AND workspace_id = $1 AND ref = ANY($2)",
            &[&ws, &keys],
        )
        .await?
        .iter()
        .map(|r| (r.get(0), r.get(1)))
        .collect();
    let mut moves = vec![];
    for r in rows {
        let text = |col: &str| r.get::<_, Option<String>>(col).filter(|x| !x.is_empty());
        let mut m = json!({"id": format!("move_{}", r.get::<_, i64>("id")), "item": {"id": format!("{prefix}_{n}")},
                           "at": stamp(r.get("at")),
                           "toState": state(kind, r.get("to_state"), text("to_category").as_deref())?});
        if let Some(from) = text("from_state") {
            m["fromState"] = state(kind, &from, text("from_category").as_deref())?;
        }
        if let Some(by) = r.get::<_, Option<i64>>("by") {
            m["by"] = json!({"id": format!("mem_{by}")});
        }
        if let Some(why) = text("reason") {
            m["reason"] = why.into();
        }
        let ev = match text("evidence").map(|t| serde_json::from_str::<Value>(&t)) {
            None | Some(Ok(Value::Null)) => Map::new(),
            Some(Ok(Value::Object(o))) => o,
            _ => return Err(to_python("evidence that isn't an object")),
        };
        let mut ev = ev;
        for (key, field) in [("url", "evidence"), ("event", "event")] {
            match ev.remove(key) {
                Some(Value::String(s)) if !s.is_empty() => m[field] = s.into(),
                None | Some(Value::Null) | Some(Value::String(_)) => {}
                Some(v) if !crate::items::truthy(&v) => {}
                Some(_) => return Err(to_python("evidence whose url or event isn't text")),
            }
        }
        if !ev.is_empty() {
            let detail = Value::Object(ev);
            if !struct_safe(&detail) {
                return Err(to_python("evidence a Struct holds otherwise"));
            }
            m["detail"] = detail;
        }
        if let Some(t) = r.get::<_, Option<f64>>("undone_at") {
            m["undoneAt"] = stamp(t).into();
        }
        if let Some(u) = r.get::<_, Option<i64>>("undo_of") {
            m["undoOf"] = json!({"id": format!("move_{u}")});
        }
        if let Some(old) = text("from_ref") {
            m["oldRef"] = old.into();
        }
        for (col, field) in [("from_ref", "fromProject"), ("to_ref", "toProject")] {
            if let Some(p) = text(col).and_then(|x| projects.get(ref_key(&x)).copied()) {
                m[field] = json!({"id": format!("project_{p}")});
            }
        }
        moves.push(m);
    }
    Ok(moves)
}
