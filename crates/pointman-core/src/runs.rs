//! RunService.ListRuns (agents_service.proto) as Python's core answers it: typed/agents.py over server/v1/agents.py
//! `list_runs`. Agents' runs the caller can see, newest first: a person (not a guest) sees every agent's run in the
//! workspace, with the place and words of one in a channel they can't see left out (MB-870).

use std::collections::HashSet;
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{json, Value};
use tokio_postgres::types::ToSql;

use crate::at_work::{member_rules, run_items, seen, Run};
use crate::error::ApiError;
use crate::linked::{enum_word, linked};
use crate::workspace::{decode, invalid, not_found, pattern, rules};
use crate::{now, stamp, Call};

pub(crate) const SELECT: &str =
    "SELECT r.id, r.member_id, r.channel_id, r.status, r.trigger_message_id, r.started_at, \
    r.finished_at, r.activity, r.steps, r.summary, r.error, r.cost_usd, c.workspace_id \
    FROM agent_runs r JOIN members m ON m.id = r.member_id JOIN channels c ON c.id = r.channel_id";
const VISIBLE: &str = "c.workspace_id IN (SELECT workspace_id FROM workspace_members WHERE member_id = $2) \
    AND (c.kind = 'channel' OR c.id IN (SELECT channel_id FROM channel_members WHERE member_id = $2))";

/// ListRuns: the newest first, 30 a page unless given (1 to 100, clamped as Python clamps it).
pub async fn list_runs(call: Call, given: Value) -> Result<Value, ApiError> {
    static CHANNEL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^ch_[1-9][0-9]*$").unwrap());
    let req: pointman_types::pb::ListRunsRequest = call.parse(given)?;
    let mut found = vec![];
    rules(&mut found, "workspace", &req.workspace);
    if let Some(ch) = req.channel.as_option() {
        pattern(&mut found, "channel.id", &ch.id, &CHANNEL);
    }
    if req.agent.is_set() {
        member_rules(&mut found, "agent", req.agent.as_option());
    }
    invalid(found)?;
    let w = call.workspace(&req.workspace).await?;
    let limit = i64::from(req.page.limit.unwrap_or(30).clamp(1, 100));
    // the handle: a name resolved before the call (refs.py `resolve`), else the id's (typed/agents.py `handle_of`)
    let agent = match req.agent.as_option() {
        Some(a) if !a.name.is_empty() => crate::members::resolve(&call, "agent", a).await?,
        Some(a) => {
            let n = decode("mem", "member", &a.id)?;
            let row = call.db.query_opt("SELECT handle FROM members WHERE id = $1", &[&n]).await?;
            Some(row.ok_or_else(|| not_found("agent"))?.get::<_, String>(0))
        }
        None => None,
    };
    // v1 `runs_listed`: a person (not a guest) every run in the workspace, else those in channels they may see
    let mut sql = format!("{SELECT} WHERE c.workspace_id = $1");
    let mut args: Vec<Box<dyn ToSql + Sync + Send>> = vec![Box::new(w.id)];
    if !(call.p.kind == "human" && w.role != "guest") {
        sql.push_str(&format!(" AND {VISIBLE}"));
        args.push(Box::new(call.p.member_id));
    }
    let mut arg = |sql: &mut String, cond: &str, v: Box<dyn ToSql + Sync + Send>| {
        args.push(v);
        sql.push_str(&format!(" AND {}", cond.replace('?', &format!("${}", args.len()))));
    };
    if req.active {
        sql.push_str(" AND r.status IN ('running', 'cancelling')");
    }
    if let Some(ch) = req.channel.as_option().filter(|c| !c.id.is_empty()) {
        let n = decode("ch", "channel", &ch.id)?;
        let row = call
            .db
            .query_opt(
                "SELECT id FROM channels WHERE id = $1 AND workspace_id = $2 \
                 AND (kind = 'channel' OR id IN (SELECT channel_id FROM channel_members WHERE member_id = $3))",
                &[&n, &w.id, &call.p.member_id],
            )
            .await?;
        arg(&mut sql, "r.channel_id = ?", Box::new(row.ok_or_else(|| not_found("channel"))?.get::<_, i64>(0)));
    }
    if let Some(a) = agent.filter(|a| !a.is_empty()) {
        arg(&mut sql, "m.handle = ?", Box::new(a.trim_start_matches('@').to_lowercase()));
    }
    if let Some(after) = req.page.after.as_deref().filter(|a| !a.is_empty()) {
        arg(&mut sql, "r.id < ?", Box::new(decode("run", "run", after)?));
    }
    if let Some(t) = req.since.as_option() {
        // Timestamp.ToJsonString then fromisoformat: to the microsecond, cut
        let micros = t.seconds.checked_mul(1_000_000).map(|s| s + i64::from(t.nanos / 1000));
        let Some(start) = micros.filter(|m| m.unsigned_abs() <= 1 << 53).map(|m| m as f64 / 1e6) else {
            return Err(ApiError::to_python("runs: a since past what an f64 holds to the microsecond"));
        };
        args.push(Box::new(now()));
        args.push(Box::new(start));
        sql.push_str(&format!(" AND COALESCE(r.finished_at, ${}) >= ${}", args.len() - 1, args.len()));
    }
    sql.push_str(&format!(" ORDER BY r.id DESC LIMIT {}", limit + 1));
    let params: Vec<&(dyn ToSql + Sync)> = args.iter().map(|a| a.as_ref() as &(dyn ToSql + Sync)).collect();
    let mut rows = call.db.query(&sql, &params).await?;
    let more = rows.len() as i64 > limit;
    rows.truncate(limit as usize);
    // v1 `hidden_channels`: the runs' channels the caller can't see
    let channels: HashSet<i64> = rows.iter().map(|r| r.get::<_, i64>(2)).collect();
    let shown = seen(&call, w.id, channels.iter().copied()).await?;
    let runs = drawn(&call, &rows, &shown).await?;
    let held: Vec<(&Value, &str)> = runs.iter().map(|r| (r, "pointman.v1.Run")).collect();
    let cards = linked(&call, &w, &held).await?;
    let mut out = json!({"runs": runs, "linked": cards});
    if more {
        out["page"] = json!({"next": format!("run_{}", rows.last().map_or(0, |r| r.get::<_, i64>(0)))});
    }
    call.answer::<pointman_types::pb::ListRunsResponse>(out)
}

/// Runs read with SELECT as typed/agents.py `run_pb` draws them: the place and words of one in a channel not in
/// `shown` left out.
pub(crate) async fn drawn(
    call: &Call,
    rows: &[tokio_postgres::Row],
    shown: &HashSet<i64>,
) -> Result<Vec<Value>, ApiError> {
    let runs: Vec<Run> = rows
        .iter()
        .filter(|r| shown.contains(&r.get::<_, i64>(2)))
        .map(|r| Run {
            id: r.get(0),
            member: r.get(1),
            channel: r.get(2),
            activity: None,
            started_at: 0.0,
            activity_at: None,
            trigger: r.get(4),
            workspace: r.get(12),
        })
        .collect();
    let items = run_items(call, &runs).await?;
    Ok(rows
        .iter()
        .map(|r| {
            let (id, channel): (i64, i64) = (r.get(0), r.get(2));
            let status: String = r.get(3);
            let mut o = json!({"id": format!("run_{id}"), "agent": {"id": format!("mem_{}", r.get::<_, i64>(1))},
                               "state": enum_word("pointman.v1.Run.State", "STATE_", Some(&status)),
                               "startedAt": stamp(r.get(5))});
            if let Some(t) = r.get::<_, Option<f64>>(6) {
                o["finishedAt"] = stamp(t).into();
            }
            if let Some(n) = r.get::<_, Option<i64>>(8) {
                o["steps"] = n.into();
            }
            if let Some(c) = r.get::<_, Option<f64>>(11) {
                o["costUsd"] = c.into();
            }
            if shown.contains(&channel) {
                o["channel"] = json!({"id": format!("ch_{channel}")});
                if let Some(t) = r.get::<_, Option<i64>>(4) {
                    o["trigger"] = json!({"id": format!("post_{t}")});
                }
                for (i, f) in [(7, "activity"), (9, "summary"), (10, "error")] {
                    if let Some(s) = r.get::<_, Option<String>>(i) {
                        o[f] = s.into();
                    }
                }
                if let Some((item, how)) = items.get(&id) {
                    o["item"] = json!({"item": {"id": item}, "how": format!("HOW_{}", how.to_uppercase())});
                }
            }
            o
        })
        .collect())
}
