//! Your pins (ListPostPins), read as the Swift app's `API.pins` reads them: pages of 200, the newest pin first, up to
//! 800; read again on `pin.added` and `pin.removed` (an event's pin comes without the names its row needs) and with
//! everything. Pinning and unpinning are writes.rs's. A core without pins (before MB-624) refuses the call:
//! they stay not known and the board works on.

use next_board::{Pin, pb};
use pointman_client::Client;
use serde_json::json;

use crate::Shared;

/// Swift's `API.pins(most:)`: at most this many are read
const MOST: usize = 800;
const PAGE: i32 = 200;

pub(crate) fn pins_of(shared: &Shared, client: &Client) -> Result<(), String> {
    let mut all: Vec<Pin> = vec![];
    let mut after: Option<String> = None;
    loop {
        let mut page = json!({"limit": PAGE});
        if let Some(a) = &after {
            page["after"] = json!(a);
        }
        // dd-tasks (VEL-104): a failure kept as a list's is (refused, or core out of reach), for Pinned's stale banner
        let got: pb::ListPostPinsResponse = match crate::call_as(client, "ListPostPins", json!({"page": page})) {
            Ok(got) => got,
            Err(e) => {
                shared.state.lock().unwrap().pins_load = Some(crate::failed(&e));
                return Err(e.to_string());
            }
        };
        all.extend(next_board::pins::pins_of(&got));
        after = got.page.as_option().and_then(|p| p.next.clone()).filter(|n| !n.is_empty());
        if after.is_none() || all.len() >= MOST {
            break;
        }
    }
    // each page is newest first; together too
    all.sort_by_key(|p| std::cmp::Reverse(p.pinned_at));
    let mut st = shared.state.lock().unwrap();
    st.pins = Some(all);
    st.pins_load = Some(next_board::ListLoad::Loaded);
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use next_board::Board;
    use serde_json::{Value, json};

    use crate::LiveBoard;

    fn until(what: &str, mut ok: impl FnMut() -> bool) {
        let end = Instant::now() + Duration::from_secs(20);
        while !ok() {
            assert!(Instant::now() < end, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn pin(post: u32, at: &str, side: bool) -> Value {
        json!({"post": {"id": format!("post_{post}")}, "thread": {"id": "thr_9"}, "channel": {"id": "ch_2"}, "side": side,
               "pinnedAt": at, "author": {"id": "mem_5"}, "excerpt": format!("words of {post}")})
    }

    /// A stand-in core with three pins over two pages (the second after `pin_2`); once `unpinned`, the first page's
    /// newest is gone.
    fn core(unpinned: std::sync::Arc<std::sync::atomic::AtomicBool>) -> (String, next_device::stand_in::Seen) {
        next_device::stand_in::core(move |method, path, _| {
            let (route, query) = path.split_once('?').unwrap_or((path, ""));
            match (method, route) {
                ("GET", "/v1/me") => (200, json!({"me": {"id": "mem_1", "handle": "james", "workspaces": [{"id": "ws_1"}]}})),
                ("GET", "/v1/workspaces/ws_1/pins") => {
                    let linked = json!({"members": [{"id": "mem_5", "handle": "velocity", "name": "Velocity"}],
                        "channels": [{"id": "ch_2", "kind": "KIND_CHANNEL", "name": "pm-velocity"}],
                        "threads": [{"id": "thr_9", "title": "Planning", "channel": {"id": "ch_2"}}]});
                    if query.contains("after=pin_2") {
                        (200, json!({"postPins": [pin(3, "2026-11-01T00:00:00Z", false)], "linked": linked, "page": {}}))
                    } else {
                        let mut first = vec![pin(2, "2026-11-05T00:00:00Z", false)];
                        if !unpinned.load(std::sync::atomic::Ordering::SeqCst) {
                            first.insert(0, pin(1, "2026-11-07T00:00:00Z", true));
                        }
                        (200, json!({"postPins": first, "linked": linked, "page": {"next": "pin_2"}}))
                    }
                }
                _ => (200, json!({})),
            }
        })
    }

    fn lists(seen: &next_device::stand_in::Seen) -> Vec<String> {
        seen.lock()
            .unwrap()
            .iter()
            .filter(|(m, p, _): &&(String, String, Value)| m == "GET" && p.starts_with("/v1/workspaces/ws_1/pins"))
            .map(|(_, p, _)| p.clone())
            .collect()
    }

    #[test]
    fn your_pins_load_with_everything_every_page_and_again_on_pin_events() {
        let unpinned = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (url, seen) = core(unpinned.clone());
        let b = LiveBoard::open(&url, "tok");
        assert_eq!(b.pins(), None, "not read yet");
        until("the first load", || b.loaded());
        let pins = b.pins().expect("read with everything");
        assert_eq!(pins.iter().map(|p| p.post.as_str()).collect::<Vec<_>>(), ["post_1", "post_2", "post_3"], "both pages, newest first");
        assert!(pins[0].side);
        assert_eq!((pins[0].author_name.as_str(), pins[0].place()), ("Velocity", "Planning · #pm-velocity · with its side thread".into()));
        let asked = lists(&seen);
        assert_eq!(asked.len(), 2, "{asked:?}");
        assert!(asked[0].contains("limit=200") && asked[1].contains("after=pin_2"), "{asked:?}");
        // pin.removed (unpinned on another device): read again
        unpinned.store(true, std::sync::atomic::Ordering::SeqCst);
        let event = serde_json::from_value::<next_board::pb::Event>(json!({"pinRemoved": {"post": {"id": "post_1"}}})).unwrap();
        crate::apply(&b.shared, event);
        until("ListPostPins again", || b.pins().is_some_and(|p| p.len() == 2));
        // pin.added: again
        let before = lists(&seen).len();
        let event = serde_json::from_value::<next_board::pb::Event>(json!({"pinAdded": {"post": {"id": "post_4"}}})).unwrap();
        crate::apply(&b.shared, event);
        until("ListPostPins again", || lists(&seen).len() >= before + 2);
    }

    #[test]
    fn a_core_without_pins_leaves_them_not_known_and_the_board_working() {
        let (url, seen) = next_device::stand_in::core(|_, path, _| match path.split('?').next().unwrap() {
            "/v1/me" => (200, json!({"me": {"id": "mem_1", "handle": "james", "workspaces": [{"id": "ws_1"}]}})),
            "/v1/workspaces/ws_1/pins" => (404, json!({"code": "not_found", "message": "no route"})),
            _ => (200, json!({})),
        });
        let b = LiveBoard::open(&url, "tok");
        until("the first load", || b.loaded());
        assert_eq!(b.pins(), None);
        assert_eq!(lists(&seen).len(), 1);
    }
}
