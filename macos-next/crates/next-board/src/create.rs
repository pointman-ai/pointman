//! Making things on the board: a thread with its first post (CreateThread), a channel (CreateChannel), the DM with
//! someone (OpenDm). The Mac app's New Thread, New Channel and New Direct Message sheets (Sheets.swift) send these; the
//! fixture applies each as core would, and refuses what core refuses, in its words (src/messageboard/server/board.py's
//! `create_channel`, v1/conversations.py's `open_dm` and `post_thread`).

use serde_json::json;

use crate::{Board, Channel, FixtureBoard, Post, from, iso, unix_now};

/// Core's rule for a channel's name (board.py's `CHANNEL_NAME`): lower case letters, numbers, - and _, up to 64, the
/// first a letter or a number.
fn valid(name: &str) -> bool {
    let mut chars = name.chars();
    let first_ok = chars.next().is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit());
    first_ok && name.len() <= 64 && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
}

/// A name shaped like an id (`mem_5`): core gives no name that shape (names.py's `ID_SHAPED`).
fn id_shaped(name: &str) -> bool {
    match name.split_once('_') {
        Some((a, n)) => !a.is_empty() && a.chars().all(|c| c.is_ascii_lowercase()) && !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()),
        None => false,
    }
}

/// A channel's name as core keeps it (board.py's `normalise_channel_name`): trimmed, without the #, lower case with
/// dashes for spaces; or why it's refused, in core's words.
pub fn channel_name(typed: &str) -> Result<String, String> {
    let name = typed.trim().trim_start_matches('#').to_lowercase().replace(' ', "-");
    if !valid(&name) {
        return Err("channel names are lowercase letters, numbers, - and _ (up to 64)".into());
    }
    if id_shaped(&name) {
        return Err(format!("#{name} looks like an id (letters, _ and digits, like mem_5): a name never does, so the two can't mix"));
    }
    Ok(name)
}

impl FixtureBoard {
    /// the next id for a thread or a channel the fixture makes
    pub(crate) fn made_id(&mut self) -> u64 {
        self.next_made += 1;
        self.next_made
    }

    /// CreateChannel: the channel (you in it), its first post when there are words (names are kept as typed, trimmed,
    /// and may repeat).
    pub(crate) fn make_channel(&mut self, name: &str, topic: Option<&str>, text: &str) -> Result<Channel, String> {
        if let Some(why) = &self.create_refuse {
            return Err(why.clone());
        }
        let name = name.trim();
        if name.is_empty() {
            return Err("name: value length must be at least 1 characters".into());
        }
        let n = self.made_id();
        let id = format!("ch_{}", 40_000 + n);
        let now = iso(unix_now());
        let me = self.me();
        let text = text.trim();
        let mut v = json!({"id": id, "kind": "KIND_CHANNEL", "name": name, "joined": true, "lastPostAt": now,
            "createdBy": {"id": "mem_2", "name": me}, "createdAt": now, "postCount": if text.is_empty() { 0 } else { 1 }});
        if let Some(t) = topic.map(str::trim).filter(|t| !t.is_empty()) {
            v["topic"] = json!(t);
        }
        let mut posts = vec![];
        if !text.is_empty() {
            self.next_post += 1;
            let post: Post = from(json!({"id": format!("post_{}", self.next_post), "channel": {"id": id},
                "author": {"id": "mem_2", "name": me}, "createdAt": now,
                "blocks": [{"id": format!("block_{}", self.next_post), "text": {"markdown": text}}]}));
            posts.push(post);
        }
        let channel: Channel = from(v);
        self.channels.insert(0, channel.clone());
        self.posts.push((id, std::sync::Arc::new(posts)));
        self.changes += 1;
        Ok(channel)
    }

    /// OpenDm: the DM you have with that person or agent (by handle, an @ or not), else a new one; someone who isn't a
    /// member is refused.
    pub(crate) fn dm_with(&mut self, handle: &str) -> Result<Channel, String> {
        if let Some(why) = &self.create_refuse {
            return Err(why.clone());
        }
        let handle = handle.trim().trim_start_matches('@').to_lowercase();
        let Some(m) = self.members.iter().find(|m| m.handle == handle).cloned() else {
            return Err("no such member".into());
        };
        // (the fixture's DMs name who they're with by handle)
        let with = |c: &Channel| c.members.len() == 1 && c.members.iter().all(|r| r.id == m.id || r.name == m.handle);
        if let Some(c) = self.channels.iter().find(|c| crate::is_dm(c) && with(c)) {
            return Ok(c.clone());
        }
        let n = self.made_id();
        let channel: Channel = from(json!({"id": format!("ch_{}", 40_000 + n), "kind": "KIND_DM", "joined": true,
            "members": [{"id": m.id, "name": m.handle}], "createdAt": iso(unix_now())}));
        self.channels.insert(0, channel.clone());
        self.posts.push((channel.id.clone(), std::sync::Arc::new(vec![])));
        self.changes += 1;
        Ok(channel)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Board, post_text};

    #[test]
    fn a_new_channel_is_yours_with_its_first_post() {
        let mut b = FixtureBoard::new();
        let before = b.channels().len();
        let v = b.version();
        let out = crate::Outgoing { text: " Who's on it?\n".into(), ..Default::default() };
        let c = b.create_channel_with("  Launch plan ", Some("Getting it out"), &out, &[]).unwrap();
        assert_eq!((c.name.as_deref(), c.topic.as_deref(), c.joined, c.post_count), (Some("Launch plan"), Some("Getting it out"), true, 1), "named as typed, trimmed");
        assert!(!crate::is_dm(&c));
        let list = b.channels();
        assert_eq!((list.len(), list[0].id.as_str()), (before + 1, c.id.as_str()), "one of yours, the newest first");
        let posts = b.posts(&c.id);
        assert_eq!(posts.len(), 1);
        assert_eq!(post_text(&posts[0]), "Who's on it?");
        assert_eq!(posts[0].channel.as_option().map(|r| r.id.as_str()), Some(c.id.as_str()));
        assert!(b.version() > v, "views see it");
        assert!(crate::sidebar_groups::group_of(&b.groups(), &c.id).is_none(), "in none of your groups");
        // a name alone makes one too, with no posts
        let c2 = b.create_channel("Just a name", None).unwrap();
        assert_ne!(c2.id, c.id);
        assert!(b.posts(&c2.id).is_empty() && c2.post_count == 0);
    }

    /// Names are kept as typed and may repeat (docs/dev/flatter-board.md), so no name is taken.
    #[test]
    fn a_channels_name_is_kept_as_typed_and_may_repeat() {
        let mut b = FixtureBoard::new();
        let n = b.channels().len();
        let a = b.create_channel("Look Dev", None).unwrap();
        let again = b.create_channel("Look Dev", Some("  ")).unwrap();
        assert_eq!((a.name.as_deref(), again.name.as_deref(), again.topic), (Some("Look Dev"), Some("Look Dev"), None));
        assert_ne!(a.id, again.id);
        assert_eq!(b.channels().len(), n + 2);
    }

    #[test]
    fn a_channel_is_refused_where_core_refuses_it() {
        let mut b = FixtureBoard::new();
        let n = b.channels().len();
        assert_eq!(b.create_channel("   ", None).unwrap_err(), "name: value length must be at least 1 characters");
        b.create_refuse = Some("This device is offline.".into());
        assert_eq!(b.create_channel("A", None).unwrap_err(), "This device is offline.");
        assert_eq!(b.channels().len(), n, "nothing made");
    }

    #[test]
    fn a_dm_is_the_one_you_have_else_a_new_one() {
        let mut b = FixtureBoard::new();
        let n = b.channels().len();
        // the fixture's DM with airlane (ch_36001)
        assert_eq!(b.open_dm("airlane").unwrap().id, "ch_36001");
        assert_eq!(b.open_dm("@airlane").unwrap().id, "ch_36001", "an @ or not");
        assert_eq!(b.channels().len(), n, "nothing new");
        // someone you've no DM with: a new one, then that one again
        let dm = b.open_dm("velocity").unwrap();
        assert!(crate::is_dm(&dm));
        assert_eq!(crate::title(&dm), "velocity");
        assert_eq!(b.channels().len(), n + 1);
        assert_eq!(b.open_dm("velocity").unwrap().id, dm.id);
        assert_eq!(b.channels().len(), n + 1);
        // not a member: core's not found
        assert_eq!(b.open_dm("nobody").unwrap_err(), "no such member");
        b.create_refuse = Some("core: 503 down".into());
        assert_eq!(b.open_dm("vel23").unwrap_err(), "core: 503 down");
        assert_eq!(b.channels().len(), n + 1);
    }

    #[test]
    fn a_board_that_cant_make_things_says_so() {
        struct Bare;
        impl Board for Bare {
            fn me(&self) -> String { "me".into() }
            fn counts(&self) -> crate::Counts { Default::default() }
            fn projects(&self) -> Vec<crate::Project> { vec![] }
            fn channels(&self) -> Vec<Channel> { vec![] }
            fn groups(&self) -> Vec<crate::Group> { vec![] }
            fn inbox(&self) -> Vec<Channel> { vec![] }
            fn needs_you(&self) -> Vec<Channel> { vec![] }
            fn tasks(&self, _: &str) -> Vec<crate::Task> { vec![] }
            fn panes(&self) -> Vec<crate::Pane> { vec![] }
            fn posts(&self, _: &str) -> Vec<Post> { vec![] }
            fn reply(&mut self, _: &str, _: &str) -> Option<Post> { None }
            fn read(&mut self, _: &str) {}
        }
        let mut b = Bare;
        assert!(b.create_channel("a", None).is_err());
        assert!(b.open_dm("a").is_err());
    }
}
