//! AgentService's ListAgents (agents_service.proto) as Python's core answers it: typed/agents.py `ListAgents` over
//! server/v1/agents.py `list_agents` (the registry's agents, not their sessions unless one is registered, by handle).

use std::sync::LazyLock;

use regex::Regex;
use serde_json::{json, Value};

use crate::error::ApiError;
use crate::linked::{duration_nanos, linked};
use crate::machines::{machine_name, machine_rules, page};
use crate::workspace::{invalid, pattern, rules};
use crate::{stamp, Call};

/// v1/agents.py AGENT_SELECT and `agent_rows`' rows (agent_registry.IN_REGISTRY), with agent_registry.py `filtered`'s
/// filters (AGC-107): $2 harness, $3 model (`default`: none saved), $4 machine, $5 profile, each NULL for any, and $6
/// despawned ones too.
const AGENTS: &str = "SELECT m.id, m.handle, m.name, m.description, m.wake, \
     (SELECT name FROM machines WHERE id = s.machine_id), s.folder, s.harness, s.model, s.mcp, s.resident, s.limits, \
     s.behaviors, s.mcp_servers, s.permissions, s.profile, s.notes, s.voice, s.voice_speed, s.source, s.updated_at, \
     e.id, m.despawned_at FROM members m LEFT JOIN agent_settings s ON s.member_id = m.id \
     LEFT JOIN members e ON e.id = s.updated_by \
     WHERE m.kind = 'agent' AND (m.session_id IS NULL OR s.folder IS NOT NULL) \
     AND m.id IN (SELECT member_id FROM workspace_members WHERE workspace_id = $1) \
     AND ($2::text IS NULL OR coalesce(s.harness, 'claude') = $2) \
     AND ($3::text IS NULL OR (CASE WHEN $3 = 'default' THEN coalesce(nullif(s.model, ''), 'default') \
                                    ELSE s.model END) = $3) \
     AND ($4::text IS NULL OR coalesce((SELECT name FROM machines WHERE id = s.machine_id), 'none') = $4) \
     AND ($5::text IS NULL OR coalesce(nullif(s.profile, ''), 'none') = $5) \
     AND ($6 OR m.despawned_at IS NULL) ORDER BY m.handle";

/// ListAgentsRequest's `model`'s rule (agents.proto's Agent.model).
static MODEL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z0-9._:\[\]/#-]{1,100}$").unwrap());
/// refs.proto's ExtensionRef id.
static EXTENSION: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[a-z0-9][a-z0-9_-]{0,63}$").unwrap());

/// A JSON list column as agent_registry.py `behaviors` reads it.
fn list(text: Option<String>) -> Vec<Value> {
    text.and_then(|t| serde_json::from_str::<Option<Vec<Value>>>(&t).ok().flatten()).unwrap_or_default()
}

/// A row as an Agent (typed/agents.py `agent_pb` over v1/agents.py `agent_out`).
fn agent_out(r: &tokio_postgres::Row) -> Value {
    let mcp = r.get::<_, Option<String>>(9);
    let tools = match mcp.as_deref().unwrap_or("board") {
        "board" => "TOOLS_BOARD",
        "all" => "TOOLS_ALL",
        _ => "TOOLS_UNSPECIFIED",
    };
    let harness = r.get::<_, Option<String>>(7).filter(|h| !h.is_empty()).unwrap_or_else(|| "claude".into());
    let ext = |id: Value| json!({"id": id});
    let mut a = json!({"id": format!("mem_{}", r.get::<_, i64>(0)), "handle": r.get::<_, String>(1),
        "name": r.get::<_, String>(2), "harness": {"id": harness}, "tools": tools,
        "resident": r.get::<_, Option<i32>>(10).unwrap_or(0) != 0,
        "behaviors": list(r.get(12)).into_iter().map(ext).collect::<Vec<_>>(), "mcpServers": list(r.get(13)),
        "permissions": list(r.get(14)), "voiceSpeed": r.get::<_, Option<f64>>(18).filter(|v| *v != 0.0).unwrap_or(1.0),
        "wakes": r.get::<_, Option<i32>>(4).unwrap_or(0) != 0});
    for (at, key) in [(3, "description"), (6, "folder"), (8, "model"), (16, "notes"), (17, "voice")] {
        if let Some(v) = r.get::<_, Option<String>>(at) {
            a[key] = v.into();
        }
    }
    if let Some(m) = r.get::<_, Option<String>>(5).filter(|m| !m.is_empty()) {
        a["machine"] = json!({"name": m});
    }
    if let Some(p) = r.get::<_, Option<String>>(15).filter(|p| !p.is_empty()) {
        a["profile"] = json!({"id": p});
    }
    if let Some(s @ ("node" | "core")) = r.get::<_, Option<String>>(19).as_deref() {
        a["source"] = format!("SOURCE_{}", s.to_uppercase()).into();
    }
    if let Some(t) = r.get::<_, Option<f64>>(20) {
        a["updatedAt"] = stamp(t).into();
    }
    if let Some(by) = r.get::<_, Option<i64>>(21) {
        a["updatedBy"] = json!({"id": format!("mem_{by}")});
    }
    if let Some(t) = r.get::<_, Option<f64>>(22) {
        a["despawnedAt"] = stamp(t).into();
    }
    // agent_registry.limits: those within their tops, not a bool
    let limits: serde_json::Map<String, Value> =
        r.get::<_, Option<String>>(11).and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    let within = |k: &str, top: f64| limits.get(k).and_then(Value::as_f64).filter(|v| (0.0..=top).contains(v));
    let mut l = json!({});
    if let Some(m) = within("max_minutes", 7.0 * 24.0 * 60.0) {
        l["maxDuration"] = duration_nanos((m * 60e9) as i64).into();
    }
    if let Some(b) = within("max_budget_usd", 10_000.0) {
        l["maxBudgetUsd"] = b.into();
    }
    if let Some(n) = within("max_runs_per_hour", 3600.0) {
        l["maxRunsPerHour"] = (n as i64).into();
    }
    if l.as_object().is_some_and(|o| !o.is_empty()) {
        a["limits"] = l;
    }
    a
}

/// ListAgents: the workspace's agents and their settings, by handle.
pub async fn list_agents(call: Call, given: Value) -> Result<Value, ApiError> {
    let has = |k: &str| given.get(k).is_some();
    let (harness_set, machine_set, profile_set) = (has("harness"), has("machine"), has("profile"));
    let req: pointman_types::pb::ListAgentsRequest = call.parse(given)?;
    let mut found = vec![];
    rules(&mut found, "workspace", &req.workspace);
    if machine_set {
        machine_rules(&mut found, "machine", Some(&req.machine));
    }
    let harness = harness_set.then(|| req.harness.id.clone());
    let profile = profile_set.then(|| req.profile.id.clone());
    for (at, id) in [("harness.id", &harness), ("profile.id", &profile)] {
        if let Some(id) = id {
            pattern(&mut found, at, id, &EXTENSION);
        }
    }
    if let Some(m) = &req.model {
        pattern(&mut found, "model", m, &MODEL);
    }
    invalid(found)?;
    let w = call.workspace(&req.workspace).await?;
    let machine = if machine_set { Some(machine_name(&call, "machine", &req.machine).await?) } else { None };
    let rows = call.db.query(AGENTS, &[&w.id, &harness, &req.model, &machine, &profile, &req.all]).await?;
    let (rows, next) = page(rows, &req.page, |r| r.get(1))?;
    let agents: Vec<Value> = rows.iter().map(agent_out).collect();
    let held: Vec<(&Value, &str)> = agents.iter().map(|a| (a, "pointman.v1.Agent")).collect();
    let mut out = json!({"agents": agents, "linked": linked(&call, &w, &held).await?});
    if let Some(next) = next {
        out["page"] = json!({"next": next});
    }
    call.answer::<pointman_types::pb::ListAgentsResponse>(out)
}
