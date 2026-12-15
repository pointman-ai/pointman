//! What's for you, one item at a time (VEL-82, VEL-68): core's Inbox, Needs you, Asked of you and Needs you's records
//! as their rows say them, which of them put up a banner and when, and the Dock's badge. It decides as the Mac app's
//! Notifier and Banners do (macos/MessageBoardMac/App/Notifier.swift; ios/MessageBoard/Models/Board.swift's
//! `Banners`, `NeedRecord` and `NeedsEntry`; Support/Replies.swift's `InboxWhy`). The app draws the rows and posts the
//! banners (app/src/notify.rs). All of it is plain data, so it's tested without a window or a board.
//!
//! Banners come only for what core marks `alert` (alerts.py), so the Mac, the iPhone and the iPad never disagree: a
//! post in your Needs you, an @mention of you or a DM, and a record blocked on you or failed. A reply to your post, a
//! side thread you follow or a job's end waits in the Inbox unannounced (James, thread 649 [16830]). The first look
//! only remembers where the inbox is, so a launch doesn't replay old mentions; at most three come at once; none for
//! the thread you're looking at, nor for your own posts.

use std::collections::{BTreeMap, HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::{Channel, Post, Thread, pb};

/// Why an item is there: core's reason (InboxItem.Why, NeedsYouItem.Kind), as its row says it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Why {
    // the Inbox's
    /// it @mentions you
    Mention,
    /// in a DM you're in
    Dm,
    /// it answers a post of yours
    Reply,
    /// in a side thread you follow
    Side,
    /// it needs you, or puts a decision to you
    Needs,
    /// the result of a job you asked for
    Job,
    /// a person's post in a thread you're in, or a reason this app doesn't know
    #[default]
    New,
    // Needs you's and Asked of you's
    /// a decision put to you, or a card that asks you
    Decision,
    /// an agent's question for you (Asked of you)
    Question,
    /// an agent asking you to do something, or a post that names you (Asked of you)
    Request,
    /// a run your post woke has done nothing for 30 minutes
    Stuck,
    /// a run your post woke lost its machine's node
    Offline,
}

/// How a row's mark is coloured: red for what asks for you (Needs you, a mention of you), orange for Asked of you
/// (lower than Needs you, MB-849), the accent for the rest.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    NeedsYou,
    Asked,
    New,
}

impl Why {
    /// An inbox item's reason, from core's InboxItem.Why.
    pub fn of_inbox(why: i32) -> Why {
        match why {
            1 => Why::Job,
            2 => Why::Needs,
            3 => Why::Mention,
            4 => Why::Dm,
            5 => Why::Reply,
            6 => Why::Side,
            _ => Why::New,
        }
    }

    /// A Needs you or Asked of you item's, from core's NeedsYouItem.Kind (a kind this app doesn't know: a question, as
    /// Swift's `label` has it).
    pub fn of_needs(kind: i32) -> Why {
        match kind {
            1 => Why::Decision,
            3 => Why::Request,
            4 => Why::Stuck,
            5 => Why::Offline,
            _ => Why::Question,
        }
    }

    /// What it is, in a word or two (InboxWhy.label; NeedsYouItem.label): "Mentioned you", "Question".
    pub fn label(self) -> &'static str {
        match self {
            Why::Mention => "Mentioned you",
            Why::Dm => "Direct message",
            Why::Reply => "Replied to you",
            Why::Side => "Thread you follow",
            Why::Needs => "Needs you",
            Why::Job | Why::New => "New",
            Why::Decision => "Decision",
            Why::Question => "Question",
            Why::Request => "Request",
            Why::Stuck => "Stuck",
            Why::Offline => "Offline",
        }
    }

    /// Its mark, an SF Symbol's name (InboxWhy.icon; NeedsYouItem.symbol).
    pub fn symbol(self) -> &'static str {
        match self {
            Why::Mention => "at",
            Why::Dm => "bubble.left.fill",
            Why::Reply => "arrowshape.turn.up.left.fill",
            Why::Side => "bubble.left.and.bubble.right.fill",
            Why::Needs | Why::Request => "hand.raised.fill",
            Why::Job | Why::New => "tray.fill",
            Why::Decision => "hand.point.up.left.fill",
            Why::Question => "questionmark.bubble.fill",
            Why::Stuck => "hourglass",
            Why::Offline => "wifi.slash",
        }
    }

    /// Asked of you's: a question or a request.
    pub fn asked(self) -> bool {
        matches!(self, Why::Question | Why::Request)
    }

    /// InboxWhy.tone, and Asked of you's orange.
    pub fn tone(self) -> Tone {
        match self {
            Why::Needs | Why::Mention | Why::Decision | Why::Stuck | Why::Offline => Tone::NeedsYou,
            Why::Question | Why::Request => Tone::Asked,
            _ => Tone::New,
        }
    }
}

/// One post in your Inbox, Needs you or Asked of you, with what its row and its banner say.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Item {
    /// its id: post_12
    pub post: String,
    /// its channel: ch_5, and its name (a DM's people); empty when nobody's said
    pub thread: String,
    pub thread_title: String,
    /// a direct message: its own place, so the row names no channel
    pub dm: bool,
    /// the thread it's a reply in, by its first post
    pub in_thread: Option<String>,
    /// who wrote it: their handle, their name (their handle when they have none), and whether an agent or a robot
    pub author: String,
    pub author_name: String,
    pub agent: bool,
    /// its words: its text blocks' markdown, one after another
    pub words: String,
    /// how many files it attaches
    pub files: usize,
    /// when it was posted, in seconds since 1970
    pub at: i64,
    /// newer than what you've seen of your inbox
    pub unread: bool,
    /// core says it notifies you
    pub alert: bool,
    pub why: Why,
}

impl Item {
    /// The row's first line (InboxRow's `kind`): "Mentioned you", "Replied to you in a thread", "Direct message"; its
    /// channel is the row's title. Asked of you's and Needs you's say their kind alone.
    pub fn kind(&self) -> String {
        let mut label = self.why.label().to_string();
        let inbox = !matches!(self.why, Why::Decision | Why::Question | Why::Request | Why::Stuck | Why::Offline);
        if !inbox {
            return label;
        }
        if self.in_thread.is_some() && self.why != Why::Side {
            label.push_str(" in a thread");
        }
        label
    }

    /// The banner's words: what it says, else what it shares ("Shared 2 files").
    pub fn body(&self) -> String {
        if !self.words.trim().is_empty() {
            return self.words.clone();
        }
        format!("Shared {} file{}", self.files, if self.files == 1 { "" } else { "s" })
    }
}

/// A post's words as an item has them: its text blocks' markdown, in order (a card, a chart or files say nothing here:
/// the banner says what it shares).
pub fn words_of(p: &Post) -> String {
    use crate::types::pointman::v1::__buffa::oneof::block::Family as F;
    p.blocks
        .iter()
        .filter_map(|b| match &b.family {
            Some(F::Text(t)) => Some(t.markdown.trim().to_string()),
            _ => None,
        })
        .filter(|t| !t.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

/// `post` as an item: names from `linked` (core's, beside the list), else from `thread` (the board's own copy of its
/// channel) and `channels`; its author by their id, else by their handle.
pub fn item(post: &Post, why: Why, unread: bool, alert: bool, linked: &pb::Linked, thread: Option<&Thread>, channels: &[Channel]) -> Item {
    let id = post.channel.as_option().map(|c| c.id.clone()).filter(|c| !c.is_empty()).or_else(|| thread.map(|t| t.id.clone())).unwrap_or_default();
    let summary = linked.channels.iter().find(|c| c.id == id);
    // the board's own copy knows a DM's people, which a summary doesn't carry
    let own = channels.iter().find(|c| c.id == id).or(thread);
    let dm = own.map(crate::is_dm).or_else(|| summary.map(|c| c.kind.to_i32() == 2)).unwrap_or_default();
    let named = summary.and_then(|c| c.name.clone()).filter(|n| !n.is_empty());
    let thread_title = named.or_else(|| own.map(crate::title)).unwrap_or_else(|| if dm { "Direct message".into() } else { String::new() });
    let by = post.author.as_option();
    let who = by.and_then(|by| {
        linked.members.iter().find(|m| !by.id.is_empty() && m.id == by.id).or_else(|| linked.members.iter().find(|m| !by.name.is_empty() && m.handle == by.name))
    });
    let author = who.map(|m| m.handle.clone()).or_else(|| by.map(|b| b.name.clone())).unwrap_or_default();
    let author_name = who.map(|m| m.name.clone()).filter(|n| !n.is_empty()).unwrap_or_else(|| author.clone());
    Item {
        post: post.id.clone(),
        thread: id,
        thread_title,
        dm,
        in_thread: post.in_thread.as_option().map(|s| s.id.clone()).filter(|s| !s.is_empty()),
        author,
        author_name,
        agent: who.is_some_and(|m| matches!(m.kind.to_i32(), 2 | 3)),
        words: words_of(post),
        files: crate::files::attached(post).count(),
        at: post.created_at.as_option().map(|t| t.seconds).unwrap_or(0),
        unread,
        alert,
        why,
    }
}

/// A record's state (NeedRecord.State): Needs you shows blocked and error ones, and a done one until you've seen it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RecordState {
    #[default]
    Blocked,
    Error,
    Done,
    /// idle, working, or one this app doesn't know (core sends none of these to Needs you)
    Other,
}

impl RecordState {
    pub fn of(state: i32) -> RecordState {
        match state {
            3 => RecordState::Done,
            4 => RecordState::Blocked,
            5 => RecordState::Error,
            _ => RecordState::Other,
        }
    }

    /// as core's JSON says it, which is how a banner remembers it (Banners.said)
    pub fn word(self) -> &'static str {
        match self {
            RecordState::Blocked => "blocked",
            RecordState::Error => "error",
            RecordState::Done => "done",
            RecordState::Other => "other",
        }
    }
}

/// What a blocked record waits on (NeedRecord.Kind).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecordKind {
    Permission,
    Question,
    Auth,
    Setup,
    Decision,
}

impl RecordKind {
    pub fn of(kind: i32) -> Option<RecordKind> {
        match kind {
            1 => Some(RecordKind::Permission),
            2 => Some(RecordKind::Question),
            3 => Some(RecordKind::Auth),
            4 => Some(RecordKind::Setup),
            5 => Some(RecordKind::Decision),
            _ => None,
        }
    }

    pub fn word(self) -> &'static str {
        match self {
            RecordKind::Permission => "permission",
            RecordKind::Question => "question",
            RecordKind::Auth => "auth",
            RecordKind::Setup => "setup",
            RecordKind::Decision => "decision",
        }
    }
}

/// A record waiting on you (docs/dev/needs-you.md): a program in one of your shells, an agent's session, a node or an
/// agent says it's blocked, failed or done, with one button.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Record {
    /// `<machine>/…` from a node, `core/…`, `agents/<handle>/…`
    pub id: String,
    pub state: RecordState,
    pub kind: Option<RecordKind>,
    /// who's reporting: claude-code, cargo, terraform
    pub app: Option<String>,
    pub title: Option<String>,
    pub msg: Option<String>,
    /// 0 to 100, when it's known: its row's bar
    pub progress: Option<i32>,
    /// goes up each time it changes
    pub version: i64,
    /// core says it notifies you: blocked on you or failed, not done
    pub alert: bool,
    /// when it last changed, in seconds since 1970
    pub at: i64,
    /// the agent it's about (its handle), when core names one
    pub agent_handle: Option<String>,
    /// the node it's from, when core names one
    pub node: Option<String>,
    /// the channel and post its button opens
    pub thread: Option<String>,
    pub post: Option<String>,
    /// its button, when it opens a link: (its label, the link)
    pub button: Option<(String, String)>,
}

impl Record {
    /// core's record as one here, the agent's handle from `linked`.
    pub fn of(r: &pb::NeedRecord, linked: &pb::Linked) -> Record {
        use crate::types::pointman::v1::__buffa::oneof::need_record::action::Does;
        let s = |v: &Option<String>| v.clone().filter(|v| !v.is_empty());
        let agent_handle = r.agent.as_option().and_then(|a| {
            linked.members.iter().find(|m| !a.id.is_empty() && m.id == a.id).map(|m| m.handle.clone()).or_else(|| Some(a.name.clone()))
        });
        let button = r.action.as_option().and_then(|a| match &a.does {
            Some(Does::Open(link)) if !link.is_empty() => Some((a.label.clone(), link.clone())),
            _ => None,
        });
        Record {
            id: r.id.clone(),
            state: RecordState::of(r.state.to_i32()),
            kind: r.kind.as_ref().and_then(|k| RecordKind::of(k.to_i32())),
            app: s(&r.app),
            title: s(&r.title),
            msg: s(&r.msg),
            progress: r.progress.filter(|p| (0..=100).contains(p)),
            version: r.version,
            alert: r.alert,
            at: r.updated_at.as_option().map(|t| t.seconds).unwrap_or(0),
            agent_handle: agent_handle.filter(|h| !h.is_empty()),
            node: r.node.as_option().map(|n| n.name.clone()).filter(|n| !n.is_empty()),
            thread: r.channel.as_option().map(|c| c.id.clone()).filter(|c| !c.is_empty()),
            post: r.post.as_option().map(|p| p.id.clone()).filter(|p| !p.is_empty()),
            button,
        }
    }

    /// what it's called: its title, else its app, else its id's last part
    pub fn name(&self) -> String {
        self.title.clone().or_else(|| self.app.clone()).unwrap_or_else(|| self.id.rsplit('/').next().unwrap_or_default().to_string())
    }

    /// a workflow's (`workflows/<name>…`, core's own: no node sends one)
    fn workflow(&self) -> bool {
        self.id.starts_with("workflows/")
    }

    /// the machine it's on: core's node, else the id's first part, unless it's core's, an agent's or a workflow's
    pub fn machine(&self) -> Option<String> {
        if let Some(n) = &self.node {
            return Some(n.clone());
        }
        let first = self.id.split('/').next().unwrap_or_default();
        (!first.is_empty() && first != "core" && first != "agents" && !self.workflow()).then(|| first.to_string())
    }

    /// the agent it's about: core's, else one that raised it (`agents/<handle>/…`), or whose session on a machine it
    /// is (`<machine>/sessions/<handle>/…`)
    pub fn agent(&self) -> Option<String> {
        if let Some(h) = &self.agent_handle {
            return Some(h.clone());
        }
        let parts: Vec<&str> = self.id.splitn(4, '/').collect();
        if parts.len() > 1 && parts[0] == "agents" {
            return Some(parts[1].to_string());
        }
        if parts.len() > 2 && parts[1] == "sessions" && self.machine().is_some() {
            return Some(parts[2].to_string());
        }
        None
    }

    /// an agent's call waiting for a person (`core/calls/call_N`): its row says Call, not Blocked
    pub fn call(&self) -> Option<&str> {
        self.id.strip_prefix("core/calls/").filter(|c| c.starts_with("call_"))
    }

    /// "Blocked", "Error", "Done"; "Call" for an agent's call
    pub fn state_label(&self) -> &'static str {
        if self.call().is_some() {
            return "Call";
        }
        match self.state {
            RecordState::Blocked => "Blocked",
            RecordState::Error => "Error",
            RecordState::Done => "Done",
            RecordState::Other => "Other",
        }
    }

    /// blocked's kind in words: "waiting for permission", "a question", "sign in"
    pub fn kind_words(&self) -> Option<&'static str> {
        if self.state != RecordState::Blocked {
            return None;
        }
        Some(match self.kind? {
            RecordKind::Permission => "waiting for permission",
            RecordKind::Question => "a question",
            RecordKind::Auth => "sign in",
            RecordKind::Setup => "setup",
            RecordKind::Decision => "a decision",
        })
    }

    /// its mark (NeedsYouRow.symbol): a call's phone, done's tick, a failure's triangle, else what it's blocked on
    pub fn symbol(&self) -> &'static str {
        if self.call().is_some() {
            return "phone.fill";
        }
        match (self.state, self.kind) {
            (RecordState::Done, _) => "checkmark.circle.fill",
            (RecordState::Error, _) => "exclamationmark.triangle.fill",
            (_, Some(RecordKind::Permission)) => "lock.shield.fill",
            (_, Some(RecordKind::Question)) => "questionmark.bubble.fill",
            (_, Some(RecordKind::Auth)) => "key.fill",
            (_, Some(RecordKind::Setup)) => "wrench.and.screwdriver.fill",
            (_, Some(RecordKind::Decision)) => "hand.point.up.left.fill",
            _ => "pause.circle.fill",
        }
    }

    /// its row's first line (NeedsYouRow.header): "Blocked · waiting for permission", "Error"
    pub fn header(&self) -> String {
        match self.kind_words() {
            Some(w) => format!("{} · {w}", self.state_label()),
            None => self.state_label().to_string(),
        }
    }

    /// where it is and who said it (NeedsYouRow.place): "@scene · mac-m4 · claude-code"
    pub fn place(&self) -> String {
        [self.agent().map(|a| format!("@{a}")), self.machine(), self.app.clone()].into_iter().flatten().collect::<Vec<_>>().join(" · ")
    }

    /// what its last banner said of it (Banners.said): a record that only changes its words or progress isn't
    /// announced again
    pub fn said(&self) -> String {
        format!("{} {}", self.state.word(), self.kind.map(RecordKind::word).unwrap_or_default())
    }

    /// A record's banner (Banners.content): who's blocked on what (or failed) and where, in its own words:
    /// ("@scene on studio: sign in", "Render · 3 errors").
    pub fn banner_words(&self) -> (String, String) {
        if self.call().is_some() {
            return (self.name(), self.msg.clone().unwrap_or_default());
        }
        let who = self.agent().map(|a| format!("@{a}")).or_else(|| self.app.clone()).unwrap_or_else(|| "Pointman".into());
        let who = match self.machine() {
            Some(m) => format!("{who} on {m}"),
            None => who,
        };
        let what = match self.kind_words() {
            Some(w) => w.to_string(),
            None if self.state == RecordState::Error => "failed".into(),
            None => self.state_label().to_lowercase(),
        };
        let body = std::iter::once(self.name()).chain(self.msg.clone()).collect::<Vec<_>>().join(" · ");
        (format!("{who}: {what}"), body)
    }
}

/// One row of Needs you: a post (a decision, question or request) or a record.
#[derive(Clone, Debug, PartialEq)]
pub enum Row {
    Post(Item),
    Record(Record),
}

impl Row {
    /// `post_12`, or `record:mac-m4/…`
    pub fn id(&self) -> String {
        match self {
            Row::Post(p) => p.post.clone(),
            Row::Record(r) => format!("record:{}", r.id),
        }
    }

    pub fn at(&self) -> i64 {
        match self {
            Row::Post(p) => p.at,
            Row::Record(r) => r.at,
        }
    }

    /// why it's there, in a word or two: the post's kind, a record's state ("Blocked", "Error")
    pub fn label(&self) -> String {
        match self {
            Row::Post(p) => p.kind(),
            Row::Record(r) => r.state_label().to_string(),
        }
    }
}

/// Core's two Needs you lists (each newest first) as one, newest first (NeedsEntry.merge): each keeps its own order,
/// and at the same moment a record comes before a post.
pub fn needs_rows(posts: &[Item], records: &[Record]) -> Vec<Row> {
    let (mut p, mut r) = (0, 0);
    let mut out = Vec::with_capacity(posts.len() + records.len());
    while p < posts.len() || r < records.len() {
        if r < records.len() && (p == posts.len() || records[r].at >= posts[p].at) {
            out.push(Row::Record(records[r].clone()));
            r += 1;
        } else {
            out.push(Row::Post(posts[p].clone()));
            p += 1;
        }
    }
    out
}

/// The Inbox's For you (InboxListView): Asked of you first, as core lists it (oldest first), then the rest of the
/// inbox in its order, less those Asked of you shows.
pub fn inbox_rows(inbox: &[Item], asked: &[Item]) -> (Vec<Item>, Vec<Item>) {
    let shown: HashSet<&str> = asked.iter().map(|a| a.post.as_str()).collect();
    (asked.to_vec(), inbox.iter().filter(|i| !shown.contains(i.post.as_str())).cloned().collect())
}

/// What clicking a banner opens.
#[derive(Clone, Debug, PartialEq)]
pub enum Open {
    /// a post in its channel (in its thread, when it's a reply)
    Post { thread: String, post: String, in_thread: Option<String> },
    /// a record's button's link
    Link(String),
    /// the Needs you list, for a record with no link to open
    NeedsYou,
}

/// One banner, as the app hands it to the Mac (UNMutableNotificationContent).
#[derive(Clone, Debug, PartialEq)]
pub struct Banner {
    /// its request's identifier: `message-<post number>`, `need-<record>-<version>`; one posted again replaces it
    pub id: String,
    pub title: String,
    pub subtitle: String,
    pub body: String,
    /// its thread identifier, which groups banners: `thread-<number>`, `needs`
    pub group: String,
    pub open: Open,
    /// a post in your Needs you (Swift gives it Mark Complete and Dismiss)
    pub needs: bool,
}

/// What you're doing as banners are worked out.
#[derive(Clone, Copy, Debug, Default)]
pub struct Looking<'a> {
    /// who you are, by handle: your own posts never banner
    pub me: &'a str,
    /// the thread on screen
    pub open_thread: Option<&'a str>,
    /// the app's in front (NSApp.isActive): only then is the open thread being looked at
    pub active: bool,
    /// Settings › General's Notify me about (`notifications`)
    pub level: Level,
}

/// MB-1122: macOS has this app's banners off (System Settings › Notifications › Pointman Next: not allowed, or its
/// style None), as the app last looked; Settings › General says so, with a button to [`MAC_SETTINGS`]
pub static MAC_OFF: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// System Settings' Notifications page for Pointman Next
pub const MAC_SETTINGS: &str = "x-apple.systempreferences:com.apple.Notifications-Settings.extension?id=ai.aurelio.pointman.next";

/// Which banners you want (MB-1122): Settings › General's Notify me about, `notifications` in the settings file.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Level {
    /// all that core marks `alert`: mentions, DMs, Needs you, records blocked on you or failed, approvals
    #[default]
    All,
    /// mentions, DMs and decisions
    Mentions,
    /// decisions put to you: Needs you's decisions, a session asking permission, approvals
    Decisions,
    Off,
}

impl Level {
    pub const ALL: [Level; 4] = [Level::All, Level::Mentions, Level::Decisions, Level::Off];

    /// its word in the settings file
    pub fn word(self) -> &'static str {
        match self {
            Level::All => "all",
            Level::Mentions => "mentions",
            Level::Decisions => "decisions",
            Level::Off => "off",
        }
    }

    /// a word from the settings file; one this app doesn't know: all
    pub fn of(word: &str) -> Level {
        Level::ALL.into_iter().find(|l| l.word() == word).unwrap_or_default()
    }

    /// its option in Settings
    pub fn label(self) -> &'static str {
        match self {
            Level::All => "Everything for me",
            Level::Mentions => "Mentions and decisions",
            Level::Decisions => "Decisions only",
            Level::Off => "Nothing",
        }
    }

    /// a post with this reason, a decision put to you or not
    fn post(self, why: Why, decision: bool) -> bool {
        match self {
            Level::All => true,
            Level::Mentions => decision || matches!(why, Why::Mention | Why::Dm),
            Level::Decisions => decision,
            Level::Off => false,
        }
    }

    /// a record: past All, only one waiting on your decision or your permission
    fn record(self, r: &Record) -> bool {
        match self {
            Level::All => true,
            Level::Off => false,
            _ => matches!(r.kind, Some(RecordKind::Decision | RecordKind::Permission)),
        }
    }
}

/// The number in an id: 12 for post_12, 0 for none.
pub fn number(id: &str) -> u64 {
    id.rsplit('_').next().and_then(|n| n.parse().ok()).unwrap_or(0)
}

/// What's been announced, kept between launches (Swift's `lastNotifiedMessage` and `notifiedRecords`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Notified {
    /// the newest inbox post looked at, by its number; 0: never looked, so the first look only remembers
    #[serde(default)]
    pub since: u64,
    /// each record that notifies you, as its last banner said it; None: never looked
    #[serde(default)]
    pub told: Option<BTreeMap<String, String>>,
    /// VEL-105: the approvals and waiting devices announced, by their banner's id; None: never looked
    #[serde(default)]
    pub asks: Option<std::collections::BTreeSet<String>>,
}

/// At most this many banners at once, of posts and of records each (Notifier's `prefix(3)`).
pub const AT_ONCE: usize = 3;

impl Notified {
    /// The banners for the inbox as it is now (Notifier.check): its unread items that notify you, newer than the last
    /// look, at most [`AT_ONCE`] of the newest, oldest first; none on the first look, or while banners are off (the
    /// look is remembered either way). `inbox` is core's, newest first; `needs` the posts in your Needs you, each with
    /// why (a decision: `Why::Decision`).
    pub fn posts(&mut self, inbox: &[Item], needs: &HashMap<String, Why>, looking: Looking) -> Vec<Banner> {
        let since = self.since;
        let newest = inbox.iter().map(|i| number(&i.post)).max().unwrap_or(since);
        self.since = since.max(newest);
        if since == 0 || looking.level == Level::Off {
            return vec![];
        }
        let decision = |i: &Item| needs.get(&i.post) == Some(&Why::Decision);
        let fresh: Vec<&Item> = inbox
            .iter()
            .filter(|i| i.unread && i.alert && number(&i.post) > since && looking.level.post(i.why, decision(i)))
            .take(AT_ONCE)
            .collect();
        fresh
            .into_iter()
            .rev()
            .filter(|i| !(looking.active && looking.open_thread == Some(i.thread.as_str())))
            .filter(|i| looking.me.is_empty() || i.author != looking.me)
            .map(|i| Banner {
                id: format!("message-{}", number(&i.post)),
                title: if i.author_name.is_empty() { "Pointman".into() } else { i.author_name.clone() },
                subtitle: i.thread_title.clone(),
                body: i.body(),
                group: format!("thread-{}", number(&i.thread)),
                open: Open::Post { thread: i.thread.clone(), post: i.post.clone(), in_thread: i.in_thread.clone() },
                needs: i.why == Why::Needs || needs.contains_key(&i.post),
            })
            .collect()
    }

    /// The banners for Needs you's records as they are now (Notifier.records): each that notifies you and hasn't had
    /// one as it is now, at most [`AT_ONCE`]; none on the first look, or while banners are off.
    pub fn records(&mut self, records: &[Record], level: Level) -> Vec<Banner> {
        let told = self.told.replace(told(records));
        let Some(told) = told.filter(|_| level != Level::Off) else { return vec![] };
        records
            .iter()
            .filter(|r| r.alert && level.record(r) && told.get(&r.id) != Some(&r.said()))
            .take(AT_ONCE)
            .map(|r| {
                let (title, body) = r.banner_words();
                Banner {
                    id: format!("need-{}-{}", r.id, r.version),
                    title,
                    subtitle: String::new(),
                    body,
                    group: "needs".into(),
                    open: r.button.as_ref().map_or(Open::NeedsYou, |(_, link)| Open::Link(link.clone())),
                    needs: false,
                }
            })
            .collect()
    }
}

impl Notified {
    /// VEL-105: a banner for each approval or waiting device that wasn't here at the last look, as core's pushes
    /// announce them ("mac-m4 asks to act as you", "Let James's iPad in?"); none on the first look or while banners
    /// are off (the look is remembered either way). `open`: each one waiting now, as (its banner's id, title, body),
    /// the id `approval-apr_12` or `device-dev_13`. Clicked, Needs you with it picked.
    pub fn asks(&mut self, open: &[(String, String, String)], enabled: bool) -> Vec<Banner> {
        let now: std::collections::BTreeSet<String> = open.iter().map(|(id, _, _)| id.clone()).collect();
        let Some(before) = self.asks.replace(now).filter(|_| enabled) else { return vec![] };
        open.iter()
            .filter(|(id, _, _)| !before.contains(id))
            .take(AT_ONCE)
            .map(|(id, title, body)| Banner {
                id: id.clone(),
                title: title.clone(),
                subtitle: String::new(),
                body: body.clone(),
                group: "needs".into(),
                open: Open::NeedsYou,
                needs: false,
            })
            .collect()
    }
}

/// What to remember once these have been shown (Banners.told): each record that notifies you, as it is now.
pub fn told(records: &[Record]) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for r in records.iter().filter(|r| r.alert) {
        out.entry(r.id.clone()).or_insert_with(|| r.said());
    }
    out
}

/// The Dock's badge for `unread` inbox items: the count, none at 0 (Notifier.badge).
pub fn badge_label(unread: u32) -> Option<String> {
    (unread > 0).then(|| unread.to_string())
}

// ---------------------------------------------------------------- the fixture's

impl crate::FixtureBoard {
    /// The fixture's inbox, newest first: a DM, a mention, a reply and a post in a side thread you follow, each the
    /// last post of a thread the fixture has, so a click opens it.
    pub(crate) fn notify_inbox(&self) -> Vec<Item> {
        let rows = [
            ("ch_35001", Why::Dm, true, true),
            ("ch_28818", Why::Mention, true, true),
            ("ch_17421", Why::Reply, true, false),
            // (Every block's posts have ids of their own: the fixture's short threads share theirs)
            ("ch_30003", Why::Side, false, false),
        ];
        rows.iter()
            .filter_map(|(t, why, unread, alert)| {
                let mut i = self.notify_item(t, *why, false)?;
                (i.unread, i.alert) = (*unread, *alert);
                Some(i)
            })
            .collect()
    }

    /// Asked of you: a question in Planning (its first post)
    pub(crate) fn notify_asked(&self) -> Vec<Item> {
        self.notify_item("ch_28818", Why::Question, true).into_iter().collect()
    }

    /// Needs you's posts: a decision in the DM
    pub(crate) fn notify_needs(&self) -> Vec<Item> {
        self.notify_item("ch_35001", Why::Decision, false).into_iter().collect()
    }

    /// Needs you's records: a session waiting for permission, and a failed build
    pub(crate) fn notify_records(&self) -> Vec<Record> {
        vec![
            Record {
                id: "mac-m4/sessions/vel29-term2/permission".into(),
                kind: Some(RecordKind::Permission),
                app: Some("claude-code".into()),
                title: Some("Allow Bash(cargo test -p next-live)?".into()),
                msg: Some("Running the crate's tests, 4 of 7 done".into()),
                progress: Some(60),
                version: 3,
                alert: true,
                at: 1_794_139_200,
                thread: Some("ch_28818".into()),
                button: Some(("Open the terminal".into(), "pointman://terminal/term_42".into())),
                ..Default::default()
            },
            Record {
                id: "mac-m4/builds/pointman-next".into(),
                state: RecordState::Error,
                app: Some("cargo".into()),
                title: Some("cargo build -p pointman-next".into()),
                msg: Some("3 errors".into()),
                version: 1,
                alert: true,
                at: 1_794_135_600,
                ..Default::default()
            },
        ]
    }

    /// `thread`'s first or last post in its main stream, as an item
    fn notify_item(&self, thread: &str, why: Why, first: bool) -> Option<Item> {
        let t = self.channels.iter().find(|t| t.id == thread)?;
        let posts = crate::Board::posts_shared(self, thread);
        let main = posts.iter().filter(|p| p.in_thread.as_option().is_none());
        let at = |p: &&Post| p.created_at.as_option().map(|t| t.seconds).unwrap_or(0);
        let p = if first { main.min_by_key(at) } else { main.max_by_key(at) }?;
        let linked = pb::Linked {
            members: self
                .members
                .iter()
                .map(|m| crate::from(serde_json::json!({"id": m.id, "kind": m.kind.to_i32(), "handle": m.handle, "name": m.name})))
                .collect(),
            ..Default::default()
        };
        // read and quiet unless the inbox's row says otherwise: Asked of you's and Needs you's have no dot
        Some(item(p, why, false, false, &linked, Some(t), &self.channels))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Board;

    fn post(n: u64, thread: u64, author: &str, why: Why, unread: bool, alert: bool) -> Item {
        Item {
            post: format!("post_{n}"),
            thread: format!("ch_{thread}"),
            thread_title: format!("Thread {thread}"),
            author: author.into(),
            author_name: author.to_uppercase(),
            words: format!("words {n}"),
            at: n as i64,
            unread,
            alert,
            why,
            ..Default::default()
        }
    }

    fn on() -> Looking<'static> {
        Looking { me: "james", open_thread: None, active: false, level: Level::All }
    }

    fn ids(b: &[Banner]) -> Vec<&str> {
        b.iter().map(|b| b.id.as_str()).collect()
    }

    #[test]
    fn the_first_look_only_remembers_where_the_inbox_is() {
        let mut n = Notified::default();
        let inbox = [post(12, 1, "velocity", Why::Mention, true, true)];
        assert!(n.posts(&inbox, &HashMap::new(), on()).is_empty(), "a launch doesn't replay old mentions");
        assert_eq!(n.since, 12);
        assert!(n.posts(&inbox, &HashMap::new(), on()).is_empty(), "nor the same one again");
    }

    #[test]
    fn only_unread_alerts_newer_than_the_last_look_banner() {
        let mut n = Notified { since: 10, told: None, asks: None };
        let inbox = [
            post(15, 1, "velocity", Why::Mention, true, true),
            post(14, 2, "airlane", Why::Reply, true, false), // a reply waits unannounced
            post(13, 3, "loupe", Why::Dm, false, true),      // read already
            post(9, 4, "loupe", Why::Mention, true, true),   // older than the last look
        ];
        let got = n.posts(&inbox, &HashMap::new(), on());
        assert_eq!(ids(&got), ["message-15"]);
        assert_eq!(n.since, 15);
        assert_eq!(got[0].title, "VELOCITY");
        assert_eq!(got[0].subtitle, "Thread 1");
        assert_eq!(got[0].body, "words 15");
        assert_eq!(got[0].group, "thread-1");
        assert_eq!(got[0].open, Open::Post { thread: "ch_1".into(), post: "post_15".into(), in_thread: None });
    }

    #[test]
    fn at_most_three_of_the_newest_oldest_first() {
        let mut n = Notified { since: 1, told: None, asks: None };
        let inbox: Vec<Item> = (2..=6).rev().map(|i| post(i, i, "velocity", Why::Mention, true, true)).collect();
        assert_eq!(ids(&n.posts(&inbox, &HashMap::new(), on())), ["message-4", "message-5", "message-6"]);
    }

    #[test]
    fn none_for_the_thread_on_screen_while_the_app_is_in_front() {
        let inbox = [post(21, 7, "velocity", Why::Mention, true, true), post(20, 8, "velocity", Why::Dm, true, true)];
        let looking = Looking { open_thread: Some("ch_7"), active: true, ..on() };
        let mut n = Notified { since: 19, told: None, asks: None };
        assert_eq!(ids(&n.posts(&inbox, &HashMap::new(), looking)), ["message-20"]);
        // in the background, the open thread isn't being looked at
        let mut n = Notified { since: 19, told: None, asks: None };
        assert_eq!(ids(&n.posts(&inbox, &HashMap::new(), Looking { active: false, ..looking })), ["message-20", "message-21"]);
    }

    #[test]
    fn none_for_your_own_posts() {
        let mut n = Notified { since: 1, told: None, asks: None };
        let inbox = [post(3, 1, "james", Why::Dm, true, true), post(2, 1, "velocity", Why::Dm, true, true)];
        assert_eq!(ids(&n.posts(&inbox, &HashMap::new(), on())), ["message-2"]);
    }

    #[test]
    fn switched_off_none_but_the_look_is_kept() {
        let mut n = Notified { since: 1, told: None, asks: None };
        let inbox = [post(5, 1, "velocity", Why::Mention, true, true)];
        assert!(n.posts(&inbox, &HashMap::new(), Looking { level: Level::Off, ..on() }).is_empty());
        assert_eq!(n.since, 5, "switched on again, it doesn't announce what came while it was off");
        assert!(n.posts(&inbox, &HashMap::new(), on()).is_empty());
    }

    #[test]
    fn an_empty_inbox_moves_nothing() {
        let mut n = Notified { since: 7, told: None, asks: None };
        assert!(n.posts(&[], &HashMap::new(), on()).is_empty());
        assert_eq!(n.since, 7);
    }

    #[test]
    fn a_needs_you_post_says_so_and_files_alone_say_what_they_share() {
        let mut n = Notified { since: 1, told: None, asks: None };
        let mut shared = post(3, 1, "velocity", Why::Dm, true, true);
        (shared.words, shared.files) = (String::new(), 2);
        let mut one = post(2, 1, "velocity", Why::Needs, true, true);
        (one.words, one.files) = ("  ".into(), 1);
        let got = n.posts(&[shared, one], &HashMap::from([("post_3".to_string(), Why::Question)]), on());
        assert_eq!(got.iter().map(|b| (b.body.as_str(), b.needs)).collect::<Vec<_>>(), [("Shared 1 file", true), ("Shared 2 files", true)]);
    }

    fn record(id: &str, state: RecordState, kind: Option<RecordKind>, alert: bool) -> Record {
        Record { id: id.into(), state, kind, alert, version: 1, title: Some("Render".into()), ..Default::default() }
    }

    #[test]
    fn records_banner_once_as_they_are_and_again_when_raised_anew() {
        let mut n = Notified::default();
        let blocked = record("studio/sessions/scene/auth", RecordState::Blocked, Some(RecordKind::Auth), true);
        assert!(n.records(std::slice::from_ref(&blocked), Level::All).is_empty(), "the first look only remembers");
        let failed = record("mac-m4/builds/next", RecordState::Error, None, true);
        let done = record("mac-m4/builds/old", RecordState::Done, None, false);
        let got = n.records(&[blocked.clone(), failed.clone(), done], Level::All);
        assert_eq!(ids(&got), ["need-mac-m4/builds/next-1"], "a new failure; not the one told already, nor a done one");
        // new words or progress: not again
        let mut reworded = blocked.clone();
        (reworded.msg, reworded.version) = (Some("still waiting".into()), 2);
        assert!(n.records(&[reworded.clone(), failed.clone()], Level::All).is_empty());
        // cleared, then raised again: again
        assert!(n.records(std::slice::from_ref(&failed), Level::All).is_empty());
        assert_eq!(ids(&n.records(&[reworded, failed], Level::All)), ["need-studio/sessions/scene/auth-2"]);
    }

    #[test]
    fn a_records_banner_says_whos_blocked_on_what_and_where() {
        let r = record("studio/sessions/scene/auth", RecordState::Blocked, Some(RecordKind::Auth), true);
        assert_eq!(r.banner_words(), ("@scene on studio: sign in".into(), "Render".into()));
        let mut r = record("mac-m4/builds/next", RecordState::Error, None, true);
        (r.app, r.msg) = (Some("cargo".into()), Some("3 errors".into()));
        assert_eq!(r.banner_words(), ("cargo on mac-m4: failed".into(), "Render · 3 errors".into()));
        let mut call = record("core/calls/call_7", RecordState::Blocked, None, true);
        (call.title, call.msg) = (Some("@loupe started a call".into()), Some("in “v1”".into()));
        assert_eq!((call.state_label(), call.banner_words()), ("Call", ("@loupe started a call".into(), "in “v1”".into())));
        let agent = record("agents/velocity/waiting", RecordState::Blocked, Some(RecordKind::Question), true);
        assert_eq!(agent.banner_words().0, "@velocity: a question");
        assert_eq!(agent.machine(), None);
    }

    #[test]
    fn a_records_row_says_its_state_what_it_waits_on_and_where() {
        let mut r = record("mac-m4/sessions/scene/perm", RecordState::Blocked, Some(RecordKind::Permission), true);
        r.app = Some("claude-code".into());
        assert_eq!((r.symbol(), r.header(), r.place()), ("lock.shield.fill", "Blocked · waiting for permission".into(), "@scene · mac-m4 · claude-code".into()));
        let failed = record("core/builds/x", RecordState::Error, None, true);
        assert_eq!((failed.symbol(), failed.header(), failed.place()), ("exclamationmark.triangle.fill", "Error".into(), String::new()));
        let done = record("studio/render", RecordState::Done, Some(RecordKind::Auth), false);
        assert_eq!((done.symbol(), done.header()), ("checkmark.circle.fill", "Done".into()), "done says no kind");
        let call = record("core/calls/call_3", RecordState::Blocked, None, true);
        assert_eq!((call.symbol(), call.header()), ("phone.fill", "Call".into()));
        let waiting = record("agents/velocity/x", RecordState::Blocked, None, true);
        assert_eq!(waiting.symbol(), "pause.circle.fill");
        let workflow = record("workflows/release/failed", RecordState::Error, None, true);
        assert_eq!(workflow.machine(), None, "a workflow's is core's, on no machine");
    }

    #[test]
    fn a_records_banner_opens_its_button_else_needs_you() {
        let mut n = Notified { since: 0, told: Some(BTreeMap::new()), asks: None };
        let mut linked = record("mac-m4/sessions/x/permission", RecordState::Blocked, Some(RecordKind::Permission), true);
        linked.button = Some(("Open the terminal".into(), "pointman://terminal/term_42".into()));
        let bare = record("mac-m4/builds/next", RecordState::Error, None, true);
        let got = n.records(&[linked, bare], Level::All);
        assert_eq!(got.iter().map(|b| b.open.clone()).collect::<Vec<_>>(), [Open::Link("pointman://terminal/term_42".into()), Open::NeedsYou]);
        assert_eq!(got[0].group, "needs");
    }

    #[test]
    fn records_switched_off_are_remembered_not_shown() {
        let mut n = Notified { since: 0, told: Some(BTreeMap::new()), asks: None };
        let r = record("a/b", RecordState::Error, None, true);
        assert!(n.records(std::slice::from_ref(&r), Level::Off).is_empty());
        assert!(n.records(&[r], Level::All).is_empty(), "nor once switched on again");
    }

    #[test]
    fn at_most_three_records_at_once() {
        let mut n = Notified { since: 0, told: Some(BTreeMap::new()), asks: None };
        let rs: Vec<Record> = (0..5).map(|i| record(&format!("m/{i}"), RecordState::Error, None, true)).collect();
        assert_eq!(n.records(&rs, Level::All).len(), 3);
    }

    /// MB-1122: Mentions and decisions keeps mentions, DMs and decisions; Decisions only, the decisions alone; past
    /// Everything, only records waiting on your decision or permission
    #[test]
    fn the_level_picks_which_banners() {
        let inbox = [
            post(5, 1, "velocity", Why::Mention, true, true),
            post(4, 2, "velocity", Why::Dm, true, true),
            post(3, 3, "velocity", Why::Needs, true, true),
            post(2, 4, "velocity", Why::Needs, true, true),
        ];
        // the decision is the oldest: one past the three newest still comes
        let needs = HashMap::from([("post_3".to_string(), Why::Question), ("post_2".to_string(), Why::Decision)]);
        let at = |level| {
            let mut n = Notified { since: 1, told: None, asks: None };
            n.posts(&inbox, &needs, Looking { level, ..on() }).into_iter().map(|b| b.id).collect::<Vec<_>>()
        };
        assert_eq!(at(Level::All), ["message-3", "message-4", "message-5"], "at most three");
        assert_eq!(at(Level::Mentions), ["message-2", "message-4", "message-5"], "not the question");
        assert_eq!(at(Level::Decisions), ["message-2"]);
        assert!(at(Level::Off).is_empty());
        let perm = record("m/sessions/x/permission", RecordState::Blocked, Some(RecordKind::Permission), true);
        let failed = record("workflows/release/failed", RecordState::Error, None, true);
        let mut n = Notified { since: 0, told: Some(BTreeMap::new()), asks: None };
        assert_eq!(ids(&n.records(&[perm, failed], Level::Decisions)), ["need-m/sessions/x/permission-1"]);
        assert_eq!((Level::of("decisions"), Level::of("loud"), Level::Mentions.word()), (Level::Decisions, Level::All, "mentions"));
    }

    #[test]
    fn the_badge_is_the_count_and_none_at_zero() {
        assert_eq!(badge_label(0), None);
        assert_eq!(badge_label(1).as_deref(), Some("1"));
        assert_eq!(badge_label(42).as_deref(), Some("42"));
    }

    #[test]
    fn each_why_from_core_and_its_row() {
        assert_eq!((1..=7).map(Why::of_inbox).collect::<Vec<_>>(), [Why::Job, Why::Needs, Why::Mention, Why::Dm, Why::Reply, Why::Side, Why::New]);
        assert_eq!(Why::of_inbox(0), Why::New);
        assert_eq!((1..=5).map(Why::of_needs).collect::<Vec<_>>(), [Why::Decision, Why::Question, Why::Request, Why::Stuck, Why::Offline]);
        assert_eq!(Why::of_needs(0), Why::Question, "a kind this app doesn't know reads as a question, as Swift's label");
        let labels: Vec<&str> = [Why::Mention, Why::Dm, Why::Reply, Why::Side, Why::Needs, Why::Job, Why::New].iter().map(|w| w.label()).collect();
        assert_eq!(labels, ["Mentioned you", "Direct message", "Replied to you", "Thread you follow", "Needs you", "New", "New"]);
        assert_eq!(Why::Request.symbol(), "hand.raised.fill");
        assert_eq!(Why::Question.tone(), Tone::Asked);
        assert_eq!(Why::Mention.tone(), Tone::NeedsYou);
        assert_eq!(Why::Reply.tone(), Tone::New);
        assert!(Why::Question.asked() && Why::Request.asked() && !Why::Decision.asked());
    }

    #[test]
    fn an_items_first_line_says_why_and_where() {
        let mut i = post(1, 1, "velocity", Why::Mention, true, true);
        assert_eq!(i.kind(), "Mentioned you");
        i.in_thread = Some("post_0".into());
        assert_eq!(i.kind(), "Mentioned you in a thread");
        i.why = Why::Side;
        assert_eq!(i.kind(), "Thread you follow", "a thread's own reason says it once");
        (i.why, i.dm, i.in_thread) = (Why::Dm, true, None);
        assert_eq!(i.kind(), "Direct message", "a DM is its own place");
        i.why = Why::Question;
        assert_eq!(i.kind(), "Question", "Asked of you's say their kind");
    }

    #[test]
    fn needs_you_merges_posts_and_records_newest_first_a_record_first_at_a_tie() {
        let posts = [post(30, 1, "velocity", Why::Decision, false, true), post(10, 2, "velocity", Why::Question, false, true)];
        let mut r1 = record("m/a", RecordState::Blocked, None, true);
        r1.at = 30;
        let mut r2 = record("m/b", RecordState::Error, None, true);
        r2.at = 20;
        let rows = needs_rows(&posts, &[r1, r2]);
        assert_eq!(rows.iter().map(Row::id).collect::<Vec<_>>(), ["record:m/a", "post_30", "record:m/b", "post_10"]);
        assert_eq!(rows.iter().map(Row::label).collect::<Vec<_>>(), ["Blocked", "Decision", "Error", "Question"]);
    }

    #[test]
    fn the_inbox_shows_asked_of_you_first_and_not_again() {
        let inbox = [post(5, 1, "a", Why::Mention, true, true), post(4, 2, "b", Why::Reply, true, false)];
        let asked = [post(5, 1, "a", Why::Question, false, false)];
        let (top, rest) = inbox_rows(&inbox, &asked);
        assert_eq!(top.iter().map(|i| i.why).collect::<Vec<_>>(), [Why::Question]);
        assert_eq!(rest.iter().map(|i| i.post.as_str()).collect::<Vec<_>>(), ["post_4"]);
    }

    #[test]
    fn an_item_reads_its_names_from_core_else_the_board() {
        let p: Post = crate::from(serde_json::json!({"id": "post_9", "channel": {"id": "ch_3"}, "author": {"id": "mem_7", "name": "velo"},
            "createdAt": "2026-11-10T15:00:00Z", "inThread": {"id": "post_8"},
            "blocks": [{"id": "block_1", "text": {"markdown": "Hello **you**"}}, {"id": "block_2", "files": {"files": [{"file": {"id": "file_1"}}]}}]}));
        let linked: pb::Linked = crate::from(serde_json::json!({
            "members": [{"id": "mem_7", "kind": "KIND_AGENT", "handle": "velocity", "name": "Velocity"}],
            "channels": [{"id": "ch_3", "kind": "KIND_CHANNEL", "name": "Planning"}]}));
        let i = item(&p, Why::Mention, true, true, &linked, None, &[]);
        assert_eq!((i.thread.as_str(), i.thread_title.as_str(), i.dm), ("ch_3", "Planning", false));
        assert_eq!((i.author.as_str(), i.author_name.as_str(), i.agent), ("velocity", "Velocity", true));
        assert_eq!((i.words.as_str(), i.files, i.in_thread.as_deref()), ("Hello **you**", 1, Some("post_8")));
        assert_eq!(i.at, 1_794_322_800);
        // an author linked by handle alone (a ref with no id) is still named
        let by_handle: Post = crate::from(serde_json::json!({"id": "post_9", "channel": {"id": "ch_3"}, "author": {"name": "velocity"}}));
        assert_eq!(item(&by_handle, Why::Mention, true, true, &linked, None, &[]).author_name, "Velocity");
        // a post that doesn't say its channel: the board's channel it was read from
        let bare: Post = crate::from(serde_json::json!({"id": "post_9"}));
        let t3: Thread = crate::from(serde_json::json!({"id": "ch_3", "name": "Planning"}));
        assert_eq!(item(&bare, Why::Dm, true, true, &pb::Linked::default(), Some(&t3), &[]).thread, "ch_3");
        // nothing linked: the board's own channel, a DM named by its people, the author's handle as their name
        let dm: Channel = crate::from(serde_json::json!({"id": "ch_3", "kind": "KIND_DM", "members": [{"id": "mem_7", "name": "velo"}]}));
        let i = item(&p, Why::Dm, true, true, &pb::Linked::default(), None, &[dm]);
        assert_eq!((i.thread_title.as_str(), i.dm), ("velo", true));
        assert_eq!((i.author.as_str(), i.author_name.as_str(), i.agent), ("velo", "velo", false));
    }

    #[test]
    fn a_record_reads_from_core() {
        let r: pb::NeedRecord = crate::from(serde_json::json!({"id": "mac-m4/sessions/scene/perm", "state": "STATE_BLOCKED",
            "kind": "KIND_PERMISSION", "app": "claude-code", "title": "Allow?", "progress": 60, "version": 4, "alert": true,
            "updatedAt": "2026-11-10T15:00:00Z", "agent": {"id": "mem_7"}, "node": {"name": "mac-m4"}, "channel": {"id": "ch_3"},
            "action": {"label": "Open", "open": "pointman://terminal/term_1"}}));
        let linked: pb::Linked = crate::from(serde_json::json!({"members": [{"id": "mem_7", "handle": "scene", "name": "Scene"}]}));
        let got = Record::of(&r, &linked);
        assert_eq!((got.state, got.kind, got.version, got.alert, got.at), (RecordState::Blocked, Some(RecordKind::Permission), 4, true, 1_794_322_800));
        assert_eq!((got.agent().as_deref(), got.machine().as_deref(), got.thread.as_deref()), (Some("scene"), Some("mac-m4"), Some("ch_3")));
        assert_eq!(got.button, Some(("Open".into(), "pointman://terminal/term_1".into())));
        assert_eq!(got.said(), "blocked permission");
        assert_eq!(got.progress, Some(60));
        // a command's button isn't a link to open
        let r: pb::NeedRecord = crate::from(serde_json::json!({"id": "x/y", "state": "STATE_ERROR",
            "action": {"label": "Retry", "command": {"command": "resolve.render", "machine": {"name": "studio"}}}}));
        assert_eq!(Record::of(&r, &pb::Linked::default()).button, None);
    }

    #[test]
    fn the_fixture_has_one_of_each() {
        let b = crate::FixtureBoard::new();
        let inbox = b.inbox_items().expect("the fixture's inbox is loaded");
        assert_eq!(inbox.iter().map(|i| i.why).collect::<Vec<_>>(), [Why::Dm, Why::Mention, Why::Reply, Why::Side]);
        assert!(inbox.iter().all(|i| !i.post.is_empty() && !i.thread_title.is_empty() && !i.author_name.is_empty()));
        assert!(inbox[0].dm && !inbox[1].dm);
        assert_eq!(b.asked_items().iter().map(|i| i.why).collect::<Vec<_>>(), [Why::Question]);
        assert_eq!(b.needs_items().iter().map(|i| i.why).collect::<Vec<_>>(), [Why::Decision]);
        assert_eq!(b.need_records().unwrap().iter().map(|r| r.state).collect::<Vec<_>>(), [RecordState::Blocked, RecordState::Error]);
    }
}
