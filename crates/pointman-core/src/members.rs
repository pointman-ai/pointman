//! MemberService (people_service.proto) as Python's core answers it: typed/workspaces.py over server/v1/people.py's
//! members. A member is listed as /v1's MemberOut reads them (MEMBER_SELECT), with what the typed layer adds: whether
//! everything the apps unlock is open to them, a robot's extension, an agent's harness, its handle as shown, and its
//! session's parent. Online is used the board in the last 10 minutes (board.LIVE_SECONDS): an app on Python's stream
//! keeps its person's last_seen fresh (stream.py), so this core reads the same from the table.

use std::collections::HashMap;
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{json, Value};

use crate::error::ApiError;
use crate::linked::linked;
use crate::machines::audit;
use crate::workspace::{invalid, not_found, pattern, rules, Workspace};
use crate::{now, stamp, Call};

/// sessions.py OPEN: a session that's there.
const OPEN: [&str; 5] = ["busy", "idle", "shell", "open", "waiting"];
/// board.py LIVE_SECONDS: seen this recently is online.
const LIVE_SECONDS: f64 = 600.0;
/// board.py UNUSED_DAYS: an agent added by hand gets this long to first use the board before it's unlisted.
const UNUSED_DAYS: f64 = 1.0;

/// people.py MEMBER_SELECT, with what typed/workspaces.py `unlocked` reads beside it: `$1` the workspace.
const MEMBER_SELECT: &str = "SELECT m.id, m.handle, m.name, m.kind, m.last_seen, m.description, m.avatar_sha, w.role, \
     m.session_id, m.session_status, m.cwd, (SELECT name FROM machines WHERE id = m.machine_id) AS machine, \
     pm.handle AS parent_handle, m.unlock_all, m.extension, m.shown, \
     CASE WHEN m.kind = 'agent' THEN COALESCE(cs.harness, cps.harness, \
     CASE WHEN cs.member_id IS NOT NULL OR cps.member_id IS NOT NULL THEN 'claude' END) END AS harness \
     FROM members m JOIN workspace_members w ON w.member_id = m.id AND w.workspace_id = $1 \
     LEFT JOIN agent_settings cs ON cs.member_id = m.id LEFT JOIN agent_settings cps ON cps.member_id = m.parent_id \
     LEFT JOIN members pm ON pm.id = m.parent_id \
     WHERE m.despawned_at IS NULL";

/// board.py `unlisted_sql`: agents nobody spawned that never posted, run nothing and have no open session, or (no
/// session) never woke and were never seen a day after they were added. `$2` is the open states, `$3` the cut-off.
const UNLISTED: &str = "SELECT u.id FROM members u \
     WHERE u.kind = 'agent' AND u.despawned_at IS NULL AND u.spawned_by IS NULL \
     AND NOT EXISTS (SELECT 1 FROM messages x WHERE x.author_id = u.id) \
     AND NOT EXISTS (SELECT 1 FROM agent_runs r WHERE r.member_id = u.id AND r.status IN ('running', 'cancelling')) \
     AND CASE WHEN u.session_id IS NOT NULL THEN COALESCE(u.session_status, '') <> ALL($2) \
     ELSE u.wake = 0 AND u.last_seen IS NULL AND u.created_at < $3 END";

/// board.py `mention_of`: a member's handle as shown (Atlas [Grokbot]), when they chose their name as it and it still
/// slugs to their handle.
fn mention_of(handle: &str, name: &str, shown: bool) -> Option<String> {
    // SHOWN, fullmatch: a letter or digit, then those, _.()[]- and single spaces
    static SHOWN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z0-9][A-Za-z0-9_.()\[\] -]*$").unwrap());
    static BRACKETS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\[\]()]").unwrap());
    static OTHER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[^a-z0-9_]+").unwrap());
    if !shown || name.is_empty() || name == handle || !SHOWN.is_match(name) || name.contains("  ") {
        return None;
    }
    let slug = OTHER.replace_all(&BRACKETS.replace_all(&name.to_lowercase(), ""), "-").trim_matches('-').to_string();
    (slug == handle).then(|| name.to_string())
}

/// Python's str.strip(): whitespace off both ends, \x1c-\x1f too (str.isspace).
fn strip(s: &str) -> &str {
    s.trim_matches(|c: char| c.is_whitespace() || ('\x1c'..='\x1f').contains(&c))
}

/// Rows of MEMBER_SELECT as Members (people.py `members_out`, typed/workspaces.py `members`).
async fn members_out(call: &Call, rows: &[tokio_postgres::Row]) -> Result<Vec<Value>, ApiError> {
    let mut parents: Vec<String> = rows
        .iter()
        .filter(|r| r.get::<_, Option<String>>("session_id").is_some_and(|s| !s.is_empty()))
        .filter_map(|r| r.get::<_, Option<String>>("parent_handle"))
        .collect();
    parents.sort();
    parents.dedup();
    let parent_ids: HashMap<String, i64> = if parents.is_empty() {
        HashMap::new()
    } else {
        let found = call.db.query("SELECT handle, id FROM members WHERE handle = ANY($1)", &[&parents]).await?;
        found.iter().map(|r| (r.get(0), r.get(1))).collect()
    };
    let recent = now() - LIVE_SECONDS;
    let mut out = vec![];
    for r in rows {
        let id: i64 = r.get("id");
        let (handle, name, kind): (String, String, String) = (r.get("handle"), r.get("name"), r.get("kind"));
        let last_seen: Option<f64> = r.get("last_seen");
        let mut m = json!({
            "id": format!("mem_{id}"),
            "kind": match kind.as_str() {
                "human" => "KIND_PERSON",
                "agent" => "KIND_AGENT",
                "robot" => "KIND_ROBOT",
                _ => "KIND_UNSPECIFIED",
            },
            "handle": &handle,
            "name": &name,
            "role": match r.get::<_, String>("role").as_str() {
                "owner" => "ROLE_OWNER",
                "admin" => "ROLE_ADMIN",
                "member" => "ROLE_MEMBER",
                "guest" => "ROLE_GUEST",
                "agent" => "ROLE_AGENT",
                _ => "ROLE_UNSPECIFIED",
            },
            "online": last_seen.unwrap_or(0.0) > recent,
            "unlockAll": r.get::<_, i32>("unlock_all") != 0,
        });
        if let Some(d) = r.get::<_, Option<String>>("description") {
            m["description"] = d.into();
        }
        if let Some(t) = last_seen {
            m["lastSeenAt"] = stamp(t).into();
        }
        if let Some(sha) = r.get::<_, Option<String>>("avatar_sha").filter(|s| !s.is_empty()) {
            m["avatarUrl"] = call.core.media_url(&sha, "avatar.webp").into();
        }
        if r.get::<_, Option<String>>("session_id").is_some_and(|s| !s.is_empty()) {
            let status: Option<String> = r.get("session_status");
            let open = status.is_some_and(|s| OPEN.contains(&s.as_str()));
            let mut s = json!({"agent": {"id": format!("mem_{id}")}, "open": open});
            if let Some(machine) = r.get::<_, Option<String>>("machine").filter(|s| !s.is_empty()) {
                s["machine"] = json!({"name": machine});
                m["machine"] = json!({"name": machine});
            }
            if let Some(folder) = r.get::<_, Option<String>>("cwd").filter(|s| !s.is_empty()) {
                s["folder"] = folder.into();
            }
            let parent = r.get::<_, Option<String>>("parent_handle").and_then(|h| parent_ids.get(&h).copied());
            if let Some(p) = parent {
                s["parent"] = json!({"id": format!("mem_{p}")});
            }
            m["session"] = s;
        }
        if let Some(ext) = r.get::<_, Option<String>>("extension").filter(|s| !s.is_empty()) {
            m["extension"] = json!({"id": ext});
        }
        if let Some(h) = r.get::<_, Option<String>>("harness").filter(|h| kind == "agent" && !h.is_empty()) {
            m["harness"] = json!({"id": h});
        }
        let shown = r.get::<_, i32>("shown") != 0;
        if let Some(said) = mention_of(&handle, &name, shown) {
            m["mention"] = said.into();
        }
        out.push(m);
    }
    Ok(out)
}

/// people.py `member_row`: the workspace's member with this handle (any @ off, any case), not despawned; else 404.
async fn member_row(call: &Call, w: &Workspace, handle: &str) -> Result<Value, ApiError> {
    let handle = handle.trim_start_matches('@').to_lowercase();
    let rows = call.db.query(&format!("{MEMBER_SELECT} AND m.handle = $2"), &[&w.id, &handle]).await?;
    if rows.is_empty() {
        return Err(not_found("member"));
    }
    Ok(members_out(call, &rows[..1]).await?.remove(0))
}

/// refs.proto's MemberRef rules at `at`: given (when `required`), an id or a name, each of its shape.
fn member_rules(found: &mut Vec<(String, String)>, at: &str, r: Option<&pointman_types::pb::MemberRef>) {
    static ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^mem_[1-9][0-9]*$").unwrap());
    static NAME: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^[A-Za-z0-9][A-Za-z0-9_.()\[\]-]*( [A-Za-z0-9_.()\[\]-]+)*$").unwrap());
    static ID_SHAPED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[a-z]+_[0-9]+$").unwrap());
    let Some(r) = r else { return found.push((at.into(), "value is required".into())) };
    if !r.id.is_empty() {
        pattern(found, &format!("{at}.id"), &r.id, &ID);
    }
    if !r.name.is_empty() {
        if r.name.chars().count() > 64 {
            found.push((format!("{at}.name"), "must be at most 64 characters".into()));
        }
        pattern(found, &format!("{at}.name"), &r.name, &NAME);
        if ID_SHAPED.is_match(&r.name) {
            found.push((format!("{at}.name"), "a name is never shaped like an id".into()));
        }
    }
    if r.id.is_empty() && r.name.is_empty() {
        found.push((at.into(), "give its id or its name".into()));
    }
}

/// A request's MemberRef by name as its handle (refs.py `resolve`), before the call runs: a name, or a handle as
/// shown, looked up (404 when nobody has it), an id beside it checked (422). None for an id alone.
async fn resolve(call: &Call, at: &str, r: &pointman_types::pb::MemberRef) -> Result<Option<String>, ApiError> {
    if r.name.is_empty() {
        return Ok(None);
    }
    // names.py `handle_of`: @scene and Scene are scene; a handle as shown is its chooser's
    let bare = r.name.trim_start_matches('@');
    let handle = if bare.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-') && !bare.is_empty() {
        bare.to_lowercase()
    } else {
        let row = call
            .db
            .query_opt(
                "SELECT handle FROM members WHERE handle = $1 AND shown = 1 AND lower(name) = lower($2)",
                &[&slug_of(bare), &bare],
            )
            .await?;
        row.map_or_else(|| bare.to_string(), |r| r.get(0))
    };
    let row = call.db.query_opt("SELECT id FROM members WHERE handle = $1", &[&handle]).await?;
    let Some(row) = row else {
        return Err(ApiError::new(404, "not_found", format!("{at}: no member {}", r.name)));
    };
    let want = format!("mem_{}", row.get::<_, i64>(0));
    if !r.id.is_empty() && r.id != want {
        let said = format!("{} is {want}, not {}", r.name, r.id);
        let mut e = ApiError::new(422, "invalid_request", format!("{at}: {said}"));
        e.more.insert("violations".into(), json!([{"field": at, "message": said}]));
        return Err(e);
    }
    Ok(Some(handle.to_lowercase()))
}

/// typed/workspaces.py `handle_of`: the handle `resolve` found, else the handle of the member the id names (404 when
/// nobody has it).
async fn handle_of(call: &Call, r: &pointman_types::pb::MemberRef, named: Option<String>) -> Result<String, ApiError> {
    if let Some(h) = named {
        return Ok(h);
    }
    let n: i64 = r.id.split_once('_').and_then(|(_, n)| n.parse().ok()).unwrap_or(0);
    let row = call.db.query_opt("SELECT handle FROM members WHERE id = $1", &[&n]).await?;
    row.map(|r| r.get(0)).ok_or_else(|| not_found("member"))
}

/// board.py `slug_of`: the handle a shown name stands for.
fn slug_of(shown: &str) -> String {
    static BRACKETS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\[\]()]").unwrap());
    static OTHER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[^a-z0-9_]+").unwrap());
    OTHER.replace_all(&BRACKETS.replace_all(&shown.to_lowercase(), ""), "-").trim_matches('-').to_string()
}

/// ListMembers: people, agents and robots in the workspace, in that order, by handle; a page `after` how many came
/// before (typed/workspaces.py `paged`: 100 unless given, at most 500).
pub async fn list_members(call: Call, given: Value) -> Result<Value, ApiError> {
    let req: pointman_types::pb::ListMembersRequest = call.parse(given)?;
    let mut found = vec![];
    rules(&mut found, "workspace", &req.workspace);
    invalid(found)?;
    let w = call.workspace(&req.workspace).await?;
    let open: Vec<&str> = OPEN.to_vec();
    let cut = now() - UNUSED_DAYS * 86400.0;
    let sql =
        format!("{MEMBER_SELECT} AND m.id NOT IN ({UNLISTED}) ORDER BY m.kind = 'robot', m.kind = 'agent', m.handle");
    let mut rows = call.db.query(&sql, &[&w.id, &open, &cut]).await?;
    if let Some(kind) = req.kind {
        let want = match kind.to_i32() {
            1 => Some("human"),
            2 => Some("agent"),
            3 => Some("robot"),
            _ => None,
        };
        rows.retain(|r| Some(r.get::<_, String>("kind").as_str()) == want);
    }
    let start = match req.page.after.as_deref() {
        None => 0,
        Some(a) if !a.is_ascii() => return Err(ApiError::to_python("a page.after of digits past ASCII")),
        Some(a) if a.is_empty() || !a.bytes().all(|b| b.is_ascii_digit()) => {
            return Err(ApiError::new(422, "invalid_request", "page.after: the `next` of the page before"))
        }
        Some(a) => a.parse::<usize>().unwrap_or(usize::MAX),
    };
    let limit = match req.page.limit {
        Some(l) if !(1..=500).contains(&l) => {
            return Err(ApiError::new(422, "invalid_request", "page.limit: 1 to 500"))
        }
        Some(l) => l as usize,
        None => 100,
    };
    let more = start.saturating_add(limit) < rows.len();
    let rows: Vec<_> = rows.into_iter().skip(start).take(limit).collect();
    let listed = members_out(&call, &rows).await?;
    let held: Vec<(&Value, &str)> = listed.iter().map(|m| (m, "pointman.v1.Member")).collect();
    let mut out = json!({"members": listed, "page": {}, "linked": linked(&call, &w, &held).await?});
    if more {
        out["page"]["next"] = (start + limit).to_string().into();
    }
    call.answer::<pointman_types::pb::ListMembersResponse>(out)
}

/// GetMember: one member, by id or handle.
pub async fn get_member(call: Call, given: Value) -> Result<Value, ApiError> {
    let set = given.get("member").is_some();
    let req: pointman_types::pb::GetMemberRequest = call.parse(given)?;
    let mut found = vec![];
    rules(&mut found, "workspace", &req.workspace);
    member_rules(&mut found, "member", set.then_some(&*req.member));
    invalid(found)?;
    let w = call.workspace(&req.workspace).await?;
    let named = resolve(&call, "member", &req.member).await?;
    let handle = handle_of(&call, &req.member, named).await?;
    let m = member_row(&call, &w, &handle).await?;
    let cards = linked(&call, &w, &[(&m, "pointman.v1.Member")]).await?;
    call.answer::<pointman_types::pb::GetMemberResponse>(json!({"member": m, "linked": cards}))
}

/// The Member fields `changes` gives (protobuf's ListFields): those a proto3 field has with a value, any optional
/// one that's set.
fn fields_given(m: &pointman_types::pb::Member) -> Vec<&'static str> {
    let given = [
        ("id", !m.id.is_empty()),
        ("kind", m.kind.to_i32() != 0),
        ("handle", !m.handle.is_empty()),
        ("name", !m.name.is_empty()),
        ("description", m.description.is_some()),
        ("role", m.role.to_i32() != 0),
        ("online", m.online),
        ("machine", m.machine.is_set()),
        ("last_seen_at", m.last_seen_at.is_set()),
        ("despawned_at", m.despawned_at.is_set()),
        ("avatar_url", m.avatar_url.is_some()),
        ("session", m.session.is_set()),
        ("unlock_all", m.unlock_all.is_some()),
        ("extension", m.extension.is_set()),
        ("harness", m.harness.is_set()),
        ("mention", m.mention.is_some()),
    ];
    given.iter().filter(|(_, g)| *g).map(|(f, _)| *f).collect()
}

/// UpdateMember: open everything the apps unlock for a member, for testing. Owners and admins; audited.
pub async fn update_member(mut call: Call, given: Value) -> Result<Value, ApiError> {
    let set = given.get("member").is_some();
    let req: pointman_types::pb::UpdateMemberRequest = call.parse(given)?;
    let changed = req.changes.as_option().map(fields_given).unwrap_or_default();
    if changed.iter().any(|f| *f != "unlock_all") {
        // a Member's other fields are output only, each with rules of its own (Refs, ids): Python's checks word them
        return Err(ApiError::to_python("changes beyond unlock_all"));
    }
    let mut found = vec![];
    rules(&mut found, "workspace", &req.workspace);
    member_rules(&mut found, "member", set.then_some(&*req.member));
    invalid(found)?;
    let w = call.workspace(&req.workspace).await?;
    let named = resolve(&call, "member", &req.member).await?;
    let mask: Vec<String> = req.update_mask.as_option().map(|m| m.paths.clone()).unwrap_or_default();
    let mut paths: Vec<String> = if mask.is_empty() { changed.iter().map(|f| f.to_string()).collect() } else { mask };
    paths.sort();
    paths.dedup();
    let other: Vec<&str> = paths.iter().map(String::as_str).filter(|p| *p != "unlock_all").collect();
    if !other.is_empty() {
        return Err(ApiError::new(
            422,
            "invalid_request",
            format!(
                "changes: only unlock_all changes here (each member changes their own name, handle and \
                 description), not {}",
                other.join(", ")
            ),
        ));
    }
    let handle = handle_of(&call, &req.member, named).await?;
    let unlock = paths.iter().any(|p| p == "unlock_all").then(|| req.changes.unlock_all.unwrap_or(false));
    if !["owner", "admin"].contains(&w.role.as_str()) {
        return Err(ApiError::forbidden("a workspace's owners and admins change its members"));
    }
    let m = member_row(&call, &w, &handle).await?;
    if let Some(on) = unlock {
        let id = m["id"].as_str().unwrap_or_default().to_string();
        let n: i64 = id.trim_start_matches("mem_").parse().unwrap_or(0);
        let detail = json!({"handle": m["handle"], "on": on});
        let p = call.p.clone();
        let tx = call.write().await?;
        tx.execute("UPDATE members SET unlock_all = $1 WHERE id = $2", &[&i32::from(on), &n]).await?;
        audit(&tx, &p, w.id, "member.unlock_all", &id, Some(detail)).await?;
        tx.commit().await?;
    }
    let m = member_row(&call, &w, &handle).await?;
    call.answer::<pointman_types::pb::UpdateMemberResponse>(json!({"member": m}))
}

/// CreateMember: a robot of the workspace's own, for workflows to run as. Its owners only; audited.
pub async fn create_member(mut call: Call, given: Value) -> Result<Value, ApiError> {
    static HANDLE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[a-z0-9][a-z0-9_-]{1,31}$").unwrap());
    let req: pointman_types::pb::CreateMemberRequest = call.parse(given)?;
    let mut found = vec![];
    rules(&mut found, "workspace", &req.workspace);
    pattern(&mut found, "handle", &req.handle, &HANDLE);
    match req.name.chars().count() {
        0 => found.push(("name".into(), "must be at least 1 characters".into())),
        81.. => found.push(("name".into(), "must be at most 80 characters".into())),
        _ => {}
    }
    if req.kind.to_i32() != 3 {
        found.push(("kind".into(), "must be in list [3]".into()));
    }
    invalid(found)?;
    let w = call.workspace(&req.workspace).await?;
    let owner = call
        .db
        .query_opt(
            "SELECT 1 FROM workspace_members w JOIN members m ON m.id = w.member_id \
             WHERE w.workspace_id = $1 AND w.member_id = $2 AND w.role = 'owner' AND m.kind = 'human'",
            &[&w.id, &call.p.member_id],
        )
        .await?;
    if owner.is_none() {
        return Err(ApiError::forbidden("only the workspace's owners make its robots"));
    }
    let (name, p) = (strip(&req.name).to_string(), call.p.clone());
    let tx = call.write().await?;
    // robots.py `workspace_robot`
    if tx.query_opt("SELECT 1 FROM members WHERE handle = $1", &[&req.handle]).await?.is_some() {
        return Err(ApiError::new(409, "conflict", format!("@{} is taken: pick another handle", req.handle)));
    }
    let t = now();
    let rid: i64 = tx
        .query_one(
            "INSERT INTO members (handle, name, kind, description, created_at, robot_by) \
             VALUES ($1, $2, 'robot', $3, $4, $5) RETURNING id",
            &[&req.handle, &name, &"A robot of the workspace's, for workflows to run as", &t, &p.member_id],
        )
        .await?
        .get(0);
    tx.execute(
        "INSERT INTO workspace_members (workspace_id, member_id, role, joined_at) VALUES ($1, $2, 'agent', $3) \
         ON CONFLICT DO NOTHING",
        &[&w.id, &rid, &t],
    )
    .await?;
    let detail = json!({"member": rid, "name": name});
    audit(&tx, &p, w.id, "robot.create", &format!("@{}", req.handle), Some(detail)).await?;
    tx.commit().await?;
    let m = member_row(&call, &w, &req.handle).await?;
    call.answer::<pointman_types::pb::CreateMemberResponse>(json!({"member": m}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mentions_as_board_py_shows_them() {
        assert_eq!(mention_of("atlas-grokbot", "Atlas [Grokbot]", true).as_deref(), Some("Atlas [Grokbot]"));
        assert_eq!(mention_of("atlas-grokbot", "Atlas [Grokbot]", false), None);
        assert_eq!(mention_of("james", "James Briggs", true), None); // slugs to james-briggs
        assert_eq!(mention_of("a-b", "A  B", true), None); // two spaces
        assert_eq!(mention_of("scene", "scene", true), None);
    }

    #[test]
    fn slugs_and_strips_as_python_does() {
        assert_eq!(slug_of("Atlas [Grokbot]"), "atlas-grokbot");
        assert_eq!(slug_of("(x) y.z"), "x-y-z");
        assert_eq!(strip(" \x1fGTM refresh\u{a0}\n"), "GTM refresh");
    }
}
