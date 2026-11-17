//! The telemetry board from core (`GetTelemetry {days, group_by, tz}`), the events behind a panel's points
//! (`ListTelemetryEvents`), and its layout's save (`UpdateTelemetryLayout`). Its own loader: core takes seconds over a
//! month of telemetry, and nothing else waits behind it.
//!
//! A board is kept by its days and grouping and asked for once: a read gives what's kept. It's asked again when the
//! panel reloads (its button, and its minute's tick while it's shown, as Swift's TelemetryView) and after the layout
//! changes. A read core didn't answer says why, and isn't asked again until a reload.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use next_board::pb;
use pointman_client::Client;
use serde_json::{Value, json};

use crate::{Shared, call_as};

/// a panel's events are asked for again when a read finds them this old (who arrived moves slowly)
const EVENTS_FRESH: Duration = Duration::from_secs(300);
/// after core didn't answer for a panel's events, wait this long before asking again
const RETRY: Duration = Duration::from_secs(30);

/// a board's days and grouping
type Key = (i32, String);

/// What the telemetry loader is asked for.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Ask {
    /// the board for these days, grouped so
    Board(i32, String),
    /// a panel's events for the last days
    Events(String, i32),
    /// the layout to save: its panels as (panel, size)
    Layout(Vec<(String, i32)>),
    /// nothing: the loader's own tick
    Tick,
}

#[derive(Default)]
pub(crate) struct Telemetry {
    /// each board as core last sent it
    boards: HashMap<Key, pb::Telemetry>,
    /// kept, but the layout's changed since: a read asks for it again
    stale: HashSet<Key>,
    /// why core didn't answer for a board
    failed: HashMap<Key, String>,
    /// a panel's events, and when they were read
    events: HashMap<(String, i32), (Vec<pb::TelemetryEvent>, Instant)>,
    events_failed: HashMap<(String, i32), Instant>,
    /// asked for and not yet loaded: asking again is once (cleared when its loader comes back from a panic, keep.rs)
    pub(crate) asked: HashSet<Ask>,
    /// goes up when a board, why one failed, or a panel's events may have changed: what the panel watches, so the
    /// rest of the board changing (a post, a read) doesn't make it read again
    version: u64,
}

/// Telemetry's own count of changes (`Board::telemetry_version`).
pub(crate) fn version(shared: &Shared) -> u64 {
    shared.telemetry.lock().unwrap().version
}

/// The board for `days` grouped by `by`: as kept, or asked for, and none yet (`problem` says whether core failed).
pub(crate) fn board(shared: &Shared, days: i32, by: &str) -> Option<pb::Telemetry> {
    let key = (days, by.to_string());
    let mut t = shared.telemetry.lock().unwrap();
    if let Some(b) = t.boards.get(&key).cloned() {
        if t.stale.contains(&key) {
            ask(shared, &mut t, Ask::Board(days, by.to_string()));
        }
        return Some(b);
    }
    if !t.failed.contains_key(&key) {
        ask(shared, &mut t, Ask::Board(days, by.to_string()));
    }
    None
}

/// Why core's last answer for the board for `days` by `by` isn't here (one kept is from an earlier read): core's
/// words, or None when it is, or is on its way.
pub(crate) fn problem(shared: &Shared, days: i32, by: &str) -> Option<String> {
    shared.telemetry.lock().unwrap().failed.get(&(days, by.to_string())).cloned()
}

/// Asks core for the board again: what's kept stays until its answer.
pub(crate) fn reload(shared: &Shared, days: i32, by: &str) {
    let mut t = shared.telemetry.lock().unwrap();
    if t.failed.remove(&(days, by.to_string())).is_some() {
        t.version += 1;
    }
    ask(shared, &mut t, Ask::Board(days, by.to_string()));
}

/// What a refresh asks again: the boards core didn't answer for, and a panel's events.
pub(crate) fn refresh(shared: &Shared) {
    let mut t = shared.telemetry.lock().unwrap();
    t.failed.clear();
    t.events_failed.clear();
    t.version += 1;
}

/// A panel's events for the last `days` days: as kept (asked again when old), or asked for, and none yet.
pub(crate) fn events(shared: &Shared, events: &str, days: i32) -> Option<Vec<pb::TelemetryEvent>> {
    let key = (events.to_string(), days);
    let mut t = shared.telemetry.lock().unwrap();
    let kept = t.events.get(&key).map(|(e, at)| (e.clone(), at.elapsed() >= EVENTS_FRESH));
    if kept.as_ref().is_none_or(|(_, old)| *old) && t.events_failed.get(&key).is_none_or(|at| at.elapsed() >= RETRY) {
        ask(shared, &mut t, Ask::Events(key.0, key.1));
    }
    kept.map(|(e, _)| e)
}

/// Saves the board's layout: shown at once in what's kept (a panel taken off goes, the order is the layout's), then
/// each board is read again for what core makes of it (a panel put on has nothing to draw until then).
pub(crate) fn set_layout(shared: &Shared, panels: Vec<pb::PanelPlace>) {
    let mut t = shared.telemetry.lock().unwrap();
    let keys: Vec<Key> = t.boards.keys().cloned().collect();
    for b in t.boards.values_mut() {
        if !panels.is_empty() {
            let place = |p: &str| panels.iter().position(|l| l.panel == p);
            b.panels.retain(|p| place(&p.panel).is_some());
            b.panels.sort_by_key(|p| place(&p.panel));
            for p in &mut b.panels {
                if let Some(l) = panels.iter().find(|l| l.panel == p.panel) {
                    p.size = l.size;
                }
            }
        }
        b.layout = panels.clone();
    }
    t.stale.extend(keys);
    t.version += 1;
    // (never deduplicated against one on its way: the last layout sent is the one kept)
    let _ = shared.telemetry_asks.lock().unwrap().send(Ask::Layout(panels.iter().map(|p| (p.panel.clone(), p.size.to_i32())).collect()));
    drop(t);
    shared.changed();
}

fn ask(shared: &Shared, t: &mut Telemetry, a: Ask) {
    if t.asked.insert(a.clone()) {
        let _ = shared.telemetry_asks.lock().unwrap().send(a);
    }
}

// ---------------------------------------------------------------- the loader

pub(crate) fn load_loop(shared: &Arc<Shared>, client: &Client, rx: &Receiver<Ask>) {
    loop {
        // (woken now and then to see whether the board's gone: its asks' sender lives as long as the loader does)
        let a = match rx.recv_timeout(Duration::from_secs(1)) {
            Ok(a) => a,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => Ask::Tick,
            Err(_) => return,
        };
        if shared.stopped.load(std::sync::atomic::Ordering::Relaxed) {
            return;
        }
        match a {
            Ask::Tick => continue,
            Ask::Board(days, by) => {
                let key = (days, by.clone());
                // (stale no longer as it's asked: a layout saved while core answers marks it again)
                shared.telemetry.lock().unwrap().stale.remove(&key);
                let got = get(client, days, &by);
                let mut t = shared.telemetry.lock().unwrap();
                t.asked.remove(&Ask::Board(days, by));
                match got {
                    Ok(b) => {
                        t.failed.remove(&key);
                        t.boards.insert(key, b);
                    }
                    Err(why) => {
                        eprintln!("pointman-next: telemetry: {why}");
                        t.failed.insert(key, why);
                    }
                }
            }
            Ask::Events(events, days) => {
                let got = list_events(client, &events, days);
                let mut t = shared.telemetry.lock().unwrap();
                t.asked.remove(&Ask::Events(events.clone(), days));
                match got {
                    Ok(e) => {
                        t.events_failed.remove(&(events.clone(), days));
                        t.events.insert((events, days), (e, Instant::now()));
                    }
                    Err(why) => {
                        eprintln!("pointman-next: telemetry's {events}: {why}");
                        t.events_failed.insert((events, days), Instant::now());
                    }
                }
            }
            Ask::Layout(panels) => {
                let places: Vec<Value> = panels.iter().map(|(p, size)| json!({"panel": p, "size": size})).collect();
                let got = call_as::<pb::UpdateTelemetryLayoutResponse>(client, "UpdateTelemetryLayout", json!({"panels": places}));
                if let Err(e) = got {
                    let why = words(&e);
                    eprintln!("pointman-next: telemetry's layout: {why}");
                    shared.state.lock().unwrap().refused.push(format!("Couldn't save the telemetry layout: {why}"));
                }
                // saved or not, each board is read again: what's shown is core's
                let mut t = shared.telemetry.lock().unwrap();
                let keys: Vec<Key> = t.boards.keys().cloned().collect();
                t.stale.extend(keys);
            }
        }
        shared.telemetry.lock().unwrap().version += 1;
        shared.changed();
    }
}

/// A failed call in core's words (its refusal's message alone), else what went wrong.
fn words(e: &pointman_client::Error) -> String {
    match e {
        pointman_client::Error::Status { message, .. } if !message.trim().is_empty() => message.clone(),
        e => e.to_string(),
    }
}

/// `GetTelemetry {days, group_by, tz}`: the board for those days, the last of them today here.
fn get(client: &Client, days: i32, by: &str) -> Result<pb::Telemetry, String> {
    let req = json!({"days": days, "groupBy": by, "tz": tz_minutes(now())});
    let got: pb::GetTelemetryResponse = call_as(client, "GetTelemetry", req).map_err(|e| words(&e))?;
    got.telemetry.into_option().ok_or_else(|| "core sent no telemetry".to_string())
}

/// `ListTelemetryEvents {events, from_day, to_day, tz}`: the last `days` days' here, today the last.
fn list_events(client: &Client, events: &str, days: i32) -> Result<Vec<pb::TelemetryEvent>, String> {
    let now = now();
    let tz = tz_minutes(now);
    let (from, to) = day_range(now, tz, days);
    // (a google.type.Date: the client sends it in the query as its ISO text, as the Swift apps do)
    let day = |(y, m, d): (i64, i64, i64)| json!({"year": y, "month": m, "day": d});
    let req = json!({"events": events, "fromDay": day(from), "toDay": day(to), "tz": tz});
    let got: pb::ListTelemetryEventsResponse = call_as(client, "ListTelemetryEvents", req).map_err(|e| words(&e))?;
    Ok(got.telemetry_events)
}

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

/// The first and last of `days` days ending today, where the clock is `tz` minutes east of UTC: (year, month, day).
pub(crate) fn day_range(now: i64, tz: i32, days: i32) -> ((i64, i64, i64), (i64, i64, i64)) {
    let local = now + i64::from(tz) * 60;
    let day = |secs: i64| {
        let iso = next_board::iso(secs);
        let n = |a: usize, b: usize| iso[a..b].parse::<i64>().unwrap_or(0);
        (n(0, 4), n(5, 7), n(8, 10))
    };
    (day(local - i64::from(days.max(1) - 1) * 86_400), day(local))
}

/// This Mac's offset from UTC at `secs`, in minutes east (core's `tz`).
fn tz_minutes(secs: i64) -> i32 {
    // SAFETY: localtime_r writes only into the `tm` it's given
    let east = unsafe {
        let t = secs as libc::time_t;
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&t, &mut tm).is_null() { 0 } else { tm.tm_gmtoff as i64 }
    };
    ((east / 60) as i32).clamp(-840, 840)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::LiveBoard;
    use next_board::Board;

    fn wait_for(what: &str, mut ok: impl FnMut() -> bool) {
        let end = Instant::now() + Duration::from_secs(30);
        while !ok() {
            assert!(Instant::now() < end, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn arg(path: &str, key: &str) -> Option<String> {
        let q = path.split_once('?')?.1;
        q.split('&').find_map(|kv| kv.strip_prefix(&format!("{key}="))).map(str::to_string)
    }

    const ME: &str = "/v1/me";
    fn me() -> (u16, Value) {
        (200, json!({"me": {"id": "mem_1", "handle": "james", "workspaces": [{"id": "ws_1"}]}}))
    }

    /// A board of `panels`, its tokens stat the days asked for (so a test sees which answer it has).
    fn telemetry(days: &str, panels: &[&str]) -> Value {
        let panel = |p: &&str| json!({"panel": p, "size": "PANEL_SIZE_SMALL", "chart": {"type": "TYPE_STAT", "title": format!("{p} {days}")}});
        json!({"telemetry": {"days": days.parse::<i32>().unwrap(), "panels": panels.iter().map(panel).collect::<Vec<_>>(),
            "layout": panels.iter().map(|p| json!({"panel": p, "size": "PANEL_SIZE_SMALL"})).collect::<Vec<_>>(),
            "available": [{"panel": "cpu", "title": "CPU", "description": "Each machine's"}]}})
    }

    fn asked(seen: &next_device::stand_in::Seen, method: &str, end: &str) -> Vec<(String, Value)> {
        let seen = seen.lock().unwrap();
        seen.iter().filter(|(m, p, _)| m == method && p.split('?').next().unwrap().ends_with(end)).map(|(_, p, b)| (p.clone(), b.clone())).collect()
    }

    #[test]
    fn the_board_comes_from_core_by_its_days_and_grouping_asked_once_and_again_on_a_reload() {
        let (url, seen) = next_device::stand_in::core(|method, path, _| match (method, path.split('?').next().unwrap()) {
            ("GET", ME) => me(),
            ("GET", r) if r.ends_with("/telemetry") => (200, telemetry(&arg(path, "days").unwrap(), &["tokens", "working_time"])),
            _ => (200, json!({})),
        });
        let mut b = LiveBoard::open(&url, "tok");
        assert_eq!(b.telemetry(7, "agent"), None, "asked for: nothing yet");
        assert_eq!(b.telemetry_problem(7, "agent"), None, "on its way, not failed");
        let v = b.version();
        wait_for("the board", || b.telemetry(7, "agent").is_some());
        assert!(b.version() > v, "the panel draws again");
        let t = b.telemetry(7, "agent").unwrap();
        assert_eq!((t.days, t.panels.len(), t.panels[0].chart.title.as_str()), (7, 2, "tokens 7"));
        assert_eq!(t.available.len(), 1);
        let gets = asked(&seen, "GET", "/telemetry");
        assert_eq!(gets.len(), 1, "asked once, however often it was read: {gets:?}");
        let path = &gets[0].0;
        assert!(path.starts_with("/v1/workspaces/ws_1/telemetry?"), "{path}");
        assert_eq!((arg(path, "days").as_deref(), arg(path, "groupBy").or(arg(path, "group_by")).as_deref()), (Some("7"), Some("agent")), "{path}");
        let tz: i32 = arg(path, "tz").expect("its time zone").parse().unwrap();
        assert_eq!(tz, tz_minutes(now()), "{path}");
        // other days, another grouping: each its own board
        assert_eq!(b.telemetry(1, "agent"), None);
        assert_eq!(b.telemetry(30, "model"), None);
        wait_for("today and the month", || b.telemetry(1, "agent").is_some() && b.telemetry(30, "model").is_some());
        assert_eq!(b.telemetry(1, "agent").unwrap().panels[0].chart.title, "tokens 1");
        assert_eq!(b.telemetry(30, "model").unwrap().days, 30);
        let gets = asked(&seen, "GET", "/telemetry");
        assert_eq!(gets.len(), 3, "{gets:?}");
        assert!(gets.iter().any(|(p, _)| arg(p, "days").as_deref() == Some("30") && p.contains("=model")), "{gets:?}");
        // a reload asks again, and what's kept stays meanwhile
        b.reload_telemetry(7, "agent");
        assert!(b.telemetry(7, "agent").is_some());
        wait_for("the reload", || asked(&seen, "GET", "/telemetry").len() == 4);
    }

    #[test]
    fn a_board_core_refuses_says_why_and_is_asked_again_only_on_a_reload() {
        let ok = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let now_ok = ok.clone();
        let (url, seen) = next_device::stand_in::core(move |method, path, _| match (method, path.split('?').next().unwrap()) {
            ("GET", ME) => me(),
            ("GET", r) if r.ends_with("/telemetry") && !now_ok.load(std::sync::atomic::Ordering::SeqCst) => {
                (500, json!({"error": {"code": "internal", "message": "telemetry is resting"}}))
            }
            ("GET", r) if r.ends_with("/telemetry") => (200, telemetry("7", &["tokens"])),
            _ => (200, json!({})),
        });
        let mut b = LiveBoard::open(&url, "tok");
        assert_eq!(b.telemetry(7, "agent"), None);
        wait_for("core's no", || b.telemetry_problem(7, "agent").is_some());
        assert!(b.telemetry_problem(7, "agent").unwrap().contains("telemetry is resting"), "{:?}", b.telemetry_problem(7, "agent"));
        let n = asked(&seen, "GET", "/telemetry").len();
        for _ in 0..20 {
            assert_eq!(b.telemetry(7, "agent"), None);
        }
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(asked(&seen, "GET", "/telemetry").len(), n, "not asked again and again");
        ok.store(true, std::sync::atomic::Ordering::SeqCst);
        b.reload_telemetry(7, "agent");
        assert_eq!(b.telemetry_problem(7, "agent"), None, "asked again: on its way");
        wait_for("the board after a reload", || b.telemetry(7, "agent").is_some());
        assert_eq!(b.telemetry_problem(7, "agent"), None);
    }

    #[test]
    fn a_changed_layout_shows_at_once_is_saved_in_core_and_the_board_read_again() {
        let layout: Arc<std::sync::Mutex<Vec<String>>> = Arc::new(std::sync::Mutex::new(vec!["tokens".into(), "working_time".into()]));
        let l = layout.clone();
        let (url, seen) = next_device::stand_in::core(move |method, path, body| match (method, path.split('?').next().unwrap()) {
            ("GET", ME) => me(),
            ("GET", r) if r.ends_with("/telemetry") => {
                let l = l.lock().unwrap();
                (200, telemetry("7", &l.iter().map(String::as_str).collect::<Vec<_>>()))
            }
            (_, r) if r.ends_with("/telemetry/layout") => {
                let panels: Vec<String> = body["panels"].as_array().map(|a| a.iter().map(|p| p["panel"].as_str().unwrap().to_string()).collect()).unwrap_or_default();
                *l.lock().unwrap() = panels;
                (200, json!({"telemetryLayout": {"panels": body["panels"]}}))
            }
            _ => (200, json!({})),
        });
        let mut b = LiveBoard::open(&url, "tok");
        b.telemetry(7, "agent");
        wait_for("the board", || b.telemetry(7, "agent").is_some());
        let place = |p: &str| {
            pb::PanelPlace { panel: p.to_string(), size: pb::PanelSize::PANEL_SIZE_SMALL.into(), ..Default::default() }
        };
        // a panel taken off and one put on: off at once, the new one once core has drawn it
        b.set_telemetry_layout(vec![place("working_time"), place("cpu")]);
        let now = b.telemetry(7, "agent").unwrap();
        assert_eq!(now.panels.iter().map(|p| p.panel.as_str()).collect::<Vec<_>>(), vec!["working_time"], "tokens is off at once");
        assert_eq!(now.layout.len(), 2);
        wait_for("core's board for the new layout", || b.telemetry(7, "agent").is_some_and(|t| t.panels.len() == 2));
        let t = b.telemetry(7, "agent").unwrap();
        assert_eq!(t.panels.iter().map(|p| p.panel.as_str()).collect::<Vec<_>>(), vec!["working_time", "cpu"]);
        assert_eq!(*layout.lock().unwrap(), vec!["working_time".to_string(), "cpu".to_string()], "saved in core");
        let saves: Vec<(String, Value)> = seen.lock().unwrap().iter().filter(|(_, p, _)| p.split('?').next().unwrap().ends_with("/telemetry/layout")).map(|(_, p, b)| (p.clone(), b.clone())).collect();
        assert_eq!(saves.len(), 1, "{saves:?}");
        assert!(saves[0].0.starts_with("/v1/workspaces/ws_1/telemetry/layout"), "{saves:?}");
        // a read-only Next changes nothing: not what's shown, not core's
        let mut ro = LiveBoard::open(&url, "tok").with_writes(pointman_client::Writes::None);
        ro.set_telemetry_layout(vec![place("tokens")]);
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(*layout.lock().unwrap(), vec!["working_time".to_string(), "cpu".to_string()], "core's layout is as it was");
        assert!(ro.take_refused().iter().any(|r| r.contains("the telemetry layout")), "and it says so");
    }

    #[test]
    fn a_panels_events_come_from_core_for_the_days_ending_today_here() {
        let (url, seen) = next_device::stand_in::core(|method, path, _| match (method, path.split('?').next().unwrap()) {
            ("GET", ME) => me(),
            ("GET", r) if r.ends_with("/telemetry/events") => {
                (200, json!({"telemetryEvents": [{"at": "2026-11-17T04:00:00Z", "what": "WHAT_SPAWNED", "agent": "dd-posts", "by": "velocity"}]}))
            }
            _ => (200, json!({})),
        });
        let b = LiveBoard::open(&url, "tok");
        assert_eq!(b.telemetry_events("agents", 3), None, "asked for: none yet");
        wait_for("the events", || b.telemetry_events("agents", 3).is_some());
        let e = b.telemetry_events("agents", 3).unwrap();
        assert_eq!((e.len(), e[0].agent.as_str()), (1, "dd-posts"));
        let gets = asked(&seen, "GET", "/telemetry/events");
        assert_eq!(gets.len(), 1, "asked once: {gets:?}");
        let path = &gets[0].0;
        assert!(path.starts_with("/v1/workspaces/ws_1/telemetry/events?"), "{path}");
        assert_eq!(arg(path, "events").as_deref(), Some("agents"), "{path}");
        let now = now();
        let (from, to) = day_range(now, tz_minutes(now), 3);
        let day = |k: &str, snake: &str| {
            let text = arg(path, k).or(arg(path, snake)).unwrap_or_else(|| panic!("{k} in {path}"));
            let n = |a: usize, b: usize| text[a..b].parse::<i64>().unwrap();
            assert_eq!(text.len(), 10, "a day as its ISO text: {path}");
            (n(0, 4), n(5, 7), n(8, 10))
        };
        // (a run across midnight here may be a day on: either day's is right)
        let near = |a: (i64, i64, i64), b: (i64, i64, i64)| a == b || (a.0, a.1) == (b.0, b.1) && (a.2 - b.2).abs() == 1 || a.2 == 1 || b.2 == 1;
        assert!(near(day("fromDay", "from_day"), from) && near(day("toDay", "to_day"), to), "{path} against {from:?} to {to:?}");
    }

    #[test]
    fn days_end_today_where_the_clock_is() {
        // 2026-11-16T20:30:00Z: the 17th in Singapore (+480), still the 16th in New York (-300)
        let at = 1_794_861_000;
        assert_eq!(next_board::iso(at), "2026-11-16T20:30:00Z");
        assert_eq!(day_range(at, 480, 1), ((2026, 11, 17), (2026, 11, 17)));
        assert_eq!(day_range(at, 480, 7), ((2026, 11, 11), (2026, 11, 17)));
        assert_eq!(day_range(at, -300, 30), ((2026, 10, 18), (2026, 11, 16)));
        assert_eq!(day_range(at, 0, 3), ((2026, 11, 14), (2026, 11, 16)));
    }
}
