//! JobService (jobs_service.proto) as Python's core answers it: typed/jobs.py over server/v1/jobs.py. A job is a row
//! of `requests`; a listing never shows core's own commands to a node (HIDDEN), and a node sees only the jobs it asked
//! for. A job's params and result are its kind's messages, from the JSON core keeps (pointman_types::jobparams).

use std::collections::{BTreeSet, HashMap};
use std::sync::LazyLock;

use pointman_types::jobparams;
use regex::Regex;
use serde_json::{json, Value};

use crate::error::ApiError;
use crate::linked::{enum_word, linked};
use crate::workspace::{decode, invalid, not_found, pattern, rules, Workspace};
use crate::{now, stamp, Call};

/// The jobs a listing shows (v1/jobs.py SHOWN): not core's own commands to a node, nor routing's.
pub const SHOWN: &str = "substr(kind, 1, 6) != 'agent.' AND substr(kind, 1, 7) != 'secret_' \
     AND substr(kind, 1, 6) != 'oauth_' AND substr(kind, 1, 9) != 'terminal.' AND substr(kind, 1, 8) != 'session.' \
     AND substr(kind, 1, 11) != 'permission.' AND substr(kind, 1, 5) != 'pane.' AND substr(kind, 1, 7) != 'device.' \
     AND substr(kind, 1, 7) != 'secret.' AND substr(kind, 1, 9) != 'workflow.' \
     AND created_by IS DISTINCT FROM 'routing'";

/// A job's row, its machine by name (names.py JOBS).
const JOB: &str = "SELECT id, kind, params, status, progress, message, result, created_by, claimed_by, created_at, \
     updated_at, member_id, parent_id, (SELECT name FROM machines WHERE id = requests.machine_id) FROM requests";

const OPEN: [&str; 2] = ["queued", "running"];
const JOIN: &str = "render.join";
const MOVE: &str = "agents.move";

struct Row {
    id: i64,
    kind: String,
    params: Value,
    status: String,
    progress: Option<f64>,
    message: Option<String>,
    result: Option<Value>,
    created_by: Option<String>,
    claimed_by: Option<String>,
    created_at: f64,
    updated_at: f64,
    member_id: Option<i64>,
    parent_id: Option<i64>,
    machine: Option<String>,
}

fn row(r: &tokio_postgres::Row) -> Row {
    let loads = |t: Option<String>| t.and_then(|t| serde_json::from_str::<Value>(&t).ok()).filter(|v| !v.is_null());
    let params = loads(r.get(2)).filter(|p| p.as_object().is_some_and(|o| !o.is_empty())).unwrap_or(json!({}));
    Row {
        id: r.get(0),
        kind: r.get(1),
        params,
        status: r.get(3),
        progress: r.get(4),
        message: r.get(5),
        result: loads(r.get(6)),
        created_by: r.get(7),
        claimed_by: r.get(8),
        created_at: r.get(9),
        updated_at: r.get(10),
        member_id: r.get(11),
        parent_id: r.get(12),
        machine: r.get(13),
    }
}

/// A delivery's params and result without its offer's key, which only its own node gets (deliveries.py `unkeyed`).
fn unkeyed(kind: &str, v: &Value) -> Value {
    let mut v = v.clone();
    if ["file.offer", "file.fetch", "file.upload"].contains(&kind) {
        if let Some(offer) = v.get_mut("offer").and_then(Value::as_object_mut) {
            offer.remove("key");
        }
    }
    v
}

/// Jobs as their messages (typed/jobs.py `job_pb` over v1/jobs.py `job_out`): who asked and which node took each,
/// read once for them all.
async fn jobs_out(call: &Call, rows: &[Row]) -> Result<Vec<Value>, ApiError> {
    let handles: Vec<String> = rows
        .iter()
        .filter_map(|r| r.created_by.as_deref().filter(|h| !h.is_empty()))
        .map(|h| h.trim_start_matches('@').to_lowercase())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let members: HashMap<String, i64> = call
        .db
        .query("SELECT handle, id FROM members WHERE handle = ANY($1)", &[&handles])
        .await?
        .iter()
        .map(|r| (r.get(0), r.get(1)))
        .collect();
    let takers: Vec<&str> = rows.iter().filter_map(|r| r.claimed_by.as_deref().filter(|t| !t.is_empty())).collect();
    let nodes: HashMap<String, i64> = call
        .db
        .query("SELECT DISTINCT ON (name) name, id FROM tokens WHERE name = ANY($1) ORDER BY name, id DESC", &[&takers])
        .await?
        .iter()
        .map(|r| (r.get(0), r.get(1)))
        .collect();
    let mut out = vec![];
    for r in rows {
        let params = jobparams::params_pb(&r.kind, &unkeyed(&r.kind, &r.params)).map_err(internal)?;
        let mut j = json!({"id": format!("job_{}", r.id), "kind": r.kind, "params": params,
                           "createdAt": stamp(r.created_at), "updatedAt": stamp(r.updated_at)});
        if let Some(state) = enum_word("pointman.v1.Job.State", "STATE_", Some(&r.status)) {
            j["state"] = state.into();
        }
        if let Some(result) = &r.result {
            if let Some(typed) = jobparams::result_pb(&r.kind, &unkeyed(&r.kind, result)).map_err(internal)? {
                j["result"] = serde_json::to_value(typed).unwrap_or_default();
            }
            if let Some(asset) = result.get("asset_id").and_then(Value::as_i64).filter(|_| result["asset_id"].is_i64())
            {
                j["file"] = json!({"id": format!("file_{asset}")});
            }
        }
        if let Some(p) = r.progress {
            j["progress"] = p.into();
        }
        if let Some(m) = &r.message {
            j["message"] = m.clone().into();
        }
        if let Some(m) = r.machine.as_deref().filter(|m| !m.is_empty()) {
            j["machine"] = json!({"name": m});
        }
        let asker = r.created_by.as_deref().map(|h| h.trim_start_matches('@').to_lowercase());
        if let Some(id) = asker.and_then(|h| members.get(&h)) {
            j["requestedBy"] = json!({"id": format!("mem_{id}")});
        }
        if let Some(id) = r.claimed_by.as_deref().and_then(|t| nodes.get(t)) {
            j["takenBy"] = json!({"id": format!("node_{id}")});
        }
        out.push(j);
    }
    Ok(out)
}

fn internal(e: String) -> ApiError {
    eprintln!("jobs: {e}");
    ApiError::new(500, "internal", "core couldn't read a job's params")
}

/// A job of the workspace a listing shows, else 404 (v1/jobs.py `job_row`).
async fn job_row(call: &Call, w: &Workspace, job: &str) -> Result<Row, ApiError> {
    let n = decode("job", "job", job)?;
    let sql = format!("{JOB} WHERE id = $1 AND workspace_id = $2 AND {SHOWN}");
    call.db.query_opt(&sql, &[&n, &w.id]).await?.map(|r| row(&r)).ok_or_else(|| not_found("job"))
}

/// GetJob's and CancelJob's rules (jobs_service.proto): the workspace's, and a job given by its id.
fn job_rules(found: &mut Vec<(String, String)>, job: &pointman_types::pb::JobRef, given: bool) {
    static ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^job_[1-9][0-9]*$").unwrap());
    if !given {
        found.push(("job".into(), "value is required".into()));
    } else {
        pattern(found, "job.id", &job.id, &ID);
    }
}

fn answer(jobs: Vec<Value>, linked: Value, one: bool) -> Value {
    let jobs = if one { ("job", jobs.into_iter().next().unwrap_or_default()) } else { ("jobs", jobs.into()) };
    json!({jobs.0: jobs.1, "linked": linked})
}

/// ListJobs: the workspace's jobs, newest first; a split render, not its parts; a node's own alone.
pub async fn list_jobs(call: Call, given: Value) -> Result<Value, ApiError> {
    let req: pointman_types::pb::ListJobsRequest = call.parse(given)?;
    let mut found = vec![];
    rules(&mut found, "workspace", &req.workspace);
    if req.kind.as_ref().is_some_and(|k| k.chars().count() > 80) {
        found.push(("kind".into(), "must be at most 80 characters".into()));
    }
    invalid(found)?;
    let w = call.workspace(&req.workspace).await?;
    let limit = i64::from(req.page.limit.unwrap_or(30).clamp(1, 200));
    let mut sql = format!("{JOB} WHERE workspace_id = $1 AND {SHOWN} AND parent_id IS NULL");
    let mut args: Vec<Box<dyn tokio_postgres::types::ToSql + Sync + Send>> = vec![Box::new(w.id)];
    let mut arg = |sql: &mut String, cond: &str, v: Box<dyn tokio_postgres::types::ToSql + Sync + Send>| {
        args.push(v);
        sql.push_str(&format!(" AND {cond} ${}", args.len()));
    };
    if call.p.is_node() {
        arg(&mut sql, "member_id =", Box::new(call.p.member_id));
    }
    let states = ["", "queued", "running", "done", "failed", "cancelled"];
    let state = req.state.as_ref().map(|s| s.to_i32()).filter(|s| *s > 0).and_then(|s| states.get(s as usize).copied());
    if req.open {
        sql.push_str(" AND status IN ('queued', 'running')");
    } else if let Some(s) = state {
        arg(&mut sql, "status =", Box::new(s.to_string()));
    }
    if let Some(kind) = req.kind.clone().filter(|k| !k.is_empty()) {
        arg(&mut sql, "kind =", Box::new(kind));
    }
    if let Some(after) = req.page.after.as_deref().filter(|a| !a.is_empty()) {
        arg(&mut sql, "id <", Box::new(decode("job", "job", after)?));
    }
    sql.push_str(&format!(" ORDER BY id DESC LIMIT {}", limit + 1));
    let params: Vec<&(dyn tokio_postgres::types::ToSql + Sync)> =
        args.iter().map(|a| a.as_ref() as &(dyn tokio_postgres::types::ToSql + Sync)).collect();
    let mut rows: Vec<Row> = call.db.query(&sql, &params).await?.iter().map(row).collect();
    let more = rows.len() as i64 > limit;
    rows.truncate(limit as usize);
    let jobs = jobs_out(&call, &rows).await?;
    let held: Vec<(&Value, &str)> = jobs.iter().map(|j| (j, "pointman.v1.Job")).collect();
    let cards = linked(&call, &w, &held).await?;
    let mut out = answer(jobs, cards, false);
    if more {
        out["page"] = json!({"next": format!("job_{}", rows.last().map_or(0, |r| r.id))});
    }
    call.answer::<pointman_types::pb::ListJobsResponse>(out)
}

/// GetJob: one job (a node: one it asked for).
pub async fn get_job(call: Call, given: Value) -> Result<Value, ApiError> {
    let set = given.get("job").is_some();
    let req: pointman_types::pb::GetJobRequest = call.parse(given)?;
    let mut found = vec![];
    rules(&mut found, "workspace", &req.workspace);
    job_rules(&mut found, &req.job, set);
    invalid(found)?;
    let w = call.workspace(&req.workspace).await?;
    let r = job_row(&call, &w, &req.job.id).await?;
    if call.p.is_node() && r.member_id != Some(call.p.member_id) {
        return Err(not_found("job"));
    }
    one(&call, &w, r).await
}

async fn one(call: &Call, w: &Workspace, r: Row) -> Result<Value, ApiError> {
    let jobs = jobs_out(call, &[r]).await?;
    let cards = linked(call, w, &[(&jobs[0], "pointman.v1.Job")]).await?;
    let out = answer(jobs, cards, true);
    call.answer::<pointman_types::pb::GetJobResponse>(out)
}

/// CancelJob: whoever asked for it, or a person but a guest. One that's finished stays as it is. Its node hears from
/// Python's job feed, which the requests table's trigger wakes.
pub async fn cancel_job(mut call: Call, given: Value) -> Result<Value, ApiError> {
    let set = given.get("job").is_some();
    let req: pointman_types::pb::CancelJobRequest = call.parse(given)?;
    let mut found = vec![];
    rules(&mut found, "workspace", &req.workspace);
    job_rules(&mut found, &req.job, set);
    invalid(found)?;
    let w = call.workspace(&req.workspace).await?;
    let r = job_row(&call, &w, &req.job.id).await?;
    if !(r.member_id == Some(call.p.member_id) || (call.p.token_kind.as_deref() == Some("app") && w.role != "guest")) {
        return Err(ApiError::forbidden("whoever asked for it, or a person, cancels a job"));
    }
    // what only Python does, decided before anything is written: a move's job 2 resumes the agent where it was
    // (agent_moves.ended: job 3, its MCP servers sealed to that machine); a finished part brings its render up to
    // date (splits._part_changed: a join with signed links); a card only Python makes
    let open = OPEN.contains(&r.status.as_str());
    if r.kind == MOVE && open && r.params.get("conversation").is_some() {
        return Err(ApiError::to_python("agents.move job 2"));
    }
    if r.parent_id.is_some() && r.kind != JOIN && !open {
        return Err(ApiError::to_python("a finished part of a split render"));
    }
    // every card the answer will need, made once before the write: one only Python makes hands it over now
    let before = jobs_out(&call, std::slice::from_ref(&r)).await?;
    linked(&call, &w, &[(&before[0], "pointman.v1.Job")]).await?;
    let tx = call.db.transaction().await?;
    tx.execute("SELECT pg_advisory_xact_lock(28002)", &[]).await?;
    tx.execute(
        "UPDATE requests SET status = 'cancelled', updated_at = $1 WHERE id = $2 AND status IN ('queued', 'running')",
        &[&now(), &r.id],
    )
    .await?;
    tx.commit().await?;
    let tx = call.db.transaction().await?;
    tx.execute("SELECT pg_advisory_xact_lock(28002)", &[]).await?;
    after_update(&tx, r.id).await?;
    tx.commit().await?;
    let r = job_row(&call, &w, &req.job.id).await?;
    one(&call, &w, r).await
}

/// splits.py `after_update` for a cancel: a join's end ends its render; a part cancelled stops the rest, and its
/// render; a split render cancelled cancels its parts. (A finished part went to Python before.)
async fn after_update(tx: &tokio_postgres::Transaction<'_>, id: i64) -> Result<(), ApiError> {
    let Some(r) = tx.query_opt(&format!("{JOB} WHERE id = $1"), &[&id]).await?.map(|r| row(&r)) else {
        return Ok(());
    };
    let Some(parent) = r.parent_id else {
        if r.status == "cancelled" && r.params.get("split").is_some_and(|s| !s.is_null() && s != &json!(false)) {
            tx.execute(
                "UPDATE requests SET status = 'cancelled', updated_at = $1 WHERE parent_id = $2 \
                 AND status IN ('queued', 'running')",
                &[&now(), &id],
            )
            .await?;
        }
        return Ok(());
    };
    let open: Option<bool> = tx
        .query_opt("SELECT status IN ('running', 'queued') FROM requests WHERE id = $1", &[&parent])
        .await?
        .map(|p| p.get(0));
    if open != Some(true) {
        return Ok(());
    }
    let (status, message) = if r.kind == JOIN {
        match r.status.as_str() {
            "done" => {
                let result: Option<String> =
                    tx.query_one("SELECT result FROM requests WHERE id = $1", &[&id]).await?.get(0);
                tx.execute(
                    "UPDATE requests SET updated_at = $1, status = 'done', progress = 100.0, \
                     message = COALESCE($2, message), result = COALESCE($3, result) WHERE id = $4",
                    &[&now(), &r.message, &result, &parent],
                )
                .await?;
                return Ok(());
            }
            "failed" | "cancelled" => {
                let why = r.message.clone().filter(|m| !m.is_empty()).unwrap_or(r.status.clone());
                ("failed", format!("the parts rendered, but joining them failed: {why}"))
            }
            _ => return Ok(()),
        }
    } else {
        // a part cancelled here: the rest stop, and so does the render. One its node finished before this core's
        // UPDATE went through Python's own after_update (a finished one asked for went to Python before)
        if r.status != "cancelled" {
            return Ok(());
        }
        tx.execute(
            "UPDATE requests SET status = 'cancelled', updated_at = $1 WHERE parent_id = $2 \
             AND status IN ('queued', 'running') AND id != $3",
            &[&now(), &parent, &id],
        )
        .await?;
        let index = match r.params.get("part").and_then(|p| p.get("index")) {
            Some(Value::Number(n)) => n.to_string(),
            Some(Value::String(s)) => s.clone(),
            _ => "None".into(),
        };
        ("cancelled", format!("part {index} was cancelled, so the render stopped"))
    };
    tx.execute(
        "UPDATE requests SET updated_at = $1, status = $2, message = $3 WHERE id = $4",
        &[&now(), &status, &message, &parent],
    )
    .await?;
    Ok(())
}
