//! Your reactions (VEL-74), as the Swift app makes them (ios/MessageBoard/Networking/API.swift's `react(to:emoji:)`,
//! BoardV1+Board.swift's `react`): an emoji tapped on a post is yours on if it wasn't, off if it was, CreateReaction
//! {post, emoji} or DeleteReaction {post, emoji}. It shows in the post's activity at once and core is told after; one
//! core turns down is put back, unless it's been changed since, and its line ("Couldn't react: …", Swift's notice in
//! core's words) waits in `take_refused`.

use crate::{PostActivity, pb};

/// The start of a turned-down reaction's line, as Swift's notice says it (ThreadView.swift's `react`).
pub const REFUSED: &str = "Couldn't react";

/// Whether `me` (its id, or its handle where a reaction names its people by handle alone) has `emoji` on `post`.
pub fn mine(activity: &[PostActivity], post: &str, emoji: &str, me: &pb::MemberRef) -> bool {
    activity
        .iter()
        .filter(|a| a.post.as_option().is_some_and(|p| p.id == post))
        .flat_map(|a| a.reactions.iter())
        .filter(|r| r.emoji == emoji)
        .any(|r| r.by.iter().any(|m| is_me(m, me)))
}

fn is_me(m: &pb::MemberRef, me: &pb::MemberRef) -> bool {
    (!me.id.is_empty() && m.id == me.id) || (!me.name.is_empty() && m.name == me.name)
}

/// Puts yours on `post` (`on`) or takes it off, in a thread's activity: an emoji nobody's on any more goes, a post with
/// nothing around it keeps its entry (its side thread, its refs). Whether anything changed.
pub fn set(activity: &mut Vec<PostActivity>, post: &str, emoji: &str, me: &pb::MemberRef, on: bool) -> bool {
    if mine(activity, post, emoji, me) == on {
        return false;
    }
    let at = match activity.iter().position(|a| a.post.as_option().is_some_and(|p| p.id == post)) {
        Some(i) => i,
        None => {
            activity.push(PostActivity { post: pb::PostRef { id: post.to_string(), ..Default::default() }.into(), ..Default::default() });
            activity.len() - 1
        }
    };
    let list = &mut activity[at].reactions;
    if on {
        match list.iter_mut().find(|r| r.emoji == emoji) {
            Some(r) => r.by.push(me.clone()),
            None => list.push(pb::Reaction { emoji: emoji.to_string(), by: vec![me.clone()], ..Default::default() }),
        }
    } else {
        for r in list.iter_mut().filter(|r| r.emoji == emoji) {
            r.by.retain(|m| !is_me(m, me));
        }
        list.retain(|r| !r.by.is_empty());
    }
    true
}

/// Core's answer to CreateReaction: the emoji on the post as core has it now, everyone on it, in place of ours.
pub fn took(activity: &mut [PostActivity], post: &str, reaction: pb::Reaction) {
    for a in activity.iter_mut().filter(|a| a.post.as_option().is_some_and(|p| p.id == post)) {
        match a.reactions.iter_mut().find(|r| r.emoji == reaction.emoji) {
            Some(r) => *r = reaction.clone(),
            None => a.reactions.push(reaction.clone()),
        }
    }
}

/// The call that makes it, as Swift sends it: its method and body.
pub fn request(post: &str, emoji: &str, on: bool) -> (&'static str, serde_json::Value) {
    let body = serde_json::json!({"post": {"id": post}, "emoji": emoji});
    (if on { "CreateReaction" } else { "DeleteReaction" }, body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Board, FixtureBoard};

    fn me() -> pb::MemberRef {
        pb::MemberRef { id: "mem_2".into(), name: "james".into(), ..Default::default() }
    }

    fn reactions(b: &FixtureBoard, thread: &str, post: &str) -> Vec<(String, Vec<String>)> {
        b.activity(thread)
            .into_iter()
            .filter(|a| a.post.as_option().is_some_and(|p| p.id == post))
            .flat_map(|a| a.reactions)
            .map(|r| (r.emoji, r.by.into_iter().map(|m| m.name).collect()))
            .collect()
    }

    /// A post with no reactions, and its thread.
    fn bare_post(b: &FixtureBoard) -> (String, String) {
        for c in b.channels() {
            for t in b.threads(&c.id) {
                let acts = b.activity(&t.id);
                if let Some(p) = b.posts(&t.id).into_iter().find(|p| !acts.iter().any(|a| a.post.as_option().is_some_and(|x| x.id == p.id) && !a.reactions.is_empty())) {
                    return (t.id, p.id);
                }
            }
        }
        panic!("a post with no reactions")
    }

    #[test]
    fn yours_goes_on_then_off_and_others_stay() {
        let mut a = vec![];
        let velocity = pb::MemberRef { id: "mem_5".into(), name: "velocity".into(), ..Default::default() };
        assert!(set(&mut a, "post_1", "👍", &velocity, true));
        assert!(set(&mut a, "post_1", "👍", &me(), true));
        assert!(!set(&mut a, "post_1", "👍", &me(), true), "twice is once");
        assert!(mine(&a, "post_1", "👍", &me()));
        // by handle alone, as a reaction may name its people
        assert!(mine(&a, "post_1", "👍", &pb::MemberRef { name: "james".into(), ..Default::default() }));
        assert!(!mine(&a, "post_2", "👍", &me()), "another post");
        assert!(set(&mut a, "post_1", "👍", &me(), false));
        assert_eq!(a[0].reactions.len(), 1, "velocity's stays");
        assert!(set(&mut a, "post_1", "👍", &velocity, false));
        assert!(a[0].reactions.is_empty(), "nobody's on it: gone");
        assert_eq!(request("post_1", "❤️", false), ("DeleteReaction", serde_json::json!({"post": {"id": "post_1"}, "emoji": "❤️"})));
    }

    /// The fixture: on at once, core asked with Swift's call, off again with a second tap; turned down, put back at
    /// the app's next look, saying why.
    #[test]
    fn a_reaction_shows_at_once_and_one_core_turns_down_goes_back_saying_why() {
        let mut b = FixtureBoard::new();
        let (thread, post) = bare_post(&b);
        assert_eq!(b.react(&post, "👀"), Ok(true), "on");
        assert_eq!(reactions(&b, &thread, &post), [("👀".to_string(), vec!["james".to_string()])]);
        assert_eq!(b.react(&post, "👀"), Ok(false), "off");
        assert!(reactions(&b, &thread, &post).is_empty());
        assert_eq!(b.acts(), [format!("CreateReaction {post} 👀"), format!("DeleteReaction {post} 👀")]);
        assert!(b.take_refused().is_empty());
        b.refuse_writes(Some("not in this thread"));
        let before = b.version();
        assert_eq!(b.react(&post, "✅"), Ok(true));
        assert_eq!(reactions(&b, &thread, &post).len(), 1, "shown before core's answer");
        assert!(b.version() > before, "drawn again");
        assert_eq!(b.take_refused(), ["Couldn't react: not in this thread"]);
        assert!(reactions(&b, &thread, &post).is_empty(), "put back");
        assert_eq!(b.react("post_nowhere", "✅"), Err("That post isn't on this board".into()));
    }
}
