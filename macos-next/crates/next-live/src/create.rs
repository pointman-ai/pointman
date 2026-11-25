//! Making things on a live board, as the Mac app's sheets do (Sheets.swift): CreateThread (New Thread), CreateChannel
//! (New Channel), OpenDm (New Direct Message), with the fields Swift sends (API.swift's `startThread`, `createChannel`,
//! `openDM`). Each waits for core's answer: what it made goes in the cache at once, so the app can open it, and
//! ListChannels is asked for again (a new thread asks for its channel's threads too). A refusal comes back in core's
//! words, as Swift's `LoadFailure` shows it.

use next_board::{Channel, Thread, pb};
use pointman_client::{Client, Error};
use rand_core::{OsRng, RngCore};
use serde_json::{Value, json};

use crate::{Shared, Want, ws};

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

/// CreateThreadRequest as Swift's `newThread` sends it: the channel, the title, the first post's words as a text block
/// (none when there are none: a title alone starts a thread), a request id.
pub(crate) fn thread_request(channel: &str, title: &str, text: &str) -> Value {
    let blocks = if text.is_empty() { json!([]) } else { json!([{"text": {"markdown": text}}]) };
    blocks_request(channel, title, blocks)
}

/// CreateThreadRequest with its first post's blocks as given (its words and its files: uploads.rs's `blocks`).
pub(crate) fn blocks_request(channel: &str, title: &str, blocks: Value) -> Value {
    json!({"channel": ws(channel), "title": title, "blocks": blocks, "requestId": request_id()})
}

/// CreateChannelRequest: the name as typed (core makes it lower case with dashes), the topic only when there is one.
pub(crate) fn channel_request(name: &str, topic: Option<&str>) -> Value {
    let mut req = json!({"name": name});
    if let Some(t) = topic {
        req["topic"] = json!(t);
    }
    req
}

pub(crate) fn start_thread(shared: &Shared, client: &Client, channel: &str, title: &str, text: &str) -> Result<Thread, String> {
    made_thread(shared, client, channel, thread_request(channel, title, text))
}

/// CreateThread as `req` asks, the thread kept and the lists asked for again.
pub(crate) fn made_thread(shared: &Shared, client: &Client, channel: &str, req: Value) -> Result<Thread, String> {
    let got: pb::CreateThreadResponse = call(client, "CreateThread", req)?;
    let thread = got.thread.into_option().ok_or("Core's answer had no thread.")?;
    {
        let mut st = shared.state.lock().unwrap();
        let list = st.threads.entry(channel.to_string()).or_default();
        list.retain(|t| t.id != thread.id);
        list.insert(0, thread.clone());
    }
    shared.changed();
    shared.want(Want::Lists);
    shared.want(Want::Threads(channel.to_string()));
    Ok(thread)
}

/// The channel core answered, kept with the others (once) until ListChannels brings them all again.
fn keep(shared: &Shared, got: Option<Channel>) -> Result<Channel, String> {
    let channel = got.ok_or("Core's answer had no channel.")?;
    {
        let mut st = shared.state.lock().unwrap();
        match st.channels.iter_mut().find(|c| c.id == channel.id) {
            Some(c) => *c = channel.clone(),
            None => st.channels.push(channel.clone()),
        }
    }
    shared.changed();
    shared.want(Want::Lists);
    Ok(channel)
}

pub(crate) fn create_channel(shared: &Shared, client: &Client, name: &str, topic: Option<&str>) -> Result<Channel, String> {
    let got: pb::CreateChannelResponse = call(client, "CreateChannel", channel_request(name, topic))?;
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

    /// A stand-in core with #general (grp_1) and its one thread, and the DM with airlane (grp_11). It makes what it's
    /// asked for, and refuses as core does: a taken channel name, someone who isn't a member, a thread in a channel
    /// that isn't there. What it's made shows in its lists after.
    fn core() -> (String, next_device::stand_in::Seen) {
        let made = std::sync::Arc::new(std::sync::Mutex::new(vec![]));
        next_device::stand_in::core(move |method, path, req| {
            let route = path.split('?').next().unwrap_or(path);
            let general = json!({"id": "grp_1", "kind": "KIND_CHANNEL", "name": "general", "threadCount": 1, "lastPostAt": "2026-11-07T08:00:00Z"});
            let airlane = json!({"id": "grp_11", "kind": "KIND_DM", "members": [{"id": "mem_22", "name": "airlane"}], "threadCount": 0});
            match (method, route) {
                ("GET", "/v1/me") => (200, json!({"me": {"id": "mem_1", "handle": "james", "workspaces": [{"id": "ws_1"}]}})),
                ("GET", "/v1/workspaces/ws_1/channels") => {
                    let mut all = vec![general, airlane];
                    all.extend(made.lock().unwrap().iter().cloned());
                    (200, json!({"channels": all}))
                }
                ("GET", "/v1/workspaces/ws_1/threads") => (200, json!({"threads": [
                    {"id": "ch_1", "channel": {"id": "grp_1"}, "title": "Welcome", "lastPostAt": "2026-11-07T08:00:00Z"}]})),
                ("POST", "/v1/workspaces/ws_1/threads") => {
                    if req["channel"]["id"] != "grp_1" {
                        return (404, json!({"error": {"code": "not_found", "message": "no such channel"}}));
                    }
                    (201, json!({"channel": {"id": "ch_77", "channel": {"id": "grp_1"}, "title": req["title"],
                        "lastPostAt": "2026-11-07T09:00:00Z"}}))
                }
                ("POST", "/v1/workspaces/ws_1/channels") => {
                    let name = req["name"].as_str().unwrap_or("").to_lowercase().replace(' ', "-");
                    if name == "general" {
                        return (409, json!({"error": {"code": "conflict", "message": "#general already exists"}}));
                    }
                    let c = json!({"id": "grp_40", "kind": "KIND_CHANNEL", "name": name, "topic": req["topic"], "threadCount": 0});
                    made.lock().unwrap().push(c.clone());
                    (201, json!({"channel": c}))
                }
                ("POST", "/v1/workspaces/ws_1/dms:open") => match req["members"][0]["name"].as_str() {
                    Some("airlane") => (200, json!({"channel": airlane})),
                    Some("velocity") => {
                        let c = json!({"id": "grp_41", "kind": "KIND_DM", "members": [{"id": "mem_5", "name": "velocity"}], "threadCount": 0});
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
    fn a_thread_goes_to_core_as_swift_sends_it_and_is_there_to_open_at_once() {
        let (mut b, seen) = loaded();
        until("#general's threads", || b.threads("grp_1").len() == 1);
        let before = lists(&seen);
        let t = b.start_thread("grp_1", "Launch plan", "Who's on it?").expect("core made it");
        assert_eq!((t.id.as_str(), t.title.as_str()), ("ch_77", "Launch plan"));
        let req = &asked(&seen, "/v1/workspaces/ws_1/threads")[0];
        assert_eq!(req["channel"]["id"], "grp_1");
        assert_eq!(req["title"], "Launch plan");
        assert_eq!(req["blocks"], json!([{"text": {"markdown": "Who's on it?"}}]));
        assert_eq!(req["requestId"].as_str().map(str::len), Some(32), "a retry's key: {req}");
        // in the cache at once, first in its channel
        assert_eq!(b.threads("grp_1")[0].id, "ch_77");
        until("ListChannels again", || lists(&seen) > before);
        // a title alone: no blocks
        b.start_thread("grp_1", "Just a title", "").unwrap();
        let req = &asked(&seen, "/v1/workspaces/ws_1/threads")[1];
        assert_eq!(req["blocks"], json!([]));
        assert_ne!(req["requestId"], asked(&seen, "/v1/workspaces/ws_1/threads")[0]["requestId"], "each its own");
    }

    #[test]
    fn a_refused_thread_says_why_in_cores_words() {
        let (mut b, _seen) = loaded();
        assert_eq!(b.start_thread("grp_9", "A", "b").unwrap_err(), "no such channel");
    }

    #[test]
    fn a_channel_goes_with_its_name_and_topic_and_a_taken_name_is_refused() {
        let (mut b, seen) = loaded();
        let before = lists(&seen);
        let c = b.create_channel("Look Dev", Some("Looks")).expect("core made it");
        assert_eq!((c.id.as_str(), c.name.as_deref(), c.topic.as_deref()), ("grp_40", Some("look-dev"), Some("Looks")));
        let req = &asked(&seen, "/v1/workspaces/ws_1/channels")[0];
        assert_eq!((&req["name"], &req["topic"]), (&json!("Look Dev"), &json!("Looks")), "as typed: core names it");
        assert!(b.channels().iter().any(|x| x.id == "grp_40"), "in the cache at once");
        until("ListChannels again", || lists(&seen) > before);
        until("the list with it", || b.channels().len() == 3);
        // no topic: none sent
        let _ = b.create_channel("ideas", None);
        let req = &asked(&seen, "/v1/workspaces/ws_1/channels")[1];
        assert_eq!((&req["name"], req.get("topic")), (&json!("ideas"), None));
        // taken
        assert_eq!(b.create_channel("general", None).unwrap_err(), "#general already exists");
    }

    #[test]
    fn a_dm_is_the_one_core_has_or_a_new_one_and_a_stranger_is_refused() {
        let (mut b, seen) = loaded();
        assert_eq!(b.open_dm("airlane").unwrap().id, "grp_11");
        assert_eq!(asked(&seen, "/v1/workspaces/ws_1/dms:open")[0]["members"], json!([{"name": "airlane"}]));
        assert_eq!(b.channels().len(), 2, "the one you had");
        let dm = b.open_dm("@velocity").unwrap();
        assert_eq!(dm.id, "grp_41");
        assert_eq!(asked(&seen, "/v1/workspaces/ws_1/dms:open")[1]["members"], json!([{"name": "velocity"}]), "no @");
        assert!(b.channels().iter().any(|c| c.id == "grp_41"));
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
