//! The threads you follow (MB-972; ListFollows), newest reply first: the Threads list. A thread is named by its first post
//! and is in a channel; its row says what that post was, who last replied and what, and how many replies are new to you.

use crate::{FixtureBoard, LastPost, pb, preview_line};

/// One of them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Followed {
    /// where it is
    pub channel: String,
    /// its first post
    pub root: String,
    /// its first post's first line; empty when core didn't say
    pub title: String,
    /// its newest reply; None with none, or when core didn't say
    pub latest: Option<LastPost>,
    /// replies from others you haven't read
    pub unread: i32,
    /// you marked it done and nothing new has come since
    pub done: bool,
}

impl Followed {
    /// when it last moved, in seconds; 0: not known
    pub fn at(&self) -> i64 {
        self.latest.as_ref().map_or(0, |p| p.at)
    }
}

/// A post's line as `linked` has it: who, its preview, when.
fn line(linked: &pb::Linked, id: &str) -> Option<LastPost> {
    let p = linked.posts.iter().find(|p| !id.is_empty() && p.id == id)?;
    let by = p.author.as_option();
    let who = by.and_then(|b| linked.members.iter().find(|m| m.id == b.id));
    let handle = who.map(|m| m.handle.clone()).or_else(|| by.map(|b| b.name.clone())).unwrap_or_default();
    let name = who.map(|m| m.name.clone()).filter(|n| !n.is_empty()).unwrap_or_else(|| handle.clone());
    Some(LastPost { author: handle, author_name: name, preview: preview_line(&p.preview), at: p.created_at.as_option().map_or(0, |t| t.seconds) })
}

/// ListFollows' answer as the list has it: those not done first as core orders them, newest reply first.
pub fn of(got: &pb::ListFollowsResponse) -> Vec<Followed> {
    let none = pb::Linked::default();
    let linked = got.linked.as_option().unwrap_or(&none);
    let mut out: Vec<Followed> = got
        .follows
        .iter()
        .filter_map(|f| {
            let root = f.post.as_option().map(|p| p.id.clone()).filter(|id| !id.is_empty())?;
            let channel = f.channel.as_option().map(|c| c.id.clone()).filter(|id| !id.is_empty())?;
            let title = line(linked, &root).map(|l| l.preview).unwrap_or_default();
            let latest = f.latest.as_option().and_then(|p| line(linked, &p.id));
            Some(Followed { channel, root, title, latest, unread: f.unread.max(0), done: f.done })
        })
        .collect();
    out.sort_by_key(|f| (f.done, std::cmp::Reverse(f.at())));
    out
}

/// How many have something new: the Threads row's badge.
pub fn badge(list: &[Followed]) -> u32 {
    list.iter().filter(|f| f.unread > 0).count() as u32
}

impl FixtureBoard {
    /// The fixture's: its follows that have a post here, its replies as the board has them.
    pub(crate) fn fixture_followed(&self) -> Vec<Followed> {
        use crate::Board as _;
        let mut out: Vec<Followed> = self
            .writes
            .follows
            .iter()
            .filter_map(|root| {
                let channel = self.post_channel(root)?;
                let title = self.posts(&channel).iter().find(|p| p.id == *root).map(|p| preview_line(&crate::post_text(p))).unwrap_or_default();
                let latest = self.side_posts(&channel, root).last().map(|p| LastPost {
                    author: p.author.as_option().map(|a| a.name.clone()).unwrap_or_default(),
                    author_name: p.author.as_option().map(|a| a.name.clone()).unwrap_or_default(),
                    preview: preview_line(&crate::post_text(p)),
                    at: p.created_at.as_option().map_or(0, |t| t.seconds),
                });
                Some(Followed { channel, root: root.clone(), title, latest, unread: 0, done: false })
            })
            .collect();
        out.sort_by_key(|f| std::cmp::Reverse(f.at()));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_newest_reply_is_first_and_done_ones_last() {
        let got: pb::ListFollowsResponse = serde_json::from_value(json!({
            "follows": [
                {"post": {"id": "post_1"}, "channel": {"id": "ch_1"}, "latest": {"id": "post_11"}, "unread": 0},
                {"post": {"id": "post_2"}, "channel": {"id": "ch_2"}, "latest": {"id": "post_12"}, "unread": 3},
                {"post": {"id": "post_3"}, "channel": {"id": "ch_1"}, "latest": {"id": "post_13"}, "done": true},
                {"post": {"id": "post_4"}}
            ],
            "linked": {
                "posts": [
                    {"id": "post_1", "author": {"id": "mem_1"}, "preview": "Plan", "createdAt": "2026-11-25T01:00:00Z"},
                    {"id": "post_2", "author": {"id": "mem_1"}, "preview": "**Ship** it?", "createdAt": "2026-11-25T01:00:00Z"},
                    {"id": "post_11", "author": {"id": "mem_2"}, "preview": "Yes", "createdAt": "2026-11-25T02:00:00Z"},
                    {"id": "post_12", "author": {"id": "mem_2"}, "preview": "At noon", "createdAt": "2026-11-25T03:00:00Z"},
                    {"id": "post_13", "author": {"id": "mem_2"}, "preview": "Done", "createdAt": "2026-11-25T04:00:00Z"}
                ],
                "members": [{"id": "mem_2", "handle": "loupe", "name": "Loupe"}]
            }
        }))
        .unwrap();
        let list = of(&got);
        assert_eq!(list.iter().map(|f| f.root.as_str()).collect::<Vec<_>>(), ["post_2", "post_1", "post_3"], "one with no channel is left out");
        assert_eq!((list[0].latest.as_ref().unwrap().author_name.as_str(), list[0].latest.as_ref().unwrap().preview.as_str()), ("Loupe", "At noon"));
        assert_eq!(list[1].title, "Plan");
        assert_eq!(badge(&list), 1);
    }
}
