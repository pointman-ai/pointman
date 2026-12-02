//! HealthService (nodes_service.proto) as Python's core answers it: typed/nodes.py over server/v1/health.py and
//! node_health.py. Each node reports its parts (Python's /v1/node/health); core adds what only it knows, an
//! extension's `latest` from the workspace's catalogue, an update that waits for an owner's OK, and the router's
//! failures, as health is read. A fix or a check is a job, all or none in one write.

use std::collections::{BTreeMap, HashMap};
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{json, Map, Value};

use crate::error::ApiError;
use crate::linked::{enum_word, linked};
use crate::machines::{audit, machine_name, machine_rules, page};
use crate::workspace::{invalid, known_machine_in, rules, Workspace};
use crate::{now, py, stamp, Call};

const ACTIONS: [&str; 3] = ["update", "auth", "restart"];
const STALE_SECONDS: f64 = 3.0 * 3600.0;
/// A version waiting for its workspace's OK (extension_releases.py HELD).
const HELD: &str = "EXISTS (SELECT 1 FROM extension_holds h WHERE h.workspace_id = extension_releases.workspace_id \
     AND h.ext = extension_releases.ext AND h.version = extension_releases.version)";

/// manifest.py `_version_tuple`: 0.4.1-rc1 as (0, 4, 1); extension_releases `_version_key`'s (-1, -1, -1) for one
/// that isn't numbers.
fn version_key(v: &str) -> Result<[i64; 3], ()> {
    let main = v.split('-').next().unwrap_or("").split('+').next().unwrap_or("");
    let mut out = [0; 3];
    for (i, n) in main.split('.').enumerate() {
        let n: i64 = n.trim().parse().map_err(|_| ())?;
        if i < 3 {
            out[i] = n;
        }
    }
    Ok(out)
}

fn sort_key(v: &str) -> [i64; 3] {
    version_key(v).unwrap_or([-1; 3])
}

/// manifest.py `in_range`: whether a version meets a range like >=0.4,<1; Err as Python's raises.
fn in_range(version: &str, spec: &str) -> Result<bool, ()> {
    static PART: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(>=|<=|>|<|==)\s*(\d+(?:\.\d+){0,2})$").unwrap());
    let v = version_key(version)?;
    for part in spec.split(',') {
        let m = PART.captures(part.trim()).ok_or(())?;
        let bound = version_key(&m[2])?;
        let ok = match &m[1] {
            ">=" => v >= bound,
            "<=" => v <= bound,
            ">" => v > bound,
            "<" => v < bound,
            _ => v == bound,
        };
        if !ok {
            return Ok(false);
        }
    }
    Ok(true)
}

/// node_health.py `_newest_in`: the newest of `versions` (newest first) within `want`; the newest of all when the
/// range doesn't read.
fn newest_in(want: &str, versions: &[String]) -> Option<String> {
    for v in versions {
        match in_range(v, want) {
            Ok(true) => return Some(v.clone()),
            Ok(false) => {}
            Err(()) => return versions.first().cloned(),
        }
    }
    None
}

/// node_health.py `newer`: whether `latest` is newer than `version` (a pre-release before its release); ones that
/// aren't numbers are newer only when they differ.
fn newer(latest: &str, version: &str) -> bool {
    fn key(v: &str) -> Option<(Vec<u128>, (u8, String))> {
        let (main, pre) =
            v.trim().trim_start_matches('v').split_once('-').unwrap_or((v.trim().trim_start_matches('v'), ""));
        let mut nums = vec![];
        for n in main.split('.') {
            nums.push(n.parse::<u128>().ok().filter(|_| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))?);
        }
        while nums.len() < 4 {
            nums.push(0);
        }
        Some((nums, (u8::from(pre.is_empty()), pre.to_string())))
    }
    match (key(latest), key(version)) {
        (Some(a), Some(b)) => a > b,
        _ => latest != version,
    }
}

/// What core knows of the workspace's extensions: each one's newest approved version (extension_releases
/// `catalogue`, by version then by when it came), every approved version newest first (`versions`), and a profile's
/// versions waiting for an OK newer than those (upgrades.py `pending`).
struct Catalogue {
    latest: HashMap<String, String>,
    versions: HashMap<String, Vec<String>>,
    pending: HashMap<String, Vec<String>>,
}

async fn catalogue(db: &crate::Timed<impl deadpool_postgres::GenericClient>, ws: i64) -> Result<Catalogue, ApiError> {
    let sql = format!(
        "SELECT ext, version, created_at FROM extension_releases WHERE workspace_id = $1 AND NOT {HELD} ORDER BY id"
    );
    let mut rows: Vec<(String, String, f64)> =
        db.query(&sql, &[&ws]).await?.iter().map(|r| (r.get(0), r.get(1), r.get(2))).collect();
    // newest first, ties as they came (Python's stable sort)
    rows.sort_by(|a, b| (sort_key(&b.1), b.2).partial_cmp(&(sort_key(&a.1), a.2)).unwrap_or(std::cmp::Ordering::Equal));
    let (mut latest, mut versions) = (HashMap::new(), HashMap::<String, Vec<String>>::new());
    for (ext, version, _) in rows {
        if !version.is_empty() {
            latest.entry(ext.clone()).or_insert(version.clone());
        }
        let vs = versions.entry(ext).or_default();
        if !vs.contains(&version) {
            vs.push(version);
        }
    }
    let mut pending = HashMap::<String, Vec<String>>::new();
    let holds =
        "SELECT ext, version FROM extension_holds WHERE workspace_id = $1 AND state = 'pending' ORDER BY created_at";
    for r in db.query(holds, &[&ws]).await? {
        let (ext, version): (String, String) = (r.get(0), r.get(1));
        let newest = versions.get(&ext).and_then(|v| v.first());
        let vs = pending.entry(ext).or_default();
        if newest.is_none_or(|n| sort_key(&version) > sort_key(n)) && !vs.contains(&version) {
            vs.push(version);
        }
    }
    for vs in pending.values_mut() {
        vs.sort_by_key(|v| std::cmp::Reverse(sort_key(v)));
    }
    pending.retain(|_, vs| !vs.is_empty());
    Ok(Catalogue { latest, versions, pending })
}

type Part = Map<String, Value>;

fn text<'a>(p: &'a Part, k: &str) -> Option<&'a str> {
    p.get(k).and_then(Value::as_str).filter(|s| !s.is_empty())
}

fn needs(p: &Part) -> Vec<String> {
    p.get("needs").and_then(Value::as_array).into_iter().flatten().filter_map(|n| n.as_str().map(Into::into)).collect()
}

/// node_health.py `_with_core`: an extension's `latest` from core's catalogue (the newest in its `want`), an update
/// needed when it's behind, and the `pending` version an owner's OK holds back.
fn with_core(mut p: Part, c: &Catalogue, with_pending: bool) -> Part {
    let (id, kind) = (text(&p, "id").unwrap_or(""), text(&p, "kind").unwrap_or(""));
    let ext = id.strip_prefix("extension/").filter(|_| kind == "extension" || kind == "profile");
    let key = ext.filter(|e| !e.is_empty() && !e.contains('/')).map(str::to_string);
    let want = text(&p, "want").map(str::to_string);
    let set_why = |p: &mut Part, why: String| {
        p.entry("why").or_insert(why.into());
    };
    if let Some(cat) = key.as_ref().and_then(|k| c.latest.get(k)).filter(|v| !v.is_empty()) {
        let latest = match &want {
            Some(want) => {
                let fallback = vec![cat.clone()];
                let vs = c.versions.get(key.as_deref().unwrap_or("")).filter(|v| !v.is_empty()).unwrap_or(&fallback);
                newest_in(want, vs)
            }
            None => Some(cat.clone()),
        };
        p.insert("latest".into(), latest.clone().map_or(Value::Null, Value::from));
        let have = text(&p, "version").unwrap_or("").to_string();
        let behind = latest.as_deref().is_some_and(|l| !l.is_empty() && newer(l, &have));
        let mut n = needs(&p);
        if !have.is_empty() && behind && !n.iter().any(|x| x == "update") {
            n.push("update".into());
            p.insert("needs".into(), json!(n));
            set_why(&mut p, format!("{have} → {}", latest.unwrap_or_default()));
        }
    }
    let held = key.as_ref().filter(|_| with_pending).and_then(|k| c.pending.get(k)).filter(|h| !h.is_empty());
    if let Some(held) = held {
        let waits = match &want {
            Some(want) => newest_in(want, held),
            None => held.first().cloned(),
        };
        let than = text(&p, "latest").or(text(&p, "version")).unwrap_or("0").to_string();
        if let Some(waits) = waits.filter(|w| !w.is_empty() && newer(w, &than)) {
            p.insert("pending".into(), waits.clone().into());
            set_why(&mut p, format!("update waits for approval ({waits})"));
        }
    }
    p
}

/// A node's health as core reads it (node_health.py `nodes`).
struct Node {
    machine: String,
    reported_at: f64,
    stale: bool,
    parts: Vec<Part>,
}

/// Each node's health in the workspace (or the one named): with `everything`, every part, else only those that need
/// something, are failing, or wait for an OK. `pending` only as ListHealth reads it (a fix reads none).
async fn nodes(
    db: &crate::Timed<impl deadpool_postgres::GenericClient>,
    ws: i64,
    machine: Option<&str>,
    everything: bool,
    with_pending: bool,
) -> Result<Vec<Node>, ApiError> {
    let sql = "SELECT mc.name, h.parts, h.reported_at FROM node_health h JOIN machines mc ON mc.id = h.machine_id \
               WHERE h.workspace_id = $1 AND ($2::text IS NULL OR mc.name = $2) ORDER BY mc.name";
    let rows = db.query(sql, &[&ws, &machine]).await?;
    if rows.is_empty() {
        return Ok(vec![]);
    }
    let c = catalogue(db, ws).await?;
    // routing.py `health`: each machine's router over the last hour, the posts whose answer didn't come in time
    let routers: HashMap<String, (i64, i64)> = db
        .query(
            "SELECT node, COUNT(*), COUNT(*) FILTER (WHERE decided_by = 'no answer') FROM routing_log \
             WHERE node IS NOT NULL AND decided_by IS NOT NULL AND created_at >= $1 GROUP BY node",
            &[&(now() - 3600.0)],
        )
        .await?
        .iter()
        .map(|r| (r.get(0), (r.get(1), r.get(2))))
        .collect();
    let mut out = vec![];
    for r in rows {
        let (machine, parts, reported_at): (String, String, f64) = (r.get(0), r.get(1), r.get(2));
        let parts: Vec<Part> = serde_json::from_str(&parts).map_err(|e| {
            eprintln!("health: {machine}'s parts: {e}");
            ApiError::new(500, "internal", "core couldn't read a node's health")
        })?;
        let mut parts: Vec<Part> = parts.into_iter().map(|p| with_core(p, &c, with_pending)).collect();
        if let Some(&(posts, no_answer)) = routers.get(&machine).filter(|(_, n)| *n > 0) {
            for p in parts.iter_mut().filter(|p| text(p, "id") == Some("extension/router")) {
                p.insert("state".into(), "failing".into());
                let why = format!(
                    "{no_answer} of {posts} posts in the last hour got no answer in 10 s: today's rule woke them"
                );
                p.insert("why".into(), why.into());
            }
        }
        if !everything {
            parts.retain(|p| {
                !needs(p).is_empty() || text(p, "state") == Some("failing") || text(p, "pending").is_some()
            });
        }
        out.push(Node { machine, reported_at, stale: now() - reported_at > STALE_SECONDS, parts });
    }
    Ok(out)
}

/// node_health.py `summary`: 'studio: outdated: claude 2.1.2 → 2.1.4 · needs sign-in: linear (@james)'.
fn summary(n: &Node) -> String {
    static COMMIT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[0-9a-f]{7,40}$").unwrap());
    let short = |v: &str| if COMMIT.is_match(v) { v[..7].to_string() } else { v.to_string() };
    let mut groups: Vec<(&str, Vec<String>)> = vec![];
    let mut add = |word: &'static str, bit: String| match groups.iter_mut().find(|(w, _)| *w == word) {
        Some((_, bits)) => bits.push(bit),
        None => groups.push((word, vec![bit])),
    };
    for p in &n.parts {
        let label = text(p, "name").or(text(p, "id")).unwrap_or("");
        if let Some(pending) = text(p, "pending") {
            add("update waits for approval", format!("{label} {pending}"));
        }
        let mut needs = needs(p);
        if needs.is_empty() && text(p, "state") == Some("failing") {
            needs.push("failing".into());
        }
        for need in needs {
            let word = match need.as_str() {
                "update" => "outdated",
                "auth" => "needs sign-in",
                "restart" => "needs a restart",
                _ => "failing",
            };
            let mut bit = label.to_string();
            if let (true, Some(v), Some(l)) = (need == "update", text(p, "version"), text(p, "latest")) {
                bit += &format!(" {} → {}", short(v), short(l));
            }
            if let (true, Some(who)) = (need == "auth", text(p, "for")) {
                bit += &format!(" (@{who})");
            }
            add(word, bit);
        }
    }
    let stale = if n.stale { " (not heard from in over 3 h)" } else { "" };
    if groups.is_empty() {
        return format!("{}: all up to date{stale}", n.machine);
    }
    let said: Vec<String> = groups.iter().map(|(w, bits)| format!("{w}: {}", bits.join(", "))).collect();
    format!("{}: {}{stale}", n.machine, said.join(" · "))
}

/// A node's health as a Health (typed/nodes.py `health_pb`), its parts' people by id.
async fn health_out(call: &Call, nodes: &[Node]) -> Result<Vec<Value>, ApiError> {
    let handles: Vec<String> = nodes
        .iter()
        .flat_map(|n| &n.parts)
        .filter_map(|p| text(p, "for"))
        .map(|h| h.trim_start_matches('@').to_lowercase())
        .collect();
    let people: HashMap<String, i64> = call
        .db
        .query("SELECT handle, id FROM members WHERE handle = ANY($1)", &[&handles])
        .await?
        .iter()
        .map(|r| (r.get(0), r.get(1)))
        .collect();
    let mut out = vec![];
    for n in nodes {
        let mut parts = vec![];
        for p in &n.parts {
            let needs: Vec<String> = needs(p)
                .iter()
                .map(|a| {
                    enum_word("pointman.v1.Health.Action", "ACTION_", Some(a)).unwrap_or("ACTION_UNSPECIFIED".into())
                })
                .collect();
            let mut part =
                json!({"id": text(p, "id").unwrap_or(""), "kind": text(p, "kind").unwrap_or(""), "needs": needs});
            for (k, field) in [
                ("parent", "parent"),
                ("name", "name"),
                ("version", "version"),
                ("latest", "latest"),
                ("why", "why"),
                ("want", "want"),
                ("pending", "pending"),
            ] {
                if let Some(v) = p.get(k).and_then(Value::as_str) {
                    part[field] = v.into();
                }
            }
            if let Some(s) = enum_word("pointman.v1.Health.Part.State", "STATE_", text(p, "state")) {
                part["state"] = s.into();
            }
            if let Some(id) = text(p, "for").and_then(|h| people.get(&h.trim_start_matches('@').to_lowercase())) {
                part["person"] = json!({"id": format!("mem_{id}")});
            }
            parts.push(part);
        }
        out.push(json!({"machine": {"name": n.machine}, "reportedAt": stamp(n.reported_at), "stale": n.stale,
                        "parts": parts, "summary": summary(n)}));
    }
    Ok(out)
}

/// ListHealth: each node's health, by machine.
pub async fn list_health(call: Call, given: Value) -> Result<Value, ApiError> {
    let set = given.get("machine").is_some();
    let req: pointman_types::pb::ListHealthRequest = call.parse(given)?;
    let mut found = vec![];
    rules(&mut found, "workspace", &req.workspace);
    if set {
        machine_rules(&mut found, "machine", Some(&req.machine));
    }
    invalid(found)?;
    let w = call.workspace(&req.workspace).await?;
    let machine = if set { machine_name(&call, "machine", &req.machine).await? } else { String::new() };
    let got = nodes(&call.db, w.id, Some(machine.as_str()).filter(|m| !m.is_empty()), req.all, true).await?;
    let (got, next) = page(got, &req.page, |n| n.machine.clone())?;
    let health = health_out(&call, &got).await?;
    let held: Vec<(&Value, &str)> = health.iter().map(|h| (h, "pointman.v1.Health")).collect();
    let mut out = json!({"health": health, "linked": linked(&call, &w, &held).await?});
    if let Some(next) = next {
        out["page"] = json!({"next": next});
    }
    call.answer::<pointman_types::pb::ListHealthResponse>(out)
}

fn job(id: i64, machine: &str, part: Option<&str>, action: &str) -> Value {
    let mut j = json!({"job": {"id": format!("job_{id}")}, "machine": {"name": machine},
                       "action": format!("ACTION_{}", action.to_uppercase())});
    if let Some(part) = part {
        j["part"] = part.into();
    }
    j
}

fn guests(w: &Workspace) -> Result<(), ApiError> {
    if w.role == "guest" {
        return Err(ApiError::forbidden("guests read node health"));
    }
    Ok(())
}

/// FixHealth: a `health.fix` job for each part, all or none. Updating and restarting are for owners, admins and the
/// workspace's nodes; a sign-in is its person's. Each is audited.
pub async fn fix_health(mut call: Call, given: Value) -> Result<Value, ApiError> {
    let set: Vec<bool> = given
        .get("fixes")
        .and_then(Value::as_array)
        .map(|a| a.iter().map(|f| f.get("machine").is_some()).collect())
        .unwrap_or_default();
    let req: pointman_types::pb::FixHealthRequest = call.parse(given)?;
    let mut found = vec![];
    rules(&mut found, "workspace", &req.workspace);
    match req.fixes.len() {
        0 => found.push(("fixes".into(), "must contain at least 1 item(s)".into())),
        101.. => found.push(("fixes".into(), "must contain no more than 100 item(s)".into())),
        _ => {}
    }
    for (i, f) in req.fixes.iter().enumerate() {
        machine_rules(&mut found, "fixes.machine", set.get(i).copied().unwrap_or(false).then_some(&*f.machine));
        match f.part.chars().count() {
            0 => found.push(("fixes.part".into(), "must be at least 1 characters".into())),
            201.. => found.push(("fixes.part".into(), "must be at most 200 characters".into())),
            _ => {}
        }
        let action = f.action.to_i32();
        if !(0..=4).contains(&action) {
            found.push(("fixes.action".into(), "value must be one of the defined enum values".into()));
        }
        if !(1..=3).contains(&action) {
            found.push(("fixes.action".into(), "must be in list [1, 2, 3]".into()));
        }
    }
    invalid(found)?;
    let w = call.workspace(&req.workspace).await?;
    let mut items = vec![];
    for (i, f) in req.fixes.iter().enumerate() {
        let machine = machine_name(&call, &format!("fixes[{i}].machine"), &f.machine).await?;
        items.push((machine, f.part.clone(), ACTIONS[f.action.to_i32() as usize - 1], f.force));
    }
    guests(&w)?;
    let p = call.p.clone();
    let tx = call.write().await?;
    let known: BTreeMap<String, Vec<Part>> =
        nodes(&tx, w.id, None, true, false).await?.into_iter().map(|n| (n.machine, n.parts)).collect();
    let (t, mut jobs) = (now(), vec![]);
    for (machine, pid, action, force) in items {
        let part = known.get(&machine).and_then(|ps| ps.iter().find(|p| text(p, "id") == Some(pid.as_str())));
        let Some(part) = part else {
            return Err(ApiError::bad(format!("{machine} hasn't reported a part {}", py::repr(&pid))));
        };
        let needs = needs(part);
        if !needs.iter().any(|n| n == action) {
            let has = if needs.is_empty() { "nothing".into() } else { needs.join(", ") };
            return Err(ApiError::bad(format!("{pid} on {machine} doesn't need {}: it needs {has}", py::repr(action))));
        }
        match text(part, "for").filter(|_| action == "auth") {
            Some(whose) if whose != p.handle => {
                return Err(ApiError::forbidden(format!("signing {pid} in on {machine} is @{whose}'s to do")));
            }
            Some(_) => {}
            None if !["owner", "admin"].contains(&w.role.as_str()) && !p.is_node() => {
                return Err(ApiError::forbidden(
                    "updating and restarting a machine's parts is for the workspace's owners and admins, and its nodes",
                ));
            }
            None => {}
        }
        let params = json!({"part": pid, "action": action, "kind": text(part, "kind"), "parent": part.get("parent"),
                            "person": (action == "auth").then_some(&p.handle), "force": force});
        let id = insert(&tx, "health.fix", &params, &p, &machine, w.id, t).await?;
        audit(
            &tx,
            &p,
            w.id,
            "health.fix",
            &format!("job_{id}"),
            Some(json!({"machine": machine, "part": pid, "action": action})),
        )
        .await?;
        jobs.push(job(id, &machine, Some(&pid), action));
    }
    tx.commit().await?;
    call.answer::<pointman_types::pb::FixHealthResponse>(json!({"jobs": jobs}))
}

/// A job for a machine's node, as node_health.py writes one (no machine: names.known_machine's 404).
async fn insert(
    tx: &crate::Timed<impl deadpool_postgres::GenericClient>,
    kind: &str,
    params: &Value,
    p: &crate::auth::Principal,
    machine: &str,
    ws: i64,
    t: f64,
) -> Result<i64, ApiError> {
    let n: Option<i64> = tx.query_opt("SELECT id FROM machines WHERE name = $1", &[&machine]).await?.map(|r| r.get(0));
    let n = n.ok_or_else(|| ApiError::new(404, "not_found", format!("no machine called {machine}")))?;
    let row = tx
        .query_one(
            "INSERT INTO requests (kind, params, created_by, member_id, machine_id, workspace_id, created_at, updated_at) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $7) RETURNING id",
            &[&kind, &py::dumps(params, true), &p.handle, &p.member_id, &n, &ws, &t],
        )
        .await?;
    Ok(row.get(0))
}

/// CheckHealth: a `health.check` job for each node (or the one named), which checks its parts again and reports.
pub async fn check_health(mut call: Call, given: Value) -> Result<Value, ApiError> {
    let set = given.get("machine").is_some();
    let req: pointman_types::pb::CheckHealthRequest = call.parse(given)?;
    let mut found = vec![];
    rules(&mut found, "workspace", &req.workspace);
    if set {
        machine_rules(&mut found, "machine", Some(&req.machine));
    }
    invalid(found)?;
    let w = call.workspace(&req.workspace).await?;
    let machine = if set { machine_name(&call, "machine", &req.machine).await? } else { String::new() };
    guests(&w)?;
    if !machine.is_empty() {
        known_machine_in(&call, w.id, &machine).await?; // the workspace's own (MB-1022)
    }
    let machines: Vec<String> = if machine.is_empty() {
        let sql =
            "SELECT mc.name FROM node_health h JOIN machines mc ON mc.id = h.machine_id WHERE h.workspace_id = $1 \
                   ORDER BY mc.name";
        call.db.query(sql, &[&w.id]).await?.iter().map(|r| r.get(0)).collect()
    } else {
        vec![machine]
    };
    let p = call.p.clone();
    let tx = call.write().await?;
    let (t, mut jobs) = (now(), vec![]);
    for machine in machines {
        let id = insert(&tx, "health.check", &json!({}), &p, &machine, w.id, t).await?;
        jobs.push(job(id, &machine, None, "check"));
    }
    tx.commit().await?;
    call.answer::<pointman_types::pb::CheckHealthResponse>(json!({"jobs": jobs}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_as_node_health_py_does() {
        assert!(newer("0.10.0", "0.9.2"));
        assert!(newer("1.0.0", "1.0.0-rc1"));
        assert!(!newer("1.0.0-rc1", "1.0.0"));
        assert!(newer("abc", "abd") && !newer("abc", "abc"));
        assert!(newer("v2", "1.9.9.9"));
        let vs: Vec<String> = ["1.2.0", "0.4.1", "0.3.0"].map(Into::into).to_vec();
        assert_eq!(newest_in(">=0.3,<1", &vs).as_deref(), Some("0.4.1"));
        assert_eq!(newest_in("==0.3.0", &vs).as_deref(), Some("0.3.0"));
        assert_eq!(newest_in("~0.3", &vs).as_deref(), Some("1.2.0")); // a range that doesn't read: the newest
        assert_eq!(newest_in(">=2", &vs), None);
    }

    #[test]
    fn summarises_as_node_health_py_does() {
        let part = |v: Value| v.as_object().unwrap().clone();
        let n = Node {
            machine: "studio".into(),
            reported_at: 0.0,
            stale: true,
            parts: vec![
                part(
                    json!({"id": "harness/claude", "name": "claude", "version": "2.1.2", "latest": "2.1.4", "needs": ["update"]}),
                ),
                part(json!({"id": "mcp/linear", "needs": ["auth"], "for": "james"})),
                part(json!({"id": "extension/loupe", "pending": "0.4.0", "needs": []})),
                part(json!({"id": "node", "state": "failing", "needs": []})),
            ],
        };
        assert_eq!(
            summary(&n),
            "studio: outdated: claude 2.1.2 → 2.1.4 · needs sign-in: mcp/linear (@james) · update waits for approval: \
             extension/loupe 0.4.0 · failing: node (not heard from in over 3 h)"
        );
    }
}
