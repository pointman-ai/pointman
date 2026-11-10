//! The Inbox, Needs you, Asked of you and Needs you's records item by item (VEL-82, VEL-68), as the Mac app reads them:
//! ListInbox's and ListNeedsYou's items (which `attention` reads, keeping their threads for the lists), and ListAsked
//! and ListNeedRecords, read beside them (`more`), so the first load waits no longer. Each item is kept as next_board::notify has
//! it, with its names from core's `linked`, else from the threads and channels here. A needs_you.changed reads them all
//! again, as a post that lands does.
//!
//! A Needs you banner's Mark Complete and Dismiss (`clear`) take its post off Needs you and Asked of you at once, then
//! tell core (ClearNeedsYou), on the writer with the other writes; one core turns down is put back.

use std::sync::Arc;

use next_board::notify::{Item, Record, Why, item};
use next_board::pb;
use pointman_client::Client;
use serde_json::json;

use super::{Shared, State, call, find, writes};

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

/// Takes `post` off Needs you and Asked of you here at once, then core (ClearNeedsYou {post, reason}). One core turns
/// down is put back where it was, unless it's back already, and says so ("It wasn't marked complete: …", Swift's
/// words); one core says isn't there (its 404) is off all the same.
pub(crate) fn clear(shared: &Arc<Shared>, client: &Client, post: &str, dismissed: bool) -> Result<(), String> {
    let was = {
        let mut st = shared.state.lock().unwrap();
        let take = |list: &mut Vec<Item>| list.iter().position(|i| i.post == post).map(|ix| (ix, list.remove(ix)));
        (take(&mut st.attention.needs), take(&mut st.attention.asked))
    };
    shared.changed();
    let p = post.to_string();
    writes::send(shared, client, writes::Job {
        method: "ClearNeedsYou",
        req: json!({"post": {"id": post}, "reason": if dismissed { "REASON_DISMISSED" } else { "REASON_COMPLETE" }}),
        late: None,
        back: Box::new(move |st, e| {
            if writes::not_found(e) {
                return None;
            }
            let put = |list: &mut Vec<Item>, was: Option<(usize, Item)>| {
                if let Some((ix, i)) = was
                    && !list.iter().any(|x| x.post == p)
                {
                    list.insert(ix.min(list.len()), i);
                }
            };
            put(&mut st.attention.needs, was.0);
            put(&mut st.attention.asked, was.1);
            Some(format!("{}: {}", if dismissed { "It wasn't dismissed" } else { "It wasn't marked complete" }, writes::words(e)))
        }),
        took: Box::new(|_, _| {}),
    });
    Ok(())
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

    /// Mark Complete and Dismiss under a Needs you banner: the post leaves Needs you and Asked of you at once, core is
    /// told with the reason; one core turns down comes back, saying why.
    #[test]
    fn clearing_needs_you_takes_it_off_then_tells_core_and_a_refusal_puts_it_back() {
        let sent: Arc<Mutex<Vec<serde_json::Value>>> = Arc::default();
        let seen = sent.clone();
        let (url, _) = next_device::stand_in::core(move |method, path, body| {
            let path = path.split('?').next().unwrap().to_string();
            match (method, path.as_str()) {
                ("GET", "/v1/me") => (200, json!({"me": {"id": "mem_1", "handle": "james", "workspaces": [{"id": "ws_1"}]}})),
                ("GET", p) if p.ends_with("/needsYou") => (200, json!({"items": [
                    {"kind": "KIND_DECISION", "post": {"id": "post_10", "thread": {"id": "thr_3"}}},
                    {"kind": "KIND_DECISION", "post": {"id": "post_11", "thread": {"id": "thr_3"}}}]})),
                ("GET", p) if p.ends_with("/asked") => (200, json!({"items": [
                    {"kind": "KIND_QUESTION", "post": {"id": "post_10", "thread": {"id": "thr_3"}}}]})),
                ("POST", p) => {
                    let said = json!({"path": p, "body": body});
                    seen.lock().unwrap().push(said.clone());
                    if said.to_string().contains("post_11") { (500, json!({"error": {"message": "core is down"}})) } else { (200, json!({})) }
                }
                _ => (200, json!({})),
            }
        });
        let mut b = LiveBoard::open(&url, "tok");
        wait_for("Needs you", || b.needs_items().len() == 2 && b.asked_items().len() == 1);
        b.clear_needs_you("post_10", true).unwrap();
        assert_eq!(b.needs_items().iter().map(|i| i.post.as_str()).collect::<Vec<_>>(), ["post_11"], "off at once");
        assert!(b.asked_items().is_empty(), "off Asked of you too");
        wait_for("core told", || !sent.lock().unwrap().is_empty());
        let first = sent.lock().unwrap()[0].clone();
        assert!(first.to_string().contains("post_10") && first.to_string().contains("REASON_DISMISSED"), "{first}");
        // core turns one down: it's back where it was, and the app hears why
        b.clear_needs_you("post_11", false).unwrap();
        assert!(b.needs_items().is_empty());
        wait_for("put back", || b.needs_items().len() == 1);
        assert_eq!(b.needs_items()[0].post, "post_11");
        let said = b.take_refused();
        assert!(said.iter().any(|l| l.starts_with("It wasn't marked complete")), "{said:?}");
    }

    /// A scratch-thread board sends no clear for a post outside its thread.
    #[test]
    fn a_scratch_board_withholds_a_clear_outside_its_thread() {
        let (url, _) = next_device::stand_in::core(|method, path, _| match (method, path.split('?').next().unwrap()) {
            ("GET", "/v1/me") => (200, json!({"me": {"id": "mem_1", "handle": "james", "workspaces": [{"id": "ws_1"}]}})),
            ("GET", p) if p.ends_with("/posts/post_10") => (200, json!({"post": {"id": "post_10", "thread": {"id": "thr_3"}}})),
            _ => (200, json!({})),
        });
        let mut b = LiveBoard::open(&url, "tok").with_writes(pointman_client::Writes::Thread("thr_43983".into()));
        let got = b.clear_needs_you("post_10", false);
        assert!(got.as_ref().is_err_and(|why| why.contains("thr_43983")), "{got:?}");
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
