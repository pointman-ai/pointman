//! A thread's trace from core (`GetTrace`): its newest day of agent work first, the days before it a page at a time as
//! a view is scrolled up to them, and the newest page asked again while core streams the thread's runs' events. The
//! stream's `traces_held` names the threads shown lately, so core sends their run events here and nowhere else. Its own
//! loader, so a big trace never holds up posts.
//!
//! A page is `GetTrace {thread, since, until}`: the day before the oldest work shown (`until` a millisecond before it).
//! A day with no work looks further back, a week, a month, then all of it, so a gap of idle days isn't the end; only
//! when all of it has none is it the end. The newest page, asked again, starts where it first did (`since` its first
//! `started`), so a trace live for more than a day doesn't drop the hours between it and the pages under it.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use next_board::{TracePage, pb};
use pointman_client::Client;
use serde_json::{Value, json};

use crate::{Shared, call};

/// the threads core is asked to stream run events for: the last ones shown (core takes at most 50)
pub(crate) const HELD: usize = 8;
const DAY_MS: i64 = 86_400_000;
/// how far back a page looks, in days, while what it finds is empty: a day, a week, a month, then all of it (None)
const REACH: [Option<i64>; 4] = [Some(1), Some(7), Some(30), None];
/// the newest page is asked again at most this often while its runs stream
pub(crate) const GAP: Duration = Duration::from_secs(1);
/// after core didn't answer, wait this long before asking for the same again
const RETRY: Duration = Duration::from_secs(5);

/// What the trace loader is asked for.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Ask {
    /// a thread's newest page
    Newest(String),
    /// the page of a thread's work before then (unix ms)
    Before(String, i64),
}

#[derive(Default)]
pub(crate) struct Traces {
    /// a thread's newest page as core last sent it; None: agents haven't worked in it
    newest: HashMap<String, Option<pb::WaterfallView>>,
    /// where a thread's newest page first started (unix ms): it's asked again from there
    anchor: HashMap<String, i64>,
    /// the page before then; None: nothing older
    before: HashMap<(String, i64), Option<pb::WaterfallView>>,
    /// the threads named in the stream's `traces_held`, the last shown last
    held: Vec<String>,
    /// asked for and not yet loaded: asking again is once (cleared when its loader comes back from a panic, keep.rs)
    pub(crate) asked: HashSet<Ask>,
    /// when each thread's newest page was last asked of core
    last: HashMap<String, Instant>,
    /// when core last failed to answer each ask
    failed: HashMap<Ask, Instant>,
}

/// The frame that names the threads core streams run events for (stream.proto's TracesHeldFrame).
pub(crate) fn held_frame(threads: &[String]) -> Value {
    json!({"tracesHeld": {"channels": threads.iter().map(|t| json!({"id": t})).collect::<Vec<_>>()}})
}

/// A thread's newest page: as loaded (None: no agent work in it), or asked for, and none yet.
pub(crate) fn newest(shared: &Shared, thread: &str) -> Option<pb::WaterfallView> {
    hold(shared, thread);
    let mut t = shared.traces.lock().unwrap();
    if let Some(v) = t.newest.get(thread) {
        return v.clone();
    }
    ask(shared, &mut t, Ask::Newest(thread.to_string()));
    None
}

/// The page of a thread's work before `until_ms`: as loaded, or asked for (Loading).
pub(crate) fn before(shared: &Shared, thread: &str, until_ms: i64) -> TracePage {
    let mut t = shared.traces.lock().unwrap();
    match t.before.get(&(thread.to_string(), until_ms)) {
        Some(Some(v)) => TracePage::Page(v.clone()),
        Some(None) => TracePage::End,
        None => {
            let a = Ask::Before(thread.to_string(), until_ms);
            if t.failed.get(&a).is_some_and(|at| at.elapsed() < RETRY) {
                // core didn't answer just now: stop asking until it might
                return TracePage::End;
            }
            ask(shared, &mut t, a);
            TracePage::Loading
        }
    }
}

/// Core says a run did more (its events, or it started or ended): in `thread`, or one it didn't say (every held one).
/// A held thread whose newest page is here has it asked again.
pub(crate) fn heard(shared: &Shared, thread: Option<&str>) {
    let mut t = shared.traces.lock().unwrap();
    let held: Vec<String> =
        t.held.iter().filter(|h| thread.is_none_or(|x| x == h.as_str()) && t.newest.contains_key(h.as_str())).cloned().collect();
    for h in held {
        ask(shared, &mut t, Ask::Newest(h));
    }
}

/// The stream reconnected: core forgot what was held, and run events may have been missed meanwhile.
pub(crate) fn rehold(shared: &Shared) {
    let held = shared.traces.lock().unwrap().held.clone();
    if !held.is_empty() {
        shared.up.send(&held_frame(&held));
        heard(shared, None);
    }
}

/// What a refresh asks again: the pages core didn't answer.
pub(crate) fn refresh(shared: &Shared) {
    shared.traces.lock().unwrap().failed.clear();
}

/// Names `thread` in the stream's `traces_held` if it isn't already: the last shown, the oldest let go past HELD.
fn hold(shared: &Shared, thread: &str) {
    let mut t = shared.traces.lock().unwrap();
    if t.held.iter().any(|h| h == thread) {
        return;
    }
    t.held.push(thread.to_string());
    if t.held.len() > HELD {
        let n = t.held.len() - HELD;
        t.held.drain(..n);
    }
    let frame = held_frame(&t.held);
    drop(t);
    shared.up.send(&frame);
}

fn ask(shared: &Shared, t: &mut Traces, a: Ask) {
    if let Ask::Newest(_) = &a
        && t.failed.get(&a).is_some_and(|at| at.elapsed() < RETRY)
    {
        return;
    }
    if t.asked.insert(a.clone()) {
        let _ = shared.trace_asks.lock().unwrap().send(a);
    }
}

// ---------------------------------------------------------------- the loader

pub(crate) fn load_loop(shared: &Arc<Shared>, client: &Client, rx: &Receiver<Ask>) {
    loop {
        // (woken now and then to see whether the board's gone: its asks' sender lives as long as the loader does)
        let a = match rx.recv_timeout(Duration::from_secs(1)) {
            Ok(a) => a,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => Ask::Newest(String::new()),
            Err(_) => return,
        };
        if shared.stopped.load(std::sync::atomic::Ordering::Relaxed) {
            return;
        }
        crate::drafts::sweep(shared);
        if matches!(&a, Ask::Newest(t) if t.is_empty()) {
            continue;
        }
        if let Ask::Newest(thread) = &a {
            // a live trace's events come many a second: its page at most once a GAP
            let wait = shared.traces.lock().unwrap().last.get(thread).map(|at| GAP.saturating_sub(at.elapsed()));
            if let Some(wait) = wait.filter(|w| !w.is_zero()) {
                std::thread::sleep(wait);
            }
            shared.traces.lock().unwrap().last.insert(thread.clone(), Instant::now());
        }
        let got = match &a {
            Ask::Newest(thread) => {
                let since = shared.traces.lock().unwrap().anchor.get(thread).copied();
                get(client, thread, since, None)
            }
            Ask::Before(thread, until) => page_before(client, thread, *until),
        };
        let mut t = shared.traces.lock().unwrap();
        t.asked.remove(&a);
        match (got, a) {
            (Ok(v), Ask::Newest(thread)) => {
                if let Some(started) = v.as_ref().and_then(started_ms) {
                    t.anchor.entry(thread.clone()).or_insert(started);
                }
                t.failed.remove(&Ask::Newest(thread.clone()));
                t.newest.insert(thread, v);
            }
            (Ok(v), Ask::Before(thread, until)) => {
                t.before.insert((thread, until), v);
            }
            (Err(e), a) => {
                eprintln!("pointman-next: a trace: {e}");
                t.failed.insert(a, Instant::now());
            }
        }
        drop(t);
        shared.changed();
    }
}

/// The page before `until` (unix ms): the day before it, or further back while that's empty; None: nothing older.
fn page_before(client: &Client, thread: &str, until: i64) -> Result<Option<pb::WaterfallView>, String> {
    for days in REACH {
        let since = days.map_or(0, |d| until - d * DAY_MS);
        if let Some(v) = get(client, thread, Some(since), Some(until - 1))? {
            return Ok(Some(v));
        }
    }
    Ok(None)
}

/// `GetTrace {thread, since, until}`: the thread's work then; None when there's none.
fn get(client: &Client, thread: &str, since: Option<i64>, until: Option<i64>) -> Result<Option<pb::WaterfallView>, String> {
    let mut req = json!({"channel": {"id": thread}});
    if let Some(s) = since {
        req["since"] = json!(stamp(s));
    }
    if let Some(u) = until {
        req["until"] = json!(stamp(u));
    }
    let got: pb::GetTraceResponse = call(client, "GetTrace", req)?;
    Ok(got.trace.into_option().and_then(|t| t.view.into_option()).filter(|v| !v.spans.is_empty()))
}

/// when a page starts, in unix ms
pub(crate) fn started_ms(v: &pb::WaterfallView) -> Option<i64> {
    v.started.as_option().map(|t| t.seconds * 1000 + i64::from(t.nanos) / 1_000_000)
}

/// unix ms as RFC 3339 with its milliseconds (`2026-11-07T12:00:00.000Z`), as a query's timestamp
pub(crate) fn stamp(ms: i64) -> String {
    let secs = next_board::iso(ms.div_euclid(1000));
    format!("{}.{:03}Z", secs.trim_end_matches('Z'), ms.rem_euclid(1000))
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;
    use crate::LiveBoard;
    use next_board::Board;

    const THREAD: &str = "ch_47";
    /// the newest day's first work: 2026-11-06T10:00:00Z
    const D0: i64 = 1_793_959_200_000;
    const HOUR: i64 = 3_600_000;

    fn wait_for(what: &str, mut ok: impl FnMut() -> bool) {
        let end = Instant::now() + Duration::from_secs(30);
        while !ok() {
            assert!(Instant::now() < end, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// a query's value, decoded (`since=2026-11-06T10%3A00%3A00.000Z`)
    fn arg(path: &str, key: &str) -> Option<String> {
        let q = path.split_once('?')?.1;
        q.split('&').find_map(|kv| kv.strip_prefix(&format!("{key}="))).map(|v| v.replace("%3A", ":").replace("%3a", ":"))
    }

    /// RFC 3339 as stamp() writes it (`2026-11-06T10:00:00.000Z`), back to unix ms
    fn ms_of(text: &str) -> i64 {
        let n = |a: usize, b: usize| text[a..b].parse::<i64>().unwrap();
        let (y, m, d) = (n(0, 4), n(5, 7), n(8, 10));
        // days from the civil date (Howard Hinnant's algorithm, as next_board::iso's other way)
        let y = if m <= 2 { y - 1 } else { y };
        let era = y.div_euclid(400);
        let yoe = y - era * 400;
        let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
        let days = era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468;
        let ms = text.get(20..23).map_or(0, |f| f.parse::<i64>().unwrap());
        ((days * 24 + n(11, 13)) * 60 + n(14, 16)) * 60_000 + n(17, 19) * 1000 + ms
    }

    #[test]
    fn a_stamp_is_rfc_3339_to_the_millisecond() {
        assert_eq!(stamp(D0), "2026-11-06T10:00:00.000Z");
        assert_eq!(stamp(D0 - 1), "2026-11-06T09:59:59.999Z");
        assert_eq!(stamp(0), "1970-01-01T00:00:00.000Z");
        for ms in [0, D0, D0 - 1, D0 - 400 * 24 * HOUR + 7] {
            assert_eq!(ms_of(&stamp(ms)), ms);
        }
    }

    /// A waterfall of an agent's runs, one a start (unix ms), counted from the first.
    fn view(starts: &[i64]) -> Value {
        let first = *starts.iter().min().unwrap();
        let spans: Vec<Value> = std::iter::once(json!({"id": "agent:vel29-term2", "kind": "KIND_AGENT", "name": "vel29-term2", "startMs": "0", "endMs": "1000"}))
            .chain(starts.iter().map(|s| {
                json!({"id": format!("run_{s}"), "parent": "agent:vel29-term2", "kind": "KIND_RUN", "name": "Run", "startMs": (s - first).to_string(), "endMs": (s - first + 1000).to_string()})
            }))
            .collect();
        json!({"trace": {"view": {"title": "VEL-47", "state": "STATE_DONE", "started": stamp(first), "spans": spans}}})
    }

    fn traces_asked(seen: &next_device::stand_in::Seen) -> Vec<String> {
        seen.lock().unwrap().iter().filter(|(m, p, _)| m == "GET" && p.split('?').next().unwrap().ends_with("/trace")).map(|(_, p, _)| p.clone()).collect()
    }

    #[test]
    fn a_threads_trace_comes_from_core_its_newest_day_first_and_core_is_told_to_stream_its_runs_here() {
        let (url, seen) = next_device::stand_in::core(|method, path, _| match (method, path.split('?').next().unwrap()) {
            ("GET", "/v1/me") => (200, json!({"me": {"id": "mem_1", "handle": "james", "workspaces": [{"id": "ws_1"}]}})),
            ("GET", r) if r.ends_with("/trace") => (200, view(&[D0, D0 + HOUR])),
            _ => (200, json!({})),
        });
        let b = LiveBoard::open(&url, "tok");
        assert_eq!(b.trace(THREAD), None, "asked for: nothing yet");
        wait_for("the newest page", || b.trace(THREAD).is_some());
        let v = b.trace(THREAD).unwrap();
        assert_eq!((v.title.as_str(), v.spans.len()), ("VEL-47", 3));
        assert_eq!(started_ms(&v), Some(D0));
        let asked = traces_asked(&seen);
        assert_eq!(asked.len(), 1, "asked once, however often it was read: {asked:?}");
        assert_eq!(arg(&asked[0], "channel").as_deref(), Some(THREAD), "{asked:?}");
        assert_eq!(arg(&asked[0], "since"), None, "the newest: core's last day of work");
        // core streams this thread's run events here: the frame is stream.proto's, as its fixture has it
        assert_eq!(b.shared.traces.lock().unwrap().held, vec![THREAD.to_string()]);
        let fixture: Value = serde_json::from_str(include_str!("../../../../proto/fixtures/stream/traces_held.json")).unwrap();
        let mut typed = fixture["frames"][0]["typed"].clone();
        typed["tracesHeld"].as_object_mut().unwrap().remove("runs");
        assert_eq!(held_frame(&["ch_23172".into(), "ch_649".into()]), typed);
    }

    #[test]
    fn only_the_last_threads_shown_are_held() {
        let b = LiveBoard::open("http://127.0.0.1:9", "tok");
        for i in 0..(HELD + 3) {
            b.trace(&format!("ch_{i}"));
        }
        b.trace("ch_5"); // shown again: already held
        let held = b.shared.traces.lock().unwrap().held.clone();
        assert_eq!(held.len(), HELD);
        assert_eq!(held.first().map(String::as_str), Some("ch_3"));
        assert_eq!(held.last().map(String::as_str), Some(&*format!("ch_{}", HELD + 2)));
    }

    #[test]
    fn older_days_come_a_page_at_a_time_looking_past_idle_days_until_core_has_none() {
        // work on the newest day, the day before it, then nothing for four days before that
        let work = [D0, D0 + HOUR, D0 - 20 * HOUR, D0 - 22 * HOUR, D0 - 5 * 24 * HOUR];
        let (url, seen) = next_device::stand_in::core(move |method, path, _| match (method, path.split('?').next().unwrap()) {
            ("GET", "/v1/me") => (200, json!({"me": {"id": "mem_1", "handle": "james", "workspaces": [{"id": "ws_1"}]}})),
            ("GET", r) if r.ends_with("/trace") => {
                let since = arg(path, "since").map(|s| ms_of(&s)).unwrap_or(D0);
                let until = arg(path, "until").map(|s| ms_of(&s)).unwrap_or(i64::MAX);
                let starts: Vec<i64> = work.iter().copied().filter(|s| *s >= since && *s <= until).collect();
                if starts.is_empty() { (200, json!({"trace": {"view": {"title": "VEL-47", "spans": []}}})) } else { (200, view(&starts)) }
            }
            _ => (200, json!({})),
        });
        let b = LiveBoard::open(&url, "tok");
        b.trace(THREAD);
        wait_for("the newest page", || b.trace(THREAD).is_some());
        let page = |until: i64| {
            wait_for("a page", || b.trace_before(THREAD, until) != TracePage::Loading);
            b.trace_before(THREAD, until)
        };
        // the day before
        let TracePage::Page(day1) = page(D0) else { panic!("a page") };
        assert_eq!(started_ms(&day1), Some(D0 - 22 * HOUR));
        assert_eq!(day1.spans.len(), 3);
        let asked = traces_asked(&seen);
        let last = asked.last().unwrap();
        assert_eq!(arg(last, "since").as_deref(), Some(&*stamp(D0 - 24 * HOUR)), "{last}");
        assert_eq!(arg(last, "until").as_deref(), Some(&*stamp(D0 - 1)), "a millisecond before what's shown: {last}");
        // the day before that is idle: a week back finds the work under it
        let n = traces_asked(&seen).len();
        let TracePage::Page(day5) = page(D0 - 22 * HOUR) else { panic!("a page past the idle days") };
        assert_eq!(started_ms(&day5), Some(D0 - 5 * 24 * HOUR));
        let reach: Vec<i64> = traces_asked(&seen)[n..].iter().map(|p| ms_of(&arg(p, "since").unwrap())).collect();
        assert_eq!(reach, vec![D0 - 22 * HOUR - 24 * HOUR, D0 - 22 * HOUR - 7 * 24 * HOUR]);
        // nothing older at all: the end, after asking for all of it
        let n = traces_asked(&seen).len();
        assert_eq!(page(D0 - 5 * 24 * HOUR), TracePage::End);
        let reach: Vec<String> = traces_asked(&seen)[n..].iter().map(|p| arg(p, "since").unwrap()).collect();
        assert_eq!(reach.len(), 4, "a day, a week, a month, all: {reach:?}");
        assert_eq!(reach[3], "1970-01-01T00:00:00.000Z");
        // asked again: from what's kept
        let n = traces_asked(&seen).len();
        assert!(matches!(b.trace_before(THREAD, D0), TracePage::Page(_)));
        assert_eq!(traces_asked(&seen).len(), n);
    }

    #[test]
    fn a_held_threads_runs_streaming_bring_its_newest_page_again_at_most_once_a_second() {
        let calls = Arc::new(AtomicUsize::new(0));
        let n = calls.clone();
        let (url, seen) = next_device::stand_in::core(move |method, path, _| match (method, path.split('?').next().unwrap()) {
            ("GET", "/v1/me") => (200, json!({"me": {"id": "mem_1", "handle": "james", "workspaces": [{"id": "ws_1"}]}})),
            ("GET", r) if r.ends_with("/trace") => {
                // a run that grows: one more call each time it's asked
                let k = n.fetch_add(1, Ordering::SeqCst) as i64;
                (200, view(&(0..=k).map(|i| D0 + i * 1000).collect::<Vec<_>>()))
            }
            _ => (200, json!({})),
        });
        let b = LiveBoard::open(&url, "tok");
        b.trace(THREAD);
        wait_for("the newest page", || b.trace(THREAD).is_some());
        let first = Instant::now();
        assert_eq!(b.trace(THREAD).unwrap().spans.len(), 2);
        let event = |v: Value| serde_json::from_value::<pb::Event>(v).unwrap();
        // another thread's run: not held, nothing asked
        crate::apply(&b.shared, event(json!({"channel": {"id": "ch_9"}, "runEvents": {"run": {"id": "run_9"}}})));
        // its run's events, many at once
        let v = b.version();
        for _ in 0..10 {
            crate::apply(&b.shared, event(json!({"channel": {"id": THREAD}, "runEvents": {"run": {"id": "run_1"}}})));
        }
        wait_for("the page again", || b.trace(THREAD).unwrap().spans.len() == 3);
        assert!(first.elapsed() >= Duration::from_millis(700), "not before a second's gone: {:?}", first.elapsed());
        assert!(b.version() > v, "the view draws again");
        std::thread::sleep(Duration::from_millis(300));
        let asked = traces_asked(&seen);
        assert_eq!(asked.len(), 2, "ten events, one ask: {asked:?}");
        assert_eq!(arg(&asked[1], "since").as_deref(), Some(&*stamp(D0)), "from where it first started: {asked:?}");
        // a run of the thread ending says so too, by its run's thread
        crate::apply(&b.shared, event(json!({"runUpdated": {"run": {"id": "run_1", "channel": {"id": THREAD}}}})));
        wait_for("the page once more", || b.trace(THREAD).unwrap().spans.len() == 4);
        // the stream back after a drop: core forgot what it held, and events were missed
        rehold(&b.shared);
        wait_for("the page after a reconnect", || b.trace(THREAD).unwrap().spans.len() == 5);
    }

    #[test]
    fn a_page_core_didnt_answer_isnt_asked_for_again_and_again_until_a_refresh() {
        let (url, seen) = next_device::stand_in::core(|method, path, _| match (method, path.split('?').next().unwrap()) {
            ("GET", "/v1/me") => (200, json!({"me": {"id": "mem_1", "handle": "james", "workspaces": [{"id": "ws_1"}]}})),
            ("GET", r) if r.ends_with("/trace") && path.contains("until=") => (500, json!({"error": {"code": "internal", "message": "no"}})),
            ("GET", r) if r.ends_with("/trace") => (200, view(&[D0])),
            _ => (200, json!({})),
        });
        let mut b = LiveBoard::open(&url, "tok");
        b.trace(THREAD);
        wait_for("the newest page", || b.trace(THREAD).is_some());
        assert_eq!(b.trace_before(THREAD, D0), TracePage::Loading);
        wait_for("core's no", || b.trace_before(THREAD, D0) == TracePage::End);
        std::thread::sleep(Duration::from_millis(200));
        let n = traces_asked(&seen).len();
        for _ in 0..20 {
            assert_eq!(b.trace_before(THREAD, D0), TracePage::End);
        }
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(traces_asked(&seen).len(), n, "not asked again");
        b.refresh();
        assert_eq!(b.trace_before(THREAD, D0), TracePage::Loading, "asked again after a refresh");
    }
}
