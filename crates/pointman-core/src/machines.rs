//! MachineService (nodes_service.proto) as Python's core answers it: typed/nodes.py over server/v1/people.py's
//! machines and vault.py's keys. A machine is in the workspace its node token is (node_binding.workspace_of_machine);
//! its key is approved, or turned down, by the workspace's owners and admins through an app, and audited.

use std::collections::HashMap;
use std::sync::LazyLock;

use base64::Engine;
use regex::Regex;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::error::ApiError;
use crate::linked::linked;
use crate::workspace::{invalid, not_found, pattern, rules, Workspace};
use crate::{now, py, stamp, Call};

/// The workspace of the machine numbered in `$1` (node_binding.workspace_of_machine): its node token's, else the one
/// that sent its key's, else the first workspace's.
const WORKSPACE_OF: &str = "COALESCE(
    (SELECT w.workspace_id FROM node_machines n JOIN tokens t ON t.id = n.token_id
     JOIN workspace_members w ON w.member_id = t.member_id WHERE n.machine_id = $1
     ORDER BY n.bound_at, w.workspace_id LIMIT 1),
    (SELECT w.workspace_id FROM machine_keys k JOIN tokens t ON t.name = k.token_name
     JOIN workspace_members w ON w.member_id = t.member_id WHERE k.machine_id = $1
     ORDER BY w.workspace_id LIMIT 1), 1)";

/// A machine's key as vault.py's KEY reads it, with the devices its node pinned (devices.pinned_on).
const KEY: &str = "SELECT mc.id, mc.name, k.public_key, k.approved_key, k.token_name, k.approved_token_name, \
     k.updated_at, k.approved_at, k.approved_by, d.devices FROM machine_keys k JOIN machines mc ON mc.id = k.machine_id \
     LEFT JOIN machine_devices d ON d.machine_id = k.machine_id";

/// refs.proto's MachineRef rules, at `at` (`machine`, `fixes.machine`): given (when `required`), an id or a name,
/// each of its shape, a name never shaped like an id.
pub fn machine_rules(found: &mut Vec<(String, String)>, at: &str, r: Option<&pointman_types::pb::MachineRef>) {
    static ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^machine_[1-9][0-9]*$").unwrap());
    static NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z0-9_-]{1,32}$").unwrap());
    static ID_SHAPED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[a-z]+_[0-9]+$").unwrap());
    let Some(r) = r else { return found.push((at.into(), "value is required".into())) };
    if r.id.is_empty() && r.name.is_empty() {
        return found.push((at.into(), "give its id or its name".into()));
    }
    if !r.id.is_empty() {
        pattern(found, &format!("{at}.id"), &r.id, &ID);
    }
    if !r.name.is_empty() {
        pattern(found, &format!("{at}.name"), &r.name, &NAME);
        if ID_SHAPED.is_match(&r.name) {
            found.push((format!("{at}.name"), "a name is never shaped like an id".into()));
        }
    }
}

/// A request's MachineRef as the machine's name (refs.py `resolve`): a name looked up (404 when none has it), an id
/// given beside it checked (422), an id alone named ("" when none has it, as Python leaves it).
pub async fn machine_name(call: &Call, at: &str, r: &pointman_types::pb::MachineRef) -> Result<String, ApiError> {
    if r.name.is_empty() {
        let n = r.id.strip_prefix("machine_").and_then(|n| n.parse::<i64>().ok()).unwrap_or(0);
        let row = call.db.query_opt("SELECT name FROM machines WHERE id = $1", &[&n]).await?;
        return Ok(row.map_or(String::new(), |r| r.get(0)));
    }
    let row = call.db.query_opt("SELECT id FROM machines WHERE name = $1", &[&r.name]).await?;
    let Some(row) = row else {
        return Err(ApiError::new(404, "not_found", format!("{at}: no machine {}", r.name)));
    };
    let want = format!("machine_{}", row.get::<_, i64>(0));
    if !r.id.is_empty() && r.id != want {
        let said = format!("{} is {want}, not {}", r.name, r.id);
        return invalid(vec![(at.into(), said)]).map(|_| String::new());
    }
    Ok(r.name.clone())
}

/// vault.py `fingerprint`: a key short enough to compare by eye, 3F2A-91C0-77DE-1B44.
fn fingerprint(public: &str) -> Result<String, ApiError> {
    let raw = base64::engine::general_purpose::STANDARD.decode(public).ok().filter(|r| r.len() == 32);
    let raw = raw.ok_or_else(|| ApiError::new(500, "internal", "a machine's key isn't an X25519 public key"))?;
    let h = hex::encode_upper(Sha256::digest(raw));
    Ok([&h[0..4], &h[4..8], &h[8..12], &h[12..16]].join("-"))
}

/// A key's row as a Machine (typed/nodes.py `machine_pb` over vault.py `key_out`): approved, pending (never
/// approved) or changed (a new key, or another node token than the one approved).
async fn machine_out(call: &Call, rows: &[tokio_postgres::Row]) -> Result<Vec<Value>, ApiError> {
    let handles: Vec<String> = rows
        .iter()
        .filter_map(|r| r.get::<_, Option<String>>(8))
        .map(|h| h.trim_start_matches('@').to_lowercase())
        .collect();
    let members: HashMap<String, i64> = call
        .db
        .query("SELECT handle, id FROM members WHERE handle = ANY($1)", &[&handles])
        .await?
        .iter()
        .map(|r| (r.get(0), r.get(1)))
        .collect();
    let mut out = vec![];
    for r in rows {
        let (id, name, public, approved): (i64, String, String, Option<String>) =
            (r.get(0), r.get(1), r.get(2), r.get(3));
        let (token, approved_token): (Option<String>, Option<String>) = (r.get(4), r.get(5));
        let state = match &approved {
            None => "STATE_PENDING",
            Some(a) if *a == public && (approved_token.is_none() || approved_token == token) => "STATE_APPROVED",
            Some(_) => "STATE_CHANGED",
        };
        let devices: Vec<String> =
            r.get::<_, Option<String>>(9).and_then(|d| serde_json::from_str(&d).ok()).unwrap_or_default();
        let mut m = json!({"name": name, "id": format!("machine_{id}"), "state": state,
                           "fingerprint": fingerprint(&public)?, "devices": devices});
        if let Some(a) = &approved {
            m["approvedFingerprint"] = fingerprint(a)?.into();
            m["key"] = a.clone().into();
        }
        if let Some(t) = r.get::<_, Option<f64>>(6) {
            m["sentAt"] = stamp(t).into();
        }
        if let Some(t) = r.get::<_, Option<f64>>(7) {
            m["approvedAt"] = stamp(t).into();
        }
        let by = r.get::<_, Option<String>>(8).map(|h| h.trim_start_matches('@').to_lowercase());
        if let Some(n) = by.and_then(|h| members.get(&h)) {
            m["approvedBy"] = json!({"id": format!("mem_{n}")});
        }
        out.push(m);
    }
    Ok(out)
}

/// One page of a list Python answers whole (typed/agents.py `page`): after the key `after` names, at most `limit`
/// (50 unless given, 1 to 200), and the next page's key.
pub fn page<T>(
    items: Vec<T>,
    p: &pointman_types::pb::PageRequest,
    key: impl Fn(&T) -> String,
) -> Result<(Vec<T>, Option<String>), ApiError> {
    let limit = p.limit.unwrap_or(50).clamp(1, 200) as usize;
    let start = match p.after.as_deref() {
        Some(after) => {
            let at = items.iter().position(|i| key(i) == after);
            at.ok_or_else(|| ApiError::bad("page.after: the `next` of the last page"))? + 1
        }
        None => 0,
    };
    let more = start + limit < items.len();
    let got: Vec<T> = items.into_iter().skip(start).take(limit).collect();
    let next = more.then(|| got.last().map(&key).unwrap_or_default());
    Ok((got, next))
}

/// people.py `owner_or_admin`: a workspace's owners and admins, through an app.
fn owner_or_admin(call: &Call, w: &Workspace) -> Result<(), ApiError> {
    if call.p.token_kind.as_deref() != Some("app") || !["owner", "admin"].contains(&w.role.as_str()) {
        return Err(ApiError::forbidden(
            "a workspace's owners and admins decide which machines get secrets, through an app",
        ));
    }
    Ok(())
}

/// The machine's number, when it's this workspace's (people.py `own_machine`): else 404. One no machine has is the
/// first workspace's, as Python counts it, and has no number.
async fn own_machine(call: &Call, w: &Workspace, machine: &str) -> Result<Option<i64>, ApiError> {
    let n: Option<i64> =
        call.db.query_opt("SELECT id FROM machines WHERE name = $1", &[&machine]).await?.map(|r| r.get(0));
    let ws: i64 = match n {
        Some(n) => call.db.query_one(&format!("SELECT {WORKSPACE_OF}"), &[&n]).await?.get(0),
        None => 1,
    };
    if ws != w.id {
        return Err(not_found("machine"));
    }
    Ok(n)
}

/// An audit row for the call's caller (audit.by): its member and token, in the workspace.
pub async fn audit(
    tx: &deadpool_postgres::Transaction<'_>,
    call_p: &crate::auth::Principal,
    w: i64,
    action: &str,
    target: &str,
    detail: Option<Value>,
) -> Result<(), ApiError> {
    let detail = detail.map(|d| py::dumps(&d, true));
    tx.execute(
        "INSERT INTO audit (at, workspace_id, member_id, token_id, token_kind, action, target, detail) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
        &[&now(), &w, &call_p.member_id, &call_p.token_id, &call_p.token_kind, &action, &target, &detail],
    )
    .await?;
    Ok(())
}

/// ListMachines: the workspace's machines that sent a key, by name.
pub async fn list_machines(call: Call, given: Value) -> Result<Value, ApiError> {
    let req: pointman_types::pb::ListMachinesRequest = call.parse(given)?;
    let mut found = vec![];
    rules(&mut found, "workspace", &req.workspace);
    invalid(found)?;
    let w = call.workspace(&req.workspace).await?;
    let sql = format!("{KEY} WHERE {} = $1 ORDER BY mc.name", WORKSPACE_OF.replace("$1", "mc.id"));
    let rows = call.db.query(&sql, &[&w.id]).await?;
    let (rows, next) = page(rows, &req.page, |r| r.get(1))?;
    let machines = machine_out(&call, &rows).await?;
    let held: Vec<(&Value, &str)> = machines.iter().map(|m| (m, "pointman.v1.Machine")).collect();
    let mut out = json!({"machines": machines, "linked": linked(&call, &w, &held).await?});
    if let Some(next) = next {
        out["page"] = json!({"next": next});
    }
    call.answer::<pointman_types::pb::ListMachinesResponse>(out)
}

/// ApproveMachine: the key whose fingerprint the person compared, so secrets can be sealed to it.
pub async fn approve_machine(mut call: Call, given: Value) -> Result<Value, ApiError> {
    let set = given.get("machine").is_some();
    let req: pointman_types::pb::ApproveMachineRequest = call.parse(given)?;
    let mut found = vec![];
    rules(&mut found, "workspace", &req.workspace);
    machine_rules(&mut found, "machine", set.then_some(&*req.machine));
    match req.fingerprint.chars().count() {
        0 => found.push(("fingerprint".into(), "must be at least 1 characters".into())),
        201.. => found.push(("fingerprint".into(), "must be at most 200 characters".into())),
        _ => {}
    }
    invalid(found)?;
    let w = call.workspace(&req.workspace).await?;
    let machine = machine_name(&call, "machine", &req.machine).await?;
    if req.fingerprint.chars().count() < 4 {
        // models.py MachineDecision, as pydantic words it (typed/agents.py `body`)
        return Err(ApiError::new(422, "invalid_request", "fingerprint: String should have at least 4 characters"));
    }
    owner_or_admin(&call, &w)?;
    let n = own_machine(&call, &w, &machine).await?;
    let (p, seen) = (call.p.clone(), req.fingerprint.clone());
    let tx = call.write().await?;
    let row = match n {
        Some(n) => tx.query_opt("SELECT public_key FROM machine_keys WHERE machine_id = $1", &[&n]).await?,
        None => None,
    };
    let (Some(n), Some(row)) = (n, row) else {
        let said = format!("no machine called {} has sent a key (is its agent running?)", py::repr(&machine));
        return Err(ApiError::bad(said));
    };
    let key = fingerprint(row.get(0))?;
    let plain = |f: &str| f.to_uppercase().chars().filter(|c| c.is_alphanumeric()).collect::<String>();
    if plain(&seen) != plain(&key) {
        return Err(ApiError::bad(format!("{machine}'s key is {key}, not {seen}: don't approve it")));
    }
    tx.execute(
        "UPDATE machine_keys SET approved_key = public_key, approved_token_name = token_name, approved_at = $1, \
         approved_by = $2 WHERE machine_id = $3",
        &[&now(), &p.handle, &n],
    )
    .await?;
    audit(&tx, &p, w.id, "machine.approve", &machine, Some(json!({"fingerprint": seen}))).await?;
    tx.commit().await?;
    let rows = call.db.query(&format!("{KEY} WHERE k.machine_id = $1"), &[&n]).await?;
    let m = machine_out(&call, &rows).await?.remove(0);
    let cards = linked(&call, &w, &[(&m, "pointman.v1.Machine")]).await?;
    call.answer::<pointman_types::pb::ApproveMachineResponse>(json!({"machine": m, "linked": cards}))
}

/// RejectMachine: a key never approved is forgotten (its node sends it again when it restarts); one that was keeps
/// its approved key.
pub async fn reject_machine(mut call: Call, given: Value) -> Result<Value, ApiError> {
    let set = given.get("machine").is_some();
    let req: pointman_types::pb::RejectMachineRequest = call.parse(given)?;
    let mut found = vec![];
    rules(&mut found, "workspace", &req.workspace);
    machine_rules(&mut found, "machine", set.then_some(&*req.machine));
    invalid(found)?;
    let w = call.workspace(&req.workspace).await?;
    let machine = machine_name(&call, "machine", &req.machine).await?;
    owner_or_admin(&call, &w)?;
    let n = own_machine(&call, &w, &machine).await?;
    let p = call.p.clone();
    let tx = call.write().await?;
    let row = match n {
        Some(n) => tx.query_opt("SELECT approved_key FROM machine_keys WHERE machine_id = $1", &[&n]).await?,
        None => None,
    };
    let (Some(n), Some(row)) = (n, row) else {
        return Err(ApiError::bad(format!("no machine called {} has sent a key", py::repr(&machine))));
    };
    if row.get::<_, Option<String>>(0).is_none() {
        tx.execute("DELETE FROM machine_keys WHERE machine_id = $1", &[&n]).await?;
    } else {
        tx.execute(
            "UPDATE machine_keys SET public_key = approved_key, token_name = COALESCE(approved_token_name, token_name) \
             WHERE machine_id = $1",
            &[&n],
        )
        .await?;
    }
    audit(&tx, &p, w.id, "machine.reject", &machine, None).await?;
    tx.commit().await?;
    call.answer::<pointman_types::pb::RejectMachineResponse>(json!({}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fingerprints_as_vault_py_does() {
        // vault.fingerprint(base64 of 32 zero bytes)
        let zero = base64::engine::general_purpose::STANDARD.encode([0u8; 32]);
        assert_eq!(fingerprint(&zero).unwrap(), "6668-7AAD-F862-BD77");
        assert!(fingerprint("AAAA").is_err());
    }

    #[test]
    fn pages_as_python_pages_a_whole_list() {
        let p = |after: Option<&str>, limit| pointman_types::pb::PageRequest {
            after: after.map(Into::into),
            limit,
            ..Default::default()
        };
        let items = vec!["a", "b", "c"];
        let (got, next) = page(items.clone(), &p(None, Some(2)), |s| s.to_string()).unwrap();
        assert_eq!((got, next.as_deref()), (vec!["a", "b"], Some("b")));
        let (got, next) = page(items.clone(), &p(Some("b"), Some(2)), |s| s.to_string()).unwrap();
        assert_eq!((got, next), (vec!["c"], None));
        assert_eq!(page(items, &p(Some("z"), None), |s| s.to_string()).unwrap_err().status, 400);
    }
}
