//! The open channel's own commands (VEL-104; `Thread` is core's Channel), as the Mac app does them (ThreadView.swift,
//! ThreadArchive.swift, ThreadMenu.swift):
//!   - Rename… (F2, its More menu): UpdateChannel {channel, name}; whoever made it and the workspace's owners and admins,
//!     while it's open and not a DM; the new name shows at once
//!   - Archive and Unarchive (⌃⌘E, its More menu, a row's menu; MB-638): ArchiveChannel or RestoreChannel; at once, back
//!     as it was if core doesn't take it ("Couldn't archive it: …"); a guest can't ("Guests can't archive channels")
//!   - Stop Auto-Sync (its More menu): DeleteSync {sync}; its folder line goes at once
//!   - Stop the Agent Working Here (⌘., ⌃C): StopRun on the run at work in it (the first running one, as Swift's
//!     `runs.first { $0.status == "running" }`), else "No agent is working here"
//!   - a row's Mark Complete and Dismiss: ClearNeedsYou on each of its Needs-you and Asked-of-you posts (MB-623)
//!   - a Needs you record's Mark Complete or Dismiss (NeedsActions.swift's NeedsTarget.record): AcknowledgeNeedRecord
//!     {record, version} for a done one (seen), else DismissNeedRecord, at the version shown; off Needs you at once
//!   - ⇧↩ on a thread's row with @N (Open the Mention, MB-859): the oldest post in it that @mentions you and you haven't
//!     read (ListUnreadMentions {channel}), or "No mentions of you left in this channel"
//!
//! Each shows at once and core is told after; one core turns down is put back unless it's been changed since, its line
//! in `take_refused` (writes.rs). An Err: nothing changed, nothing sent.

use crate::writes::Back;
use crate::{FixtureBoard, StatusLine, Thread, pb};

/// Swift's words for core's refusals (ThreadView.swift's `attempt`, AppModel.archive).
pub const RENAME_REFUSED: &str = "Couldn't rename";
pub const ARCHIVE_REFUSED: &str = "Couldn't archive it";
pub const UNARCHIVE_REFUSED: &str = "Couldn't unarchive it";
pub const SYNC_REFUSED: &str = "Couldn't stop the sync";
pub const STOP_REFUSED: &str = "Couldn't stop it";
/// Mark Complete's and Dismiss's (Needs you's banners say the same, notify.rs)
pub const COMPLETE_REFUSED: &str = "It wasn't marked complete";
pub const DISMISS_REFUSED: &str = "It wasn't dismissed";

/// What's said instead (ThreadView.swift's `threadCommand`).
pub const ONLY_AUTHOR: &str = "Only whoever made a channel, or an admin, can rename it";
/// a DM has no name of its own: it's named by who's in it
pub const DM_NAME: &str = "A direct message is named by who's in it";
pub const GUESTS: &str = "Guests can't archive channels";
pub const NO_AGENT: &str = "No agent is working here";
pub const NO_SYNC: &str = "This channel isn't auto-synced";
pub const EMPTY_TITLE: &str = "A channel needs a name";
/// a run's link core can't show (gone, or not yours to see)
pub const RUN_GONE: &str = "That run isn't on this board";
/// a run's link to a run with no channel
pub const RUN_NO_THREAD: &str = "That run has no channel to open";

/// Where a run's link opens (RefLink.swift's `follow(.run)`): its channel at the post that started it, else its channel.
pub fn run_link(run: &crate::pb::Run) -> Option<String> {
    let channel = run.channel.as_option().map(|c| c.id.clone()).filter(|c| !c.is_empty())?;
    match run.trigger.as_option().map(|p| p.id.clone()).filter(|p| !p.is_empty()) {
        Some(post) => Some(format!("pm:post:{post}")),
        None => Some(format!("pm:channel:{channel}")),
    }
}

/// Whether it's archived (MB-638).
pub fn archived(t: &Thread) -> bool {
    t.archived_at.as_option().is_some()
}

/// Who archived it, as Swift's ThreadArchive.who: "you", their @handle, or "someone".
pub fn archived_by(t: &Thread, me: &str) -> String {
    match t.archived_by.as_option().map(|m| m.name.as_str()).filter(|h| !h.is_empty()) {
        Some(h) if h == me => "you".into(),
        Some(h) => format!("@{h}"),
        None => "someone".into(),
    }
}

/// "Archived by @james": where its reply box was, and its mark.
pub fn archived_line(t: &Thread, me: &str) -> String {
    format!("Archived by {}", archived_by(t, me))
}

/// What a change to an archived thread says instead (ThreadArchiveKeys.refused): "Archived by you: unarchive it first".
pub fn unarchive_first(t: &Thread, me: &str) -> String {
    format!("{}: unarchive it first", archived_line(t, me))
}

/// Whether `me` made it (its `created_by`, by handle or id).
pub fn started_by(t: &Thread, me: &str, me_id: Option<&str>) -> bool {
    t.created_by.as_option().is_some_and(|m| (!m.name.is_empty() && m.name == me) || me_id.is_some_and(|id| !id.is_empty() && m.id == id))
}

/// Whether Rename… may be asked for: an open channel, not a DM, that's `mine` to rename (you made it, or you're one of
/// the workspace's owners and admins: core's `editable`). Err: what's said instead.
pub fn can_rename(t: &Thread, mine: bool, me: &str) -> Result<(), String> {
    if crate::is_dm(t) {
        return Err(DM_NAME.into());
    }
    if archived(t) {
        return Err(unarchive_first(t, me));
    }
    if !mine {
        return Err(ONLY_AUTHOR.into());
    }
    Ok(())
}

/// A new name as core takes it: trimmed, at most 200 characters (UpdateChannelRequest's `name`). Err: blank.
pub fn title_of(typed: &str) -> Result<String, String> {
    let t = typed.trim();
    if t.is_empty() {
        return Err(EMPTY_TITLE.into());
    }
    Ok(t.chars().take(200).collect())
}

/// The run Stop the Agent stops: the first status line at work here with its run (one at work in another channel, as
/// its `channel` says, isn't this one's to stop).
pub fn running_run(lines: &[StatusLine], thread: &str) -> Option<String> {
    lines
        .iter()
        .filter(|l| l.channel.as_option().is_none_or(|c| c.id == thread))
        .filter(|l| l.state.as_known() != Some(pb::status_line::State::STATE_OFFLINE))
        .find_map(|l| l.run.as_option().map(|r| r.id.clone()).filter(|r| !r.is_empty()))
}

/// The request for each write, as the Mac app sends them.
pub fn rename_request(thread: &str, title: &str) -> serde_json::Value {
    serde_json::json!({"channel": {"id": thread}, "name": title})
}

pub fn archive_request(thread: &str) -> serde_json::Value {
    serde_json::json!({"channel": {"id": thread}})
}

pub fn archive_method(archive: bool) -> &'static str {
    if archive { "ArchiveChannel" } else { "RestoreChannel" }
}

pub fn sync_request(sync: &str) -> serde_json::Value {
    serde_json::json!({"sync": {"id": sync}})
}

pub fn stop_request(run: &str) -> serde_json::Value {
    serde_json::json!({"run": {"id": run}})
}

/// A thread's Needs-you posts of yours, as a row's Mark Complete and Dismiss act on them: Needs you's and Asked of
/// you's in it (ThreadMenu.swift's `needsItems` for a thread), each once.
pub fn needs_posts(needs: &[crate::notify::Item], asked: &[crate::notify::Item], thread: &str) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for i in needs.iter().chain(asked).filter(|i| i.thread == thread) {
        if !out.contains(&i.post) {
            out.push(i.post.clone());
        }
    }
    out
}

pub const NO_MENTION: &str = "No mentions of you left in this channel";
pub const NO_ALERTS: &str = "Nothing new in this channel";
pub const ALERTS_REFUSED: &str = "Couldn't find what's new";

/// One post behind a sidebar badge (VEL-200): an unread post that @mentions you (the red @N), or one new in the
/// channel (the blue N).
#[derive(Clone, Debug, PartialEq)]
pub struct Alert {
    pub post: String,
    /// its author's handle
    pub author: String,
    /// its words, whole: [`alert_line`] cuts them
    pub words: String,
}

/// What a badge's find came to: its posts newest first, or core's words.
pub type Alerts = Result<Vec<Alert>, String>;

/// The most a badge's menu lists; past them, Open Channel.
pub const ALERT_ROWS: usize = 8;
/// An alert's line at most (James [80520]: "keeping the message quite short so it fits nicely").
pub const ALERT_CHARS: usize = 44;

/// Each alert's item in its badge's menu, by its place in the list (sheepgpt [80580]: two alike lines each open their
/// own post).
pub const ALERT_RUNS: [&str; ALERT_ROWS] =
    ["side.alert0", "side.alert1", "side.alert2", "side.alert3", "side.alert4", "side.alert5", "side.alert6", "side.alert7"];

/// The alert an item's run names: its place in the list.
pub fn alert_at(run: &str) -> Option<usize> {
    ALERT_RUNS.iter().position(|r| *r == run)
}

/// An alert's line in its badge's menu: "name: message…", cut at [`ALERT_CHARS`].
pub fn alert_line(a: &Alert) -> String {
    let line = format!("{}: {}", a.author, crate::preview_line(&a.words));
    if line.chars().count() <= ALERT_CHARS {
        return line;
    }
    let cut: String = line.chars().take(ALERT_CHARS - 1).collect();
    format!("{}\u{2026}", cut.trim_end())
}

/// A post as its badge's menu has it.
pub fn alert_of(p: &crate::Post) -> Alert {
    Alert { post: p.id.clone(), author: p.author.as_option().map(|a| a.name.clone()).unwrap_or_default(), words: crate::post_text(p) }
}
pub const MENTION_REFUSED: &str = "Couldn't find your mentions";

/// A record's act (NeedsTarget.record): a done one is seen (AcknowledgeNeedRecord), a blocked or failed one dismissed
/// (DismissNeedRecord), whichever of Mark Complete or Dismiss asked.
pub fn record_method(done: bool) -> &'static str {
    if done { "AcknowledgeNeedRecord" } else { "DismissNeedRecord" }
}

pub fn record_request(record: &str, version: i64) -> serde_json::Value {
    serde_json::json!({"record": {"id": record}, "version": version.max(1)})
}

/// ListUnreadMentions' request for a channel: its oldest first, one is enough.
pub fn mentions_request(channel: &str) -> serde_json::Value {
    serde_json::json!({"channel": {"id": channel}, "page": {"limit": 1}})
}

/// The first post ListUnreadMentions answered (None: none left).
pub fn first_mention(v: &serde_json::Value) -> Option<String> {
    v.pointer("/unreadMentions/0/post/id").and_then(serde_json::Value::as_str).filter(|p| !p.is_empty()).map(str::to_string)
}

/// What a find for a thread's next mention came to: the post, none left, or core's words.
pub type Found = Result<Option<String>, String>;

/// What the fixture keeps of these writes.
#[derive(Debug, Default)]
pub struct ListsFixture {
    /// the Needs-you posts marked complete or dismissed here: off Needs you and Asked of you
    pub cleared: Vec<String>,
    /// the runs stopped here
    pub stopped: Vec<String>,
    /// the records taken off Needs you here
    pub cleared_records: Vec<String>,
    /// a thread's next mention, as a find came to it, until it's taken
    pub mentions: Vec<(String, Found)>,
    /// a channel's badge's posts, as a find came to them, until they're taken
    pub alerts: Vec<(String, Alerts)>,
}

impl FixtureBoard {
    /// A thread by its id, wherever the fixture has it.
    pub(crate) fn thread_mut(&mut self, thread: &str) -> Option<&mut Thread> {
        self.channels.iter_mut().find(|t| t.id == thread)
    }

    /// A test's: `thread` auto-synced from `path` (its sync's id `sync`), as core's ListThreads would say.
    pub fn set_sync(&mut self, thread: &str, sync: &str, path: &str) {
        let with: Thread = crate::from(serde_json::json!({"sync": {"id": sync, "path": path}}));
        if let Some(t) = self.thread_mut(thread) {
            t.sync = with.sync;
        }
        self.changes += 1;
    }

    /// A test's: who started `thread` (a handle).
    pub fn set_started_by(&mut self, thread: &str, handle: &str) {
        if let Some(t) = self.thread_mut(thread) {
            t.created_by = pb::MemberRef { id: "mem_7".into(), name: handle.into(), ..Default::default() }.into();
        }
        self.changes += 1;
    }

    /// Puts a thread's change back, unless it's been changed since (`made`: as the write left it).
    pub(crate) fn put_back_thread(&mut self, was: Thread, made: Thread) -> bool {
        let Some(t) = self.thread_mut(&made.id) else { return false };
        if *t != made {
            return false;
        }
        *t = was;
        self.changes += 1;
        true
    }

    /// One change to a thread: made at once, core told after (`act`), back as it was if core turns it down.
    fn change_thread(&mut self, thread: &str, act: String, line: &str, change: impl FnOnce(&mut Thread)) -> Result<(), String> {
        let Some(t) = self.thread_mut(thread) else { return Err("That channel isn't on this board".into()) };
        let was = t.clone();
        change(t);
        let made = t.clone();
        self.changes += 1;
        self.answer(act, Some(Back::Thread { was: Box::new(was), made: Box::new(made) }), line);
        Ok(())
    }

    pub(crate) fn write_rename(&mut self, thread: &str, title: &str) -> Result<(), String> {
        let title = title_of(title)?;
        let me = crate::Board::me(self);
        let admin = matches!(self.workspace.role, pb::member::Role::ROLE_OWNER | pb::member::Role::ROLE_ADMIN);
        let t = self.channels.iter().find(|t| t.id == thread).ok_or("That channel isn't on this board")?;
        can_rename(t, admin || started_by(t, &me, Some("mem_2")), &me)?;
        if t.name.as_deref() == Some(title.as_str()) {
            return Ok(());
        }
        self.change_thread(thread, format!("UpdateChannel {thread} name={title}"), RENAME_REFUSED, |t| t.name = Some(title))
    }

    pub(crate) fn write_archive(&mut self, thread: &str, archive: bool) -> Result<(), String> {
        if self.workspace.role == pb::member::Role::ROLE_GUEST {
            return Err(GUESTS.into());
        }
        let t = self.channels.iter().find(|t| t.id == thread).ok_or("That channel isn't on this board")?;
        if archived(t) == archive {
            return Ok(());
        }
        let me = pb::MemberRef { id: "mem_2".into(), name: crate::Board::me(self), ..Default::default() };
        let now = crate::unix_now();
        let line = if archive { ARCHIVE_REFUSED } else { UNARCHIVE_REFUSED };
        self.change_thread(thread, format!("{} {thread}", archive_method(archive)), line, |t| {
            if archive {
                t.archived_at = buffa_types::google::protobuf::Timestamp { seconds: now, ..Default::default() }.into();
                t.archived_by = me.into();
            } else {
                t.archived_at = Default::default();
                t.archived_by = Default::default();
            }
        })
    }

    pub(crate) fn write_stop_sync(&mut self, thread: &str) -> Result<(), String> {
        let t = self.channels.iter().find(|t| t.id == thread).ok_or("That channel isn't on this board")?;
        let Some(sync) = t.sync.as_option().and_then(|s| s.id.clone()) else { return Err(NO_SYNC.into()) };
        self.change_thread(thread, format!("DeleteSync {sync}"), SYNC_REFUSED, |t| t.sync = Default::default())
    }

    pub(crate) fn write_stop_agent(&mut self, thread: &str) -> Result<(), String> {
        let lines = crate::Board::status(self, thread);
        let Some(run) = running_run(&lines, thread) else { return Err(NO_AGENT.into()) };
        self.lists.stopped.push(run.clone());
        self.answer(format!("StopRun {run}"), Some(Back::Request), STOP_REFUSED);
        Ok(())
    }

    /// VEL-145: one run's Stop: "Stopping…" on its row at once (cancelling), as core's run.updated would say
    pub(crate) fn write_stop_run(&mut self, thread: &str, run: &str) -> Result<(), String> {
        let runs = self.thread_runs.get_mut(thread).ok_or(NO_AGENT)?;
        let r = runs.iter_mut().find(|r| r.id == run && crate::at_work::run_running(r)).ok_or(NO_AGENT)?;
        r.state = pb::run::State::STATE_CANCELLING.into();
        self.lists.stopped.push(run.to_string());
        self.changes += 1;
        self.answer(format!("StopRun {run}"), Some(Back::Request), STOP_REFUSED);
        Ok(())
    }

    pub(crate) fn write_clear_needs(&mut self, post: &str, dismissed: bool) -> Result<(), String> {
        if self.lists.cleared.iter().any(|p| p == post) {
            return Ok(());
        }
        self.lists.cleared.push(post.to_string());
        self.changes += 1;
        let line = if dismissed { DISMISS_REFUSED } else { COMPLETE_REFUSED };
        let reason = if dismissed { "REASON_DISMISSED" } else { "REASON_COMPLETE" };
        self.answer(format!("ClearNeedsYou {post} {reason}"), Some(Back::Needs(post.to_string())), line);
        Ok(())
    }

    /// A Needs-you post cleared here back on Needs you and Asked of you.
    pub(crate) fn put_back_needs(&mut self, post: &str) -> bool {
        let n = self.lists.cleared.len();
        self.lists.cleared.retain(|p| p != post);
        if self.lists.cleared.len() == n {
            return false;
        }
        self.changes += 1;
        true
    }

    /// Whether a Needs-you post is still there (not cleared here).
    pub(crate) fn needs_shown(&self, post: &str) -> bool {
        !self.lists.cleared.iter().any(|p| p == post)
    }

    pub(crate) fn write_clear_record(&mut self, record: &str, version: i64, done: bool) -> Result<(), String> {
        if self.lists.cleared_records.iter().any(|r| r == record) {
            return Ok(());
        }
        self.lists.cleared_records.push(record.to_string());
        self.changes += 1;
        let line = if done { COMPLETE_REFUSED } else { DISMISS_REFUSED };
        self.answer(format!("{} {record} v{version}", record_method(done)), Some(Back::Record(record.to_string())), line);
        Ok(())
    }

    /// A record cleared here back on Needs you.
    pub(crate) fn put_back_record(&mut self, record: &str) -> bool {
        let n = self.lists.cleared_records.len();
        self.lists.cleared_records.retain(|r| r != record);
        if self.lists.cleared_records.len() == n {
            return false;
        }
        self.changes += 1;
        true
    }

    /// Whether a record is still on Needs you (not cleared here).
    pub(crate) fn record_shown(&self, record: &str) -> bool {
        !self.lists.cleared_records.iter().any(|r| r == record)
    }

    /// The fixture's unread mentions of you in a channel: its posts that @mention you, while it shows @N; the oldest.
    pub(crate) fn find_mention_now(&mut self, channel: &str) {
        let me = format!("@{}", crate::Board::me(self));
        let any = crate::Board::channel(self, channel).is_some_and(|c| c.mentions > 0);
        let found = any.then(|| crate::Board::posts(self, channel).iter().find(|p| crate::post_text(p).contains(&me)).map(|p| p.id.clone())).flatten();
        self.lists.mentions.retain(|(t, _)| t != channel);
        self.lists.mentions.push((channel.to_string(), Ok(found)));
        self.changes += 1;
    }

    /// The fixture's posts behind a channel's badge, newest first: those that @mention you (`mentions`), else its newest
    /// as many as it has unread.
    pub(crate) fn find_alerts_now(&mut self, channel: &str, mentions: bool) {
        let me = format!("@{}", crate::Board::me(self));
        let unread = crate::Board::channel(self, channel).map_or(0, |c| c.unread.max(0) as usize);
        let posts = crate::Board::posts(self, channel);
        let newest = posts.iter().rev();
        let found: Vec<Alert> = if mentions {
            newest.filter(|p| crate::post_text(p).contains(&me)).take(ALERT_ROWS + 1).map(alert_of).collect()
        } else {
            newest.take(unread.min(ALERT_ROWS + 1)).map(alert_of).collect()
        };
        self.lists.alerts.retain(|(t, _)| t != channel);
        self.lists.alerts.push((channel.to_string(), Ok(found)));
        self.changes += 1;
    }

    pub(crate) fn take_alerts_now(&mut self, channel: &str) -> Option<Alerts> {
        let at = self.lists.alerts.iter().position(|(t, _)| t == channel)?;
        Some(self.lists.alerts.remove(at).1)
    }

    pub(crate) fn take_mention_now(&mut self, thread: &str) -> Option<Found> {
        let at = self.lists.mentions.iter().position(|(t, _)| t == thread)?;
        Some(self.lists.mentions.remove(at).1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Board;

    fn board() -> FixtureBoard {
        FixtureBoard::new()
    }

    /// VEL-200: each place in a badge's menu has its own run, and that run names its place.
    #[test]
    fn each_alert_has_its_own_run() {
        for (i, run) in ALERT_RUNS.iter().enumerate() {
            assert_eq!(alert_at(run), Some(i));
        }
        assert_eq!(alert_at("side.open"), None);
    }

    /// VEL-200: a badge's menu line is "name: message", its first line only, cut short with an ellipsis.
    #[test]
    fn an_alerts_line_is_its_author_and_words_cut_short() {
        let a = |w: &str| Alert { post: "post_1".into(), author: "shipwright".into(), words: w.into() };
        assert_eq!(alert_line(&a("\n  Holding.\nmore")), "shipwright: Holding.");
        let long = alert_line(&a("The rename release is ready to start from main, but mac-m4 is on battery"));
        // at most ALERT_CHARS: a space at the cut is trimmed before the ellipsis
        assert!(long.chars().count() <= ALERT_CHARS, "{long}");
        assert!(long.starts_with("shipwright: The rename") && long.ends_with('\u{2026}'), "{long}");
    }

    /// A run's link opens its thread at the post that started it; one not on the board says so.
    #[test]
    fn a_runs_link_goes_to_the_post_that_started_it() {
        let b = board();
        let run = b.run_place("run_9301").expect("a recent run is known at once").expect("on the board");
        assert_eq!(run_link(&run).as_deref(), Some("pm:post:post_42260"));
        assert_eq!(b.run_place("run_1"), Some(Err(RUN_GONE.to_string())));
        let bare: crate::pb::Run = crate::from(serde_json::json!({"id": "run_2", "channel": {"id": "ch_40"}}));
        assert_eq!(run_link(&bare).as_deref(), Some("pm:channel:ch_40"), "no trigger: its channel");
        let none: crate::pb::Run = crate::from(serde_json::json!({"id": "run_3"}));
        assert_eq!(run_link(&none), None);
    }

    fn thread(b: &FixtureBoard, id: &str) -> Thread {
        b.thread_info(id).expect("on the fixture")
    }

    fn line(run: Option<&str>, state: &str, elsewhere: Option<&str>) -> StatusLine {
        let mut v = serde_json::json!({"member": {"id": "mem_9", "name": "scene"}, "state": state});
        if let Some(r) = run {
            v["run"] = serde_json::json!({"id": r});
        }
        if let Some(t) = elsewhere {
            v["channel"] = serde_json::json!({"id": t});
        }
        crate::from(v)
    }

    #[test]
    fn rename_is_for_whoever_started_it_and_shows_at_once() {
        let mut b = board();
        b.workspace.role = pb::member::Role::ROLE_MEMBER;
        b.set_started_by("ch_28818", "someone-else");
        assert_eq!(b.rename_thread("ch_28818", "New name"), Err(ONLY_AUTHOR.into()));
        assert!(b.acts().is_empty(), "nothing sent");
        b.set_started_by("ch_28818", &b.me());
        assert_eq!(b.rename_thread("ch_28818", "  "), Err(EMPTY_TITLE.into()));
        b.rename_thread("ch_28818", "  Planning, again ").unwrap();
        assert_eq!(thread(&b, "ch_28818").name.as_deref(), Some("Planning, again"));
        assert_eq!(b.acts(), ["UpdateChannel ch_28818 name=Planning, again"]);
        // the workspace's owners and admins may rename anyone's; a DM has no name
        b.set_started_by("ch_28818", "someone-else");
        b.workspace.role = pb::member::Role::ROLE_ADMIN;
        b.rename_thread("ch_28818", "Planning").unwrap();
        assert_eq!(b.rename_thread("ch_35001", "x"), Err(DM_NAME.into()));
    }

    #[test]
    fn a_rename_core_turns_down_is_put_back_with_its_words() {
        let mut b = board();
        b.set_started_by("ch_28818", &b.me());
        let was = thread(&b, "ch_28818").name;
        b.refuse_writes(Some("core is down"));
        b.rename_thread("ch_28818", "Gone wrong").unwrap();
        assert_eq!(thread(&b, "ch_28818").name.as_deref(), Some("Gone wrong"), "at once");
        assert_eq!(b.take_refused(), ["Couldn't rename: core is down"]);
        assert_eq!(thread(&b, "ch_28818").name, was, "back");
    }

    #[test]
    fn archive_and_unarchive_show_at_once_and_say_who() {
        let mut b = board();
        b.archive_thread("ch_28818", true).unwrap();
        let t = thread(&b, "ch_28818");
        assert!(archived(&t));
        assert_eq!(archived_line(&t, &b.me()), "Archived by you");
        // an archived thread keeps its title
        b.set_started_by("ch_28818", &b.me());
        assert_eq!(b.rename_thread("ch_28818", "x"), Err("Archived by you: unarchive it first".into()));
        b.archive_thread("ch_28818", false).unwrap();
        assert!(!archived(&thread(&b, "ch_28818")));
        assert_eq!(b.acts(), ["ArchiveChannel ch_28818", "RestoreChannel ch_28818"]);
    }

    #[test]
    fn an_archive_core_turns_down_comes_back_open() {
        let mut b = board();
        b.refuse_writes(Some("no"));
        b.archive_thread("ch_17421", true).unwrap();
        assert_eq!(b.take_refused(), ["Couldn't archive it: no"]);
        assert!(!archived(&thread(&b, "ch_17421")));
    }

    #[test]
    fn a_guest_cant_archive() {
        let mut b = board();
        b.workspace.role = pb::member::Role::ROLE_GUEST;
        assert!(!b.can_archive());
        assert_eq!(b.archive_thread("ch_17421", true), Err(GUESTS.into()));
        assert!(b.acts().is_empty());
    }

    #[test]
    fn stop_auto_sync_deletes_its_sync_and_its_line_goes() {
        let mut b = board();
        assert_eq!(b.stop_sync("ch_17421"), Err(NO_SYNC.into()));
        b.set_sync("ch_17421", "sync_4", "renders/today");
        b.stop_sync("ch_17421").unwrap();
        assert!(thread(&b, "ch_17421").sync.as_option().is_none());
        assert_eq!(b.acts(), ["DeleteSync sync_4"]);
        // turned down: the sync is back
        b.set_sync("ch_17421", "sync_5", "renders/today");
        b.refuse_writes(Some("offline"));
        b.stop_sync("ch_17421").unwrap();
        assert_eq!(b.take_refused(), ["Couldn't stop the sync: offline"]);
        assert_eq!(thread(&b, "ch_17421").sync.as_option().and_then(|s| s.id.clone()).as_deref(), Some("sync_5"));
    }

    #[test]
    fn stop_the_agent_stops_the_run_at_work_here() {
        let mut b = board();
        b.set_status("ch_17421", vec![]);
        assert_eq!(b.stop_agent("ch_17421"), Err(NO_AGENT.into()));
        b.set_status("ch_17421", vec![
            line(Some("run_8"), "STATE_WORKING", Some("ch_1")),
            line(None, "STATE_WAITING", None),
            line(Some("run_9"), "STATE_QUIET", None),
        ]);
        b.stop_agent("ch_17421").unwrap();
        assert_eq!(b.acts(), ["StopRun run_9"], "not the run at work in another channel");
    }

    #[test]
    fn a_rows_needs_posts_are_its_threads_from_both_lists_once() {
        use crate::notify::{Item, Why};
        let item = |post: &str, thread: &str| Item { post: post.into(), thread: thread.into(), why: Why::Decision, ..Item::default() };
        let needs = [item("post_1", "ch_1"), item("post_2", "ch_2")];
        let asked = [item("post_1", "ch_1"), item("post_3", "ch_1")];
        assert_eq!(needs_posts(&needs, &asked, "ch_1"), ["post_1", "post_3"]);
    }

    #[test]
    fn mark_complete_takes_it_off_needs_you_and_a_refusal_puts_it_back() {
        let mut b = board();
        let post = b.needs_items()[0].post.clone();
        b.clear_needs_you(&post, false).unwrap();
        assert!(b.needs_items().iter().all(|i| i.post != post), "off at once");
        assert_eq!(b.acts(), [format!("ClearNeedsYou {post} REASON_COMPLETE")]);
        let asked = b.asked_items()[0].post.clone();
        b.refuse_writes(Some("down"));
        b.clear_needs_you(&asked, true).unwrap();
        assert!(b.asked_items().is_empty());
        assert_eq!(b.take_refused(), ["It wasn't dismissed: down"]);
        assert_eq!(b.asked_items()[0].post, asked, "back");
    }

    #[test]
    fn a_done_record_is_seen_and_a_blocked_one_dismissed_and_a_refusal_puts_it_back() {
        let mut b = board();
        let records = b.need_records().unwrap();
        let blocked = records.iter().find(|r| r.state != crate::notify::RecordState::Done).expect("a blocked record").clone();
        b.clear_record(&blocked.id, blocked.version, false).unwrap();
        assert!(b.need_records().unwrap().iter().all(|r| r.id != blocked.id), "off at once");
        assert_eq!(b.acts(), [format!("DismissNeedRecord {} v{}", blocked.id, blocked.version)]);
        b.refuse_writes(Some("no"));
        let other = b.need_records().unwrap()[0].clone();
        b.clear_record(&other.id, other.version, true).unwrap();
        assert_eq!(b.take_refused(), ["It wasn't marked complete: no"]);
        assert!(b.need_records().unwrap().iter().any(|r| r.id == other.id), "back");
        assert_eq!(record_method(true), "AcknowledgeNeedRecord");
        assert_eq!(record_request("mac-m4/x", 3), serde_json::json!({"record": {"id": "mac-m4/x"}, "version": 3}));
    }

    #[test]
    fn the_next_mention_is_the_oldest_post_that_names_you_while_it_shows_at_n() {
        let mut b = board();
        // not the first with @N: the list is newest first now, and that's the DM, whose @1 no post of the fixture's names
        let thread = b.channel("ch_28818").filter(|t| t.mentions > 0).expect("a channel with @N");
        b.find_mention(&thread.id);
        let me = format!("@{}", b.me());
        match b.take_mention(&thread.id) {
            Some(Ok(Some(post))) => {
                let p = b.posts(&thread.id).into_iter().find(|p| p.id == post).unwrap();
                assert!(crate::post_text(&p).contains(&me));
            }
            other => panic!("its mention: {other:?}"),
        }
        assert_eq!(b.take_mention(&thread.id), None, "taken");
        let quiet = b.channels().into_iter().find(|t| t.mentions == 0).unwrap();
        b.find_mention(&quiet.id);
        assert_eq!(b.take_mention(&quiet.id), Some(Ok(None)), "none left");
        assert_eq!(first_mention(&serde_json::json!({"unreadMentions": [{"post": {"id": "post_4"}}]})).as_deref(), Some("post_4"));
        assert_eq!(first_mention(&serde_json::json!({})), None);
    }

    #[test]
    fn running_run_skips_offline_and_elsewhere() {
        let lines = [line(Some("run_1"), "STATE_OFFLINE", None), line(Some("run_2"), "STATE_WORKING", Some("ch_9")), line(Some("run_3"), "STATE_WORKING", Some("ch_5"))];
        assert_eq!(running_run(&lines, "ch_5").as_deref(), Some("run_3"));
        assert_eq!(running_run(&lines[..2], "ch_5"), None);
    }
}
