//! Banners, the Dock's badge, and the Inbox's and Needs you's rows item by item (VEL-82, VEL-68), as the Mac app has
//! them (macos/MessageBoardMac/App/Notifier.swift, MessageBoardMacApp.swift's AppDelegate, ThreadListView.swift's
//! InboxListView and NeedsYouListView). What banners and when is next_board::notify's; this posts them through the
//! Mac's UNUserNotificationCenter, opens what a click on one names, keeps the badge, and makes the panels' rows.
//!
//! - **Permission** is asked once at launch (`start`), and only by Pointman Next itself (its bundle id): a copy built
//!   from these sources and run bare (a test, keys-smoke, a still) has no bundle, and asking from one would put the
//!   system's prompt on the screen of whoever's working, as Swift's `requestPermission` says.
//! - **Banners** go up while the app runs, on the window's twice-a-second look (`sync_notify`), in front or not, unless
//!   Settings › General's switch is off (`notifications`). None for the thread on screen while Next is in front, nor
//!   for your own posts.
//! - **A click** brings Next forward at that post (in its side thread when it's in one), a record's button's link, or
//!   Needs you.
//! - **The Dock's badge** is the Inbox's count, the sidebar's (`Counts::inbox_unread`), gone at 0.
//! - What's been announced is kept between launches per board (`kept::Store`: the app's UserDefaults, or `notify.json`
//!   beside a launch's own settings file), so a relaunch doesn't announce again; the fixture's is kept nowhere.
//!
//! A child module of root.rs, so it reaches the window's own fields.

use std::collections::{BTreeMap, HashSet};

use gpui::{Context, Global, Window};
use next_board::notify::{self as core, Banner, Item, Looking, Notified, Open, Record, Why};

use super::Root;
use super::list_panels::{PanelRow, Which};
use crate::kept::Store;

/// Pointman Next's own bundle id: only it asks for permission and posts banners
pub const BUNDLE_ID: &str = "ai.aurelio.pointman.next";
/// where a launch with no settings file of its own keeps what it announced (the app's UserDefaults)
const DEFAULTS_KEY: &str = "notify.notified.v1";

/// What a row of the Inbox or Needs you is, when it's one of core's items rather than a thread: what a click opens, and
/// its first line.
#[derive(Clone, Debug, PartialEq)]
pub struct RowItem {
    /// the row's own id: its post's (`post_12`), or `record:<id>`
    pub id: String,
    /// what a click opens
    pub open: Open,
    /// its first line: "Mentioned you in #pm-velocity", "Question", "Blocked · waiting for permission"
    pub label: String,
    pub symbol: &'static str,
    /// red (needs you), orange (asked of you) or the accent
    pub tone: core::Tone,
}

impl PanelRow {
    /// What the row is known by in its list (the picked one, its element): its item's id, else its thread.
    pub fn key(&self) -> &str {
        self.item.as_ref().map_or(self.thread.as_str(), |i| i.id.as_str())
    }

    /// An inbox, Needs you or Asked of you item's row (InboxRow, NeedsYouRow): the post, who wrote it and why it's there.
    pub fn of_item(i: &Item) -> PanelRow {
        PanelRow {
            thread: i.thread.clone(),
            title: i.thread_title.clone(),
            why: why_word(i.why),
            place: if i.dm {
                "DM".into()
            } else if i.channel_name.is_empty() {
                String::new()
            } else {
                format!("#{}", i.channel_name)
            },
            at: i.at,
            unread: i.unread,
            handle: i.author.clone(),
            name: if i.author_name.is_empty() { "Someone".into() } else { i.author_name.clone() },
            agent: i.agent,
            words: super::list::flatten(&i.words),
            item: Some(RowItem {
                id: i.post.clone(),
                open: Open::Post { thread: i.thread.clone(), post: i.post.clone(), side_of: i.side_of.clone() },
                label: i.kind(),
                symbol: i.why.symbol(),
                tone: i.why.tone(),
            }),
        }
    }

    /// A record's row (NeedsYouRow's record): its state and what it waits on, its name, where it is and who said it.
    pub fn of_record(r: &Record) -> PanelRow {
        let who = r.agent().or_else(|| r.app.clone()).unwrap_or_else(|| "Pointman".into());
        let place = r.place();
        PanelRow {
            thread: r.thread.clone().unwrap_or_default(),
            title: r.name(),
            why: "record",
            place: place.clone(),
            at: r.at,
            unread: false,
            handle: who.clone(),
            name: who,
            agent: r.agent().is_some(),
            words: [r.msg.clone().unwrap_or_default(), place].into_iter().filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" · "),
            item: Some(RowItem {
                id: format!("record:{}", r.id),
                open: match (&r.button, &r.thread) {
                    (Some((_, link)), _) => Open::Link(link.clone()),
                    (None, Some(thread)) => Open::Post { thread: thread.clone(), post: r.post.clone().unwrap_or_default(), side_of: None },
                    (None, None) => Open::NeedsYou,
                },
                label: r.header(),
                symbol: r.symbol(),
                tone: if r.state == core::RecordState::Done || r.call().is_some() { core::Tone::New } else { core::Tone::NeedsYou },
            }),
        }
    }
}

/// An item's reason as the panels' rows word it (InboxWhy's strings, and Needs you's and Asked of you's kinds).
fn why_word(w: Why) -> &'static str {
    match w {
        Why::Mention => "mention",
        Why::Dm => "dm",
        Why::Reply => "reply",
        Why::Side => "side",
        Why::Needs => "needs",
        Why::Job | Why::New => "new",
        Why::Decision => "decision",
        Why::Question => "question",
        Why::Request => "request",
        Why::Stuck => "stuck",
        Why::Offline => "offline",
    }
}

/// The rows core's items make, once the board has them: the Inbox's Asked of you first (oldest first), then the rest
/// of the inbox newest first; Needs you's posts and records, newest first. None: the board has no items (a board from
/// before them), so the panels show their threads.
pub fn item_rows(b: &dyn next_board::Board, which: Which) -> Option<Vec<PanelRow>> {
    let inbox = b.inbox_items()?;
    Some(match which {
        Which::Inbox => {
            let (asked, rest) = core::inbox_rows(&inbox, &b.asked_items());
            asked.iter().chain(&rest).map(PanelRow::of_item).collect()
        }
        Which::NeedsYou => core::needs_rows(&b.needs_items(), &b.need_records().unwrap_or_default())
            .iter()
            .map(|r| match r {
                core::Row::Post(p) => PanelRow::of_item(p),
                core::Row::Record(r) => PanelRow::of_record(r),
            })
            .collect(),
    })
}

/// What the window keeps of banners and the badge, one per app.
#[derive(Default)]
pub struct NotifyState {
    /// what's been announced on the board in `board` (its address); None until the first look
    notified: Option<(String, Notified)>,
    /// the board's version at the last look
    seen: Option<u64>,
    /// the Dock's badge as last set
    badge: Option<Option<String>>,
    /// where what's announced is kept (`start`: a real launch); None: nowhere (tests, a still)
    store: Option<Store>,
    /// the Mac's banners and badge are this app's to post (`start`, in Pointman Next itself)
    mac: bool,
    /// every banner worked out and the badge's every change, the newest last (the Mac's own can't be read back)
    pub posted: Vec<Banner>,
    pub badges: Vec<Option<String>>,
}

impl Global for NotifyState {}

/// At launch, in main: keep what's announced from now on, and in Pointman Next itself (its bundle id), take the
/// clicks on banners and ask once for permission to post them.
pub fn start(cx: &mut gpui::App) {
    let s = cx.default_global::<NotifyState>();
    s.store = Some(store_for_launch());
    s.mac = mac::start();
}

fn store_for_launch() -> Store {
    match std::env::var("POINTMAN_NEXT_SETTINGS").ok().filter(|s| !s.is_empty()) {
        Some(settings) => Store::File(std::path::PathBuf::from(settings).with_file_name("notify.json")),
        None => Store::Defaults(DEFAULTS_KEY.into()),
    }
}

/// What's been announced on each board, by its address, as kept.
fn read_kept(store: &Store) -> BTreeMap<String, Notified> {
    store.read().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

impl Root {
    /// The window's look at what's for you, twice a second (main.rs): the clicks on banners since the last, the Dock's
    /// badge, and the banners for what's new since the board last changed.
    pub fn sync_notify(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for (id, group) in mac::take_clicks() {
            if let Some(open) = clicked(&id, &group) {
                self.open_banner(open, window, cx);
            }
        }
        let version = self.board.borrow().version();
        let unread = self.board.borrow().counts().inbox_unread;
        let badge = core::badge_label(unread);
        let s = cx.default_global::<NotifyState>();
        if s.badge.as_ref() != Some(&badge) {
            if s.mac {
                mac::badge(badge.as_deref());
            }
            s.badges.push(badge.clone());
            s.badge = Some(badge);
        }
        if s.seen == Some(version) {
            return;
        }
        let b = self.board.borrow();
        // the first look waits for both of core's lists, so a launch neither announces old ones nor forgets them
        let (Some(inbox), Some(records)) = (b.inbox_items(), b.need_records()) else { return };
        let board = b.connection().board;
        let needs: HashSet<String> = b.needs_items().into_iter().map(|i| i.post).collect();
        let me = b.me();
        drop(b);
        let open = self.current_thread();
        let looking = Looking {
            me: &me,
            open_thread: open.as_deref(),
            active: window.is_window_active(),
            enabled: self.settings.notifications,
        };
        let s = cx.default_global::<NotifyState>();
        s.seen = Some(version);
        if s.notified.as_ref().is_none_or(|(on, _)| *on != board) {
            let kept = if board.is_empty() { None } else { s.store.as_ref().map(read_kept).and_then(|mut k| k.remove(&board)) };
            s.notified = Some((board.clone(), kept.unwrap_or_default()));
        }
        let Some((_, notified)) = s.notified.as_mut() else { return };
        let before = notified.clone();
        let mut banners = notified.posts(&inbox, &needs, looking);
        banners.extend(notified.records(&records, looking.enabled));
        let after = notified.clone();
        if after != before && !board.is_empty()
            && let Some(store) = &s.store
        {
            let mut all = read_kept(store);
            all.insert(board, after);
            if let Ok(bytes) = serde_json::to_vec(&all) {
                store.write(&bytes);
            }
        }
        for b in banners {
            if s.mac {
                mac::post(&b);
            }
            s.posted.push(b);
        }
        let n = s.posted.len();
        if n > 100 {
            s.posted.drain(..n - 100);
        }
    }

    /// A banner clicked: Next in front at what it names (MessageBoardMacApp.swift's `didReceive`).
    pub fn open_banner(&mut self, open: Open, window: &mut Window, cx: &mut Context<Self>) {
        cx.activate(true);
        match open {
            Open::Post { thread, post, .. } if post.is_empty() => {
                self.show_thread(&thread, cx);
            }
            // a post in a side thread opens inside its thread's panel at it (open_link's `not_in_thread`)
            Open::Post { thread, post, .. } => {
                self.open_link(&format!("pointman://thread/{thread}?post={post}"), cx);
            }
            Open::Link(link) => {
                self.open_link(&link, cx);
            }
            Open::NeedsYou => self.open_side_panel(crate::sidebar::SidePanel::NeedsYou, window, cx),
        }
        cx.notify();
    }

    /// One of the Inbox's or Needs you's item rows clicked: its post, its record's link, or its thread.
    pub(super) fn open_row_item(&mut self, item: &RowItem, cx: &mut Context<Self>) {
        match item.open.clone() {
            Open::NeedsYou => {}
            Open::Post { thread, post, .. } if post.is_empty() => {
                self.show_thread(&thread, cx);
            }
            Open::Post { thread, post, .. } => {
                self.open_link(&format!("pointman://thread/{thread}?post={post}"), cx);
            }
            Open::Link(link) => {
                self.open_link(&link, cx);
            }
        }
    }
}

/// What a click on the banner `id` (its request's identifier) in `group` (its thread identifier) opens: a post's
/// (`message-12` in `thread-5`), a record's button's link as it was posted, else Needs you; None for one that isn't ours.
pub fn clicked(id: &str, group: &str) -> Option<Open> {
    if let Some(n) = id.strip_prefix("message-").filter(|n| n.parse::<u64>().is_ok()) {
        let post = format!("post_{n}");
        return Some(match group.strip_prefix("thread-").filter(|t| t.parse::<u64>().is_ok_and(|t| t > 0)) {
            Some(t) => Open::Post { thread: format!("thr_{t}"), post, side_of: None },
            // (no thread: the post's own link finds it)
            None => Open::Link(format!("pm:post:{post}")),
        });
    }
    if id.starts_with("need-") {
        return Some(mac::link_of(id).map_or(Open::NeedsYou, Open::Link));
    }
    None
}

#[cfg(target_os = "macos")]
mod mac {
    //! The Mac's own: UNUserNotificationCenter (asked once, banners posted, clicks taken) and the Dock tile's badge.

    use std::collections::HashMap;
    use std::sync::Mutex;

    use block2::RcBlock;
    use next_board::notify::{Banner, Open};
    use objc2::rc::Retained;
    use objc2::runtime::{Bool, NSObject, NSObjectProtocol, ProtocolObject};
    use objc2::{AllocAnyThread, MainThreadMarker, define_class, msg_send};
    use objc2_app_kit::NSApplication;
    use objc2_foundation::{NSBundle, NSError, NSString};
    use objc2_user_notifications::{
        UNAuthorizationOptions, UNMutableNotificationContent, UNNotification, UNNotificationPresentationOptions, UNNotificationRequest,
        UNNotificationResponse, UNNotificationSound, UNUserNotificationCenter, UNUserNotificationCenterDelegate,
    };

    /// clicks on banners, (identifier, thread identifier), for the window's next look
    static CLICKS: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());
    /// a record's banner's link, by its identifier, while this launch runs
    static LINKS: Mutex<Option<HashMap<String, String>>> = Mutex::new(None);

    define_class!(
        // SAFETY: NSObject has no subclassing requirements, and this has no Drop
        #[unsafe(super(NSObject))]
        #[name = "PointmanNextNotifications"]
        struct Delegate;

        unsafe impl NSObjectProtocol for Delegate {}

        unsafe impl UNUserNotificationCenterDelegate for Delegate {
            // in front too, a banner shows (Swift's `willPresent`: [.banner, .sound])
            #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
            fn will_present(
                &self,
                _center: &UNUserNotificationCenter,
                _notification: &UNNotification,
                done: &block2::DynBlock<dyn Fn(UNNotificationPresentationOptions)>,
            ) {
                done.call((UNNotificationPresentationOptions::Banner
                    | UNNotificationPresentationOptions::List
                    | UNNotificationPresentationOptions::Sound,));
            }

            #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
            fn did_receive(&self, _center: &UNUserNotificationCenter, response: &UNNotificationResponse, done: &block2::DynBlock<dyn Fn()>) {
                let request = response.notification().request();
                let id = request.identifier().to_string();
                let group = request.content().threadIdentifier().to_string();
                if let Ok(mut c) = CLICKS.lock() {
                    c.push((id, group));
                }
                done.call(());
            }
        }
    );

    impl Delegate {
        fn new() -> Retained<Self> {
            let this = Self::alloc().set_ivars(());
            // SAFETY: NSObject's init, on a class that adds nothing to it
            unsafe { msg_send![super(this), init] }
        }
    }

    /// This is Pointman Next itself, not a bare copy of its build (which has no bundle, and would throw at the first
    /// touch of UNUserNotificationCenter).
    fn ours() -> bool {
        NSBundle::mainBundle().bundleIdentifier().is_some_and(|id| id.to_string() == super::BUNDLE_ID)
    }

    /// Takes the clicks and asks once for permission, in Pointman Next itself; whether its banners are this app's to post.
    pub fn start() -> bool {
        if !ours() || MainThreadMarker::new().is_none() {
            return false;
        }
        let center = UNUserNotificationCenter::currentNotificationCenter();
        let delegate = Delegate::new();
        center.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        // the center holds its delegate weakly: this one lives as long as the app
        std::mem::forget(delegate);
        let asked = RcBlock::new(|_granted: Bool, _error: *mut NSError| {});
        center.requestAuthorizationWithOptions_completionHandler(
            UNAuthorizationOptions::Alert | UNAuthorizationOptions::Sound | UNAuthorizationOptions::Badge,
            &asked,
        );
        true
    }

    /// One banner up now (Notifier.check's and Notifier.records' request): one with the same identifier replaces it.
    pub fn post(b: &Banner) {
        let content = UNMutableNotificationContent::new();
        content.setTitle(&NSString::from_str(&b.title));
        content.setSubtitle(&NSString::from_str(&b.subtitle));
        content.setBody(&NSString::from_str(&b.body));
        content.setThreadIdentifier(&NSString::from_str(&b.group));
        content.setSound(Some(&UNNotificationSound::defaultSound()));
        if let Open::Link(link) = &b.open
            && let Ok(mut l) = LINKS.lock()
        {
            l.get_or_insert_with(HashMap::new).insert(b.id.clone(), link.clone());
        }
        let request = UNNotificationRequest::requestWithIdentifier_content_trigger(&NSString::from_str(&b.id), &content, None);
        UNUserNotificationCenter::currentNotificationCenter().addNotificationRequest_withCompletionHandler(&request, None);
    }

    /// The Dock tile's badge (Notifier.badge): the words, or none.
    pub fn badge(label: Option<&str>) {
        let Some(mtm) = MainThreadMarker::new() else { return };
        let tile = NSApplication::sharedApplication(mtm).dockTile();
        tile.setBadgeLabel(label.map(NSString::from_str).as_deref());
    }

    pub fn take_clicks() -> Vec<(String, String)> {
        CLICKS.lock().map(|mut c| std::mem::take(&mut *c)).unwrap_or_default()
    }

    /// a record's banner's link, posted in this launch
    pub fn link_of(id: &str) -> Option<String> {
        LINKS.lock().ok()?.as_ref()?.get(id).cloned()
    }
}

#[cfg(not(target_os = "macos"))]
mod mac {
    use next_board::notify::Banner;

    pub fn start() -> bool {
        false
    }
    pub fn post(_: &Banner) {}
    pub fn badge(_: Option<&str>) {}
    pub fn take_clicks() -> Vec<(String, String)> {
        vec![]
    }
    pub fn link_of(_: &str) -> Option<String> {
        None
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use gpui::{Entity, TestAppContext, VisualTestContext};
    use next_board::notify::{Item, Open, Record, RecordState, Why};
    use next_board::{Board, Channel, Connection, Counts, FixtureBoard, Group, Pane, Post, Project, SharedBoard, Task, Thread};
    use next_theme::settings::Settings;

    use super::super::Root;
    use super::super::list_panels::Which;
    use super::{NotifyState, clicked, item_rows};
    use crate::kept::Store;

    /// The fixture, with an inbox, records and a count of its own, which a test changes as core would.
    struct Stub {
        inner: FixtureBoard,
        inbox: Option<Vec<Item>>,
        records: Option<Vec<Record>>,
        unread: u32,
        version: u64,
        board: String,
    }

    impl Stub {
        fn changed(&mut self) {
            self.version += 1;
        }
    }

    impl Board for Stub {
        fn me(&self) -> String {
            "james".into()
        }
        fn counts(&self) -> Counts {
            Counts { inbox_unread: self.unread, ..Default::default() }
        }
        fn projects(&self) -> Vec<Project> {
            self.inner.projects()
        }
        fn channels(&self) -> Vec<Channel> {
            self.inner.channels()
        }
        fn groups(&self) -> Vec<Group> {
            self.inner.groups()
        }
        fn threads(&self, channel: &str) -> Vec<Thread> {
            self.inner.threads(channel)
        }
        fn inbox(&self) -> Vec<Thread> {
            self.inner.inbox()
        }
        fn needs_you(&self) -> Vec<Thread> {
            self.inner.needs_you()
        }
        fn tasks(&self, project: &str) -> Vec<Task> {
            self.inner.tasks(project)
        }
        fn panes(&self) -> Vec<Pane> {
            self.inner.panes()
        }
        fn posts(&self, thread: &str) -> Vec<Post> {
            self.inner.posts(thread)
        }
        fn reply(&mut self, thread: &str, text: &str) -> Option<Post> {
            self.inner.reply(thread, text)
        }
        fn read(&mut self, thread: &str) {
            self.inner.read(thread)
        }
        fn version(&self) -> u64 {
            self.version
        }
        fn connection(&self) -> Connection {
            Connection { board: self.board.clone(), ..Default::default() }
        }
        fn inbox_items(&self) -> Option<Vec<Item>> {
            self.inbox.clone()
        }
        fn need_records(&self) -> Option<Vec<Record>> {
            self.records.clone()
        }
    }

    fn mention(n: u64, thread: &str, author: &str) -> Item {
        Item {
            post: format!("post_{n}"),
            thread: thread.into(),
            thread_title: "Planning".into(),
            author: author.into(),
            author_name: author.to_uppercase(),
            words: format!("look at {n}"),
            unread: true,
            alert: true,
            why: Why::Mention,
            ..Default::default()
        }
    }

    fn stub(inbox: Option<Vec<Item>>, records: Option<Vec<Record>>) -> Rc<RefCell<Stub>> {
        Rc::new(RefCell::new(Stub { inner: FixtureBoard::new(), inbox, records, unread: 0, version: 1, board: String::new() }))
    }

    fn window(cx: &mut TestAppContext, board: SharedBoard, settings: Settings) -> (Entity<Root>, &mut VisualTestContext) {
        cx.update(|cx| next_theme::install(cx, "day"));
        cx.add_window_view(|window, cx| Root::new(board, settings, window, cx))
    }

    fn look(root: &Entity<Root>, cx: &mut VisualTestContext) {
        cx.update(|window, cx| root.update(cx, |r, cx| r.sync_notify(window, cx)));
    }

    fn posted(cx: &mut VisualTestContext) -> Vec<String> {
        cx.update(|_, cx| cx.default_global::<NotifyState>().posted.iter().map(|b| b.id.clone()).collect())
    }

    fn badges(cx: &mut VisualTestContext) -> Vec<Option<String>> {
        cx.update(|_, cx| cx.default_global::<NotifyState>().badges.clone())
    }

    /// A launch only remembers the inbox; a mention that comes after puts up its banner, once; none for one of your
    /// own, nor for the thread on screen while the window's in front, nor while Settings' switch is off.
    #[gpui::test]
    fn a_new_mention_banners_once_and_a_launch_replays_nothing(cx: &mut TestAppContext) {
        let s = stub(Some(vec![mention(10, "thr_1", "velocity")]), Some(vec![]));
        let (root, cx) = window(cx, s.clone(), Settings::default());
        look(&root, cx);
        assert!(posted(cx).is_empty(), "the first look only remembers");
        {
            let mut b = s.borrow_mut();
            let inbox = b.inbox.as_mut().unwrap();
            inbox.insert(0, mention(11, "thr_1", "velocity"));
            inbox.insert(0, mention(12, "thr_1", "james"));
            b.changed();
        }
        look(&root, cx);
        look(&root, cx);
        assert_eq!(posted(cx), ["message-11"], "the new one, once; not James's own");
        // switched off: nothing, and nothing later for what came meanwhile
        root.update(cx, |r, _| r.settings.notifications = false);
        s.borrow_mut().inbox.as_mut().unwrap().insert(0, mention(13, "thr_1", "velocity"));
        s.borrow_mut().changed();
        look(&root, cx);
        root.update(cx, |r, _| r.settings.notifications = true);
        s.borrow_mut().changed();
        look(&root, cx);
        assert_eq!(posted(cx), ["message-11"]);
    }

    /// The thread on screen gets no banner while the window's the key one.
    #[gpui::test]
    fn none_for_the_open_thread_in_front(cx: &mut TestAppContext) {
        let s = stub(Some(vec![]), Some(vec![]));
        let (root, cx) = window(cx, s.clone(), Settings::default());
        cx.update(|window, _| window.activate_window());
        root.update(cx, |r, cx| {
            r.show_thread("thr_17421", cx);
        });
        look(&root, cx);
        let open = root.read_with(cx, |r, _| r.current_thread()).expect("a thread on screen");
        s.borrow_mut().inbox = Some(vec![mention(20, &open, "velocity"), mention(21, "thr_99", "velocity")]);
        s.borrow_mut().changed();
        // the first look saw an empty inbox, so it remembered nothing yet: this one only remembers
        look(&root, cx);
        s.borrow_mut().inbox.as_mut().unwrap().splice(0..0, [mention(23, "thr_99", "velocity"), mention(22, &open, "velocity")]);
        s.borrow_mut().changed();
        look(&root, cx);
        let active = cx.update(|window, _| window.is_window_active());
        assert_eq!(posted(cx), if active { vec!["message-23"] } else { vec!["message-22", "message-23"] });
    }

    /// The first look waits for both lists, so records core hasn't read yet aren't announced later as new.
    #[gpui::test]
    fn the_first_look_waits_for_the_records(cx: &mut TestAppContext) {
        let failed = Record { id: "mac-m4/builds/next".into(), state: RecordState::Error, alert: true, version: 1, ..Default::default() };
        let s = stub(Some(vec![mention(5, "thr_1", "velocity")]), None);
        let (root, cx) = window(cx, s.clone(), Settings::default());
        look(&root, cx);
        s.borrow_mut().records = Some(vec![failed.clone()]);
        s.borrow_mut().changed();
        look(&root, cx);
        assert!(posted(cx).is_empty(), "both read at once: remembered, not announced");
        let again = Record { id: "studio/render".into(), state: RecordState::Error, alert: true, version: 1, ..Default::default() };
        s.borrow_mut().records = Some(vec![again, failed]);
        s.borrow_mut().changed();
        look(&root, cx);
        assert_eq!(posted(cx), ["need-studio/render-1"]);
    }

    /// The Dock's badge is the sidebar's Inbox count, set as it changes, gone at 0.
    #[gpui::test]
    fn the_badge_follows_the_inbox_count(cx: &mut TestAppContext) {
        let s = stub(None, None);
        s.borrow_mut().unread = 3;
        let (root, cx) = window(cx, s.clone(), Settings::default());
        look(&root, cx);
        look(&root, cx);
        s.borrow_mut().unread = 0;
        look(&root, cx);
        s.borrow_mut().unread = 12;
        look(&root, cx);
        assert_eq!(badges(cx), [Some("3".into()), None, Some("12".into())]);
    }

    /// What's announced is kept per board between launches: a relaunch announces nothing again, and the fixture
    /// (no board) keeps nothing.
    #[gpui::test]
    fn what_was_announced_is_kept_per_board(cx: &mut TestAppContext) {
        let dir = std::env::temp_dir().join(format!("next-notify-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let file = dir.join("notify.json");
        let _ = std::fs::remove_file(&file);
        let s = stub(Some(vec![mention(30, "thr_1", "velocity")]), Some(vec![]));
        s.borrow_mut().board = "https://pointman.ai".into();
        let (root, cx) = window(cx, s.clone(), Settings::default());
        cx.update(|_, cx| cx.default_global::<NotifyState>().store = Some(Store::File(file.clone())));
        look(&root, cx);
        let kept: serde_json::Value = serde_json::from_slice(&std::fs::read(&file).expect("kept")).unwrap();
        assert_eq!(kept["https://pointman.ai"]["since"], 30);
        // a new launch on the same board: the mention that came meanwhile banners, the old one doesn't
        cx.update(|_, cx| {
            let n = cx.default_global::<NotifyState>();
            (n.notified, n.seen) = (None, None);
        });
        s.borrow_mut().inbox.as_mut().unwrap().insert(0, mention(31, "thr_1", "velocity"));
        s.borrow_mut().changed();
        look(&root, cx);
        assert_eq!(posted(cx), ["message-31"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_click_opens_what_its_banner_named() {
        assert_eq!(clicked("message-12", "thread-5"), Some(Open::Post { thread: "thr_5".into(), post: "post_12".into(), side_of: None }));
        assert_eq!(clicked("message-12", ""), Some(Open::Link("pm:post:post_12".into())), "no thread: the post's link finds it");
        assert_eq!(clicked("need-mac-m4/builds/next-1", "needs"), Some(Open::NeedsYou), "a record with no link kept: Needs you");
        assert_eq!(clicked("message-x", "thread-5"), None);
        assert_eq!(clicked("something-else", ""), None, "not ours");
    }

    /// A click on a mention's banner opens its thread at the post.
    #[gpui::test]
    fn clicking_a_banner_opens_its_post(cx: &mut TestAppContext) {
        let board = next_board::fixture();
        let (root, cx) = window(cx, board.clone(), Settings::default());
        let post = board.borrow().posts("thr_17421").last().map(|p| p.id.clone()).expect("the fixture's Updates has posts");
        let open = Open::Post { thread: "thr_17421".into(), post, side_of: None };
        cx.update(|window, cx| root.update(cx, |r, cx| r.open_banner(open, window, cx)));
        assert_eq!(root.read_with(cx, |r, _| r.current_thread()).as_deref(), Some("thr_17421"));
    }

    /// The Inbox and Needs you, a row per item: Asked of you first, then the inbox's, each saying why it's there; Needs
    /// you's records and posts newest first; a click on a row opens its post.
    #[gpui::test]
    fn the_panels_have_a_row_per_item_saying_why(cx: &mut TestAppContext) {
        let board = next_board::fixture();
        let inbox = item_rows(&*board.borrow(), Which::Inbox).expect("the fixture has core's items");
        let said: Vec<(&str, String, &str)> = inbox.iter().map(|r| (r.why, r.kind(), r.symbol())).collect();
        assert_eq!(
            said,
            [
                ("question", "Question".to_string(), "questionmark.bubble.fill"),
                ("dm", "Direct message".to_string(), "bubble.left.fill"),
                ("mention", "Mentioned you in #pm-velocity".to_string(), "at"),
                ("reply", "Replied to you in #pm-velocity".to_string(), "arrowshape.turn.up.left.fill"),
                ("side", "Side thread you follow in #random".to_string(), "bubble.left.and.bubble.right.fill"),
            ]
        );
        let keys: Vec<&str> = inbox.iter().map(|r| r.key()).collect();
        assert!(keys.iter().all(|k| k.starts_with("post_")), "each row is its post: {keys:?}");
        assert_eq!(keys.len(), keys.iter().collect::<std::collections::HashSet<_>>().len(), "no two rows alike: {keys:?}");
        let needs = item_rows(&*board.borrow(), Which::NeedsYou).unwrap();
        let said: Vec<(&str, String)> = needs.iter().map(|r| (r.why, r.kind())).collect();
        assert_eq!(
            said,
            [("record", "Blocked · waiting for permission".to_string()), ("record", "Error".to_string()), ("decision", "Decision".to_string())]
        );
        assert_eq!(needs[0].words, "@vel29-term2 · mac-m4 · claude-code", "where it is and who said it");
        assert_eq!(needs[0].item.as_ref().unwrap().open, Open::Link("pointman://terminal/term_42".into()), "a record opens its button");
        // the window's panels draw them, and a click on the reply's row opens it at its post (Updates: the fixture's
        // short threads share their posts' ids, so a post names one thread only in the longer ones)
        let (root, cx) = window(cx, board.clone(), Settings::default());
        let rows = root.read_with(cx, |r, _| r.panel_rows(Which::Inbox));
        assert_eq!(rows.len(), 5, "reading a thread doesn't take its items off: core's inbox keeps them");
        let reply = rows.iter().find(|r| r.why == "reply").unwrap().item.clone().unwrap();
        root.update(cx, |r, cx| r.open_row_item(&reply, cx));
        assert_eq!(root.read_with(cx, |r, _| r.current_thread()).as_deref(), Some("thr_17421"));
    }

    /// A board with no items (from before them) keeps the panels' thread rows.
    #[gpui::test]
    fn a_board_without_items_keeps_thread_rows(cx: &mut TestAppContext) {
        let s = stub(None, None);
        let (root, cx) = window(cx, s.clone(), Settings::default());
        let rows = root.read_with(cx, |r, _| r.panel_rows(Which::Inbox));
        assert!(!rows.is_empty() && rows.iter().all(|r| r.item.is_none() && r.key().starts_with("thr_")));
    }
}
