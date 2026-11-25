//! A project's channels on core (MB-825; next_board::project_channels): ListChannels with the project as its `item`,
//! every page, asked the first time the screen reads them and again the next time it does once a channel has changed
//! (or the board has been loaded again). One that's yours is as your list has it now, so its unread stays right.

use std::collections::HashMap;

use next_board::{Channel, ListLoad, pb, project_channels as pc};
use pointman_client::Client;

use crate::{CHANNELS_PAGES, Shared, Want, call_as, failed, find};

/// By the project as asked (its id or key).
pub(crate) type Kept = HashMap<String, One>;

#[derive(Default)]
pub(crate) struct One {
    /// None until core first answers
    channels: Option<Vec<Channel>>,
    /// how the last read went; None: core hasn't answered yet
    load: Option<ListLoad>,
    /// a channel changed since it was read: read again when it's next shown
    stale: bool,
}

/// ListChannels for the project, every page. What it showed stays when core turns it down.
pub(crate) fn load(shared: &Shared, client: &Client, project: &str) -> Result<(), String> {
    // before it's asked: a channel that changes meanwhile has it read again
    shared.state.lock().unwrap().project_channels.entry(project.to_string()).or_default().stale = false;
    let got = all(client, project);
    let mut guard = shared.state.lock().unwrap();
    let st = &mut *guard;
    let one = st.project_channels.entry(project.to_string()).or_default();
    match got {
        Ok(channels) => {
            let channels = pc::listed(channels);
            // one that isn't yours is held as one read by itself is (GetChannel), so it opens
            for c in channels.iter().filter(|c| !st.channels.iter().any(|y| y.id == c.id)) {
                st.extra.insert(c.id.clone(), c.clone());
            }
            one.channels = Some(channels);
            one.load = Some(ListLoad::Loaded);
            Ok(())
        }
        Err(e) => {
            one.load = Some(failed(&e));
            Err(e.to_string())
        }
    }
}

fn all(client: &Client, project: &str) -> Result<Vec<Channel>, pointman_client::Error> {
    let mut all = vec![];
    let mut after: Option<String> = None;
    for _ in 0..CHANNELS_PAGES {
        let got: pb::ListChannelsResponse = call_as(client, "ListChannels", pc::request(project, after.as_deref()))?;
        all.extend(got.channels);
        match got.page.next.clone().filter(|n| !n.is_empty()) {
            Some(n) => after = Some(n),
            None => break,
        }
    }
    Ok(all)
}

/// A channel changed, or the board was loaded again: each is read again when it's next shown.
pub(crate) fn stale(shared: &Shared) {
    for one in shared.state.lock().unwrap().project_channels.values_mut() {
        one.stale = true;
    }
}

pub(crate) fn get(shared: &Shared, project: &str) -> Option<Vec<Channel>> {
    let st = shared.state.lock().unwrap();
    let one = st.project_channels.get(project);
    let ask = one.is_none_or(|o| o.stale);
    let got = one
        .and_then(|o| o.channels.as_ref())
        .map(|cs| cs.iter().map(|c| find(&st, &c.id).unwrap_or(c).clone()).collect());
    drop(st);
    if ask {
        shared.want_once(Want::ProjectChannels(project.to_string()));
    }
    got
}

pub(crate) fn load_of(shared: &Shared, project: &str) -> ListLoad {
    shared.state.lock().unwrap().project_channels.get(project).and_then(|o| o.load.clone()).unwrap_or(ListLoad::Loading)
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use next_board::{Board, ListLoad};
    use serde_json::json;

    use crate::LiveBoard;

    fn wait_for(what: &str, mut ok: impl FnMut() -> bool) {
        let end = Instant::now() + Duration::from_secs(30);
        while !ok() {
            assert!(Instant::now() < end, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// Asked once, by the project's key, every page; one that's yours has your list's unread; read again once a channel
    /// has changed, and when core turns that down what was there stays, with why.
    #[test]
    fn a_projects_channels_are_read_once_and_again_once_a_channel_changed() {
        let asked: Arc<Mutex<Vec<String>>> = Arc::default();
        let refuse = Arc::new(AtomicBool::new(false));
        let (seen, no) = (asked.clone(), refuse.clone());
        let (url, _) = next_device::stand_in::core(move |method, path, _| {
            let (p, query) = path.split_once('?').unwrap_or((path, ""));
            let channel = |id: &str, unread: i32| json!({"id": id, "kind": "KIND_CHANNEL", "name": id, "unread": unread});
            match (method, p) {
                ("GET", "/v1/me") => (200, json!({"me": {"id": "mem_1", "handle": "james", "workspaces": [{"id": "ws_1"}]}})),
                ("GET", "/v1/workspaces/ws_1/channels") if query.contains("VEL") => {
                    seen.lock().unwrap().push(query.to_string());
                    if no.load(Ordering::SeqCst) {
                        (422, json!({"error": {"code": "invalid_request", "message": "resting"}}))
                    } else if query.contains("more") {
                        (200, json!({"channels": [channel("ch_9", 0)]}))
                    } else {
                        (200, json!({"channels": [channel("ch_2", 0)], "page": {"next": "more"}}))
                    }
                }
                ("GET", "/v1/workspaces/ws_1/channels") => (200, json!({"channels": [channel("ch_2", 3)]})),
                _ => (200, json!({})),
            }
        });
        let b = LiveBoard::open(&url, "tok");
        wait_for("your channels", || !b.channels().is_empty());
        assert_eq!((b.project_channels("VEL"), b.project_channels_load("VEL")), (None, ListLoad::Loading));
        wait_for("the project's", || b.project_channels("VEL").is_some());
        let got = b.project_channels("VEL").unwrap();
        assert_eq!(got.iter().map(|c| (c.id.as_str(), c.unread)).collect::<Vec<_>>(), [("ch_2", 3), ("ch_9", 0)], "both pages, yours with your unread");
        assert_eq!(b.project_channels_load("VEL"), ListLoad::Loaded);
        assert_eq!(b.channel("ch_9").map(|c| c.id).as_deref(), Some("ch_9"), "one that isn't yours opens");

        refuse.store(true, Ordering::SeqCst);
        super::stale(&b.shared);
        wait_for("the refusal", || {
            let _ = b.project_channels("VEL");
            b.project_channels_load("VEL") != ListLoad::Loaded
        });
        assert_eq!(b.project_channels("VEL").map(|c| c.len()), Some(2), "what was there stays");
        assert!(asked.lock().unwrap().iter().all(|q| q.contains("KIND_CHANNEL") && q.contains("archived=false")), "{:?}", asked.lock().unwrap());
    }
}
