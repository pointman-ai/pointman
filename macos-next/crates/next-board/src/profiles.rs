//! Someone's profile (VEL-86), as the Mac app's ProfileView reads it: GetProfile {member} answers who they are, their
//! posts you can see (newest first) and where they post most. The fixture makes the same from its members and posts.

use std::collections::{HashMap, HashSet};

use serde_json::{Value, json};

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

/// "12 posts, mostly in “Planning”", as ProfileView's activity header puts it; "No posts you can see yet." with none.
pub fn activity_line(p: &pb::GetProfileResponse) -> String {
    let profile = p.profile.as_option();
    let n = profile.map(|x| x.posts).unwrap_or(p.posts.len() as i32);
    if n == 0 {
        return "No posts you can see yet.".into();
    }
    let posts = if n == 1 { "1 post".to_string() } else { format!("{n} posts") };
    let chans: Vec<String> = profile
        .map(|x| {
            // a channel's reference is its id alone: its name is in the answer's `linked`, and one it doesn't name is left out
            let named = |id: &str| p.linked.channels.iter().find(|c| c.id == id).and_then(|c| c.name.clone()).filter(|n| !n.is_empty());
            x.channels.iter().take(3).filter_map(|c| c.channel.as_option().and_then(|r| named(&r.id))).map(|n| format!("“{n}”")).collect()
        })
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
        // VEL-105 step 6: a page more for each Older posts
        let shown = FIXTURE_PAGE * (1 + self.profiles.older.get(&m.handle).copied().unwrap_or(0));
        posts.truncate(shown);
        // where they post most: the channels of the threads their posts are in, most first
        let mut by: Vec<(String, String, i32)> = vec![];
        for p in posts.iter().take(FIXTURE_PAGE) {
            let thread = p.channel.as_option().map(|t| t.id.clone()).unwrap_or_default();
            let Some(c) = self.channels.iter().find(|t| t.id == thread) else { continue };
            match by.iter_mut().find(|(id, _, _)| *id == c.id) {
                Some(e) => e.2 += 1,
                None => by.push((c.id.clone(), crate::title(c), 1)),
            }
        }
        by.sort_by_key(|e| std::cmp::Reverse(e.2));
        let channels: Vec<serde_json::Value> = by.iter().map(|(id, _, n)| json!({"channel": {"id": id}, "posts": n})).collect();
        let named: Vec<serde_json::Value> = by.iter().map(|(id, name, _)| json!({"id": id, "kind": "KIND_CHANNEL", "name": name})).collect();
        let mut out: pb::GetProfileResponse = from(json!({
            "profile": {"member": {"id": m.id, "name": m.handle}, "posts": count, "channels": channels},
            "linked": {"channels": named},
        }));
        out.member = m.into();
        out.posts = posts;
        if count > shown {
            out.page = from::<pb::PageInfo>(json!({"next": shown.to_string()})).into();
        }
        Some(out)
    }

    /// VEL-105 step 6: Older posts: a page more of theirs, when there is one.
    pub(crate) fn fixture_older(&mut self, handle: &str) -> Result<(), String> {
        let h = handle.trim_start_matches('@');
        let p = self.profile_of(h).ok_or_else(|| format!("No one called @{h} here"))?;
        let Some(handle) = p.member.as_option().map(|m| m.handle.clone()) else { return Ok(()) };
        if older_page(&p).is_none() {
            return Ok(());
        }
        *self.profiles.older.entry(handle).or_default() += 1;
        self.changes += 1;
        Ok(())
    }

    /// VEL-105 step 6: your description, as UpdateMe leaves it: empty clears it; more than 600 characters is refused.
    pub(crate) fn fixture_describe(&mut self, text: &str) -> Result<(), String> {
        if !description_fits(text) {
            return Err(format!("{DESCRIPTION_REFUSED}: a description is at most {DESCRIPTION_LIMIT} characters"));
        }
        let me = crate::Board::me(self);
        let m = self.members.iter_mut().find(|m| m.handle == me).ok_or_else(|| format!("{DESCRIPTION_REFUSED}: you aren't a member here"))?;
        m.description = Some(text.to_string()).filter(|t| !t.is_empty());
        self.changes += 1;
        Ok(())
    }
}

// ---- VEL-105 step 6, dd-notify: your description and Older posts (ProfileView.swift)

/// The most a description holds (Me.description's max_len; ProfileView's editor counts to it).
pub const DESCRIPTION_LIMIT: usize = 600;
/// The editor's title (ProfileView's `editor`)
pub const DESCRIPTION_TITLE: &str = "Description";
/// About on your own profile with none yet (ProfileView)
pub const DESCRIBE_YOURSELF: &str = "Say what you focus on, what you can do and what you're working on.";
/// About on someone else's with none
pub const NO_DESCRIPTION: &str = "No description yet.";
/// Their posts with none you can see
pub const NO_POSTS: &str = "No posts you can see yet.";
/// The button under their posts while core has more
pub const OLDER_POSTS: &str = "Older posts";
/// What a description core turned down says first
pub const DESCRIPTION_REFUSED: &str = "Not saved";
/// How many posts the fixture gives a page (GetProfile's 30 unless asked)
pub const FIXTURE_PAGE: usize = 30;

/// The button under About on your own profile: "Edit description" once there is one, else "Add a description".
pub fn describe_button(has: bool) -> &'static str {
    if has { "Edit description" } else { "Add a description" }
}

/// The editor's footer, with the count: "What you focus on, what you can do and what you're working on. 12/600".
pub fn description_footer(draft: &str) -> String {
    format!("What you focus on, what you can do and what you're working on. {}/{DESCRIPTION_LIMIT}", draft.chars().count())
}

/// Save will do: no more than 600 characters, counted as typed (Swift's `draft.count > 600` turns Save off).
pub fn description_fits(draft: &str) -> bool {
    draft.chars().count() <= DESCRIPTION_LIMIT
}

/// UpdateMe's request for a new description, the mask naming it alone: empty clears it.
pub fn description_request(text: &str) -> Value {
    json!({"changes": {"description": text}, "updateMask": "description"})
}

/// Where their next page starts (the page's `next`): Some while core has older posts (ProfileView's `hasMore`).
pub fn older_page(p: &pb::GetProfileResponse) -> Option<String> {
    p.page.as_option().and_then(|pg| pg.next.clone()).filter(|n| !n.is_empty())
}

/// GetProfile's request for the page after `after`, 30 posts.
pub fn older_request(handle: &str, after: &str) -> Value {
    json!({"member": {"name": handle}, "page": {"limit": 30, "after": after}})
}

/// The next page put under what's shown: the posts not there yet, their reactions and side threads, and where the page
/// after starts (Swift's loadMore keeps who they are and their counts from the first page).
pub fn add_older(to: &mut pb::GetProfileResponse, more: pb::GetProfileResponse) {
    let have: HashSet<String> = to.posts.iter().map(|p| p.id.clone()).collect();
    to.posts.extend(more.posts.into_iter().filter(|p| !have.contains(&p.id)));
    to.activity.extend(more.activity);
    to.page = more.page;
}

/// VEL-105 step 6: what the profile panel did to the fixture.
#[derive(Default)]
pub struct FixtureProfiles {
    /// pages of their posts shown past the first, by handle (Older posts)
    pub older: HashMap<String, usize>,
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
        assert!(activity_line(&p).contains("posts, mostly in “"), "{}", activity_line(&p));
        let james = b.member_profile("james").unwrap();
        assert_eq!(kind_line(james.member.as_option().unwrap()), "Person");
        assert!(b.member_profile("nobody").is_none());
    }

    #[test]
    fn the_activity_line_counts_and_names_channels() {
        let none: pb::GetProfileResponse = from(json!({"profile": {"posts": 0}}));
        assert_eq!(activity_line(&none), "No posts you can see yet.");
        let one: pb::GetProfileResponse = from(json!({"profile": {"posts": 1, "channels": [{"channel": {"id": "ch_2"}, "posts": 1}]},
            "linked": {"channels": [{"id": "ch_2", "kind": "KIND_CHANNEL", "name": "Planning"}]}}));
        assert_eq!(activity_line(&one), "1 post, mostly in “Planning”");
    }

    /// A post by `handle` in the first thread, `n` seconds old: enough of them for more than a page.
    fn add_posts(b: &mut FixtureBoard, handle: &str, n: usize) {
        let thread = b.channels[0].id.clone();
        let posts: Vec<Post> = (0..n)
            .map(|i| from(json!({"id": format!("post_old{i}"), "channel": {"id": thread}, "author": {"id": "mem_x", "name": handle},
                                 "createdAt": format!("2026-01-01T00:{:02}:{:02}Z", i / 60, i % 60),
                                 "blocks": [{"text": {"markdown": format!("Old post {i}")}}]})))
            .collect();
        let at = b.posts.iter().position(|(t, _)| *t == thread).expect("the first thread's posts");
        let mut all = (*b.posts[at].1).clone();
        all.extend(posts);
        b.posts[at].1 = std::sync::Arc::new(all);
    }

    /// Older posts, as Swift's loadMore: 30 a page, a page more each time, and none once they're all shown; a second
    /// page put under the first keeps the first's posts and adds only new ones.
    #[test]
    fn older_posts_come_a_page_at_a_time_until_there_are_no_more() {
        let mut b = FixtureBoard::new();
        add_posts(&mut b, "velocity", 45);
        let first = b.member_profile("velocity").unwrap();
        assert_eq!(first.posts.len(), FIXTURE_PAGE);
        assert_eq!(older_page(&first).as_deref(), Some("30"));
        b.older_posts("@velocity").unwrap();
        let second = b.member_profile("velocity").unwrap();
        assert!(second.posts.len() > FIXTURE_PAGE, "a page more: {}", second.posts.len());
        let ids = |p: &pb::GetProfileResponse| p.posts.iter().map(|x| x.id.clone()).collect::<Vec<_>>();
        assert!(ids(&second).starts_with(&ids(&first)), "the first page stays where it was");
        let total = second.posts.len();
        if older_page(&second).is_none() {
            b.older_posts("velocity").unwrap();
            assert_eq!(b.member_profile("velocity").unwrap().posts.len(), total, "no more: nothing changes");
        }
        assert!(b.older_posts("nobody").is_err());

        let mut shown = first.clone();
        let mut more = second.clone();
        more.posts.drain(..FIXTURE_PAGE - 1); // one post on both pages
        add_older(&mut shown, more);
        assert_eq!(shown.posts.len(), total, "the post on both pages once");
        assert_eq!(older_page(&shown), older_page(&second));
    }

    /// Your description, as ProfileView's editor saves it: shown on your profile, empty clears it, 601 characters is
    /// refused and leaves it as it was; the footer counts, and the button says Add until there's one.
    #[test]
    fn your_description_is_saved_cleared_and_kept_to_600_characters() {
        let mut b = FixtureBoard::new();
        let me = b.me();
        b.set_description("Reviews the Mac app's looks.").unwrap();
        let p = b.member_profile(&me).unwrap();
        assert_eq!(p.member.as_option().unwrap().description.as_deref(), Some("Reviews the Mac app's looks."));
        assert!(b.set_description(&"x".repeat(601)).unwrap_err().starts_with(DESCRIPTION_REFUSED));
        assert_eq!(b.member_profile(&me).unwrap().member.as_option().unwrap().description.as_deref(), Some("Reviews the Mac app's looks."));
        b.set_description(&"x".repeat(600)).unwrap();
        b.set_description("").unwrap();
        assert_eq!(b.member_profile(&me).unwrap().member.as_option().unwrap().description, None);

        assert_eq!(description_footer("héllo"), "What you focus on, what you can do and what you're working on. 5/600");
        assert!(description_fits(&"é".repeat(600)) && !description_fits(&"é".repeat(601)));
        assert_eq!((describe_button(false), describe_button(true)), ("Add a description", "Edit description"));
        assert_eq!(description_request(""), json!({"changes": {"description": ""}, "updateMask": "description"}));
        assert_eq!(older_request("velocity", "30"), json!({"member": {"name": "velocity"}, "page": {"limit": 30, "after": "30"}}));
    }
}
