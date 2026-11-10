//! The Inbox, Needs you, Asked of you and Needs you's records item by item (VEL-82, VEL-68), as the Mac app reads them:
//! ListInbox's and ListNeedsYou's items (which `attention` reads, keeping their threads for the lists), and ListAsked
//! and ListNeedRecords, read beside them (`more`), so the first load waits no longer. Each item is kept as next_board::notify has
//! it, with its names from core's `linked`, else from the threads and channels here. A needs_you.changed reads them all
//! again, as a post that lands does.

use next_board::notify::{Item, Record, Why, item};
use next_board::pb;
use pointman_client::Client;
use serde_json::json;

use super::{Shared, State, call, find};

/// What's kept.
#[derive(Default)]
pub(crate) struct Kept {
    /// core's inbox, newest first; None until core has first answered
    pub inbox: Option<Vec<Item>>,
    /// Asked of you, oldest first
    pub asked: Vec<Item>,
    /// Needs you's posts, newest first
    pub needs: Vec<Item>,
    /// Needs you's records, newest first; None until core has first answered
    pub records: Option<Vec<Record>>,
}

/// Asked of you and the records, as core answered each.
pub(crate) type More = (Result<pb::ListAskedResponse, String>, Result<pb::ListNeedRecordsResponse, String>);

/// Reads Asked of you and the records, both at once.
pub(crate) fn more(client: &Client) -> More {
    std::thread::scope(|s| {
        let (c1, c2) = (client.clone(), client.clone());
        let asked = s.spawn(move || call::<pb::ListAskedResponse>(&c1, "ListAsked", json!({})));
        let records = s.spawn(move || call::<pb::ListNeedRecordsResponse>(&c2, "ListNeedRecords", json!({})));
        (asked.join().unwrap(), records.join().unwrap())
    })
}

/// Keeps `inbox` and `needs` (read by `attention`) item by item, and Asked of you and the records (`more`). One of
/// those two that failed keeps what was read before; the inbox and Needs you are kept whatever they did.
pub(crate) fn keep(shared: &Shared, inbox: &pb::ListInboxResponse, needs: &pb::ListNeedsYouResponse, (asked, records): More) {
    let mut st = shared.state.lock().unwrap();
    let empty = pb::Linked::default();
    let linked = inbox.linked.as_option().unwrap_or(&empty);
    let got: Vec<Item> = inbox
        .items
        .iter()
        .filter_map(|i| Some(of(&st, i.post.as_option()?, Why::of_inbox(i.why.to_i32()), i.unread, i.alert, linked)))
        .collect();
    let linked = needs.linked.as_option().unwrap_or(&empty);
    let needs: Vec<Item> =
        needs.items.iter().filter_map(|i| Some(of(&st, i.post.as_option()?, Why::of_needs(i.kind.to_i32()), false, false, linked))).collect();
    st.attention.inbox = Some(got);
    st.attention.needs = needs;
    if let Ok(asked) = asked {
        let linked = asked.linked.as_option().unwrap_or(&empty);
        st.attention.asked =
            asked.items.iter().filter_map(|i| Some(of(&st, i.post.as_option()?, Why::of_needs(i.kind.to_i32()), false, false, linked))).collect();
    }
    if let Ok(records) = records {
        let linked = records.linked.as_option().unwrap_or(&empty);
        st.attention.records = Some(records.need_records.iter().map(|r| Record::of(r, linked)).collect());
    }
    drop(st);
    shared.changed();
}

/// `post` as an item, its thread and channels as they're cached here where core's `linked` doesn't name them.
fn of(st: &State, post: &pb::Post, why: Why, unread: bool, alert: bool, linked: &pb::Linked) -> Item {
    let thread = post.thread.as_option().map(|t| t.id.as_str()).filter(|t| !t.is_empty()).and_then(|t| find(st, t));
    item(post, why, unread, alert, linked, thread, &st.channels)
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use next_board::Board;
    use next_board::notify::{RecordState, Why};
    use serde_json::json;

    use crate::LiveBoard;

    fn wait_for(what: &str, mut ok: impl FnMut() -> bool) {
        let end = std::time::Instant::now() + Duration::from_secs(30);
        while !ok() {
            assert!(std::time::Instant::now() < end, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// A stand-in core with an inbox of a mention and a reply, a decision in Needs you, a question asked of you and a
    /// record blocked on you: the board keeps each as its row says it, with names from core's `linked`.
    #[test]
    fn the_board_keeps_each_item_and_why_its_there() {
        let paths: Arc<Mutex<Vec<String>>> = Arc::default();
        let seen = paths.clone();
        let post = |id: &str, thread: &str, author: &str, words: &str| {
            json!({"id": id, "thread": {"id": thread}, "author": {"id": author}, "createdAt": "2026-11-10T15:00:00Z",
                   "blocks": [{"id": "block_1", "text": {"markdown": words}}]})
        };
        let linked = json!({"members": [{"id": "mem_7", "kind": "KIND_AGENT", "handle": "velocity", "name": "Velocity"}],
                            "threads": [{"id": "thr_3", "title": "Planning", "channel": {"id": "ch_2"}}],
                            "channels": [{"id": "ch_2", "kind": "KIND_CHANNEL", "name": "pm-velocity"}]});
        let (url, _) = next_device::stand_in::core(move |method, path, _| {
            let path = path.split('?').next().unwrap().to_string();
            seen.lock().unwrap().push(format!("{method} {path}"));
            match (method, path.as_str()) {
                ("GET", "/v1/me") => (200, json!({"me": {"id": "mem_1", "handle": "james", "workspaces": [{"id": "ws_1"}]}})),
                ("GET", p) if p.ends_with("/inbox") => (200, json!({"unread": 1, "linked": linked, "items": [
                    {"post": post("post_12", "thr_3", "mem_7", "@james look"), "why": "WHY_MENTION", "unread": true, "alert": true},
                    {"post": post("post_11", "thr_3", "mem_7", "Thanks"), "why": "WHY_REPLY"}]})),
                ("GET", p) if p.ends_with("/needsYou") => (200, json!({"linked": linked, "items": [
                    {"kind": "KIND_DECISION", "post": post("post_10", "thr_3", "mem_7", "Pick one")}]})),
                ("GET", p) if p.ends_with("/asked") => (200, json!({"linked": linked, "items": [
                    {"kind": "KIND_QUESTION", "post": post("post_9", "thr_3", "mem_7", "Which?")}]})),
                ("GET", p) if p.ends_with("/needRecords") => (200, json!({"needRecords": [
                    {"id": "mac-m4/sessions/scene/perm", "state": "STATE_BLOCKED", "kind": "KIND_PERMISSION", "alert": true, "version": 2}]})),
                _ => (200, json!({})),
            }
        });
        let b = LiveBoard::open(&url, "tok");
        wait_for("the records", || b.need_records().is_some());
        let inbox = b.inbox_items().expect("core answered");
        assert_eq!(inbox.iter().map(|i| (i.post.as_str(), i.why, i.unread, i.alert)).collect::<Vec<_>>(),
            [("post_12", Why::Mention, true, true), ("post_11", Why::Reply, false, false)]);
        assert_eq!((inbox[0].author_name.as_str(), inbox[0].thread_title.as_str(), inbox[0].kind()), ("Velocity", "Planning", "Mentioned you in #pm-velocity".into()));
        assert_eq!(b.needs_items().iter().map(|i| (i.post.as_str(), i.why)).collect::<Vec<_>>(), [("post_10", Why::Decision)]);
        assert_eq!(b.asked_items().iter().map(|i| (i.post.as_str(), i.why)).collect::<Vec<_>>(), [("post_9", Why::Question)]);
        let r = &b.need_records().unwrap()[0];
        assert_eq!((r.state, r.alert, r.agent().as_deref(), r.machine().as_deref()), (RecordState::Blocked, true, Some("scene"), Some("mac-m4")));
        let paths = paths.lock().unwrap();
        for p in ["/inbox", "/needsYou", "/asked", "/needRecords"] {
            assert!(paths.iter().any(|x| x.ends_with(p)), "{p} read: {paths:?}");
        }
    }

    /// Asked of you and the records that core turns down don't take the inbox with them.
    #[test]
    fn the_inbox_is_kept_when_asked_of_you_fails() {
        let (url, _) = next_device::stand_in::core(|method, path, _| match (method, path.split('?').next().unwrap()) {
            ("GET", "/v1/me") => (200, json!({"me": {"id": "mem_1", "handle": "james", "workspaces": [{"id": "ws_1"}]}})),
            ("GET", p) if p.ends_with("/inbox") => (200, json!({"items": [
                {"post": {"id": "post_5", "thread": {"id": "thr_1"}}, "why": "WHY_DM", "unread": true, "alert": true}]})),
            ("GET", p) if p.ends_with("/asked") || p.ends_with("/needRecords") => (500, json!({"error": {"message": "down"}})),
            _ => (200, json!({})),
        });
        let b = LiveBoard::open(&url, "tok");
        wait_for("the inbox", || b.inbox_items().is_some_and(|i| !i.is_empty()));
        assert_eq!(b.inbox_items().unwrap()[0].why, Why::Dm);
        assert!(b.asked_items().is_empty() && b.need_records().is_none(), "nothing read: none, not an empty list");
    }
}
