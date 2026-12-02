//! TraceService's run events (traces_service.proto) as Python's core answers them: typed/traces.py. The node that runs
//! a run sends its events (AppendRunEvents) and its whole log (AttachRunLog); whoever sees the run's channel reads
//! them (ListRunEvents), the words only when they're theirs to read. The waterfall and the traces list (GetTrace,
//! ListTraces) stay Python's: they move with the runs model and its kept turns.

use std::sync::LazyLock;

use regex::Regex;
use serde_json::{json, Value};

use crate::error::ApiError;
use crate::extensions::person_of;
use crate::workspace::{decode, invalid, not_found, pattern, rules, Workspace};
use crate::{now, stamp, Call};

type Found = Vec<(String, String)>;

/// One batch at a time per run (typed/traces.py RUN_LOCK, "mbr"), with the run's id as the second key.
const RUN_LOCK: i32 = 0x6D6272;
/// The event log's lock (pg.py EVENTS_LOCK, "mbe"), so its ids are in commit order.
const EVENTS_LOCK: i64 = 0x6D6265;
const RUNNING: [&str; 2] = ["running", "cancelling"];
/// RunEvent.Kind by its number, as run_events.kind keeps it.
const WORDS: [&str; 8] = ["", "prompt", "text", "thinking", "tool_call", "tool_result", "turn_end", "system"];
const COLUMNS: &str = "run_id, seq, at, kind, model, tool, call, parent_call, request, text, cut, error, tokens_in, \
     tokens_out, tokens_cached, cost_usd, ms, channel_id";

struct Run {
    id: i64,
    member_id: i64,
    channel_id: Option<i64>,
    status: String,
    machine: Option<String>,
}

fn run_ref_rules(found: &mut Found, at: &str, run: Option<&pointman_types::pb::RunRef>) {
    static ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^run_[1-9][0-9]*$").unwrap());
    match run {
        None => found.push((at.into(), "value is required".into())),
        Some(r) => pattern(found, &format!("{at}.id"), &r.id, &ID),
    }
}

/// RunEvent.Kind's rule (defined_only, not 0), as protovalidate words it.
fn kind_rule(found: &mut Found, at: &str, kind: i32) {
    if !(0..=7).contains(&kind) {
        found.push((at.into(), "value must be one of the defined enum values".into()));
    } else if kind == 0 {
        found.push((at.into(), "must not be in list [0]".into()));
    }
}

fn most(found: &mut Found, at: &str, s: Option<&String>, n: usize) {
    if s.is_some_and(|s| s.chars().count() > n) {
        found.push((at.into(), format!("must be at most {n} characters")));
    }
}

fn at_least_0(found: &mut Found, at: &str, given: bool) {
    if given {
        found.push((at.into(), "must be greater than or equal to 0".into()));
    }
}

/// typed/traces.py `run_in`: a run in the workspace, whoever's, else 404.
async fn run_in(call: &Call, w: &Workspace, run: &str) -> Result<Run, ApiError> {
    let Ok(rid) = decode("run", "run", run) else { return Err(not_found("run")) };
    let row = call
        .db
        .query_opt(
            "SELECT r.id, r.member_id, r.channel_id, r.status, (SELECT name FROM machines WHERE id = r.machine_id) \
             FROM agent_runs r JOIN members m ON m.id = r.member_id JOIN channels c ON c.id = r.channel_id \
             WHERE r.id = $1 AND c.workspace_id = $2",
            &[&rid, &w.id],
        )
        .await?
        .ok_or_else(|| not_found("run"))?;
    Ok(Run { id: row.get(0), member_id: row.get(1), channel_id: row.get(2), status: row.get(3), machine: row.get(4) })
}

/// typed/traces.py `machine_of`: agent_runs.machine; for a run from before it, its wake job's (kept on the row once
/// found), else its agent's machine now.
async fn machine_of(call: &mut Call, r: &Run) -> Result<Option<String>, ApiError> {
    if r.machine.is_some() {
        return Ok(r.machine.clone());
    }
    let woke = call
        .db
        .query_opt(
            "SELECT r.machine_id, mc.name FROM requests r JOIN machines mc ON mc.id = r.machine_id \
             WHERE r.kind IN ('agent.wake', 'agent.prompt') AND r.member_id = $1 \
             AND r.params::jsonb ->> 'run_id' = $2 ORDER BY r.id LIMIT 1",
            &[&r.member_id, &r.id.to_string()],
        )
        .await?;
    if let Some(woke) = woke {
        let tx = call.write().await?;
        tx.execute(
            "UPDATE agent_runs SET machine_id = $1 WHERE id = $2 AND machine_id IS NULL",
            &[&woke.get::<_, i64>(0), &r.id],
        )
        .await?;
        tx.commit().await?;
        return Ok(woke.get(1));
    }
    let now = "SELECT mc.name FROM agent_settings s JOIN machines mc ON mc.id = s.machine_id WHERE s.member_id = $1";
    Ok(call.db.query_opt(now, &[&r.member_id]).await?.map(|r| r.get(0)))
}

/// typed/traces.py `nodes_run`: the run, for the node of the machine it runs on; else 403, or 404.
async fn nodes_run(call: &mut Call, w: &Workspace, run: &str) -> Result<Run, ApiError> {
    let r = run_in(call, w, run).await?;
    let mine = "SELECT mc.name FROM node_machines n JOIN machines mc ON mc.id = n.machine_id WHERE n.token_id = $1";
    let mine: Option<String> = call.db.query_opt(mine, &[&call.p.token_id]).await?.map(|r| r.get(0));
    if mine.is_none() || mine != machine_of(call, &r).await? {
        return Err(ApiError::forbidden(format!(
            "run_{} isn't on this node's machine: only its own node sends it",
            r.id
        )));
    }
    Ok(r)
}

/// typed/traces.py `seen_run`: one in a channel the caller can see (GetRun's rule); a node, its own machine's.
async fn seen_run(call: &mut Call, w: &Workspace, run: &str) -> Result<Run, ApiError> {
    if call.p.is_node() {
        return nodes_run(call, w, run).await;
    }
    let rid = decode("run", "run", run)?;
    let row = call
        .db
        .query_opt(
            "SELECT r.id, r.member_id, r.channel_id, r.status, (SELECT name FROM machines WHERE id = r.machine_id) \
             FROM agent_runs r JOIN members m ON m.id = r.member_id JOIN channels c ON c.id = r.channel_id \
             WHERE r.id = $1 AND c.workspace_id = $2 \
             AND c.workspace_id IN (SELECT workspace_id FROM workspace_members WHERE member_id = $3) \
             AND (c.kind = 'channel' OR c.id IN (SELECT channel_id FROM channel_members WHERE member_id = $3))",
            &[&rid, &w.id, &call.p.member_id],
        )
        .await?
        .ok_or_else(|| not_found("run"))?;
    Ok(Run { id: row.get(0), member_id: row.get(1), channel_id: row.get(2), status: row.get(3), machine: row.get(4) })
}

/// typed/traces.py `Words.of`: a run's words are for the workspace's owners and admins (and a node), else only for
/// the person whose agent it is. Python makes the board's owner when there's none (db.owner_member): that's Python's.
async fn words_of(call: &Call, w: &Workspace, agent: i64) -> Result<bool, ApiError> {
    if ["owner", "admin"].contains(&w.role.as_str()) || call.p.is_node() {
        return Ok(true);
    }
    match (person_of(call, call.p.member_id).await?, person_of(call, agent).await?) {
        (Some(me), Some(theirs)) => Ok(me == theirs),
        _ => Err(ApiError::to_python("no owner yet: Python makes one")),
    }
}

/// ListRunEvents: a run's events in seq order, after `page.after`'s seq.
pub async fn list_run_events(mut call: Call, given: Value) -> Result<Value, ApiError> {
    let req: pointman_types::pb::ListRunEventsRequest = call.parse(given)?;
    let mut found = vec![];
    rules(&mut found, "workspace", &req.workspace);
    run_ref_rules(&mut found, "run", req.run.as_option());
    if req.kinds.len() > 8 {
        found.push(("kinds".into(), "must contain no more than 8 item(s)".into()));
    }
    for k in &req.kinds {
        kind_rule(&mut found, "kinds", k.to_i32());
    }
    invalid(found)?;
    let w = call.workspace(&req.workspace).await?;
    let run = seen_run(&mut call, &w, &req.run.id).await?;
    let limit = req.page.limit.unwrap_or(200);
    if !(1..=1000).contains(&limit) {
        return Err(ApiError::new(422, "invalid_request", "page.limit: from 1 to 1000"));
    }
    let after = match req.page.after.as_deref() {
        None => -1,
        Some(a) => seq_after(a)?,
    };
    let kinds: Vec<&str> = req.kinds.iter().map(|k| WORDS[k.to_i32() as usize]).collect();
    let mut sql = format!("SELECT {COLUMNS} FROM run_events WHERE run_id = $1 AND seq > $2");
    let more = i64::from(limit) + 1;
    let mut params: Vec<&(dyn tokio_postgres::types::ToSql + Sync)> = vec![&run.id, &after, &more];
    if !kinds.is_empty() {
        sql.push_str(" AND kind = ANY($4)");
        params.push(&kinds);
    }
    let rows = call.db.query(&format!("{sql} ORDER BY seq LIMIT $3"), &params).await?;
    let words = words_of(&call, &w, run.member_id).await?;
    let limit = limit as usize;
    let events: Vec<Value> = rows.iter().take(limit).map(|r| event_out(r, words)).collect();
    let mut out = json!({"events": events});
    if rows.len() > limit {
        out["page"] = json!({"next": rows[limit - 1].get::<_, i64>(1).to_string()});
    }
    call.answer::<pointman_types::pb::ListRunEventsResponse>(out)
}

/// page.after as a seq (Python's `-?\d+`, read by int()): a digit past ASCII, or one past 64 bits, is Python's.
fn seq_after(a: &str) -> Result<i64, ApiError> {
    let digits = a.strip_prefix('-').unwrap_or(a);
    if !digits.is_ascii() {
        return Err(ApiError::to_python("page.after with a digit past ASCII"));
    }
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return Err(ApiError::bad("page.after: a seq (the `next` of the last page), or -1"));
    }
    a.parse().map_err(|_| ApiError::to_python("page.after past 64 bits"))
}

/// typed/traces.py `event_pb`: a run_events row as a RunEvent, its text only for one who may read it.
fn event_out(r: &tokio_postgres::Row, words: bool) -> Value {
    let kind: String = r.get(3);
    let kind = WORDS.iter().position(|k| !k.is_empty() && *k == kind).map_or("system", |i| WORDS[i]);
    let mut e = json!({"run": {"id": format!("run_{}", r.get::<_, i64>(0))}, "seq": r.get::<_, i64>(1),
                       "at": stamp(r.get(2)), "kind": format!("KIND_{}", kind.to_uppercase()),
                       "cut": r.get::<_, i32>(10) != 0, "error": r.get::<_, i32>(11) != 0});
    for (i, f) in [(4, "model"), (5, "tool"), (6, "call"), (7, "parentCall"), (8, "request")] {
        if let Some(s) = r.get::<_, Option<String>>(i) {
            e[f] = s.into();
        }
    }
    for (i, f) in [(12, "tokensIn"), (13, "tokensOut"), (14, "tokensCached"), (16, "ms")] {
        if let Some(n) = r.get::<_, Option<i64>>(i) {
            e[f] = n.into();
        }
    }
    if let Some(c) = r.get::<_, Option<f64>>(15) {
        e["costUsd"] = c.into();
    }
    if let Some(text) = r.get::<_, Option<String>>(9) {
        if words {
            e["text"] = text.into();
        } else {
            e["withheld"] = true.into();
        }
    }
    e
}

/// Text as Postgres keeps it: no NUL (typed/traces.py `plain`).
fn plain(s: &str) -> String {
    s.replace('\0', "")
}

/// server/traces.py `board_tool`.
fn board_tool(name: &str) -> bool {
    name.starts_with("mcp__pointman__") || name.starts_with("mcp__message-board")
}

/// A number Python's int() reads: digits past ASCII (which `\d` and isdigit take) or past 64 bits are Python's.
fn whole(digits: &str) -> Result<i64, ApiError> {
    if !digits.is_ascii() {
        return Err(ApiError::to_python("a channel's number with a digit past ASCII"));
    }
    digits.parse().map_err(|_| ApiError::to_python("a channel's number past 64 bits"))
}

/// server/traces.py `channel_named`: the channel a board call's input names (23172, "23172" or "ch_23172").
fn channel_named(tool: Option<&str>, text: Option<&str>) -> Result<Option<i64>, ApiError> {
    if !tool.is_some_and(board_tool) {
        return Ok(None);
    }
    let input = match text.filter(|t| !t.is_empty()).map(serde_json::from_str::<Value>) {
        None => return Ok(None),
        Some(Ok(v)) => v,
        // json.loads reads NaN and Infinity, which serde doesn't: a call that names a channel too is Python's
        Some(Err(_)) if text.is_some_and(|t| t.contains("channel")) => {
            return Err(ApiError::to_python("a tool call's input only Python's json reads"));
        }
        Some(Err(_)) => return Ok(None),
    };
    Ok(match input.get("channel") {
        Some(Value::Number(n)) if n.is_u64() || n.is_i64() => match n.as_i64() {
            Some(v) => (v > 0).then_some(v),
            None => return Err(ApiError::to_python("a channel's number past 64 bits")),
        },
        Some(Value::String(s)) => {
            let s = s.strip_prefix("ch_").unwrap_or(s);
            // str.isdigit: every character a digit, at least one
            if s.is_empty() || !s.chars().all(|c| c.is_numeric()) {
                None
            } else if !s.chars().all(|c| c.is_ascii_digit()) {
                return Err(ApiError::to_python("a channel's number with a digit past ASCII"));
            } else {
                Some(whole(s)?).filter(|v| *v > 0)
            }
        }
        _ => None,
    })
}

/// server/traces.py `channel_posted`: the channel a create_post's result says its post is in.
fn channel_posted(tool: Option<&str>, text: Option<&str>) -> Result<Option<i64>, ApiError> {
    static POSTED: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?m)^(?:  )?channel: (?:.* \()?ch_(\d+)\)?$").unwrap());
    let (Some(tool), Some(text)) = (tool, text) else { return Ok(None) };
    if !board_tool(tool) || !tool.ends_with("create_post") || text.is_empty() {
        return Ok(None);
    }
    match POSTED.captures(text) {
        Some(m) => Ok(Some(whole(&m[1])?).filter(|v| *v != 0)),
        None => Ok(None),
    }
}

/// AppendRunEventsRequest's rules (traces_service.proto, RunEvent's in traces.proto), in field order.
fn append_rules(req: &pointman_types::pb::AppendRunEventsRequest) -> Found {
    let mut found = vec![];
    rules(&mut found, "workspace", &req.workspace);
    run_ref_rules(&mut found, "run", req.run.as_option());
    match req.events.len() {
        0 => found.push(("events".into(), "must contain at least 1 item(s)".into())),
        n if n > 500 => found.push(("events".into(), "must contain no more than 500 item(s)".into())),
        _ => {}
    }
    for e in &req.events {
        if let Some(r) = e.run.as_option() {
            run_ref_rules(&mut found, "events.run", Some(r));
        }
        at_least_0(&mut found, "events.seq", e.seq < 0);
        kind_rule(&mut found, "events.kind", e.kind.to_i32());
        most(&mut found, "events.model", e.model.as_ref(), 128);
        most(&mut found, "events.tool", e.tool.as_ref(), 256);
        most(&mut found, "events.call", e.call.as_ref(), 128);
        most(&mut found, "events.parent_call", e.parent_call.as_ref(), 128);
        most(&mut found, "events.text", e.text.as_ref(), 16384);
        at_least_0(&mut found, "events.tokens_in", e.tokens_in.is_some_and(|n| n < 0));
        at_least_0(&mut found, "events.tokens_out", e.tokens_out.is_some_and(|n| n < 0));
        at_least_0(&mut found, "events.tokens_cached", e.tokens_cached.is_some_and(|n| n < 0));
        at_least_0(&mut found, "events.cost_usd", e.cost_usd.is_some_and(|c| c.is_nan() || c < 0.0));
        at_least_0(&mut found, "events.ms", e.ms.is_some_and(|n| n < 0));
        most(&mut found, "events.request", e.request.as_ref(), 128);
    }
    most(&mut found, "activity", req.activity.as_ref(), 300);
    at_least_0(&mut found, "steps", req.steps.is_some_and(|n| n < 0));
    found
}

/// AppendRunEvents: the run's node sends its events in seq order; a seq core has keeps its first copy. A running
/// run's batch is a run.events event, and what it's doing now (activity, steps) is kept as the run's.
pub async fn append_run_events(mut call: Call, given: Value) -> Result<Value, ApiError> {
    let req: pointman_types::pb::AppendRunEventsRequest = call.parse(given)?;
    invalid(append_rules(&req))?;
    let w = call.workspace(&req.workspace).await?;
    // each event's row, read first: what only Python reads goes there before anything is written (nodes_run may
    // keep an old run's machine)
    let at_now = now();
    let mut rows = vec![];
    for e in &req.events {
        if [&e.call, &e.parent_call, &e.request].iter().any(|s| s.as_ref().is_some_and(|s| s.contains('\0'))) {
            return Err(ApiError::to_python("a NUL Postgres refuses"));
        }
        let (tool, text) = (e.tool.as_deref().map(plain), e.text.as_deref().map(plain));
        let kind = e.kind.to_i32();
        let channel = match kind {
            4 => channel_named(tool.as_deref(), text.as_deref())?,
            5 if !e.error => channel_posted(tool.as_deref(), text.as_deref())?,
            _ => None,
        };
        let ms =
            |t: &buffa_types::google::protobuf::Timestamp| t.seconds * 1000 + i64::from(t.nanos).div_euclid(1_000_000);
        let at = e.at.as_option().map_or(at_now, |t| ms(t) as f64 / 1000.0);
        rows.push((e, at, WORDS[kind as usize], e.model.as_deref().map(plain), tool, text, channel));
    }
    let run = nodes_run(&mut call, &w, &req.run.id).await?;
    let lock =
        i32::try_from(run.id).map_err(|_| ApiError::new(500, "internal", "a run's id past the run lock's 32 bits"))?;
    for (n, e) in req.events.iter().enumerate() {
        if e.run.as_option().is_some_and(|r| r.id != req.run.id) {
            let why = format!("events[{n}].run: this batch is {}'s", req.run.id);
            return Err(ApiError::new(422, "invalid_request", why));
        }
        if n > 0 && e.seq < req.events[n - 1].seq {
            return Err(ApiError::new(422, "invalid_request", "events: in seq order"));
        }
    }
    let tx = call.write().await?;
    tx.execute("SELECT pg_advisory_xact_lock($1, $2)", &[&RUN_LOCK, &lock]).await?;
    let last: Option<i64> = tx.query_one("SELECT MAX(seq) FROM run_events WHERE run_id = $1", &[&run.id]).await?.get(0);
    let last = last.unwrap_or(-1);
    let (mut new, mut at) = (vec![], last);
    for row in &rows {
        let seq = row.0.seq;
        if seq <= at {
            continue; // one core has (or a repeat in the batch): its first copy stays
        }
        if seq != at + 1 {
            if at == last {
                let why = format!("{}'s events go on from seq {}: core has up to {last}", req.run.id, last + 1);
                let mut e = ApiError::new(409, "conflict", why);
                e.more.insert("last".into(), last.into());
                return Err(e);
            }
            return Err(ApiError::new(422, "invalid_request", format!("events: no gaps (seq {} is missing)", at + 1)));
        }
        new.push(row);
        at = seq;
    }
    if !new.is_empty() {
        let (cut, error): (Vec<i32>, Vec<i32>) = new.iter().map(|r| (i32::from(r.0.cut), i32::from(r.0.error))).unzip();
        let mut params: Vec<&(dyn tokio_postgres::types::ToSql + Sync)> = vec![];
        let mut values = vec![];
        for (i, (e, at, kind, model, tool, text, channel)) in new.iter().enumerate() {
            let first = params.len();
            params.extend::<[&(dyn tokio_postgres::types::ToSql + Sync); 18]>([
                &run.id,
                &e.seq,
                at,
                kind,
                model,
                tool,
                &e.call,
                &e.parent_call,
                &e.request,
                text,
                &cut[i],
                &error[i],
                &e.tokens_in,
                &e.tokens_out,
                &e.tokens_cached,
                &e.cost_usd,
                &e.ms,
                channel,
            ]);
            values
                .push(format!("({})", (first + 1..=first + 18).map(|n| format!("${n}")).collect::<Vec<_>>().join(",")));
        }
        tx.execute(&format!("INSERT INTO run_events ({COLUMNS}) VALUES {}", values.join(",")), &params).await?;
    }
    if !new.is_empty() && RUNNING.contains(&run.status.as_str()) {
        // the live event last, under the event log's lock (the order readers follow); none for a run that has ended
        tx.execute("SELECT pg_advisory_xact_lock($1)", &[&EVENTS_LOCK]).await?;
        let event: i64 = tx
            .query_one(
                "INSERT INTO events (at, workspace_id, channel_id, kind, subject) \
                 VALUES (mb_now(), $1, $2, 'run.events', $3) RETURNING id",
                &[&w.id, &run.channel_id, &run.id],
            )
            .await?
            .get(0);
        tx.execute(
            "INSERT INTO run_event_batches (event_id, run_id, first_seq, last_seq) VALUES ($1, $2, $3, $4)",
            &[&event, &run.id, &new[0].0.seq, &at],
        )
        .await?;
    }
    // what it's doing, as PATCH …/runs/{id} says it (VEL-9): while it's going, when it changed
    let activity = req.activity.as_deref().map(plain);
    let steps = req.steps.map(i64::from);
    let (mut sets, mut changed) = (vec![], vec![]);
    let mut params: Vec<&(dyn tokio_postgres::types::ToSql + Sync)> = vec![];
    if activity.is_some() {
        params.push(&activity);
        sets.push(format!("activity = ${}", params.len()));
        changed.push(format!("activity IS DISTINCT FROM ${}", params.len()));
    }
    if steps.is_some() {
        params.push(&steps);
        sets.push(format!("steps = ${}", params.len()));
        changed.push(format!("steps IS DISTINCT FROM ${}", params.len()));
    }
    if !params.is_empty() {
        let t = now();
        params.extend::<[&(dyn tokio_postgres::types::ToSql + Sync); 2]>([&t, &run.id]);
        let n = params.len();
        let sql = format!(
            "UPDATE agent_runs SET {}, activity_at = ${} WHERE id = ${n} AND status IN ('running', 'cancelling') AND ({})",
            sets.join(", "),
            n - 1,
            changed.join(" OR ")
        );
        tx.execute(&sql, &params).await?;
    }
    tx.commit().await?;
    call.answer::<pointman_types::pb::AppendRunEventsResponse>(json!({"last": at}))
}

/// AttachRunLog: the run's whole log, gzipped, once it ends: bytes the workspace has already.
pub async fn attach_run_log(mut call: Call, given: Value) -> Result<Value, ApiError> {
    static SHA: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[0-9a-f]{64}$").unwrap());
    let req: pointman_types::pb::AttachRunLogRequest = call.parse(given)?;
    let mut found = vec![];
    rules(&mut found, "workspace", &req.workspace);
    run_ref_rules(&mut found, "run", req.run.as_option());
    pattern(&mut found, "sha256", &req.sha256, &SHA);
    invalid(found)?;
    let w = call.workspace(&req.workspace).await?;
    // a log in place of another: Python drops the old one's bytes from storage unless something else has them.
    // Asked before nodes_run, which may write (an old run's machine)
    let was = match decode("run", "run", &req.run.id) {
        Ok(rid) => call.db.query_opt("SELECT blob FROM run_logs WHERE run_id = $1", &[&rid]).await?,
        Err(_) => None,
    };
    if was.is_some_and(|r| r.get::<_, String>(0) != req.sha256) {
        return Err(ApiError::to_python("a log in place of another, whose bytes Python collects"));
    }
    let run = nodes_run(&mut call, &w, &req.run.id).await?;
    // v1/files.py `has_bytes`: the workspace sent them, or one of its files uses them, and they're stored
    let size: Option<i64> = call
        .db
        .query_opt(
            "SELECT size FROM blobs WHERE sha256 = $1 AND held_on IS NULL AND ( \
             EXISTS (SELECT 1 FROM workspace_blobs WHERE workspace_id = $2 AND sha256 = $1) \
             OR EXISTS (SELECT 1 FROM files f JOIN versions v ON v.id = f.version_id \
                        JOIN assets a ON a.id = v.asset_id JOIN projects p ON p.id = a.project_id \
                        WHERE f.sha256 = $1 AND p.workspace_id = $2))",
            &[&req.sha256, &w.id],
        )
        .await?
        .map(|r| r.get(0));
    let Some(size) = size else {
        return Err(ApiError::new(
            404,
            "not_found",
            "this workspace has no such bytes: send them first (CreateUpload, CompleteUpload)",
        ));
    };
    let t = now();
    let tx = call.write().await?;
    tx.execute(
        "INSERT INTO run_logs (run_id, blob, bytes, attached_at) VALUES ($1, $2, $3, $4) \
         ON CONFLICT (run_id) DO UPDATE SET blob = excluded.blob, bytes = excluded.bytes, \
         attached_at = excluded.attached_at",
        &[&run.id, &req.sha256, &size, &t],
    )
    .await?;
    tx.commit().await?;
    let log = json!({"run": {"id": req.run.id}, "sha256": req.sha256, "bytes": size, "attachedAt": stamp(t)});
    call.answer::<pointman_types::pb::AttachRunLogResponse>(json!({"log": log}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_channel_a_board_call_names_as_python_does() {
        let t = Some("mcp__pointman__create_post");
        let named = |text: &str| channel_named(t, Some(text)).unwrap();
        assert_eq!(named(r#"{"channel": 23172}"#), Some(23172));
        assert_eq!(named(r#"{"channel": "23172"}"#), Some(23172));
        assert_eq!(named(r#"{"channel": "ch_23172"}"#), Some(23172));
        for none in
            [r#"{"channel": true}"#, r#"{"channel": 0}"#, r#"{"channel": "@james"}"#, r#"{"channel": 5.0}"#, "[1]", "x"]
        {
            assert_eq!(named(none), None, "{none}");
        }
        assert_eq!(channel_named(Some("Bash"), Some(r#"{"channel": 1}"#)).unwrap(), None);
        assert!(channel_named(t, Some(r#"{"channel": "١٢"}"#)).is_err());
        assert!(channel_named(t, Some(r#"{"channel": NaN}"#)).is_err());
    }

    #[test]
    fn reads_the_channel_a_create_posts_result_names() {
        let t = Some("mcp__pointman__create_post");
        let posted = |text: &str| channel_posted(t, Some(text)).unwrap();
        assert_eq!(posted("id: post_1\nchannel: “Types” (ch_500)\n"), Some(500));
        assert_eq!(posted("  channel: ch_7"), Some(7));
        assert_eq!(posted("    channel: ch_7"), None);
        assert_eq!(posted("channel: ch_0"), None);
        assert_eq!(channel_posted(Some("mcp__pointman__get_post"), Some("channel: ch_7")).unwrap(), None);
    }

    #[test]
    fn a_seq_after_is_a_number_or_minus_one() {
        assert_eq!(seq_after("-1").unwrap(), -1);
        assert_eq!(seq_after("41").unwrap(), 41);
        for bad in ["", "-", "x", "1.5", " 1"] {
            assert_eq!(seq_after(bad).unwrap_err().status, 400, "{bad}");
        }
        assert_eq!(seq_after("99999999999999999999").unwrap_err().code, "to_python");
    }
}
