//! Someone's profile on core (VEL-86; next-board's profiles.rs): GetProfile {member: {name: handle}}, asked once the
//! first time a profile panel shows them, kept by handle. A refusal or no such member leaves none, and the panel says
//! it can't load.

use next_board::pb;
use pointman_client::Client;
use serde_json::json;

use crate::{Shared, call};

pub(crate) fn profile_of(shared: &Shared, client: &Client, handle: &str) -> Result<(), String> {
    let got: pb::GetProfileResponse = call(client, "GetProfile", json!({"member": {"name": handle}, "page": {"limit": 30}}))?;
    shared.state.lock().unwrap().profiles.insert(handle.to_string(), got);
    shared.changed();
    Ok(())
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
                    "profile": {"posts": 2, "channels": [{"channel": {"id": "ch_2", "name": "pm-velocity"}, "posts": 2}]},
                    "posts": [{"id": "post_9", "thread": {"id": "thr_1"}, "author": {"id": "mem_5", "name": "velocity"},
                               "blocks": [{"text": {"markdown": "On it."}}]}]})),
                _ => (200, json!({})),
            }
        });
        let b = LiveBoard::open(&url, "tok").with_writes(Writes::Thread("thr_43983".into()));
        until("the first load", || b.loaded());
        assert!(b.member_profile("velocity").is_none(), "asked, not here yet");
        until("velocity's profile", || b.member_profile("velocity").is_some());
        let p = b.member_profile("velocity").unwrap();
        assert_eq!(p.member.as_option().map(|m| m.name.clone()).as_deref(), Some("Velocity"));
        // what the panel's About says (core's member_pb sets it on GetProfile's member)
        assert_eq!(p.member.as_option().and_then(|m| m.description.clone()).as_deref(), Some("Leads the Next work."));
        assert_eq!(next_board::profiles::activity_line(&p), "2 posts, mostly in #pm-velocity");
        let asked = |seen: &next_device::stand_in::Seen| seen.lock().unwrap().iter().filter(|(_, p, _)| p.contains("/members/velocity")).count();
        assert_eq!(asked(&seen), 1);
        b.member_profile("velocity");
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(asked(&seen), 1, "kept");
    }
}
