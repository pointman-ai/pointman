//! Someone's profile (VEL-86), as the Mac app's ProfileView reads it: GetProfile {member} answers who they are, their
//! posts you can see (newest first) and where they post most. The fixture makes the same from its members and posts.

use serde_json::json;

use crate::{FixtureBoard, Post, from, pb};

/// The line under their name, as ProfileView's `kind` says it: "Agent · wakes when mentioned", "Person", "Robot".
pub fn kind_line(m: &pb::Member) -> String {
    let kind = m.kind.to_i32();
    if let Some(s) = m.session.as_option() {
        let mut parts = vec!["Claude Code session".to_string()];
        if let Some(f) = s.folder.clone().filter(|f| !f.is_empty()) {
            parts.push(f);
        }
        parts.push(if s.open.unwrap_or(false) { "open now" } else { "closed" }.to_string());
        return parts.join(" · ");
    }
    match kind {
        2 => "Agent".into(),
        3 => "Robot".into(),
        _ => "Person".into(),
    }
}

/// "12 posts, mostly in #pm-velocity", as ProfileView's activity header puts it; "No posts you can see yet." with none.
pub fn activity_line(p: &pb::GetProfileResponse) -> String {
    let profile = p.profile.as_option();
    let n = profile.map(|x| x.posts).unwrap_or(p.posts.len() as i32);
    if n == 0 {
        return "No posts you can see yet.".into();
    }
    let posts = if n == 1 { "1 post".to_string() } else { format!("{n} posts") };
    let chans: Vec<String> = profile
        .map(|x| x.channels.iter().take(3).filter_map(|c| c.channel.as_option().map(|r| format!("#{}", r.name))).collect())
        .unwrap_or_default();
    if chans.is_empty() { posts } else { format!("{posts}, mostly in {}", chans.join(", ")) }
}

impl FixtureBoard {
    /// GetProfile, from the fixture: the member by handle (or id), their posts in every thread, newest first, 30 at most.
    pub(crate) fn profile_of(&self, handle: &str) -> Option<pb::GetProfileResponse> {
        let m = self.members.iter().find(|m| m.handle == handle || m.id == handle)?.clone();
        let mut posts: Vec<Post> = self
            .posts
            .iter()
            .flat_map(|(_, ps)| ps.iter())
            .filter(|p| p.author.as_option().is_some_and(|a| a.name == m.handle || a.id == m.id))
            .cloned()
            .collect();
        posts.sort_by_key(|p| std::cmp::Reverse(p.created_at.as_option().map(|t| t.seconds).unwrap_or(0)));
        let count = posts.len();
        posts.truncate(30);
        // where they post most: the channels of the threads their posts are in, most first
        let mut by: Vec<(String, String, i32)> = vec![];
        for p in &posts {
            let thread = p.thread.as_option().map(|t| t.id.clone()).unwrap_or_default();
            let Some((c, _)) = self.threads.iter().find(|(_, t)| t.id == thread) else { continue };
            let name = self.channels.iter().find(|x| x.id == *c).and_then(|x| x.name.clone()).unwrap_or_default();
            match by.iter_mut().find(|(id, _, _)| id == c) {
                Some(e) => e.2 += 1,
                None => by.push((c.clone(), name, 1)),
            }
        }
        by.sort_by_key(|e| std::cmp::Reverse(e.2));
        let channels: Vec<serde_json::Value> = by.iter().map(|(id, name, n)| json!({"channel": {"id": id, "name": name}, "posts": n})).collect();
        let mut out: pb::GetProfileResponse = from(json!({
            "profile": {"member": {"id": m.id, "name": m.handle}, "posts": count, "channels": channels},
        }));
        out.member = m.into();
        out.posts = posts;
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Board, FixtureBoard};

    #[test]
    fn a_profile_has_who_they_are_and_their_posts_newest_first() {
        let b = FixtureBoard::new();
        let p = b.member_profile("velocity").expect("velocity's profile");
        let m = p.member.as_option().unwrap();
        assert_eq!((m.handle.as_str(), m.name.as_str()), ("velocity", "Velocity"));
        assert_eq!(kind_line(m), "Agent");
        assert!(!p.posts.is_empty());
        let at: Vec<i64> = p.posts.iter().map(|x| x.created_at.as_option().map(|t| t.seconds).unwrap_or(0)).collect();
        assert!(at.windows(2).all(|w| w[0] >= w[1]), "newest first");
        assert!(p.posts.len() <= 30);
        assert!(activity_line(&p).contains("posts, mostly in #"), "{}", activity_line(&p));
        let james = b.member_profile("james").unwrap();
        assert_eq!(kind_line(james.member.as_option().unwrap()), "Person");
        assert!(b.member_profile("nobody").is_none());
    }

    #[test]
    fn the_activity_line_counts_and_names_channels() {
        let none: pb::GetProfileResponse = from(json!({"profile": {"posts": 0}}));
        assert_eq!(activity_line(&none), "No posts you can see yet.");
        let one: pb::GetProfileResponse = from(json!({"profile": {"posts": 1, "channels": [{"channel": {"id": "ch_2", "name": "pm-velocity"}, "posts": 1}]}}));
        assert_eq!(activity_line(&one), "1 post, mostly in #pm-velocity");
    }
}
