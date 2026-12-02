//! WorkspaceService (workspaces_service.proto) as Python's core answers it: typed/workspaces.py over
//! server/v1/people.py. The workspaces you're in with your role, how long each keeps its agents' runs' words (its
//! owners and admins change that, audited), and core's status with the workspace's counts.

use std::collections::BTreeSet;

use serde_json::{json, Value};

use crate::error::ApiError;
use crate::machines::audit;
use crate::workspace::{invalid, pattern, rules};
use crate::{now, stamp, Call};

/// Python's package version (messageboard/__init__.py `__version__`) and its API's (server/v1 API_VERSION): what
/// GetWorkspaceStatus says core is. A test checks them against Python's files.
const VERSION: &str = "0.1.0";
const API_VERSION: &str = "2.0.0";

/// A workspace member's role as Member.Role (workspaces.py ROLES); none for a role it hasn't.
pub fn role(r: &str) -> Option<&'static str> {
    Some(match r {
        "owner" => "ROLE_OWNER",
        "admin" => "ROLE_ADMIN",
        "member" => "ROLE_MEMBER",
        "guest" => "ROLE_GUEST",
        "agent" => "ROLE_AGENT",
        _ => return None,
    })
}

/// workspaces.py `paged`: a page of a list Python answers whole, `after` being how many came before it, at most
/// `limit` (`default` unless given, 1 to `most`), and its PageInfo: the next page's `after`, `{}` on the last, as Python
/// always sets it.
pub fn paged<T>(
    items: Vec<T>,
    p: &pointman_types::pb::PageRequest,
    default: i32,
    most: i32,
) -> Result<(Vec<T>, Value), ApiError> {
    let start = match p.after.as_deref() {
        // str.isdigit takes digits past ASCII too (int() then refuses most): Python answers those
        Some(a) if !a.is_ascii() && a.chars().all(char::is_numeric) => {
            return Err(ApiError::to_python("a page's `after` in digits past ASCII"))
        }
        Some(a) if a.is_empty() || !a.bytes().all(|b| b.is_ascii_digit()) => {
            return Err(ApiError::new(422, "invalid_request", "page.after: the `next` of the page before"))
        }
        Some(a) => a.parse::<usize>().unwrap_or(usize::MAX),
        None => 0,
    };
    if p.limit.is_some_and(|l| !(1..=most).contains(&l)) {
        return Err(ApiError::new(422, "invalid_request", format!("page.limit: 1 to {most}")));
    }
    let limit = p.limit.unwrap_or(default) as usize;
    let page = if start.saturating_add(limit) < items.len() {
        json!({"next": (start + limit).to_string()})
    } else {
        json!({})
    };
    Ok((items.into_iter().skip(start).take(limit).collect(), page))
}

/// A workspace row (id, slug, name, role, trace_days) as a Workspace (workspaces.py `workspace_pb`).
fn workspace_out(r: &tokio_postgres::Row) -> Value {
    let mut w = json!({"id": format!("ws_{}", r.get::<_, i64>(0)), "slug": r.get::<_, String>(1),
                       "name": r.get::<_, String>(2), "traceDays": r.get::<_, Option<i32>>(4).unwrap_or(0)});
    if let Some(role) = role(&r.get::<_, String>(3)) {
        w["role"] = role.into();
    }
    w
}

/// The workspace a call checked, as a Workspace with your role.
async fn one(call: &Call, id: i64) -> Result<Value, ApiError> {
    let row = call
        .db
        .query_one(
            "SELECT w.id, w.slug, w.name, m.role, w.trace_days FROM workspaces w \
             JOIN workspace_members m ON m.workspace_id = w.id AND m.member_id = $1 WHERE w.id = $2",
            &[&call.p.member_id, &id],
        )
        .await?;
    Ok(workspace_out(&row))
}

/// ListWorkspaces: the workspaces you're in, oldest first.
pub async fn list_workspaces(call: Call, given: Value) -> Result<Value, ApiError> {
    let req: pointman_types::pb::ListWorkspacesRequest = call.parse(given)?;
    let rows = call
        .db
        .query(
            "SELECT w.id, w.slug, w.name, m.role, w.trace_days FROM workspaces w \
             JOIN workspace_members m ON m.workspace_id = w.id WHERE m.member_id = $1 ORDER BY w.id",
            &[&call.p.member_id],
        )
        .await?;
    let (rows, page) = paged(rows, &req.page, 100, 500)?;
    let out = json!({"workspaces": rows.iter().map(workspace_out).collect::<Vec<_>>(), "page": page});
    call.answer::<pointman_types::pb::ListWorkspacesResponse>(out)
}

/// GetWorkspace: one you're in.
pub async fn get_workspace(call: Call, given: Value) -> Result<Value, ApiError> {
    let req: pointman_types::pb::GetWorkspaceRequest = call.parse(given)?;
    let mut found = vec![];
    rules(&mut found, "workspace", &req.workspace);
    invalid(found)?;
    let w = call.workspace(&req.workspace).await?;
    let out = json!({"workspace": one(&call, w.id).await?});
    call.answer::<pointman_types::pb::GetWorkspaceResponse>(out)
}

/// workspaces.py `given`: an update's change list (AIP-134), the mask's paths, else the fields given; refused
/// (422) when it names any but `allowed`, in `what`'s words.
fn changes(
    listed: BTreeSet<String>,
    mask: &[String],
    allowed: &[&str],
    what: &str,
) -> Result<BTreeSet<String>, ApiError> {
    let paths: BTreeSet<String> = if mask.is_empty() { listed } else { mask.iter().cloned().collect() };
    let other: Vec<&str> = paths.iter().map(String::as_str).filter(|p| !allowed.contains(p)).collect();
    if !other.is_empty() {
        return Err(ApiError::new(422, "invalid_request", format!("changes: {what}, not {}", other.join(", "))));
    }
    Ok(paths)
}

/// UpdateWorkspace: how long it keeps its agents' runs' words (trace_days), by its owners and admins, audited with
/// the old and new values. Nothing given changes nothing.
pub async fn update_workspace(mut call: Call, given: Value) -> Result<Value, ApiError> {
    let req: pointman_types::pb::UpdateWorkspaceRequest = call.parse(given)?;
    let mut found = vec![];
    rules(&mut found, "workspace", &req.workspace);
    let ch = &*req.changes;
    if !ch.id.is_empty() {
        static ID: std::sync::LazyLock<regex::Regex> =
            std::sync::LazyLock::new(|| regex::Regex::new(r"^ws_[1-9][0-9]*$").unwrap());
        pattern(&mut found, "changes.id", &ch.id, &ID);
    }
    if ch.trace_days.is_some_and(|d| !(0..=36500).contains(&d)) {
        let said = "must be greater than or equal to 0 and less than or equal to 36500";
        found.push(("changes.trace_days".into(), said.into()));
    }
    invalid(found)?;
    let w = call.workspace(&req.workspace).await?;
    if !["owner", "admin"].contains(&w.role.as_str()) {
        return Err(ApiError::forbidden("only the workspace's owners and admins change its settings"));
    }
    // the fields given, as protobuf's ListFields names them: a plain field only when it isn't its zero
    let mut listed = BTreeSet::new();
    for (name, set) in [
        ("id", !ch.id.is_empty()),
        ("slug", !ch.slug.is_empty()),
        ("name", !ch.name.is_empty()),
        ("role", ch.role.to_i32() != 0),
        ("trace_days", ch.trace_days.is_some()),
    ] {
        if set {
            listed.insert(name.to_string());
        }
    }
    let paths = changes(listed, &req.update_mask.paths, &["trace_days"], "trace_days only")?;
    if paths.contains("trace_days") {
        let to = ch.trace_days.unwrap_or(0);
        let p = call.p.clone();
        let tx = call.write().await?;
        let was: i32 = tx.query_one("SELECT trace_days FROM workspaces WHERE id = $1", &[&w.id]).await?.get(0);
        if was != to {
            tx.execute("UPDATE workspaces SET trace_days = $1 WHERE id = $2", &[&to, &w.id]).await?;
            let detail = json!({"trace_days": {"from": was, "to": to}});
            audit(&tx, &p, w.id, "workspace.update", &format!("ws_{}", w.id), Some(detail)).await?;
        }
        tx.commit().await?;
    }
    let out = json!({"workspace": one(&call, w.id).await?});
    call.answer::<pointman_types::pb::UpdateWorkspaceResponse>(out)
}

/// GetWorkspaceStatus: core's version, where it keeps files and its database, and the workspace's counts (files,
/// versions, open notes, open jobs that aren't an agent's, a secret's or a sign-in's, and the bytes its files use).
pub async fn get_workspace_status(call: Call, given: Value) -> Result<Value, ApiError> {
    let req: pointman_types::pb::GetWorkspaceStatusRequest = call.parse(given)?;
    let mut found = vec![];
    rules(&mut found, "workspace", &req.workspace);
    invalid(found)?;
    let w = call.workspace(&req.workspace).await?;
    let files = "SELECT a.id FROM assets a JOIN projects pr ON pr.id = a.project_id WHERE pr.workspace_id = $1";
    let sql = format!(
        "SELECT (SELECT COUNT(*) FROM ({files}) f), \
                (SELECT COUNT(*) FROM versions WHERE asset_id IN ({files})), \
                (SELECT COUNT(*) FROM notes WHERE asset_id IN ({files}) AND deleted = 0 AND resolved = 0), \
                (SELECT COUNT(*) FROM requests WHERE workspace_id = $1 AND status IN ('queued', 'running') \
                    AND substr(kind, 1, 6) != 'agent.' AND substr(kind, 1, 7) != 'secret_' \
                    AND substr(kind, 1, 6) != 'oauth_'), \
                (SELECT COALESCE(SUM(b.size), 0)::bigint FROM blobs b WHERE b.held_on IS NULL AND b.sha256 IN ( \
                    SELECT f.sha256 FROM files f JOIN versions v ON v.id = f.version_id \
                    WHERE v.asset_id IN ({files})))"
    );
    let r = call.db.query_one(&sql, &[&w.id]).await?;
    let storage =
        if std::env::var("MB_STORAGE").ok().as_deref() == Some("s3") { "STORAGE_S3" } else { "STORAGE_LOCAL" };
    let out = json!({"workspaceStatus": {
        "version": VERSION, "api": API_VERSION, "storage": storage, "database": "DATABASE_POSTGRES",
        "time": stamp(now()),
        "counts": {"files": r.get::<_, i64>(0), "versions": r.get::<_, i64>(1), "openNotes": r.get::<_, i64>(2),
                   "openJobs": r.get::<_, i64>(3), "bytesStored": r.get::<_, i64>(4)},
    }});
    call.answer::<pointman_types::pb::GetWorkspaceStatusResponse>(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn says_the_versions_python_says() {
        let init = include_str!("../../../src/messageboard/__init__.py");
        assert!(init.contains(&format!("__version__ = \"{VERSION}\"")));
        let v1 = include_str!("../../../src/messageboard/server/v1/__init__.py");
        assert!(v1.contains(&format!("API_VERSION = \"{API_VERSION}\"")));
    }

    #[test]
    fn pages_by_how_many_came_before() {
        let p = |after: Option<&str>, limit| pointman_types::pb::PageRequest {
            after: after.map(Into::into),
            limit,
            ..Default::default()
        };
        let items = vec![1, 2, 3];
        assert_eq!(paged(items.clone(), &p(None, Some(2)), 100, 500).unwrap(), (vec![1, 2], json!({"next": "2"})));
        assert_eq!(paged(items.clone(), &p(Some("2"), Some(2)), 100, 500).unwrap(), (vec![3], json!({})));
        assert_eq!(paged(items.clone(), &p(Some("9"), None), 100, 500).unwrap(), (vec![], json!({})));
        for bad in [p(Some("x"), None), p(Some(""), None), p(Some("-1"), None), p(None, Some(0)), p(None, Some(501))] {
            assert_eq!(paged(items.clone(), &bad, 100, 500).unwrap_err().status, 422);
        }
        assert_eq!(paged(items, &p(Some("²"), None), 100, 500).unwrap_err().code, "to_python");
    }

    #[test]
    fn a_change_list_is_the_mask_else_the_fields_given() {
        let set = |s: &[&str]| s.iter().map(|x| x.to_string()).collect::<BTreeSet<_>>();
        assert_eq!(changes(set(&["trace_days"]), &[], &["trace_days"], "x").unwrap(), set(&["trace_days"]));
        assert!(changes(set(&["name"]), &["trace_days".into()], &["trace_days"], "x").is_ok());
        let e = changes(set(&["slug", "name"]), &[], &["trace_days"], "trace_days only").unwrap_err();
        assert_eq!(e.message, "changes: trace_days only, not name, slug");
    }
}
