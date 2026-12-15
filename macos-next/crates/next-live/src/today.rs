//! Today from core (VEL-44: James's board showed an empty Today): GetToday with this Mac's time zone, read when the
//! screen first asks for it and again when core says it changed (`today.updated`). It's read on the posts' loader, as
//! a screen waits on it: behind the first load it would wait a minute on a real board. Only read here: what's done on
//! it (a todo ticked) is a write, and a read-only Next refuses those before they go.

use std::sync::Arc;

use pointman_client::Client;
use serde_json::{Value, json};

use next_board::pb;
use next_board::today::{TodayAnswer, TodayInput};

use crate::writes::{Work, send_work};
use crate::{Shared, State, call_as, failed};

/// This Mac's time zone as an IANA name, where its day starts (GetToday's `tz`, as the Swift app sends
/// TimeZone.current.identifier): TZ when it names one, else the zone /etc/localtime points into, else UTC.
pub(crate) fn zone() -> String {
    zone_from(std::env::var("TZ").ok().as_deref(), std::fs::read_link("/etc/localtime").ok().as_deref())
}

fn zone_from(tz: Option<&str>, localtime: Option<&std::path::Path>) -> String {
    if let Some(z) = tz.map(|z| z.trim().trim_start_matches(':')).filter(|z| z.contains('/') || *z == "UTC") {
        return z.to_string();
    }
    localtime
        .and_then(|p| p.to_str())
        .and_then(|p| p.split_once("zoneinfo/").map(|(_, z)| z.to_string()))
        .filter(|z| !z.is_empty())
        .unwrap_or_else(|| "UTC".into())
}

/// Today as core builds it now: every section of yours, in your order. Its load (`today_load`) is Loaded once it's in,
/// Failed when GetToday fails (the Today here stays).
pub(crate) fn today_of(shared: &Shared, client: &Client) -> Result<(), String> {
    match call_as::<pb::GetTodayResponse>(client, "GetToday", json!({"tz": zone()})) {
        Ok(got) => {
            let mut st = shared.state.lock().unwrap();
            st.today = got.today.as_option().cloned();
            st.today_load = Some(next_board::ListLoad::Loaded);
            Ok(())
        }
        Err(e) => {
            shared.state.lock().unwrap().today_load = Some(failed(&e));
            Err(e.to_string())
        }
    }
}

/// VEL-218: what you did on a Today section's block, to core as the Swift app's TodayStore sends it
/// (`InputTodaySection`: the section, the block's name, the input, this Mac's zone), on the writer in its turn. Its
/// ticket's answer waits in `today_answers`: Taken with the section core answers (which also takes its place in the
/// Today here), or Refused in core's words.
pub(crate) fn input(shared: &Arc<Shared>, client: &Client, section: &str, block: &str, input: TodayInput) -> Result<u64, String> {
    let input = serde_json::to_value(&input).map_err(|e| e.to_string())?;
    let req = json!({"todaySection": section, "tz": zone(), "block": block, "input": input});
    let ticket = {
        let mut st = shared.state.lock().unwrap();
        st.today_answers.push(TodayAnswer::Waiting);
        st.today_answers.len()
    };
    let set = move |st: &mut State, a: TodayAnswer| {
        if let Some(slot) = st.today_answers.get_mut(ticket - 1) {
            *slot = a;
        }
    };
    send_work(shared, client, Work::Run {
        run: Box::new(move |_, c| {
            call_as::<Value>(c, "InputTodaySection", req).map_err(|e| match failed(&e) {
                next_board::ListLoad::Failed { why, .. } => why,
                _ => e.to_string(),
            })
        }),
        back: Box::new(move |st, why| {
            set(st, TodayAnswer::Refused(why.to_string()));
            None
        }),
        took: Box::new(move |st, v| {
            let got = serde_json::from_value::<pb::InputTodaySectionResponse>(v).ok().and_then(|r| r.today_section.into_option());
            match got {
                Some(s) => {
                    if let Some(t) = st.today.as_mut()
                        && let Some(old) = t.sections.iter_mut().find(|o| o.id == s.id)
                    {
                        *old = s.clone();
                    }
                    set(st, TodayAnswer::Taken(s));
                }
                None => set(st, TodayAnswer::Refused("Core's answer had no section in it.".into())),
            }
        }),
    });
    Ok(ticket as u64)
}

/// Your todos' days, newest first (`ListTodoDays`, this Mac's zone): the history's list.
pub(crate) fn todo_days_of(shared: &Shared, client: &Client) -> Result<(), String> {
    let got = call_as::<pb::ListTodoDaysResponse>(client, "ListTodoDays", json!({"tz": zone()})).map_err(|e| e.to_string())?;
    shared.state.lock().unwrap().todo_days = Some(got.todo_days);
    Ok(())
}

/// One day's todos (`ListTodos` with its day, YYYY-MM-DD): those done that day and those left open.
pub(crate) fn todos_of(shared: &Shared, client: &Client, day: &str) -> Result<(), String> {
    let n: Vec<u32> = day.split('-').filter_map(|p| p.parse().ok()).collect();
    let [y, m, d] = n[..] else { return Err(format!("{day} isn't a day")) };
    let got = call_as::<pb::ListTodosResponse>(client, "ListTodos", json!({"tz": zone(), "day": {"year": y, "month": m, "day": d}}))
        .map_err(|e| e.to_string())?;
    shared.state.lock().unwrap().todos.insert(day.to_string(), got);
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::time::Duration;

    use next_board::Board;
    use pointman_client::{Client, Writes};
    use serde_json::{Value, json};

    use super::*;
    use crate::LiveBoard;

    /// Today's load: Loading until core answers, Loaded once Today is in; a GetToday core refuses is Failed in its words.
    #[test]
    fn todays_load_is_loading_then_loaded_or_failed_in_cores_words() {
        use next_board::ListLoad;
        let refuse = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let r2 = refuse.clone();
        let (url, _) = next_device::stand_in::core(move |method, path, _| {
            let (route, _) = path.split_once('?').unwrap_or((path, ""));
            match (method, route) {
                ("GET", "/v1/me") => (200, json!({"me": {"id": "mem_1", "handle": "james", "workspaces": [{"id": "ws_1"}]}})),
                ("GET", r) if r.ends_with("/today") && r2.load(std::sync::atomic::Ordering::SeqCst) => {
                    (503, json!({"error": {"code": "unavailable", "message": "Today is being rebuilt"}}))
                }
                ("GET", r) if r.ends_with("/today") => (200, json!({"today": {"sections": [{"id": "todos", "title": "Todos"}]}})),
                _ => (200, json!({})),
            }
        });
        let b = LiveBoard::open(&url, "tok");
        assert_eq!(b.today_load(), ListLoad::Loading);
        let _ = b.today();
        let end = std::time::Instant::now() + Duration::from_secs(20);
        while b.today_load() != ListLoad::Loaded {
            assert!(std::time::Instant::now() < end, "never loaded: {:?}", b.today_load());
            std::thread::sleep(Duration::from_millis(30));
        }
        refuse.store(true, std::sync::atomic::Ordering::SeqCst);
        b.shared.want(crate::Want::Today);
        let end = std::time::Instant::now() + Duration::from_secs(30);
        while b.today_load() == ListLoad::Loaded {
            assert!(std::time::Instant::now() < end, "never failed");
            std::thread::sleep(Duration::from_millis(30));
        }
        assert_eq!(b.today_load(), ListLoad::Failed { why: "Today is being rebuilt".into(), offline: false });
        assert!(b.today().is_some(), "the Today here stays");
    }

    #[test]
    fn the_zone_is_tzs_else_the_one_localtime_points_into_else_utc() {
        let local = Path::new("/var/db/timezone/zoneinfo/Asia/Singapore");
        assert_eq!(zone_from(Some("Europe/London"), Some(local)), "Europe/London");
        assert_eq!(zone_from(Some(":America/New_York"), None), "America/New_York");
        assert_eq!(zone_from(Some(""), Some(local)), "Asia/Singapore", "an empty TZ names none");
        assert_eq!(zone_from(None, Some(local)), "Asia/Singapore");
        assert_eq!(zone_from(None, Some(Path::new("/usr/share/zoneinfo/UTC"))), "UTC");
        assert_eq!(zone_from(None, None), "UTC");
    }

    /// A read-only Next reads Today (GetToday only reads: VEL-44's audit) when the screen first asks, with this Mac's
    /// zone, and holds it; nothing else goes but reads.
    #[test]
    fn a_read_only_board_reads_today_with_this_macs_zone_when_first_asked() {
        let (url, seen) = next_device::stand_in::core(|method, path, _| {
            let (route, _) = path.split_once('?').unwrap_or((path, ""));
            match (method, route) {
                ("GET", "/v1/me") => (200, json!({"me": {"id": "mem_1", "handle": "james", "workspaces": [{"id": "ws_1"}]}})),
                ("GET", r) if r.ends_with("/today") => (200, json!({"today": {
                    "day": {"year": 2026, "month": 11, "day": 9},
                    "sections": [{"id": "todos", "title": "Todos", "blocks": [{"name": "todos", "input": {"checklist": {
                        "items": [{"id": "todo_1", "text": "Try Next on my board"}], "add": true}}}]},
                                 {"id": "done", "title": "Done today", "blocks": []}]}})),
                _ => (200, json!({})),
            }
        });
        let b = LiveBoard::with_client(Client::new(&url, "tok").with_writes(Writes::None));
        assert!(b.today().is_none(), "not here yet: asked");
        let end = std::time::Instant::now() + Duration::from_secs(20);
        while b.today().is_none() {
            assert!(std::time::Instant::now() < end, "Today never came");
            std::thread::sleep(Duration::from_millis(30));
        }
        let today = b.today().unwrap();
        let ids: Vec<&str> = today.sections.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, ["todos", "done"]);
        assert_eq!(next_board::today::page_day(&today), "2026-11-09");
        let asked: Vec<(String, String, Value)> = seen.lock().unwrap().clone();
        let got = asked.iter().find(|(_, p, _)| p.contains("/today")).expect("GetToday went");
        assert!(got.1.contains(&format!("tz={}", zone().replace('/', "%2F"))) || got.1.contains(&format!("tz={}", zone())), "{}", got.1);
        assert!(asked.iter().all(|(m, _, _)| m == "GET"), "reads only: {asked:?}");
    }

    /// VEL-218: a todo ticked goes to core as InputTodaySection (the section, its block, the input, this Mac's zone);
    /// core's section is the answer and takes its place in Today; a refusal is core's words; the history reads its days
    /// and a day's todos.
    #[test]
    fn todays_inputs_go_to_core_and_its_section_or_its_words_come_back() {
        use next_board::today::{TodayAnswer, add, check};
        // core keeps the tick: a Today read after it has it (the first load reads Today again once it's here)
        let ticked = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (url, seen) = next_device::stand_in::core(move |method, path, body| {
            let (route, _) = path.split_once('?').unwrap_or((path, ""));
            let item = |done: bool| json!({"id": "todo_1", "text": "Try Next on my board", "done": done});
            let done = ticked.load(std::sync::atomic::Ordering::Relaxed);
            match (method, route) {
                ("GET", "/v1/me") => (200, json!({"me": {"id": "mem_1", "handle": "james", "workspaces": [{"id": "ws_1"}]}})),
                ("GET", r) if r.ends_with("/today") => (200, json!({"today": {"sections": [{"id": "todos", "title": "Todos",
                    "blocks": [{"name": "todos", "input": {"checklist": {"items": [item(done)], "add": true}}}]}]}})),
                ("POST", r) if r.ends_with("/today/sections/todos:input") && body["input"].get("add").is_some() => {
                    (422, json!({"error": {"code": "refused", "message": "A todo needs some words."}}))
                }
                ("POST", r) if r.ends_with("/today/sections/todos:input") => {
                    ticked.store(true, std::sync::atomic::Ordering::Relaxed);
                    (200, json!({"todaySection": {"id": "todos", "title": "Todos",
                        "blocks": [{"name": "todos", "input": {"checklist": {"items": [item(true)], "add": true}}}]}}))
                }
                ("GET", "/v1/me/todoDays") => (200, json!({"todoDays": [{"day": {"year": 2026, "month": 12, "day": 1}, "done": 1}]})),
                ("GET", "/v1/me/todos") => (200, json!({"day": {"year": 2026, "month": 12, "day": 1}, "done": [{"id": "todo_1", "text": "Try Next on my board"}]})),
                _ => (200, json!({})),
            }
        });
        let mut b = LiveBoard::open(&url, "tok");
        let wait = |b: &LiveBoard, t: u64| {
            let end = std::time::Instant::now() + Duration::from_secs(20);
            loop {
                match b.today_answer(t) {
                    Some(TodayAnswer::Waiting) => assert!(std::time::Instant::now() < end, "no answer"),
                    a => return a,
                }
                std::thread::sleep(Duration::from_millis(30));
            }
        };
        let end = std::time::Instant::now() + Duration::from_secs(20);
        while b.today().is_none() {
            assert!(std::time::Instant::now() < end, "Today never came");
            std::thread::sleep(Duration::from_millis(30));
        }
        let t = b.today_input("todos", "todos", check("todo_1", true)).expect("it goes");
        let Some(TodayAnswer::Taken(s)) = wait(&b, t) else { panic!("not taken") };
        assert!(next_board::today::checklist(&s, "todos").unwrap().items[0].done, "core's section, ticked");
        assert!(next_board::today::checklist(&b.today().unwrap().sections[0], "todos").unwrap().items[0].done, "and in Today here");
        let sent = seen.lock().unwrap().iter().find(|(m, p, _)| m == "POST" && p.contains(":input")).cloned().expect("sent");
        assert!(sent.1.contains("/workspaces/ws_1/today/sections/todos:input"), "{}", sent.1);
        assert_eq!((sent.2["block"].clone(), sent.2["input"]["check"]["item"].clone()), (json!("todos"), json!("todo_1")));
        assert_eq!(sent.2["tz"], json!(zone()));
        let t = b.today_input("todos", "todos", add("", None)).expect("it goes");
        assert_eq!(wait(&b, t), Some(TodayAnswer::Refused("A todo needs some words.".into())));
        assert_eq!(b.today_answer(99), None, "a ticket it never gave");
        // the history
        let end = std::time::Instant::now() + Duration::from_secs(20);
        while b.todo_days().is_none() || b.todos("2026-12-01").is_none() {
            assert!(std::time::Instant::now() < end, "the history never came");
            std::thread::sleep(Duration::from_millis(30));
        }
        assert_eq!(b.todo_days().unwrap().len(), 1);
        assert_eq!(b.todos("2026-12-01").unwrap().done[0].text, "Try Next on my board");
        let asked = seen.lock().unwrap().iter().find(|(_, p, _)| p.starts_with("/v1/me/todos")).cloned().unwrap();
        assert!(asked.1.contains("day=2026-12-01"), "{}", asked.1);
    }

    /// VEL-218: a read-only Next sends no todo: it says so at once.
    #[test]
    fn a_read_only_board_sends_no_todo() {
        let (url, seen) = next_device::stand_in::core(|_, _, _| (200, json!({})));
        let mut b = LiveBoard::with_client(Client::new(&url, "tok").with_writes(Writes::None)).with_writes(Writes::None);
        assert!(b.today_input("todos", "todos", next_board::today::check("todo_1", true)).is_err());
        std::thread::sleep(Duration::from_millis(200));
        assert!(seen.lock().unwrap().iter().all(|(m, _, _)| m == "GET"));
    }
}
