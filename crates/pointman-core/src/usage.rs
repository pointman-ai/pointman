//! What the apps time (TimingService's RecordTimings), the telemetry board's layout (UpdateTelemetryLayout) and the
//! events behind its agents panel (ListTelemetryEvents), as Python's core answers them: typed/usage.py over
//! server/v1/usage.py, timings.py, telemetry.py and agent_log.py. The board itself (GetTelemetry) and the usage summary
//! (GetUsage) stay Python's: they move with the runs model.

use std::collections::HashSet;
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{json, Value};

use crate::error::ApiError;
use crate::workspace::{invalid, rules};
use crate::{now, py, stamp, Call};

/// The board's own panels (telemetry.py PANELS); an extension's is Python's, which knows the node's extensions.
const PANELS: [&str; 22] = [
    "tokens",
    "working_time",
    "messages",
    "machines",
    "cpu",
    "memory",
    "gpu",
    "temperature",
    "tokens_by_day",
    "working_time_by_day",
    "time_by_agent",
    "tokens_by_agent",
    "tokens_by_model",
    "time_by_machine",
    "woken_runs",
    "who_to_whom",
    "posts_by_day",
    "agents",
    "api_cost",
    "api_cost_by_day",
    "api_cost_by_agent",
    "api_cost_by_model",
];
/// telemetry.py DEFAULT_LAYOUT.
const DEFAULT_LAYOUT: [(&str, &str); 19] = [
    ("tokens", "small"),
    ("working_time", "small"),
    ("messages", "small"),
    ("api_cost", "small"),
    ("machines", "full"),
    ("tokens_by_day", "medium"),
    ("api_cost_by_day", "medium"),
    ("working_time_by_day", "medium"),
    ("cpu", "medium"),
    ("memory", "medium"),
    ("gpu", "medium"),
    ("time_by_agent", "medium"),
    ("tokens_by_model", "medium"),
    ("api_cost_by_agent", "medium"),
    ("api_cost_by_model", "medium"),
    ("woken_runs", "medium"),
    ("who_to_whom", "medium"),
    ("posts_by_day", "full"),
    ("agents", "medium"),
];
/// PanelSize by its number (typed/usage.py SIZES).
const SIZES: [&str; 4] = ["", "small", "medium", "full"];
/// Longer than a day is a clock that jumped, not a wait (timings.py MAX_MS).
const MAX_MS: f64 = 24.0 * 3600.0 * 1000.0;
/// What the audit's actions are as a telemetry event (agent_log.py WHAT), in its order.
const WHAT: [(&str, &str); 4] = [
    ("agent.join", "joined"),
    ("agent.spawn", "spawned"),
    ("agent.despawn", "despawned"),
    ("member.rename", "renamed"),
];

/// Microseconds as Python's timedelta.total_seconds() gives them: a quotient rounded once, so only while the count is
/// within 2^53, as an f64 holds it exactly.
fn seconds(micros: i64) -> Option<f64> {
    (micros.unsigned_abs() <= 1 << 53).then(|| micros as f64 / 1e6)
}

/// RecordTimings: a person's app's batch of what it timed; an item that doesn't make sense is dropped, so the rest are
/// kept (timings.py `kept`).
pub async fn record_timings(mut call: Call, given: Value) -> Result<Value, ApiError> {
    static NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[a-z][a-z0-9-]{0,31}$").unwrap());
    let req: pointman_types::pb::RecordTimingsRequest = call.parse(given)?;
    let mut found = vec![];
    rules(&mut found, "workspace", &req.workspace);
    if req.device.chars().count() > 200 {
        found.push(("device".into(), "must be at most 200 characters".into()));
    }
    match req.app.to_i32() {
        0 => found.push(("app".into(), "must not be in list [0]".into())),
        1 | 2 => {}
        _ => found.push(("app".into(), "value must be one of the defined enum values".into())),
    }
    if req.build.chars().count() > 200 {
        found.push(("build".into(), "must be at most 200 characters".into()));
    }
    if req.items.len() > 200 {
        found.push(("items".into(), "must contain no more than 200 item(s)".into()));
    }
    invalid(found)?;
    let w = call.workspace(&req.workspace).await?;
    let app = if req.app.to_i32() == 1 { "ios" } else { "mac" };
    let mut kept = vec![];
    for i in &req.items {
        // `at` as Timestamp.ToJsonString then datetime.fromisoformat read it: to the microsecond, cut
        let t = i.at.as_option().map_or((0, 0), |t| (t.seconds, t.nanos));
        let Some(at) = t.0.checked_mul(1_000_000).map(|s| s + i64::from(t.1 / 1000)).and_then(seconds) else {
            return Err(ApiError::to_python("a time past what an f64 holds to the microsecond"));
        };
        // `took` as typed/v1bits.py `seconds`: Duration.ToTimedelta().total_seconds(), in ms
        let d = i.took.as_option().map_or((0, 0), |d| (d.seconds, d.nanos));
        let ms = d.0.checked_mul(1_000_000).map(|s| s + i64::from(d.1 / 1000)).and_then(seconds).map(|s| s * 1000.0);
        let Some(ms) = ms else { continue }; // past a day either way
        if !NAME.is_match(&i.name) || !(0.0..=MAX_MS).contains(&ms) {
            continue;
        }
        let origin = i.origin.clone().filter(|o| NAME.is_match(o));
        let detail: String = i.detail.as_deref().unwrap_or("").chars().take(200).collect();
        kept.push((i.name.clone(), ms.round_ties_even() as i32, origin, detail, at));
    }
    let device: String = req.device.chars().take(80).collect();
    let build: String = req.build.chars().take(60).collect();
    if [&device, &build].iter().any(|s| s.contains('\0')) || kept.iter().any(|k| k.3.contains('\0')) {
        return Err(ApiError::to_python("a NUL Postgres refuses"));
    }
    let (received, me) = (now(), call.p.member_id);
    let tx = call.write().await?;
    for (name, ms, origin, detail, at) in &kept {
        tx.execute(
            "INSERT INTO app_timings (workspace_id, member_id, device, app, build, name, ms, origin, detail, at, \
             received_at) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)",
            &[&w.id, &me, &device, &app, &build, name, ms, origin, detail, at, &received],
        )
        .await?;
    }
    tx.commit().await?;
    call.answer::<pointman_types::pb::RecordTimingsResponse>(json!({}))
}

/// UpdateTelemetryLayout: the board's panels in order, each with its size (medium unless given); none puts the
/// default back.
pub async fn update_telemetry_layout(mut call: Call, given: Value) -> Result<Value, ApiError> {
    let req: pointman_types::pb::UpdateTelemetryLayoutRequest = call.parse(given)?;
    let mut found = vec![];
    rules(&mut found, "workspace", &req.workspace);
    if req.panels.len() > 60 {
        found.push(("panels".into(), "must contain no more than 60 item(s)".into()));
    }
    for p in &req.panels {
        match p.panel.chars().count() {
            0 => found.push(("panels.panel".into(), "must be at least 1 characters".into())),
            201.. => found.push(("panels.panel".into(), "must be at most 200 characters".into())),
            _ => {}
        }
    }
    invalid(found)?;
    call.workspace(&req.workspace).await?;
    let mut clean = vec![];
    for p in &req.panels {
        // an extension's panel (and the refusal that lists them) is Python's: it knows the nodes' extensions
        if !PANELS.contains(&p.panel.as_str()) {
            return Err(ApiError::to_python("a panel that isn't the board's own"));
        }
        let size = match p.size.to_i32() {
            0 => "medium",
            n => *SIZES.get(n as usize).ok_or_else(|| ApiError::to_python("a size PanelSize hasn't"))?,
        };
        clean.push(json!({"panel": p.panel, "size": size}));
    }
    let (t, by) = (now(), call.p.handle.clone());
    let tx = call.write().await?;
    if clean.is_empty() {
        tx.execute("DELETE FROM telemetry_layouts WHERE id = 1", &[]).await?;
        clean = DEFAULT_LAYOUT.iter().map(|(p, s)| json!({"panel": p, "size": s})).collect();
    } else {
        tx.execute(
            "INSERT INTO telemetry_layouts (id, panels, updated_at, updated_by) VALUES (1, $1, $2, $3) \
             ON CONFLICT(id) DO UPDATE SET panels = excluded.panels, updated_at = excluded.updated_at, \
             updated_by = excluded.updated_by",
            &[&py::dumps(&Value::Array(clean.clone()), true), &t, &by],
        )
        .await?;
    }
    tx.commit().await?;
    let panels: Vec<Value> = clean
        .iter()
        .map(|p| {
            let n = SIZES.iter().position(|s| p["size"] == *s).unwrap_or(0);
            json!({"panel": p["panel"], "size": format!("PANEL_SIZE_{}", SIZES[n].to_uppercase())})
        })
        .collect();
    call.answer::<pointman_types::pb::UpdateTelemetryLayoutResponse>(json!({"telemetryLayout": {"panels": panels}}))
}

/// Seconds since the epoch of a day's midnight (proleptic Gregorian), in a zone `tz` minutes east of UTC.
fn midnight(y: i64, m: i64, d: i64, tz: i64) -> f64 {
    // Howard Hinnant's days_from_civil
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    (days * 86_400 - tz * 60) as f64
}

/// A google.type.Date as the day agent_log.py reads (strptime %Y-%m-%d after typed/usage.py `day`): a real day of
/// years 2 to 9998 (the first and last year's edges are where Python's datetime overflows: Python's).
fn real_day(d: Option<&pointman_types::google::r#type::Date>) -> Result<Option<(i64, i64, i64)>, ApiError> {
    let (y, m, day) = d.map_or((0, 0, 0), |d| (i64::from(d.year), i64::from(d.month), i64::from(d.day)));
    let leap = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
    let days = [31, if leap { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    if !(1..=9999).contains(&y) || !(1..=12).contains(&m) || day < 1 || day > days[(m - 1) as usize] {
        return Ok(None);
    }
    if y == 1 || y == 9999 {
        return Err(ApiError::to_python("a day at datetime's edge"));
    }
    Ok(Some((y, m, day)))
}

/// Python's truthiness of a JSON value.
fn truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) | Some(Value::Bool(false)) => false,
        Some(Value::Number(n)) => n.as_f64() != Some(0.0),
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::Object(o)) => !o.is_empty(),
        _ => true,
    }
}

/// A detail's value for a text field of TelemetryEventOut: none or a string; anything else Python's model refuses.
fn text(v: Option<&Value>) -> Result<Option<String>, ApiError> {
    match v {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.clone())),
        Some(_) => Err(ApiError::to_python("a detail that isn't text where the event has text")),
    }
}

/// v1/usage.py: where an agent was spawned, when it's a number (`str(channel).isdigit()`), as ch_N.
fn channel_of(v: Option<&Value>) -> Result<Option<String>, ApiError> {
    if !truthy(v) {
        return Ok(None);
    }
    let digits = match v {
        Some(Value::Number(n)) if n.is_f64() => {
            // a whole number past 64 bits, which serde read as a float and Python kept whole
            if n.as_f64().is_some_and(|f| f.fract() == 0.0 && f.abs() >= 9.2e18) {
                return Err(ApiError::to_python("a channel's number past 64 bits"));
            }
            return Ok(None);
        }
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::String(s)) => s.clone(),
        _ => return Ok(None),
    };
    if digits.is_empty() || !digits.chars().all(char::is_numeric) {
        return Ok(None);
    }
    if !digits.bytes().all(|b| b.is_ascii_digit()) {
        return Err(ApiError::to_python("a channel's number with a digit past ASCII"));
    }
    let n = digits.trim_start_matches('0');
    Ok(Some(format!("ch_{}", if n.is_empty() { "0" } else { n })))
}

struct Event {
    at: f64,
    what: &'static str,
    agent: String,
    by: Option<String>,
    how: Option<String>,
    machine: Option<String>,
    folder: Option<String>,
    channel: Option<String>,
    old: Option<String>,
}

/// ListTelemetryEvents: the events behind a panel's points, from one day to another in the caller's zone, newest
/// first (agent_log.py `events`; "agents" is the only drill).
pub async fn list_telemetry_events(call: Call, given: Value) -> Result<Value, ApiError> {
    let req: pointman_types::pb::ListTelemetryEventsRequest = call.parse(given)?;
    let mut found = vec![];
    rules(&mut found, "workspace", &req.workspace);
    match req.events.chars().count() {
        0 => found.push(("events".into(), "must be at least 1 characters".into())),
        65.. => found.push(("events".into(), "must be at most 64 characters".into())),
        _ => {}
    }
    for (field, d) in [("from_day", &req.from_day), ("to_day", &req.to_day)] {
        if d.is_unset() {
            found.push((field.into(), "value is required".into()));
        }
    }
    if req.tz.is_some_and(|t| !(-840..=840).contains(&t)) {
        found.push(("tz".into(), "must be greater than or equal to -840 and less than or equal to 840".into()));
    }
    invalid(found)?;
    let w = call.workspace(&req.workspace).await?;
    if req.events != "agents" {
        return Err(ApiError::bad(format!("no events {}: one of agents", py::repr(&req.events))));
    }
    let tz = i64::from(req.tz.unwrap_or(0));
    let (first, last) = (real_day(req.from_day.as_option())?, real_day(req.to_day.as_option())?);
    let (Some(first), Some(last)) = (first, last) else {
        return Err(ApiError::bad("from and to are days, YYYY-MM-DD"));
    };
    let start = midnight(first.0, first.1, first.2, tz);
    let end = midnight(last.0, last.1, last.2, tz) + 86_400.0;
    if end <= start || end - start > 92.0 * 86_400.0 {
        return Err(ApiError::bad("from is before to, at most 92 days apart"));
    }
    // agent_log.py `agent_events`: the audit's, then agents made before the log
    let actions: Vec<&str> = WHAT.iter().map(|w| w.0).collect();
    let rows = call
        .db
        .query(
            "SELECT a.at, m.handle, a.action, a.target, a.detail FROM audit a LEFT JOIN members m ON m.id = a.member_id \
             WHERE a.workspace_id = $1 AND a.at >= $2 AND a.at < $3 AND a.action = ANY($4) ORDER BY a.at DESC",
            &[&w.id, &start, &end, &actions],
        )
        .await?;
    let (mut out, mut logged) = (vec![], HashSet::new());
    for r in rows {
        let action: String = r.get(2);
        let detail: Option<String> = r.get(4);
        let d = match detail.as_deref().map(serde_json::from_str::<Value>) {
            None | Some(Ok(Value::Null)) => json!({}),
            Some(Ok(d @ Value::Object(_))) => d,
            _ => return Err(ApiError::to_python("an audit detail that isn't an object")),
        };
        let agent = r.get::<_, String>(3).trim_start_matches('@').to_string();
        if action == "agent.join" || action == "agent.spawn" {
            logged.insert(agent.clone());
        }
        let how = if truthy(d.get("how")) {
            text(d.get("how"))?
        } else {
            (action == "agent.spawn").then(|| "/spawn".to_string())
        };
        let folder = ["folder", "dir"].into_iter().map(|k| d.get(k)).find(|v| truthy(*v)).unwrap_or(d.get("cwd"));
        out.push(Event {
            at: r.get(0),
            what: WHAT.iter().find(|w| w.0 == action).map_or("joined", |w| w.1),
            agent,
            by: r.get(1),
            how,
            machine: text(d.get("machine"))?,
            folder: text(folder)?,
            channel: channel_of(d.get("channel"))?,
            old: text(d.get("old"))?,
        });
    }
    let made = call
        .db
        .query(
            "SELECT m.handle, m.created_at, (SELECT name FROM machines WHERE id = m.machine_id), m.cwd, p.handle \
             FROM members m JOIN workspace_members wm ON wm.member_id = m.id LEFT JOIN members p ON p.id = m.parent_id \
             WHERE wm.workspace_id = $1 AND m.kind = 'agent' AND m.created_at >= $2 AND m.created_at < $3",
            &[&w.id, &start, &end],
        )
        .await?;
    for m in made {
        let handle: String = m.get(0);
        if logged.contains(&handle) {
            continue;
        }
        let parent: Option<String> = m.get(4);
        out.push(Event {
            at: m.get(1),
            what: "joined",
            agent: handle,
            how: parent.is_some().then(|| "session".to_string()),
            by: parent,
            machine: m.get(2),
            folder: m.get(3),
            channel: None,
            old: None,
        });
    }
    out.sort_by(|a, b| b.at.total_cmp(&a.at)); // stable, as Python's sorted
    let mut events = vec![];
    for e in &out {
        let mut ev = json!({"at": stamp(e.at), "what": format!("WHAT_{}", e.what.to_uppercase()), "agent": e.agent});
        for (k, v) in [("by", &e.by), ("how", &e.how), ("folder", &e.folder), ("old", &e.old)] {
            if let Some(v) = v {
                ev[k] = v.clone().into();
            }
        }
        if let Some(m) = e.machine.as_deref().filter(|m| !m.is_empty()) {
            ev["machine"] = json!({"name": m});
        }
        if let Some(c) = &e.channel {
            ev["channel"] = json!({"id": c});
        }
        events.push(ev);
    }
    call.answer::<pointman_types::pb::ListTelemetryEventsResponse>(json!({"telemetryEvents": events}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn midnight_is_the_days_start_in_the_callers_zone() {
        assert_eq!(midnight(1970, 1, 1, 0), 0.0);
        assert_eq!(midnight(2026, 12, 2, 0), 1_796_169_600.0);
        assert_eq!(midnight(2026, 12, 2, 60), 1_796_169_600.0 - 3600.0);
        assert_eq!(midnight(2024, 3, 1, 0) - midnight(2024, 2, 28, 0), 2.0 * 86_400.0);
    }

    #[test]
    fn a_spawns_channel_is_read_as_python_reads_it() {
        let ch = |v: Value| channel_of(Some(&v)).unwrap();
        assert_eq!(ch(json!(12)), Some("ch_12".into()));
        assert_eq!(ch(json!("007")), Some("ch_7".into()));
        for none in [json!(0), json!(""), json!(true), json!(12.5), json!(-3), json!("ch_12"), json!([1])] {
            assert_eq!(ch(none.clone()), None, "{none}");
        }
        assert!(channel_of(Some(&json!("١٢"))).is_err());
    }

    #[test]
    fn microseconds_are_seconds_while_an_f64_holds_them() {
        assert_eq!(seconds(1_123_456), Some(1.123456));
        assert_eq!(seconds(-500_000), Some(-0.5));
        assert_eq!(seconds(253_402_300_799_999_999), None);
    }
}
