//! Making things on the board: a thread with its first post (CreateThread), a channel (CreateChannel), the DM with
//! someone (OpenDm). The Mac app's New Thread, New Channel and New Direct Message sheets (Sheets.swift) send these; the
//! fixture applies each as core would, and refuses what core refuses, in its words (src/messageboard/server/board.py's
//! `create_channel`, v1/conversations.py's `open_dm` and `post_thread`).

use serde_json::json;

use crate::{Board, Channel, FixtureBoard, Post, Thread, from, iso, unix_now};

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

    /// CreateThread: the thread first in its channel's list, its first post (the words, if any) in its posts.
    pub(crate) fn make_thread(&mut self, channel: &str, title: &str, text: &str) -> Result<Thread, String> {
        if let Some(why) = &self.create_refuse {
            return Err(why.clone());
        }
        if !self.channels.iter().any(|c| c.id == channel) {
            return Err("no such channel".into());
        }
        let title = title.trim();
        if title.is_empty() {
            return Err("title: value length must be at least 1 characters".into());
        }
        let n = self.made_id();
        let id = format!("ch_{}", 40_000 + n);
        let now = iso(unix_now());
        let me = self.me();
        let text = text.trim();
        self.next_post += 1;
        let blocks = if text.is_empty() { json!([]) } else { json!([{"id": format!("block_{}", self.next_post), "text": {"markdown": text}}]) };
        let post: Post = from(json!({"id": format!("post_{}", self.next_post), "channel": {"id": id},
            "author": {"id": "mem_2", "name": me}, "createdAt": now, "blocks": blocks}));
        let preview: String = text.chars().take(90).collect();
        let thread: Thread = from(json!({"id": id, "channel": {"id": channel}, "title": title,
            "startedBy": {"id": "mem_2", "name": me}, "createdAt": now, "replies": 0,
            "preview": if preview.is_empty() { None } else { Some(preview) }, "lastPostAt": now}));
        self.channels.insert(0, (channel.to_string(), thread.clone()));
        self.posts.push((id, std::sync::Arc::new(vec![post])));
        if let Some(c) = self.channels.iter_mut().find(|c| c.id == channel) {
            c.thread_count += 1;
        }
        self.changes += 1;
        Ok(thread)
    }

    /// CreateChannel: a channel of that name (as core keeps it) and topic, with no threads yet; a name that's taken
    /// (by a channel, not a DM) is refused.
    pub(crate) fn make_channel(&mut self, name: &str, topic: Option<&str>) -> Result<Channel, String> {
        if let Some(why) = &self.create_refuse {
            return Err(why.clone());
        }
        let name = channel_name(name)?;
        if self.channels.iter().any(|c| !crate::is_dm(c) && c.name.as_deref() == Some(name.as_str())) {
            return Err(format!("#{name} already exists"));
        }
        let n = self.made_id();
        let mut v = json!({"id": format!("ch_{}", 100 + n), "kind": "KIND_CHANNEL", "name": name, "threadCount": 0});
        if let Some(t) = topic.filter(|t| !t.is_empty()) {
            v["topic"] = json!(t);
        }
        let channel: Channel = from(v);
        self.channels.push(channel.clone());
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
        let channel: Channel = from(json!({"id": format!("ch_{}", 100 + n), "kind": "KIND_DM",
            "members": [{"id": m.id, "name": m.handle}], "threadCount": 0}));
        self.channels.push(channel.clone());
        self.changes += 1;
        Ok(channel)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Board, post_text};

    #[test]
    fn a_new_thread_is_first_in_its_channel_with_its_first_post() {
        let mut b = FixtureBoard::new();
        let before = b.threads("grp_3").len();
        let count = b.channels().iter().find(|c| c.id == "grp_3").unwrap().thread_count;
        let v = b.version();
        let t = b.start_thread("grp_3", "  Launch plan ", " Who's on it?\n").unwrap();
        assert_eq!(t.title, "Launch plan", "trimmed, as Swift sends it");
        assert_eq!(t.channel.as_option().map(|c| c.id.as_str()), Some("grp_3"));
        let list = b.threads("grp_3");
        assert_eq!((list.len(), list[0].id.as_str()), (before + 1, t.id.as_str()), "first in its channel");
        let posts = b.posts(&t.id);
        assert_eq!(posts.len(), 1);
        assert_eq!(post_text(&posts[0]), "Who's on it?");
        assert_eq!(b.channels().iter().find(|c| c.id == "grp_3").unwrap().thread_count, count + 1);
        assert!(b.version() > v, "views see it");
        // a title alone starts one too, with an empty first post
        let t2 = b.start_thread("grp_3", "Just a title", "").unwrap();
        assert_ne!(t2.id, t.id);
        assert!(b.posts(&t2.id)[0].blocks.is_empty());
    }

    #[test]
    fn a_thread_is_refused_where_core_refuses_it() {
        let mut b = FixtureBoard::new();
        let n = b.threads("grp_3").len();
        assert_eq!(b.start_thread("ch_nope", "A", "b").unwrap_err(), "no such channel");
        assert_eq!(b.start_thread("grp_3", "   ", "b").unwrap_err(), "title: value length must be at least 1 characters");
        b.create_refuse = Some("This device is offline.".into());
        assert_eq!(b.start_thread("grp_3", "A", "b").unwrap_err(), "This device is offline.");
        assert_eq!(b.threads("grp_3").len(), n, "nothing made");
    }

    #[test]
    fn a_new_channel_is_named_as_core_names_it_and_a_taken_name_is_refused() {
        let mut b = FixtureBoard::new();
        let n = b.channels().len();
        let c = b.create_channel("#Look Dev", Some("Looks for the app")).unwrap();
        assert_eq!((c.name.as_deref(), c.topic.as_deref()), (Some("look-dev"), Some("Looks for the app")));
        assert!(!crate::is_dm(&c));
        assert_eq!(b.channels().len(), n + 1);
        assert!(b.channels().iter().any(|x| x.id == c.id));
        assert!(b.threads(&c.id).is_empty());
        // no topic: none
        assert_eq!(b.create_channel("thumbnails", None).unwrap().topic, None);
        assert_eq!(b.create_channel("ideas", Some("")).unwrap().topic, None);
        // taken: refused in core's words, nothing made
        assert_eq!(b.create_channel("General", None).unwrap_err(), "#general already exists");
        assert_eq!(b.create_channel("look dev", None).unwrap_err(), "#look-dev already exists");
        assert_eq!(b.create_channel("what?", None).unwrap_err(), "channel names are lowercase letters, numbers, - and _ (up to 64)");
        assert_eq!(b.create_channel("   ", None).unwrap_err(), "channel names are lowercase letters, numbers, - and _ (up to 64)");
        assert!(b.create_channel("grp_12", None).unwrap_err().starts_with("#grp_12 looks like an id"));
        assert_eq!(b.channels().len(), n + 3);
        // a DM's members' names aren't a channel's name
        assert!(b.create_channel("airlane", None).is_ok());
    }

    #[test]
    fn a_dm_is_the_one_you_have_else_a_new_one() {
        let mut b = FixtureBoard::new();
        let n = b.channels().len();
        // the fixture's DM with airlane (grp_11)
        assert_eq!(b.open_dm("airlane").unwrap().id, "grp_11");
        assert_eq!(b.open_dm("@airlane").unwrap().id, "grp_11", "an @ or not");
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
            fn threads(&self, _: &str) -> Vec<Thread> { vec![] }
            fn inbox(&self) -> Vec<Thread> { vec![] }
            fn needs_you(&self) -> Vec<Thread> { vec![] }
            fn tasks(&self, _: &str) -> Vec<crate::Task> { vec![] }
            fn panes(&self) -> Vec<crate::Pane> { vec![] }
            fn posts(&self, _: &str) -> Vec<Post> { vec![] }
            fn reply(&mut self, _: &str, _: &str) -> Option<Post> { None }
            fn read(&mut self, _: &str) {}
        }
        let mut b = Bare;
        assert!(b.start_thread("grp_1", "A", "").is_err());
        assert!(b.create_channel("a", None).is_err());
        assert!(b.open_dm("a").is_err());
    }
}
