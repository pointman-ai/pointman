//! Search the board and Jump To in one ⌘K bar (VEL-75's direction b, James's pick; VEL-67 built the search): "Jump to
//! or search", centred in the band over the thread (or a screen's toolbar); with several panels up in the window's
//! header and no band, at the top of the list column. While it has words, the list column has what they found instead of
//! the place's list (from a screen of its own, the column comes back beside it): first "Go to", the top rows of what Jump
//! To finds for the words (jump.rs: a channel, a thread, a person, a task, an action), then the chips, then the board's
//! results (ThreadListView.swift:1206 SearchResultsView's: tasks, threads with the words in bold, files), and a key line
//! at the foot. Loading, "No Results", failed with Try Again, and a refresh that failed over what's shown.
//!
//! With the bar empty and holding the keys (⌘K, a click), the list column has Go to alone, as Jump To's sheet listed
//! before anything was typed: the Inbox, then channels with something new, then the rest; ⌘K ↓ ↩ goes to the first
//! channel with something new. The bar has a focus ring while it has the keys, in a key window.
//!
//! Keys: ⌘K or ⌘F (/ in the sidebar, the list or the posts) put them in the bar. Typing waits for a 250 ms pause before
//! the words go to the board, but Go to is there at once. ↩ in the bar goes to Go to's first row (with none, opens the top
//! result, once the board answers if it hasn't yet); ↓ gives the column the keys on its top row, and ↑↓ (j k) move
//! through Go to into the results and back, ↑ from the top giving them back to the bar; ↩ (l →) opens the row. Going to
//! a Go to row empties the bar (the place's list is back, as the sheet closed); a result opens beside, the keys staying
//! in the results. ⎋ empties the bar, then gives the keys back to the sidebar.
//!
//! The board's half is next-board's `search` (ask), `search_results` and `search_load` (what it has for the words):
//! core's SearchPosts on a live board, what the fixture holds on the fixture (next-board's search.rs).
//!
//! Over the results, the filter chips (Search.swift's SearchChips): From, In, Files, Decisions and Date, then a chip for
//! each other filter typed. Filters live in the field's words, written as the board reads them (from:@x in:#y has:file
//! is:decision after:/before:YYYY-MM-DD): a chip writes its filter into the words and takes it out again, so typing one
//! and tapping one are the same thing, and either asks the board again.

use std::cmp::Reverse;
use std::ops::Range;
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, App, Context, Corner, Entity, FocusHandle, Focusable, FontWeight, HighlightStyle, IntoElement, Keystroke, ListAlignment,
    ListState, SharedString, StyledText, Task, Window, anchored, deferred, div, list,
    prelude::*, px, relative,
};
use next_board::{Board, Channel, ListLoad, Member};
use next_theme::tokens::{Fill, Parts, Radius, Shell, Space, TypeStyle, Typed, alpha, pt};
use next_theme::{Palette, icon, palette};
use next_ui::text_input::{Changed, Escaped, TextInput};
use next_ui::{LoadFailure, stale_banner, track};

use super::jump::Item;
use super::list::{ago, loading, now, unavailable};
use super::{Area, Place, Root};

/// the bar, and each result row by its place in the list (at most `ROWS_MAX` of them: the window's own ids follow)
pub const A_SEARCH_FIELD: u64 = 65_000;
pub const A_SEARCH_ROW: u64 = 65_100;
pub const ROWS_MAX: usize = 900;
/// Go to's list, its rows from `A_SEARCH_GO + 1`; the key line at the column's foot
pub const A_SEARCH_GO: u64 = 64_400;
pub const A_SEARCH_KEYS: u64 = 64_450;
/// the ids the list column draws for search, which the window keeps while the column's view is cached (root.rs)
pub const A_SEARCH_IDS: Range<u64> = A_SEARCH_GO..A_SEARCH_ROW + ROWS_MAX as u64;
/// how many of Jump To's rows Go to shows over the results
pub const GO_TO: usize = 4;
/// each chip by its place in the row; the open chip's menu, its rows from `A_SEARCH_MENU + 1`; the list beside it, its
/// rows from `A_SEARCH_BESIDE + 1`, up to `A_SEARCH_END`
pub const A_SEARCH_CHIP: u64 = 64_500;
pub const A_SEARCH_MENU: u64 = 64_550;
pub const A_SEARCH_BESIDE: u64 = 64_600;
pub const A_SEARCH_END: u64 = 65_000;

/// typing pauses this long before the words go to the board (SearchResultsView's `.task(id: asked)`)
pub const PAUSE: Duration = Duration::from_millis(250);
/// a thread result's face (SearchHitRow.face on the Mac)
const FACE: f32 = 24.;
/// a row's words in from the column's sides, and the room over and under a row (an inset list's; a task's chip has more
/// over it), as the Mac app's stills measure them
const ROW_LEAD: f32 = 16.;
const ROW_OVER: f32 = 4.;
const TASK_OVER: f32 = 12.;
const ROW_UNDER: f32 = 1.5;
/// a section's header: the room over it after another section, and under its words to its line (the Mac app's stills)
const SECTION_GAP: f32 = 27.5;
const HEADING_UNDER: f32 = 5.5;
/// a file result's picture (SearchResultsView's Files rows)
const THUMB: f32 = 36.;
/// a chip's hover target is at least 24 pt tall (`hoverTarget`), its icons the small scale of its words
/// (`.imageScale(.small)`)
const CHIP_TARGET: f32 = 24.;
const CHIP_ICON: f32 = 0.8;
/// a chip's menu: a row's height, its width at least, and the list beside it at most this tall before it scrolls
const MENU_ROW: f32 = 22.;
const MENU_MIN: f32 = 160.;
const MENU_MAX: f32 = 320.;
/// a click outside a chip's menu closes it; on its own chip, that click doesn't open it again
const MENU_REOPEN: Duration = Duration::from_millis(300);
/// a Go to row: its face or symbol, in from the column's picked-row inset and round its words, its corners
const GO_MARK: f32 = 20.;
const GO_X: f32 = 8.;
const GO_Y: f32 = 5.;
const GO_RADIUS: f32 = 7.;
/// the key line's words: apart, and the key each names (the last is Keyboard Shortcuts', as keys.toml has it)
const KEYS_GAP: f32 = 14.;
const KEY_LINE: [&str; 2] = ["\u{2191}\u{2193} move", "\u{21A9} open"];

/// the bar's prompt, and its label for VoiceOver
pub const PROMPT: &str = "Jump to or search";

/// Where the bar is: centred in the band over the thread (or a screen's toolbar), or at the top of the list column
/// while several panels are up in the window's header with no band over them, or the band is too narrow for it
/// (`bar_fits`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BarAt {
    Band,
    Column,
}

/// Whether a band `band` px wide, at a rem of `rem` px (the zoom), gives the bar its floor (`SEARCH_BAR_MIN`: its icon,
/// a few words and ⌘K at the text size) with its room at each end (`bar_room`). One that doesn't sends it to the list
/// column's top, or folds it to its button while there's no list column, so it never shrinks to a
/// sliver over ⋯ nor runs over a screen's title.
pub fn bar_fits(band: f32, rem: f32, title: f32) -> bool {
    band >= Shell::SEARCH_BAR_MIN * rem / 16. + 2. * bar_room(rem, title)
}

/// The room the bar leaves at each end of the band, in px, the same at both so it stays centred: `SEARCH_BAR_ROOM`
/// (the thread's More is in the right end's), or more where a screen's title (`title` px from the band's left edge to
/// where its words end) needs it, with a gap after the words.
pub fn bar_room(rem: f32, title: f32) -> f32 {
    let room = Shell::SEARCH_BAR_ROOM * rem / 16.;
    if title > 0. { room.max(title + Space::S * rem / 16.) } else { room }
}

/// Go to's rows for what's typed: the top `GO_TO` of what Jump To lists for the words without their filters (none for
/// filters alone).
pub fn go_rows(b: &dyn Board, query: &str) -> Vec<Item> {
    let words = text(query);
    if words.is_empty() {
        return vec![];
    }
    super::jump::items(b, &words).into_iter().take(GO_TO).collect()
}

/// One result: a task, a thread with its best post, or a file.
#[derive(Clone, Debug, PartialEq)]
pub enum Hit {
    /// a task that matched by its words (core's `items`; a ref typed whole is that task, first)
    /// `category`: its state's column (core's StateCategory: 1 triage … 7 dropped; 0 not known), for its chip's dot
    Task { task_ref: String, title: String, state: String, category: i32 },
    /// a thread that matched, with its best post (BoardSearch.hits): who wrote it, its words, when; how many matched
    Thread { thread: String, title: String, channel: String, post: Option<String>, handle: String, name: String, agent: bool, avatar: Option<String>, body: String, at: i64, matches: usize },
    /// a file whose name or path has the words
    File { id: String, name: String, path: String, kind: String },
}

impl Hit {
    /// its row's words for the accessibility tree
    pub fn words(&self) -> String {
        match self {
            Hit::Task { task_ref, title, state, .. } => format!("{task_ref}, {state}: {title}"),
            Hit::Thread { title, name, body, matches, .. } => {
                let more = if *matches > 1 { format!(", {matches} posts match") } else { String::new() };
                format!("{title}{more}. {name}: {}", flatten_line(body))
            }
            Hit::File { name, path, .. } => format!("{name}, {path}"),
        }
    }
}

/// A line of the list: a section's heading, or a result (by its place among the results).
#[derive(Clone, Debug, PartialEq)]
pub enum Line {
    Heading(String),
    Hit(usize),
}

/// The search: the field, the words asked, and what's shown for them.
pub struct Search {
    pub field: Entity<TextInput>,
    /// the field's words, trimmed: sent to the board once typing pauses; empty, the place's list shows
    pub asked: String,
    /// the results shown and the words they're for: kept while newer words are asked, as SearchResultsView does
    pub hits: Option<Vec<Hit>>,
    pub shown_for: String,
    /// why the last ask failed: over the results it keeps (a stale banner), or alone (Try Again)
    pub failed: Option<(String, bool)>,
    /// the picked result, through every section
    pub picked: Option<usize>,
    /// Go to's rows for the words (Jump To's top `GO_TO`), and the one the keys are on (then no result is picked)
    pub go: Vec<Item>,
    pub go_at: Option<usize>,
    /// the bar is empty and has the keys, or its Go to rows have them: the list column has Go to alone (Jump To's rows
    /// for nothing typed)
    pub browsing: bool,
    /// ↩ in the field before the board answered: the top row opens once it does
    pub open_when_answered: bool,
    /// where the keys were before ⌘K put them in the bar (the reply box, a screen, the window's own handle and the part
    /// it had them in): Esc on an empty bar gives them back there
    back: Option<(Option<FocusHandle>, Area)>,
    pub lines: Vec<Line>,
    pub list: ListState,
    /// the result under the pointer
    pub hovered: Option<usize>,
    /// the chip whose menu is open, and the list beside it that's open (From's More or Robots, In's More)
    pub chip_menu: Option<ChipMenu>,
    pub chip_sub: Option<ChipSub>,
    /// the menu a click outside it closed, and when: that click on its own chip leaves it closed
    chip_closed: Option<(ChipMenu, Instant)>,
    pause: Option<Task<()>>,
}

impl Search {
    pub fn new(window: &mut Window, cx: &mut Context<Root>) -> Search {
        let field = cx.new(|cx| TextInput::new(cx, PROMPT).plain());
        cx.subscribe_in(&field, window, |r: &mut Root, _, _: &Changed, window, cx| {
            r.search_typed(cx);
            // its words all gone with the keys still in it: Go to for nothing typed
            if r.search.asked.is_empty() && r.search.field.focus_handle(cx).is_focused(window) {
                r.search_browse();
            }
        })
        .detach();
        cx.subscribe_in(&field, window, |r: &mut Root, _, _: &Escaped, window, cx| r.search_escape(window, cx)).detach();
        Search {
            field,
            asked: String::new(),
            hits: None,
            shown_for: String::new(),
            failed: None,
            picked: None,
            go: vec![],
            go_at: None,
            browsing: false,
            open_when_answered: false,
            back: None,
            lines: vec![],
            list: ListState::new(0, ListAlignment::Top, px(300.)),
            hovered: None,
            chip_menu: None,
            chip_sub: None,
            chip_closed: None,
            pause: None,
        }
    }

    /// The results, flat, in the order they're drawn: tasks, threads, files.
    pub fn rows(&self) -> &[Hit] {
        self.hits.as_deref().unwrap_or_default()
    }

    fn set_hits(&mut self, hits: Vec<Hit>) {
        let tasks = hits.iter().filter(|h| matches!(h, Hit::Task { .. })).count();
        let threads = hits.iter().filter(|h| matches!(h, Hit::Thread { .. })).count();
        let mut lines = vec![];
        let mut at = 0;
        for (n, one, many, files) in [(tasks, "task", "tasks", false), (threads, "channel", "channels", false), (hits.len() - tasks - threads, "", "", true)] {
            if n == 0 {
                continue;
            }
            lines.push(Line::Heading(if files { "Files".into() } else if n == 1 { format!("1 {one}") } else { format!("{n} {many}") }));
            lines.extend((at..at + n).map(Line::Hit));
            at += n;
        }
        if self.picked.is_some_and(|p| p >= hits.len()) {
            self.picked = None;
        }
        self.list.reset(lines.len());
        self.lines = lines;
        self.hits = Some(hits);
    }

    fn clear(&mut self) {
        self.asked.clear();
        self.hits = None;
        self.shown_for.clear();
        self.failed = None;
        self.picked = None;
        self.go.clear();
        self.go_at = None;
        self.browsing = false;
        self.open_when_answered = false;
        self.lines.clear();
        self.list.reset(0);
        self.hovered = None;
        self.close_chip_menu();
        self.pause = None;
    }

    fn close_chip_menu(&mut self) {
        self.chip_menu = None;
        self.chip_sub = None;
    }
}

impl Root {
    /// Whether the middle column shows the search's results: the field has words.
    pub fn searching(&self) -> bool {
        !self.search.asked.is_empty()
    }

    /// Whether the list column is the bar's: what its words found, or Go to alone while it's empty with the keys.
    pub fn search_shown(&self) -> bool {
        self.searching() || self.search.browsing
    }

    /// The bar is empty and has the keys: Go to alone in the list column, Jump To's rows for nothing typed (the Inbox,
    /// then channels with something new, then the rest).
    pub(super) fn search_browse(&mut self) {
        self.search.browsing = true;
        self.search.go = super::jump::items(&*self.board.borrow(), "");
        self.search.go_at = None;
        self.search.picked = None;
    }

    /// Once a frame (Root's render): Go to for an empty bar goes once the keys are neither in the bar nor on its rows,
    /// and where the keys are, while they're not the bar's, is kept for Esc on the empty bar to give them back to (a
    /// click into the bar gives them to it before anything else hears of it).
    pub(super) fn search_follow_keys(&mut self, window: &Window, cx: &App) {
        let in_bar = self.search.field.focus_handle(cx).is_focused(window);
        let on_rows = self.search_shown() && self.area == Area::List && self.focus.is_focused(window);
        if self.search.browsing && !self.searching() && !in_bar && !(on_rows && self.search.go_at.is_some()) {
            self.search.browsing = false;
            self.search.go.clear();
            self.search.go_at = None;
        }
        if !in_bar && !on_rows {
            self.search.back = Some((window.focused(cx), self.area));
        }
    }

    /// The board moved while Go to for nothing typed is up: its rows again (new things in other channels).
    pub(super) fn search_browse_read(&mut self) {
        if self.search.browsing && !self.searching() {
            self.search.go = super::jump::items(&*self.board.borrow(), "");
            if self.search.go_at.is_some_and(|g| g >= self.search.go.len()) {
                self.search.go_at = None;
            }
        }
    }

    /// The field's words changed: once typing pauses, they go to the board (an emptied field shows the place's list).
    pub(super) fn search_typed(&mut self, cx: &mut Context<Self>) {
        let q = self.search.field.read(cx).value().trim().to_string();
        if q == self.search.asked {
            return;
        }
        if q.is_empty() {
            self.search.clear();
            cx.notify();
            return;
        }
        // Go to's rows at once, from what's here; new words pick from the top again
        self.search.go = go_rows(&*self.board.borrow(), &q);
        self.search.go_at = None;
        self.search.picked = None;
        self.search.asked = q;
        self.search.open_when_answered = false;
        self.search.pause = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PAUSE).await;
            this.update(cx, |r, cx| {
                r.search_send(cx);
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    /// The words asked go to the board, and what it has for them so far shows (the board's answer comes in through
    /// `sync_board`, which reads it again).
    pub fn search_send(&mut self, cx: &mut Context<Self>) {
        self.search.pause = None;
        if self.search.asked.is_empty() {
            return;
        }
        self.board.borrow_mut().search(&self.search.asked);
        self.search_read(cx);
    }

    /// What the board has for the words asked: the results, or why there are none. Read again as the board changes.
    pub(super) fn search_read(&mut self, cx: &mut Context<Self>) {
        let q = self.search.asked.clone();
        if q.is_empty() {
            return;
        }
        let (hits, load) = found(&*self.board.borrow(), &q);
        // the board moved: Go to's rows again (the keys stay on the row they were on, while it's there)
        self.search.go = go_rows(&*self.board.borrow(), &q);
        if self.search.go_at.is_some_and(|g| g >= self.search.go.len()) {
            self.search.go_at = None;
        }
        if let Some(hits) = hits {
            self.search.set_hits(hits);
            self.search.shown_for = q;
        }
        self.search.failed = match load {
            ListLoad::Failed { why, offline } => Some((why, offline)),
            _ => None,
        };
        if self.search.open_when_answered && self.search.shown_for == self.search.asked {
            self.search.open_when_answered = false;
            if !self.search.rows().is_empty() {
                self.search.picked = Some(0);
                self.search_open(0, cx);
            }
        }
    }

    /// `POINTMAN_NEXT_SEARCH=<words>` (main.rs): the field with those words and what they found, from the start, for a
    /// still taken without typing.
    pub fn search_at_launch(&mut self, words: &str, cx: &mut Context<Self>) {
        let words = words.trim().to_string();
        if words.is_empty() {
            return;
        }
        self.search.field.update(cx, |f, cx| f.set_text(&words, cx));
        self.search.go = go_rows(&*self.board.borrow(), &words);
        self.search.asked = words;
        self.search_send(cx);
        // POINTMAN_NEXT_SEARCH_MENU=from, in or date, and :more or :robots: that chip's menu open too, and the list beside it
        if let Ok(menu) = std::env::var("POINTMAN_NEXT_SEARCH_MENU") {
            let (menu, beside) = menu.split_once(':').unwrap_or((menu.as_str(), ""));
            self.search.chip_menu = match menu {
                "from" => Some(ChipMenu::From),
                "in" => Some(ChipMenu::In),
                "date" => Some(ChipMenu::Date),
                _ => None,
            };
            self.search.chip_sub = match beside {
                "more" => Some(ChipSub::More),
                "robots" => Some(ChipSub::Robots),
                _ => None,
            };
        }
        cx.notify();
    }

    /// ⌘K or ⌘F, or / in the sidebar, the list or the posts: the bar takes the keys, its words selected (↩ goes to Go
    /// to's first row again).
    pub(super) fn search_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search.go_at = None;
        if !self.search.go.is_empty() {
            self.search.picked = None;
        }
        let field = self.search.field.clone();
        let here = window.focused(cx);
        if here.as_ref() != Some(&field.focus_handle(cx)) {
            self.search.back = Some((here, self.area));
        }
        if field.read(cx).value().is_empty() {
            self.search_browse();
        }
        field.update(cx, |f, cx| {
            let n = f.value().len();
            f.select(0..n, cx);
        });
        window.focus(&field.focus_handle(cx));
        cx.notify();
    }

    /// The bar takes the keys back from the column (↑ from its top row, Esc, /): the row they were on stays picked.
    fn search_back_to_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search.go_at = None;
        let field = self.search.field.clone();
        window.focus(&field.focus_handle(cx));
    }

    /// ↓ in the bar: the column takes the keys on its top row: Go to's first, else the picked result or the top one.
    fn search_take_keys(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.search_shown() {
            return;
        }
        if !self.search.go.is_empty() {
            self.search.go_at = Some(0);
            self.search.picked = None;
        } else if self.search.picked.is_none() && !self.search.rows().is_empty() {
            self.search.picked = Some(0);
        }
        self.area = Area::List;
        window.focus(&self.focus);
        cx.notify();
    }

    /// The column's rows in the keys' order, Go to's then the results: where the keys are, if on one.
    fn search_at(&self) -> Option<usize> {
        let s = &self.search;
        s.go_at.or(s.picked.map(|p| s.go.len() + p))
    }

    /// ↓ or ↑ in the column: the next row or the one before, from Go to's last into the results and back.
    fn search_step(&mut self, down: bool) {
        let (g, n) = (self.search.go.len(), self.search.rows().len());
        if g + n == 0 {
            return;
        }
        let to = match (self.search_at(), down) {
            (None, _) => 0,
            (Some(at), true) => (at + 1).min(g + n - 1),
            (Some(at), false) => at.saturating_sub(1),
        };
        if to < g {
            self.search.go_at = Some(to);
            self.search.picked = None;
        } else {
            self.search.go_at = None;
            self.search_pick(to - g);
        }
    }

    /// Goes where Go to's row says, as Jump To did: the bar empties first, so the place's list is back for where it
    /// went (a result, by contrast, opens beside what the search found).
    pub fn search_go(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(item) = self.search.go.get(ix).cloned() {
            self.search_go_item(&item, window, cx);
        }
    }

    pub(super) fn search_go_item(&mut self, item: &Item, window: &mut Window, cx: &mut Context<Self>) {
        self.search.field.update(cx, |f, cx| f.set_text("", cx));
        self.search.clear();
        self.search.back = None;
        self.open_jump_item(item, window, cx);
    }

    /// VoiceOver's press on a Go to row: it goes on the next draw, where there's a window (root.rs's `jump_deferred`).
    pub(super) fn search_go_press(&mut self, id: u64) -> bool {
        let Some(item) = id.checked_sub(A_SEARCH_GO + 1).and_then(|i| self.search.go.get(i as usize)).cloned() else { return false };
        self.jump_deferred = Some(item);
        true
    }

    /// ↩ in the bar: Go to's first row, as Jump To's ↩ went to its first; with no Go to, the results take the keys and
    /// the top one opens, now or once the board answers what's typed.
    fn search_return(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.search_shown() {
            return;
        }
        if !self.search.go.is_empty() {
            self.search_go(0, window, cx);
            return;
        }
        self.area = Area::List;
        window.focus(&self.focus);
        if self.search.shown_for == self.search.asked && self.search.pause.is_none() && !self.search.rows().is_empty() {
            self.search.picked = Some(0);
            self.search_open(0, cx);
        } else {
            self.search.open_when_answered = true;
            if self.search.pause.is_some() {
                // ↩ doesn't wait out the pause
                self.search_send(cx);
            }
        }
        cx.notify();
    }

    /// ⎋ in the field: its words go, and the place's list is back; with none, the keys go back where they were before
    /// ⌘K put them in the bar (the sidebar, when that's not known).
    pub(super) fn search_escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // a chip's menu open: ⎋ closes it first, as a menu's
        if self.search.chip_menu.is_some() {
            self.search.close_chip_menu();
            cx.notify();
            return;
        }
        let empty = self.search.field.read(cx).value().is_empty();
        if empty {
            self.search.browsing = false;
            self.search.go.clear();
            self.search.go_at = None;
            let (handle, area) = self.search.back.take().unwrap_or((None, Area::Sidebar));
            self.area = area;
            window.focus(&handle.unwrap_or_else(|| self.focus.clone()));
        } else {
            // the words go, the keys stay in the bar: Go to for nothing typed
            self.search.field.update(cx, |f, cx| f.set_text("", cx));
            self.search.clear();
            self.search_browse();
        }
        cx.notify();
    }

    /// The keys while the field has them, or the results do. None: not the search's.
    pub(super) fn search_key(&mut self, ks: &Keystroke, window: &mut Window, cx: &mut Context<Self>) -> Option<bool> {
        let plain = ks.modifiers.number_of_modifiers() == 0;
        if self.search.chip_menu.is_some() && ks.key == "escape" && plain {
            self.search.close_chip_menu();
            cx.notify();
            return Some(true);
        }
        if self.search.field.focus_handle(cx).is_focused(window) {
            // ⌘ keys go on to the window's; what's typed is the field's
            if ks.modifiers.platform {
                return None;
            }
            return Some(match ks.key.as_str() {
                "down" if plain => {
                    self.search_take_keys(window, cx);
                    true
                }
                "enter" if plain => {
                    self.search_return(window, cx);
                    true
                }
                "escape" if plain => {
                    self.search_escape(window, cx);
                    true
                }
                _ => false,
            });
        }
        // the column's rows have the keys (it's there beside a screen of its own too, while searching)
        if !self.search_shown() || self.area != Area::List || !self.focus.is_focused(window) {
            return None;
        }
        match (ks.key.as_str(), plain) {
            ("down" | "j", true) => self.search_step(true),
            // ↑ from the top row: back to the bar, as the Mac's list hands it back
            ("up", true) if self.search_at().is_none_or(|at| at == 0) => self.search_back_to_bar(window, cx),
            ("up" | "k", true) => self.search_step(false),
            ("enter" | "l" | "right", true) => match (self.search.go_at, self.search.picked) {
                (Some(g), _) => self.search_go(g, window, cx),
                (None, Some(p)) => self.search_open(p, cx),
                (None, None) => {}
            },
            ("escape", true) | ("/", true) => self.search_back_to_bar(window, cx),
            _ => return None,
        }
        cx.notify();
        Some(true)
    }

    fn search_pick(&mut self, ix: usize) {
        if self.search.rows().is_empty() {
            return;
        }
        self.search.picked = Some(ix);
        if let Some(line) = self.search.lines.iter().position(|l| *l == Line::Hit(ix)) {
            // its heading too, for the first row of a section
            let top = if line > 0 && matches!(self.search.lines[line - 1], Line::Heading(_)) { line - 1 } else { line };
            self.search.list.scroll_to_reveal_item(top);
            self.search.list.scroll_to_reveal_item(line);
        }
    }

    /// A result opens (↩ on it, a click, the top one after ↩ in the field): a task's card, a thread at the post that
    /// matched, a file's page in Files. The keys stay in the results.
    pub fn search_open(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(hit) = self.search.rows().get(ix).cloned() else { return };
        self.search.picked = Some(ix);
        match hit {
            Hit::Task { task_ref, .. } => {
                self.open_link(&format!("messageboard://item/{task_ref}"), cx);
            }
            Hit::Thread { thread, post, .. } => {
                let channel = thread.trim_start_matches("ch_");
                let link = match post {
                    Some(post) => format!("messageboard://post/{post}"),
                    None => format!("messageboard://channel/{thread}"),
                };
                if !self.open_link(&link, cx) && !self.open_thread_found(&thread) {
                    self.status = format!("Couldn't find channel {channel} on this board");
                }
            }
            Hit::File { id, .. } => self.reveal_file(&id, cx),
        }
        self.area = Area::List;
    }

    /// A file's page in Files (a search result's file): at once while Files' screen is made, else once it is
    /// (`view_here` reads `file_wanted`).
    fn reveal_file(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.place != Place::Files {
            self.open_place(Place::Files);
        }
        match self.files.clone() {
            Some(f) => f.update(cx, |f, cx| f.open_file(id, None, cx)),
            None => self.file_wanted = Some(id.to_string()),
        }
    }

    // ---- the chips

    /// the field's words as they are, untrimmed (a chip writes into them)
    fn search_words(&self, cx: &App) -> String {
        self.search.field.read(cx).value().to_string()
    }

    /// New words in the field, from a chip: they're asked of the board as typed words are (its menu closes; the keys stay
    /// where they were, the caret at the words' end, after their trailing space for typing on).
    pub fn search_write(&mut self, words: &str, cx: &mut Context<Self>) {
        self.search.close_chip_menu();
        self.search.field.update(cx, |f, cx| f.set_text(words, cx));
        self.search_typed(cx);
        cx.notify();
    }

    /// A filter on, from a chip's menu: any other value for its key comes out (BoardSearch.setting).
    fn search_set(&mut self, f: &Filter, cx: &mut Context<Self>) {
        let words = setting(f, &self.search_words(cx));
        self.search_write(&words, cx);
    }

    /// A chip clicked: a menu's opens (or closes), Files and Decisions go on or off, a filter that's on comes out.
    pub fn search_chip(&mut self, chip: &Chip, cx: &mut Context<Self>) {
        match chip {
            Chip::Menu(m) => {
                let s = &mut self.search;
                let just_closed = s.chip_closed.take().is_some_and(|(c, at)| c == *m && at.elapsed() < MENU_REOPEN);
                s.chip_sub = None;
                s.chip_menu = if just_closed || s.chip_menu == Some(*m) { None } else { Some(*m) };
                cx.notify();
            }
            Chip::Toggle { filter, on: false } => self.search_set(filter, cx),
            Chip::Toggle { filter, on: true } | Chip::On(filter) => {
                let words = clearing(&filter.key, &self.search_words(cx));
                self.search_write(&words, cx);
            }
        }
    }

    // ---- drawing

    /// The ⌘K bar: a capsule in the search field's fill with a hairline round it (the accent and a focus ring while it
    /// has the keys in a key window), the magnifying glass, "Jump to or search", and ⌘K's keycap at its end while it's
    /// empty (✕ while it has words). In the band it's centred, at most
    /// `SEARCH_BAR_W` wide and never under `SEARCH_BAR_MIN`, clear of the band's ends (the thread's More, a screen's
    /// title: `bar_room`); at the top of the list column it's the column's width, in from its sides. A click anywhere on
    /// it gives it the keys.
    pub(super) fn search_bar_element(&self, at: BarAt, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let has_words = !self.search.field.read(cx).value().is_empty();
        let keys = self.keys.keys("go.jump").first().map(|k| k.symbol()).unwrap_or_else(|| "\u{2318}K".into());
        let bar = div()
            .id(match at {
                BarAt::Band => "search-bar",
                BarAt::Column => "search-bar-column",
            })
            .relative()
            .h(pt(Shell::SEARCH_BAR))
            .px(pt(Shell::SEARCH_FIELD_X + 2.))
            .flex()
            .items_center()
            .gap(pt(Shell::SEARCH_FIELD_GAP))
            .rounded_full()
            .bg(alpha(p.highlight, Fill::SEARCH_FIELD.of(p)))
            .border_1()
            .border_color(if self.bar_keys { p.accent } else { alpha(p.edge, Fill::SEARCH_BAR_EDGE) })
            // its focus ring while it has the keys in a key window, out from its edge, so nothing under it moves
            .when(self.bar_keys, |d| {
                d.shadow(vec![gpui::BoxShadow {
                    color: alpha(p.accent, Fill::FOCUS_RING).into(),
                    offset: gpui::point(px(0.), px(0.)),
                    blur_radius: px(0.),
                    spread_radius: px(Shell::FOCUS_RING * self.zoom),
                }])
            })
            .cursor_text()
            .child(track(&self.rects, A_SEARCH_FIELD))
            .child(icon("magnifyingglass").size(TypeStyle::Body.size()).color(p.dim))
            .child(div().flex_1().min_w_0().typed(TypeStyle::Body, p).text_color(p.text).child(self.search.field.clone()))
            .when(!has_words, |d| {
                d.child(
                    div()
                        .flex_none()
                        .px(pt(Space::XS + 2.))
                        .rounded(pt(Radius::CHIP))
                        .bg(alpha(p.highlight, Fill::KEYCAP))
                        .typed(TypeStyle::Caption, p)
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(p.dim)
                        .child(keys),
                )
            })
            .when(has_words, |d| {
                d.child(
                    div()
                        .id("search-clear")
                        .flex_none()
                        .cursor_pointer()
                        .child(icon("xmark.circle.fill").size(TypeStyle::Body.size()).color(p.dim))
                        .on_click(cx.listener(|r, _, window, cx| {
                            cx.stop_propagation();
                            r.search.field.update(cx, |f, cx| f.set_text("", cx));
                            r.search.clear();
                            let field = r.search.field.clone();
                            window.focus(&field.focus_handle(cx));
                            r.search_browse();
                            cx.notify();
                        })),
                )
            })
            .on_click(cx.listener(|r, _, window, cx| {
                let field = r.search.field.clone();
                if !field.focus_handle(cx).is_focused(window) {
                    r.search.go_at = None;
                    window.focus(&field.focus_handle(cx));
                }
                if field.read(cx).value().is_empty() && !r.search.browsing {
                    r.search_browse();
                }
                cx.notify();
            }));
        match at {
            BarAt::Band => div()
                .absolute()
                .top_0()
                .bottom_0()
                .left(px(self.band_room))
                .right(px(self.band_room))
                .flex()
                .items_center()
                .justify_center()
                .child(bar.w(pt(Shell::SEARCH_BAR_W)).min_w(pt(Shell::SEARCH_BAR_MIN)).flex_shrink())
                .into_any_element(),
            BarAt::Column => div()
                .flex_none()
                .w_full()
                .px(pt(Shell::SEARCH_BAR_X))
                .pb(pt(Shell::SEARCH_BAR_Y))
                .child(bar.w_full())
                .into_any_element(),
        }
    }

    /// The bar folded to its button, at the band's right end in the More's glass, as a Mac toolbar's search field folds
    /// when the window is too narrow for it: with no list column (beside a screen, on a channel), in a band that can't
    /// give the bar its floor clear of the screen's title (`bar_fits`). `last`: it's the band's last item (no More after
    /// it), 8 pt from the window's edge as the More is.
    pub(super) fn search_fold_element(&self, last: bool, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let button = self.search_fold_button(false, p, cx);
        crate::columns::glass(p, vec![button.into_any_element()]).when(last, |d| d.mr(pt(8. - Space::M))).into_any_element()
    }

    /// The folded bar's button: in the band's glass, or (`side`) in the sidebar's part of the toolbar, as its New, while
    /// several panels on a channel are up in the header with neither a band nor a list column (VEL-193). A click, as ⌘K,
    /// gives the bar the keys, and it opens at the top of the list column that comes then. Its help tag says what it is
    /// and its keys, as the bar's words did.
    pub(super) fn search_fold_button(&self, side: bool, p: &Palette, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        let keys = self.keys.keys("go.jump").first().map(|k| k.symbol()).unwrap_or_else(|| "\u{2318}K".into());
        div()
            .id("search-fold")
            .relative()
            .flex_none()
            .size(pt(if side { Parts::HOVER_TARGET } else { super::THREAD_MORE_H }))
            .flex()
            .items_center()
            .justify_center()
            .when(side, |d| d.rounded(pt(Radius::CHIP)))
            .when(!side, |d| d.rounded_full())
            .cursor_pointer()
            .hover(|d| d.bg(alpha(p.text, Fill::HOVER_TARGET)))
            .child(track(&self.rects, A_SEARCH_FIELD))
            // (in the sidebar, as big as New's + beside it)
            .child(if side { icon("magnifyingglass").color(p.text) } else { icon("magnifyingglass").size(TypeStyle::Title3.size()).color(p.text) })
            .tooltip(next_ui::tip(format!("{PROMPT} ({keys})")))
            .on_click(cx.listener(|r, _, window, cx| {
                cx.stop_propagation();
                r.search_focus(window, cx);
            }))
    }

    /// Go to, over the chips: its heading, then its rows (a face for a person or a DM, else the kind's symbol; the words,
    /// then where or what it is, an action's keys). The row the keys are on has the accent; with the keys in the bar,
    /// its first row has the accent's tint and ↩, for that's where ↩ goes (the highlight's while the window isn't key:
    /// `search_pick_lit`).
    fn search_go_element(&self, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let s = &self.search;
        if s.go.is_empty() {
            return None;
        }
        let next_tint = alpha(if self.search_pick_lit() { p.accent } else { p.highlight }, Fill::CHIP);
        let (channels, me, people) = {
            let b = self.board.borrow();
            (b.channels(), b.me(), b.members())
        };
        let picture = |m: &next_board::Member| next_board::files::member_picture(&*self.board.borrow(), m.avatar_url.as_deref());
        let rows = s.go.iter().enumerate().map(|(pos, item)| {
            let keys_here = s.go_at == Some(pos);
            let next = keys_here || (s.go_at.is_none() && s.picked.is_none() && pos == 0);
            let detail = match &item.target {
                super::jump::Target::Action(id) => self.keys.keys(id).first().map(|k| k.symbol()).unwrap_or_default(),
                _ => item.detail.clone(),
            };
            let ink = if keys_here { p.ink } else { p.text };
            let quiet = if keys_here { alpha(p.ink, 0.8) } else { p.dim };
            let it = item.clone();
            div()
                .id(("search-go", pos))
                .relative()
                .flex()
                .items_center()
                .gap(pt(Space::S + 1.))
                .mx(pt(GO_X))
                .px(pt(GO_X))
                .py(pt(GO_Y))
                .rounded(pt(GO_RADIUS))
                .cursor_pointer()
                .typed(TypeStyle::Body, p)
                .text_color(ink)
                .when(keys_here, |d| d.bg(p.accent))
                .when(next && !keys_here, |d| d.bg(next_tint))
                .when(!next, |d| d.hover(|d| d.bg(alpha(p.text, Fill::HOVER_TARGET))))
                .child(track(&self.rects, A_SEARCH_GO + 1 + pos as u64))
                .child(super::jump::mark(item, GO_MARK, if keys_here { p.ink } else { p.dim }, (&channels, &me, &people), &picture, p))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_baseline()
                        .gap(pt(Space::S))
                        .child(div().min_w_0().truncate().child(item.title.clone()))
                        .child(div().flex_none().typed(TypeStyle::Callout, p).text_color(quiet).child(detail)),
                )
                .when(next, |d| d.child(div().flex_none().typed(TypeStyle::Callout, p).font_weight(FontWeight::SEMIBOLD).text_color(quiet).child("\u{21A9}")))
                .on_click(cx.listener(move |r, _, window, cx| r.search_go_item(&it, window, cx)))
        });
        Some(
            div()
                .flex_none()
                .relative()
                .w_full()
                .flex()
                .flex_col()
                .gap(pt(1.))
                .pb(pt(Space::S))
                .child(track(&self.rects, A_SEARCH_GO))
                .child(div().px(pt(ROW_LEAD)).pt(pt(Space::S)).pb(pt(Space::XS)).typed(TypeStyle::Caption, p).font_weight(FontWeight::SEMIBOLD).text_color(p.dim).child("Go to"))
                .children(rows)
                .into_any_element(),
        )
    }

    /// The key line at the column's foot, in the bar's tint with a line over it (Jump To's sheet had one): ↑↓ move, ↩
    /// open, esc clear (esc close with the bar empty), and Keyboard Shortcuts' keys for every key. It wraps rather than
    /// cut a word off.
    fn search_keys_element(&self, p: &Palette) -> AnyElement {
        let esc = if self.searching() { "esc clear" } else { "esc close" };
        let every = self.keys.keys("view.shortcuts").first().map(|k| format!("{} every key", k.symbol())).unwrap_or_else(|| "\u{2318}/ every key".into());
        let caption = |words: String| div().flex_none().whitespace_nowrap().typed(TypeStyle::Caption, p).font_weight(FontWeight::MEDIUM).text_color(p.dim).child(words);
        div()
            .relative()
            .flex_none()
            .w_full()
            .flex()
            .flex_wrap()
            .gap_x(pt(KEYS_GAP))
            .px(pt(ROW_LEAD))
            .py(pt(Space::S))
            .border_t_1()
            .border_color(p.edge)
            .bg(alpha(p.highlight, Fill::BAR.of(p)))
            .child(track(&self.rects, A_SEARCH_KEYS))
            .children(KEY_LINE.iter().map(|w| caption(w.to_string())))
            .child(caption(esc.to_string()))
            .child(caption(every))
            .into_any_element()
    }

    /// The key line's words for VoiceOver.
    pub fn search_keys_words(&self) -> String {
        let every = self.keys.keys("view.shortcuts").first().map(|k| k.symbol()).unwrap_or_else(|| "\u{2318}/".into());
        let esc = if self.searching() { "Escape clears" } else { "Escape closes" };
        format!("Keys: up and down arrows move, Return opens, {esc}, {every} shows every key")
    }

    /// The middle column under its toolbar while searching: Go to, the filter chips, a failed refresh over what's shown,
    /// then the results in their sections, or why there are none, and the key line. With the bar empty, Go to alone.
    pub(super) fn search_column(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx).clone();
        let me = cx.entity();
        let s = &self.search;
        if !self.searching() {
            return div()
                .flex_1()
                .min_h_0()
                .w_full()
                .flex()
                .flex_col()
                .child(div().id("search-browse").flex_1().min_h_0().w_full().overflow_y_scroll().children(self.search_go_element(&p, cx)))
                .child(self.search_keys_element(&p))
                .into_any_element();
        }
        let body = match (&s.hits, &s.failed) {
            (None, Some((why, offline))) => self.search_failed(&p, &LoadFailure::of(why, *offline), cx),
            (None, None) => loading(&p),
            (Some(hits), _) if hits.is_empty() => {
                let words = if s.shown_for.is_empty() { s.asked.clone() } else { s.shown_for.clone() };
                unavailable(&p, "magnifyingglass", &format!("No Results for \u{201c}{words}\u{201d}"), "Check the spelling or try a new search.")
                    .into_any_element()
            }
            (Some(_), _) => list(s.list.clone(), move |ix, _, cx| me.update(cx, |r, cx| r.search_line(ix, cx))).size_full().into_any_element(),
        };
        div()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col()
            .children(self.search_go_element(&p, cx))
            .child(self.search_chips(&p, cx))
            .children(s.hits.as_ref().and(s.failed.as_ref()).map(|(why, offline)| self.search_stale(&p, why, *offline, cx)))
            .child(div().flex_1().min_h_0().w_full().child(body))
            .child(self.search_keys_element(&p))
            .into_any_element()
    }

    /// SearchChips over the results (SearchResultsView's top inset, 8 pt over and under it): the chips 8 pt apart, in
    /// from the column's sides as the rows' words are, onto as many lines as they need: a chip is never cut off, and one
    /// wider than the column on its own ends its words in "…". In the bar's tint, as the toolbar over it is
    /// (`.background(.bar)`).
    fn search_chips(&self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let members = self.board.borrow().members();
        let row: Vec<AnyElement> =
            chips(&self.search.asked).into_iter().enumerate().map(|(i, c)| self.search_chip_element(i, c, &members, p, cx)).collect();
        div()
            .id("search-chips")
            .relative()
            .flex_none()
            .w_full()
            .bg(alpha(p.highlight, Fill::BAR.of(p)))
            .py(pt(Space::S))
            .px(pt(ROW_LEAD))
            .flex()
            .flex_wrap()
            .items_center()
            .gap(pt(Space::S))
            .children(row)
            .into_any_element()
    }

    /// One chip (ChipLabel): its icon and words in the callout, an × on one that's on, a chevron on one that opens a
    /// menu; the accent's tint on one that's on, else the secondary's; the hover target's tint under the pointer and
    /// while its menu is open; its menu under it.
    fn search_chip_element(&self, ix: usize, chip: Chip, members: &[Member], p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let (title, symbol, on, opens) = chip.look(members);
        let open = matches!(chip, Chip::Menu(m) if self.search.chip_menu == Some(m));
        let menu = match chip {
            Chip::Menu(m) if open => Some(self.chip_menu_element(m, p, cx)),
            _ => None,
        };
        let ink = if on { p.accent } else { p.text };
        let small = TypeStyle::Callout.size() * CHIP_ICON;
        let label = div()
            .min_w_0()
            .flex()
            .items_center()
            .gap(pt(Space::XS))
            .px(pt(Space::S))
            .py(pt(Space::XS))
            .rounded(pt(Radius::CONTROL))
            .bg(alpha(if on { p.accent } else { p.dim }, Fill::CHIP))
            .typed(TypeStyle::Callout, p)
            .text_color(ink)
            .whitespace_nowrap()
            .child(icon(symbol).size(small).color(ink))
            .child(div().min_w_0().truncate().child(title))
            .when(on, |d| d.child(icon("xmark").size(small).weight(FontWeight::SEMIBOLD).color(ink)))
            .when(!on && opens, |d| d.child(icon("chevron.down").size(small).color(ink)));
        let hover = alpha(p.text, Fill::HOVER_TARGET);
        div()
            .id(chip.id())
            .relative()
            .flex_none()
            .max_w_full()
            .min_h(pt(CHIP_TARGET))
            .flex()
            .items_center()
            .rounded(pt(Radius::CHIP))
            .cursor_pointer()
            .hover(|d| d.bg(hover))
            .when(open, |d| d.bg(hover))
            .child(track(&self.rects, A_SEARCH_CHIP + ix as u64))
            .child(label)
            // under the chip, its left edge on the chip's (a pull-down's menu)
            .when_some(menu, |d, menu| d.child(div().absolute().left_0().top(relative(1.)).child(deferred(anchored().anchor(Corner::TopLeft).child(menu)).with_priority(1))))
            .on_click(cx.listener(move |r, _, _, cx| r.search_chip(&chip, cx)))
            .into_any_element()
    }

    /// A chip's menu, in Next's menu look (root.rs's New menu): its rows, and beside its More or Robots row, while the
    /// pointer's on it, that list. A row sets its filter; a click outside closes it.
    fn chip_menu_element(&self, menu: ChipMenu, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let rows = self.search_menu_rows(menu);
        let tint = alpha(p.accent, Fill::CHIP);
        let item = |id: (&'static str, usize), title: String| {
            let node = if id.0 == "search-chip-beside" { A_SEARCH_BESIDE } else { A_SEARCH_MENU } + 1 + id.1 as u64;
            div()
                .id(id)
                .relative()
                .child(track(&self.rects, node))
                .h(pt(MENU_ROW))
                .px(pt(Space::S))
                .flex()
                .items_center()
                .gap(pt(Space::S))
                .rounded(pt(Radius::CHIP))
                .cursor_pointer()
                .whitespace_nowrap()
                .hover(|d| d.bg(tint))
                .child(div().flex_1().child(title))
        };
        let open = self.search.chip_sub;
        let mut beside: Option<(usize, Vec<(String, Filter)>)> = None;
        let mut items: Vec<AnyElement> = vec![];
        for (n, row) in rows.into_iter().enumerate() {
            match row {
                MenuRow::Set(title, f) => items.push(
                    item(("search-chip-item", n), title)
                        // onto a row of its own: the list beside closes, as a menu's does
                        .on_hover(cx.listener(|r, hovering: &bool, _, cx| {
                            if *hovering && r.search.chip_sub.take().is_some() {
                                cx.notify();
                            }
                        }))
                        .on_click(cx.listener(move |r, _, _, cx| r.search_set(&f, cx)))
                        .into_any_element(),
                ),
                MenuRow::Sub(title, which, list) => {
                    let on = open == Some(which);
                    if on {
                        beside = Some((n, list));
                    }
                    items.push(
                        item(("search-chip-item", n), title)
                            .when(on, |d| d.bg(tint))
                            .child(icon("chevron.right").size(TypeStyle::Caption.size()).weight(FontWeight::SEMIBOLD).color(p.dim))
                            .on_hover(cx.listener(move |r, hovering: &bool, _, cx| {
                                if *hovering && r.search.chip_sub != Some(which) {
                                    r.search.chip_sub = Some(which);
                                    cx.notify();
                                }
                            }))
                            .on_click(cx.listener(move |r, _, _, cx| {
                                r.search.chip_sub = if r.search.chip_sub == Some(which) { None } else { Some(which) };
                                cx.notify();
                            }))
                            .into_any_element(),
                    );
                }
            }
        }
        let panel = |id: &'static str| {
            div()
                .id(id)
                .occlude()
                .relative()
                .children(crate::terminals::Terminals::cover())
                .flex_none()
                .flex()
                .flex_col()
                .min_w(pt(MENU_MIN))
                .p(pt(Space::XS))
                .rounded(pt(Radius::CONTROL))
                .border_1()
                .border_color(p.edge)
                .bg(p.top)
                .shadow_md()
                .typed(TypeStyle::Body, p)
                .font_weight(FontWeight::NORMAL)
                .text_color(p.text)
        };
        let beside = beside.map(|(n, list)| {
            let rows: Vec<AnyElement> = list
                .into_iter()
                .enumerate()
                .map(|(k, (title, f))| item(("search-chip-beside", k), title).on_click(cx.listener(move |r, _, _, cx| r.search_set(&f, cx))).into_any_element())
                .collect();
            // its first row level with the row that opened it
            panel("search-chip-beside")
                .relative()
                .child(track(&self.rects, A_SEARCH_BESIDE))
                .ml(pt(2.))
                .mt(pt(n as f32 * MENU_ROW))
                .max_h(pt(MENU_MAX))
                .overflow_y_scroll()
                .children(rows)
        });
        div()
            .mt(pt(Space::XS))
            .flex()
            .items_start()
            .on_mouse_down_out(cx.listener(move |r, _, _, cx| {
                r.search.close_chip_menu();
                r.search.chip_closed = Some((menu, Instant::now()));
                cx.notify();
            }))
            .child(panel("search-chip-menu").relative().child(track(&self.rects, A_SEARCH_MENU)).children(items))
            .children(beside)
            .into_any_element()
    }

    /// The open chip's menu's rows, as it draws them (and as VoiceOver reads and presses them, root.rs)
    pub(super) fn search_menu_rows(&self, menu: ChipMenu) -> Vec<MenuRow> {
        let b = self.board.borrow();
        menu_rows(menu, &b.members(), &b.me(), &b.channels(), jiff::Zoned::now().date())
    }

    /// The list beside the open menu's More or Robots row, while it's open: its rows' words and filters
    pub(super) fn search_beside(&self, rows: &[MenuRow]) -> Option<Vec<(String, Filter)>> {
        let open = self.search.chip_sub?;
        rows.iter().find_map(|r| match r {
            MenuRow::Sub(_, which, list) if *which == open => Some(list.clone()),
            _ => None,
        })
    }

    /// VoiceOver's press on a chip, on a row of the open chip's menu or on one of the list beside it (root.rs gives them
    /// their nodes): what a click on it does. False: no such chip or row now.
    pub(super) fn search_press(&mut self, id: u64, cx: &mut Context<Self>) -> bool {
        if (A_SEARCH_CHIP..A_SEARCH_MENU).contains(&id) {
            let Some(chip) = chips(&self.search.asked).into_iter().nth((id - A_SEARCH_CHIP) as usize) else { return false };
            self.search_chip(&chip, cx);
            return true;
        }
        let Some(menu) = self.search.chip_menu else { return false };
        let rows = self.search_menu_rows(menu);
        if id > A_SEARCH_BESIDE && id < A_SEARCH_END {
            let Some((_, f)) = self.search_beside(&rows).and_then(|l| l.into_iter().nth((id - A_SEARCH_BESIDE - 1) as usize)) else { return false };
            self.search_set(&f, cx);
            return true;
        }
        if id > A_SEARCH_MENU && id < A_SEARCH_BESIDE {
            match rows.into_iter().nth((id - A_SEARCH_MENU - 1) as usize) {
                Some(MenuRow::Set(_, f)) => self.search_set(&f, cx),
                Some(MenuRow::Sub(_, which, _)) => {
                    self.search.chip_sub = if self.search.chip_sub == Some(which) { None } else { Some(which) };
                    cx.notify();
                }
                None => return false,
            }
            return true;
        }
        false
    }

    /// LoadFailedView with Try Again, as the place lists have it (list.rs `load_failed`).
    fn search_failed(&self, p: &Palette, f: &LoadFailure, cx: &mut Context<Self>) -> AnyElement {
        let words = if f.offline { format!("{} It tries again by itself when you're back.", f.message) } else { f.message.clone() };
        unavailable(p, f.icon(), f.title(), &words).child(retry_button(p, cx)).into_any_element()
    }

    /// StaleBanner over results for earlier words (SearchResultsView's bottom inset): why, and Retry, as the place
    /// lists' (next_ui's `stale_banner`).
    fn search_stale(&self, p: &Palette, why: &str, offline: bool, cx: &mut Context<Self>) -> AnyElement {
        let me = cx.entity().downgrade();
        stale_banner("search-stale", why, offline, p, move |_, _, cx| {
            me.update(cx, |r, cx| {
                r.search_send(cx);
                cx.notify();
            })
            .ok();
        })
        .into_any_element()
    }

    /// One line of the list: a section's heading, or a result's row.
    fn search_line(&self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx).clone();
        match self.search.lines.get(ix) {
            // an inset list's section header (SearchResultsView's `Section`, `.listStyle(.inset)`): small, semibold,
            // quiet, with the list's line under it
            Some(Line::Heading(words)) => div()
                .relative()
                .w_full()
                .px(pt(ROW_LEAD))
                .pt(pt(if ix == 0 { Space::S } else { SECTION_GAP }))
                .pb(pt(HEADING_UNDER))
                .child(div().absolute().bottom_0().left(pt(ROW_LEAD)).right(pt(ROW_LEAD)).h(px(1.)).bg(p.edge))
                .typed(TypeStyle::Caption, &p)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(p.dim)
                .child(words.clone())
                .into_any_element(),
            Some(Line::Hit(i)) => self.search_row(*i, &p, cx),
            None => div().into_any_element(),
        }
    }

    /// Whether the search's pick (a result's, Go to's next row) is in the accent: while the column has the keys, or the
    /// bar has them in the key window (`bar_keys`), as Spotlight and Xcode's Open Quickly keep the row ↩ opens in the
    /// accent while their field has the keys. The highlight's only while the window isn't key, or the keys are elsewhere.
    pub fn search_pick_lit(&self) -> bool {
        self.bar_keys || self.keys_edge() == Some(Area::List)
    }

    /// A result's row, picked as a thread row is: the accent's tint while the search has the keys
    /// (`search_pick_lit`), else the highlight's.
    fn search_row(&self, ix: usize, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let Some(hit) = self.search.rows().get(ix) else { return div().into_any_element() };
        let words = words(&self.search.shown_for);
        let on = self.search.picked == Some(ix);
        let pick = alpha(if self.search_pick_lit() { p.accent } else { p.highlight }, Fill::CHIP);
        let inner = match hit {
            Hit::Task { task_ref, title, state, category } => task_row(task_ref, title, state, *category, &words, p),
            Hit::Thread { thread, title, channel, handle, name, agent, avatar, body, at, matches, .. } => {
                let channel = self.search_channel(channel);
                let who = if !handle.is_empty() && self.me.as_ref().is_some_and(|(_, me)| me == handle) { "You".to_string() } else { name.clone() };
                let picture = next_board::files::member_picture(&*self.board.borrow(), avatar.as_deref());
                thread_row(thread, title, &channel, handle, name, *agent, picture, &who, body, *at, *matches, &words, p)
            }
            Hit::File { name, path, kind, .. } => file_row(name, path, kind, p),
        };
        // the list's line under each row, from where its words start (a thread's after its face) to the column's inset
        let lead = match hit {
            Hit::Thread { .. } => ROW_LEAD + FACE + Space::M,
            _ => ROW_LEAD,
        };
        div()
            .id(("search-row", ix))
            .relative()
            .w_full()
            .px(pt(Shell::ROW_INSET))
            .pt(pt(if matches!(hit, Hit::Task { .. }) { TASK_OVER } else { ROW_OVER }))
            .pb(pt(ROW_UNDER))
            .cursor_pointer()
            .child(track(&self.rects, A_SEARCH_ROW + ix as u64))
            .child(div().absolute().bottom_0().left(pt(lead)).right(pt(ROW_LEAD)).h(px(1.)).bg(p.edge))
            .child(
                div()
                    .px(pt(Space::S - 2.))
                    .py(pt(Space::XS + 2.))
                    .rounded(pt(Radius::CONTROL))
                    .when(on, |d| d.bg(pick))
                    .when(!on && self.search.hovered == Some(ix), |d| d.bg(alpha(p.text, Fill::HOVER_TARGET)))
                    .child(inner),
            )
            .on_hover(cx.listener(move |r, hovering: &bool, _, cx| {
                let was = r.search.hovered;
                if *hovering {
                    r.search.hovered = Some(ix);
                } else if r.search.hovered == Some(ix) {
                    r.search.hovered = None;
                }
                if r.search.hovered != was {
                    cx.notify();
                }
            }))
            .on_click(cx.listener(move |r, _, window, cx| {
                window.focus(&r.focus);
                r.search_open(ix, cx);
                cx.notify();
            }))
            .into_any_element()
    }

    /// A channel's name, a direct message's people (never a # before it).
    fn search_channel(&self, id: &str) -> String {
        self.board.borrow().channel(id).map(|c| next_board::title(&c)).unwrap_or_default()
    }

    /// The middle column's signature while searching (columns.rs draws it only when this changes).
    pub(super) fn search_sig(&self) -> String {
        let s = &self.search;
        format!(
            "{}|{}|{}|{:?}|{:?}|{:?}|{:?}|{}|{:?}|{}|{:?}|{:?}|{:?}|{}",
            s.asked,
            s.shown_for,
            s.rows().len(),
            s.failed,
            s.picked,
            s.go,
            s.go_at,
            s.browsing,
            s.hovered,
            now() / 60,
            self.area,
            s.chip_menu,
            s.chip_sub,
            self.bar_keys
        )
    }
}

/// Try Again, in the ink under LoadFailedView's words: the words go to the board again.
fn retry_button(p: &Palette, cx: &mut Context<Root>) -> AnyElement {
    div()
        .id("search-try-again")
        .flex_none()
        .cursor_pointer()
        .mt(pt(Space::XS))
        .px(pt(Space::M))
        .py(pt(3.))
        .rounded(pt(Radius::CHIP))
        .bg(p.highlight)
        .text_color(p.top)
        .typed(TypeStyle::Callout, p)
        .child("Try Again")
        .on_click(cx.listener(|r, _, _, cx| {
            r.search_send(cx);
            cx.notify();
        }))
        .into_any_element()
}

/// SearchTaskRow: its chip (TaskChipLabel, ProjectBoard.swift:1090: its column's dot, the ref in the accent, "·", its
/// state, on the secondary's chip fill), then its title with the words that matched in bold.
fn task_row(task_ref: &str, title: &str, state: &str, category: i32, words: &[String], p: &Palette) -> AnyElement {
    // ColumnDot, as next-projects draws it: not started a dashed ring, to do a ring, in progress and in review filling in
    // the accent, done a green dot
    let dot = match category {
        1 | 2 => Some(("circle.dashed", p.dim)),
        3 => Some(("circle", p.dim)),
        4 => Some(("circle.lefthalf.filled", p.accent)),
        5 => Some(("circle.inset.filled", p.accent)),
        6 => Some(("circle.fill", p.done)),
        7 => Some(("xmark.circle", p.dim)),
        _ => None,
    };
    let chip = div()
        .flex_none()
        .flex()
        .items_center()
        .gap(pt(5.))
        .px(pt(7.))
        .py(pt(3.))
        .rounded(pt(Radius::CHIP))
        .bg(alpha(p.dim, Fill::CHIP))
        .typed(TypeStyle::Caption, p)
        .font_weight(FontWeight::MEDIUM)
        .when_some(dot, |d, (name, color)| d.child(icon(name).size(9.).weight(FontWeight::SEMIBOLD).color(color)))
        .child(div().font_weight(FontWeight::SEMIBOLD).text_color(p.accent).child(if task_ref.is_empty() { "Task".to_string() } else { task_ref.to_string() }))
        .when(!state.is_empty(), |d| d.child(div().text_color(p.faint).child("\u{b7}")).child(div().text_color(p.dim).child(state.to_string())));
    div()
        .flex()
        .flex_col()
        .gap(pt(4.))
        .child(div().flex().child(chip))
        .child(bold(title, words, 200, p).typed_bold(TypeStyle::Callout, p))
        .into_any_element()
}

/// SearchHitRow: the best post's face, the thread's title with its matches bold and when, "Who: what was said" with the
/// matches bold, then its channel, its number and how many posts matched.
#[allow(clippy::too_many_arguments)]
fn thread_row(thread: &str, title: &str, channel: &str, handle: &str, name: &str, agent: bool, picture: Option<std::path::PathBuf>, who: &str, body: &str, at: i64, matches: usize, words: &[String], p: &Palette) -> AnyElement {
    let number = grouped(thread.rsplit('_').next().unwrap_or(thread));
    let face = if handle.is_empty() {
        div().flex_none().size(pt(FACE)).rounded_full().bg(alpha(p.text, Fill::CHIP))
    } else {
        next_posts::post::face_with(handle, name, agent, picture, FACE, p)
    };
    let (snippet, ranges) = snippet(body, words, 220);
    let line = format!("{who}: ");
    let shift = line.len();
    let said = StyledText::new(format!("{line}{snippet}")).with_highlights(ranges.into_iter().map(|r| (r.start + shift..r.end + shift, strong(p))));
    let meta = div()
        .flex()
        .items_center()
        .gap(pt(Space::S))
        .typed(TypeStyle::Caption, p)
        .text_color(p.dim)
        .when(!channel.is_empty(), |d| d.child(div().min_w_0().truncate().child(channel.to_string())))
        .child(div().flex_none().mono(TypeStyle::Caption).child(format!("#{number}")))
        .when(matches > 1, |d| d.child(div().flex_none().child(format!("{matches} posts match"))));
    div()
        .flex()
        .items_start()
        .gap(pt(Space::M))
        .child(face)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(pt(3.))
                .child(
                    div()
                        .flex()
                        .items_start()
                        .gap(pt(6.))
                        .child(div().flex_1().min_w_0().line_clamp(2).child(bold(title, words, 200, p).typed_bold(TypeStyle::Callout, p)))
                        .when(at > 0, |d| d.child(div().flex_none().mono(TypeStyle::Caption).text_color(p.dim).whitespace_nowrap().child(ago(at, now())))),
                )
                .when(!body.is_empty(), |d| d.child(div().typed(TypeStyle::Callout, p).text_color(p.dim).line_clamp(2).child(said)))
                .child(meta),
        )
        .into_any_element()
}

/// A number's digits in threes, as Swift's `formatted()` writes it in English: 28818 → "28,818".
fn grouped(digits: &str) -> String {
    if !digits.bytes().all(|b| b.is_ascii_digit()) {
        return digits.to_string();
    }
    let n = digits.len();
    digits.chars().enumerate().fold(String::new(), |mut out, (i, c)| {
        if i > 0 && (n - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
        out
    })
}

/// A file that matched: its picture's place, its name and path, its kind.
fn file_row(name: &str, path: &str, kind: &str, p: &Palette) -> AnyElement {
    let symbol = match kind {
        "image" => "photo",
        "video" => "film",
        "audio" => "waveform",
        "page" => "doc.richtext",
        "document" => "doc.text",
        _ => "doc",
    };
    div()
        .flex()
        .items_center()
        .gap(pt(10.))
        .child(div().flex_none().size(pt(THUMB)).rounded(pt(5.)).bg(alpha(p.text, Fill::CHIP)).flex().items_center().justify_center().child(icon(symbol).size(16.).color(p.dim)))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(pt(2.))
                .child(div().typed(TypeStyle::Callout, p).font_weight(FontWeight::MEDIUM).text_color(p.text).truncate().child(name.to_string()))
                .child(div().typed(TypeStyle::Caption, p).text_color(p.dim).truncate().child(path.to_string())),
        )
        .when(!kind.is_empty(), |d| {
            d.child(div().flex_none().px(pt(5.)).py(pt(1.)).rounded(pt(4.)).bg(alpha(p.dim, Fill::CHIP)).typed(TypeStyle::Caption2, p).text_color(p.dim).child(kind.to_string()))
        })
        .into_any_element()
}

/// A match's look: bold, in the text's colour (BoardSearch.snippet's `.stronglyEmphasized` and `matchColor`).
fn strong(p: &Palette) -> HighlightStyle {
    HighlightStyle { font_weight: Some(FontWeight::BOLD), color: Some(p.text.into()), ..Default::default() }
}

/// Words with their matches bold, as one StyledText in a div of its own.
struct Bold(StyledText);

fn bold(text: &str, words: &[String], length: usize, p: &Palette) -> Bold {
    let (s, ranges) = snippet(text, words, length);
    Bold(StyledText::new(s).with_highlights(ranges.into_iter().map(|r| (r, strong(p)))))
}

impl Bold {
    /// a title's: the style's size, semibold, the text's colour
    fn typed_bold(self, style: TypeStyle, p: &Palette) -> gpui::Div {
        div().typed(style, p).font_weight(FontWeight::SEMIBOLD).text_color(p.text).child(self.0)
    }
}

// ---- the words (ios/MessageBoard/Support/Search.swift, BoardSearch)

const STOPWORDS: &[&str] = &[
    "a", "an", "and", "are", "as", "at", "be", "been", "but", "by", "can", "could", "did", "do", "does", "for", "from", "had", "has", "have", "how", "i",
    "if", "in", "into", "is", "it", "its", "me", "my", "no", "not", "of", "on", "or", "our", "so", "than", "that", "the", "their", "them", "then",
    "there", "these", "they", "this", "to", "was", "we", "were", "what", "when", "where", "which", "who", "why", "will", "with", "would", "you",
    "your",
];

/// The query without its filters (from:, in:, has:, is:, before:, after:), as BoardSearch.text.
pub fn text(query: &str) -> String {
    let mut out = query.to_string();
    for (at, _, _) in filter_spans(query).into_iter().rev() {
        out.replace_range(at, " ");
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

// ---- the filters (Search.swift's SearchFilter, and BoardSearch's filters, setting, clearing, removing and label)

/// the keys the board reads a filter by
const FILTER_KEYS: [&str; 6] = ["from", "in", "has", "is", "before", "after"];

/// One filter in the words: its key (from, in, has, is, before or after) and its value, without @ or #.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Filter {
    pub key: String,
    pub value: String,
}

impl Filter {
    pub fn new(key: &str, value: &str) -> Filter {
        Filter { key: key.to_string(), value: value.to_string() }
    }

    pub fn file() -> Filter {
        Filter::new("has", "file")
    }

    pub fn decision() -> Filter {
        Filter::new("is", "decision")
    }

    /// as it's written in the words: from:@james, in:ops, has:file; a value with a space in quotes
    pub fn token(&self) -> String {
        let v = if self.value.contains(' ') { format!("\"{}\"", self.value) } else { self.value.clone() };
        match self.key.as_str() {
            "from" => format!("from:@{v}"),
            "in" => format!("in:{v}"),
            key => format!("{key}:{v}"),
        }
    }

    pub fn is_file(&self) -> bool {
        self.key == "has" && ["file", "files", "attachment"].contains(&self.value.to_lowercase().as_str())
    }

    pub fn is_decision(&self) -> bool {
        self.key == "is" && self.value.eq_ignore_ascii_case("decision")
    }

    /// after: this many days before `today` (the board takes days as YYYY-MM-DD)
    pub fn since(days_ago: i64, today: jiff::civil::Date) -> Filter {
        let day = today.checked_sub(jiff::Span::new().days(days_ago)).unwrap_or(today);
        Filter::new("after", &day.to_string())
    }
}

/// Each filter written in `query`, in order: where it is (bytes), its key in lower case, its value as written. As
/// BoardSearch's pattern `(?<!\S)(from|in|has|is|before|after):("[^"]*"|\S+)`, any case: at a word's start, a value
/// in quotes (spaces and all) or up to the next space.
fn filter_spans(query: &str) -> Vec<(Range<usize>, String, String)> {
    let mut out = vec![];
    let mut at = 0;
    let mut word_start = true;
    while let Some(c) = query[at..].chars().next() {
        if word_start
            && !c.is_whitespace()
            && let Some((key, value, len)) = filter_at(&query[at..])
        {
            out.push((at..at + len, key, value));
            at += len;
            word_start = false;
            continue;
        }
        word_start = c.is_whitespace();
        at += c.len_utf8();
    }
    out
}

/// The filter `s` starts with, if it does: its key in lower case, its value as written, and how long it is (bytes).
fn filter_at(s: &str) -> Option<(String, String, usize)> {
    let colon = s.find(':')?;
    let key = s[..colon].to_ascii_lowercase();
    if !FILTER_KEYS.contains(&key.as_str()) {
        return None;
    }
    let rest = &s[colon + 1..];
    let len = match rest.strip_prefix('"').and_then(|r| r.find('"')) {
        Some(close) => close + 2,
        None => rest.find(char::is_whitespace).unwrap_or(rest.len()),
    };
    (len > 0).then(|| (key, rest[..len].to_string(), colon + 1 + len))
}

/// The filters in the words, in the order they're written; a key written twice keeps its last value, as the board does
/// (BoardSearch.filters).
pub fn filters(query: &str) -> Vec<Filter> {
    let mut out: Vec<Filter> = vec![];
    for (_, key, value) in filter_spans(query) {
        let value = value.trim_matches('"').trim_start_matches(['@', '#']);
        if value.is_empty() {
            continue;
        }
        out.retain(|f| f.key != key);
        out.push(Filter { key, value: value.to_string() });
    }
    out
}

/// The words without the filter for `key` (BoardSearch.removing).
pub fn removing(key: &str, query: &str) -> String {
    let mut out = query.to_string();
    for (at, k, _) in filter_spans(query).into_iter().rev() {
        if k == key {
            out.replace_range(at, "");
        }
    }
    out.split(' ').filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ")
}

/// The words with `f` on: any other value for its key comes out, and it goes on the end, followed by a space for typing
/// on (BoardSearch.setting).
pub fn setting(f: &Filter, query: &str) -> String {
    let rest = removing(&f.key, query);
    format!("{}{} ", if rest.is_empty() { String::new() } else { format!("{rest} ") }, f.token())
}

/// The words with the filter for `key` taken out, followed by a space for typing on, unless that leaves nothing
/// (BoardSearch.clearing).
pub fn clearing(key: &str, query: &str) -> String {
    let rest = removing(key, query);
    if rest.is_empty() { rest } else { format!("{rest} ") }
}

/// What a chip that's on says: "Since 25 Sep", "Files", "From James", "In #board-eng" (BoardSearch.label).
pub fn label(f: &Filter, members: &[Member]) -> String {
    if f.is_file() {
        return "Files".into();
    }
    if f.is_decision() {
        return "Decisions".into();
    }
    match f.key.as_str() {
        "from" => match members.iter().find(|m| m.handle.eq_ignore_ascii_case(&f.value)) {
            Some(m) => format!("From {}", m.name),
            None => format!("From @{}", f.value),
        },
        "in" => format!("In #{}", f.value),
        "after" | "before" => match f.value.parse::<jiff::civil::Date>() {
            Ok(d) => format!("{} {}", if f.key == "after" { "Since" } else { "Before" }, d.strftime("%-d %b")),
            Err(_) => f.token(),
        },
        _ => f.token(),
    }
}

/// A chip's menu: From, In or Date (SearchChips' menus).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChipMenu {
    From,
    In,
    Date,
}

/// A list inside a chip's menu, beside it (SearchChips' nested Menus): From's More and Robots, In's More.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChipSub {
    More,
    Robots,
}

/// One chip in the row, as SearchChips.row lays them out.
#[derive(Clone, Debug, PartialEq)]
pub enum Chip {
    /// a menu, none of its filters on
    Menu(ChipMenu),
    /// Files or Decisions, on or off
    Toggle { filter: Filter, on: bool },
    /// a filter that's on: a click takes it out
    On(Filter),
}

impl Chip {
    /// its words, its icon, whether it's on, whether it opens a menu
    pub(crate) fn look(&self, members: &[Member]) -> (String, &'static str, bool, bool) {
        match self {
            Chip::Menu(ChipMenu::From) => ("From".into(), "person", false, true),
            Chip::Menu(ChipMenu::In) => ("In".into(), "number", false, true),
            Chip::Menu(ChipMenu::Date) => ("Date".into(), "calendar", false, true),
            Chip::Toggle { filter, on } if filter.is_file() => ("Files".into(), "paperclip", *on, false),
            Chip::Toggle { on, .. } => ("Decisions".into(), "hand.point.up.left", *on, false),
            Chip::On(f) => {
                let symbol = match f.key.as_str() {
                    "from" => "person",
                    "in" => "number",
                    "after" => "calendar",
                    _ => "line.3.horizontal.decrease",
                };
                (label(f, members), symbol, true, false)
            }
        }
    }

    /// its element's id, the Swift app's accessibility identifier: search-chip-from, search-chip-has, search-chip-date
    pub(crate) fn id(&self) -> SharedString {
        match self {
            Chip::Menu(ChipMenu::From) => "search-chip-from".into(),
            Chip::Menu(ChipMenu::In) => "search-chip-in".into(),
            Chip::Menu(ChipMenu::Date) => "search-chip-date".into(),
            Chip::Toggle { filter, .. } | Chip::On(filter) => format!("search-chip-{}", filter.key).into(),
        }
    }
}

/// The chips for the words (SearchChips.row): From, In, Files, Decisions and Date, each a filter that's on in its place
/// when one is; then a chip for each other filter, as typed.
pub fn chips(query: &str) -> Vec<Chip> {
    let on = filters(query);
    let find = |key: &str| on.iter().find(|f| f.key == key).cloned();
    let mut out = vec![
        find("from").map_or(Chip::Menu(ChipMenu::From), Chip::On),
        find("in").map_or(Chip::Menu(ChipMenu::In), Chip::On),
        Chip::Toggle { filter: Filter::file(), on: on.iter().any(Filter::is_file) },
        Chip::Toggle { filter: Filter::decision(), on: on.iter().any(Filter::is_decision) },
        find("after").map_or(Chip::Menu(ChipMenu::Date), Chip::On),
    ];
    let slotted = |f: &Filter| matches!(f.key.as_str(), "from" | "in" | "after") || f.is_file() || f.is_decision();
    out.extend(on.iter().filter(|f| !slotted(f)).cloned().map(Chip::On));
    out
}

/// A row of a chip's menu: one that sets a filter, or one with a list beside it.
#[derive(Clone, Debug, PartialEq)]
pub enum MenuRow {
    Set(String, Filter),
    Sub(String, ChipSub, Vec<(String, Filter)>),
}

fn is_robot(m: &Member) -> bool {
    m.kind.as_known() == Some(next_board::pb::member::Kind::KIND_ROBOT)
}

/// A chip's menu, as SearchChips builds it. From: Me, then the four people and agents seen most recently, everyone else
/// under More, robots under Robots (EXT-83). In: the five channels with the newest posts, the rest under More. Date:
/// Today, Past week, Past month.
pub fn menu_rows(menu: ChipMenu, members: &[Member], me: &str, channels: &[Channel], today: jiff::civil::Date) -> Vec<MenuRow> {
    let by_name = |list: &mut Vec<&Member>| list.sort_by(|a, b| a.name.cmp(&b.name));
    let from = |m: &Member| (m.name.clone(), Filter::new("from", &m.handle));
    let place = |c: &Channel| {
        let name = c.name.clone().unwrap_or_default();
        (name.clone(), Filter::new("in", &name))
    };
    let set = |(title, f): (String, Filter)| MenuRow::Set(title, f);
    match menu {
        ChipMenu::From => {
            let others: Vec<&Member> = members.iter().filter(|m| !is_robot(m) && m.handle != me).collect();
            let mut recent = others.clone();
            recent.sort_by_key(|m| Reverse(m.last_seen_at.as_option().map_or(0, |t| t.seconds)));
            recent.truncate(4);
            let mut rest: Vec<&Member> = others.into_iter().filter(|m| !recent.iter().any(|r| r.id == m.id)).collect();
            by_name(&mut rest);
            let mut robots: Vec<&Member> = members.iter().filter(|m| is_robot(m)).collect();
            by_name(&mut robots);
            let mut rows: Vec<MenuRow> = vec![];
            if !me.is_empty() {
                rows.push(MenuRow::Set("Me".into(), Filter::new("from", me)));
            }
            rows.extend(recent.into_iter().map(|m| set(from(m))));
            if !rest.is_empty() {
                rows.push(MenuRow::Sub("More".into(), ChipSub::More, rest.into_iter().map(from).collect()));
            }
            if !robots.is_empty() {
                rows.push(MenuRow::Sub("Robots".into(), ChipSub::Robots, robots.into_iter().map(from).collect()));
            }
            rows
        }
        ChipMenu::In => {
            let mut all: Vec<&Channel> = channels.iter().filter(|c| !next_board::is_dm(c) && c.name.is_some()).collect();
            all.sort_by_key(|c| Reverse(c.last_post_at.as_option().map_or(0, |t| t.seconds)));
            let mut rest = all.split_off(all.len().min(5));
            rest.sort_by(|a, b| a.name.cmp(&b.name));
            let mut rows: Vec<MenuRow> = all.into_iter().map(|c| set(place(c))).collect();
            if !rest.is_empty() {
                rows.push(MenuRow::Sub("More".into(), ChipSub::More, rest.into_iter().map(place).collect()));
            }
            rows
        }
        ChipMenu::Date => [("Today", 0), ("Past week", 7), ("Past month", 30)]
            .into_iter()
            .map(|(title, days)| MenuRow::Set(title.into(), Filter::since(days, today)))
            .collect(),
    }
}

/// The words to show in bold (BoardSearch.words): the query's text, lower case, without filters or small words.
pub fn words(query: &str) -> Vec<String> {
    text(query)
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.chars().count() >= 2 && !STOPWORDS.contains(w))
        .map(str::to_string)
        .collect()
}

/// A word without its ending, so "deploys" finds "deployed" (BoardSearch.stem).
pub fn stem(word: &str) -> String {
    let w = word.to_lowercase();
    let n = w.chars().count();
    if w.ends_with("ies") && n > 4 {
        return format!("{}y", &w[..w.len() - 3]);
    }
    for suffix in ["ing", "ed", "es", "s"] {
        if w.ends_with(suffix) && n - suffix.len() >= 3 {
            return w[..w.len() - suffix.len()].to_string();
        }
    }
    w
}

/// Whether a word is one of the words searched for: it starts with one (typing as you go), or it's another form of one
/// (BoardSearch.matches).
pub fn matches(word: &str, words: &[String]) -> bool {
    let w = word.to_lowercase();
    words.iter().any(|t| w.starts_with(t.as_str()) || w.starts_with(&stem(t)) || stem(&w) == stem(t))
}

/// A post as one plain line (BoardSearch.flatten), as the thread list has it.
fn flatten_line(body: &str) -> String {
    super::list::flatten(body)
}

/// The part of `body` around the first word that matched (from the start if that's near it), at most `length`
/// characters, with "…" where it's cut; and the byte ranges of every match in it (BoardSearch.snippet).
pub fn snippet(body: &str, words: &[String], length: usize) -> (String, Vec<Range<usize>>) {
    let plain = flatten_line(body);
    let chars: Vec<(usize, char)> = plain.char_indices().collect();
    // the words, as char positions
    let mut spans: Vec<Range<usize>> = vec![];
    let mut i = 0;
    while i < chars.len() {
        if !chars[i].1.is_alphanumeric() {
            i += 1;
            continue;
        }
        let mut j = i;
        while j < chars.len() && chars[j].1.is_alphanumeric() {
            j += 1;
        }
        spans.push(i..j);
        i = j;
    }
    let byte = |c: usize| chars.get(c).map_or(plain.len(), |(b, _)| *b);
    let hits: Vec<Range<usize>> = if words.is_empty() { vec![] } else { spans.iter().filter(|r| matches(&plain[byte(r.start)..byte(r.end)], words)).cloned().collect() };
    let mut start = 0;
    if let Some(first) = hits.first()
        && first.start > 60
    {
        // a few words before it, so it reads in context
        let back = first.start - 40;
        start = spans.iter().find(|r| r.start >= back).map_or(first.start, |r| r.start);
    }
    let end = (start + length).min(chars.len());
    let mut out = String::new();
    if start > 0 {
        out.push('\u{2026}');
    }
    let base = out.len();
    let from = byte(start);
    out.push_str(&plain[from..byte(end)]);
    let ranges = hits.iter().filter(|r| r.start >= start && r.end <= end).map(|r| base + byte(r.start) - from..base + byte(r.end) - from).collect();
    if end < chars.len() {
        out.push('\u{2026}');
    }
    (out, ranges)
}

// ---- what the board found

/// What the board has for `query`: its results as rows (None until it answers), and how far it got. Tasks first (a ref
/// typed whole is the first of them), then each thread with its best post (the first of its matches: core gives them
/// best first) and how many matched, then files, as SearchResultsView's sections.
pub fn found(b: &dyn Board, query: &str) -> (Option<Vec<Hit>>, ListLoad) {
    let load = b.search_load(query);
    let Some(r) = b.search_results(query) else { return (None, load) };
    // each task's column, from the board's own record of it (core's search answer names its state only)
    let category = |id: &str| -> i32 {
        b.projects()
            .iter()
            .flat_map(|p| b.tasks(&p.id))
            .find(|t| t.id == id)
            .and_then(|t| t.work.as_option().and_then(|w| w.state.as_option()).map(|s| s.category.to_i32()))
            .unwrap_or(0)
    };
    let mut out: Vec<Hit> =
        r.tasks.iter().map(|t| Hit::Task { task_ref: t.task_ref.clone(), title: t.title.clone(), state: t.state.clone(), category: category(&t.id) }).collect();
    let people = b.members();
    for t in &r.threads {
        let best = t.post_ids.first().and_then(|id| r.posts.iter().find(|p| &p.id == id));
        out.push(Hit::Thread {
            thread: t.id.clone(),
            title: t.title.clone(),
            channel: t.channel.clone(),
            post: best.map(|p| p.id.clone()),
            handle: best.map(|p| p.author.clone()).unwrap_or_default(),
            name: best.map(|p| p.author_name.clone()).unwrap_or_default(),
            agent: best.is_some_and(|p| p.agent),
            avatar: best.and_then(|p| people.iter().find(|m| m.handle == p.author)).and_then(|m| m.avatar_url.clone()),
            body: best.map(|p| p.text.clone()).unwrap_or_default(),
            at: best.map_or(0, |p| p.at),
            matches: t.post_ids.len(),
        });
    }
    // core's file summary has no path: the board's own record of the file has it, when it's read one
    out.extend(r.files.iter().map(|f| Hit::File { id: f.id.clone(), name: f.name.clone(), path: b.file(&f.id).map(|x| x.path).unwrap_or_default(), kind: f.kind.clone() }));
    (Some(out), load)
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::TestAppContext;

    /// The band gives the bar its floor and the room at both ends, or the bar goes to the list column: 304 pt at any
    /// zoom, so at 200% (a rem of 32 px) the Air's window leaves the band ~187 pt and the bar moves.
    #[test]
    fn the_bar_fits_a_band_with_its_floor_and_room_at_both_ends() {
        let need = Shell::SEARCH_BAR_MIN + 2. * Shell::SEARCH_BAR_ROOM;
        assert_eq!(need, 304.);
        assert!(bar_fits(need, 16., 0.) && !bar_fits(need - 1., 16., 0.), "100%: 304 px fits, 303 doesn't");
        assert!(bar_fits(2. * need, 32., 0.) && !bar_fits(need, 32., 0.), "200%: twice the px");
        // the Air at 200%: 1470 px less the sidebar's 228 pt and the list's 320, 2 px a pt
        assert!(!bar_fits(1470. - (228. + 320.) * 2., 32., 0.), "the Air at 200%: no room in the band");
        assert!(bar_fits(1470. - (228. + 320.), 16., 0.), "the Air at 100%: room");
        // a screen's title shorter than the room changes nothing; a longer one takes its words and a gap at both ends
        assert_eq!(bar_room(16., 40.), Shell::SEARCH_BAR_ROOM, "a short title: the room as it is");
        assert_eq!(bar_room(16., 100.), 108., "a long title: its words and 8 pt");
        assert_eq!(bar_room(32., 200.), 216., "at 200%: the gap's twice too");
        assert!(bar_fits(160. + 2. * 108., 16., 100.) && !bar_fits(160. + 2. * 108. - 1., 16., 100.), "the floor between the rooms");
    }

    /// Words in the field go to the board once typing pauses, and what it found shows in the middle column: tasks,
    /// threads, files, in that order. A thread's result opens it; ⎋ empties the field and the place's list is back.
    #[gpui::test]
    fn words_in_the_field_show_what_the_board_found_and_a_thread_result_opens_it(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "day"));
        let (root, cx) = cx.add_window_view(|window, cx| Root::new(next_board::fixture(), next_theme::settings::Settings::default(), window, cx));
        root.update(cx, |r, cx| {
            r.search.field.update(cx, |f, cx| f.set_text("release", cx));
            r.search_typed(cx);
        });
        assert!(root.read_with(cx, |r, _| r.searching() && r.search.hits.is_none()), "asked, waiting out the pause");
        cx.executor().advance_clock(PAUSE * 2);
        cx.run_until_parked();
        let (thread, ix) = root.read_with(cx, |r, _| {
            assert_eq!(r.search.shown_for, "release");
            let kinds: Vec<u8> = r.search.rows().iter().map(|h| match h {
                Hit::Task { .. } => 0,
                Hit::Thread { .. } => 1,
                Hit::File { .. } => 2,
            }).collect();
            assert!(kinds.windows(2).all(|w| w[0] <= w[1]), "tasks, threads, files: {kinds:?}");
            let ix = r.search.rows().iter().position(|h| matches!(h, Hit::Thread { .. })).expect("the fixture has threads about releases");
            let Hit::Thread { thread, .. } = &r.search.rows()[ix] else { unreachable!() };
            (thread.clone(), ix)
        });
        root.update(cx, |r, cx| r.search_open(ix, cx));
        assert_eq!(root.read_with(cx, |r, _| r.current_thread()), Some(thread), "its thread opens");
        root.update_in(cx, |r, window, cx| r.search_escape(window, cx));
        assert!(root.read_with(cx, |r, cx| !r.searching() && r.search.field.read(cx).value().is_empty()), "⎋ empties the field");
    }

    /// ⌘K on an empty bar: Go to alone, Jump To's rows for nothing typed (the Inbox first), the column the bar's; words
    /// typed take it over; Esc on the empty bar closes it, and the place's list is back.
    #[gpui::test]
    fn the_empty_bar_with_the_keys_goes_to_the_inbox_then_channels(cx: &mut TestAppContext) {
        use super::super::jump::Target;
        cx.update(|cx| {
            next_theme::install(cx, "day");
            next_ui::text_input::bind_keys(cx);
        });
        let (root, cx) = cx.add_window_view(|window, cx| Root::new(next_board::fixture(), next_theme::settings::Settings::default(), window, cx));
        root.update_in(cx, |r, window, cx| {
            window.focus(&r.focus);
            r.search_focus(window, cx);
        });
        root.read_with(cx, |r, _| {
            assert!(r.search.browsing && r.search_shown() && !r.searching(), "Go to alone, nothing typed");
            assert_eq!(r.search.go.first().map(|i| i.target.clone()), Some(Target::Inbox));
            assert!(r.search.go.len() > 1, "then channels");
        });
        cx.simulate_input("plan");
        cx.run_until_parked();
        root.read_with(cx, |r, _| assert!(r.searching() && r.search.go.first().is_some_and(|i| i.target == Target::Channel("ch_28818".into()))));
        root.update_in(cx, |r, window, cx| r.search_escape(window, cx));
        cx.run_until_parked();
        root.read_with(cx, |r, _| assert!(!r.searching() && r.search.browsing, "the words gone, the keys still in the bar: Go to alone again"));
        root.update_in(cx, |r, window, cx| r.search_escape(window, cx));
        root.read_with(cx, |r, _| assert!(!r.search_shown(), "Esc on the empty bar closes it"));
    }

    /// Go to's rows are the top of what Jump To finds for the words without their filters: a channel's name is its
    /// channel first, a task's ref typed whole its task, at most `GO_TO` of them; filters alone find nothing to go to.
    #[test]
    fn go_to_is_the_top_of_what_jump_to_finds_for_the_words() {
        use super::super::jump::Target;
        let b = next_board::fixture();
        let b = b.borrow();
        assert_eq!(go_rows(&*b, "planning").first().map(|i| i.target.clone()), Some(Target::Channel("ch_28818".into())));
        assert_eq!(go_rows(&*b, "vel-44 from:@james").first().map(|i| i.target.clone()), Some(Target::Task("VEL-44".into())));
        assert!(go_rows(&*b, "release").len() <= GO_TO && !go_rows(&*b, "release").is_empty());
        assert!(go_rows(&*b, "from:@james has:file").is_empty(), "filters alone: nowhere to go");
        assert!(!go_rows(&*b, "search").iter().any(|i| i.target == Target::Action("go.search".into())), "not Search the Board: the bar searches");
    }

    #[test]
    fn the_words_are_the_querys_without_filters_or_small_words() {
        assert_eq!(words("from:@james the Deploy in:#ops of releases"), ["deploy", "releases"]);
        assert_eq!(words("a"), Vec::<String>::new());
        assert_eq!(text("deploy has:file  after:2026-10-01 now"), "deploy now");
    }

    /// MacAppTests' testFiltersComeOutOfTheQuery, and the pattern's edges: any case, a quoted value, only at a word's
    /// start.
    #[test]
    fn filters_come_out_of_the_words_as_the_board_reads_them() {
        let q = "where did we deploy from:@Shipwright in:#board-eng has:file after:2026-09-25";
        assert_eq!(filters(q), [Filter::new("from", "Shipwright"), Filter::new("in", "board-eng"), Filter::file(), Filter::new("after", "2026-09-25")]);
        assert_eq!(text(q), "where did we deploy");
        assert_eq!(words(q), ["deploy"], "small words and filters aren't bolded");
        assert_eq!(filters("in:#a x in:#b email:x"), [Filter::new("in", "b")], "a key written twice keeps its last value; email:x isn't one");
        assert_eq!(filters(r#"From:"James Briggs" xin:#a in: has:"#), [Filter::new("from", "James Briggs")]);
        assert_eq!(text(r#"deploy from:"James Briggs" now"#), "deploy now", "a quoted value comes out whole");
        assert_eq!(filters(r#"from:"open"#), [Filter::new("from", "open")], "an unclosed quote: up to the next space");
    }

    /// MacAppTests' testChipsWriteAndTakeOutTheirFilter: a chip's filter goes on the end with a space for typing on, any
    /// other value for its key comes out, and taking the last one out leaves nothing.
    #[test]
    fn a_chip_writes_its_filter_into_the_words_and_takes_it_out() {
        assert_eq!(setting(&Filter::file(), ""), "has:file ");
        assert_eq!(setting(&Filter::new("from", "james"), "deploy from:@scene  later"), "deploy later from:@james ");
        assert_eq!(clearing("from", "deploy from:@james later"), "deploy later ");
        assert_eq!(clearing("is", "is:decision"), "");
        assert_eq!(removing("has", "x has:file y has:link"), "x y", "every value for the key");
        assert_eq!(Filter::new("in", "board-eng").token(), "in:board-eng");
        assert_eq!(Filter::new("from", "James Briggs").token(), r#"from:@"James Briggs""#);
        let week = Filter::since(7, jiff::civil::date(2026, 10, 2));
        assert_eq!(week.token(), "after:2026-09-25");
        assert_eq!(label(&week, &[]), "Since 25 Sep");
        assert_eq!(label(&Filter::new("before", "2026-10-01"), &[]), "Before 1 Oct");
        assert_eq!(label(&Filter::new("after", "soon"), &[]), "after:soon", "not a day: as written");
        assert_eq!(label(&Filter::new("has", "files"), &[]), "Files");
        assert_eq!(label(&Filter::decision(), &[]), "Decisions");
        assert_eq!(label(&Filter::new("from", "nobody"), &[]), "From @nobody");
        assert_eq!(label(&Filter::new("in", "ops"), &[]), "In #ops");
        let members = next_board::fixture().borrow().members();
        assert_eq!(label(&Filter::new("from", "Velocity"), &members), "From Velocity", "a member's name, by handle in any case");
    }

    #[test]
    fn the_chips_are_from_in_files_decisions_and_a_date_then_the_other_filters() {
        let off = |f: Filter| Chip::Toggle { filter: f, on: false };
        assert_eq!(chips("deploy"), [Chip::Menu(ChipMenu::From), Chip::Menu(ChipMenu::In), off(Filter::file()), off(Filter::decision()), Chip::Menu(ChipMenu::Date)]);
        assert_eq!(
            chips("deploy from:@james has:files before:2026-10-01 after:2026-09-25"),
            [
                Chip::On(Filter::new("from", "james")),
                Chip::Menu(ChipMenu::In),
                Chip::Toggle { filter: Filter::file(), on: true },
                off(Filter::decision()),
                Chip::On(Filter::new("after", "2026-09-25")),
                Chip::On(Filter::new("before", "2026-10-01")),
            ]
        );
        assert_eq!(chips("is:open").last(), Some(&Chip::On(Filter::new("is", "open"))), "is: that isn't a decision has a chip of its own");
    }

    #[test]
    fn from_lists_you_and_who_was_seen_last_with_the_rest_and_robots_beside_and_in_the_busiest_channels() {
        let b = next_board::fixture();
        let b = b.borrow();
        let today = jiff::civil::date(2026, 11, 10);
        let rows = menu_rows(ChipMenu::From, &b.members(), &b.me(), &b.channels(), today);
        assert_eq!(rows[0], MenuRow::Set("Me".into(), Filter::new("from", "james")));
        let set = rows.iter().filter(|r| matches!(r, MenuRow::Set(..))).count();
        assert_eq!(set, 5, "you, then four: {rows:?}");
        let subs: Vec<(&str, usize)> = rows.iter().filter_map(|r| if let MenuRow::Sub(t, _, l) = r { Some((t.as_str(), l.len())) } else { None }).collect();
        assert_eq!(subs, [("More", 3), ("Robots", 2)], "the fixture's three others past those four, and its two robots");
        assert!(rows.iter().all(|r| !matches!(r, MenuRow::Set(t, _) if t == "James")), "you're Me, not a name");
        let rows = menu_rows(ChipMenu::In, &b.members(), &b.me(), &b.channels(), today);
        assert!(rows.iter().filter(|r| matches!(r, MenuRow::Set(..))).count() <= 5);
        assert!(rows.iter().all(|r| match r {
            MenuRow::Set(t, f) => !t.starts_with('#') && f.key == "in",
            MenuRow::Sub(t, ..) => t == "More",
        }));
        let rows = menu_rows(ChipMenu::Date, &[], "", &[], today);
        assert_eq!(rows[1], MenuRow::Set("Past week".into(), Filter::new("after", "2026-11-03")));
    }

    /// A chip writes its filter into the field's words and the board is asked again; a filter's chip takes it out; From's
    /// menu opens, a click on its chip closes it, ⎋ too.
    #[gpui::test]
    fn a_chip_sets_its_filter_in_the_field_and_asks_again(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "day"));
        let (root, cx) = cx.add_window_view(|window, cx| Root::new(next_board::fixture(), next_theme::settings::Settings::default(), window, cx));
        root.update(cx, |r, cx| {
            r.search.field.update(cx, |f, cx| f.set_text("release", cx));
            r.search_typed(cx);
        });
        cx.executor().advance_clock(PAUSE * 2);
        cx.run_until_parked();
        root.update(cx, |r, cx| r.search_chip(&Chip::Toggle { filter: Filter::file(), on: false }, cx));
        assert_eq!(root.read_with(cx, |r, cx| (r.search.field.read(cx).value().to_string(), r.search.asked.clone())), ("release has:file ".to_string(), "release has:file".to_string()));
        cx.executor().advance_clock(PAUSE * 2);
        cx.run_until_parked();
        assert_eq!(root.read_with(cx, |r, _| r.search.shown_for.clone()), "release has:file", "asked again");
        assert!(root.read_with(cx, |r, _| chips(&r.search.asked).contains(&Chip::Toggle { filter: Filter::file(), on: true })));
        root.update(cx, |r, cx| r.search_chip(&Chip::Menu(ChipMenu::From), cx));
        assert_eq!(root.read_with(cx, |r, _| r.search.chip_menu), Some(ChipMenu::From));
        root.update(cx, |r, cx| r.search_chip(&Chip::Menu(ChipMenu::From), cx));
        assert_eq!(root.read_with(cx, |r, _| r.search.chip_menu), None, "its chip again closes it");
        root.update(cx, |r, cx| r.search_chip(&Chip::Menu(ChipMenu::From), cx));
        root.update_in(cx, |r, window, cx| r.search_escape(window, cx));
        assert!(root.read_with(cx, |r, cx| r.search.chip_menu.is_none() && r.searching() && !r.search.field.read(cx).value().is_empty()), "⎋ closes the menu, the words stay");
        root.update(cx, |r, cx| r.search_set(&Filter::new("from", "velocity"), cx));
        assert_eq!(root.read_with(cx, |r, cx| r.search.field.read(cx).value().to_string()), "release has:file from:@velocity ");
        root.update(cx, |r, cx| r.search_chip(&Chip::On(Filter::new("from", "velocity")), cx));
        assert_eq!(root.read_with(cx, |r, cx| r.search.field.read(cx).value().to_string()), "release has:file ");
        root.update(cx, |r, cx| {
            r.search_write("has:file ", cx);
            r.search_chip(&Chip::Toggle { filter: Filter::file(), on: true }, cx);
        });
        assert!(root.read_with(cx, |r, cx| !r.searching() && r.search.field.read(cx).value().is_empty()), "the last filter out: the place's list is back");
    }

    /// The chips are in the tree as the Mac app's are: buttons by its identifiers, one that's on selected and saying a
    /// press takes it out. VoiceOver's press opens From's menu, which is in the tree with its rows, and a press on a row
    /// sets its filter and closes it.
    #[gpui::test]
    fn the_chips_and_an_open_menu_are_in_the_tree_and_a_press_works_them(cx: &mut TestAppContext) {
        use next_ui::a11y::{self, Screen};
        use next_ui::accesskit::{Action, ActionRequest, Node, NodeId, Role, TreeId};
        cx.update(|cx| next_theme::install(cx, "day"));
        let (root, cx) = cx.add_window_view(|window, cx| {
            a11y::attach_untethered(window, cx, next_ui::APP_NAME);
            Root::new(next_board::fixture(), next_theme::settings::Settings::default(), window, cx)
        });
        cx.update(|_, cx| a11y::add_screen(cx, &root));
        let window = cx.update(|window, _| window.window_handle().window_id());
        root.update(cx, |r, cx| {
            r.search.field.update(cx, |f, cx| f.set_text("release has:file", cx));
            r.search_typed(cx);
        });
        cx.executor().advance_clock(PAUSE * 2);
        cx.run_until_parked();
        let tree = |cx: &mut gpui::VisualTestContext| {
            cx.update(|window, cx| window.draw(cx).clear());
            cx.update(|_, cx| a11y::nodes(cx, window))
        };
        let node = |nodes: &[(NodeId, Node)], id: u64| nodes.iter().find(|(n, _)| n.0 == id).map(|(_, n)| n.clone());
        let press = |cx: &mut gpui::VisualTestContext, id: u64| {
            let req = ActionRequest { action: Action::Click, target_tree: TreeId::ROOT, target_node: NodeId(id), data: None };
            cx.update(|_, cx| root.update(cx, |r, cx| r.act(&req, cx)))
        };

        let nodes = tree(cx);
        let from = node(&nodes, A_SEARCH_CHIP).expect("From's node");
        assert_eq!((from.role(), from.label(), from.author_id(), from.is_expanded()), (Role::Button, Some("From"), Some("search-chip-from"), Some(false)));
        let files = node(&nodes, A_SEARCH_CHIP + 2).expect("Files' node");
        assert_eq!((files.label(), files.author_id(), files.is_selected()), (Some("Files"), Some("search-chip-has"), Some(true)), "Files is on");
        assert!(node(&nodes, A_SEARCH_MENU).is_none(), "no menu yet");

        assert!(press(cx, A_SEARCH_CHIP), "From pressed");
        let nodes = tree(cx);
        assert_eq!(node(&nodes, A_SEARCH_CHIP).and_then(|n| n.is_expanded()), Some(true), "From's menu is open");
        let menu = node(&nodes, A_SEARCH_MENU).expect("From's menu in the tree");
        assert_eq!((menu.role(), menu.label()), (Role::Menu, Some("From")));
        let me = node(&nodes, A_SEARCH_MENU + 1).expect("its first row");
        assert_eq!((me.role(), me.label()), (Role::MenuItem, Some("Me")));
        assert_eq!(menu.children().first(), Some(&NodeId(A_SEARCH_MENU + 1)));

        assert!(press(cx, A_SEARCH_MENU + 1), "Me pressed");
        assert_eq!(root.read_with(cx, |r, cx| r.search.field.read(cx).value().to_string()), "release has:file from:@james ");
        let nodes = tree(cx);
        assert!(node(&nodes, A_SEARCH_MENU).is_none(), "the menu's closed");
        let on = node(&nodes, A_SEARCH_CHIP).expect("From's place");
        assert!(on.label().is_some_and(|l| l.starts_with("From ")), "From's chip names who: {:?}", on.label());
        assert_eq!((on.is_selected(), on.description()), (Some(true), Some("Removes this filter")));
        assert!(press(cx, A_SEARCH_CHIP), "a press on it");
        assert_eq!(root.read_with(cx, |r, cx| r.search.field.read(cx).value().to_string()), "release has:file ", "takes it out");
    }

    #[test]
    fn a_threads_number_has_its_thousands_marked() {
        assert_eq!(grouped("28818"), "28,818");
        assert_eq!(grouped("1234567"), "1,234,567");
        assert_eq!(grouped("999"), "999");
        assert_eq!(grouped("ch_x"), "ch_x", "not a number: as it is");
    }

    #[test]
    fn a_word_matches_by_its_start_or_another_form() {
        let w = words("deploys");
        assert!(matches("deployed", &w), "another form");
        assert!(matches("Deploys", &w));
        assert!(!matches("employ", &w));
        assert!(matches("deplo", &words("deplo")) && matches("deployment", &words("deplo")), "typing as you go");
        assert_eq!(stem("stories"), "story");
        assert_eq!(stem("is"), "is", "too short to lose an ending");
    }

    #[test]
    fn a_snippet_starts_near_its_first_match_with_every_match_marked() {
        let w = words("release");
        let (s, r) = snippet("Release 18 is **out**: the release notes are in [the page](https://x.y).", &w, 220);
        assert_eq!(s, "Release 18 is out: the release notes are in the page.");
        assert_eq!(r.iter().map(|r| &s[r.clone()]).collect::<Vec<_>>(), ["Release", "release"]);
        let long = format!("{} needle at the end", "word ".repeat(30));
        let (s, r) = snippet(&long, &words("needle"), 220);
        assert!(s.starts_with('\u{2026}'), "cut before, to read in context: {s}");
        assert_eq!(&s[r[0].clone()], "needle");
        let (s, _) = snippet(&"x".repeat(300), &words("x"), 220);
        assert!(s.ends_with('\u{2026}') && s.chars().count() == 221, "cut at its length");
    }
}
