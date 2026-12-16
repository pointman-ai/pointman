//! Your sidebar's groups and your channels on core (MB-821; next_board::sidebar_groups): ListGroups, then CreateGroup,
//! UpdateGroup, DeleteGroup and MoveChannel; a channel's rename (UpdateChannel), archive and restore, join and leave,
//! Mark Read (UpdateChannelReadState), and Browse channels (BrowseChannels). Each write shows here at once, then goes on
//! the writer (writes.rs); one core turns down is put back, its line waiting for the app. Making a group waits for
//! core's answer, as making a channel does (create.rs): only core knows its id. Joining shows when core answers.

use std::sync::Arc;

use next_board::sidebar_groups::{self as sg, Spot};
use next_board::{Channel, Group, ListLoad, pb};
use pointman_client::Client;
use serde_json::Value;

use crate::writes::{Back, Job, not_found, send, words};
use crate::{Shared, State, Want, call_as, failed};

/// What's kept of your groups and of Browse channels.
#[derive(Default)]
pub(crate) struct Kept {
    pub(crate) groups: Vec<Group>,
    /// how the last ListGroups went; None: core hasn't answered yet
    pub(crate) load: Option<ListLoad>,
    /// Browse's last answer, for the words asked: the channels you're not in, and how it went
    pub(crate) browse: Option<(String, Vec<Channel>, ListLoad)>,
}

/// ListGroups: yours, in your order.
pub(crate) fn list(shared: &Shared, client: &Client) -> Result<(), String> {
    let got: pb::ListGroupsResponse = call_as(client, "ListGroups", serde_json::json!({})).map_err(|e| {
        shared.state.lock().unwrap().sidebar.load = Some(failed(&e));
        e.to_string()
    })?;
    let mut st = shared.state.lock().unwrap();
    st.sidebar.groups = got.groups;
    st.sidebar.load = Some(ListLoad::Loaded);
    Ok(())
}

/// BrowseChannels for `query`: the channels you're not in, newest first (its first page: the words narrow it).
pub(crate) fn browse_now(shared: &Shared, client: &Client, query: &str) -> Result<(), String> {
    let got: Result<pb::BrowseChannelsResponse, _> = call_as(client, "BrowseChannels", sg::browse_request(query, None));
    let mut st = shared.state.lock().unwrap();
    // another query asked since: this answer isn't its
    if st.sidebar.browse.as_ref().is_some_and(|(q, ..)| q != query) {
        return Ok(());
    }
    match got {
        Ok(got) => {
            st.sidebar.browse = Some((query.to_string(), got.channels, ListLoad::Loaded));
            Ok(())
        }
        Err(e) => {
            // what it showed stays, with why under it
            let kept = st.sidebar.browse.take().map(|(_, c, _)| c).unwrap_or_default();
            st.sidebar.browse = Some((query.to_string(), kept, failed(&e)));
            Err(e.to_string())
        }
    }
}

/// Browse's words: asked of core unless they're the ones it has or is asking (what was shown stays until they come).
pub(crate) fn browse(shared: &Shared, query: &str) {
    let query = query.trim();
    {
        let mut st = shared.state.lock().unwrap();
        if st.sidebar.browse.as_ref().is_some_and(|(q, _, load)| q == query && !matches!(load, ListLoad::Failed { .. })) {
            return;
        }
        let kept = st.sidebar.browse.take().map(|(_, c, _)| c).unwrap_or_default();
        st.sidebar.browse = Some((query.to_string(), kept, ListLoad::Loading));
    }
    shared.changed();
    shared.want(Want::Browse(query.to_string()));
}

/// What Browse has for `query`: None until core has answered it.
pub(crate) fn browsed(shared: &Shared, query: &str) -> Option<Vec<Channel>> {
    let st = shared.state.lock().unwrap();
    st.sidebar.browse.as_ref().filter(|(q, _, load)| q == query.trim() && !matches!(load, ListLoad::Loading)).map(|(_, c, _)| c.clone())
}

pub(crate) fn browse_load(shared: &Shared, query: &str) -> ListLoad {
    let st = shared.state.lock().unwrap();
    st.sidebar.browse.as_ref().filter(|(q, ..)| q == query.trim()).map_or(ListLoad::Loading, |(_, _, load)| load.clone())
}

/// Browse read again the next time it's shown.
pub(crate) fn browse_stale(shared: &Shared) {
    shared.state.lock().unwrap().sidebar.browse = None;
}

/// Your groups changed here at once, then one call; as they were if core turns it down and nothing changed them since.
fn change(shared: &Arc<Shared>, client: &Client, method: &'static str, req: Value, line: &'static str, f: impl FnOnce(&mut Vec<Group>)) -> Result<(), String> {
    let (was, now) = {
        let mut st = shared.state.lock().unwrap();
        let was = st.sidebar.groups.clone();
        f(&mut st.sidebar.groups);
        (was, st.sidebar.groups.clone())
    };
    if was == now {
        return Ok(());
    }
    shared.changed();
    send(shared, client, Job {
        method,
        req,
        late: None,
        back: Box::new(move |st, e| {
            if st.sidebar.groups == now {
                st.sidebar.groups = was;
            }
            Some(format!("{line}: {}", words(e)))
        }),
        took: Box::new(|_, _| {}),
    });
    Ok(())
}

/// CreateGroup, last: the group as core made it, or its words.
pub(crate) fn create_group(shared: &Shared, client: &Client, name: &str) -> Result<Group, String> {
    let name = sg::checked(name, "group")?;
    let made: pb::CreateGroupResponse = call_as(client, "CreateGroup", serde_json::json!({"name": name})).map_err(|e| match failed(&e) {
        ListLoad::Failed { why, .. } => why,
        _ => sg::GROUP_REFUSED.into(),
    })?;
    let group = made.group.into_option().ok_or("Core's answer had no group.")?;
    let mut st = shared.state.lock().unwrap();
    if !st.sidebar.groups.iter().any(|g| g.id == group.id) {
        st.sidebar.groups.push(group.clone());
    }
    drop(st);
    shared.changed();
    Ok(group)
}

pub(crate) fn rename_group(shared: &Arc<Shared>, client: &Client, group: &str, name: &str) -> Result<(), String> {
    let name = sg::checked(name, "group")?;
    change(shared, client, "UpdateGroup", sg::rename_group_request(group, &name), sg::GROUP_RENAME_REFUSED, |gs| {
        if let Some(g) = gs.iter_mut().find(|g| g.id == group) {
            g.name = name.clone();
        }
    })
}

pub(crate) fn fold_group(shared: &Arc<Shared>, client: &Client, group: &str, folded: bool) -> Result<(), String> {
    change(shared, client, "UpdateGroup", sg::fold_request(group, folded), sg::FOLD_REFUSED, |gs| {
        if let Some(g) = gs.iter_mut().find(|g| g.id == group) {
            g.folded = folded;
        }
    })
}

pub(crate) fn delete_group(shared: &Arc<Shared>, client: &Client, group: &str) -> Result<(), String> {
    change(shared, client, "DeleteGroup", sg::group_request(group), sg::GROUP_DELETE_REFUSED, |gs| gs.retain(|g| g.id != group))
}

pub(crate) fn move_group(shared: &Arc<Shared>, client: &Client, group: &str, after: Option<&str>) -> Result<(), String> {
    change(shared, client, "UpdateGroup", sg::move_group_request(group, after), sg::GROUP_MOVE_REFUSED, |gs| sg::place_group(gs, group, after))
}

pub(crate) fn move_channel(shared: &Arc<Shared>, client: &Client, channel: &str, group: Option<&str>, after: Option<&str>) -> Result<(), String> {
    let spot = Spot { group: group.map(str::to_string), after: after.map(str::to_string) };
    change(shared, client, "MoveChannel", sg::move_request(channel, &spot), sg::MOVE_REFUSED, |gs| sg::place(gs, channel, &spot))
}

/// Its new name at once, then UpdateChannel; the old one back if core turns it down and it's still this one.
pub(crate) fn rename(shared: &Arc<Shared>, client: &Client, channel: &str, typed: &str) -> Result<(), String> {
    let name = sg::checked(typed, "channel")?;
    let was = {
        let mut st = shared.state.lock().unwrap();
        let c = st.channels.iter_mut().find(|c| c.id == channel).ok_or("That channel isn't loaded here")?;
        std::mem::replace(&mut c.name, Some(name.clone()))
    };
    shared.changed();
    let id = channel.to_string();
    send(shared, client, Job {
        method: "UpdateChannel",
        req: sg::rename_request(channel, &name),
        late: None,
        back: Box::new(move |st, e| {
            if let Some(c) = st.channels.iter_mut().find(|c| c.id == id && c.name.as_deref() == Some(name.as_str())) {
                c.name = was;
            }
            Some(format!("{}: {}", sg::RENAME_REFUSED, words(e)))
        }),
        took: Box::new(|_, _| {}),
    });
    Ok(())
}

/// Off your list at once, then the call; back where it was if core turns it down.
fn take_off(shared: &Arc<Shared>, client: &Client, channel: &str, method: &'static str, line: &'static str) -> Result<(), String> {
    let (at, gone) = {
        let mut st = shared.state.lock().unwrap();
        let at = st.channels.iter().position(|c| c.id == channel).ok_or("That channel isn't loaded here")?;
        (at, st.channels.remove(at))
    };
    shared.changed();
    let back: Back = Box::new(move |st, e| {
        if not_found(e) || st.channels.iter().any(|c| c.id == gone.id) {
            return None;
        }
        st.channels.insert(at.min(st.channels.len()), gone);
        Some(format!("{line}: {}", words(e)))
    });
    send(shared, client, Job { method, req: sg::channel_request(channel), late: None, back, took: Box::new(|_, _| {}) });
    Ok(())
}

pub(crate) fn archive(shared: &Arc<Shared>, client: &Client, channel: &str) -> Result<(), String> {
    take_off(shared, client, channel, "ArchiveChannel", sg::ARCHIVE_REFUSED)
}

/// Out of it: it leaves your sidebar, and its group. Posting there puts you back in.
pub(crate) fn leave(shared: &Arc<Shared>, client: &Client, channel: &str) -> Result<(), String> {
    browse_stale(shared);
    take_off(shared, client, channel, "LeaveChannel", sg::LEAVE_REFUSED)
}

/// On your list once core answers, as it answers it: RestoreChannel and JoinChannel.
fn put_on(shared: &Arc<Shared>, client: &Client, channel: &str, method: &'static str, line: &'static str) -> Result<(), String> {
    send(shared, client, Job {
        method,
        req: sg::channel_request(channel),
        late: None,
        back: Box::new(move |_, e| Some(format!("{line}: {}", words(e)))),
        took: Box::new(|st, v| {
            let Some(c) = v.get("channel").cloned().and_then(|c| serde_json::from_value::<Channel>(c).ok()) else { return };
            if let Some((_, list, _)) = &mut st.sidebar.browse {
                list.retain(|x| x.id != c.id);
            }
            match st.channels.iter_mut().find(|x| x.id == c.id) {
                Some(x) => *x = c,
                None => st.channels.insert(0, c),
            }
        }),
    });
    Ok(())
}

pub(crate) fn restore(shared: &Arc<Shared>, client: &Client, channel: &str) -> Result<(), String> {
    put_on(shared, client, channel, "RestoreChannel", sg::RESTORE_REFUSED)
}

pub(crate) fn join(shared: &Arc<Shared>, client: &Client, channel: &str) -> Result<(), String> {
    put_on(shared, client, channel, "JoinChannel", sg::JOIN_REFUSED)
}

/// Its badge and its threads' unread gone at once, then UpdateChannelReadState with no post and `threads`: the whole
/// channel and every thread of it you follow, so a mention in one doesn't bring the badge back (MB-1138). Opening a
/// channel (Want::Read) leaves its threads unread.
pub(crate) fn read(shared: &Arc<Shared>, client: &Client, channel: &str) -> Result<(), String> {
    {
        let mut st = shared.state.lock().unwrap();
        let st = &mut *st;
        if let Some(c) = st.channels.iter_mut().find(|c| c.id == channel) {
            c.unread = 0;
            c.mentions = 0;
        }
        let sides = st.sides.values_mut().filter(|s| s.thread == channel).map(|s| &mut s.activity);
        for a in st.activity.get_mut(channel).into_iter().chain(sides).flat_map(|l| l.iter_mut()) {
            if let Some(t) = a.thread.as_option_mut() {
                t.unread = 0;
            }
        }
    }
    shared.changed();
    let mut req = sg::channel_request(channel);
    req["threads"] = true.into();
    send(shared, client, Job {
        method: "UpdateChannelReadState",
        req,
        late: None,
        back: Box::new(|_, e| Some(format!("{}: {}", sg::READ_REFUSED, words(e)))),
        took: Box::new(|_, _| {}),
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use next_board::Board;
    use next_board::sidebar_groups::{group_of, ids};
    use serde_json::{Value, json};

    use crate::LiveBoard;

    fn wait_for(what: &str, mut ok: impl FnMut() -> bool) {
        let end = std::time::Instant::now() + Duration::from_secs(30);
        while !ok() {
            assert!(std::time::Instant::now() < end, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    type Sent = Arc<Mutex<Vec<(String, String, Value)>>>;

    /// A stand-in core with two channels of yours, one to browse, and a group; it notes every write and turns down a name
    /// "refused". A join and a new group are in its next lists, as a real core's (the board lists again whenever its
    /// stream breaks, and this one has no stream, so it breaks often).
    fn core() -> (String, Sent) {
        let sent: Sent = Arc::default();
        let seen = sent.clone();
        let yours = Mutex::new(vec!["ch_2".to_string(), "ch_3".to_string()]);
        // ch_2 has an @ for you in a thread: core counts it until its threads are read too (MB-1138)
        let threads_read = std::sync::atomic::AtomicBool::new(false);
        let groups = Mutex::new(vec![json!({"id": "grp_1", "name": "Work", "channels": [{"id": "ch_3"}], "folded": true})]);
        let (url, _) = next_device::stand_in::core(move |method, path, body| {
            let path = path.split('?').next().unwrap().to_string();
            let mentions = if threads_read.load(std::sync::atomic::Ordering::SeqCst) { 0 } else { 1 };
            let channel = |id: &str| json!({"id": id, "kind": "KIND_CHANNEL", "name": format!("Channel {id}"),
                                            "mentions": if id == "ch_2" { mentions } else { 0 }});
            match (method, path.as_str()) {
                ("GET", "/v1/me") => (200, json!({"me": {"id": "mem_1", "handle": "james", "workspaces": [{"id": "ws_1"}]}})),
                ("GET", "/v1/workspaces/ws_1/channels") => {
                    seen.lock().unwrap().push(("GET".into(), path.clone(), Value::Null));
                    let list: Vec<Value> = yours.lock().unwrap().iter().map(|id| channel(id)).collect();
                    (200, json!({"channels": list}))
                }
                ("GET", "/v1/workspaces/ws_1/groups") => (200, json!({"groups": groups.lock().unwrap().clone()})),
                ("POST", p) if p.ends_with("/channels:browse") => (200, json!({"channels": [channel("ch_9")]})),
                ("GET", _) => (200, json!({})),
                (m, p) => {
                    let refused = body.to_string().contains("refused");
                    let answer = if refused {
                        (422, json!({"error": {"code": "invalid_request", "message": "not that name"}}))
                    } else if p.ends_with("/groups") {
                        let made = json!({"id": "grp_2", "name": body["name"], "channels": [], "folded": false});
                        groups.lock().unwrap().push(made.clone());
                        (200, json!({"group": made}))
                    } else if p.ends_with("/channels/ch_2/readState") {
                        threads_read.store(body["threads"] == true, std::sync::atomic::Ordering::SeqCst);
                        (200, json!({}))
                    } else if p.ends_with(":join") {
                        yours.lock().unwrap().push("ch_9".into());
                        (200, json!({"channel": channel("ch_9")}))
                    } else {
                        (200, json!({}))
                    };
                    seen.lock().unwrap().push((m.to_string(), p.to_string(), body.clone()));
                    answer
                }
            }
        });
        (url, sent)
    }

    fn open() -> (LiveBoard, Sent) {
        let (url, sent) = core();
        let b = LiveBoard::open(&url, "tok");
        wait_for("your channels and groups", || b.channels().len() == 2 && b.groups().len() == 1);
        (b, sent)
    }

    #[test]
    fn your_groups_are_cores() {
        let (b, _) = open();
        let g = &b.groups()[0];
        assert_eq!((g.id.as_str(), g.name.as_str(), g.folded), ("grp_1", "Work", true));
        assert_eq!(ids(g).collect::<Vec<_>>(), ["ch_3"]);
    }

    #[test]
    fn a_channel_moves_at_once_then_core_is_told() {
        let (mut b, sent) = open();
        b.move_channel("ch_2", Some("grp_1"), Some("ch_3")).unwrap();
        assert_eq!(ids(&b.groups()[0]).collect::<Vec<_>>(), ["ch_3", "ch_2"], "at once");
        wait_for("core told", || sent.lock().unwrap().iter().any(|(m, p, _)| m == "POST" && p.ends_with("/channels/ch_2:move")));
    }

    #[test]
    fn a_new_group_shows_as_core_made_it() {
        let (mut b, _) = open();
        let made = b.create_group(" Ops ").unwrap();
        assert_eq!((made.id.as_str(), made.name.as_str()), ("grp_2", "Ops"));
        assert!(b.groups().iter().any(|g| g.id == "grp_2"), "at once");
        assert_eq!(b.create_group("refused").unwrap_err(), "not that name", "core's words");
    }

    #[test]
    fn a_rename_core_turns_down_is_put_back_with_its_words() {
        let (mut b, _) = open();
        b.rename_group("grp_1", "refused").unwrap();
        assert_eq!(b.groups()[0].name, "refused", "at once");
        let mut lines = vec![];
        wait_for("the refusal", || {
            lines.extend(b.take_refused());
            !lines.is_empty()
        });
        assert!(lines.iter().any(|l| l.starts_with("Couldn't rename the group")), "{lines:?}");
        wait_for("put back", || b.groups()[0].name == "Work");
    }

    #[test]
    fn mark_read_reads_its_threads_so_the_badge_stays_gone() {
        let (mut b, sent) = open();
        let at = |b: &LiveBoard| b.channels().iter().find(|c| c.id == "ch_2").map(|c| c.mentions);
        wait_for("its @", || at(&b) == Some(1));
        b.read_channel("ch_2").unwrap();
        assert_eq!(at(&b), Some(0), "at once");
        let told = |n: usize| {
            let sent = sent.lock().unwrap();
            let read = sent.iter().position(|(_, p, x)| p.ends_with("/channels/ch_2/readState") && x["threads"] == true);
            read.is_some_and(|i| sent[i..].iter().filter(|(m, _, _)| m == "GET").count() >= n)
        };
        wait_for("core told, threads too", || told(0));
        // two loads: the second list is asked only once the first is in
        for n in 1..=2 {
            b.refresh();
            wait_for("core's next list", || told(n));
        }
        assert_eq!(at(&b), Some(0), "still 0 after core's next lists");
    }

    #[test]
    fn a_channel_joined_from_browse_is_yours() {
        let (mut b, _) = open();
        b.browse("");
        wait_for("browse", || b.browsed("").is_some_and(|l| l.iter().any(|c| c.id == "ch_9")));
        b.join_channel("ch_9").unwrap();
        wait_for("it's yours", || b.channels().iter().any(|c| c.id == "ch_9"));
        assert!(group_of(&b.groups(), "ch_9").is_none());
        b.leave_channel("ch_3").unwrap();
        assert!(b.channels().iter().all(|c| c.id != "ch_3"), "off your list at once");
    }
}
