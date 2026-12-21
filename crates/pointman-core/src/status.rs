//! What's going on in a channel, as GetChannel shows it: who's in it now (board.py `present`) and its status lines
//! (thread_status.py `status`), each as typed/convert.py draws them (`presence_pb`, `status_pb`).

use std::collections::{HashMap, HashSet};

use serde_json::{json, Value};

use crate::error::ApiError;
use crate::{now, stamp, Call};

const PRESENCE_SECONDS: f64 = 120.0; // board.py: an agent's face stays this long after it last did something here
const LIVE_SECONDS: f64 = 600.0; // board.py: seen this recently, a session is using the board now
const OPEN: [&str; 5] = ["busy", "idle", "shell", "open", "waiting"]; // sessions.py OPEN
const QUIET: f64 = 15.0 * 60.0; // thread_status.py: a run with nothing for this long may be stuck
pub(crate) const OFFLINE: f64 = 120.0; // a node not seen for this long is offline
const RECENT: f64 = 48.0 * 3600.0; // promises and waits older than this are left out

/// Python's str.isspace, which counts the separators U+001C to U+001F too.
fn py_space(c: char) -> bool {
    c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c)
}

/// board.py `short_activity`: a run's activity as a face or a status line shows it, its first line (str.splitlines'
/// boundaries) in at most 60 characters, cut at a word.
pub(crate) fn short_activity(text: Option<&str>) -> Option<String> {
    const LIMIT: usize = 60;
    let text = text?;
    if text.is_empty() {
        return Some(String::new());
    }
    let stripped = text.trim_matches(py_space);
    let boundary = |c: char| {
        matches!(
            c,
            '\n' | '\r' | '\u{b}' | '\u{c}' | '\u{1c}' | '\u{1d}' | '\u{1e}' | '\u{85}' | '\u{2028}' | '\u{2029}'
        )
    };
    let first = stripped.split(boundary).next().unwrap_or("");
    let line = first.split(py_space).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ");
    if line.chars().count() <= LIMIT {
        return Some(line);
    }
    let head: String = line.chars().take(LIMIT - 1).collect();
    let cut = match head.rsplit_once(' ') {
        Some((before, _)) => before,
        None => head.as_str(),
    };
    Some(format!("{}…", cut.trim_end_matches([' ', ',', ';', ':', '('])))
}

/// An agent's session and when it was last seen: (session_id, session_status, last_seen).
type Session = (Option<String>, Option<String>, Option<f64>);

/// Who's in a channel now, active first (the newest first), then watching: GetChannel's `present`. Watching agents,
/// whose order Python takes from a set, come by member id.
pub(crate) async fn present(call: &Call, ch: i64) -> Result<Vec<Value>, ApiError> {
    let db = &call.db;
    let now = now();
    // (member, active, doing, working, seen_at), in the order Python's dict keeps them
    let mut out: Vec<(i64, bool, Option<String>, bool, f64)> = vec![];
    let sql = "SELECT r.member_id, r.activity FROM agent_runs r JOIN members m ON m.id = r.member_id \
               WHERE r.channel_id = $1 AND r.status IN ('running', 'cancelling')";
    for r in db.query(sql, &[&ch]).await? {
        let doing = short_activity(r.get(1)).filter(|d| !d.is_empty()).unwrap_or_else(|| "working".into());
        let line = (r.get(0), true, Some(doing), true, now);
        match out.iter_mut().find(|l| l.0 == line.0) {
            Some(l) => *l = line,
            None => out.push(line),
        }
    }
    let sql = "SELECT p.member_id, p.seen_at, p.doing, m.kind FROM channel_presence p \
               JOIN members m ON m.id = p.member_id WHERE p.channel_id = $1 AND p.seen_at > $2 ORDER BY p.seen_at DESC";
    let recent = db.query(sql, &[&ch, &(now - 3600.0)]).await?;
    for r in &recent {
        let (m, seen, kind): (i64, f64, String) = (r.get(0), r.get(1), r.get(3));
        if !out.iter().any(|l| l.0 == m) && kind == "agent" && seen > now - PRESENCE_SECONDS {
            out.push((m, true, short_activity(r.get(2)), false, seen));
        }
    }
    let mut inside: HashSet<i64> = recent.iter().map(|r| r.get(0)).collect();
    let sql = "SELECT member_id FROM channel_members WHERE channel_id = $1 AND left_at IS NULL";
    inside.extend(db.query(sql, &[&ch]).await?.iter().map(|r| r.get::<_, i64>(0)));
    let busy: HashSet<i64> = db
        .query("SELECT member_id FROM agent_runs WHERE status = 'running'", &[])
        .await?
        .iter()
        .map(|r| r.get(0))
        .collect();
    let mut rest: Vec<i64> = inside.into_iter().filter(|m| !out.iter().any(|l| l.0 == *m)).collect();
    rest.sort_unstable();
    let sql = "SELECT id, session_id, session_status, last_seen FROM members WHERE kind = 'agent' AND id = ANY($1)";
    let members: HashMap<i64, Session> =
        db.query(sql, &[&rest]).await?.iter().map(|r| (r.get(0), (r.get(1), r.get(2), r.get(3)))).collect();
    for m in rest {
        let Some((session, status, last_seen)) = members.get(&m) else { continue };
        let open = if session.as_deref().is_some_and(|s| !s.is_empty()) {
            status.as_deref().is_some_and(|s| OPEN.contains(&s))
        } else {
            last_seen.unwrap_or(0.0) > now - LIVE_SECONDS
        };
        if open || busy.contains(&m) {
            out.push((m, false, Some("watching".into()), false, now));
        }
    }
    // sorted as Python sorts them: active first, the newest first; stable, so ties keep their order
    out.sort_by(|a, b| (!a.1).cmp(&!b.1).then(b.4.total_cmp(&a.4)));
    Ok(out
        .into_iter()
        .map(|(m, active, doing, working, seen)| {
            let until = if active { seen } else { now } + PRESENCE_SECONDS;
            let mut p = json!({"member": {"id": format!("mem_{m}")},
                               "state": if active { "STATE_ACTIVE" } else { "STATE_WATCHING" },
                               "working": working, "until": stamp(until)});
            if let Some(d) = doing.filter(|d| !d.is_empty()) {
                p["doing"] = d.into();
            }
            p
        })
        .collect())
}

/// One status line (thread_status.py's dict).
#[derive(Clone)]
struct Line {
    member: i64,
    state: &'static str,
    doing: Option<String>,
    since: f64,
    last_active_at: Option<f64>,
    waiting_on: Vec<i64>,
    expect_by: Option<f64>,
    run: Option<i64>,
    channel: Option<i64>,
    post: Option<i64>, // the post that set a wait or promise
}

/// Lines by member, in the order Python's dict keeps them: a key set again keeps its place.
#[derive(Default)]
struct Lines(Vec<Line>);

impl Lines {
    fn get_mut(&mut self, m: i64) -> Option<&mut Line> {
        self.0.iter_mut().find(|l| l.member == m)
    }
    fn has(&self, m: i64) -> bool {
        self.0.iter().any(|l| l.member == m)
    }
    fn set(&mut self, line: Line) {
        match self.get_mut(line.member) {
            Some(l) => *l = line,
            None => self.0.push(line),
        }
    }
    fn set_default(&mut self, line: Line) {
        if !self.has(line.member) {
            self.0.push(line);
        }
    }
}

/// thread_status.py `_run_line`: a run's line, quiet once it's done nothing for QUIET.
fn run_line(r: &tokio_postgres::Row, now: f64) -> Line {
    let (id, member, channel, started): (i64, i64, i64, f64) = (r.get(0), r.get(1), r.get(2), r.get(3));
    let last = r.get::<_, Option<f64>>(5).filter(|t| *t != 0.0).unwrap_or(started);
    let quiet = now - last >= QUIET;
    Line {
        member,
        state: if quiet { "quiet" } else { "working" },
        doing: short_activity(r.get(4)),
        since: if quiet { last } else { started },
        last_active_at: Some(last),
        waiting_on: vec![],
        expect_by: None,
        run: Some(id),
        channel: Some(channel),
        post: None,
    }
}

/// Ids in their first order, once each (dict.fromkeys).
fn once(ids: impl IntoIterator<Item = i64>) -> Vec<i64> {
    let mut out: Vec<i64> = vec![];
    for i in ids {
        if !out.contains(&i) {
            out.push(i);
        }
    }
    out
}

const RUN: &str = "r.id, r.member_id, r.channel_id, r.started_at, r.activity, r.activity_at";

/// thread_status.py `_item_people`: an open item's channel shows its owner and doers at work elsewhere (their newest
/// run), or waiting on helpers they spawned, and those helpers.
async fn item_people(call: &Call, ch: i64, lines: &mut Lines, now: f64) -> Result<(), ApiError> {
    let db = &call.db;
    let sql = "SELECT id, owner_id FROM items WHERE channel_id = $1 AND category NOT IN ('done', 'dropped') LIMIT 1";
    let Some(item) = db.query_opt(sql, &[&ch]).await? else { return Ok(()) };
    let (item, owner): (i64, Option<i64>) = (item.get(0), item.get(1));
    let sql = "SELECT member_id FROM item_people WHERE item_id = $1 AND role = 'doer'";
    let mut people = vec![owner];
    people.extend(db.query(sql, &[&item]).await?.iter().map(|r| Some(r.get::<_, i64>(0))));
    let sql = format!(
        "SELECT {RUN} FROM agent_runs r WHERE r.status IN ('running', 'cancelling') \
         AND (r.member_id IN (SELECT member_id FROM item_people WHERE item_id = $1 AND role = 'doer') \
              OR r.member_id = $2 OR r.id IN (SELECT run_id FROM item_runs WHERE item_id = $1)) ORDER BY r.id"
    );
    let mut runs: Vec<(i64, tokio_postgres::Row)> = vec![];
    for r in db.query(&sql, &[&item, &owner]).await? {
        let m: i64 = r.get(1);
        match runs.iter_mut().find(|(k, _)| *k == m) {
            Some(slot) => slot.1 = r,
            None => runs.push((m, r)),
        }
    }
    for (_, r) in &runs {
        lines.set_default(run_line(r, now));
    }
    let idle = once(people.into_iter().flatten().filter(|p| *p != 0 && !lines.has(*p)));
    if idle.is_empty() {
        return Ok(());
    }
    let sql = format!(
        "SELECT {RUN}, m.spawned_by FROM agent_runs r JOIN members m ON m.id = r.member_id \
         WHERE m.spawned_by = ANY($1) AND r.status IN ('running', 'cancelling') ORDER BY r.id"
    );
    let helpers = db.query(&sql, &[&idle]).await?;
    for aid in idle {
        let mine: Vec<&tokio_postgres::Row> = helpers.iter().filter(|h| h.get::<_, i64>(6) == aid).collect();
        let Some(first) = mine.first() else { continue };
        for h in &mine {
            lines.set_default(run_line(h, now));
        }
        let since = mine.iter().map(|h| h.get::<_, f64>(3)).fold(f64::INFINITY, f64::min);
        let sql = "SELECT MAX(id) FROM messages WHERE channel_id = $1 AND author_id = $2 AND deleted = 0";
        let post: Option<i64> = db.query_one(sql, &[&first.get::<_, i64>(2), &aid]).await?.get(0);
        lines.set(Line {
            member: aid,
            state: "waiting",
            doing: None,
            since,
            last_active_at: None,
            waiting_on: once(mine.iter().map(|h| h.get::<_, i64>(1))),
            expect_by: None,
            run: None,
            channel: Some(first.get(2)),
            post,
        });
    }
    Ok(())
}

/// A post's meta as Python reads it (db.loads): `{}` when it isn't an object.
fn meta(text: Option<String>) -> serde_json::Map<String, Value> {
    match text.and_then(|t| serde_json::from_str::<Value>(&t).ok()) {
        Some(Value::Object(o)) => o,
        _ => serde_json::Map::new(),
    }
}

/// A time a meta keeps (`expect_by`): a number, or none; anything else is Python's to answer.
fn meta_time(v: Option<&Value>) -> Result<Option<f64>, ApiError> {
    match v {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(n)) if n.as_f64().is_some_and(|t| t.is_finite()) => Ok(n.as_f64()),
        Some(_) => Err(ApiError::to_python("channel status: an expect_by that isn't a number")),
    }
}

/// A channel's status lines, most urgent first: GetChannel's `status` (thread_status.py `status`, then
/// conversations.py `status_out`, which keeps only the members and waits it can name).
pub(crate) async fn status(call: &Call, ch: i64) -> Result<Vec<Value>, ApiError> {
    let db = &call.db;
    let now = now();
    let mut lines = Lines::default();
    let sql = format!(
        "SELECT {RUN} FROM agent_runs r WHERE r.channel_id = $1 AND r.status IN ('running', 'cancelling') ORDER BY r.id"
    );
    for r in db.query(&sql, &[&ch]).await? {
        lines.set(run_line(&r, now));
    }
    let running: HashSet<i64> = lines.0.iter().map(|l| l.member).collect();
    // who each agent spawned that has a run going here
    let mut spawned: HashMap<i64, Vec<i64>> = HashMap::new();
    let sql = "SELECT DISTINCT m.spawned_by, r.member_id FROM agent_runs r JOIN members m ON m.id = r.member_id \
               WHERE r.channel_id = $1 AND r.status IN ('running', 'cancelling') AND m.spawned_by IS NOT NULL";
    for r in db.query(sql, &[&ch]).await? {
        spawned.entry(r.get(0)).or_default().push(r.get(1));
    }
    let sql =
        "SELECT author_id, MAX(created_at) FROM messages WHERE channel_id = $1 AND deleted = 0 GROUP BY author_id";
    let latest: HashMap<i64, f64> = db.query(sql, &[&ch]).await?.iter().map(|r| (r.get(0), r.get(1))).collect();
    let sql = "SELECT m.id, m.author_id, m.created_at, m.meta FROM messages m JOIN members a ON a.id = m.author_id \
               WHERE m.id IN (SELECT MAX(id) FROM messages WHERE channel_id = $1 AND deleted = 0 GROUP BY author_id) \
               AND a.kind = 'agent' AND m.created_at > $2";
    for p in db.query(sql, &[&ch, &(now - RECENT)]).await? {
        let (aid, at): (i64, f64) = (p.get(1), p.get(2));
        let meta = meta(p.get(3));
        let expect_by = meta_time(meta.get("expect_by"))?;
        if running.contains(&aid) {
            if let Some(l) = lines.get_mut(aid) {
                l.expect_by = expect_by;
            }
            continue;
        }
        let waiting: Vec<i64> = match meta.get("waiting_on") {
            None | Some(Value::Null) => vec![],
            Some(Value::Array(a)) if a.iter().all(|w| w.as_i64().is_some()) => {
                a.iter().filter_map(Value::as_i64).filter(|w| latest.get(w).copied().unwrap_or(0.0) <= at).collect()
            }
            Some(Value::Array(a)) if a.is_empty() => vec![],
            Some(_) => return Err(ApiError::to_python("channel status: a waiting_on that isn't member ids")),
        };
        let helpers = spawned.get(&aid).cloned().unwrap_or_default();
        let line = Line {
            member: aid,
            state: "waiting",
            doing: None,
            since: at,
            last_active_at: Some(at),
            waiting_on: once(waiting.into_iter().chain(helpers.iter().copied())),
            expect_by,
            run: None,
            channel: Some(ch),
            post: Some(p.get(0)),
        };
        match expect_by {
            Some(by) if by != 0.0 && now > by && helpers.is_empty() => {
                lines.set(Line { state: "overdue", since: by, ..line })
            }
            _ if !line.waiting_on.is_empty() => lines.set(line),
            _ => {}
        }
    }
    item_people(call, ch, &mut lines, now).await?;
    if lines.0.is_empty() {
        return Ok(vec![]);
    }
    // offline: its machine's node not seen for OFFLINE
    let ids: Vec<i64> = lines.0.iter().map(|l| l.member).collect();
    let sql = "SELECT id, (SELECT name FROM machines WHERE id = COALESCE(wake_machine_id, spawned_machine_id, \
               machine_id)) FROM members WHERE id = ANY($1)";
    let machine: HashMap<i64, Option<String>> =
        db.query(sql, &[&ids]).await?.iter().map(|r| (r.get(0), r.get(1))).collect();
    let names: Vec<String> = machine.values().flatten().cloned().collect();
    let sql = "SELECT name, last_seen FROM agents WHERE name = ANY($1)";
    let mut seen: HashMap<String, f64> = HashMap::new();
    for r in db.query(sql, &[&names]).await? {
        let Some(t) = r.get::<_, Option<f64>>(1) else {
            return Err(ApiError::to_python("channel status: a node never seen"));
        };
        seen.insert(r.get(0), t);
    }
    for l in &mut lines.0 {
        if let Some(t) = machine.get(&l.member).cloned().flatten().and_then(|m| seen.get(&m).copied()) {
            if now - t > OFFLINE {
                l.state = "offline";
                l.since = t;
            }
        }
    }
    let order = |s: &str| ["offline", "overdue", "quiet", "waiting", "working"].iter().position(|o| *o == s);
    lines.0.sort_by(|a, b| order(a.state).cmp(&order(b.state)).then(a.since.total_cmp(&b.since)));
    // status_out: only the members core has, and only the waits it can name
    let mut named: Vec<i64> =
        lines.0.iter().flat_map(|l| std::iter::once(l.member).chain(l.waiting_on.clone())).collect();
    named.sort_unstable();
    named.dedup();
    let sql = "SELECT id FROM members WHERE id = ANY($1)";
    let known: HashSet<i64> = db.query(sql, &[&named]).await?.iter().map(|r| r.get(0)).collect();
    Ok(lines
        .0
        .into_iter()
        .filter(|l| known.contains(&l.member))
        .map(|l| {
            let mut o = json!({"member": {"id": format!("mem_{}", l.member)},
                               "state": format!("STATE_{}", l.state.to_uppercase()), "since": stamp(l.since),
                               "waitingOn": l.waiting_on.iter().filter(|w| known.contains(w))
                                   .map(|w| json!({"id": format!("mem_{w}")})).collect::<Vec<_>>()});
            if let Some(d) = l.doing.filter(|d| !d.is_empty()) {
                o["doing"] = d.into();
            }
            if let Some(t) = l.last_active_at.filter(|t| *t != 0.0) {
                o["lastActiveAt"] = stamp(t).into();
            }
            if let Some(t) = l.expect_by.filter(|t| *t != 0.0) {
                o["expectBy"] = stamp(t).into();
            }
            if let Some(r) = l.run {
                o["run"] = json!({"id": format!("run_{r}")});
            }
            if let Some(c) = l.channel.filter(|c| *c != ch) {
                o["channel"] = json!({"id": format!("ch_{c}")});
            }
            if let Some(p) = l.post {
                o["post"] = json!({"id": format!("post_{p}")});
            }
            o
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::short_activity;

    #[test]
    fn a_short_activity_is_its_first_line_cut_at_a_word_as_pythons_is() {
        assert_eq!(short_activity(None), None);
        assert_eq!(short_activity(Some("")).as_deref(), Some(""));
        assert_eq!(short_activity(Some("  \n ")).as_deref(), Some(""));
        assert_eq!(short_activity(Some("  Reading   files\nthen more")).as_deref(), Some("Reading files"));
        assert_eq!(short_activity(Some("a\u{2028}b")).as_deref(), Some("a"));
        let long = "Building the Rust core, then running every test in the suite, then: (more)";
        assert_eq!(
            short_activity(Some(long)).as_deref(),
            Some("Building the Rust core, then running every test in the…")
        );
        let word = "x".repeat(70);
        assert_eq!(short_activity(Some(&word)), Some(format!("{}…", "x".repeat(59))));
    }
}
