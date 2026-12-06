//! ApprovalService.ListApprovals (approvals_service.proto) as Python's core answers it: typed/approvals.py
//! `ListApprovals` over v1/approvals.py `list_approvals`, each card as `approval_pb` makes it. Python brings each card
//! up to date as it lists it (approvals.py `current`): a pending card past its expiry is ended (a setup card's spawn
//! with it), and an approved one is live only while its token is in Python's memory. So a list holding either goes to
//! Python; the rest is a read.

use std::collections::HashMap;

use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tokio_postgres::Row;

use crate::auditlog::struct_safe;
use crate::error::ApiError;
use crate::linked::{enum_word, linked};
use crate::workspace::{invalid, rules};
use crate::{now, py, stamp, Call};

fn to_python(what: &str) -> ApiError {
    ApiError::to_python(&format!("approvals: {what}"))
}

/// A JSON column as db.loads reads it (null for none).
fn loads(r: &Row, col: &str) -> Result<Value, ApiError> {
    r.get::<_, Option<String>>(col)
        .map_or(Ok(Value::Null), |t| serde_json::from_str(&t).map_err(|_| to_python("JSON serde can't read")))
}

/// A key's text, as the card's message takes it: anything else is Python's TypeError, so Python's to answer.
fn text<'a>(v: &'a Value, key: &str) -> Result<&'a str, ApiError> {
    v[key].as_str().ok_or_else(|| to_python("a card's payload of another shape"))
}

/// common.py `iso`: milliseconds always (`.000Z`), as the card's hash covers its expiry.
fn iso(t: f64) -> String {
    let s = stamp(t);
    if s.contains('.') {
        s
    } else {
        s.replacen('Z', ".000Z", 1)
    }
}

/// ListApprovals: the caller's newest 100 cards in the workspace, newest first, those in `state` if given.
pub async fn list_approvals(call: Call, given: Value) -> Result<Value, ApiError> {
    const STATES: [&str; 6] = ["unspecified", "pending", "approved", "denied", "expired", "done"];
    let req: pointman_types::pb::ListApprovalsRequest = call.parse(given)?;
    let mut found = vec![];
    rules(&mut found, "workspace", &req.workspace);
    let state = req.state.as_ref().map(|s| s.to_i32());
    if state.is_some_and(|s| !(0..=5).contains(&s)) {
        found.push(("state".into(), "value must be one of the defined enum values".into()));
    }
    invalid(found)?;
    let w = call.workspace(&req.workspace).await?;
    let rows = call
        .db
        .query(
            "SELECT a.id, a.kind, COALESCE(mc.name, a.machines) AS machine, a.asked_by, a.command, a.summary, \
                    a.routes, a.lim, a.state, a.created_at, a.expires_at, a.approved_at, a.ends_at, \
                    a.decided_by_device, a.calls, a.lasts, a.asker, a.setup, a.upgrade, a.plan \
             FROM approvals a LEFT JOIN machines mc ON mc.id = a.machine_id \
             WHERE a.workspace_id = $1 AND a.person_id = $2 ORDER BY a.id DESC LIMIT 100",
            &[&w.id, &call.p.member_id],
        )
        .await?;
    let t = now();
    for r in &rows {
        match r.get::<_, &str>("state") {
            "pending" if t > r.get::<_, f64>("expires_at") => return Err(to_python("a card to expire")),
            "approved" => return Err(to_python("an approved card (its token is in Python's memory)")),
            _ => {}
        }
    }
    let want = state.map(|s| STATES[s as usize]);
    let rows: Vec<&Row> = rows.iter().filter(|r| want.is_none_or(|s| r.get::<_, &str>("state") == s)).collect();
    // each setup card's agent by id (the spawn made it), so it's linked; by its handle should it be gone
    let mut agents = vec![];
    for r in &rows {
        if let Some(a) = loads(r, "setup")?.get("agent").and_then(Value::as_str) {
            agents.push(a.trim_start_matches('@').to_lowercase());
        }
    }
    let made: HashMap<String, i64> = call
        .db
        .query("SELECT handle, id FROM members WHERE handle = ANY($1)", &[&agents])
        .await?
        .iter()
        .map(|r| (r.get(0), r.get(1)))
        .collect();
    let mut approvals = vec![];
    for r in rows {
        approvals.push(card(r, call.p.member_id, &made)?);
    }
    let held: Vec<(&Value, &str)> = approvals.iter().map(|a| (a, "pointman.v1.Approval")).collect();
    let cards = linked(&call, &w, &held).await?;
    call.answer::<pointman_types::pb::ListApprovalsResponse>(json!({"approvals": approvals, "linked": cards}))
}

/// One card as approval_pb makes it, with its hash as approvals.py `card_sha256` makes it.
fn card(r: &Row, person: i64, made: &HashMap<String, i64>) -> Result<Value, ApiError> {
    let (id, kind): (i64, String) = (r.get("id"), r.get("kind"));
    let machine: String = r.get::<_, Option<String>>("machine").ok_or_else(|| to_python("a card with no machine"))?;
    let (routes, calls, asker) = (loads(r, "routes")?, loads(r, "calls")?, loads(r, "asker")?);
    let (setup, upgrade, plan) = (loads(r, "setup")?, loads(r, "upgrade")?, loads(r, "plan")?);
    let (lim, lasts): (i32, Option<i32>) = (r.get("lim"), r.get("lasts"));
    let expires: f64 = r.get("expires_at");
    let core = kind == "setup" || kind == "upgrade";
    // plan_out: {method, path, body}, no `body` for a call that sends none
    let mut planned = vec![];
    for step in plan.as_array().filter(|_| core).into_iter().flatten() {
        let mut s = json!({"method": step["method"], "path": step["path"]});
        if !step["body"].is_null() {
            s["body"] = step["body"].clone();
        }
        planned.push(s);
    }
    let routes = if routes.is_null() { json!([]) } else { routes };
    let mut hashed = json!({"command": r.get::<_, &str>("command"), "routes": routes, "limit": lim,
                            "machine": machine, "expires_at": iso(expires)});
    if kind == "read" {
        (hashed["kind"], hashed["lasts"]) = (json!("read"), json!(lasts));
        if asker.as_object().is_some_and(|a| !a.is_empty()) {
            hashed["asker"] = asker.clone();
        }
    }
    if core {
        hashed[&kind] = if kind == "setup" { setup.clone() } else { upgrade.clone() };
        hashed["plan"] = json!(planned);
    }
    let names: Vec<&str> = match machine.as_str() {
        "" => vec![],
        m if kind == "upgrade" => m.split(", ").collect(),
        m => vec![m],
    };
    let mut out = json!({
        "id": format!("apr_{id}"), "person": {"id": format!("mem_{person}")},
        "machines": names.iter().map(|n| json!({"name": n})).collect::<Vec<_>>(),
        "askedBy": r.get::<_, &str>("asked_by"), "command": r.get::<_, &str>("command"),
        "summary": r.get::<_, &str>("summary"), "limit": lim,
        "requestSha256": hex::encode(Sha256::digest(py::canonical(&hashed).as_bytes())),
        "createdAt": stamp(r.get("created_at")), "expiresAt": stamp(expires),
    });
    for (field, full, prefix, word) in [
        ("kind", "pointman.v1.Approval.Kind", "KIND_", kind.as_str()),
        ("state", "pointman.v1.Approval.State", "STATE_", r.get("state")),
    ] {
        if let Some(e) = enum_word(full, prefix, Some(word)) {
            out[field] = e.into();
        }
    }
    let mut rs = vec![];
    for x in routes.as_array().ok_or_else(|| to_python("routes that aren't a list"))? {
        rs.push(json!({"method": text(x, "method")?, "path": text(x, "path")?}));
    }
    out["routes"] = rs.into();
    for (col, field) in [("approved_at", "approvedAt"), ("ends_at", "endsAt")] {
        if let Some(t) = r.get::<_, Option<f64>>(col) {
            out[field] = stamp(t).into();
        }
    }
    if let Some(d) = r.get::<_, Option<String>>("decided_by_device").filter(|d| !d.is_empty()) {
        out["decidedByDevice"] = d.into();
    }
    let mut cs = vec![];
    for c in calls.as_array().into_iter().flatten() {
        let at = c["at"].as_f64().ok_or_else(|| to_python("a call with no time"))?;
        let mut x = json!({"method": text(c, "method")?, "path": text(c, "path")?, "at": stamp(at)});
        if !c["status"].is_null() {
            x["status"] = c["status"].clone();
        }
        cs.push(x);
    }
    out["calls"] = cs.into();
    if let Some(l) = lasts {
        out["lasts"] = format!("{l}s").into();
    }
    if !asker.is_null() {
        out["asker"] = json!({"command": text(&asker, "command")?, "tty": text(&asker, "tty")?,
                              "pid": asker["pid"], "at": text(&asker, "at")?});
    }
    if !setup.is_null() {
        let handle = text(&setup, "agent")?.trim_start_matches('@');
        let agent =
            made.get(&handle.to_lowercase()).map_or(json!({"name": handle}), |m| json!({"id": format!("mem_{m}")}));
        let mut needs = vec![];
        for n in setup["needs"].as_array().into_iter().flatten() {
            needs.push(need(n)?);
        }
        out["setup"] = json!({"profile": {"id": text(&setup, "profile")?}, "version": text(&setup, "version")?,
                              "agent": agent, "machine": {"name": text(&setup, "machine")?}, "needs": needs,
                              "rules": words(&setup["rules"]), "capabilities": words(&setup["capabilities"])});
    }
    if !upgrade.is_null() {
        let added = &upgrade["added"];
        out["upgrade"] = json!({"profile": {"id": text(&upgrade, "profile")?}, "fromVersion": text(&upgrade, "from")?,
                                "toVersion": text(&upgrade, "to")?,
                                "added": {"dependencies": words(&added["dependencies"]), "rules": words(&added["rules"]),
                                          "capabilities": words(&added["capabilities"])}});
        if !upgrade["persona_diff"].is_null() {
            out["upgrade"]["personaDiff"] = text(&upgrade, "persona_diff")?.into();
        }
    }
    for step in &planned {
        if !step["body"].is_null() && !(step["body"].is_object() && struct_safe(&step["body"])) {
            return Err(to_python("a planned call's body a Struct holds otherwise"));
        }
    }
    out["plan"] = planned.into();
    Ok(out)
}

/// A list of words (`x or []`).
fn words(v: &Value) -> Value {
    if v.is_null() {
        json!([])
    } else {
        v.clone()
    }
}

/// approval_pb's need_pb: a setup card's need, its words as its enums' (0 for one they haven't).
fn need(n: &Value) -> Result<Value, ApiError> {
    let word = |full: &str, prefix: &str, key: &str| enum_word(full, prefix, n[key].as_str()).map(Value::from);
    let mut out = json!({"id": text(n, "id")?, "required": n["required"].as_bool().unwrap_or(false)});
    for (key, full, prefix) in [
        ("kind", "pointman.v1.Approval.NeedKind", "NEED_KIND_"),
        ("state", "pointman.v1.Approval.NeedState", "NEED_STATE_"),
    ] {
        if let Some(e) = n[key].as_str().filter(|w| !w.is_empty()).and(word(full, prefix, key)) {
            out[key] = e;
        }
    }
    for key in ["why", "version", "name", "repo"] {
        if !n[key].is_null() {
            out[key] = text(n, key)?.into();
        }
    }
    // optional: set, as UNSPECIFIED, for a word its enum hasn't
    for (key, full, prefix) in
        [("tier", "pointman.v1.Approval.Tier", "TIER_"), ("action", "pointman.v1.Approval.NeedAction", "NEED_ACTION_")]
    {
        if n[key].as_str().is_some_and(|w| !w.is_empty()) {
            out[key] = word(full, prefix, key).unwrap_or_else(|| format!("{prefix}UNSPECIFIED").into());
        }
    }
    Ok(out)
}
