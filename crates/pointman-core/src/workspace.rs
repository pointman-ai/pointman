//! The workspace a call is in, as typed/routes.py checks it before every call whose request has `workspace`: its
//! WorkspaceRef as the ws_N it names (refs.py `workspace_key`), then the caller a member of it (server/v1/common.py
//! `workspace`), with Python's refusals in Python's words. And whom its reader may see named there (convert.py
//! `member_seen`): a member of the workspace, or someone who wrote a post the reader can see in it.

use std::sync::LazyLock;

use regex::Regex;
use serde_json::json;

use crate::error::ApiError;
use crate::Call;

/// The caller's workspace, and their role in it.
#[derive(Clone, Debug)]
pub struct Workspace {
    pub id: i64,
    pub slug: String,
    pub role: String,
}

/// Broken protovalidate rules, as typed/routes.py answers them: 422, each violation's field and words, joined.
pub fn invalid(found: Vec<(String, String)>) -> Result<(), ApiError> {
    if found.is_empty() {
        return Ok(());
    }
    let message = found.iter().map(|(f, m)| format!("{f}: {m}")).collect::<Vec<_>>().join("; ");
    let mut e = ApiError::new(422, "invalid_request", message);
    e.more.insert("violations".into(), found.iter().map(|(f, m)| json!({"field": f, "message": m})).collect());
    Err(e)
}

/// A string field's `pattern` rule, as protovalidate words a value that breaks it.
pub fn pattern(found: &mut Vec<(String, String)>, field: &str, value: &str, re: &Regex) {
    if !re.is_match(value) {
        found.push((field.into(), format!("does not match regex pattern `{}`", re.as_str())));
    }
}

/// refs.proto's WorkspaceRef rules: an id or a name, each of its shape, and a name never shaped like an id.
pub fn rules(found: &mut Vec<(String, String)>, at: &str, r: &pointman_types::pb::WorkspaceRef) {
    static ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^ws_[1-9][0-9]*$").unwrap());
    static NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[a-z0-9][a-z0-9_-]{0,31}$").unwrap());
    static ID_SHAPED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[a-z]+_[0-9]+$").unwrap());
    if !r.id.is_empty() {
        pattern(found, &format!("{at}.id"), &r.id, &ID);
    }
    if !r.name.is_empty() {
        pattern(found, &format!("{at}.name"), &r.name, &NAME);
        if ID_SHAPED.is_match(&r.name) {
            found.push((format!("{at}.name"), "a name is never shaped like an id".into()));
        }
    }
    if r.id.is_empty() && r.name.is_empty() {
        found.push((at.into(), "give its id or its name".into()));
    }
}

/// A kind's id as core's number (common.py `decode`): its prefix, then at most 18 digits; else that kind's 404.
pub fn decode(prefix: &str, what: &str, id: &str) -> Result<i64, ApiError> {
    let (p, n) = id.split_once('_').unwrap_or((id, ""));
    if p != prefix || n.is_empty() || n.len() > 18 || !n.bytes().all(|b| b.is_ascii_digit()) {
        return Err(not_found(what));
    }
    n.parse().map_err(|_| not_found(what))
}

pub fn not_found(what: &str) -> ApiError {
    ApiError::new(404, "not_found", format!("no such {what}"))
}

impl Call {
    /// The workspace the request names, with the caller a member of it, kept for the answer's names (refs.rs).
    pub async fn workspace(&self, r: &pointman_types::pb::WorkspaceRef) -> Result<Workspace, ApiError> {
        // checked already in this request, for this caller (GetLaunch's parts): not looked up again
        if let Some(w) = self.w.get().filter(|w| r.name.is_empty() && r.id == format!("ws_{}", w.id)) {
            return Ok(w.clone());
        }
        let mut id = r.id.clone();
        if !r.name.is_empty() {
            let row = self.db.query_opt("SELECT id FROM workspaces WHERE slug = $1", &[&r.name.to_lowercase()]).await?;
            let Some(row) = row else {
                return Err(ApiError::new(404, "not_found", format!("workspace: no workspace {}", r.name)));
            };
            let want = format!("ws_{}", row.get::<_, i64>(0));
            if !id.is_empty() && id != want {
                return Err(ApiError::new(
                    422,
                    "invalid_request",
                    format!("workspace: {} is {want}, not {id}", r.name),
                ));
            }
            id = want;
        }
        let n = decode("ws", "workspace", &id)?;
        let row = self
            .db
            .query_opt(
                "SELECT w.id, w.slug, m.role FROM workspaces w \
                 JOIN workspace_members m ON m.workspace_id = w.id AND m.member_id = $1 WHERE w.id = $2",
                &[&self.p.member_id, &n],
            )
            .await?
            .ok_or_else(|| not_found("workspace"))?;
        let w = Workspace { id: row.get(0), slug: row.get(1), role: row.get(2) };
        let _ = self.w.set(w.clone());
        Ok(w)
    }
}

/// The workspace of the machine numbered in `$1` (node_binding.workspace_of_machine): its node token's, else the one
/// that sent its key's, else the first workspace's.
pub const WORKSPACE_OF: &str = "COALESCE(
    (SELECT w.workspace_id FROM node_machines n JOIN tokens t ON t.id = n.token_id
     JOIN workspace_members w ON w.member_id = t.member_id WHERE n.machine_id = $1
     ORDER BY n.bound_at, w.workspace_id LIMIT 1),
    (SELECT w.workspace_id FROM machine_keys k JOIN tokens t ON t.name = k.token_name
     JOIN workspace_members w ON w.member_id = t.member_id WHERE k.machine_id = $1
     ORDER BY w.workspace_id LIMIT 1), 1)";

/// node_binding.workspace_of_machine: the workspace of the machine called `name`, the first's for a name none has.
pub async fn workspace_of_machine(call: &Call, name: &str) -> Result<i64, ApiError> {
    let sql = format!("SELECT {}", WORKSPACE_OF.replace("$1", "(SELECT id FROM machines WHERE name = $1)"));
    Ok(call.db.query_one(&sql, &[&name]).await?.get(0))
}

/// node_binding.known_machine_in: another workspace's machine is "no machine called X", as if it weren't there, so a
/// job or a check names only the caller's own machines (MB-1022).
pub async fn known_machine_in(call: &Call, ws: i64, name: &str) -> Result<(), ApiError> {
    if workspace_of_machine(call, name).await? != ws {
        return Err(ApiError::new(404, "not_found", format!("no machine called {name}")));
    }
    Ok(())
}

/// typed/jobs.py `mine`: the machines of these in workspace `ws`.
pub async fn mine(call: &Call, ws: i64, machines: Vec<String>) -> Result<Vec<String>, ApiError> {
    let mut out = vec![];
    for m in machines {
        if workspace_of_machine(call, &m).await? == ws {
            out.push(m);
        }
    }
    Ok(out)
}

/// SQL on `members m` for those the reader (`$me`) may see named in the workspace (`$ws`): a member of it, or one
/// who wrote a post there the reader can see (convert.py `member_seen` over `seen` and `visible`).
pub fn member_seen(ws: &str, me: &str) -> String {
    format!(
        "(m.id IN (SELECT member_id FROM workspace_members WHERE workspace_id = {ws}) \
         OR EXISTS (SELECT 1 FROM messages wrote JOIN channels ch ON ch.id = wrote.channel_id \
                    WHERE wrote.author_id = m.id AND wrote.deleted = 0 AND ch.workspace_id = {ws} \
                    AND (ch.kind = 'channel' OR ch.id IN (SELECT channel_id FROM channel_members \
                                                          WHERE member_id = {me}))))"
    )
}

/// SQL on channels `ch` the reader (`$me`) can see in the workspace (`$ws`): a public one, or one they're in
/// (convert.py `seen`).
pub fn channel_seen(ws: &str, me: &str) -> String {
    format!(
        "ch.workspace_id = {ws} AND (ch.kind = 'channel' OR ch.id IN \
         (SELECT channel_id FROM channel_members WHERE member_id = {me}))"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_workspace_ref_breaks_its_rules_as_protovalidate_words_them() {
        let mut found = vec![];
        let r = pointman_types::pb::WorkspaceRef { id: "ws_0".into(), ..Default::default() };
        rules(&mut found, "workspace", &r);
        assert_eq!(found, [("workspace.id".to_string(), "does not match regex pattern `^ws_[1-9][0-9]*$`".into())]);
        let mut found = vec![];
        rules(&mut found, "workspace", &Default::default());
        assert_eq!(found, [("workspace".to_string(), "give its id or its name".to_string())]);
    }

    #[test]
    fn decodes_as_common_py_does() {
        assert_eq!(decode("ws", "workspace", "ws_12").unwrap(), 12);
        for bad in ["ws_", "job_1", "ws_1x", "ws_1234567890123456789", "ws_-1"] {
            assert_eq!(decode("ws", "workspace", bad).unwrap_err().message, "no such workspace", "{bad}");
        }
    }
}
