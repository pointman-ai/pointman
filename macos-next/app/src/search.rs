//! Search the board (VEL-67), as the Swift Mac app's: the "Search the board" field at the top of the sidebar
//! (MainWindow.swift's `.searchable(placement: .sidebar)`), and while it has words, what they found in the middle column
//! instead of the place's list (MainWindow.swift:213, ThreadListView.swift:1206 SearchResultsView): tasks, threads with
//! the words in bold, files. Loading, "No Results", failed with Try Again, and a refresh that failed over what's shown.
//! Typing waits for a 250 ms pause before the words go to the board; ↓ in the field gives the results the keys, ↩ opens
//! the top row (once the board answers, if it hasn't yet), ⎋ empties the field, then gives the keys back.
//!
//! The board's half (next-board's `search`, `search_results`, `search_load`) is vel29-term2's; until it lands, `found`
//! matches what the board already holds (`standin`), so this side can be drawn and tested. Only `found` changes then.

use std::ops::Range;
use std::time::Duration;

use gpui::{
    AnyElement, Context, Entity, FontWeight, HighlightStyle, IntoElement, Keystroke, ListAlignment, ListState, SharedString,
    StyledText, Task, Window, div, list, prelude::*, px,
};
use next_board::{Board, ListLoad};
use next_theme::tokens::{Fill, Radius, Shell, Space, TypeStyle, Typed, alpha, pt};
use next_theme::{Palette, icon, palette};
use next_ui::text_input::{Changed, Escaped, TextInput};
use next_ui::track;

use super::list::{Failure, ago, loading, now, unavailable};
use super::{Area, Root};

/// the field, the results' list, Try Again, and each result row by its place in the list
pub const A_SEARCH_FIELD: u64 = 65_000;
pub const A_SEARCH_RETRY: u64 = 65_002;
pub const A_SEARCH_ROW: u64 = 65_100;

/// typing pauses this long before the words go to the board (SearchResultsView's `.task(id: asked)`)
pub const PAUSE: Duration = Duration::from_millis(250);
/// how many posts the board is asked for (SearchResultsView's `api.search(q, limit: 60)`)
pub const LIMIT: usize = 60;
/// tasks that match by words, at most (core's SearchPostsResponse.items)
const TASKS: usize = 5;
/// a thread result's face (SearchHitRow.face on the Mac)
const FACE: f32 = 24.;
/// a file result's picture (SearchResultsView's Files rows)
const THUMB: f32 = 36.;

/// One result: a task, a thread with its best post, or a file.
#[derive(Clone, Debug, PartialEq)]
pub enum Hit {
    /// a task that matched by its words (core's `items`; a ref typed whole is that task, first)
    Task { task_ref: String, title: String, state: String },
    /// a thread that matched, with its best post (BoardSearch.hits): who wrote it, its words, when; how many matched
    Thread { thread: String, title: String, channel: String, post: Option<String>, handle: String, name: String, agent: bool, body: String, at: i64, matches: usize },
    /// a file whose name or path has the words
    File { id: String, name: String, path: String, kind: String },
}

impl Hit {
    /// its row's words for the accessibility tree
    pub fn words(&self) -> String {
        match self {
            Hit::Task { task_ref, title, state } => format!("{task_ref}, {state}: {title}"),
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
                r.search_send();
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    /// The words asked go to the board, and what it has for them shows.
    pub fn search_send(&mut self) {
        self.search.pause = None;
        if self.search.asked.is_empty() {
            return;
        }
        // the board's search starts here once next-board has it (`search(&mut self, query)`); the stand-in reads at once
        self.search_read();
    }

    /// What the board has for the words asked: the results, or why there are none. Read again as the board changes.
    pub(super) fn search_read(&mut self) {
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
                self.search_open(0);
            }
        }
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
            self.search_open(0);
        } else {
            self.search.open_when_answered = true;
            if self.search.pause.is_some() {
                // ↩ doesn't wait out the pause
                self.search_send();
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
                    self.search_open(p);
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
    pub fn search_open(&mut self, ix: usize) {
        let Some(hit) = self.search.rows().get(ix).cloned() else { return };
        self.search.picked = Some(ix);
        match hit {
            Hit::Task { task_ref, .. } => {
                self.open_link_now(&format!("messageboard://item/{task_ref}"));
            }
            Hit::Thread { thread, post, .. } => {
                let link = match post {
                    Some(post) => format!("messageboard://post/{post}"),
                    None => format!("messageboard://thread/{thread}"),
                };
                if !self.open_link_now(&link) && !self.open_thread_found(&thread) {
                    self.status = format!("Couldn't find thread {} on this board", thread.trim_start_matches("thr_"));
                }
            }
            Hit::File { id, .. } => self.reveal_file(&id),
        }
        self.area = Area::List;
    }

    // ---- drawing

    /// The field at the sidebar's top, under its toolbar (the Mac's sidebar search field): a capsule on the sidebar's
    /// fill, the magnifying glass, "Search the board"; ✕ while it has words.
    pub(super) fn search_field_element(&self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let has_words = !self.search.field.read(cx).value().is_empty();
        div()
            .flex_none()
            .mx(pt(Shell::ROW_INSET + 4.))
            .mb(pt(Space::S))
            .h(pt(28.))
            .px(pt(Space::S))
            .flex()
            .items_center()
            .gap(pt(6.))
            .rounded_full()
            .bg(alpha(p.text, Fill::CHIP))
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
            (None, Some((why, offline))) => self.search_failed(&p, &Failure::of(why, *offline), cx),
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
            .children(s.hits.is_some().then(|| s.failed.as_ref()).flatten().map(|(why, offline)| self.search_stale(&p, &Failure::of(why, *offline), cx)))
            .child(div().flex_1().min_h_0().w_full().child(body))
            .into_any_element()
    }

    /// LoadFailedView with Try Again, as the place lists have it (list.rs `load_failed`).
    fn search_failed(&self, p: &Palette, f: &Failure, cx: &mut Context<Self>) -> AnyElement {
        let words = if f.offline { format!("{} It tries again by itself when you're back.", f.message) } else { f.message.clone() };
        unavailable(p, f.icon(), f.title(), &words).child(retry_button("search-try-again", "Try Again", p, true, cx)).into_any_element()
    }

    /// StaleBanner over results for earlier words (SearchResultsView's bottom inset): why, and Retry.
    fn search_stale(&self, p: &Palette, f: &Failure, cx: &mut Context<Self>) -> AnyElement {
        let words = if f.offline { "Offline: this may be out of date".to_string() } else { format!("Couldn't refresh: {}", f.message) };
        div()
            .flex_none()
            .w_full()
            .flex()
            .items_center()
            .gap(pt(Space::S))
            .px(pt(Space::M))
            .py(pt(Space::XS))
            .typed(TypeStyle::Footnote, p)
            .bg(p.surface)
            .border_b_1()
            .border_color(p.edge)
            .child(icon(f.icon()).size(TypeStyle::Footnote.size()).color(if f.offline { p.dim } else { p.alert }))
            .child(div().flex_1().min_w_0().line_clamp(2).text_color(p.text).child(words))
            .child(retry_button("search-retry", "Retry", p, false, cx))
            .into_any_element()
    }

    /// One line of the list: a section's heading, or a result's row.
    fn search_line(&self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx).clone();
        match self.search.lines.get(ix) {
            Some(Line::Heading(words)) => div()
                .w_full()
                .px(pt(Shell::ROW_INSET + Space::S))
                .pt(pt(if ix == 0 { Space::S } else { Space::M }))
                .pb(pt(Space::XS))
                .typed(TypeStyle::Subheadline, &p)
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
            Hit::Task { task_ref, title, state } => task_row(task_ref, title, state, &words, p),
            Hit::Thread { thread, title, channel, handle, name, agent, body, at, matches, .. } => {
                let channel = self.search_channel(channel);
                let who = if !handle.is_empty() && self.me.as_ref().is_some_and(|(_, me)| me == handle) { "You".to_string() } else { name.clone() };
                thread_row(thread, title, &channel, handle, name, *agent, &who, body, *at, *matches, &words, p)
            }
            Hit::File { name, path, kind, .. } => file_row(name, path, kind, p),
        };
        div()
            .id(("search-row", ix))
            .relative()
            .w_full()
            .px(pt(Shell::ROW_INSET))
            .py(px(1.))
            .cursor_pointer()
            .child(track(&self.rects, A_SEARCH_ROW + ix as u64))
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
                r.search_open(ix);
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

/// Try Again (in the ink, under LoadFailedView's words) or a stale banner's Retry (the accent's words): the words go to
/// the board again.
fn retry_button(id: &'static str, words: &'static str, p: &Palette, ink: bool, cx: &mut Context<Root>) -> AnyElement {
    let d = div().id(id).flex_none().cursor_pointer().child(words);
    let d = if ink {
        d.mt(pt(Space::XS)).px(pt(Space::M)).py(pt(3.)).rounded(pt(Radius::CHIP)).bg(p.highlight).text_color(p.top).typed(TypeStyle::Callout, p)
    } else {
        d.font_weight(FontWeight::SEMIBOLD).text_color(p.accent)
    };
    d.child(track_retry())
        .on_click(cx.listener(|r, _, _, cx| {
            r.search_send();
            cx.notify();
        }))
        .into_any_element()
}

fn track_retry() -> impl IntoElement {
    div()
}

/// SearchTaskRow: its chip (the ref, its state), then its title with the words that matched in bold.
fn task_row(task_ref: &str, title: &str, state: &str, words: &[String], p: &Palette) -> AnyElement {
    let chip = div()
        .flex_none()
        .flex()
        .items_center()
        .gap(pt(4.))
        .px(pt(6.))
        .py(pt(1.))
        .rounded_full()
        .bg(alpha(p.accent, 0.14))
        .text_color(p.accent)
        .typed(TypeStyle::Caption, p)
        .font_weight(FontWeight::SEMIBOLD)
        .child(task_ref.to_string())
        .when(!state.is_empty(), |d| d.child(div().font_weight(FontWeight::NORMAL).text_color(p.dim).child(state.to_string())));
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
    let number = thread.rsplit('_').next().unwrap_or(thread).to_string();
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

/// What the board has for `query`: its results (None until it answers), and how far it got.
pub fn found(b: &dyn Board, query: &str) -> (Option<Vec<Hit>>, ListLoad) {
    standin::found(b, query)
}

/// Until next-board's search lands: core's SearchPosts answered from what the board already holds. A thread matches when
/// every word is in its title or one of its posts (its best post: the newest that has them all); a task when every word
/// is in its title, or its ref is the query; a file when every word is in its name or path. A board whose
/// `load("search")` failed answers with that.
mod standin {
    use super::*;

    pub fn found(b: &dyn Board, query: &str) -> (Option<Vec<Hit>>, ListLoad) {
        if let failed @ ListLoad::Failed { .. } = b.load("search") {
            return (None, failed);
        }
        let words = words(query);
        let all = |text: &str| -> bool {
            let ws: Vec<&str> = text.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
            !words.is_empty() && words.iter().all(|t| ws.iter().any(|w| matches(w, std::slice::from_ref(t))))
        };
        let members = b.members();
        let whole = query.trim().to_uppercase();
        // tasks: a ref typed whole first, then by their words
        let mut tasks: Vec<Hit> = vec![];
        for project in b.projects() {
            for t in b.tasks(&project.id) {
                let title = t.work.as_option().map(|w| w.title.clone()).unwrap_or_default();
                let state = t.work.as_option().and_then(|w| w.state.as_option()).map(|s| s.name.clone()).unwrap_or_default();
                let hit = Hit::Task { task_ref: t.r#ref.clone(), title: title.clone(), state };
                if t.r#ref == whole {
                    tasks.insert(0, hit);
                } else if all(&title) {
                    tasks.push(hit);
                }
            }
        }
        tasks.truncate(TASKS);
        // threads, newest match first
        let mut threads: Vec<Hit> = vec![];
        let mut files: Vec<Hit> = vec![];
        let mut seen_files: Vec<String> = vec![];
        for c in b.channels() {
            for t in b.threads(&c.id) {
                let posts = b.posts(&t.id);
                let found: Vec<&next_board::Post> = posts.iter().filter(|p| all(&next_board::post_text(p))).collect();
                let titled = all(&t.title);
                if found.is_empty() && !titled {
                    continue;
                }
                let best = found.iter().max_by_key(|p| p.created_at.as_option().map_or(0, |at| at.seconds)).copied().or(posts.first());
                let (handle, name, agent) = best
                    .and_then(|p| p.author.as_option())
                    .map(|a| {
                        let m = members.iter().find(|m| m.id == a.id || (!a.name.is_empty() && m.handle == a.name));
                        let handle = m.map_or(a.name.clone(), |m| m.handle.clone());
                        let name = m.map(|m| m.name.clone()).filter(|n| !n.is_empty()).unwrap_or_else(|| handle.clone());
                        (handle, name, m.is_some_and(|m| m.kind.to_i32() == 2))
                    })
                    .unwrap_or_default();
                let at = best.and_then(|p| p.created_at.as_option()).map_or(0, |at| at.seconds);
                threads.push(Hit::Thread {
                    thread: t.id.clone(),
                    title: t.title.clone(),
                    channel: c.id.clone(),
                    post: found.iter().max_by_key(|p| p.created_at.as_option().map_or(0, |at| at.seconds)).map(|p| p.id.clone()),
                    handle,
                    name,
                    agent,
                    body: best.map(next_board::post_text).unwrap_or_default(),
                    at,
                    matches: found.len(),
                });
                for f in b.thread_files(&t.id).linked.files {
                    if seen_files.contains(&f.id) {
                        continue;
                    }
                    let path = b.file(&f.id).map(|x| x.path).unwrap_or_default();
                    if all(&format!("{} {path}", f.name)) {
                        seen_files.push(f.id.clone());
                        files.push(Hit::File { id: f.id.clone(), name: f.name.clone(), path, kind: f.kind.clone() });
                    }
                }
            }
        }
        threads.sort_by_key(|h| match h {
            Hit::Thread { at, .. } => -*at,
            _ => 0,
        });
        threads.truncate(LIMIT);
        let mut out = tasks;
        out.extend(threads);
        out.extend(files);
        (Some(out), ListLoad::Loaded)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_words_are_the_querys_without_filters_or_small_words() {
        assert_eq!(words("from:@james the Deploy in:#ops of releases"), ["deploy", "releases"]);
        assert_eq!(words("a"), Vec::<String>::new());
        assert_eq!(text("deploy has:file  after:2026-10-01 now"), "deploy now");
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
