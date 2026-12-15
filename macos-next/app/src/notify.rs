//! Banners, the Dock's badge, and the Inbox's and Needs you's rows item by item (VEL-82, VEL-68), as the Mac app has
//! them (macos/MessageBoardMac/App/Notifier.swift, MessageBoardMacApp.swift's AppDelegate, ThreadListView.swift's
//! InboxListView and NeedsYouListView). What banners and when is next_board::notify's; this posts them through the
//! Mac's UNUserNotificationCenter, opens what a click on one names, keeps the badge, and makes the panels' rows.
//!
//! - **Permission** is asked once at launch (`start`), and only by Pointman Next itself (its bundle id): a copy built
//!   from these sources and run bare (a test, keys-smoke, a still) has no bundle, and asking from one would put the
//!   system's prompt on the screen of whoever's working, as Swift's `requestPermission` says.
//! - **Banners** go up while the app runs, on the window's twice-a-second look (`sync_notify`), in front or not, unless
//!   Settings › General's Notify me about leaves them out (`notifications`, MB-1122). None for the thread on screen
//!   while Next is in front, nor for your own posts.
//! - **A click** brings Next forward at that post (in its side thread when it's in one), a record's button's link, or
//!   Needs you. A Needs you post's banner has Mark Complete and Dismiss under its Options (MB-616): either takes the
//!   post off Needs you (`Board::clear_needs_you`, ClearNeedsYou) without opening anything.
//! - **The Dock's badge** is the Inbox's count, the sidebar's (`Counts::inbox_unread`), gone at 0.
//! - What's been announced is kept between launches per board (`kept::Store`: the app's UserDefaults, or `notify.json`
//!   beside a launch's own settings file), so a relaunch doesn't announce again; the fixture's is kept nowhere.
//!
//! A child module of root.rs, so it reaches the window's own fields.

use std::collections::{BTreeMap, HashMap};

use gpui::{AnyElement, Context, Global, IntoElement, SharedString, Window, div, prelude::*, px, relative};
use next_board::notify::{self as core, Banner, Item, Looking, Notified, Open, Record, Why};
use next_theme::tokens::{Fill, Radius, Space, TypeStyle, Typed, alpha, pt};
use next_theme::{Palette, icon};

use super::Root;
use super::list_panels::{PanelRow, Which};
use crate::kept::Store;

/// Pointman Next's own bundle id: only it asks for permission and posts banners
pub const BUNDLE_ID: &str = "ai.aurelio.pointman.next";
/// a Needs you post's banners' category, with Mark Complete and Dismiss (NeedsBanner.postCategory), and those two
/// actions' identifiers (NeedsBanner.action)
pub const NEEDS_POST: &str = "needs-post";
pub const COMPLETE: &str = "needs-complete";
pub const DISMISS: &str = "needs-dismissed";

/// What a banner's click or one of its actions asks for.
#[derive(Clone, Debug, PartialEq)]
pub enum Clicked {
    /// Next in front at what it names
    Open(Open),
    /// its post off Needs you, complete or dismissed, nothing opened
    Clear { post: String, dismissed: bool },
    /// VEL-105: Needs you with this row picked: an approval (`apr_12`) or a waiting device (`device:dev_13`)
    Pick(String),
}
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
    /// its first line: "Mentioned you", "Question", "Blocked · waiting for permission"
    pub label: String,
    pub symbol: &'static str,
    /// red (needs you), orange (asked of you) or the accent
    pub tone: core::Tone,
    /// a record's own parts; None: a post's row
    pub record: Option<RecordBits>,
}

/// What a record's row draws besides a post's (NeedsYouRow's record): its bar, where it is, its button.
#[derive(Clone, Debug, PartialEq)]
pub struct RecordBits {
    /// 0 to 100, when it's known
    pub progress: Option<i32>,
    /// its button's label: the row's click opens it too
    pub button: Option<String>,
    /// the agent it's about (a handle), the machine it's on, the program that said it
    pub agent: Option<String>,
    pub machine: Option<String>,
    pub app: Option<String>,
    /// done (or an agent's call): green, else red
    pub calm: bool,
    /// its state's mark, an SF Symbol's name
    pub symbol: &'static str,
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
            place: if i.dm { "DM".into() } else { String::new() },
            at: i.at,
            unread: i.unread,
            handle: i.author.clone(),
            name: if i.author_name.is_empty() { "Someone".into() } else { i.author_name.clone() },
            agent: i.agent,
            words: super::list::flatten(&i.words),
            item: Some(RowItem {
                id: i.post.clone(),
                open: Open::Post { thread: i.thread.clone(), post: i.post.clone(), in_thread: i.in_thread.clone() },
                label: i.kind(),
                symbol: i.why.symbol(),
                tone: i.why.tone(),
                record: None,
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
            // (where it is shows after its state, as Needs you's rows put a place)
            words: r.msg.clone().unwrap_or_default(),
            item: Some(RowItem {
                id: format!("record:{}", r.id),
                open: match (&r.button, &r.thread) {
                    (Some((_, link)), _) => Open::Link(link.clone()),
                    (None, Some(thread)) => Open::Post { thread: thread.clone(), post: r.post.clone().unwrap_or_default(), in_thread: None },
                    (None, None) => Open::NeedsYou,
                },
                label: r.header(),
                symbol: r.symbol(),
                tone: if r.state == core::RecordState::Done || r.call().is_some() { core::Tone::New } else { core::Tone::NeedsYou },
                record: Some(RecordBits {
                    progress: r.progress,
                    button: r.button.as_ref().map(|(label, _)| label.clone()),
                    agent: r.agent(),
                    machine: r.machine(),
                    app: r.app.clone(),
                    calm: r.state == core::RecordState::Done || r.call().is_some(),
                    symbol: r.symbol(),
                }),
            }),
        }
    }
}

/// a row's face's size, as the panels' rows have it (list_panels' FACE)
const MARK: f32 = 28.;

impl PanelRow {
    /// A record's own parts, when it's a record's row.
    pub fn record(&self) -> Option<&RecordBits> {
        self.item.as_ref()?.record.as_ref()
    }

    /// Drawn lit, in red, in `which`'s panel: Needs you's posts (NeedsYouRow's `themedRow(lit: true)`,
    /// ThreadListView.swift:999). Its records are plain rows (:1003), their state's mark saying what they are.
    pub fn lit_in(&self, which: Which) -> bool {
        which == Which::NeedsYou && self.record().is_none()
    }

    /// With the line under it, between it and the next row: the Inbox's rows, and Needs you's records (a lit post is
    /// a card of its own).
    pub fn lined_in(&self, which: Which) -> bool {
        which == Which::Inbox || self.record().is_some()
    }

    /// Its mark's colour: Needs you's red, Asked of you's orange, a done record's green, else the accent.
    pub fn tint(&self, p: &Palette) -> gpui::Rgba {
        match (self.item.as_ref().map(|i| i.tone), self.record()) {
            (_, Some(r)) if r.calm => p.done,
            (Some(core::Tone::NeedsYou), _) => p.alert,
            (Some(core::Tone::Asked), _) => p.warm,
            (Some(core::Tone::New), _) => p.accent,
            (None, _) => p.accent,
        }
    }
}

/// A record's face with no agent to show (NeedsYouRow's mark): its state's mark in a circle of its colour.
pub fn record_mark(row: &PanelRow, p: &Palette) -> Option<AnyElement> {
    let r = row.record().filter(|r| r.agent.is_none())?;
    let tint = row.tint(p);
    Some(
        div()
            .flex_none()
            .size(pt(MARK))
            .rounded_full()
            .bg(alpha(tint, Fill::CHIP))
            .flex()
            .items_center()
            .justify_center()
            .child(icon(r.symbol).size(MARK * 0.45).color(tint))
            .into_any_element(),
    )
}

impl Root {
    /// A record row's lines under its name (NeedsYouRow's record): what it says, its bar when its progress is known,
    /// then where it is (the agent, the machine with whether it's online, the program) with its button on the right.
    /// None for a post's row.
    pub(super) fn record_lines(&self, key: &str, row: &PanelRow, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let r = row.record()?.clone();
        let item = row.item.clone()?;
        let online = r.machine.as_ref().map(|m| {
            self.board.borrow().nodes().iter().any(|n| n.online && (n.name == *m || n.machine.as_option().is_some_and(|x| x.name == *m)))
        });
        let said = (!row.words.is_empty())
            .then(|| div().line_clamp(2).typed(TypeStyle::Subheadline, p).text_color(p.dim).child(row.words.clone()));
        let bar = r.progress.map(|pct| {
            div()
                .flex()
                .items_center()
                .gap(pt(Space::S))
                .child(
                    div().flex_1().h(px(4.)).rounded_full().bg(alpha(p.text, 0.12)).child(
                        div().h_full().w(relative(pct as f32 / 100.)).rounded_full().bg(p.accent),
                    ),
                )
                .child(div().flex_none().mono(TypeStyle::Caption).text_color(p.dim).child(format!("{pct}%")))
        });
        let sep = || div().flex_none().child("·");
        let mut place = div()
            .flex()
            .items_center()
            .gap(pt(Space::XS))
            .min_w_0()
            .typed(TypeStyle::Caption, p)
            .text_color(p.dim)
            .child(icon(if r.machine.is_some() { "desktopcomputer" } else { "person.crop.circle" }).size(TypeStyle::Caption2.size()).color(p.dim));
        if let Some(a) = &r.agent {
            place = place.child(div().flex_none().child(format!("@{a}")));
        }
        if let (Some(m), Some(on)) = (&r.machine, online) {
            if r.agent.is_some() {
                place = place.child(sep());
            }
            let tone = if on { p.done } else { p.dim };
            let id = item.id.clone();
            place = place.child(
                div()
                    .debug_selector(move || format!("record-{id}-chip"))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(pt(Space::XXS + 1.))
                    .px(pt(Space::XS + 1.))
                    .rounded(pt(Radius::CHIP))
                    .bg(alpha(tone, Fill::CHIP))
                    .text_color(tone)
                    .child(icon("desktopcomputer").size(TypeStyle::Caption2.size()).color(tone))
                    .child(format!("{m} {}", if on { "online" } else { "offline" })),
            );
        }
        if let Some(app) = &r.app {
            if r.agent.is_some() || r.machine.is_some() {
                place = place.child(sep());
            }
            place = place.child(div().min_w_0().truncate().child(app.clone()));
        }
        let button = r.button.clone().map(|label| {
            let symbol = if matches!(&item.open, Open::Link(l) if l.contains("terminal")) { "apple.terminal" } else { "arrow.up.right.square" };
            let open = item.clone();
            let id = item.id.clone();
            div()
                .id(SharedString::from(format!("{key}-row-{}-button", item.id)))
                .debug_selector(move || format!("record-{id}-button"))
                .flex_none()
                .flex()
                .items_center()
                .gap(pt(Space::XS))
                .px(pt(Space::S))
                .py(px(2.))
                .rounded(pt(Radius::CHIP))
                .border_1()
                .border_color(alpha(p.text, 0.2))
                .bg(p.surface)
                .typed(TypeStyle::Caption, p)
                .text_color(p.text)
                .cursor_pointer()
                .child(icon(symbol).size(TypeStyle::Caption2.size()).color(p.text))
                .child(label)
                .on_click(cx.listener(move |r, _, _, cx| {
                    cx.stop_propagation();
                    r.open_row_item(&open, cx);
                    cx.notify();
                }))
        });
        // where it is, and its button whole beside it at the right; under it, at the start, when the two don't fit side by
        // side (NeedsYou.swift:169's ViewThatFits), so a narrow panel's button is never over the machine chip. The
        // place grows and shrinks from its own width (not flex_1's none), which is what decides when the button wraps.
        let id = item.id.clone();
        let foot = div()
            .debug_selector(move || format!("record-{id}-foot"))
            .flex()
            .flex_wrap()
            .items_center()
            .gap(pt(Space::S))
            .child(div().flex_grow().flex_shrink().min_w_0().child(place))
            .children(button);
        Some(div().flex().flex_col().gap(pt(Space::XS)).children(said).children(bar).child(foot).into_any_element())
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

/// The sidebar's Needs you count (AppModel.countNeedsYou, AppModel.swift:1425): a row's worth each, its posts and its
/// records, as the panel shows them (a post marked complete or dismissed here is off both). A board from before core's
/// items counts its threads. The approvals waiting on you count too, as Swift's `approvalsWaiting` (VEL-105).
pub fn needs_badge(b: &dyn next_board::Board) -> u32 {
    let approvals = b.approvals_waiting() as u32;
    match b.inbox_items() {
        Some(_) => (b.needs_items().len() + b.need_records().map_or(0, |r| r.len())) as u32 + approvals,
        None => b.counts().needs_you + approvals,
    }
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
    /// MB-1122: when macOS was last asked whether it shows them (`core::MAC_OFF`)
    asked_mac: Option<std::time::Instant>,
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
        for (id, group, action) in mac::take_clicks() {
            if let Some(c) = clicked(&id, &group, &action) {
                self.banner_clicked(c, window, cx);
            }
        }
        let version = self.board.borrow().version();
        let unread = self.board.borrow().counts().inbox_unread;
        let badge = core::badge_label(unread);
        let s = cx.default_global::<NotifyState>();
        // MB-1122: System Settings can turn them off at any time; Settings › General says so
        if s.mac && s.asked_mac.is_none_or(|t| t.elapsed().as_secs() >= 5) {
            s.asked_mac = Some(std::time::Instant::now());
            mac::ask_shown();
        }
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
        let needs: HashMap<String, core::Why> = b.needs_items().into_iter().map(|i| (i.post, i.why)).collect();
        let me = b.me();
        // VEL-105: the approvals and waiting devices, each announced once (approval_cards.rs)
        let asks = super::approval_cards::banners(&*b);
        drop(b);
        let open = self.current_thread();
        let looking = Looking {
            me: &me,
            open_thread: open.as_deref(),
            active: window.is_window_active(),
            level: core::Level::of(&self.settings.notifications),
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
        banners.extend(notified.records(&records, looking.level));
        banners.extend(notified.asks(&asks, looking.level != core::Level::Off));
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

    /// A banner clicked, or one of its actions picked (MessageBoardMacApp.swift's `didReceive`).
    pub fn banner_clicked(&mut self, c: Clicked, window: &mut Window, cx: &mut Context<Self>) {
        match c {
            Clicked::Open(open) => self.open_banner(open, window, cx),
            // done here, without opening anything; one that can't be sent says why on the status line
            Clicked::Clear { post, dismissed } => {
                if let Err(why) = self.board.borrow_mut().clear_needs_you(&post, dismissed) {
                    self.status = why;
                }
                cx.notify();
            }
            // Needs you in front, its card picked, where ↩ and ⌫ go (Swift opens it in a sheet)
            Clicked::Pick(row) => {
                self.open_banner(Open::NeedsYou, window, cx);
                if let Some(k) = self.panels.focused_key() {
                    self.list_panels.entry(k).or_default().picked = Some(row);
                }
                cx.notify();
            }
        }
    }

    /// A banner clicked: Next in front at what it names.
    pub fn open_banner(&mut self, open: Open, window: &mut Window, cx: &mut Context<Self>) {
        cx.activate(true);
        match open {
            Open::Post { thread, post, .. } if post.is_empty() => {
                self.show_thread(&thread, cx);
            }
            // a reply opens in its thread, inside its channel's panel
            Open::Post { thread, post, in_thread } => {
                self.open_link(&crate::links::post(&thread, &post, in_thread.as_deref()), cx);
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
            Open::Post { thread, post, in_thread } => {
                self.open_link(&crate::links::post(&thread, &post, in_thread.as_deref()), cx);
            }
            Open::Link(link) => {
                self.open_link(&link, cx);
            }
        }
    }
}

/// What a click on the banner `id` (its request's identifier) in `group` (its thread identifier) asks for, `action`
/// its action's identifier: a post's opens it (`message-12` in `thread-5`), or with Mark Complete or Dismiss takes it off
/// Needs you; a record's opens its button's link as it was posted, else Needs you. None for one that isn't ours.
pub fn clicked(id: &str, group: &str, action: &str) -> Option<Clicked> {
    if let Some(n) = id.strip_prefix("message-").filter(|n| n.parse::<u64>().is_ok()) {
        let post = format!("post_{n}");
        if action == COMPLETE || action == DISMISS {
            return Some(Clicked::Clear { post, dismissed: action == DISMISS });
        }
        return Some(Clicked::Open(match group.strip_prefix("thread-").filter(|t| t.parse::<u64>().is_ok_and(|t| t > 0)) {
            Some(t) => Open::Post { thread: format!("ch_{t}"), post, in_thread: None },
            // (no thread: the post's own link finds it)
            None => Open::Link(format!("pm:post:{post}")),
        }));
    }
    if id.starts_with("need-") {
        return Some(Clicked::Open(mac::link_of(id).map_or(Open::NeedsYou, Open::Link)));
    }
    // VEL-105: an approval's or a waiting device's (approval_cards.rs)
    if let Some(a) = id.strip_prefix("approval-").filter(|a| a.starts_with("apr_")) {
        return Some(Clicked::Pick(a.to_string()));
    }
    if let Some(d) = id.strip_prefix("device-").filter(|d| d.starts_with("dev_")) {
        return Some(Clicked::Pick(format!("{}{d}", super::approval_cards::DEVICE)));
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
    use objc2_foundation::{NSArray, NSSet};
    use objc2_user_notifications::{
        UNAlertStyle, UNAuthorizationOptions, UNAuthorizationStatus, UNNotificationSettings, UNMutableNotificationContent, UNNotification, UNNotificationAction, UNNotificationActionOptions,
        UNNotificationCategory, UNNotificationCategoryOptions, UNNotificationPresentationOptions, UNNotificationRequest,
        UNNotificationResponse, UNNotificationSound, UNUserNotificationCenter, UNUserNotificationCenterDelegate,
    };

    /// clicks on banners, (identifier, thread identifier, action identifier), for the window's next look
    static CLICKS: Mutex<Vec<(String, String, String)>> = Mutex::new(Vec::new());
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
                let action = response.actionIdentifier().to_string();
                if let Ok(mut c) = CLICKS.lock() {
                    c.push((id, group, action));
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
        // Mark Complete and Dismiss under a Needs you post's banner's Options (MB-616)
        let act = |id: &str, title: &str| {
            UNNotificationAction::actionWithIdentifier_title_options(
                &NSString::from_str(id),
                &NSString::from_str(title),
                UNNotificationActionOptions::AuthenticationRequired,
            )
        };
        let actions = NSArray::from_retained_slice(&[act(super::COMPLETE, "Mark Complete"), act(super::DISMISS, "Dismiss")]);
        let post = UNNotificationCategory::categoryWithIdentifier_actions_intentIdentifiers_options(
            &NSString::from_str(super::NEEDS_POST),
            &actions,
            &NSArray::new(),
            UNNotificationCategoryOptions::empty(),
        );
        center.setNotificationCategories(&NSSet::from_retained_slice(&[post]));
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
        if b.needs {
            content.setCategoryIdentifier(&NSString::from_str(super::NEEDS_POST));
        }
        if let Open::Link(link) = &b.open
            && let Ok(mut l) = LINKS.lock()
        {
            l.get_or_insert_with(HashMap::new).insert(b.id.clone(), link.clone());
        }
        let request = UNNotificationRequest::requestWithIdentifier_content_trigger(&NSString::from_str(&b.id), &content, None);
        UNUserNotificationCenter::currentNotificationCenter().addNotificationRequest_withCompletionHandler(&request, None);
    }

    /// MB-1122: whether macOS shows them (allowed, and a style other than None), into `MAC_OFF` once it answers.
    pub fn ask_shown() {
        let got = RcBlock::new(|s: std::ptr::NonNull<UNNotificationSettings>| {
            // SAFETY: the center's settings, alive for the block's call
            let s = unsafe { s.as_ref() };
            let off = s.authorizationStatus() == UNAuthorizationStatus::Denied || s.alertStyle() == UNAlertStyle::None;
            next_board::notify::MAC_OFF.store(off, std::sync::atomic::Ordering::Relaxed);
        });
        UNUserNotificationCenter::currentNotificationCenter().getNotificationSettingsWithCompletionHandler(&got);
    }

    /// The Dock tile's badge (Notifier.badge): the words, or none.
    pub fn badge(label: Option<&str>) {
        let Some(mtm) = MainThreadMarker::new() else { return };
        let tile = NSApplication::sharedApplication(mtm).dockTile();
        tile.setBadgeLabel(label.map(NSString::from_str).as_deref());
    }

    pub fn take_clicks() -> Vec<(String, String, String)> {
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
    pub fn ask_shown() {}
    pub fn badge(_: Option<&str>) {}
    pub fn take_clicks() -> Vec<(String, String, String)> {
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
    use super::{Clicked, NotifyState, clicked, item_rows, needs_badge};
    use crate::kept::Store;

    /// The fixture, with an inbox, records and a count of its own, which a test changes as core would.
    struct Stub {
        inner: FixtureBoard,
        inbox: Option<Vec<Item>>,
        records: Option<Vec<Record>>,
        unread: u32,
        version: u64,
        board: String,
        /// what's been taken off Needs you: (post, dismissed)
        cleared: Vec<(String, bool)>,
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
        fn clear_needs_you(&mut self, post: &str, dismissed: bool) -> Result<(), String> {
            self.cleared.push((post.to_string(), dismissed));
            Ok(())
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
        Rc::new(RefCell::new(Stub { inner: FixtureBoard::new(), inbox, records, unread: 0, version: 1, board: String::new(), cleared: vec![] }))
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
        let s = stub(Some(vec![mention(10, "ch_1", "velocity")]), Some(vec![]));
        let (root, cx) = window(cx, s.clone(), Settings::default());
        look(&root, cx);
        assert!(posted(cx).is_empty(), "the first look only remembers");
        {
            let mut b = s.borrow_mut();
            let inbox = b.inbox.as_mut().unwrap();
            inbox.insert(0, mention(11, "ch_1", "velocity"));
            inbox.insert(0, mention(12, "ch_1", "james"));
            b.changed();
        }
        look(&root, cx);
        look(&root, cx);
        assert_eq!(posted(cx), ["message-11"], "the new one, once; not James's own");
        // switched off: nothing, and nothing later for what came meanwhile
        root.update(cx, |r, _| r.settings.notifications = "off".into());
        s.borrow_mut().inbox.as_mut().unwrap().insert(0, mention(13, "ch_1", "velocity"));
        s.borrow_mut().changed();
        look(&root, cx);
        root.update(cx, |r, _| r.settings.notifications = "all".into());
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
            r.show_thread("ch_17421", cx);
        });
        look(&root, cx);
        let open = root.read_with(cx, |r, _| r.current_thread()).expect("a thread on screen");
        s.borrow_mut().inbox = Some(vec![mention(20, &open, "velocity"), mention(21, "ch_99", "velocity")]);
        s.borrow_mut().changed();
        // the first look saw an empty inbox, so it remembered nothing yet: this one only remembers
        look(&root, cx);
        s.borrow_mut().inbox.as_mut().unwrap().splice(0..0, [mention(23, "ch_99", "velocity"), mention(22, &open, "velocity")]);
        s.borrow_mut().changed();
        look(&root, cx);
        let active = cx.update(|window, _| window.is_window_active());
        assert_eq!(posted(cx), if active { vec!["message-23"] } else { vec!["message-22", "message-23"] });
    }

    /// The first look waits for both lists, so records core hasn't read yet aren't announced later as new.
    #[gpui::test]
    fn the_first_look_waits_for_the_records(cx: &mut TestAppContext) {
        let failed = Record { id: "mac-m4/builds/next".into(), state: RecordState::Error, alert: true, version: 1, ..Default::default() };
        let s = stub(Some(vec![mention(5, "ch_1", "velocity")]), None);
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
        let s = stub(Some(vec![mention(30, "ch_1", "velocity")]), Some(vec![]));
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
        s.borrow_mut().inbox.as_mut().unwrap().insert(0, mention(31, "ch_1", "velocity"));
        s.borrow_mut().changed();
        look(&root, cx);
        assert_eq!(posted(cx), ["message-31"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_click_opens_what_its_banner_named() {
        let open = |o: Open| Some(Clicked::Open(o));
        let tap = "com.apple.UNNotificationDefaultActionIdentifier";
        assert_eq!(clicked("message-12", "thread-5", tap), open(Open::Post { thread: "ch_5".into(), post: "post_12".into(), in_thread: None }));
        assert_eq!(clicked("message-12", "", tap), open(Open::Link("pm:post:post_12".into())), "no thread: the post's link finds it");
        assert_eq!(clicked("need-mac-m4/builds/next-1", "needs", tap), open(Open::NeedsYou), "a record with no link kept: Needs you");
        assert_eq!(clicked("message-x", "thread-5", tap), None);
        assert_eq!(clicked("something-else", "", tap), None, "not ours");
        // Mark Complete and Dismiss under its Options
        assert_eq!(clicked("message-12", "thread-5", super::COMPLETE), Some(Clicked::Clear { post: "post_12".into(), dismissed: false }));
        assert_eq!(clicked("message-12", "thread-5", super::DISMISS), Some(Clicked::Clear { post: "post_12".into(), dismissed: true }));
    }

    /// Mark Complete or Dismiss on a Needs you banner takes its post off, and opens nothing.
    #[gpui::test]
    fn a_banners_mark_complete_and_dismiss_take_it_off_needs_you(cx: &mut TestAppContext) {
        let s = stub(Some(vec![]), Some(vec![]));
        let (root, cx) = window(cx, s.clone(), Settings::default());
        root.update(cx, |r, cx| {
            r.show_thread("ch_17421", cx);
        });
        cx.update(|window, cx| {
            root.update(cx, |r, cx| {
                r.banner_clicked(Clicked::Clear { post: "post_7".into(), dismissed: false }, window, cx);
                r.banner_clicked(Clicked::Clear { post: "post_8".into(), dismissed: true }, window, cx);
            })
        });
        assert_eq!(s.borrow().cleared, [("post_7".to_string(), false), ("post_8".to_string(), true)]);
        assert_eq!(root.read_with(cx, |r, _| r.current_thread()).as_deref(), Some("ch_17421"), "nothing opened");
    }

    /// A banner for a post in Needs you carries the category with Mark Complete and Dismiss; another doesn't.
    #[gpui::test]
    fn only_a_needs_you_posts_banner_has_the_actions(cx: &mut TestAppContext) {
        let s = stub(Some(vec![]), Some(vec![]));
        let (root, cx) = window(cx, s.clone(), Settings::default());
        look(&root, cx);
        s.borrow_mut().inbox = Some(vec![mention(1, "ch_1", "velocity")]);
        s.borrow_mut().changed();
        look(&root, cx);
        let mut needs = mention(3, "ch_1", "velocity");
        needs.why = Why::Needs;
        s.borrow_mut().inbox.as_mut().unwrap().splice(0..0, [needs, mention(2, "ch_1", "velocity")]);
        s.borrow_mut().changed();
        look(&root, cx);
        let got: Vec<(String, bool)> = cx.update(|_, cx| cx.default_global::<NotifyState>().posted.iter().map(|b| (b.id.clone(), b.needs)).collect());
        assert_eq!(got, [("message-2".to_string(), false), ("message-3".to_string(), true)]);
    }

    /// A click on a mention's banner opens its thread at the post.
    #[gpui::test]
    fn clicking_a_banner_opens_its_post(cx: &mut TestAppContext) {
        let board = next_board::fixture();
        let (root, cx) = window(cx, board.clone(), Settings::default());
        let post = board.borrow().posts("ch_17421").last().map(|p| p.id.clone()).expect("the fixture's Updates has posts");
        let open = Open::Post { thread: "ch_17421".into(), post, in_thread: None };
        cx.update(|window, cx| root.update(cx, |r, cx| r.open_banner(open, window, cx)));
        assert_eq!(root.read_with(cx, |r, _| r.current_thread()).as_deref(), Some("ch_17421"));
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
                ("mention", "Mentioned you".to_string(), "at"),
                ("reply", "Replied to you".to_string(), "arrowshape.turn.up.left.fill"),
                ("side", "Thread you follow".to_string(), "bubble.left.and.bubble.right.fill"),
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
        assert_eq!(needs[0].place, "@vel29-term2 · mac-m4 · claude-code", "where it is and who said it");
        assert_eq!(needs[1].words, "3 errors", "what it says");
        assert_eq!(needs[0].item.as_ref().unwrap().open, Open::Link("pointman://terminal/term_42".into()), "a record opens its button");
        let bits = needs[0].record().expect("a record's row");
        assert_eq!((bits.progress, bits.button.as_deref(), bits.machine.as_deref(), bits.agent.as_deref()),
            (Some(60), Some("Open the terminal"), Some("mac-m4"), Some("vel29-term2")), "its bar, its button, where it is");
        assert!(needs[2].record().is_none(), "a post's row has none");
        let looks: Vec<(bool, bool)> = needs.iter().map(|r| (r.lit_in(Which::NeedsYou), r.lined_in(Which::NeedsYou))).collect();
        assert_eq!(looks, [(false, true), (false, true), (true, false)], "records plain with their line, the post lit (ThreadListView.swift:999-1003)");
        assert!(inbox.iter().all(|r| !r.lit_in(Which::Inbox) && r.lined_in(Which::Inbox)), "the Inbox's rows: never lit, lined");
        assert_eq!(needs_badge(&*board.borrow()), needs.len() as u32, "the sidebar counts a row each, its records too");
        // the window's panels draw them, and a click on the reply's row opens it at its post (Updates: the fixture's
        // short threads share their posts' ids, so a post names one thread only in the longer ones)
        let (root, cx) = window(cx, board.clone(), Settings::default());
        let rows = root.read_with(cx, |r, _| r.panel_rows(Which::Inbox));
        assert_eq!(rows.len(), 5, "reading a thread doesn't take its items off: core's inbox keeps them");
        // each row's colour: Asked of you orange, a mention red, the rest the accent; a failed record red
        let p = cx.update(|_, cx| next_theme::palette(cx).clone());
        assert_eq!(inbox.iter().map(|r| r.tint(&p)).collect::<Vec<_>>(), [p.warm, p.accent, p.alert, p.accent, p.accent]);
        assert_eq!(needs[1].tint(&p), p.alert);
        let reply = rows.iter().find(|r| r.why == "reply").unwrap().item.clone().unwrap();
        root.update(cx, |r, cx| r.open_row_item(&reply, cx));
        assert_eq!(root.read_with(cx, |r, _| r.current_thread()).as_deref(), Some("ch_17421"));
    }

    /// A board with no items (from before them) keeps the panels' thread rows.
    #[gpui::test]
    fn a_board_without_items_keeps_thread_rows(cx: &mut TestAppContext) {
        let s = stub(None, None);
        let (root, cx) = window(cx, s.clone(), Settings::default());
        let rows = root.read_with(cx, |r, _| r.panel_rows(Which::Inbox));
        assert!(!rows.is_empty() && rows.iter().all(|r| r.item.is_none() && r.key().starts_with("ch_")));
    }
}
