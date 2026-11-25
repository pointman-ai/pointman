//! Your sidebar's groups and your channels on core (MB-821; next_board::sidebar_groups): ListGroups, then CreateGroup,
//! UpdateGroup, DeleteGroup and MoveChannel; a channel's rename (UpdateChannel), archive and restore, join and leave,
//! Mark Read (UpdateChannelReadState), and Browse channels (BrowseChannels). Each write shows here at once, then goes on
//! the writer (writes.rs); one core turns down is put back, its line waiting for the app. Making a group and joining a
//! channel wait for core's answer: only it knows the group's id, and the channel as your list has it.

use std::sync::Arc;

use next_board::sidebar_groups::{self as sg, Group, Spot};
use next_board::{Channel, ListLoad, pb};
use pointman_client::Client;
use serde_json::Value;

use crate::writes::{Back, Job, Work, not_found, send, send_work, words};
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
    st.sidebar.groups = got.groups.iter().map(sg::of).collect();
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

/// Browse's channels for `query` as kept, asked for when they're another query's (what was shown stays until they come).
pub(crate) fn browse(shared: &Shared, query: &str) -> (Vec<Channel>, ListLoad) {
    let query = query.trim();
    let mut st = shared.state.lock().unwrap();
    if let Some((q, channels, load)) = &st.sidebar.browse
        && q == query
    {
        return (channels.clone(), load.clone());
    }
    let kept = st.sidebar.browse.take().map(|(_, c, _)| c).unwrap_or_default();
    st.sidebar.browse = Some((query.to_string(), kept.clone(), ListLoad::Loading));
    drop(st);
    shared.want(Want::Browse(query.to_string()));
    (kept, ListLoad::Loading)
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

/// CreateGroup, then MoveChannel for the channel it's made for; both in one turn of the writer, so the move has its id.
/// The group shows when core answers.
pub(crate) fn create_group(shared: &Arc<Shared>, client: &Client, name: &str, channel: Option<&str>) -> Result<(), String> {
    let name = sg::checked(name, "group")?;
    let channel = channel.map(str::to_string);
    let asked = channel.clone();
    send_work(shared, client, Work::Run {
        run: Box::new(move |_, client| {
            let made: pb::CreateGroupResponse =
                call_as(client, "CreateGroup", serde_json::json!({"name": name})).map_err(|e| e.to_string())?;
            let group = made.group.into_option().ok_or("Core's answer had no group.")?;
            let moved = match &asked {
                Some(c) => {
                    let spot = Spot { group: Some(group.id.clone()), after: None };
                    call_as::<Value>(client, "MoveChannel", sg::move_request(c, &spot)).is_ok()
                }
                None => false,
            };
            Ok(serde_json::json!({"id": group.id, "name": group.name, "moved": moved}))
        }),
        back: Box::new(|_, e| Some(format!("{}: {}", sg::GROUP_REFUSED, words(e)))),
        took: Box::new(move |st, v| {
            let text = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
            let id = text("id");
            if !st.sidebar.groups.iter().any(|g| g.id == id) {
                st.sidebar.groups.push(Group { id: id.clone(), name: text("name"), ..Default::default() });
            }
            match &channel {
                Some(c) if v.get("moved").and_then(Value::as_bool) == Some(true) => {
                    sg::place(&mut st.sidebar.groups, c, &Spot { group: Some(id), after: None });
                }
                Some(_) => st.refused.push(sg::MOVE_REFUSED.into()),
                None => {}
            }
        }),
    });
    Ok(())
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

pub(crate) fn move_channel(shared: &Arc<Shared>, client: &Client, channel: &str, spot: &Spot) -> Result<(), String> {
    change(shared, client, "MoveChannel", sg::move_request(channel, spot), sg::MOVE_REFUSED, |gs| sg::place(gs, channel, spot))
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

/// Its badge gone at once, then UpdateChannelReadState with no post: the whole channel.
pub(crate) fn read(shared: &Arc<Shared>, client: &Client, channel: &str) -> Result<(), String> {
    if let Some(c) = shared.state.lock().unwrap().channels.iter_mut().find(|c| c.id == channel) {
        c.unread = 0;
        c.mentions = 0;
    }
    shared.changed();
    send(shared, client, Job {
        method: "UpdateChannelReadState",
        req: sg::channel_request(channel),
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
    use next_board::sidebar_groups::{Spot, group_of};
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
        let groups = Mutex::new(vec![json!({"id": "grp_1", "name": "Work", "channels": [{"id": "ch_3"}], "folded": true})]);
        let (url, _) = next_device::stand_in::core(move |method, path, body| {
            let path = path.split('?').next().unwrap().to_string();
            let channel = |id: &str| json!({"id": id, "kind": "KIND_CHANNEL", "name": format!("Channel {id}")});
            match (method, path.as_str()) {
                ("GET", "/v1/me") => (200, json!({"me": {"id": "mem_1", "handle": "james", "workspaces": [{"id": "ws_1"}]}})),
                ("GET", "/v1/workspaces/ws_1/channels") => {
                    let list: Vec<Value> = yours.lock().unwrap().iter().map(|id| channel(id)).collect();
                    (200, json!({"channels": list}))
                }
                ("GET", "/v1/workspaces/ws_1/groups") => (200, json!({"groups": groups.lock().unwrap().clone()})),
                ("GET", p) if p.contains("browse") => (200, json!({"channels": [channel("ch_9")]})),
                ("GET", _) => (200, json!({})),
                (m, p) => {
                    let refused = body.to_string().contains("refused");
                    let answer = if refused {
                        (422, json!({"error": {"code": "invalid_request", "message": "not that name"}}))
                    } else if p.ends_with("/groups") {
                        let made = json!({"id": "grp_2", "name": body["name"], "channels": [], "folded": false});
                        groups.lock().unwrap().push(made.clone());
                        (200, json!({"group": made}))
                    } else if p.ends_with("/join") {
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
        assert_eq!(g.channels, ["ch_3"]);
    }

    #[test]
    fn a_channel_moves_at_once_then_core_is_told() {
        let (mut b, sent) = open();
        b.move_channel("ch_2", &Spot { group: Some("grp_1".into()), after: Some("ch_3".into()) }).unwrap();
        assert_eq!(b.groups()[0].channels, ["ch_3", "ch_2"], "at once");
        wait_for("core told", || sent.lock().unwrap().iter().any(|(m, p, _)| m == "POST" && p.ends_with("/channels/ch_2/move")));
    }

    #[test]
    fn a_new_group_shows_with_the_channel_it_was_made_for() {
        let (mut b, sent) = open();
        b.create_group("Ops", Some("ch_2")).unwrap();
        wait_for("the group", || sent.lock().unwrap().iter().any(|(_, p, _)| p.ends_with("/move")));
        wait_for("it's shown", || b.groups().iter().any(|g| g.name == "Ops"));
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
    fn a_channel_joined_from_browse_is_yours() {
        let (mut b, _) = open();
        wait_for("browse", || b.browse("").0.iter().any(|c| c.id == "ch_9"));
        b.join_channel("ch_9").unwrap();
        wait_for("it's yours", || b.channels().iter().any(|c| c.id == "ch_9"));
        assert!(group_of(&b.groups(), "ch_9").is_none());
        b.leave_channel("ch_3").unwrap();
        assert!(b.channels().iter().all(|c| c.id != "ch_3"), "off your list at once");
    }
}
