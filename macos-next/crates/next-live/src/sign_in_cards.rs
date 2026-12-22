//! MB-1056: the sign-ins posts name, as core sums them up (`Linked.sign_ins`), for their cards: kept from each ListPosts
//! page, and read again (GetPost) when a post that names one comes or changes, as core marks it when its sign-in moves on
//! (post.edited carries no `linked`).

use next_board::{PostActivity, pb};
use pointman_client::Client;
use serde_json::json;

use crate::{Shared, State, Want, call};

/// What `linked` says of its sign-ins, in place of what was kept.
pub(crate) fn keep(st: &mut State, linked: &pb::Linked) {
    for s in &linked.sign_ins {
        st.sign_ins.insert(s.id.clone(), s.clone());
    }
}

/// Whether a post's words name a sign-in.
pub(crate) fn names_one(a: &PostActivity) -> bool {
    a.refs.iter().any(|r| matches!(r.object.as_option().and_then(|o| o.kind.as_ref()), Some(pb::__buffa::oneof::object_ref::Kind::SignIn(_))))
}

/// Each post in `activity` that names a sign-in, read again for its card.
pub(crate) fn read_again<'a>(shared: &Shared, activity: impl IntoIterator<Item = &'a PostActivity>) {
    for a in activity.into_iter().filter(|a| names_one(a)) {
        if let Some(p) = a.post.as_option() {
            shared.want(Want::SignIns(p.id.clone()));
        }
    }
}

/// MB-1190: a command's card that names its sign-in (`ExtensionAnswer.sign_in`), read again for whether it waits or is
/// finishing: core's GetPost links it.
pub(crate) fn read_card_again(shared: &Shared, post: Option<&pb::Post>) {
    use pb::__buffa::oneof::block::Family;
    let Some(post) = post else { return };
    if post.blocks.iter().any(|b| matches!(&b.family, Some(Family::ExtensionAnswer(a)) if a.sign_in.is_set())) {
        shared.want(Want::SignIns(post.id.clone()));
    }
}

/// GetPost for a post's sign-ins (Want::SignIns).
pub(crate) fn read(shared: &Shared, client: &Client, post: &str) -> Result<(), String> {
    let got: pb::GetPostResponse = call(client, "GetPost", json!({"post": {"id": post}}))?;
    if let Some(l) = got.linked.as_option() {
        keep(&mut shared.state.lock().unwrap(), l);
    }
    shared.changed();
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use next_board::{Board, pb};
    use serde_json::{Value, json};

    use crate::{LiveBoard, apply};

    fn until(what: &str, mut ok: impl FnMut() -> bool) {
        let end = Instant::now() + Duration::from_secs(20);
        while !ok() {
            assert!(Instant::now() < end, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn summary(state: &str) -> Value {
        json!({"id": "sgn_1", "service": {"id": "paypal"}, "serviceName": "PayPal", "person": {"id": "mem_1", "name": "james"},
               "machine": {"id": "machine_1", "name": "mac-m4"}, "state": state, "expiresAt": "2026-12-03T02:31:00Z"})
    }

    /// A post naming a sign-in: what's around it says so
    fn around() -> Value {
        json!({"post": {"id": "post_1"}, "refs": [{"block": {"id": "block_1"}, "start": 0, "end": 6, "written": "sgn_1",
               "object": {"signIn": {"id": "sgn_1"}}, "state": "STATE_OPEN"}]})
    }

    /// The card's sign-in comes with the thread's posts (ListPosts' linked), and moves on when core says its post
    /// changed: post.edited has no linked, so the post is read again (GetPost) for it.
    #[test]
    fn a_sign_in_comes_with_its_posts_and_is_read_again_when_its_post_changes() {
        let (url, seen) = next_device::stand_in::core(|method, path, _| {
            let route = path.split_once('?').map_or(path, |(r, _)| r);
            let post = json!({"id": "post_1", "channel": {"id": "ch_1"}, "author": {"id": "mem_2", "name": "cfo"},
                              "createdAt": "2026-12-03T02:16:00Z", "blocks": [{"id": "block_1", "text": {"markdown": "sgn_1"}}]});
            match (method, route) {
                ("GET", "/v1/me") => (200, json!({"me": {"id": "mem_1", "handle": "james", "workspaces": [{"id": "ws_1"}]}})),
                ("GET", r) if r.ends_with("/posts/post_1") => (200, json!({"post": post, "activity": around(), "linked": {"signIns": [summary("STATE_DONE")]}})),
                ("GET", r) if r.ends_with("/posts") => (200, json!({"posts": [post], "activity": [around()], "linked": {"signIns": [summary("STATE_WAITING")]}, "page": {}})),
                _ => (200, json!({})),
            }
        });
        let b = LiveBoard::open(&url, "tok");
        until("the first load", || b.loaded());
        until("the posts", || b.posts("ch_1").len() == 1);
        let state = |b: &LiveBoard| b.sign_in_summary("sgn_1").map(|s| s.state.to_i32());
        until("its sign-in", || state(&b).is_some());
        assert_eq!(state(&b), Some(pb::sign_in_summary::State::STATE_WAITING as i32));
        let edited: pb::Event = serde_json::from_value(json!({"channel": {"id": "ch_1"}, "postEdited": {"activity": around()}})).unwrap();
        apply(&b.shared, edited);
        until("it done", || state(&b) == Some(pb::sign_in_summary::State::STATE_DONE as i32));
        let reads = seen.lock().unwrap().iter().filter(|(m, p, _)| m == "GET" && p.contains("/posts/post_1")).count();
        assert_eq!(reads, 1, "read again once");
    }
}
