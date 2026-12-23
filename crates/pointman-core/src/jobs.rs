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
use crate::workspace::{decode, invalid, known_machine_in, mine, not_found, pattern, rules, Workspace};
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

/// Jobs by id, as an event carries them (v1/jobs.py `jobs_by_id`): those a listing shows.
pub(crate) async fn by_id(call: &Call, ids: &[i64]) -> Result<HashMap<i64, Value>, ApiError> {
    let found = call.db.query(&format!("{JOB} WHERE id = ANY($1) AND {SHOWN}"), &[&ids]).await?;
    let rows: Vec<Row> = found.iter().map(row).collect();
    Ok(rows.iter().map(|r| r.id).zip(jobs_out(call, &rows).await?).collect())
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
    let tx = call.write().await?;
    tx.execute(
        "UPDATE requests SET status = 'cancelled', updated_at = $1 WHERE id = $2 AND status IN ('queued', 'running')",
        &[&now(), &r.id],
    )
    .await?;
    tx.commit().await?;
    let tx = call.write().await?;
    after_update(&tx, r.id).await?;
    tx.commit().await?;
    let r = job_row(&call, &w, &req.job.id).await?;
    one(&call, &w, r).await
}

/// splits.py `after_update` for a cancel: a join's end ends its render; a part cancelled stops the rest, and its
/// render; a split render cancelled cancels its parts. (A finished part went to Python before.)
async fn after_update(tx: &crate::Tx<'_>, id: i64) -> Result<(), ApiError> {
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

/// What a job may be besides an extension's command (request_kinds.json, which Python's core reads too).
static REQUEST_KINDS: LazyLock<BTreeSet<String>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../../../src/messageboard/server/request_kinds.json"))
        .expect("request_kinds.json is a list of kinds")
});
/// Core's own commands to a node, never asked for here (v1/jobs.py HIDDEN, terminals.py CORE_KINDS).
const HIDDEN: [&str; 10] =
    ["agent.", "secret_", "secret.", "oauth_", "terminal.", "session.", "permission.", "pane.", "device.", "workflow."];
const SPLITTABLE: &str = "blender.render";
const SCHEMES: [&str; 3] = ["pointman", "messageboard", "dailies"];
const MAX_FRAMES: i64 = 100_000;

/// CreateJob (typed/jobs.py over v1/jobs.py `new_job` and splits.py): an extension's command, or a render split across
/// the machines running it, checked as its machines would take it and made once per request_id. A built-in kind's job
/// is Python's, as is a refusal this core can't word as Python does: both are decided before anything is written.
pub async fn create_job(mut call: Call, given: Value) -> Result<Value, ApiError> {
    let req: pointman_types::pb::CreateJobRequest = call.parse(given)?;
    let job = req.job.as_option().cloned().unwrap_or_default();
    let member = serde_json::to_value(&job.params).ok().and_then(|p| p.as_object()?.keys().next().cloned());
    let machine = job.machine.as_option();
    if jobparams::built_in(&job.kind) || member.as_deref().is_some_and(|m| m != jobparams::EXTENSION) {
        return Err(ApiError::to_python("a built-in kind's job"));
    }
    if job.file.is_set()
        || job.requested_by.is_set()
        || job.taken_by.is_set()
        || machine.is_some_and(|m| !m.id.is_empty())
    {
        return Err(ApiError::to_python("a job given more than its kind, params and machine's name"));
    }
    create_rules(&req, &job)?;
    // how long its asker waits for its end itself (EXT-245): until then it ends without a notice (waking.py)
    let waited = req.waited_for.as_option().map(|d| d.seconds as f64 + f64::from(d.nanos) / 1e9);
    if waited.is_some_and(|s| !(0.0..=86400.0).contains(&s)) {
        return Err(ApiError::to_python("a wait out of its bounds"));
    }
    let w = call.workspace(&req.workspace).await?;
    let kind = job.kind.clone();
    let name = machine.map(|m| m.name.clone()).filter(|n| !n.is_empty());
    // a machine by its name (typed/refs.py `resolve`, before the call): 404 when none has it
    let machine_id: Option<i64> = match &name {
        Some(n) => match call.db.query_opt("SELECT id FROM machines WHERE name = $1", &[n]).await? {
            Some(r) => Some(r.get(0)),
            None => return Err(ApiError::new(404, "not_found", format!("job.machine: no machine {n}"))),
        },
        None => None,
    };
    let mut params = jobparams::params_value(&job.params);
    if !params.is_object() {
        params = json!({});
    }
    if let Some(ch) = req.channel.as_option() {
        let id = decode("ch", "channel", &ch.id)?;
        let seen = "SELECT 1 FROM channels WHERE id = $1 AND workspace_id = $2 \
                    AND (kind = 'channel' OR id IN (SELECT channel_id FROM channel_members WHERE member_id = $3))";
        if call.db.query_opt(seen, &[&id, &w.id, &call.p.member_id]).await?.is_none() {
            return Err(not_found("channel"));
        }
        params["channel_id"] = id.into();
    }
    // typed/jobs.py `checked`: params its JSON Schema allows, for a machine running the extension
    let manifests = crate::extensions::manifests(&call, w.id).await?;
    if manifests.values().any(|m| m.harness_commands.contains(&kind)) {
        // a harness's command is a harness.command job (ext_commands.py `job`)
        return Err(ApiError::to_python("a harness's command"));
    }
    let commands: Vec<(&String, &Value, &crate::extensions::Manifest)> =
        manifests.values().flat_map(|m| m.commands.iter().map(move |(k, s)| (k, s, m))).collect();
    match commands.iter().rev().find(|(k, ..)| **k == kind) {
        None if REQUEST_KINDS.contains(&kind) => {}
        None => {
            let kinds: BTreeSet<&String> = commands.iter().map(|(k, ..)| *k).collect();
            let kinds = kinds.into_iter().cloned().collect::<Vec<_>>().join(", ");
            let kinds = if kinds.is_empty() { "none".into() } else { kinds };
            return Err(ApiError::bad(format!("unknown kind '{kind}'. Extensions' commands: {kinds}")));
        }
        Some((_, schema, m)) => {
            let closed = schema["properties"].get("channel_id").is_none() && schema["additionalProperties"] == false;
            if req.channel.is_set() && closed {
                return Err(refused(format!(
                    "channel: {kind} doesn't post to a channel (its params have no channel_id): leave out channel"
                )));
            }
            match crate::schema::problem(schema, &params) {
                Err(()) => return Err(ApiError::to_python("a schema refusal this core can't word")),
                Ok(Some(words)) => return Err(refused(format!("job.params: {kind}: {words}"))),
                Ok(None) => {}
            }
            if let Some(n) = &name {
                known_machine_in(&call, w.id, n).await?; // another workspace's: no such (MB-1022)
            }
            let running = mine(&call, w.id, crate::extensions::machines_running(&call, &m.id).await?).await?;
            if let Some(n) = name.as_ref().filter(|n| !running.contains(n)) {
                let on = if running.is_empty() { "none".into() } else { running.join(", ") };
                return Err(refused(format!(
                    "job.machine: {n} isn't running {} right now. Machines that are: {on}",
                    m.name
                )));
            }
        }
    }
    if req.split && name.is_some() {
        return Err(refused("split: a split render goes to every machine running it; leave out job.machine".into()));
    }
    if w.role == "guest" {
        return Err(ApiError::forbidden("guests can't ask machines for work"));
    }
    if let Some(n) = name.as_ref().filter(|_| !commands.iter().any(|(k, ..)| **k == kind)) {
        known_machine_in(&call, w.id, n).await?; // core's own kinds too (v1/jobs.py new_job)
    }
    let mut running = vec![];
    if req.split {
        if kind != SPLITTABLE {
            return Err(refused(format!("split: only {SPLITTABLE} can be split across machines")));
        }
        let Some(m) = manifests.values().find(|m| m.commands.iter().any(|(k, _)| *k == kind)) else {
            return Err(ApiError::bad(format!("unknown kind '{kind}': see GET /v1/extensions")));
        };
        running = mine(&call, w.id, crate::extensions::machines_running(&call, &m.id).await?).await?;
        running.sort();
    } else if HIDDEN.iter().any(|h| kind.starts_with(h)) {
        return Err(ApiError::bad(format!("unknown kind '{kind}': see GET /v1/extensions")));
    }
    // made once per request_id (conversations.py `once`): a retry within a day gets the first answer
    let key: Option<String> =
        req.request_id.as_deref().filter(|k| !k.is_empty()).map(|k| k.chars().take(200).collect());
    if let Some(text) = match &key {
        Some(k) => crate::chanwrites::kept(&call.db, call.p.member_id, k).await?,
        None => None,
    } {
        return kept_job(&call, &w, &text).await;
    }
    let plan = if req.split { Some(split_plan(&params, running.len())?) } else { None };
    let (by, me, t) = (call.p.handle.clone(), call.p.member_id, now());
    // the cards its answer will need, none of them Python's alone: nothing can go to Python once it's written
    let mut names = crate::linked::Found::default();
    let mut new = json!({"kind": kind, "requestedBy": {"id": format!("mem_{me}")}});
    if let Some(n) = &name {
        new["machine"] = json!({"name": n});
    }
    crate::linked::walk(&new, pointman_types::pool().message_index("pointman.v1.Job").expect("Job"), &mut names);
    if let Some(card) = names.python_only() {
        return Err(ApiError::to_python(card));
    }
    let tx = call.write().await?;
    if let Some(text) = match &key {
        Some(k) => crate::chanwrites::kept(&tx, me, k).await?,
        None => None,
    } {
        drop(tx);
        return kept_job(&call, &w, &text).await;
    }
    let id: i64 = match plan {
        None => tx
            .query_one(
                "INSERT INTO requests (kind, params, created_by, member_id, machine_id, workspace_id, created_at, \
                 updated_at, waited_until) VALUES ($1, $2, $3, $4, $5, $6, $7, $7, $8) RETURNING id",
                &[&kind, &crate::py::dumps(&params, true), &by, &me, &machine_id, &w.id, &t, &waited.map(|s| t + s)],
            )
            .await?
            .get(0),
        Some(runs) => {
            let frames: usize = runs.iter().map(Vec::len).sum();
            let mut parent = params.clone();
            parent["split"] = json!({"parts": runs.len(), "frames": frames});
            let on = if running.is_empty() { "whichever machines run it".into() } else { running.join(", ") };
            let on = format!("for {on}");
            let said = format!("split into {} parts {on}", runs.len());
            let rid: i64 = tx
                .query_one(
                    "INSERT INTO requests (kind, params, status, message, created_by, member_id, workspace_id, \
                     created_at, updated_at) VALUES ($1, $2, 'running', $3, $4, $5, $6, $7, $7) RETURNING id",
                    &[&kind, &crate::py::dumps(&parent, true), &said, &by, &me, &w.id, &t],
                )
                .await?
                .get(0);
            let mut base = params.clone();
            if let Some(o) = base.as_object_mut() {
                o.shift_remove("frames");
                o.shift_remove("channel_id");
            }
            for (i, run) in runs.iter().enumerate() {
                let mut part = base.clone();
                part["frames"] = spec_of(run).into();
                part["part"] = json!({"of": rid, "index": i + 1, "count": runs.len()});
                tx.execute(
                    "INSERT INTO requests (kind, params, created_by, member_id, workspace_id, parent_id, created_at, \
                     updated_at) VALUES ($1, $2, $3, $4, $5, $6, $7, $7)",
                    &[&kind, &crate::py::dumps(&part, true), &by, &me, &w.id, &rid, &t],
                )
                .await?;
            }
            rid
        }
    };
    let r = row(&tx.query_one(&format!("{JOB} WHERE id = $1"), &[&id]).await?);
    if let Some(k) = &key {
        tx.execute(
            "INSERT INTO idempotency (member_id, key, response, created_at, post_id) VALUES ($1, $2, $3, $4, NULL) \
             ON CONFLICT (member_id, key) DO UPDATE SET response = excluded.response, \
             created_at = excluded.created_at, post_id = excluded.post_id",
            &[&me, k, &serde_json::to_string(&job_out(&r)).unwrap_or_default(), &now()],
        )
        .await?;
    }
    tx.commit().await?;
    created(&call, &w, r).await
}

/// CreateJob's answer from a request_id's kept one (chanwrites::kept).
async fn kept_job(call: &Call, w: &Workspace, text: &str) -> Result<Value, ApiError> {
    let Some(r) = serde_json::from_str::<Value>(text).ok().as_ref().and_then(from_out) else {
        return Err(ApiError::to_python("a request_id whose first answer isn't a job"));
    };
    created(call, w, r).await
}

async fn created(call: &Call, w: &Workspace, r: Row) -> Result<Value, ApiError> {
    let jobs = jobs_out(call, &[r]).await?;
    let cards = linked(call, w, &[(&jobs[0], "pointman.v1.Job")]).await?;
    call.answer::<pointman_types::pb::CreateJobResponse>(answer(jobs, cards, true))
}

fn refused(message: String) -> ApiError {
    ApiError::new(422, "invalid_request", message)
}

/// CreateJob's rules (jobs_service.proto, jobs.proto, refs.proto), in protovalidate's order and words.
fn create_rules(req: &pointman_types::pb::CreateJobRequest, job: &pointman_types::pb::Job) -> Result<(), ApiError> {
    static ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^job_[1-9][0-9]*$").unwrap());
    static KIND: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[a-z][a-z0-9_-]*([.][a-z][a-z0-9_-]*)*$").unwrap());
    static NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z0-9_-]{1,32}$").unwrap());
    static AN_ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[a-z]+_[0-9]+$").unwrap());
    static CHANNEL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^ch_[1-9][0-9]*$").unwrap());
    let mut found = vec![];
    rules(&mut found, "workspace", &req.workspace);
    let length = |found: &mut Vec<(String, String)>, field: &str, n: usize, most: usize| {
        if n < 1 {
            found.push((field.into(), "must be at least 1 characters".into()));
        }
        if n > most {
            found.push((field.into(), format!("must be at most {most} characters")));
        }
    };
    if !req.job.is_set() {
        found.push(("job".into(), "value is required".into()));
    } else {
        if !job.id.is_empty() {
            pattern(&mut found, "job.id", &job.id, &ID);
        }
        length(&mut found, "job.kind", job.kind.chars().count(), 80);
        pattern(&mut found, "job.kind", &job.kind, &KIND);
        if let Some(m) = job.machine.as_option() {
            if m.id.is_empty() && m.name.is_empty() {
                found.push(("job.machine".into(), "give its id or its name".into()));
            } else if !m.name.is_empty() {
                pattern(&mut found, "job.machine.name", &m.name, &NAME);
                if AN_ID.is_match(&m.name) {
                    found.push(("job.machine.name".into(), "a name is never shaped like an id".into()));
                }
            }
        }
    }
    if let Some(r) = &req.request_id {
        length(&mut found, "request_id", r.chars().count(), 200);
    }
    if let Some(ch) = req.channel.as_option() {
        pattern(&mut found, "channel.id", &ch.id, &CHANNEL);
    }
    invalid(found)
}

/// splits.py `create`'s checks and cuts, before anything is written: each part's frames.
fn split_plan(params: &Value, machines: usize) -> Result<Vec<Vec<i64>>, ApiError> {
    let file = params["file"].as_str().unwrap_or_default();
    if !SCHEMES.iter().any(|s| file.starts_with(&format!("{s}://asset/"))) {
        return Err(refused(
            "split: a split render needs a file every machine can fetch: share the .blend (or a .zip of it and its \
             textures) with share_file(as_is=True) and give its pointman://asset/<id> link"
                .into(),
        ));
    }
    if crate::extensions::truthy(&params["output"]) {
        return Err(refused(
            "split: a split render keeps each machine's frames in that machine's own folder; leave out \
                            output"
                .into(),
        ));
    }
    let spec = match &params["frames"] {
        Value::Null | Value::Bool(false) => String::new(),
        Value::String(s) => s.clone(),
        Value::Number(n) if n.is_i64() => n.to_string(),
        Value::Bool(true) => "True".into(),
        _ => return Err(ApiError::to_python("a split's frames this core can't read as Python does")),
    };
    let frames = frames_of(&spec)?;
    let size = (frames.len().div_ceil(machines.max(1) * 6)).clamp(2, 20);
    Ok(frames.chunks(size).map(<[i64]>::to_vec).collect())
}

/// splits.py `frames_of`: '1-250,300' as its frames, in order; refused in its words.
fn frames_of(spec: &str) -> Result<Vec<i64>, ApiError> {
    if !spec.is_ascii() || spec.len() > 1000 {
        return Err(ApiError::to_python("frames this core can't read as Python does"));
    }
    // a frame past 15 digits: Python's int() takes any length, where i64 runs out
    if spec.split([',', '-']).any(|t| t.trim().trim_start_matches('+').len() > 15) {
        return Err(ApiError::to_python("a frame number past 15 digits"));
    }
    let bad = || match crate::schema::py_quote(spec) {
        Ok(q) => refused(format!("split: frames look like 1-250 or 1,5,10-20, not {q}")),
        Err(()) => ApiError::to_python("frames this core can't word as Python does"),
    };
    // Python's int() of ASCII text: spaces around, a sign, digits with single underscores between them
    let int = |t: &str| -> Option<i64> {
        let t = t.trim_matches(|c: char| c.is_ascii_whitespace());
        let digits = t.strip_prefix(['+', '-']).unwrap_or(t);
        let ok = !digits.is_empty()
            && !digits.starts_with('_')
            && !digits.ends_with('_')
            && !digits.contains("__")
            && digits.chars().all(|c| c.is_ascii_digit() || c == '_');
        ok.then(|| t.replace('_', "").parse().ok()).flatten()
    };
    let mut out = BTreeSet::new();
    for part in spec.split(',') {
        let part = part.trim_matches(|c: char| c.is_ascii_whitespace());
        if part.is_empty() {
            continue;
        }
        if let Some((a, b)) = part.split_once('-') {
            let (Some(a), Some(b)) = (int(a), int(b)) else { return Err(bad()) };
            if b < a {
                return Err(bad());
            }
            if b - a >= MAX_FRAMES {
                return Err(refused(format!("split: {part} is more than {MAX_FRAMES} frames")));
            }
            out.extend(a..=b);
        } else {
            out.insert(int(part).ok_or_else(bad)?);
        }
        if out.len() as i64 > MAX_FRAMES {
            return Err(refused(format!("split: that's more than {MAX_FRAMES} frames")));
        }
    }
    if out.is_empty() {
        return Err(refused("split: give the frames to split, as 1-250".into()));
    }
    Ok(out.into_iter().collect())
}

/// splits.py `spec_of`: [1, 2, 3, 7] as '1-3,7'.
fn spec_of(frames: &[i64]) -> String {
    let mut runs = vec![];
    let mut start = None;
    for (i, f) in frames.iter().enumerate() {
        let s = *start.get_or_insert(*f);
        if i + 1 == frames.len() || frames[i + 1] != f + 1 {
            runs.push(if *f != s { format!("{s}-{f}") } else { s.to_string() });
            start = None;
        }
    }
    runs.join(",")
}

/// A job as /v1 answers it (v1/jobs.py `job_out`, JobOut): what a request_id keeps for its retries.
fn job_out(r: &Row) -> Value {
    let iso = |t: f64| {
        let s = stamp(t);
        if s.contains('.') {
            s
        } else {
            s.replace('Z', ".000Z")
        }
    };
    let result = r.result.as_ref().map(|v| unkeyed(&r.kind, v));
    let file = result.as_ref().and_then(|v| v.get("asset_id")).filter(|a| a.is_i64()).map(|a| format!("file_{a}"));
    json!({"id": format!("job_{}", r.id), "kind": r.kind, "params": unkeyed(&r.kind, &r.params), "status": r.status,
           "progress": r.progress, "message": r.message, "result": result, "file": file, "machine": r.machine,
           "requested_by": r.created_by, "taken_by": r.claimed_by, "created_at": iso(r.created_at),
           "updated_at": iso(r.updated_at)})
}

/// A job as a request_id kept it (JobOut), to answer its retry as the first answer was.
fn from_out(o: &Value) -> Option<Row> {
    let text = |k: &str| o[k].as_str().map(String::from);
    Some(Row {
        id: o["id"].as_str()?.strip_prefix("job_")?.parse().ok()?,
        kind: text("kind")?,
        params: Some(o["params"].clone()).filter(Value::is_object).unwrap_or(json!({})),
        status: text("status")?,
        progress: o["progress"].as_f64(),
        message: text("message"),
        result: Some(o["result"].clone()).filter(|r| !r.is_null()),
        created_by: text("requested_by"),
        claimed_by: text("taken_by"),
        created_at: seconds(o["created_at"].as_str()?)?,
        updated_at: seconds(o["updated_at"].as_str()?)?,
        member_id: None,
        parent_id: None,
        machine: text("machine"),
    })
}

/// common.py `iso`'s text (2026-12-01T04:58:00.123Z) as seconds since the epoch.
fn seconds(iso: &str) -> Option<f64> {
    let b = iso.as_bytes();
    if b.len() != 24 || &iso[23..] != "Z" {
        return None;
    }
    let n = |a: usize, z: usize| iso.get(a..z)?.parse::<i64>().ok();
    let (y, m, d) = (n(0, 4)?, n(5, 7)?, n(8, 10)?);
    let (h, mi, s, ms) = (n(11, 13)?, n(14, 16)?, n(17, 19)?, n(20, 23)?);
    // days from the civil date (Howard Hinnant's days_from_civil)
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some((days * 86_400 + h * 3600 + mi * 60 + s) as f64 + ms as f64 / 1000.0)
}
