//! Board writes (VEL-46): pinning a post (PinPost, UnpinPost), following a side thread (CreateFollow, DeleteFollow)
//! and Stop on the banner (ControlPane with no grant). Each shows at once and core is told after, as the Swift app does
//! (ios/MessageBoard/Support/PostPins.swift's `pin` and `sendPin`): one core turns down is put back as it was, unless
//! it's been changed again since, and its line ("Couldn't pin it: …", in core's words) waits in `take_refused` for the
//! app to show. An unpin core says wasn't pinned is unpinned all the same.
//!
//! The fixture applies each write at once and keeps what it asked of core (`acts`, as a stand-in core would note
//! them). With `refuse` set, core turns the writes from then on down: each is put back at the app's next look
//! (`take_refused`, every poll), as a refusal would come after the write showed.

use crate::controlled::Grant;
use crate::pins::Pin;
use crate::{Board, Epic, FixtureBoard, Post, Task, pb, post_text, reactions};

/// A board that can't do a write says so (a board with no core, or one too old).
pub const CANT: &str = "This board can't do that yet";

/// What the fixture does for writes, and what's been asked of its core.
#[derive(Debug, Default)]
pub struct WritesFixture {
    /// the posts whose side threads you follow (ListFollows), the first followed first
    pub follows: Vec<String>,
    /// set: core turns down every write from now on, saying this
    pub refuse: Option<String>,
    /// what's been asked of core, in order: `PinPost post_1 side=false`, `UnpinPost post_1`, `CreateFollow post_1`,
    /// `DeleteFollow post_1`, `ControlPane pane_1 stop`
    pub acts: Vec<String>,
    /// writes core has turned down, to put back at the app's next look: what to put back, and the line saying so
    turned_down: Vec<(Back, String)>,
    /// dd-files: what the secrets stored came to, not yet taken (vault.rs)
    pub(crate) secrets: Vec<crate::vault::SecretStored>,
}

/// How a write is put back.
#[derive(Debug)]
pub(crate) enum Back {
    /// the post's pin as it was (None: not pinned), unless it's been pinned otherwise since (`now`: what the write made it)
    Pin { post: String, was: Option<Pin>, now: Option<bool> },
    /// following the root's side thread or not, unless it's been changed since
    Follow { root: String, was: bool },
    /// the grant Stop ended
    Grant(Grant),
    /// a task as it was before a move or a replan, unless changed since (`made`: as the write left it; task_writes.rs)
    Task { was: Box<Task>, made: Box<Task> },
    /// an epic as it was before a replan, the same way
    Epic { was: Box<Epic>, made: Box<Epic> },
    /// a thread as it was before a rename, an archive or a sync stopped, unless changed since (`made`: as the write left
    /// it; thread_writes.rs)
    Thread { was: Box<crate::Thread>, made: Box<crate::Thread> },
    /// a Needs-you post marked complete or dismissed: back on Needs you and Asked of you (thread_writes.rs)
    Needs(String),
    /// a Needs you record taken off it: back on it (thread_writes.rs)
    Record(String),
    /// a task deleted, and where it was among the tasks: back there (task_close.rs)
    Deleted { task: Box<crate::Task>, at: usize },
    /// a project as it was before it was archived or restored, unless changed since (project_writes.rs)
    Project { was: Box<crate::Project>, made: Box<crate::Project> },
    /// the workspace's Traces kept for as it was, unless it's been changed since (`now`: what the write made it)
    TraceDays { was: i32, now: i32 },
    /// your settings' keys as they were (config_writes.rs): (key, was, as the write made it), each put back unless
    /// changed since
    Config(Vec<(String, serde_json::Value, serde_json::Value)>),
    /// an MCP server as it was before a save or a removal (None: not there), unless changed since (`made`: as the write
    /// left it; mcp_writes.rs)
    Extension { name: String, was: Option<Box<crate::Extension>>, made: Option<Box<crate::Extension>> },
    /// a file deleted: it, and the posts that showed it, as they were (file_writes.rs)
    File(Box<crate::file_writes::Deleted>),
    /// a file shared: its post, and the thread it made (file_writes.rs)
    Share(crate::file_writes::Shared),
    /// a machine asked for work (CreateJob, file_writes.rs): nothing showed for it, so nothing to put back but its line
    Request,
    /// your reaction as it was (`was`: on), unless it's been changed since (reactions.rs)
    Reaction { thread: String, post: String, emoji: String, was: bool },
    /// VEL-105 step 5: Share panes as it was, unless it's been changed since (`now`: what the write made it)
    Shares { now: bool },
}

/// A pin as it shows at once, before core's answer: from the post as the thread draws it (Swift's `PostPin(m, side:,
/// model:)`). Its words on one line, at most 200 characters, as core's excerpt.
pub fn provisional(post: &Post, thread: &str, thread_title: &str, channel: Option<(&str, &str)>, author_name: Option<String>, side: bool, now: i64) -> Pin {
    let words = post_text(post).split_whitespace().collect::<Vec<_>>().join(" ");
    let author = post.author.as_option().map(|a| a.name.clone()).filter(|h| !h.is_empty());
    Pin {
        post: post.id.clone(),
        thread: thread.to_string(),
        channel: channel.map(|(id, _)| id.to_string()),
        in_thread: post.in_thread.as_option().map(|r| r.id.clone()).filter(|id| !id.is_empty()),
        side,
        pinned_at: now,
        author_name: author_name.or_else(|| author.as_ref().map(|h| format!("@{h}"))).unwrap_or_else(|| "someone who's gone".into()),
        author,
        excerpt: words.chars().take(200).collect(),
        thread_title: thread_title.to_string(),
        channel_name: channel.map(|(_, n)| n.to_string()).unwrap_or_default(),
        missing: false,
        active_at: Some(now),
        unread: 0,
    }
}

impl FixtureBoard {
    fn find_post(&self, id: &str) -> Option<(String, Post)> {
        for (thread, posts) in &self.posts {
            if let Some(p) = posts.iter().find(|p| p.id == id) {
                return Some((thread.clone(), p.clone()));
            }
        }
        self.sides.iter().find_map(|(t, _, replies)| replies.iter().find(|p| p.id == id).map(|p| (t.clone(), p.clone())))
    }

    /// The pin the post makes, named as the fixture names its thread, channel and author.
    fn pin_of(&self, post: &str, side: bool) -> Option<Pin> {
        let (thread, p) = self.find_post(post)?;
        let (channel, t) = self.threads.iter().find(|(_, t)| t.id == thread)?;
        let ch = self.channels.iter().find(|c| &c.id == channel);
        let ch_name = ch.map(|c| if crate::is_dm(c) { "a DM".to_string() } else { format!("#{}", c.name.as_deref().unwrap_or_default()) });
        let author = p.author.as_option().map(|a| a.name.clone());
        let name = author.and_then(|h| self.members.iter().find(|m| m.handle == h).map(|m| m.name.clone()).filter(|n| !n.is_empty()));
        Some(provisional(&p, &thread, &t.title, ch_name.as_deref().map(|n| (channel.as_str(), n)), name, side, crate::unix_now()))
    }

    fn set_pin(&mut self, post: &str, pin: Option<Pin>) {
        let list = self.pins.get_or_insert_with(Vec::new);
        list.retain(|p| p.post != post);
        if let Some(p) = pin {
            list.insert(0, p);
        }
        self.changes += 1;
    }

    /// Core's answer to a write: taken, or turned down (`refuse`), to be put back at the app's next look. `back`
    /// None: core's refusal isn't a failure here (an unpin of one that wasn't pinned).
    pub(crate) fn answer(&mut self, act: String, back: Option<Back>, line: &str) {
        self.writes.acts.push(act);
        if let (Some(why), Some(back)) = (self.writes.refuse.clone(), back) {
            self.writes.turned_down.push((back, format!("{line}: {why}")));
        }
    }

    pub(crate) fn write_pin(&mut self, post: &str, side: bool) -> Result<(), String> {
        let was = self.pins.as_ref().and_then(|l| l.iter().find(|p| p.post == post).cloned());
        if was.as_ref().is_some_and(|p| p.side == side) {
            return Ok(());
        }
        let Some(pin) = self.pin_of(post, side) else { return Err("That post isn't on this board".into()) };
        self.set_pin(post, Some(pin));
        self.answer(format!("PinPost {post} side={side}"), Some(Back::Pin { post: post.into(), was, now: Some(side) }), "Couldn't pin it");
        Ok(())
    }

    pub(crate) fn write_unpin(&mut self, post: &str) -> Result<(), String> {
        let was = self.pins.as_ref().and_then(|l| l.iter().find(|p| p.post == post).cloned());
        self.set_pin(post, None);
        // core's 404 for one that wasn't pinned: unpinned all the same
        let back = was.is_some().then(|| Back::Pin { post: post.into(), was, now: None });
        self.answer(format!("UnpinPost {post}"), back, "Couldn't unpin it");
        Ok(())
    }

    pub(crate) fn write_follow(&mut self, root: &str, on: bool) -> Result<(), String> {
        let was = self.writes.follows.iter().any(|r| r == root);
        if was == on {
            return Ok(());
        }
        if on {
            self.writes.follows.push(root.to_string());
        } else {
            self.writes.follows.retain(|r| r != root);
        }
        self.changes += 1;
        let (act, line) = if on { ("CreateFollow", "Couldn't follow") } else { ("DeleteFollow", "Couldn't unfollow") };
        self.answer(format!("{act} {root}"), Some(Back::Follow { root: root.into(), was }), line);
        Ok(())
    }

    /// yours on the post, as the fixture's people name you
    fn me_ref(&self) -> pb::MemberRef {
        pb::MemberRef { id: "mem_2".into(), name: self.me(), ..Default::default() }
    }

    /// a thread's activity, as ListPosts would have it (a thread with none gets an entry)
    fn activity_mut(&mut self, thread: &str) -> &mut Vec<crate::PostActivity> {
        let at = match self.context.iter().position(|(t, _)| t == thread) {
            Some(i) => i,
            None => {
                self.context.push((thread.to_string(), Default::default()));
                self.context.len() - 1
            }
        };
        &mut self.context[at].1.activity
    }

    pub(crate) fn write_react(&mut self, post: &str, emoji: &str) -> Result<bool, String> {
        let Some((thread, _)) = self.find_post(post) else { return Err("That post isn't on this board".into()) };
        let me = self.me_ref();
        let on = !reactions::mine(&self.activity(&thread), post, emoji, &me);
        reactions::set(self.activity_mut(&thread), post, emoji, &me, on);
        self.changes += 1;
        let (method, _) = reactions::request(post, emoji, on);
        let back = Back::Reaction { thread, post: post.into(), emoji: emoji.into(), was: !on };
        self.answer(format!("{method} {post} {emoji}"), Some(back), reactions::REFUSED);
        Ok(on)
    }

    pub(crate) fn write_stop(&mut self, pane: &str) -> Result<(), String> {
        let Some(grant) = self.controlled.grant(pane) else { return Ok(()) };
        self.controlled.end(pane);
        self.changes += 1;
        self.answer(format!("ControlPane {pane} stop"), Some(Back::Grant(grant)), "Couldn't stop it");
        Ok(())
    }

    /// Puts back the writes core turned down, unless changed again since; their lines, the first first. The last is
    /// put back first, so two turned down in a row end where the first began.
    pub(crate) fn take_turned_down(&mut self) -> Vec<String> {
        let mut lines = vec![];
        for (back, line) in std::mem::take(&mut self.writes.turned_down).into_iter().rev() {
            match back {
                Back::Pin { post, was, now } => {
                    if self.pinned(&post) == now {
                        self.set_pin(&post, was);
                        lines.push(line);
                    }
                }
                Back::Follow { root, was } => {
                    if self.writes.follows.iter().any(|r| r == &root) != was {
                        if was {
                            self.writes.follows.push(root);
                        } else {
                            self.writes.follows.retain(|r| r != &root);
                        }
                        self.changes += 1;
                        lines.push(line);
                    }
                }
                Back::Grant(g) => {
                    self.controlled.put(g);
                    self.changes += 1;
                    lines.push(line);
                }
                Back::Task { was, made } => {
                    if let Some(t) = self.tasks.iter_mut().find(|t| **t == *made) {
                        *t = *was;
                        self.changes += 1;
                        lines.push(line);
                    }
                }
                Back::Epic { was, made } => {
                    if let Some(e) = self.epics.iter_mut().find(|e| **e == *made) {
                        *e = *was;
                        self.changes += 1;
                        lines.push(line);
                    }
                }
                Back::Thread { was, made } => {
                    if self.put_back_thread(*was, *made) {
                        lines.push(line);
                    }
                }
                Back::Needs(post) => {
                    if self.put_back_needs(&post) {
                        lines.push(line);
                    }
                }
                Back::Record(record) => {
                    if self.put_back_record(&record) {
                        lines.push(line);
                    }
                }
                Back::Deleted { task, at } => {
                    if self.put_back_deleted(*task, at) {
                        lines.push(line);
                    }
                }
                Back::Project { was, made } => {
                    if self.put_back_project(*was, *made) {
                        lines.push(line);
                    }
                }
                Back::Extension { name, was, made } => {
                    if self.put_back_extension(&name, was.map(|e| *e), made.map(|e| *e)) {
                        lines.push(line);
                    }
                }
                Back::TraceDays { was, now } => {
                    if self.workspace.trace_days == now {
                        self.workspace.trace_days = was;
                        self.changes += 1;
                        lines.push(line);
                    }
                }
                Back::Shares { now } => {
                    if self.shares_panes == Some(now) {
                        self.shares_panes = Some(!now);
                        self.changes += 1;
                        lines.push(line);
                    }
                }
                Back::Config(keys) => {
                    if self.put_config_back(keys) {
                        lines.push(line);
                    }
                }
                Back::File(d) => {
                    if self.put_back_file(*d) {
                        lines.push(line);
                    }
                }
                Back::Share(s) => {
                    if self.take_back_share(s) {
                        lines.push(line);
                    }
                }
                Back::Request => lines.push(line),
                Back::Reaction { thread, post, emoji, was } => {
                    let me = self.me_ref();
                    if reactions::set(self.activity_mut(&thread), &post, &emoji, &me, was) {
                        self.changes += 1;
                        lines.push(line);
                    }
                }
            }
        }
        lines.reverse();
        lines
    }

    /// What's been asked of core so far (`WritesFixture::acts`).
    pub fn acts(&self) -> &[String] {
        &self.writes.acts
    }

    /// From now on core turns writes down, saying `why` (None: takes them again).
    pub fn refuse_writes(&mut self, why: Option<&str>) {
        self.writes.refuse = why.map(str::to_string);
    }

    /// A reply in a side thread follows it, as core has it (the Swift app reads the follows again after one).
    pub(crate) fn replied_in(&mut self, root: &str) {
        if !self.writes.follows.iter().any(|r| r == root) {
            self.writes.follows.push(root.to_string());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::controlled;

    fn board() -> FixtureBoard {
        FixtureBoard::new()
    }

    fn first_post(b: &FixtureBoard, thread: &str) -> String {
        b.posts(thread)[0].id.clone()
    }

    #[test]
    fn a_pin_shows_at_once_newest_first_named_as_its_thread_and_core_hears_it() {
        let mut b = board();
        let post = first_post(&b, "ch_30003");
        let before = b.version();
        b.pin_post(&post, false).unwrap();
        assert!(b.version() > before, "the screens draw it again");
        assert_eq!(b.pinned(&post), Some(false));
        let pins = b.pins().unwrap();
        let pin = &pins[0];
        assert_eq!(pin.post, post, "the newest first");
        assert_eq!(pin.thread, "ch_30003");
        assert!(!pin.excerpt.is_empty() && !pin.excerpt.contains('\n'), "its words on one line: {:?}", pin.excerpt);
        assert!(pin.place().starts_with("Every block · #"), "{}", pin.place());
        assert_eq!(b.acts(), [format!("PinPost {post} side=false")]);
        // with its side thread: the same pin, its side changed
        b.pin_post(&post, true).unwrap();
        assert_eq!(b.pinned(&post), Some(true));
        assert_eq!(b.pins().unwrap().iter().filter(|p| p.post == post).count(), 1, "one pin a post");
        // again as it is: nothing asked
        b.pin_post(&post, true).unwrap();
        assert_eq!(b.acts().len(), 2);
        b.unpin_post(&post).unwrap();
        assert_eq!(b.pinned(&post), None);
        assert_eq!(b.acts().last().unwrap(), &format!("UnpinPost {post}"));
        assert!(b.take_refused().is_empty(), "core took them all");
    }

    #[test]
    fn a_pin_core_turns_down_goes_back_at_the_next_look_saying_why() {
        let mut b = board();
        let post = first_post(&b, "ch_30003");
        b.refuse_writes(Some("no such post"));
        b.pin_post(&post, false).unwrap();
        assert_eq!(b.pinned(&post), Some(false), "shown at once, before core's answer");
        assert_eq!(b.take_refused(), ["Couldn't pin it: no such post"]);
        assert_eq!(b.pinned(&post), None, "put back");
        assert!(b.take_refused().is_empty(), "said once");
        // one already pinned, unpinned and turned down: pinned again as it was
        let pinned = b.pins().unwrap()[0].clone();
        b.unpin_post(&pinned.post).unwrap();
        assert_eq!(b.pinned(&pinned.post), None);
        assert_eq!(b.take_refused(), ["Couldn't unpin it: no such post"]);
        assert_eq!(b.pins().unwrap()[0], pinned, "its row as it was");
        // changed again since (pinned, then unpinned before core's answer): the newest stands, nothing put back
        b.pin_post(&post, false).unwrap();
        b.refuse_writes(None);
        b.unpin_post(&post).unwrap();
        assert!(b.take_refused().is_empty(), "the pin's refusal is moot: {:?}", b.pins().unwrap().first());
        assert_eq!(b.pinned(&post), None);
    }

    #[test]
    fn an_unpin_of_one_that_wasnt_pinned_is_unpinned_all_the_same() {
        let mut b = board();
        let post = first_post(&b, "ch_30003");
        b.refuse_writes(Some("no such pin of yours"));
        b.unpin_post(&post).unwrap();
        assert!(b.take_refused().is_empty(), "core's 404: not a failure");
        assert_eq!(b.pinned(&post), None);
    }

    #[test]
    fn following_shows_at_once_and_a_refusal_puts_it_back() {
        let mut b = board();
        let root = first_post(&b, "ch_30003");
        assert_eq!(b.following(&root), Some(false), "the fixture knows its follows");
        b.follow(&root, true).unwrap();
        assert_eq!(b.following(&root), Some(true));
        assert_eq!(b.acts(), [format!("CreateFollow {root}")]);
        b.refuse_writes(Some("offline"));
        b.follow(&root, false).unwrap();
        assert_eq!(b.following(&root), Some(false), "at once");
        assert_eq!(b.take_refused(), ["Couldn't unfollow: offline"]);
        assert_eq!(b.following(&root), Some(true), "back");
        assert_eq!(b.acts().last().unwrap(), &format!("DeleteFollow {root}"));
    }

    #[test]
    fn stop_ends_the_grant_at_once_and_a_refusal_brings_it_back() {
        let mut b = board();
        let now = crate::unix_now();
        b.controlled.take(&controlled::fixture_grant("mac-m4", "pane_7", now + 600), now);
        b.stop_control("pane_7").unwrap();
        assert!(b.controlled().here(Some("mac-m4"), None, now).is_empty(), "the banner goes at once");
        assert_eq!(b.acts(), ["ControlPane pane_7 stop"]);
        b.controlled.take(&controlled::fixture_grant("mac-m4", "pane_7", now + 600), now);
        b.refuse_writes(Some("Pointman isn't open on that machine"));
        b.stop_control("pane_7").unwrap();
        assert!(b.controlled().here(Some("mac-m4"), None, now).is_empty());
        assert_eq!(b.take_refused(), ["Couldn't stop it: Pointman isn't open on that machine"]);
        assert_eq!(b.controlled().here(Some("mac-m4"), None, now).len(), 1, "it still holds");
        // a pane with no grant: nothing to stop, nothing asked
        b.stop_control("pane_8").unwrap();
        assert_eq!(b.acts().len(), 2);
    }

    #[test]
    fn a_board_without_writes_says_so_and_changes_nothing() {
        use crate::*;
        struct Bare;
        impl Board for Bare {
            fn me(&self) -> String { String::new() }
            fn counts(&self) -> Counts { Counts::default() }
            fn projects(&self) -> Vec<Project> { vec![] }
            fn channels(&self) -> Vec<Channel> { vec![] }
            fn groups(&self) -> Vec<Group> { vec![] }
            fn threads(&self, _: &str) -> Vec<Thread> { vec![] }
            fn inbox(&self) -> Vec<Thread> { vec![] }
            fn needs_you(&self) -> Vec<Thread> { vec![] }
            fn tasks(&self, _: &str) -> Vec<Task> { vec![] }
            fn panes(&self) -> Vec<Pane> { vec![] }
            fn posts(&self, _: &str) -> Vec<Post> { vec![] }
            fn reply(&mut self, _: &str, _: &str) -> Option<Post> { None }
            fn read(&mut self, _: &str) {}
        }
        let mut b = Bare;
        let errs: Vec<String> = [b.pin_post("post_1", false), b.unpin_post("post_1"), b.follow("post_1", true), b.stop_control("pane_1")]
            .into_iter()
            .filter_map(Result::err)
            .collect();
        assert_eq!(errs, vec![CANT.to_string(); 4]);
        assert_eq!((b.following("post_1"), b.pinned("post_1")), (None, None), "not known");
        assert!(b.take_refused().is_empty());
    }
}
