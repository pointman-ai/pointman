//! Your sidebar's groups and a channel's menu on core (VEL-104; next_board::sidebar_groups), as the Swift app sends
//! them: the groups are your setting `app.sidebar.groups` (GetConfig, and UpdateConfig through `set_config`); a
//! channel's Rename… is UpdateChannel {channel, name}, Delete… DeleteChannel {channel} and its Undo RestoreChannel, Mark
//! Channel Read UpdateChannelReadState {channel}. Each shows here at once (its name, off the list, back on it, its
//! threads read), then goes on the writer (writes.rs); one core turns down is put back, its line waiting for the app.

use std::sync::Arc;

use next_board::sidebar_groups::{self as sg, Kept};
use pointman_client::Client;
use serde_json::Value;

use crate::writes::{Job, not_found, send, words};
use crate::{Shared, State};

/// Your groups as your settings have them now.
pub(crate) fn kept(st: &State) -> Vec<Kept> {
    sg::from_config(st.config.as_ref().and_then(|c| c.values.get(sg::GROUPS_KEY)))
}

/// Its new name at once (as core will keep it), then UpdateChannel with the name as typed; core's name in its place.
pub(crate) fn rename(shared: &Arc<Shared>, client: &Client, channel: &str, typed: &str) -> Result<(), String> {
    let name = sg::channel_name(typed);
    if name.is_empty() {
        return Err("A channel needs a name".into());
    }
    let was = {
        let mut st = shared.state.lock().unwrap();
        let c = st.channels.iter_mut().find(|c| c.id == channel).ok_or("That channel isn't loaded here")?;
        std::mem::replace(&mut c.name, Some(name.clone()))
    };
    shared.changed();
    let (back_id, took_id) = (channel.to_string(), channel.to_string());
    send(shared, client, Job {
        method: "UpdateChannel",
        req: sg::rename_request(channel, typed.trim()),
        late: None,
        // the old name back unless it isn't this one's now (a later rename, or core's list read again since); the
        // refusal is said either way
        back: Box::new(move |st, e| {
            if let Some(c) = st.channels.iter_mut().find(|c| c.id == back_id && c.name.as_deref() == Some(name.as_str())) {
                c.name = was;
            }
            Some(format!("{}: {}", sg::RENAME_REFUSED, words(e)))
        }),
        took: Box::new(move |st, v| {
            let Some(core) = v.pointer("/channel/name").and_then(Value::as_str).map(str::to_string) else { return };
            if let Some(c) = st.channels.iter_mut().find(|c| c.id == took_id) {
                c.name = Some(core);
            }
        }),
    });
    Ok(())
}

/// Off the list at once, then DeleteChannel; back where it was if core turns it down.
pub(crate) fn delete(shared: &Arc<Shared>, client: &Client, channel: &str) -> Result<(), String> {
    let (at, gone) = {
        let mut st = shared.state.lock().unwrap();
        let at = st.channels.iter().position(|c| c.id == channel).ok_or("That channel isn't loaded here")?;
        (at, st.channels.remove(at))
    };
    shared.changed();
    send(shared, client, Job {
        method: "DeleteChannel",
        req: sg::channel_request(channel),
        late: None,
        back: Box::new(move |st, e| {
            if not_found(e) || st.channels.iter().any(|c| c.id == gone.id) {
                return None;
            }
            let at = at.min(st.channels.len());
            st.channels.insert(at, gone);
            Some(format!("{}: {}", sg::DELETE_REFUSED, words(e)))
        }),
        took: Box::new(|_, _| {}),
    });
    Ok(())
}

/// RestoreChannel: back on the list as core answers it (Undo after a delete).
pub(crate) fn restore(shared: &Arc<Shared>, client: &Client, channel: &str) -> Result<(), String> {
    send(shared, client, Job {
        method: "RestoreChannel",
        req: sg::channel_request(channel),
        late: None,
        back: Box::new(|_, e| Some(format!("{}: {}", sg::RESTORE_REFUSED, words(e)))),
        took: Box::new(|st, v| {
            let Some(c) = v.get("channel").cloned().and_then(|c| serde_json::from_value::<next_board::Channel>(c).ok()) else { return };
            if !st.channels.iter().any(|x| x.id == c.id) {
                st.channels.push(c);
            }
        }),
    });
    Ok(())
}

/// Its threads and its badge read at once, then UpdateChannelReadState.
pub(crate) fn read(shared: &Arc<Shared>, client: &Client, channel: &str) -> Result<(), String> {
    {
        let mut st = shared.state.lock().unwrap();
        for t in st.threads.get_mut(channel).into_iter().flatten() {
            t.unread = 0;
            t.mentions = 0;
        }
        if let Some(c) = st.channels.iter_mut().find(|c| c.id == channel) {
            c.unread = 0;
            c.mentions = 0;
        }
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

    /// A stand-in core with two channels and your groups in your settings; it notes every write and turns down a
    /// rename to "taken". It keeps the channels as a real core does: a rename it takes and a delete are in its next
    /// list (the board lists them again whenever its stream breaks, and this one has no stream, so it breaks often).
    fn core() -> (String, Sent) {
        let sent: Sent = Arc::default();
        let seen = sent.clone();
        let kept = Mutex::new(vec![("grp_2", "board-eng".to_string()), ("grp_3", "ops".to_string())]);
        let (url, _) = next_device::stand_in::core(move |method, path, body| {
            let said = format!("{path} {body}");
            let path = path.split('?').next().unwrap().to_string();
            match (method, path.as_str()) {
                ("GET", "/v1/me") => (200, json!({"me": {"id": "mem_1", "handle": "james", "workspaces": [{"id": "ws_1"}]}})),
                ("GET", "/v1/workspaces/ws_1/channels") => {
                    let list: Vec<Value> =
                        kept.lock().unwrap().iter().map(|(id, name)| json!({"id": id, "kind": "KIND_CHANNEL", "name": name})).collect();
                    (200, json!({"channels": list}))
                }
                ("GET", r) if r.ends_with("/config") => (200, json!({"config": {"version": 3, "values": {
                    "app.sidebar.groups": [{"name": "Work", "channels": [3], "folded": true}]}}})),
                ("GET", _) => (200, json!({})),
                (m, p) => {
                    let taken = body.to_string().contains("taken");
                    // (kept before it's noted: a test that sees the write noted sees core's list with it)
                    let mut k = kept.lock().unwrap();
                    let at = k.iter().position(|(id, _)| said.contains(id));
                    match (m, at, body.get("name").and_then(Value::as_str)) {
                        ("PATCH", Some(at), Some(name)) if !taken => k[at].1 = next_board::sidebar_groups::channel_name(name),
                        ("DELETE", Some(at), _) => drop(k.remove(at)),
                        _ => {}
                    }
                    drop(k);
                    seen.lock().unwrap().push((m.to_string(), p.to_string(), body.clone()));
                    if taken {
                        return (409, json!({"error": {"code": "conflict", "message": "#taken is taken"}}));
                    }
                    (200, json!({}))
                }
            }
        });
        (url, sent)
    }

    #[test]
    fn your_groups_come_from_your_settings() {
        let (url, _) = core();
        let b = LiveBoard::open(&url, "tok");
        wait_for("your groups", || !b.groups().is_empty());
        assert_eq!(b.groups()[0].name, "Work");
        assert_eq!(b.groups()[0].channels, ["grp_3"]);
        assert!(b.kept_groups()[0].folded, "folded, as set");
    }

    #[test]
    fn a_rename_shows_at_once_and_a_refusal_puts_the_old_name_back() {
        let (url, sent) = core();
        let mut b = LiveBoard::open(&url, "tok");
        wait_for("the channels", || b.channels().len() == 2);
        b.rename_channel("grp_2", "Look Dev").unwrap();
        let name = |b: &LiveBoard| b.channels().into_iter().find(|c| c.id == "grp_2").and_then(|c| c.name);
        assert_eq!(name(&b).as_deref(), Some("look-dev"), "at once, as core keeps it");
        wait_for("core told", || !sent.lock().unwrap().is_empty());
        b.rename_channel("grp_2", "taken").unwrap();
        // (core's list may come again first, with the name it kept: the refusal is waited for, not the name)
        let mut refused = vec![];
        wait_for("the refusal", || {
            refused.extend(b.take_refused());
            !refused.is_empty()
        });
        assert!(refused.iter().any(|l| l.starts_with("Couldn't rename the channel")), "{refused:?}");
        wait_for("put back", || name(&b).as_deref() == Some("look-dev"));
        b.delete_channel("grp_3").unwrap();
        assert_eq!(b.channels().len(), 1, "off the list at once");
    }
}
