//! Someone's profile on core (VEL-86; next-board's profiles.rs): GetProfile {member: {name: handle}}, asked once the
//! first time a profile panel shows them, kept by handle. A refusal or no such member leaves none, and the panel says
//! it can't load.

use std::sync::Arc;

use next_board::pb;
use next_board::profiles::{DESCRIPTION_REFUSED, add_older, description_request, older_page, older_request};
use pointman_client::Client;
use serde_json::json;

use crate::writes::{Job, send, words};
use crate::{Shared, Want, call};

pub(crate) fn profile_of(shared: &Shared, client: &Client, handle: &str) -> Result<(), String> {
    let got: pb::GetProfileResponse = call(client, "GetProfile", json!({"member": {"name": handle}, "page": {"limit": 30}}))?;
    shared.state.lock().unwrap().profiles.insert(handle.to_string(), got);
    shared.changed();
    Ok(())
}

// ---- VEL-105 step 6, dd-notify: your description and Older posts (ProfileView.swift)

/// Older posts: GetProfile's page after the ones shown, put under them (Swift's loadMore). Nothing when core said there
/// are no more. Asked again once this one is in (or refused).
pub(crate) fn older_of(shared: &Shared, client: &Client, handle: &str) -> Result<(), String> {
    let after = shared.state.lock().unwrap().profiles.get(handle).and_then(older_page);
    let got = match after {
        Some(after) => call::<pb::GetProfileResponse>(client, "GetProfile", older_request(handle, &after)).map(Some),
        None => Ok(None),
    };
    let mut st = shared.state.lock().unwrap();
    st.asked.remove(&Want::Older(handle.to_string()));
    let more = got?;
    if let (Some(more), Some(shown)) = (more, st.profiles.get_mut(handle)) {
        add_older(shown, more);
    }
    drop(st);
    shared.changed();
    Ok(())
}

// ---- VEL-105 step 6b, dd-notify: an agent's settings, notes and extensions (AgentSettings.swift)

/// GetAgent {agent}: its settings, kept by handle; a 404 is "not in the registry" (no agent sections), anything else a
/// failure its profile says, with Try Again.
pub(crate) fn agent_of(shared: &Shared, client: &Client, handle: &str) -> Result<(), String> {
    use next_board::agent_profiles::AgentRead;
    let read = match crate::call_as::<serde_json::Value>(client, "GetAgent", json!({"agent": {"name": handle}})) {
        Ok(v) => match serde_json::from_value::<pb::Agent>(v["agent"].clone()) {
            Ok(a) => AgentRead::Loaded(a),
            Err(e) => AgentRead::Failed(e.to_string()),
        },
        Err(pointman_client::Error::Status { status: 404, .. }) => AgentRead::Missing,
        Err(pointman_client::Error::Status { message, .. }) if !message.trim().is_empty() => AgentRead::Failed(message),
        Err(e) => AgentRead::Failed(e.to_string()),
    };
    shared.state.lock().unwrap().agents_read.insert(handle.to_string(), read);
    shared.changed();
    Ok(())
}

/// Its notes (UpdateAgent naming `notes` alone): its settings are core's answer. A refusal comes as a line.
pub(crate) fn set_agent_notes(shared: &Arc<Shared>, client: &Client, handle: &str, text: &str) {
    use next_board::agent_profiles::{AgentRead, NOTES_REFUSED, notes_request};
    let h = handle.to_string();
    send(shared, client, Job {
        method: "UpdateAgent",
        req: notes_request(handle, text),
        late: None,
        back: Box::new(|_, e| Some(format!("{NOTES_REFUSED}: {}", words(e)))),
        took: Box::new(move |st, v| {
            if let Ok(a) = serde_json::from_value::<pb::Agent>(v["agent"].clone()) {
                st.agents_read.insert(h, AgentRead::Loaded(a));
            }
        }),
    });
}

/// Edit how it runs (UpdateAgent, the mask naming each change): its settings are core's answer. A refusal as a line.
pub(crate) fn update_agent(shared: &Arc<Shared>, client: &Client, handle: &str, c: &next_board::agent_profiles::AgentChanges) {
    use next_board::agent_profiles::{AgentRead, NOTES_REFUSED, update_request};
    let h = handle.to_string();
    send(shared, client, Job {
        method: "UpdateAgent",
        req: update_request(handle, c),
        late: None,
        back: Box::new(|_, e| Some(format!("{NOTES_REFUSED}: {}", words(e)))),
        took: Box::new(move |st, v| {
            if let Ok(a) = serde_json::from_value::<pb::Agent>(v["agent"].clone()) {
                st.agents_read.insert(h, AgentRead::Loaded(a));
            }
        }),
    });
}

/// An extension given or taken away (GrantAgentExtension, RevokeAgentExtension): the extensions and its settings read
/// again (a connector is in its own list); a refusal as a line.
pub(crate) fn grant_extension(shared: &Arc<Shared>, client: &Client, handle: &str, id: &str, add: bool) {
    use next_board::agent_profiles::{NOT_THROUGH, grant_request};
    let (s2, h) = (shared.clone(), handle.to_string());
    send(shared, client, Job {
        method: if add { "GrantAgentExtension" } else { "RevokeAgentExtension" },
        req: grant_request(handle, id),
        late: None,
        back: Box::new(|_, e| Some(format!("{NOT_THROUGH}: {}", words(e)))),
        took: Box::new(move |st, _| {
            let again = Want::Agent(h);
            st.asked.insert(again.clone());
            s2.want(again);
            s2.want(Want::Extensions);
        }),
    });
}

/// Your description (UpdateMe, the mask naming it alone): then your profile is read again, as Swift's save() loads it.
/// A refusal comes as a line.
pub(crate) fn set_description(shared: &Arc<Shared>, client: &Client, text: &str) {
    let s2 = shared.clone();
    send(shared, client, Job {
        method: "UpdateMe",
        req: description_request(text),
        late: None,
        back: Box::new(|_, e| Some(format!("{DESCRIPTION_REFUSED}: {}", words(e)))),
        took: Box::new(move |st, _| {
            let me = Want::Profile(st.me.clone());
            st.asked.insert(me.clone());
            s2.want(me);
        }),
    });
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use next_board::Board;
    use pointman_client::Writes;
    use serde_json::json;

    use crate::LiveBoard;

    fn until(what: &str, mut ok: impl FnMut() -> bool) {
        let end = Instant::now() + Duration::from_secs(20);
        while !ok() {
            assert!(Instant::now() < end, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// Asked the first time, as GetProfile by handle; kept after, so asking again sends nothing; and it goes while
    /// writes are held to the scratch thread (a read).
    #[test]
    fn a_profile_is_read_once_by_handle_even_while_writes_are_held() {
        let (url, seen) = next_device::stand_in::core(|method, path, _| {
            let route = path.split('?').next().unwrap_or(path);
            match (method, route) {
                ("GET", "/v1/me") => (200, json!({"me": {"id": "mem_1", "handle": "james", "workspaces": [{"id": "ws_1"}]}})),
                (_, r) if r.contains("/members/velocity") => (200, json!({
                    "member": {"id": "mem_5", "kind": "KIND_AGENT", "handle": "velocity", "name": "Velocity", "description": "Leads the Next work."},
                    "profile": {"posts": 2, "channels": [{"channel": {"id": "ch_2"}, "posts": 2}]},
                    "linked": {"channels": [{"id": "ch_2", "kind": "KIND_CHANNEL", "name": "Planning"}]},
                    "posts": [{"id": "post_9", "channel": {"id": "ch_1"}, "author": {"id": "mem_5", "name": "velocity"},
                               "blocks": [{"text": {"markdown": "On it."}}]}]})),
                _ => (200, json!({})),
            }
        });
        let b = LiveBoard::open(&url, "tok").with_writes(Writes::Thread("ch_43983".into()));
        until("the first load", || b.loaded());
        assert!(b.member_profile("velocity").is_none(), "asked, not here yet");
        until("velocity's profile", || b.member_profile("velocity").is_some());
        let p = b.member_profile("velocity").unwrap();
        assert_eq!(p.member.as_option().map(|m| m.name.clone()).as_deref(), Some("Velocity"));
        // what the panel's About says (core's member_pb sets it on GetProfile's member)
        assert_eq!(p.member.as_option().and_then(|m| m.description.clone()).as_deref(), Some("Leads the Next work."));
        assert_eq!(next_board::profiles::activity_line(&p), "2 posts, mostly in “Planning”");
        let asked = |seen: &next_device::stand_in::Seen| seen.lock().unwrap().iter().filter(|(_, p, _)| p.contains("/members/velocity")).count();
        assert_eq!(asked(&seen), 1);
        b.member_profile("velocity");
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(asked(&seen), 1, "kept");
    }

    /// VEL-105 step 6: Older posts asks for the page after the one shown (`page.after`) and puts it under, a post on
    /// both pages once; with no page after it, nothing more is asked. Your description goes as UpdateMe naming it
    /// alone, then your profile is read again; held writes send nothing and say so.
    #[test]
    fn older_posts_ask_the_next_page_and_a_description_goes_as_update_me() {
        let (url, seen) = next_device::stand_in::core(|method, path, _| {
            let route = path.split('?').next().unwrap_or(path);
            let post = |id: &str| json!({"id": id, "channel": {"id": "ch_1"}, "author": {"id": "mem_5", "name": "velocity"},
                                         "blocks": [{"text": {"markdown": "On it."}}]});
            match (method, route) {
                ("GET", "/v1/me") => (200, json!({"me": {"id": "mem_1", "handle": "james", "workspaces": [{"id": "ws_1"}]}})),
                (_, r) if r.contains("/members/velocity") && path.contains("after=c2") => {
                    (200, json!({"member": {"id": "mem_5", "handle": "velocity"}, "posts": [post("post_8"), post("post_7")]}))
                }
                (_, r) if r.contains("/members/velocity") => (200, json!({
                    "member": {"id": "mem_5", "kind": "KIND_AGENT", "handle": "velocity", "name": "Velocity"},
                    "posts": [post("post_9"), post("post_8")], "page": {"next": "c2"}})),
                (_, r) if r.contains("/members/james") => (200, json!({"member": {"id": "mem_1", "handle": "james", "name": "James"}})),
                _ => (200, json!({})),
            }
        });
        let mut b = LiveBoard::open(&url, "tok");
        until("the first load", || b.loaded());
        b.member_profile("velocity");
        until("velocity's profile", || b.member_profile("velocity").is_some());
        b.older_posts("@velocity").unwrap();
        let ids = |b: &LiveBoard| b.member_profile("velocity").unwrap().posts.iter().map(|p| p.id.clone()).collect::<Vec<_>>();
        until("the older page", || ids(&b).len() == 3);
        assert_eq!(ids(&b), ["post_9", "post_8", "post_7"]);
        let pages = |seen: &next_device::stand_in::Seen| seen.lock().unwrap().iter().filter(|(_, p, _)| p.contains("after=")).count();
        assert_eq!(pages(&seen), 1);
        b.older_posts("velocity").unwrap();
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(pages(&seen), 1, "no page after the last: nothing asked");

        b.set_description("Leads the Next work.").unwrap();
        let sent = |seen: &next_device::stand_in::Seen| {
            seen.lock().unwrap().iter().filter(|(m, _, body)| m != "GET" && body["updateMask"] == json!("description")).map(|(_, _, body)| body.clone()).collect::<Vec<_>>()
        };
        until("UpdateMe", || !sent(&seen).is_empty());
        assert_eq!(sent(&seen)[0]["changes"], json!({"description": "Leads the Next work."}));
        until("your profile read again", || seen.lock().unwrap().iter().any(|(_, p, _)| p.contains("/members/james")));
        assert!(b.set_description(&"x".repeat(601)).is_err(), "too long: refused here");

        let mut held = LiveBoard::open(&url, "tok").with_writes(Writes::Thread("ch_43983".into()));
        until("the first load", || held.loaded());
        assert!(held.set_description("x").unwrap_err().starts_with("Not sent"));
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(sent(&seen).len(), 1, "held: nothing sent");
    }

    /// VEL-105 step 6b: an agent's settings are GetAgent's, read once; a 404 is "not in the registry"; another refusal
    /// is its words. Notes go as UpdateAgent naming `notes` alone, trimmed, and its settings are core's answer; giving
    /// an extension goes as GrantAgentExtension and reads its settings again. Held writes send neither.
    #[test]
    fn an_agents_settings_are_read_once_and_its_notes_and_extensions_written() {
        use next_board::agent_profiles::AgentRead;
        // an agent asked for by its name goes by its twin route (`…/agents:get?agent=velocity`, TYPES-20), so the name
        // is looked for anywhere in the path and its query
        let (url, seen) = next_device::stand_in::core(|method, path, body| {
            let route = path.split('?').next().unwrap_or(path);
            let agent = |notes: &str| json!({"agent": {"id": "mem_5", "handle": "velocity", "machine": {"name": "mac-m4"}, "notes": notes, "source": "SOURCE_CORE"}});
            let about = |name: &str| route.contains("agents") && path.contains(name);
            match method {
                "GET" if route == "/v1/me" => (200, json!({"me": {"id": "mem_1", "handle": "james", "workspaces": [{"id": "ws_1"}]}})),
                "GET" if about("velocity") => (200, agent("Leads the Next work.")),
                // refusals in core's /v1 shape, `{"error": {"code", "message"}}`: the message is what the profile says
                "GET" if about("nobody") => (404, json!({"error": {"code": "not_found", "message": "no agent called nobody"}})),
                "GET" if about("locked") => (403, json!({"error": {"code": "permission_denied", "message": "owners and admins only"}})),
                m if m != "GET" && body["updateMask"] == json!("notes") => (200, agent("Reviews looks.")),
                m if m != "GET" && (path.contains("linear") || body.to_string().contains("linear")) => (200, json!({})),
                _ => (200, json!({})),
            }
        });
        let mut b = LiveBoard::open(&url, "tok");
        until("the first load", || b.loaded());
        assert_eq!(b.agent_settings("velocity"), None, "asked, not here yet");
        // Loaded, else what came instead
        let end = Instant::now() + Duration::from_secs(20);
        let a = loop {
            if let Some(AgentRead::Loaded(a)) = b.agent_settings("velocity") {
                break a;
            }
            assert!(Instant::now() < end, "velocity's settings: {:?}", b.agent_settings("velocity"));
            std::thread::sleep(Duration::from_millis(50));
        };
        assert_eq!(a.notes.as_deref(), Some("Leads the Next work."));
        // what came for `who` once it's what's wanted, else the test says what came instead
        let read = |b: &LiveBoard, who: &str, want: &AgentRead| {
            let end = Instant::now() + Duration::from_secs(20);
            loop {
                let got = b.agent_settings(who);
                if got.as_ref() == Some(want) {
                    return;
                }
                assert!(Instant::now() < end, "{who}'s settings: {got:?}, not {want:?}");
                std::thread::sleep(Duration::from_millis(50));
            }
        };
        read(&b, "nobody", &AgentRead::Missing);
        read(&b, "locked", &AgentRead::Failed("owners and admins only".into()));
        let reads = |seen: &next_device::stand_in::Seen| {
            seen.lock().unwrap().iter().filter(|(m, p, _)| m == "GET" && p.contains("agents") && p.contains("velocity")).count()
        };
        assert_eq!(reads(&seen), 1, "read once");

        b.set_agent_notes("velocity", "  Reviews looks. ").unwrap();
        until("core's answer", || matches!(b.agent_settings("velocity"), Some(AgentRead::Loaded(a)) if a.notes.as_deref() == Some("Reviews looks.")));
        let notes = seen.lock().unwrap().iter().find(|(m, _, body)| m != "GET" && body["updateMask"] == json!("notes")).map(|(_, _, body)| body["changes"].clone());
        assert_eq!(notes, Some(json!({"notes": "Reviews looks."})));

        b.grant_extension("velocity", "linear", true).unwrap();
        until("read again after the grant", || reads(&seen) == 2);
        assert!(seen.lock().unwrap().iter().any(|(m, p, body)| m != "GET" && (p.contains("linear") || body.to_string().contains("linear"))));

        let mut held = LiveBoard::open(&url, "tok").with_writes(Writes::Thread("ch_43983".into()));
        until("the first load", || held.loaded());
        assert!(held.set_agent_notes("velocity", "x").unwrap_err().starts_with("Not sent"));
        assert!(held.grant_extension("velocity", "linear", false).unwrap_err().starts_with("Not sent"));
    }
}
