//! Today from core (VEL-44: James's board showed an empty Today): GetToday with this Mac's time zone, read when the
//! screen first asks for it and again when core says it changed (`today.updated`). It's read on the posts' loader, as
//! a screen waits on it: behind the first load it would wait a minute on a real board. Only read here: what's done on
//! it (a todo ticked) is a write, and a read-only Next refuses those before they go.

use pointman_client::Client;
use serde_json::json;

use next_board::pb;

use crate::{Shared, call_as, failed};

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
}
