//! ProjectService.ListProjects (projects_service.proto) as Python's core answers it: typed/projects.py `ListProjects`,
//! each project's Work as items.rs makes it (`Typed.project`), with where its board comes from (project_sources).

use serde_json::{json, Value};

use crate::auditlog::struct_safe;
use crate::error::ApiError;
use crate::items::{loads, to_python, truthy, typed, word, COLUMNS};
use crate::linked::linked;
use crate::workspace::{invalid, rules};
use crate::{stamp, Call};

/// ListProjects: the workspace's live projects, or its archived ones, by key.
pub async fn list_projects(call: Call, given: Value) -> Result<Value, ApiError> {
    let req: pointman_types::pb::ListProjectsRequest = call.parse(given)?;
    let mut found = vec![];
    rules(&mut found, "workspace", &req.workspace);
    invalid(found)?;
    let w = call.workspace(&req.workspace).await?;
    let sql = format!(
        "SELECT {COLUMNS}, s.item_id AS source_of, s.extension, s.open, s.target AS source_target \
         FROM items i LEFT JOIN project_sources s ON s.item_id = i.id \
         WHERE i.workspace_id = $1 AND i.level = 'project' AND i.archived_at IS {} ORDER BY i.ref",
        if req.archived { "NOT NULL" } else { "NULL" }
    );
    let rows = call.db.query(&sql, &[&w.id]).await?;
    let mut t = typed(&call, &w, &rows).await?;
    let mut projects = vec![];
    for (r, work) in rows.iter().zip(t.works.drain(..)) {
        let id: i64 = r.get("id");
        let mem = |id: i64| json!({"id": format!("mem_{id}")});
        let mut p = json!({"id": format!("project_{id}"), "key": r.get::<_, Option<String>>("ref").unwrap_or_default(),
                           "work": work, "auto": r.get::<_, i32>("auto") != 0, "rank": r.get::<_, String>("rank"),
                           "progress": t.progress.remove(&id).unwrap_or_default()});
        if let Some(l) = r.get::<_, Option<i64>>("lead_id") {
            p["lead"] = mem(l);
        }
        if let Some(parent) = r.get::<_, Option<i64>>("parent_id") {
            if t.levels.get(&parent).is_some_and(|l| l == "initiative") {
                p["initiative"] = json!({"id": format!("init_{parent}")});
            }
        }
        for col in ["goal", "team"] {
            if let Some(v) = r.get::<_, Option<String>>(col).filter(|v| !v.is_empty()) {
                p[col] = v.into();
            }
        }
        if let Some(e) =
            word("pointman.v1.Task.Priority", "PRIORITY_", &r.get::<_, Option<String>>("priority").unwrap_or_default())?
        {
            p["priority"] = e.into();
        }
        if let Some(t) = r.get::<_, Option<f64>>("archived_at") {
            p["archivedAt"] = stamp(t).into();
        }
        if r.get::<_, Option<i64>>("source_of").is_some() {
            let (ext, open): (String, String) = (r.get("extension"), r.get("open"));
            p["source"] = json!({"extension": {"id": ext}, "open": open});
            match loads(r.get("source_target"))? {
                t if !truthy(&t) => {}
                t @ Value::Object(_) if struct_safe(&t) => p["source"]["target"] = t,
                _ => return Err(to_python("a source's target a Struct holds otherwise")),
            }
        }
        projects.push(p);
    }
    let held: Vec<(&Value, &str)> = projects.iter().map(|p| (p, "pointman.v1.Project")).collect();
    let cards = linked(&call, &w, &held).await?;
    call.answer::<pointman_types::pb::ListProjectsResponse>(json!({"projects": projects, "linked": cards}))
}
