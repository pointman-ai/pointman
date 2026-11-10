//! Search the board (VEL-67), as the Swift Mac app's: the "Search the board" field at the top of the sidebar
//! (MainWindow.swift's `.searchable(placement: .sidebar)`), and while it has words, what they found in the middle column
//! instead of the place's list (MainWindow.swift:213, ThreadListView.swift:1206 SearchResultsView): tasks, threads with
//! the words in bold, files. Loading, "No Results", failed with Try Again, and a refresh that failed over what's shown.
//! Typing waits for a 250 ms pause before the words go to the board; ↓ in the field gives the results the keys, ↩ opens
//! the top row (once the board answers, if it hasn't yet), ⎋ empties the field, then gives the keys back.
//!
//! The board's half is next-board's `search` (ask), `search_results` and `search_load` (what it has for the words):
//! core's SearchPosts on a live board, what the fixture holds on the fixture (next-board's search.rs).

use std::ops::Range;
use std::time::Duration;

use gpui::{
    AnyElement, Context, Entity, Focusable, FontWeight, HighlightStyle, IntoElement, Keystroke, ListAlignment, ListState,
    StyledText, Task, Window, div, list, prelude::*, px,
};
use next_board::{Board, ListLoad};
use next_theme::tokens::{Fill, Radius, Shell, Space, TypeStyle, Typed, alpha, pt};
use next_theme::{Palette, icon, palette};
use next_ui::text_input::{Changed, Escaped, TextInput};
use next_ui::{LoadFailure, stale_banner, track};

use super::list::{ago, loading, now, unavailable};
use super::{Area, Place, Root};

/// the field, and each result row by its place in the list
pub const A_SEARCH_FIELD: u64 = 65_000;
pub const A_SEARCH_ROW: u64 = 65_100;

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

/// One result: a task, a thread with its best post, or a file.
#[derive(Clone, Debug, PartialEq)]
pub enum Hit {
    /// a task that matched by its words (core's `items`; a ref typed whole is that task, first)
    /// `category`: its state's column (core's StateCategory: 1 triage … 7 dropped; 0 not known), for its chip's dot
    Task { task_ref: String, title: String, state: String, category: i32 },
    /// a thread that matched, with its best post (BoardSearch.hits): who wrote it, its words, when; how many matched
    Thread { thread: String, title: String, channel: String, post: Option<String>, handle: String, name: String, agent: bool, body: String, at: i64, matches: usize },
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
    /// ↩ in the field before the board answered: the top row opens once it does
    pub open_when_answered: bool,
    pub lines: Vec<Line>,
    pub list: ListState,
    /// the result under the pointer
    pub hovered: Option<usize>,
    pause: Option<Task<()>>,
}

impl Search {
    pub fn new(window: &mut Window, cx: &mut Context<Root>) -> Search {
        let field = cx.new(|cx| TextInput::new(cx, "Search the board").plain());
        cx.subscribe_in(&field, window, |r: &mut Root, _, _: &Changed, _, cx| r.search_typed(cx)).detach();
        cx.subscribe_in(&field, window, |r: &mut Root, _, _: &Escaped, window, cx| r.search_escape(window, cx)).detach();
        Search {
            field,
            asked: String::new(),
            hits: None,
            shown_for: String::new(),
            failed: None,
            picked: None,
            open_when_answered: false,
            lines: vec![],
            list: ListState::new(0, ListAlignment::Top, px(300.)),
            hovered: None,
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
        for (n, one, many, files) in [(tasks, "task", "tasks", false), (threads, "thread", "threads", false), (hits.len() - tasks - threads, "", "", true)] {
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
        self.open_when_answered = false;
        self.lines.clear();
        self.list.reset(0);
        self.hovered = None;
        self.pause = None;
    }
}

impl Root {
    /// Whether the middle column shows the search's results: the field has words.
    pub fn searching(&self) -> bool {
        !self.search.asked.is_empty()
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
        self.search.asked = words;
        self.search_send(cx);
        cx.notify();
    }

    /// ⌘F, or / in the sidebar or the list: the field takes the keys, its words selected, the sidebar shown.
    pub(super) fn search_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sidebar_shown = true;
        let field = self.search.field.clone();
        field.update(cx, |f, cx| {
            let n = f.value().len();
            f.select(0..n, cx);
        });
        window.focus(&field.focus_handle(cx));
        cx.notify();
    }

    /// ↓ in the field: the results take the keys, on the picked row or the top one.
    fn search_take_keys(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.searching() {
            return;
        }
        if self.search.picked.is_none() && !self.search.rows().is_empty() {
            self.search.picked = Some(0);
        }
        self.area = Area::List;
        window.focus(&self.focus);
        cx.notify();
    }

    /// ↩ in the field: the results take the keys and the top row opens, now or once the board answers what's typed.
    fn search_return(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.searching() {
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

    /// ⎋ in the field: its words go, and the place's list is back; with none, the keys go back to the sidebar.
    pub(super) fn search_escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let empty = self.search.field.read(cx).value().is_empty();
        if empty {
            self.area = Area::Sidebar;
            window.focus(&self.focus);
        } else {
            self.search.field.update(cx, |f, cx| f.set_text("", cx));
            self.search.clear();
        }
        cx.notify();
    }

    /// The keys while the field has them, or the results do. None: not the search's.
    pub(super) fn search_key(&mut self, ks: &Keystroke, window: &mut Window, cx: &mut Context<Self>) -> Option<bool> {
        let plain = ks.modifiers.number_of_modifiers() == 0;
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
        if !self.searching() || self.area != Area::List || self.shows_view() || !self.focus.is_focused(window) {
            return None;
        }
        let n = self.search.rows().len();
        let picked = self.search.picked;
        match (ks.key.as_str(), plain) {
            ("down" | "j", true) => self.search_pick(picked.map_or(0, |p| (p + 1).min(n.saturating_sub(1)))),
            ("up" | "k", true) => match picked {
                // ↑ from the top row: back to the field, as the Mac's list hands it back
                Some(0) | None if ks.key == "up" => {
                    let field = self.search.field.clone();
                    window.focus(&field.focus_handle(cx));
                }
                _ => self.search_pick(picked.map_or(0, |p| p.saturating_sub(1))),
            },
            ("enter" | "l" | "right", true) => {
                if let Some(p) = picked {
                    self.search_open(p, cx);
                }
            }
            ("escape", true) | ("/", true) => {
                let field = self.search.field.clone();
                window.focus(&field.focus_handle(cx));
            }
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
                let link = match post {
                    Some(post) => format!("messageboard://post/{post}"),
                    None => format!("messageboard://thread/{thread}"),
                };
                if !self.open_link(&link, cx) && !self.open_thread_found(&thread) {
                    self.status = format!("Couldn't find thread {} on this board", thread.trim_start_matches("thr_"));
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

    // ---- drawing

    /// The field at the sidebar's top, under its toolbar (the Mac's sidebar search field): a capsule on the sidebar's
    /// card, in from its sides as its rows' picks are, the magnifying glass, "Search the board"; ✕ while it has words.
    pub(super) fn search_field_element(&self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let has_words = !self.search.field.read(cx).value().is_empty();
        div()
            .flex_none()
            .mx(pt(Shell::ROW_INSET))
            .my(pt(Shell::SEARCH_FIELD_Y))
            .h(pt(Shell::SEARCH_FIELD))
            .px(pt(Shell::SEARCH_FIELD_X))
            .flex()
            .items_center()
            .gap(pt(Shell::SEARCH_FIELD_GAP))
            .rounded_full()
            .bg(alpha(p.highlight, Fill::SEARCH_FIELD.of(p)))
            .relative()
            .child(track(&self.rects, A_SEARCH_FIELD))
            .child(icon("magnifyingglass").size(TypeStyle::Body.size()).color(p.dim))
            .child(div().flex_1().min_w_0().typed(TypeStyle::Body, p).text_color(p.text).child(self.search.field.clone()))
            .when(has_words, |d| {
                d.child(
                    div()
                        .id("search-clear")
                        .flex_none()
                        .cursor_pointer()
                        .child(icon("xmark.circle.fill").size(TypeStyle::Body.size()).color(p.dim))
                        .on_click(cx.listener(|r, _, window, cx| {
                            r.search.field.update(cx, |f, cx| f.set_text("", cx));
                            r.search.clear();
                            let field = r.search.field.clone();
                            window.focus(&field.focus_handle(cx));
                            cx.notify();
                        })),
                )
            })
            .into_any_element()
    }

    /// The middle column under its toolbar while searching: a failed refresh over what's shown, then the results in
    /// their sections, or why there are none.
    pub(super) fn search_column(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx).clone();
        let me = cx.entity();
        let s = &self.search;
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
            .children(s.hits.is_some().then(|| s.failed.as_ref()).flatten().map(|(why, offline)| self.search_stale(&p, why, *offline, cx)))
            .child(div().flex_1().min_h_0().w_full().child(body))
            .into_any_element()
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

    /// A result's row, picked as a thread row is: the accent's tint while the list has the keys, else the highlight's.
    fn search_row(&self, ix: usize, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let Some(hit) = self.search.rows().get(ix) else { return div().into_any_element() };
        let words = words(&self.search.shown_for);
        let on = self.search.picked == Some(ix);
        let keys = self.area == Area::List;
        let pick = alpha(if keys { p.accent } else { p.highlight }, Fill::CHIP);
        let inner = match hit {
            Hit::Task { task_ref, title, state, category } => task_row(task_ref, title, state, *category, &words, p),
            Hit::Thread { thread, title, channel, handle, name, agent, body, at, matches, .. } => {
                let channel = self.search_channel(channel);
                let who = if !handle.is_empty() && self.me.as_ref().is_some_and(|(_, me)| me == handle) { "You".to_string() } else { name.clone() };
                thread_row(thread, title, &channel, handle, name, *agent, &who, body, *at, *matches, &words, p)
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

    /// A channel's name as SearchResultsView's `channel(_:)` gives it: "#pm-velocity", a direct message's title.
    fn search_channel(&self, id: &str) -> String {
        let b = self.board.borrow();
        match b.channels().iter().find(|c| c.id == id) {
            Some(c) if next_board::is_dm(c) => next_board::title(c),
            Some(c) => format!("#{}", next_board::title(c)),
            None => String::new(),
        }
    }

    /// The middle column's signature while searching (columns.rs draws it only when this changes).
    pub(super) fn search_sig(&self) -> String {
        let s = &self.search;
        format!("{}|{}|{}|{:?}|{:?}|{:?}|{}|{:?}", s.asked, s.shown_for, s.rows().len(), s.failed, s.picked, s.hovered, now() / 60, self.area)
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
fn thread_row(thread: &str, title: &str, channel: &str, handle: &str, name: &str, agent: bool, who: &str, body: &str, at: i64, matches: usize, words: &[String], p: &Palette) -> AnyElement {
    let number = grouped(thread.rsplit('_').next().unwrap_or(thread));
    let face = if handle.is_empty() {
        div().flex_none().size(pt(FACE)).rounded_full().bg(alpha(p.text, Fill::CHIP))
    } else {
        next_posts::post::face(handle, name, agent, FACE, p)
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
        if i > 0 && (n - i) % 3 == 0 {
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
    query
        .split_whitespace()
        .filter(|w| {
            let lower = w.to_lowercase();
            !["from:", "in:", "has:", "is:", "before:", "after:"].iter().any(|k| lower.starts_with(k) && lower.len() > k.len())
        })
        .collect::<Vec<_>>()
        .join(" ")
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

    #[test]
    fn the_words_are_the_querys_without_filters_or_small_words() {
        assert_eq!(words("from:@james the Deploy in:#ops of releases"), ["deploy", "releases"]);
        assert_eq!(words("a"), Vec::<String>::new());
        assert_eq!(text("deploy has:file  after:2026-10-01 now"), "deploy now");
    }

    #[test]
    fn a_threads_number_has_its_thousands_marked() {
        assert_eq!(grouped("28818"), "28,818");
        assert_eq!(grouped("1234567"), "1,234,567");
        assert_eq!(grouped("999"), "999");
        assert_eq!(grouped("thr_x"), "thr_x", "not a number: as it is");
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
