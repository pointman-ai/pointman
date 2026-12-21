//! AtWorkService (agents_service.proto) as Python's core answers it: typed/agents.py over server/v1/agents.py
//! `at_work`. Everyone at work in a workspace, busiest first: each running run, then each open session nobody woke (a
//! terminal's, or a resident pane's), with its channel, what it's doing and its project item where the reader can see
//! that channel.

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{json, Value};

use crate::error::ApiError;
use crate::linked::linked;
use crate::workspace::{decode, invalid, not_found, pattern, rules};
use crate::{now, stamp, Call};

pub(crate) const SESSION_SEEN: f64 = 600.0; // an open session is at work while it's been seen in the last 10 minutes
const SESSION_CHANNEL: f64 = 1800.0; // its channel: the newest it read or did something in, in the last 30 minutes
const SESSION_MOVED: f64 = 7200.0; // its item, when its channel has none: the one it last moved, in the last 2 hours
const RECENT: usize = 3; // earlier activities on each row
pub(crate) const OPEN: [&str; 5] = ["busy", "idle", "shell", "open", "waiting"]; // sessions.py OPEN

/// A session's status as its state (SESSION_STATE): else idle.
fn session_state(status: &str) -> &'static str {
    match status {
        "busy" => "working",
        "waiting" => "waiting",
        _ => "idle",
    }
}

/// A resident pane's state as its state (RESIDENT_STATE); None: it has stopped.
fn resident_state(state: &str) -> Option<&'static str> {
    match state {
        "working" => Some("working"),
        "blocked" => Some("waiting"),
        "idle" => Some("idle"),
        _ => None,
    }
}

fn busiest(state: &str) -> i32 {
    match state {
        "working" => 0,
        "waiting" => 1,
        _ => 2,
    }
}

/// An item's typed id prefix by its level (convert.py LEVELS; a level it hasn't is a task's).
fn prefix(level: &str) -> &'static str {
    match level {
        "epic" => "epic",
        "project" => "project",
        "initiative" => "init",
        _ => "task",
    }
}

/// Python's truth of a time: set and not 0.
fn set(t: Option<f64>) -> Option<f64> {
    t.filter(|t| *t != 0.0)
}

/// A time as /v1's iso() keeps it: whole milliseconds, for ordering as Python orders its strings.
fn ms(t: f64) -> i64 {
    ((t * 1e6).round() as i64).div_euclid(1000)
}

/// Where a row is, when the reader may see its channel.
struct Place {
    channel: i64,
    activity: Option<String>,
    item: Option<(String, &'static str)>, // its typed id, and how it's on it
    recent: Vec<(String, f64)>,
}

struct Row {
    agent: i64,
    machine: Option<String>,
    how: &'static str,
    state: &'static str,
    run: Option<i64>,
    since: Option<f64>,
    active_at: Option<f64>,
    place: Option<Place>,
}

impl Row {
    /// As typed/agents.py `at_work_pb` writes it.
    fn json(&self) -> Value {
        let mut o = json!({"agent": {"id": format!("mem_{}", self.agent)},
                           "how": format!("HOW_{}", self.how.to_uppercase()),
                           "state": format!("STATE_{}", self.state.to_uppercase())});
        if let Some(m) = self.machine.as_deref().filter(|m| !m.is_empty()) {
            o["machine"] = json!({"name": m});
        }
        if let Some(r) = self.run {
            o["run"] = json!({"id": format!("run_{r}")});
        }
        if let Some(t) = self.since {
            o["since"] = stamp(t).into();
        }
        if let Some(t) = self.active_at {
            o["activeAt"] = stamp(t).into();
        }
        if let Some(p) = &self.place {
            o["channel"] = json!({"id": format!("ch_{}", p.channel)});
            if let Some(a) = &p.activity {
                o["activity"] = a.clone().into();
            }
            if let Some((id, how)) = &p.item {
                o["item"] = json!({"item": {"id": id}, "how": format!("HOW_{}", how.to_uppercase())});
            }
            if !p.recent.is_empty() {
                o["recent"] = p.recent.iter().map(|(text, at)| json!({"text": text, "at": stamp(*at)})).collect();
            }
        }
        o
    }
}

/// Those of these channels the reader may see, in the workspace (board.visible_sql).
pub(crate) async fn seen(call: &Call, ws: i64, ids: impl IntoIterator<Item = i64>) -> Result<HashSet<i64>, ApiError> {
    let mut ids: Vec<i64> = ids.into_iter().filter(|i| *i != 0).collect();
    ids.sort_unstable();
    ids.dedup();
    if ids.is_empty() {
        return Ok(HashSet::new());
    }
    let rows = call
        .db
        .query(
            "SELECT c.id FROM channels c WHERE c.id = ANY($1) AND c.workspace_id = $2 \
             AND (c.workspace_id IN (SELECT workspace_id FROM workspace_members WHERE member_id = $3) \
             AND (c.kind = 'channel' OR c.id IN (SELECT channel_id FROM channel_members WHERE member_id = $3)))",
            &[&ids, &ws, &call.p.member_id],
        )
        .await?;
    Ok(rows.iter().map(|r| r.get(0)).collect())
}

/// Items by number as (typed id, how), those that still exist (v1/agents.py `_items_out`, typed `run_item`).
async fn items_out(
    call: &Call,
    found: &HashMap<i64, (i64, &'static str)>,
) -> Result<HashMap<i64, (String, &'static str)>, ApiError> {
    let mut ids: Vec<i64> = found.values().map(|(i, _)| *i).collect();
    ids.sort_unstable();
    ids.dedup();
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    let rows = call.db.query("SELECT id, level FROM items WHERE id = ANY($1)", &[&ids]).await?;
    let levels: HashMap<i64, String> = rows.iter().map(|r| (r.get(0), r.get(1))).collect();
    Ok(found
        .iter()
        .filter_map(|(k, (iid, how))| levels.get(iid).map(|l| (*k, (format!("{}_{iid}", prefix(l)), *how))))
        .collect())
}

pub(crate) struct Run {
    pub(crate) id: i64,
    pub(crate) member: i64,
    pub(crate) channel: i64,
    pub(crate) activity: Option<String>,
    pub(crate) started_at: f64,
    pub(crate) activity_at: Option<f64>,
    pub(crate) trigger: Option<i64>,
    pub(crate) workspace: i64,
}

/// The item each run is working on (v1/agents.py `run_items`): its channel's item, else the one it last changed,
/// else the first the post that woke it names.
pub(crate) async fn run_items(call: &Call, runs: &[Run]) -> Result<HashMap<i64, (String, &'static str)>, ApiError> {
    static REF: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b([A-Z][A-Z0-9]{0,9}-\d{1,6})\b").unwrap());
    let mut found: HashMap<i64, (i64, &'static str)> = HashMap::new();
    let mut by_channel: HashMap<i64, Vec<i64>> = HashMap::new();
    for r in runs {
        by_channel.entry(r.channel).or_default().push(r.id);
    }
    if !by_channel.is_empty() {
        let ids: Vec<i64> = by_channel.keys().copied().collect();
        let sql = "SELECT id, item_id FROM channels WHERE id = ANY($1) AND item_id IS NOT NULL";
        for row in call.db.query(sql, &[&ids]).await? {
            let (cid, iid): (i64, i64) = (row.get(0), row.get(1));
            for rid in &by_channel[&cid] {
                found.entry(*rid).or_insert((iid, "channel"));
            }
        }
    }
    let left: Vec<i64> = runs.iter().map(|r| r.id).filter(|i| !found.contains_key(i)).collect();
    if !left.is_empty() {
        let sql = "SELECT run_id, item_id FROM item_runs WHERE run_id = ANY($1) ORDER BY at";
        for row in call.db.query(sql, &[&left]).await? {
            found.insert(row.get(0), (row.get(1), "changed")); // the last it changed wins
        }
    }
    let woke: Vec<&Run> = runs.iter().filter(|r| !found.contains_key(&r.id) && r.trigger.is_some()).collect();
    if !woke.is_empty() {
        let posts: Vec<i64> = woke.iter().filter_map(|r| r.trigger).collect();
        let bodies: HashMap<i64, Option<String>> = call
            .db
            .query("SELECT id, body FROM messages WHERE id = ANY($1)", &[&posts])
            .await?
            .iter()
            .map(|r| (r.get(0), r.get(1)))
            .collect();
        let named: HashMap<i64, Vec<String>> = woke
            .iter()
            .map(|r| {
                let body = r.trigger.and_then(|t| bodies.get(&t).cloned().flatten()).unwrap_or_default();
                (r.id, REF.captures_iter(&body).map(|c| c[1].to_string()).collect())
            })
            .collect();
        let mut refs: Vec<String> = named.values().flatten().cloned().collect();
        refs.sort();
        refs.dedup();
        let mut spaces: Vec<i64> = woke.iter().map(|r| r.workspace).collect();
        spaces.sort_unstable();
        spaces.dedup();
        let mut known: HashMap<(i64, String), i64> = HashMap::new();
        if !refs.is_empty() {
            let sql = "SELECT id, workspace_id, ref FROM items WHERE workspace_id = ANY($1) AND ref = ANY($2)";
            for r in call.db.query(sql, &[&spaces, &refs]).await? {
                known.insert((r.get(1), r.get(2)), r.get(0));
            }
            // a ref an item had before (it moved), after the live ones
            let sql = "SELECT item_id, workspace_id, ref FROM item_refs WHERE workspace_id = ANY($1) AND ref = ANY($2)";
            for r in call.db.query(sql, &[&spaces, &refs]).await? {
                known.entry((r.get(1), r.get(2))).or_insert(r.get(0));
            }
        }
        for r in woke {
            if let Some(iid) = named[&r.id].iter().find_map(|n| known.get(&(r.workspace, n.clone()))) {
                found.insert(r.id, (*iid, "mentioned"));
            }
        }
    }
    items_out(call, &found).await
}

/// One open session nobody woke, while it's being found.
struct Session {
    state: &'static str,
    machine: Option<String>,
    since: Option<f64>,
    active_at: Option<f64>,
    channel: Option<i64>,
}

/// A resident pane: its agent, state, since, state_since, updated_at and machine.
type Pane = (i64, &'static str, Option<f64>, Option<f64>, f64, String);
/// Where a session was last: its channel and what it was doing there (None: a channel not in the workspace).
type Where = Option<(i64, Option<String>)>;

/// Everyone at work in workspace `ws` as the caller sees them, busiest first (v1/agents.py `at_work`); `only`: that
/// agent alone.
async fn at_work(call: &Call, ws: i64, only: Option<i64>) -> Result<Vec<Row>, ApiError> {
    let now = now();
    let agents = call
        .db
        .query(
            "SELECT m.id, m.handle, m.session_id, m.session_status, m.session_seen, m.created_at, \
             (SELECT name FROM machines WHERE id = m.machine_id) FROM members m \
             JOIN workspace_members w ON w.member_id = m.id \
             WHERE w.workspace_id = $1 AND m.kind = 'agent' AND m.despawned_at IS NULL \
             AND ($2::bigint IS NULL OR m.id = $2)",
            &[&ws, &only],
        )
        .await?;
    if agents.is_empty() {
        return Ok(vec![]);
    }
    struct Agent {
        id: i64,
        handle: String,
        session_id: Option<String>,
        session_status: Option<String>,
        session_seen: Option<f64>,
        created_at: f64,
        machine: Option<String>,
    }
    let agents: Vec<Agent> = agents
        .iter()
        .map(|r| Agent {
            id: r.get(0),
            handle: r.get(1),
            session_id: r.get(2),
            session_status: r.get(3),
            session_seen: r.get(4),
            created_at: r.get(5),
            machine: r.get(6),
        })
        .collect();
    let by_id: HashMap<i64, &Agent> = agents.iter().map(|a| (a.id, a)).collect();
    let ids: Vec<i64> = agents.iter().map(|a| a.id).collect();
    let mut out: Vec<Row> = vec![];

    let runs: Vec<Run> = call
        .db
        .query(
            "SELECT r.id, r.member_id, r.channel_id, r.activity, r.started_at, r.activity_at, r.trigger_message_id, \
             c.workspace_id FROM agent_runs r JOIN members m ON m.id = r.member_id \
             JOIN channels c ON c.id = r.channel_id WHERE r.status IN ('running', 'cancelling') \
             AND c.workspace_id = $1 AND r.member_id = ANY($2) ORDER BY r.started_at",
            &[&ws, &ids],
        )
        .await?
        .iter()
        .map(|r| Run {
            id: r.get(0),
            member: r.get(1),
            channel: r.get(2),
            activity: r.get(3),
            started_at: r.get(4),
            activity_at: r.get(5),
            trigger: r.get(6),
            workspace: r.get(7),
        })
        .collect();
    let run_item = run_items(call, &runs).await?;
    let shown = seen(call, ws, runs.iter().map(|r| r.channel)).await?;
    // each run's activities before the one it's on, the latest first
    let mut earlier: HashMap<i64, Vec<(String, f64)>> = HashMap::new();
    if !runs.is_empty() {
        let rids: Vec<i64> = runs.iter().map(|r| r.id).collect();
        let sql = "SELECT run_id, at, activity FROM run_activity WHERE run_id = ANY($1) ORDER BY at DESC";
        let mut lines: HashMap<i64, Vec<(String, f64)>> = HashMap::new();
        for a in call.db.query(sql, &[&rids]).await? {
            lines.entry(a.get(0)).or_default().push((a.get(2), a.get(1)));
        }
        for r in &runs {
            let mut got = lines.remove(&r.id).unwrap_or_default();
            if got.first().is_some_and(|(text, _)| Some(text) == r.activity.as_ref()) {
                got.remove(0); // the newest is what it's doing now
            }
            got.truncate(RECENT);
            earlier.insert(r.id, got);
        }
    }
    for r in &runs {
        let m = by_id[&r.member];
        let active = [r.activity_at, Some(r.started_at), m.session_seen]
            .into_iter()
            .filter_map(set)
            .fold(None, |a: Option<f64>, t| Some(a.map_or(t, |a| a.max(t))));
        out.push(Row {
            agent: r.member,
            machine: m.machine.clone(),
            how: "run",
            state: "working",
            run: Some(r.id),
            since: Some(r.started_at),
            active_at: active,
            place: shown.contains(&r.channel).then(|| Place {
                channel: r.channel,
                activity: r.activity.clone(),
                item: run_item.get(&r.id).cloned(),
                recent: earlier.remove(&r.id).unwrap_or_default(),
            }),
        });
    }
    let busy: HashSet<i64> = runs.iter().map(|r| r.member).collect();

    // open sessions nobody woke: a session member's own (sessions.py), or a resident pane's (waking.py), in the order
    // Python's dict keeps them
    let mut opened: Vec<(i64, Session)> = vec![];
    for m in &agents {
        let open = m.session_status.as_deref().is_some_and(|s| OPEN.contains(&s));
        if !busy.contains(&m.id)
            && m.session_id.as_deref().is_some_and(|s| !s.is_empty())
            && open
            && m.session_seen.unwrap_or(0.0) > now - SESSION_SEEN
        {
            let state = session_state(m.session_status.as_deref().unwrap_or(""));
            let s = Session {
                state,
                machine: m.machine.clone(),
                since: Some(m.created_at),
                active_at: m.session_seen,
                channel: None,
            };
            opened.push((m.id, s));
        }
    }
    if !opened.is_empty() {
        // when each started, as its machine reported it
        let sids: HashMap<String, i64> =
            opened.iter().filter_map(|(i, _)| by_id[i].session_id.clone().map(|s| (s, *i))).collect();
        let keys: Vec<String> = sids.keys().cloned().collect();
        let sql = "SELECT s.session_id, mc.name, s.started_at FROM machine_sessions s \
                   JOIN machines mc ON mc.id = s.machine_id WHERE s.session_id = ANY($1)";
        for r in call.db.query(sql, &[&keys]).await? {
            let (sid, machine, started): (String, String, Option<f64>) = (r.get(0), r.get(1), r.get(2));
            let Some(i) = sids.get(&sid) else { continue };
            if let Some((_, s)) = opened.iter_mut().find(|(k, _)| k == i) {
                if set(started).is_some() && s.machine.as_deref() == Some(machine.as_str()) {
                    s.since = started;
                }
            }
        }
    }
    let by_handle: HashMap<&str, i64> =
        agents.iter().filter(|m| !busy.contains(&m.id)).map(|m| (m.handle.as_str(), m.id)).collect();
    if !by_handle.is_empty() {
        let handles: Vec<&str> = by_handle.keys().copied().collect();
        let sql = "SELECT m.handle, r.state, r.since, r.state_since, r.updated_at, mc.name FROM resident_sessions r \
                   JOIN machines mc ON mc.id = r.machine_id JOIN members m ON m.id = r.member_id \
                   WHERE m.handle = ANY($1)";
        let mut panes: Vec<Pane> = vec![];
        for r in call.db.query(sql, &[&handles]).await? {
            let handle: String = r.get(0);
            let Some(state) = resident_state(r.get::<_, String>(1).as_str()) else { continue };
            panes.push((by_handle[handle.as_str()], state, r.get(2), r.get(3), r.get(4), r.get(5)));
        }
        // an agent's one session is in no channel of its own: where it is, is where it was last seen, else the
        // channel of its latest run
        let mut ran: HashMap<i64, Option<i64>> = HashMap::new();
        if !panes.is_empty() {
            let members: Vec<i64> = panes.iter().map(|p| p.0).collect();
            let sql = "SELECT member_id, channel_id FROM agent_runs WHERE id IN (SELECT MAX(id) FROM agent_runs \
                       WHERE member_id = ANY($1) GROUP BY member_id)";
            for r in call.db.query(sql, &[&members]).await? {
                ran.insert(r.get(0), r.get(1));
            }
        }
        // an agent with sessions on two machines: its busiest, then the latest
        panes.sort_by(|a, b| {
            (-busiest(a.1)).cmp(&-busiest(b.1)).then(a.4.partial_cmp(&b.4).unwrap_or(std::cmp::Ordering::Equal))
        });
        for (i, state, since, state_since, updated_at, machine) in panes {
            let s = Session {
                state,
                machine: Some(machine),
                since: set(since).or(state_since),
                active_at: Some(updated_at),
                channel: ran.get(&i).copied().flatten(),
            };
            match opened.iter_mut().find(|(k, _)| *k == i) {
                Some(at) => at.1 = s,
                None => opened.push((i, s)),
            }
        }
    }
    if !opened.is_empty() {
        let ids: Vec<i64> = opened.iter().map(|(i, _)| *i).collect();
        // member -> (channel, doing): the newest channel it was in, here, in the order Python's dict keeps them;
        // and each channel it was in, the latest first
        let mut place: Vec<(i64, Where)> = vec![];
        let mut visits: HashMap<i64, Vec<(i64, Option<String>, f64)>> = HashMap::new();
        let sql = "SELECT cp.member_id, cp.channel_id, cp.doing, cp.seen_at FROM channel_presence cp \
                   JOIN channels ch ON ch.id = cp.channel_id \
                   WHERE cp.member_id = ANY($1) AND cp.seen_at > $2 AND ch.workspace_id = $3 ORDER BY cp.seen_at DESC";
        for p in call.db.query(sql, &[&ids, &(now - SESSION_CHANNEL), &ws]).await? {
            let (m, ch, doing, at): (i64, i64, Option<String>, f64) = (p.get(0), p.get(1), p.get(2), p.get(3));
            if !place.iter().any(|(k, _)| *k == m) {
                place.push((m, Some((ch, doing.clone()))));
            }
            visits.entry(m).or_default().push((ch, doing, at));
        }
        for (i, s) in &opened {
            let Some(ch) = s.channel else { continue };
            if place.iter().any(|(k, _)| k == i) {
                continue;
            }
            let here = call
                .db
                .query_opt("SELECT id FROM channels WHERE id = $1 AND workspace_id = $2", &[&ch, &ws])
                .await?
                .is_some();
            place.push((*i, here.then_some((ch, None))));
        }
        let shown = seen(
            call,
            ws,
            place
                .iter()
                .filter_map(|(_, w)| w.as_ref().map(|w| w.0))
                .chain(visits.values().flatten().map(|v| v.0))
                .collect::<Vec<_>>(),
        )
        .await?;
        let mut found: HashMap<i64, (i64, &'static str)> = HashMap::new();
        let mut channels: HashMap<i64, Vec<i64>> = HashMap::new(); // channel -> the members in it
        for (i, w) in &place {
            if let Some((ch, _)) = w {
                channels.entry(*ch).or_default().push(*i);
            }
        }
        if !channels.is_empty() {
            let cids: Vec<i64> = channels.keys().copied().collect();
            let sql =
                "SELECT id, item_id FROM channels WHERE workspace_id = $1 AND item_id IS NOT NULL AND id = ANY($2)";
            for r in call.db.query(sql, &[&ws, &cids]).await? {
                let (cid, iid): (i64, i64) = (r.get(0), r.get(1));
                // Python keys this by channel, so one of two sessions in an item's channel gets the item, by an
                // order Postgres doesn't promise
                if channels[&cid].len() > 1 {
                    return Err(ApiError::to_python("at work: two sessions in one item's channel"));
                }
                found.insert(channels[&cid][0], (iid, "channel"));
            }
        }
        let left: Vec<i64> = ids.iter().copied().filter(|i| !found.contains_key(i)).collect();
        if !left.is_empty() {
            let sql = "SELECT by_id, item_id FROM item_moves WHERE workspace_id = $1 AND at > $2 AND by_id = ANY($3) \
                       ORDER BY at";
            for r in call.db.query(sql, &[&ws, &(now - SESSION_MOVED), &left]).await? {
                found.insert(r.get(0), (r.get(1), "changed")); // the last it moved wins
            }
        }
        let items = items_out(call, &found).await?;
        for (i, s) in opened {
            let w = place.iter().find(|(k, _)| *k == i).and_then(|(_, w)| w.clone());
            // what it did in the other channels it was in, where the reader can see them
            let recent: Vec<(String, f64)> = visits
                .get(&i)
                .into_iter()
                .flatten()
                .filter(|v| v.1.as_deref().is_some_and(|d| !d.is_empty()) && shown.contains(&v.0))
                .filter(|v| w.as_ref().is_none_or(|w| v.0 != w.0))
                .map(|v| (v.1.clone().unwrap_or_default(), v.2))
                .take(RECENT)
                .collect();
            out.push(Row {
                agent: i,
                machine: s.machine,
                how: "session",
                state: s.state,
                run: None,
                since: s.since,
                active_at: set(s.active_at).or(s.since),
                place: w.filter(|w| shown.contains(&w.0)).map(|(ch, doing)| Place {
                    channel: ch,
                    activity: doing,
                    item: items.get(&i).cloned(),
                    recent,
                }),
            });
        }
    }
    // the latest sign of life first, within working, waiting, idle (Python's two stable sorts)
    out.sort_by_key(|r| std::cmp::Reverse(r.active_at.map(ms)));
    out.sort_by_key(|r| busiest(r.state));
    Ok(out)
}

/// A page of a list Python answers whole, by how many were seen (typed/agents.py `page` with no key): 50 unless
/// given, 1 to 200.
fn page<T>(mut items: Vec<T>, p: &pointman_types::pb::PageRequest) -> Result<(Vec<T>, Option<String>), ApiError> {
    let limit = p.limit.unwrap_or(50).clamp(1, 200) as usize;
    let mut start = 0usize;
    if let Some(after) = &p.after {
        if after.is_empty() || !after.chars().all(|c| c.is_numeric()) {
            return Err(ApiError::bad("page.after: the `next` of the last page"));
        }
        if !after.bytes().all(|b| b.is_ascii_digit()) {
            return Err(ApiError::to_python("at work: page.after in other digits"));
        }
        start = after.parse().unwrap_or(usize::MAX);
    }
    let more = start.saturating_add(limit) < items.len();
    let got: Vec<T> = if start < items.len() { items.drain(start..).take(limit).collect() } else { vec![] };
    Ok((got, more.then(|| (start + limit).to_string())))
}

/// ListAtWork: everyone at work now, busiest first.
pub async fn list_at_work(call: Call, given: Value) -> Result<Value, ApiError> {
    let req: pointman_types::pb::ListAtWorkRequest = call.parse(given)?;
    let mut found = vec![];
    rules(&mut found, "workspace", &req.workspace);
    invalid(found)?;
    let w = call.workspace(&req.workspace).await?;
    let (rows, next) = page(at_work(&call, w.id, None).await?, &req.page)?;
    let rows: Vec<Value> = rows.iter().map(Row::json).collect();
    let held: Vec<(&Value, &str)> = rows.iter().map(|r| (r, "pointman.v1.AtWork")).collect();
    let cards = linked(&call, &w, &held).await?;
    let mut out = json!({"atWork": rows, "linked": cards});
    if let Some(next) = next {
        out["page"] = json!({"next": next});
    }
    call.answer::<pointman_types::pb::ListAtWorkResponse>(out)
}

/// refs.proto's MemberRef rules, at `at`: given, an id or a name, each of its shape, a name never shaped like an id.
pub(crate) fn member_rules(found: &mut Vec<(String, String)>, at: &str, r: Option<&pointman_types::pb::MemberRef>) {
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

/// Each agent's rows at work in workspace `ws` as the caller sees them (v1/agents.py `at_work` with `member_ids`).
pub(crate) async fn of_agents(call: &Call, ws: i64, agents: &[i64]) -> Result<HashMap<i64, Vec<Value>>, ApiError> {
    let mut out = HashMap::new();
    for a in agents {
        out.insert(*a, at_work(call, ws, Some(*a)).await?.iter().map(Row::json).collect());
    }
    Ok(out)
}

/// GetAtWork: one agent at work, its busiest row; 404 once it's stopped.
pub async fn get_at_work(call: Call, given: Value) -> Result<Value, ApiError> {
    let req: pointman_types::pb::GetAtWorkRequest = call.parse(given)?;
    let mut found = vec![];
    rules(&mut found, "workspace", &req.workspace);
    member_rules(&mut found, "agent", req.agent.as_option());
    invalid(found)?;
    let w = call.workspace(&req.workspace).await?;
    // the handle, as typed/agents.py `handle_of` gives it, then the member by it, as v1 `get_at_work` finds it
    let handle = if !req.agent.name.is_empty() {
        req.agent.name.to_lowercase()
    } else {
        let n = decode("mem", "member", &req.agent.id)?;
        let row = call.db.query_opt("SELECT handle FROM members WHERE id = $1", &[&n]).await?;
        row.ok_or_else(|| not_found("agent at work"))?.get(0)
    };
    let handle = handle.trim_start_matches('@').to_lowercase();
    let m = call.db.query_opt("SELECT id FROM members WHERE handle = $1", &[&handle]).await?;
    let rows = match m {
        Some(m) => at_work(&call, w.id, Some(m.get(0))).await?,
        None => vec![],
    };
    let Some(row) = rows.first() else { return Err(not_found("agent at work")) };
    let row = row.json();
    let cards = linked(&call, &w, &[(&row, "pointman.v1.AtWork")]).await?;
    call.answer::<pointman_types::pb::GetAtWorkResponse>(json!({"atWork": row, "linked": cards}))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paged(n: usize, after: Option<&str>, limit: Option<i32>) -> Result<(Vec<usize>, Option<String>), ApiError> {
        let p = pointman_types::pb::PageRequest { after: after.map(String::from), limit, ..Default::default() };
        page((0..n).collect(), &p)
    }

    #[test]
    fn a_page_counts_as_typed_agents_page_does() {
        assert_eq!(paged(3, None, None).unwrap(), (vec![0, 1, 2], None));
        assert_eq!(paged(5, None, Some(2)).unwrap(), (vec![0, 1], Some("2".into())));
        assert_eq!(paged(5, Some("4"), Some(2)).unwrap(), (vec![4], None));
        assert_eq!(paged(5, Some("9"), Some(0)).unwrap(), (vec![], None));
        assert_eq!(paged(5, Some("99999999999999999999999"), None).unwrap(), (vec![], None));
        assert_eq!(paged(5, Some("x"), None).unwrap_err().status, 400);
        assert_eq!(paged(5, Some(""), None).unwrap_err().status, 400);
        assert_eq!(paged(5, Some("١"), None).unwrap_err().code, "to_python");
    }

    #[test]
    fn a_member_ref_breaks_its_rules_as_protovalidate_words_them() {
        let mut found = vec![];
        member_rules(&mut found, "agent", None);
        let r = pointman_types::pb::MemberRef { name: "job_7".into(), ..Default::default() };
        member_rules(&mut found, "agent", Some(&r));
        let r = pointman_types::pb::MemberRef { id: "member_7".into(), ..Default::default() };
        member_rules(&mut found, "agent", Some(&r));
        let r = pointman_types::pb::MemberRef::default();
        member_rules(&mut found, "agent", Some(&r));
        let said: Vec<String> = found.iter().map(|(f, m)| format!("{f}: {m}")).collect();
        assert_eq!(
            said,
            [
                "agent: value is required",
                "agent.name: a name is never shaped like an id",
                "agent.id: does not match regex pattern `^mem_[1-9][0-9]*$`",
                "agent: give its id or its name"
            ]
        );
    }
}
