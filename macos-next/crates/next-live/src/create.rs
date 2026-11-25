//! Making things on a live board: CreateChannel (New Channel, with its first post when there's one) and OpenDm (New
//! Direct Message). Each waits for core's answer: what it made goes in the cache at once, so the app can open it, and
//! ListChannels is asked for again. A refusal comes back in core's
//! words, as Swift's `LoadFailure` shows it.

use next_board::{Channel, pb};
use pointman_client::{Client, Error};
use rand_core::{OsRng, RngCore};
use serde_json::{Value, json};

use crate::{Shared, Want};

/// Core's words for an error: its refusal's message alone (Swift's BoardV1.Failure), else what went wrong.
fn words(e: Error) -> String {
    match e {
        Error::Status { message, .. } if !message.trim().is_empty() => message,
        e => e.to_string(),
    }
}

fn call<T: serde::de::DeserializeOwned>(client: &Client, method: &str, req: Value) -> Result<T, String> {
    futures::executor::block_on(client.call::<Value, T>(method, &req)).map_err(words)
}

/// A retry of the same thread answers with the one made the first time (Swift's `key`: a UUID).
pub(crate) fn request_id() -> String {
    let mut b = [0u8; 16];
    OsRng.fill_bytes(&mut b);
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// CreateChannelRequest: the name as typed (names are kept as written and may repeat), the topic only when there is
/// one, its first post's blocks (none: an empty list), a request id.
pub(crate) fn channel_request(name: &str, topic: Option<&str>, blocks: Value) -> Value {
    let mut req = json!({"name": name.trim(), "requestId": request_id()});
    if let Some(t) = topic.map(str::trim).filter(|t| !t.is_empty()) {
        req["topic"] = json!(t);
    }
    if blocks.as_array().is_some_and(|b| !b.is_empty()) {
        req["blocks"] = blocks;
    }
    req
}

/// The channel core answered, kept with the others (once) until ListChannels brings them all again.
fn keep(shared: &Shared, got: Option<Channel>) -> Result<Channel, String> {
    let channel = got.ok_or("Core's answer had no channel.")?;
    {
        let mut st = shared.state.lock().unwrap();
        match st.channels.iter_mut().find(|c| c.id == channel.id) {
            Some(c) => *c = channel.clone(),
            None => st.channels.insert(0, channel.clone()),
        }
    }
    shared.changed();
    shared.want(Want::Lists);
    Ok(channel)
}

pub(crate) fn create_channel(shared: &Shared, client: &Client, name: &str, topic: Option<&str>, blocks: Value) -> Result<Channel, String> {
    let got: pb::CreateChannelResponse = call(client, "CreateChannel", channel_request(name, topic, blocks))?;
    keep(shared, got.channel.into_option())
}

/// OpenDmRequest: who it's with besides you, by handle.
pub(crate) fn open_dm(shared: &Shared, client: &Client, handle: &str) -> Result<Channel, String> {
    let handle = handle.trim().trim_start_matches('@');
    let got: pb::OpenDmResponse = call(client, "OpenDm", json!({"members": [{"name": handle}]}))?;
    keep(shared, got.channel.into_option())
}

/// Swift's `API.members`: everyone in the workspace, pages of 200, up to 1000; the New Direct Message sheet's list.
const MOST_MEMBERS: usize = 1000;

pub(crate) fn members_of(shared: &Shared, client: &Client) -> Result<(), String> {
    let mut all: Vec<pb::Member> = vec![];
    let mut after: Option<String> = None;
    loop {
        let mut page = json!({"limit": 200});
        if let Some(a) = &after {
            page["after"] = json!(a);
        }
        let got: pb::ListMembersResponse = call(client, "ListMembers", json!({"page": page}))?;
        all.extend(got.members);
        after = got.page.as_option().and_then(|p| p.next.clone()).filter(|n| !n.is_empty());
        if after.is_none() || all.len() >= MOST_MEMBERS {
            break;
        }
    }
    shared.state.lock().unwrap().members = Some(all);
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

    /// A stand-in core with General (ch_1) and the DM with airlane (ch_11). It makes what it's asked for, and refuses as
    /// core does: a channel with no name, someone who isn't a member. What it's made shows in its lists after.
    fn core() -> (String, next_device::stand_in::Seen) {
        let made = std::sync::Arc::new(std::sync::Mutex::new(vec![]));
        next_device::stand_in::core(move |method, path, req| {
            let route = path.split('?').next().unwrap_or(path);
            let general = json!({"id": "ch_1", "kind": "KIND_CHANNEL", "name": "General", "joined": true, "lastPostAt": "2026-11-07T08:00:00Z"});
            let airlane = json!({"id": "ch_11", "kind": "KIND_DM", "members": [{"id": "mem_22", "name": "airlane"}], "joined": true});
            match (method, route) {
                ("GET", "/v1/me") => (200, json!({"me": {"id": "mem_1", "handle": "james", "workspaces": [{"id": "ws_1"}]}})),
                ("GET", "/v1/workspaces/ws_1/channels") => {
                    let mut all = vec![general, airlane];
                    all.extend(made.lock().unwrap().iter().cloned());
                    (200, json!({"channels": all}))
                }
                ("POST", "/v1/workspaces/ws_1/channels") => {
                    let name = req["name"].as_str().unwrap_or("");
                    if name.is_empty() {
                        return (422, json!({"error": {"code": "invalid_request", "message": "name: value length must be at least 1 characters"}}));
                    }
                    let c = json!({"id": "ch_40", "kind": "KIND_CHANNEL", "name": name, "topic": req["topic"], "joined": true});
                    made.lock().unwrap().push(c.clone());
                    (201, json!({"channel": c}))
                }
                ("POST", "/v1/workspaces/ws_1/dms:open") => match req["members"][0]["name"].as_str() {
                    Some("airlane") => (200, json!({"channel": airlane})),
                    Some("velocity") => {
                        let c = json!({"id": "ch_41", "kind": "KIND_DM", "members": [{"id": "mem_5", "name": "velocity"}], "threadCount": 0});
                        made.lock().unwrap().push(c.clone());
                        (200, json!({"channel": c}))
                    }
                    _ => (404, json!({"error": {"code": "not_found", "message": "no such member"}})),
                },
                ("GET", "/v1/workspaces/ws_1/members") if path.contains("after=m2") => (200, json!({"members": [
                    {"id": "mem_9", "kind": "KIND_ROBOT", "handle": "board", "name": "Board"}], "page": {}})),
                ("GET", "/v1/workspaces/ws_1/members") => (200, json!({"members": [
                    {"id": "mem_1", "kind": "KIND_PERSON", "handle": "james", "name": "James"},
                    {"id": "mem_5", "kind": "KIND_AGENT", "handle": "velocity", "name": "Velocity"}], "page": {"next": "m2"}})),
                _ => (200, json!({})),
            }
        })
    }

    fn asked(seen: &next_device::stand_in::Seen, route: &str) -> Vec<Value> {
        seen.lock().unwrap().iter().filter(|(m, p, _)| m == "POST" && p.split('?').next() == Some(route)).map(|(_, _, r)| r.clone()).collect()
    }

    fn lists(seen: &next_device::stand_in::Seen) -> usize {
        seen.lock().unwrap().iter().filter(|(m, p, _)| m == "GET" && p.split('?').next() == Some("/v1/workspaces/ws_1/channels")).count()
    }

    fn loaded() -> (LiveBoard, next_device::stand_in::Seen) {
        let (url, seen) = core();
        let b = LiveBoard::open(&url, "tok");
        until("the first load", || b.loaded() && b.channels().len() == 2);
        (b, seen)
    }

    #[test]
    fn a_channel_goes_with_its_name_topic_and_first_post_and_is_there_to_open_at_once() {
        let (mut b, seen) = loaded();
        let before = lists(&seen);
        let out = next_board::Outgoing { text: "Who's on it?".into(), ..Default::default() };
        let c = b.create_channel_with("  Look Dev ", Some("Looks"), &out, &[]).expect("core made it");
        assert_eq!((c.id.as_str(), c.name.as_deref(), c.topic.as_deref()), ("ch_40", Some("Look Dev"), Some("Looks")));
        let req = &asked(&seen, "/v1/workspaces/ws_1/channels")[0];
        assert_eq!((&req["name"], &req["topic"]), (&json!("Look Dev"), &json!("Looks")), "as typed, trimmed");
        assert_eq!(req["blocks"], json!([{"text": {"markdown": "Who's on it?"}}]));
        assert_eq!(req["requestId"].as_str().map(str::len), Some(32), "a retry's key: {req}");
        assert!(b.channels().iter().any(|x| x.id == "ch_40"), "in the cache at once");
        until("ListChannels again", || lists(&seen) > before);
        until("the list with it", || b.channels().len() == 3);
        // a name alone: no topic, no post
        b.create_channel("Just a name", None).unwrap();
        let req = &asked(&seen, "/v1/workspaces/ws_1/channels")[1];
        assert_eq!((&req["name"], req.get("topic"), req.get("blocks")), (&json!("Just a name"), None, None));
        assert_ne!(req["requestId"], asked(&seen, "/v1/workspaces/ws_1/channels")[0]["requestId"], "each its own");
    }

    #[test]
    fn a_refused_channel_says_why_in_cores_words() {
        let (mut b, _seen) = loaded();
        assert_eq!(b.create_channel("  ", None).unwrap_err(), "name: value length must be at least 1 characters");
    }

    #[test]
    fn a_dm_is_the_one_core_has_or_a_new_one_and_a_stranger_is_refused() {
        let (mut b, seen) = loaded();
        assert_eq!(b.open_dm("airlane").unwrap().id, "ch_11");
        assert_eq!(asked(&seen, "/v1/workspaces/ws_1/dms:open")[0]["members"], json!([{"name": "airlane"}]));
        assert_eq!(b.channels().len(), 2, "the one you had");
        let dm = b.open_dm("@velocity").unwrap();
        assert_eq!(dm.id, "ch_41");
        assert_eq!(asked(&seen, "/v1/workspaces/ws_1/dms:open")[1]["members"], json!([{"name": "velocity"}]), "no @");
        assert!(b.channels().iter().any(|c| c.id == "ch_41"));
        assert_eq!(b.open_dm("nobody").unwrap_err(), "no such member");
    }

    #[test]
    fn the_members_are_read_when_first_asked_for() {
        let (b, seen) = loaded();
        let asked = |seen: &next_device::stand_in::Seen| seen.lock().unwrap().iter().filter(|(m, p, _)| m == "GET" && p.starts_with("/v1/workspaces/ws_1/members")).count();
        assert_eq!(asked(&seen), 0, "not with everything");
        assert!(b.members().is_empty(), "not read yet");
        until("ListMembers", || b.members().len() == 3);
        let m = b.members();
        assert_eq!(m.iter().map(|m| m.handle.as_str()).collect::<Vec<_>>(), ["james", "velocity", "board"], "both pages");
        assert_eq!(asked(&seen), 2);
    }

    #[test]
    fn a_core_that_cant_be_reached_says_so() {
        // a port nothing listens on
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        drop(listener);
        let mut b = LiveBoard::open(&url, "tok");
        let why = b.create_channel("ideas", None).unwrap_err();
        assert!(!why.is_empty() && !why.starts_with("core:"), "{why}");
    }
}
