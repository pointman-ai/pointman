//! A thread's trace drawn (PaneTraceView.swift, ported): a header and the stat tiles, then its tree of agents, runs and
//! calls beside their bars on one time axis. It starts folded to agents; opening an agent or run fits the axis to it,
//! idle gaps over 30 s fold into a marked break, and repeated calls are one row ("Bash ×12") until it's opened. Each
//! bar says how long it took and what it cost; the slowest call of each agent says SLOWEST, errors are red, and while
//! the trace is live a playhead marks now and running bars grow to it. ↩ or a click opens a span's card. Only the rows
//! that show are laid out (a `list`), so a thousand calls under a folded agent cost nothing.
//!
//! The board sends the newest day of work first (`Board::trace`). Scrolled up to its top, the trace asks for the day
//! before (`Board::trace_before`) and puts it in above, keeping the rows on screen where they were; until there's none.
//! When the board changes (a live board's page came, or core streamed the thread's runs) it asks for the newest day
//! again and puts what's new in among the rows, keeping those on screen where they were too.
//!
//! Keys are keys.toml's `trace.*` (j/k, h/l, ↩, Esc, z, /, ⇧H, gg/G) once it has the focus. In the filter (/) what's typed
//! filters and the filter keeps the keys: the selection goes to the first match, ↓ ↑ move it and ↩ opens it.
//!
//! An extension's pane can hold a trace too (a `waterfall` block, VEL-103): `given` shows it as the pane has it, not a
//! thread's from the board, with no older pages to ask for. Given again, what changed goes in among the rows, as a
//! newer page does. A span's card opened there asks the extension for its input and output, once (`TraceEvent::OpenSpan`,
//! which the pane sends as `open {block, span}`); it says "Loading…" for 5 s while none has come (PaneTraceView.swift's
//! showCard).

use next_actions::hints::Hints;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, App, BorderStyle, Bounds, Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight, Hsla,
    IntoElement, KeyDownEvent, ListAlignment, ListOffset, ListState, Pixels, Render, Rgba, SharedString, Window, canvas,
    div, fill, list, point, prelude::*, px, quad, relative, rems, size,
};
use next_actions::{Keys, Outcome, Stroke};
use next_board::{SharedBoard, TracePage};
use next_theme::tokens::{Radius, Space, TypeStyle, Typed, alpha, pt, status_card};
use next_theme::{Palette, icon, palette};
use next_ui::a11y::{self, Fragment, Screen};
use next_ui::accesskit::{self, Action as A11yAction, Node, NodeId, Role};
use next_ui::{Rects, Submitted, TextInput, arect, forget, track};

use crate::model::{self, Axis, Item, Kind, Row, State, Trace, Tree};
use crate::tint;

/// this screen's node ids: 161000–164999
pub const A_ROOT: u64 = 161_000;
const A_FILTER: u64 = 161_001;
const A_FOLD: u64 = 161_002;
const A_STATE: u64 = 161_003;
const A_STATS: u64 = 161_004;
const A_STAT0: u64 = 161_010;
const A_ROW0: u64 = 161_100;
/// rows on screen never come near this many, so a row's node is its index modulo it
const ROW_SLOTS: u64 = 1_800;
/// a foldable row's chevron: its own button, as agent-desktop can't expand a tree item
const A_CHEVRON0: u64 = 162_900;
const A_SPANS: u64 = 161_005;
const A_CARD: u64 = 164_900;
const A_CARD_CLOSE: u64 = 164_901;
const A_CARD_CELL0: u64 = 164_910;
const A_CARD_IO0: u64 = 164_950;
pub const A_END: u64 = 165_000;

/// the lane width ticks are worked out for before the first frame says what it is
const TICK_WIDTH: f64 = 600.;
/// scrolled up to within this many rows of the top, the trace asks for the page before
pub const PREFETCH: usize = 8;
/// narrower than this (points), a row's bar goes under its name, in one column (PaneTraceView.narrowBelow: a phone, a
/// narrow panel)
pub const NARROW_BELOW: f32 = 560.;
/// a pane's span card says "Loading…" this long after its input and output were asked for (PaneTraceView.asking)
pub const ASKING: Duration = Duration::from_secs(5);

/// Whether there's older work to ask the board for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Older {
    /// maybe: ask when it's scrolled up to the top
    Ask,
    /// asked; a live board is getting it (asked again on the next tick)
    Asking,
    /// the board has none
    None,
}

/// What the trace tells whoever holds it.
#[derive(Clone, Debug, PartialEq)]
pub enum TraceEvent {
    /// Esc with nothing left to close: the keys go back to whoever gave them
    Leave,
    /// a pane's trace (`given`): this span's card opened, for the first time; its pane's extension is asked for the
    /// span's input and output (`PaneInput::OpenSpan` with the block `block()` says)
    OpenSpan(String),
}

/// A trace a pane gives (`given`): its block's id, and when each span's input and output were asked for.
struct Given {
    block: String,
    asked: HashMap<String, Instant>,
}

pub struct TraceView {
    board: SharedBoard,
    thread: Option<String>,
    tree: Option<Rc<Tree>>,
    rows: Vec<Row>,
    /// rows opened (agents, runs, groups): none at first, so it's folded to agents
    open: HashSet<String>,
    selected: Option<String>,
    /// the span whose card is open
    card: Option<String>,
    /// the row the axis is fitted to by hand (`z`)
    pinned: Option<String>,
    filter: Entity<TextInput>,
    filter_text: String,
    list: ListState,
    rects: Rects,
    /// node id → row index, for the rows drawn this frame
    row_nodes: Rc<RefCell<HashMap<u64, usize>>>,
    focus: FocusHandle,
    keys: Keys,
    /// a key sequence waiting for its next press (g, then g)
    pending: String,
    /// the rows take the keys at the next frame (Enter in the filter)
    want_rows_focus: bool,
    /// how wide the lanes were last drawn: ticks are worked out for it
    lane_width: Rc<std::cell::Cell<f64>>,
    /// how wide the whole trace was last drawn (0 before the first frame), and whether it was drawn narrow then
    width: Rc<std::cell::Cell<f32>>,
    narrow: bool,
    /// a row to scroll to over the next frames, once the list has measured it (a card under it changes its height)
    reveal: Option<(usize, u8)>,
    /// the older pages put in so far, newest first (`reload` puts them under the newest again)
    pages: Vec<Trace>,
    older: Older,
    /// where the list's top was at the last scroll: a scroll that doesn't go down from it, near the top, asks for more
    last_top: (usize, f32),
    /// the board's version when the newest page was last read, and that page
    seen: u64,
    newest: Option<next_board::pb::WaterfallView>,
    /// VEL-103: a pane's trace, not a thread's: none of it is asked of the board
    given: Option<Given>,
    /// a navigator in a pane picked a trace, and its pane is on its way (`opening`): "Loading…" until it's given
    opening: bool,
    _ticker: gpui::Task<()>,
}

impl EventEmitter<TraceEvent> for TraceView {}

/// The trace of `thread` (none: empty until `show` is given one).
pub fn new(board: SharedBoard, thread: Option<String>, cx: &mut App) -> Entity<TraceView> {
    cx.new(|cx| {
        let filter = cx.new(|cx| TextInput::new(cx, "Filter by name   /").plain());
        cx.observe(&filter, |v: &mut TraceView, f, cx| {
            let text = f.read(cx).value().to_string();
            if text != v.filter_text {
                v.filter_text = text;
                v.relayout(cx);
                // as Spotlight's: the selection on the first match as it's typed, for ↓ ↑ and Return to start from
                if !v.filter_text.trim().is_empty() {
                    v.to_first_match(cx);
                }
            }
        })
        .detach();
        cx.subscribe(&filter, |v: &mut TraceView, f, e: &Submitted, cx| {
            // Return keeps the words and opens the selected row (a span's card; a group folds or unfolds); the filter
            // keeps the keys, so the next letter still filters
            let text = e.0.clone();
            f.update(cx, |f, cx| f.set_text(&text, cx));
            if text != v.filter_text {
                v.filter_text = text;
                v.relayout(cx);
            }
            let shown = v.selected.as_ref().is_some_and(|s| v.rows.iter().any(|r| &r.id == s));
            if !shown {
                v.to_first_match(cx);
            }
            v.enter(cx);
            cx.notify();
        })
        .detach();
        // Esc in the filter (the input takes the key itself and says so): clear it, then the rows get the keys
        cx.subscribe(&filter, |v: &mut TraceView, _, _: &next_ui::text_input::Escaped, cx| {
            if v.filter_text.is_empty() {
                v.want_rows_focus = true;
            } else {
                v.set_filter("", cx);
            }
            cx.notify();
        })
        .detach();
        // a live trace's playhead moves; four times a second is plenty at a trace's pace
        let ticker = cx.spawn(async move |this: gpui::WeakEntity<TraceView>, cx: &mut gpui::AsyncApp| {
            loop {
                cx.background_executor().timer(Duration::from_millis(250)).await;
                let Ok(quick) = this.update(cx, |v, cx| {
                    if v.older == Older::Asking {
                        v.load_older(cx);
                    }
                    if v.thread.is_some() && v.board.borrow().version() != v.seen {
                        v.renewed(cx);
                    }
                    let live = v.tree.as_ref().is_some_and(|t| t.trace.live);
                    if live {
                        cx.notify();
                    }
                    // a page on its way is looked for as often as a live one moves
                    live || v.older == Older::Asking || (v.thread.is_some() && v.tree.is_none())
                }) else {
                    return;
                };
                if !quick {
                    cx.background_executor().timer(Duration::from_millis(750)).await;
                }
            }
        });
        let list = ListState::new(0, ListAlignment::Top, px(400.));
        // a scroll near the top asks for older work: after the scroll, as the list is busy with it now
        let me = cx.weak_entity();
        list.set_scroll_handler(move |_, _, cx| {
            let me = me.clone();
            cx.defer(move |cx| {
                let _ = me.update(cx, |v, cx| v.scrolled(cx));
            });
        });
        let keys = crate::keys(&board);
        let mut v = TraceView {
            board,
            thread: None,
            tree: None,
            rows: vec![],
            open: HashSet::new(),
            selected: None,
            card: None,
            pinned: None,
            filter,
            filter_text: String::new(),
            list,
            rects: Rects::default(),
            row_nodes: Rc::default(),
            focus: cx.focus_handle(),
            keys,
            pending: String::new(),
            _ticker: ticker,
            want_rows_focus: false,
            lane_width: Rc::new(std::cell::Cell::new(TICK_WIDTH)),
            width: Rc::new(std::cell::Cell::new(0.)),
            narrow: false,
            reveal: None,
            pages: vec![],
            older: Older::Ask,
            last_top: (0, 0.),
            seen: 0,
            newest: None,
            given: None,
            opening: false,
        };
        if let Some(t) = thread {
            v.show(&t, cx);
        }
        v
    })
}

impl TraceView {
    /// Shows a thread's trace (`ch_…`), folded to agents.
    pub fn show(&mut self, thread: &str, cx: &mut Context<Self>) {
        self.seen = self.board.borrow().version();
        self.newest = self.board.borrow().trace(thread);
        let trace = self.newest.as_ref().map(Trace::from_pb);
        self.thread = Some(thread.to_string());
        self.given = None;
        self.opening = false;
        self.tree = trace.map(|t| Rc::new(Tree::new(t)));
        self.start_over(cx);
    }

    /// VEL-103: shows the trace a pane's `waterfall` block has (`block`, its id), not a thread's from the board: nothing
    /// is asked of the board for it, and there are no older pages. The first one (or another block's) is laid out folded
    /// to agents, as `show` does; given again with what changed (an edit put spans in, a running one ended), the rows go
    /// in among those there, keeping what's open and what's on screen (`land`). The same again changes nothing.
    pub fn given(&mut self, block: &str, view: &next_board::pb::WaterfallView, cx: &mut Context<Self>) {
        let same = self.tree.is_some() && self.given.as_ref().is_some_and(|g| g.block == block);
        if same && self.newest.as_ref() == Some(view) {
            return;
        }
        self.newest = Some(view.clone());
        self.tree = Some(Rc::new(Tree::new(Trace::from_pb(view))));
        self.older = Older::None;
        if same {
            self.land(cx);
            return;
        }
        self.thread = None;
        self.opening = false;
        self.given = Some(Given { block: block.to_string(), asked: HashMap::new() });
        self.start_over(cx);
        self.older = Older::None;
    }

    /// VEL-103: a navigator in a pane picked a trace whose pane is on its way: nothing shows but "Loading…" until it's
    /// `given`.
    pub fn opening(&mut self, cx: &mut Context<Self>) {
        self.thread = None;
        self.given = None;
        self.newest = None;
        self.tree = None;
        self.opening = true;
        self.start_over(cx);
    }

    /// the block a pane's trace is (`given`'s): what its span cards' asks say they're from
    pub fn block(&self) -> Option<&str> {
        self.given.as_ref().map(|g| g.block.as_str())
    }

    /// A pane's trace: the span whose card just opened has its input and output asked for, once (TraceEvent::OpenSpan),
    /// and the card is drawn again once the ask has waited long enough to say there's none.
    fn ask_card(&mut self, cx: &mut Context<Self>) {
        let (Some(g), Some(card)) = (self.given.as_mut(), self.card.clone()) else { return };
        if g.asked.contains_key(&card) {
            return;
        }
        g.asked.insert(card.clone(), Instant::now());
        cx.emit(TraceEvent::OpenSpan(card));
        cx.spawn(async move |this: gpui::WeakEntity<TraceView>, cx: &mut gpui::AsyncApp| {
            cx.background_executor().timer(ASKING).await;
            let _ = this.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }

    /// Whether a pane's span card is still waiting for the input and output it asked for.
    fn asking(&self, span: &model::Span) -> bool {
        span.input.is_none()
            && span.output.is_none()
            && self.given.as_ref().and_then(|g| g.asked.get(&span.id)).is_some_and(|at| at.elapsed() < ASKING)
    }

    /// Back to the top, folded to agents, nothing picked or filtered: a trace shown anew.
    fn start_over(&mut self, cx: &mut Context<Self>) {
        self.open.clear();
        self.selected = None;
        self.card = None;
        self.pinned = None;
        self.filter_text.clear();
        self.filter.update(cx, |f, cx| f.set_text("", cx));
        self.pages.clear();
        self.older = Older::Ask;
        self.last_top = (0, 0.);
        let old = self.list.item_count();
        self.rows.clear();
        self.list.splice(0..old, 0);
        self.relayout(cx);
        self.list.scroll_to(gpui::ListOffset::default());
    }

    /// Asks the board again, keeping what's open, and the older pages under the newest; your keys too.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        self.keys.adopt(&self.board.borrow().your_keys());
        let Some(thread) = self.thread.clone() else { return };
        self.board.borrow_mut().refresh();
        self.seen = self.board.borrow().version();
        self.newest = self.board.borrow().trace(&thread);
        let trace = self.newest.as_ref().map(Trace::from_pb);
        let trace = trace.map(|t| self.pages.iter().cloned().fold(t, Trace::with_older));
        self.tree = trace.map(|t| Rc::new(Tree::new(t)));
        self.relayout(cx);
    }

    /// The board changed: its newest page again, if that's what changed, with the older pages under it. The first
    /// page to come is laid out as `show` does; a newer one puts its rows in among those there, keeping the rows on
    /// screen where they were (spans are only added to, so the rows there stay, in their order).
    pub fn renewed(&mut self, cx: &mut Context<Self>) {
        let Some(thread) = self.thread.clone() else { return };
        self.seen = self.board.borrow().version();
        let got = self.board.borrow().trace(&thread);
        if got.is_none() || got == self.newest {
            return;
        }
        self.newest = got;
        let first = self.tree.is_none();
        let trace = self.newest.as_ref().map(Trace::from_pb).map(|t| self.pages.iter().cloned().fold(t, Trace::with_older));
        self.tree = trace.map(|t| Rc::new(Tree::new(t)));
        if first {
            self.relayout(cx);
            self.list.scroll_to(ListOffset::default());
        } else {
            self.land(cx);
        }
    }

    /// whether there's older work to ask for
    pub fn older(&self) -> Older {
        self.older
    }

    /// how many pages it shows: the newest and the older ones put in
    pub fn pages(&self) -> usize {
        usize::from(self.tree.is_some()) + self.pages.len()
    }

    /// A scroll: up to near the top (or at it, and up again), the page before is asked for.
    fn scrolled(&mut self, cx: &mut Context<Self>) {
        let top = self.list.logical_scroll_top();
        let at = (top.item_ix, f32::from(top.offset_in_item));
        let up = at <= self.last_top;
        self.last_top = at;
        if up && top.item_ix < PREFETCH {
            self.load_older(cx);
        }
    }

    /// Asks the board for the page before the oldest shown and puts it in above, keeping what's on screen where it
    /// is. True: a page came.
    pub fn load_older(&mut self, cx: &mut Context<Self>) -> bool {
        if self.older == Older::None {
            return false;
        }
        let (Some(thread), Some(tree)) = (self.thread.clone(), self.tree.clone()) else { return false };
        let Some(started) = tree.trace.started else {
            self.older = Older::None;
            return false;
        };
        let got = self.board.borrow().trace_before(&thread, started as i64);
        match got {
            TracePage::End => {
                self.older = Older::None;
                cx.notify();
                false
            }
            TracePage::Loading => {
                self.older = Older::Asking;
                false
            }
            TracePage::Page(v) => {
                let page = Trace::from_pb(&v);
                // a page that doesn't start before what's shown can't go above it
                if page.started.is_none_or(|s| s >= started) {
                    self.older = Older::None;
                    return false;
                }
                self.older = Older::Ask;
                self.pages.push(page.clone());
                self.tree = Some(Rc::new(Tree::new(tree.trace.clone().with_older(page))));
                self.land(cx);
                true
            }
        }
    }

    /// Lays the rows out again after older work came in above, keeping what's on screen where it was. Rows come in only
    /// between the rows there were (older agents above them; older runs at the top of an open agent, above its first),
    /// so the first row on screen that isn't open stays put, and the rows above it are the ones that came.
    fn land(&mut self, cx: &mut Context<Self>) {
        let Some(tree) = self.tree.clone() else { return };
        let old = std::mem::take(&mut self.rows);
        self.rows = tree.rows(&self.open, &self.filter_text);
        self.reveal = None;
        let top = self.list.logical_scroll_top();
        // each old row's place now, while they're all there in their order
        let mut map = Vec::with_capacity(old.len());
        let mut j = 0;
        for r in &old {
            while j < self.rows.len() && self.rows[j].id != r.id {
                j += 1;
            }
            if j == self.rows.len() {
                break;
            }
            map.push(j);
            j += 1;
        }
        let to = if map.len() == old.len() && !old.is_empty() {
            // the new rows go in run by run, last first, so the rows measured already keep their heights
            let mut runs = vec![];
            for (i, &now) in map.iter().enumerate() {
                let after = if i == 0 { 0 } else { map[i - 1] + 1 };
                if now > after {
                    runs.push((i, now - after));
                }
            }
            let tail = self.rows.len() - (map[map.len() - 1] + 1);
            if tail > 0 {
                runs.push((old.len(), tail));
            }
            for (at, n) in runs.into_iter().rev() {
                self.list.splice(at..at, n);
            }
            let top_ix = top.item_ix.min(old.len() - 1);
            let anchor = (top_ix..old.len()).find(|&i| !old[i].open).unwrap_or(top_ix);
            ListOffset { item_ix: map[anchor] - (anchor - top_ix), offset_in_item: top.offset_in_item }
        } else {
            // they moved about (an agent now under the one that spawned it): keep the top row, by its id
            let n = self.list.item_count();
            self.list.splice(0..n, self.rows.len());
            let ix = old.get(top.item_ix).and_then(|r| self.rows.iter().position(|x| x.id == r.id));
            ListOffset { item_ix: ix.unwrap_or(0), offset_in_item: if ix.is_some() { top.offset_in_item } else { px(0.) } }
        };
        self.list.scroll_to(to);
        self.last_top = (to.item_ix, f32::from(to.offset_in_item));
        cx.notify();
    }

    pub fn thread(&self) -> Option<&str> {
        self.thread.as_deref()
    }

    pub fn tree(&self) -> Option<&Tree> {
        self.tree.as_deref()
    }

    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    pub fn card(&self) -> Option<&str> {
        self.card.as_deref()
    }

    pub fn pinned(&self) -> Option<&str> {
        self.pinned.as_deref()
    }

    /// The row picked: the one asked for, or where it now shows, or the first.
    pub fn selected(&self) -> Option<String> {
        let tree = self.tree.as_ref()?;
        self.selected.as_deref().and_then(|s| tree.shown(s, &self.rows)).or_else(|| self.rows.first().map(|r| r.id.clone()))
    }

    pub fn focus_handle(&self) -> &FocusHandle {
        &self.focus
    }

    pub fn set_filter(&mut self, text: &str, cx: &mut Context<Self>) {
        self.filter.update(cx, |f, cx| f.set_text(text, cx));
        self.filter_text = text.to_string();
        self.relayout(cx);
    }

    /// Works the rows out again (what's open or the filter changed), keeping the list's place.
    /// Narrower than `NARROW_BELOW` when last drawn: one column, each row's bar under its name.
    pub fn is_narrow(&self) -> bool {
        let w = self.width.get();
        w > 0. && w < NARROW_BELOW
    }

    fn relayout(&mut self, cx: &mut Context<Self>) {
        let rows = self.tree.as_ref().map(|t| t.rows(&self.open, &self.filter_text)).unwrap_or_default();
        let old = self.list.item_count();
        self.rows = rows;
        self.list.splice(0..old, self.rows.len());
        if let Some(sel) = self.selected()
            && let Some(ix) = self.rows.iter().position(|r| r.id == sel)
        {
            self.reveal(ix);
        }
        cx.notify();
    }

    /// Scrolls to a row now and over the next two frames: a row that just opened or got its card is measured anew
    /// only when it's next laid out.
    fn reveal(&mut self, ix: usize) {
        self.list.scroll_to_reveal_item(ix);
        self.reveal = Some((ix, 2));
    }

    fn now(&self) -> f64 {
        self.tree.as_ref().map_or(0., |t| t.trace.now(crate::unix_ms()))
    }

    fn scope_item(&self) -> Option<Item> {
        let tree = self.tree.as_ref()?;
        if let Some(p) = &self.pinned
            && let Some(item) = tree.item(p)
        {
            return Some(item);
        }
        tree.scope(self.selected().as_deref(), &self.rows).map(Item::Span)
    }

    fn select_ix(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(row) = self.rows.get(ix).cloned() else { return };
        self.selected = Some(row.id.clone());
        if self.card.is_some() {
            // the card follows the selection
            self.card = matches!(row.item, Item::Span(_)).then(|| row.id.clone());
            self.ask_card(cx);
            self.list.splice(0..self.rows.len(), self.rows.len());
        }
        self.reveal(ix);
        cx.notify();
    }

    fn at(&self) -> usize {
        let sel = self.selected();
        self.rows.iter().position(|r| Some(&r.id) == sel.as_ref()).unwrap_or(0)
    }

    /// j/k: a row down or up (or by `by`), held at the ends.
    pub fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        if self.rows.is_empty() {
            return;
        }
        let mut next = (self.at() as isize + by).clamp(0, self.rows.len() as isize - 1) as usize;
        // up to near the top: the page before comes in above first, and the selection stays on its row
        if by < 0 && next < PREFETCH {
            let id = self.rows[next].id.clone();
            if self.load_older(cx) {
                next = self.rows.iter().position(|r| r.id == id).unwrap_or(next);
            }
        }
        self.select_ix(next, cx);
    }

    fn flip(&mut self, id: &str, cx: &mut Context<Self>) {
        if !self.open.remove(id) {
            self.open.insert(id.to_string());
        }
        self.relayout(cx);
    }

    /// h: fold the row, or go to the row it's under.
    pub fn left(&mut self, cx: &mut Context<Self>) {
        let ix = self.at();
        let Some(row) = self.rows.get(ix).cloned() else { return };
        if row.open && self.open.contains(&row.id) {
            self.open.remove(&row.id);
            self.relayout(cx);
        } else if let Some(up) = row.parent
            && let Some(p) = self.rows.iter().position(|r| r.id == up)
        {
            self.select_ix(p, cx);
        }
    }

    /// l: unfold the row, or go to the first row under it.
    pub fn right(&mut self, cx: &mut Context<Self>) {
        let ix = self.at();
        let Some(row) = self.rows.get(ix).cloned() else { return };
        if !row.foldable {
            return;
        }
        if !row.open {
            self.open.insert(row.id.clone());
            self.relayout(cx);
        } else if self.rows.get(ix + 1).is_some_and(|r| r.parent.as_ref() == Some(&row.id)) {
            self.select_ix(ix + 1, cx);
        }
    }

    /// ↩ or a click: a span's card (again: closed); a group opens instead.
    pub fn enter(&mut self, cx: &mut Context<Self>) {
        let ix = self.at();
        let Some(row) = self.rows.get(ix).cloned() else { return };
        match row.item {
            Item::Group(_) => self.flip(&row.id, cx),
            Item::Span(_) => {
                self.card = if self.card.as_ref() == Some(&row.id) { None } else { Some(row.id.clone()) };
                self.ask_card(cx);
                self.list.splice(0..self.rows.len(), self.rows.len());
                self.reveal(ix);
                cx.notify();
            }
        }
    }

    /// Esc: the card, then the filter, then the axis fitted by hand. False: nothing to close.
    pub fn escape(&mut self, cx: &mut Context<Self>) -> bool {
        if self.card.take().is_some() {
            self.list.splice(0..self.rows.len(), self.rows.len());
        } else if !self.filter_text.is_empty() {
            self.set_filter("", cx);
        } else if self.pinned.take().is_none() {
            return false;
        }
        cx.notify();
        true
    }

    /// z: fit the axis to the row; again, back to what's open.
    pub fn fit(&mut self, cx: &mut Context<Self>) {
        let sel = self.selected();
        self.pinned = if self.pinned == sel { None } else { sel };
        cx.notify();
    }

    /// ⇧H: everything folded back to agents, on the agent the selection was in.
    pub fn fold_all(&mut self, cx: &mut Context<Self>) {
        let mut top = self.selected();
        while let Some(id) = top.clone() {
            match self.rows.iter().find(|r| r.id == id).and_then(|r| r.parent.clone()) {
                Some(p) => top = Some(p),
                None => break,
            }
        }
        self.open.clear();
        self.card = None;
        self.pinned = None;
        self.set_filter("", cx);
        if top.is_some() {
            self.selected = top;
        }
        self.relayout(cx);
    }

    /// The selection on the first row the filter matches, scrolled to.
    fn to_first_match(&mut self, cx: &mut Context<Self>) {
        self.first_match();
        let ix = self.at();
        self.select_ix(ix, cx);
    }

    fn first_match(&mut self) {
        let q = self.filter_text.trim().to_lowercase();
        let Some(tree) = &self.tree else { return };
        if let Some(r) = self.rows.iter().find(|r| match r.item {
            Item::Span(i) => model::matches(&tree.spans()[i], &q),
            Item::Group(g) => tree.groups[g].title().to_lowercase().contains(&q),
        }) {
            self.selected = Some(r.id.clone());
        }
    }

    /// Does a keys.toml action of the trace's. False: not one it has (or nothing to do, for Esc).
    pub fn run(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match id {
            "trace.next" => self.step(1, cx),
            "trace.previous" => self.step(-1, cx),
            "trace.first" => self.step(-(self.rows.len() as isize), cx),
            "trace.last" => self.step(self.rows.len() as isize, cx),
            "trace.fold" => self.left(cx),
            "trace.unfold" => self.right(cx),
            "trace.card" => self.enter(cx),
            "trace.close" => return self.escape(cx),
            "trace.fit" => self.fit(cx),
            "trace.filter" => window.focus(&self.filter.focus_handle(cx)),
            "trace.fold_all" => self.fold_all(cx),
            _ => return false,
        }
        true
    }

    /// The keys that work here now, for the window's hints bar (MB-1254).
    pub fn key_hints<'k>(&self, keys: &'k Keys, window: &Window, cx: &App) -> Hints<'k> {
        let h = Hints::new("Trace", keys);
        if self.filter.focus_handle(cx).is_focused(window) {
            return h.key(&["down", "up"], "Move").key(&["enter"], "To the rows").key(&["escape"], if self.filter_text.is_empty() { "Back" } else { "Clear" });
        }
        let row = self.rows.get(self.at());
        let (foldable, open) = row.map(|r| (r.foldable, r.open)).unwrap_or_default();
        let span = row.is_some_and(|r| matches!(r.item, Item::Span(_)));
        h.act(&["trace.next", "trace.previous"], "Move")
            .when(foldable && !open, |h| h.act(&["trace.unfold"], "Unfold"))
            .when(foldable && open, |h| h.act(&["trace.fold"], "Fold"))
            .when(span, |h| h.act(&["trace.card"], if self.card.as_ref() == row.map(|r| &r.id) { "Close card" } else { "Open card" }))
            .act(&["trace.filter"], "Filter")
            .act(&["trace.fit"], "Fit time")
            .act(&["trace.fold_all"], "Fold all")
            .act(&["trace.close"], "Back")
    }

    fn on_key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let typing = self.filter.focus_handle(cx).is_focused(window);
        let k = &e.keystroke;
        if typing {
            // the filter keeps the keys, as Spotlight's: ↓ ↑ move the selection in the rows (Return opens it: see
            // `Submitted`; Esc is the input's: see `Escaped`)
            if k.modifiers.number_of_modifiers() == 0 && matches!(k.key.as_str(), "down" | "up") {
                self.step(if k.key == "down" { 1 } else { -1 }, cx);
                cx.stop_propagation();
            }
            return;
        }
        let Some(stroke) = Stroke::from_gpui(k) else { return };
        if stroke.is_command() {
            return;
        }
        match self.keys.feed(&stroke, "trace", false, false, Instant::now()) {
            Outcome::Act(id) => {
                self.pending.clear();
                if self.run(&id, window, cx) {
                    cx.stop_propagation();
                } else if id == "trace.close" {
                    cx.emit(TraceEvent::Leave);
                    cx.stop_propagation();
                }
            }
            Outcome::Hold => {
                self.pending = self.keys.pending.as_ref().map(|p| p.steps.iter().map(Stroke::symbol).collect::<Vec<_>>().join(" ")).unwrap_or_default();
                cx.notify();
                cx.stop_propagation();
            }
            Outcome::Pass => {}
        }
    }

    // MARK: drawing

    fn header(&self, p: &Palette, tree: &Tree, now: f64, cx: &mut Context<Self>) -> impl IntoElement {
        let t = &tree.trace;
        let live = t.live;
        let state_color = if live { p.accent } else { p.done };
        let first = t.spans.iter().map(|s| s.start).fold(f64::INFINITY, f64::min);
        let first = if first.is_finite() { first } else { 0. };
        let dur = if live { now - first } else { t.totals.ms.unwrap_or(t.last() - first) };
        let count = |k: Kind| t.spans.iter().filter(|s| s.kind == k).count() as f64;
        let errors = t.totals.errors.unwrap_or(t.spans.iter().filter(|s| s.state == State::Error).count() as f64);
        let tiles: Vec<(&str, String, Option<String>, bool)> = vec![
            ("Duration", model::duration(dur), None, false),
            ("Cost", model::money(t.totals.cost), live.then(|| "as runs end".into()), false),
            ("Tokens", model::count(t.totals.tokens), t.totals.tokens_cached.map(|c| format!("{} cached", model::count(Some(c)))), false),
            ("Model calls", model::count(t.totals.llm_calls.or(Some(count(Kind::Llm)))), None, false),
            ("Tool calls", model::count(t.totals.tool_calls.or(Some(count(Kind::Tool)))), None, false),
            ("Errors", model::count(Some(errors)), None, errors > 0.),
        ];
        let note = self.note(tree);
        let can_fold = !self.open.is_empty() || !self.filter_text.is_empty();
        // the top (PaneTraceView.swift:141-180): sparkle, "Trace" and its title in the secondary, all headline; the
        // tiles; the filter and Fold to agents; 12 between them
        div()
            .flex()
            .flex_col()
            .gap(pt(Space::M))
            .p(pt(Space::M))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(pt(Space::S))
                    .typed(TypeStyle::Headline, p)
                    .child(icon("sparkle").size(TypeStyle::Headline.size()).color(p.accent))
                    .child(div().child("Trace"))
                    .child(div().text_color(p.dim).truncate().flex_1().min_w_0().child(t.title.clone()))
                    .child(
                        div()
                            .relative()
                            .flex()
                            .items_center()
                            .gap_1()
                            .px_2()
                            .py(rems(0.15))
                            .rounded_md()
                            .typed(TypeStyle::Caption, p)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(state_color)
                            .bg(tint(state_color, 0.15))
                            .child(track(&self.rects, A_STATE))
                            .when(live, |d| d.child(div().size(rems(0.45)).rounded_full().bg(state_color)))
                            .child(if live { "Live" } else { "Done" }),
                    ),
            )
            .child(
                div().relative().flex().flex_wrap().gap(pt(Space::S)).child(track(&self.rects, A_STATS)).children(tiles.into_iter().enumerate().map(
                    |(i, (label, value, delta, bad))| {
                        // a stat tile (PaneBlocksView.swift:480-496): 12 round it, at least 96 wide, the status card's
                        // quiet grey, or the alert's tint once something failed; its label in caption, its value in
                        // title2 semibold, always the text's colour
                        let (fill, edge) = if bad { status_card(p.alert, false, false, p) } else { status_card(p.dim, true, false, p) };
                        div()
                            .relative()
                            .flex()
                            .flex_col()
                            .gap(pt(2.))
                            .flex_1()
                            .min_w(pt(96.))
                            .p(pt(Space::M))
                            .rounded(pt(Radius::CARD))
                            .bg(fill)
                            .border_1()
                            .border_color(edge)
                            .child(track(&self.rects, A_STAT0 + i as u64))
                            .child(div().typed(TypeStyle::Caption, p).text_color(p.dim).truncate().child(label))
                            .child(div().typed(TypeStyle::Title2, p).truncate().child(value))
                            .children(delta.map(|d| div().typed(TypeStyle::Caption, p).text_color(if bad { p.alert } else { p.dim }).child(d)))
                    },
                )),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(pt(Space::S))
                    .typed(TypeStyle::Callout, p)
                    .font_weight(FontWeight::NORMAL)
                    .child(
                        // 8 across and 6 up and down on the track at 0.4, radius 8, at most 340 wide
                        div()
                            .relative()
                            .flex()
                            .items_center()
                            .gap(pt(Space::XS))
                            .px(pt(Space::S))
                            .py(pt(6.))
                            .flex_1()
                            .max_w(pt(340.))
                            .rounded(pt(Radius::CONTROL))
                            .bg(alpha(p.track, 0.4))
                            .child(track(&self.rects, A_FILTER))
                            .child(icon("magnifyingglass").size(TypeStyle::Callout.size()).color(p.dim))
                            .child(div().flex_1().child(self.filter.clone())),
                    )
                    .child(
                        // a small bordered button, its key in the secondary
                        div()
                            .id("trace-fold-all")
                            .relative()
                            .flex()
                            .px(pt(Space::S))
                            .py(pt(2.))
                            .rounded(pt(Radius::CHIP))
                            .bg(alpha(p.text, 0.1))
                            .text_size(pt(11.))
                            .child(track(&self.rects, A_FOLD))
                            .when(can_fold, |d| d.cursor_pointer().on_click(cx.listener(|v, _, _, cx| v.fold_all(cx))))
                            .when(!can_fold, |d| d.text_color(p.dim))
                            .child("Fold to agents")
                            .child(div().text_color(p.dim).child(format!("\u{a0}\u{a0}{}", self.keys.label("trace.fold_all")))),
                    )
                    .child(div().flex_1())
                    .when(!self.pending.is_empty(), |d| d.child(div().mono(TypeStyle::Caption).text_color(p.accent).child(self.pending.clone())))
                    .when(!self.narrow, |d| d.child(div().typed(TypeStyle::Caption, p).text_color(p.dim).child(note))),
            )
    }

    /// What the toolbar says at its end: how many spans, how many match, or what the axis is fitted to.
    fn note(&self, tree: &Tree) -> String {
        let mut parts = vec![];
        if !self.filter_text.trim().is_empty() {
            parts.push(format!("{} rows match", self.rows.len()));
        }
        if let Some(p) = &self.pinned
            && let Some(item) = tree.item(p)
        {
            parts.push(format!("Fitted to {} · z for all", tree.title(item)));
        }
        if parts.is_empty() { format!("{} spans", model::grouped_thousands(tree.spans().len() as i64)) } else { parts.join(" · ") }
    }

    fn row(&self, ix: usize, axis: &Axis, now: f64, cx: &mut Context<Self>) -> AnyElement {
        let (Some(tree), Some(row)) = (self.tree.clone(), self.rows.get(ix).cloned()) else {
            return div().into_any_element();
        };
        let p = palette(cx).clone();
        let selected = self.selected().as_ref() == Some(&row.id);
        let mut look = look(&tree, &row, axis, now, selected);
        look.tick_width = self.lane_width.get();
        look.narrow = self.narrow;
        let narrow = self.narrow;
        let node = A_ROW0 + ix as u64 % ROW_SLOTS;
        self.row_nodes.borrow_mut().insert(node, ix);
        let id = row.id.clone();
        let flip_id = row.id.clone();
        let line = div()
            .id(("trace-row", ix))
            .relative()
            .flex()
            // narrow: its name, then its bar under it (PaneTraceView's 50-point rows, the bar 18 high)
            .when(narrow, |d| d.flex_col().justify_center().gap(px(2.)).h(rems(3.125)))
            .when(!narrow, |d| d.items_center().h(rems(2.)))
            .w_full()
            .cursor_pointer()
            .when(selected, |d| d.bg(tint(p.accent, 0.12)))
            .child(track(&self.rects, node))
            .child(self.tree_cell(&p, &look, &row, ix, flip_id, cx))
            .child(if narrow { div().flex().w_full().h(rems(1.125)).flex_none().pl_3().child(lane(&p, look.clone())).into_any_element() } else { lane(&p, look.clone()) })
            .on_click(cx.listener(move |v, _, window, cx| {
                window.focus(&v.focus);
                let Some(ix) = v.rows.iter().position(|r| r.id == id) else { return };
                v.selected = Some(id.clone());
                v.select_ix(ix, cx);
                v.enter(cx);
            }));
        let card = (self.card.as_ref() == Some(&row.id)).then(|| match row.item {
            Item::Span(i) => Some(self.card_view(&p, &tree, i, now, cx)),
            Item::Group(_) => None,
        });
        div().flex().flex_col().w_full().child(line).children(card.flatten()).into_any_element()
    }

    fn tree_cell(&self, p: &Palette, l: &Look, row: &Row, ix: usize, flip_id: String, cx: &mut Context<Self>) -> impl IntoElement {
        let chevron_node = A_CHEVRON0 + ix as u64 % ROW_SLOTS;
        let icon_color = match l.kind {
            Some(Kind::Llm) | Some(Kind::Agent) => p.highlight,
            _ if l.error => p.alert,
            Some(Kind::Run) => p.dim,
            _ => p.accent,
        };
        let narrow = l.narrow;
        div()
            .flex()
            .items_center()
            .gap(rems(0.35))
            .when(narrow, |d| d.w_full().h(rems(1.625)).pl_3())
            .when(!narrow, |d| d.w(relative(0.36)).min_w(rems(14.)).max_w(rems(24.)).h_full().pl_2())
            .flex_none()
            .pr_2()
            .overflow_hidden()
            .typed(TypeStyle::Subheadline, p)
            // a guide for each level it's under
            .children((0..row.depth).map(|_| {
                div().w(rems(1.)).h_full().flex_none().flex().justify_center().child(div().w(px(1.)).h_full().bg(p.edge))
            }))
            .child(
                div()
                    .id(SharedString::from(format!("fold-{}", row.id)))
                    .relative()
                    .w(rems(0.8))
                    .flex_none()
                    .typed(TypeStyle::Caption, p)
                    .text_color(p.dim)
                    .when(row.foldable, |d| {
                        d.child(track(&self.rects, chevron_node))
                            .child(if row.open { "▾" } else { "▸" })
                            .on_click(cx.listener(move |v, _, _, cx| {
                                cx.stop_propagation();
                                v.flip(&flip_id, cx);
                            }))
                    }),
            )
            .child(
                div()
                    .size(rems(1.25))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(rems(0.3))
                    .border_1()
                    .border_color(p.edge)
                    .bg(p.surface)
                    .typed(TypeStyle::Caption, p)
                    .text_color(icon_color)
                    .child(l.glyph),
            )
            .child(
                div()
                    .flex_none()
                    .max_w(relative(0.7))
                    .truncate()
                    .font_weight(match l.kind {
                        Some(Kind::Agent) => FontWeight::SEMIBOLD,
                        Some(Kind::Run) => FontWeight::MEDIUM,
                        _ => FontWeight::NORMAL,
                    })
                    .child(l.name.clone()),
            )
            .child(div().flex_1().min_w_0().truncate().text_color(p.dim).child(l.dim.clone()))
            .when(l.error || l.errors_below > 0, |d| d.child(div().flex_none().typed(TypeStyle::Caption, p).text_color(p.alert).child("▲")))
            .when(l.running, |d| d.child(div().flex_none().size(rems(0.45)).rounded_full().bg(p.accent)))
            .children(l.count.map(|n| {
                div()
                    .flex_none()
                    .px(rems(0.35))
                    .rounded_md()
                    .bg(tint(p.text, 0.08))
                    .typed(TypeStyle::Caption, p)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.dim)
                    .child(format!("+{}", model::grouped_thousands(n as i64)))
            }))
    }

    fn card_view(&self, p: &Palette, tree: &Tree, i: usize, now: f64, cx: &mut Context<Self>) -> AnyElement {
        let s = &tree.spans()[i];
        let t = &tree.trace;
        let running = s.state == State::Running && t.live;
        let end = if running { now } else { s.end.unwrap_or(now).max(s.start) };
        let (state, color) = if running {
            ("Running", p.accent)
        } else if s.state == State::Error {
            ("Error", p.alert)
        } else {
            ("Done", p.done)
        };
        let cells = card_cells(tree, i, end, running);
        let ios: Vec<(&str, Option<String>)> = match s.kind {
            Kind::Tool => vec![("Input", s.input.clone()), ("Output", s.output.clone())],
            Kind::Llm => {
                let mut v = vec![];
                if s.input.is_some() {
                    v.push(("Input", s.input.clone()));
                }
                v.push(("Output", s.output.clone()));
                v
            }
            Kind::Run | Kind::Task => vec![("Input", s.input.clone())],
            Kind::Agent => vec![],
        };
        let withheld = s.withheld;
        let asking = self.asking(s);
        div()
            .relative()
            .flex()
            .flex_col()
            .gap_2()
            // narrow: the panel's width, from the left (PaneTraceView: maxWidth .infinity, leading Space.m)
            .when(self.narrow, |d| d.ml_3())
            // a card, radius 12, at most 460 wide, its shadow black at 0.12 (PaneTraceView.swift:1034-1037)
            .when(!self.narrow, |d| d.ml(relative(0.36)).max_w(pt(460.)))
            .mr(pt(Space::M))
            .my(pt(Space::S))
            .p(pt(Space::M))
            .rounded(pt(Radius::CARD))
            .bg(p.surface)
            .border_1()
            .border_color(p.edge)
            .shadow_md()
            .child(track(&self.rects, A_CARD))
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap_2()
                    .child(
                        // its symbol in a 32 pt box of the surface, radius 8 (PaneTraceView.swift:982-987)
                        div()
                            .size(pt(32.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(pt(Radius::CONTROL))
                            .bg(alpha(p.text, 0.06))
                            .text_color(if matches!(s.kind, Kind::Llm | Kind::Agent) { p.highlight } else { p.accent })
                            .child(model::glyph(s)),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .child(div().typed(TypeStyle::Headline, p).truncate().child(s.name.clone()))
                            .child(div().typed(TypeStyle::Caption, p).text_color(p.dim).child(model::kind_words(s))),
                    )
                    .child(div().px(pt(6.)).py(pt(1.)).rounded(pt(Radius::CHIP)).typed(TypeStyle::Caption2, p).text_color(color).bg(tint(color, 0.15)).child(state))
                    .child(
                        div()
                            .id("trace-card-close")
                            .relative()
                            .px_1()
                            .text_color(p.dim)
                            .cursor_pointer()
                            .child(track(&self.rects, A_CARD_CLOSE))
                            .child(icon("xmark").size(TypeStyle::Caption.size()).weight(FontWeight::SEMIBOLD).color(p.dim))
                            .on_click(cx.listener(|v, _, _, cx| {
                                cx.stop_propagation();
                                v.card = None;
                                v.list.splice(0..v.rows.len(), v.rows.len());
                                cx.notify();
                            })),
                    ),
            )
            .child(
                div().flex().flex_wrap().gap_y(pt(Space::S)).p(pt(Space::S)).rounded(pt(Radius::CONTROL)).bg(tint(p.text, 0.04)).children(cells.into_iter().enumerate().map(
                    |(k, (label, value, quiet))| {
                        div()
                            .relative()
                            .w(relative(0.333))
                            .flex()
                            .flex_col()
                            .child(track(&self.rects, A_CARD_CELL0 + k as u64))
                            // cell labels in caption2 semibold, in capitals (PaneTraceView.swift:1009)
                            .child(div().typed(TypeStyle::Caption2, p).text_color(p.dim).child(label.to_uppercase()))
                            .child(div().typed(TypeStyle::Callout, p).font_weight(FontWeight::NORMAL).when(quiet, |d| d.text_color(p.dim)).child(value))
                    },
                )),
            )
            .children(ios.into_iter().enumerate().map(|(k, (label, text))| {
                let words = match &text {
                    Some(t) if !t.is_empty() => None,
                    _ if withheld => Some("Kept from you: the run's words are its person's"),
                    _ if running => Some("Still running"),
                    _ if asking => Some("Loading…"),
                    _ => Some("None recorded"),
                };
                div()
                    .id(("trace-card-io", k))
                    .relative()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(track(&self.rects, A_CARD_IO0 + k as u64))
                    .child(div().typed(TypeStyle::Caption, p).text_color(p.dim).child(label.to_uppercase()))
                    .child(match words {
                        Some(w) => div().typed(TypeStyle::Subheadline, p).text_color(p.dim).child(w).into_any_element(),
                        None => div()
                            .id(("trace-card-text", k))
                            .max_h(rems(7.5))
                            .overflow_y_scroll()
                            .mono(TypeStyle::Caption)
                            
                            .child(text.unwrap_or_default())
                            .into_any_element(),
                    })
            }))
            .into_any_element()
    }
}

/// A span card's numbers: (label, value, quiet).
pub fn card_cells(tree: &Tree, i: usize, end: f64, running: bool) -> Vec<(&'static str, String, bool)> {
    let s = &tree.spans()[i];
    let mut out = vec![("Duration", model::duration(end - s.start), false)];
    let mut started = format!("+{}", model::duration(s.start));
    if let Some(at) = tree.trace.started {
        let secs = ((at + s.start) / 1000.) as i64;
        let local = secs + crate::tz_offset(secs);
        started += &format!(" · {}", &next_board::iso(local)[11..19]);
    }
    out.push(("Started", started, false));
    match s.kind {
        Kind::Agent | Kind::Run | Kind::Task => {
            out.push(("Cost", if running { "when it ends".into() } else { model::money(s.cost) }, running || s.cost.is_none()));
            let mut under = vec![];
            let mut stack = tree.children[i].clone();
            while let Some(c) = stack.pop() {
                under.push(c);
                stack.extend(tree.children[c].iter().copied());
            }
            let n = |f: &dyn Fn(&model::Span) -> bool| under.iter().filter(|c| f(&tree.spans()[**c])).count().to_string();
            if s.kind == Kind::Agent {
                out.push(("Runs", n(&|x| x.kind == Kind::Run), false));
            }
            out.push(("Model calls", n(&|x| x.kind == Kind::Llm), false));
            out.push(("Tool calls", n(&|x| x.kind == Kind::Tool), false));
            out.push(("Errors", n(&|x| x.state == State::Error), false));
        }
        Kind::Llm => {
            out.push(("Cost", s.cost.map_or("per run only".into(), |c| model::money(Some(c))), s.cost.is_none()));
            out.push(("Tokens in", model::count(s.tokens_in), false));
            out.push(("Tokens out", model::count(s.tokens_out), false));
            out.push(("Cached", model::count(s.tokens_cached), false));
        }
        Kind::Tool => out.push(("Cost", s.cost.map_or("per run only".into(), |c| model::money(Some(c))), s.cost.is_none())),
    }
    out
}

// MARK: a row's look and its lane

#[derive(Clone, Copy, PartialEq)]
pub enum Tint {
    Model,
    Tool,
    Error,
    Parent,
}

#[derive(Clone)]
pub struct Look {
    pub name: String,
    pub dim: String,
    pub glyph: &'static str,
    pub kind: Option<Kind>,
    pub error: bool,
    pub errors_below: usize,
    /// folded: how many are under it
    pub count: Option<usize>,
    pub running: bool,
    pub start: f64,
    pub end: f64,
    pub label: String,
    pub tint: Tint,
    /// a folded row's calls: (start, end, tint)
    pub marks: Vec<(f64, f64, Tint)>,
    pub slowest: bool,
    pub selected: bool,
    pub axis: Axis,
    pub playhead: Option<f64>,
    /// the lane width its grid's ticks are worked out for (the header's, so they line up)
    pub tick_width: f64,
    /// drawn in a narrow trace: the bar under the name, and thinner
    pub narrow: bool,
}

impl Look {
    /// what a screen reader says for the row
    pub fn words(&self) -> String {
        let mut w = [self.name.as_str(), self.dim.as_str()].iter().filter(|x| !x.is_empty()).copied().collect::<Vec<_>>().join(", ");
        w += &format!(", {}", self.label);
        if self.error {
            w += ", error";
        }
        if self.slowest {
            w += ", slowest";
        }
        if self.running {
            w += ", running";
        }
        if let Some(n) = self.count {
            w += &format!(", folded, {n} under it");
        }
        w
    }
}

fn mark_tint(s: &model::Span) -> Tint {
    if s.state == State::Error {
        Tint::Error
    } else if s.kind == Kind::Llm {
        Tint::Model
    } else {
        Tint::Tool
    }
}

/// What a row draws, worked out here so the row itself only draws.
pub fn look(tree: &Tree, row: &Row, axis: &Axis, now: f64, selected: bool) -> Look {
    let live = tree.trace.live;
    let (start, end) = tree.extent(row.item);
    let span = match row.item {
        Item::Span(i) => Some(&tree.spans()[i]),
        Item::Group(_) => None,
    };
    let running = end.is_none() && live;
    let end = end.unwrap_or(now);
    let folded = row.foldable && !row.open;
    let marks = if folded {
        tree.calls_under(row.item)
            .into_iter()
            .map(|c| {
                let s = &tree.spans()[c];
                (s.start, if s.state == State::Running { now } else { s.end.unwrap_or(now).max(s.start) }, mark_tint(s))
            })
            .collect()
    } else {
        vec![]
    };
    let (errors_below, count) = match row.item {
        Item::Span(i) => (tree.errors_below[i], tree.below[i]),
        Item::Group(g) => (tree.groups[g].errors, tree.groups[g].members.len()),
    };
    let mut label = model::duration((end - start).max(0.));
    if let Some(c) = span.and_then(|s| s.cost)
        && !running
    {
        label += &format!(" · {}", model::money(Some(c)));
    }
    let tint = match span {
        Some(s) if s.state == State::Error => Tint::Error,
        Some(s) if s.kind == Kind::Llm => Tint::Model,
        Some(s) if s.kind == Kind::Tool => Tint::Tool,
        _ if row.foldable => Tint::Parent,
        _ => Tint::Tool,
    };
    let (name, dim, glyph) = match row.item {
        Item::Span(i) => {
            let s = &tree.spans()[i];
            (s.name.clone(), model::dim(s), model::glyph(s))
        }
        Item::Group(g) => {
            let g = &tree.groups[g];
            let first_tool = g.members.iter().map(|m| &tree.spans()[*m]).find(|s| s.kind == Kind::Tool);
            (
                g.title(),
                g.members.first().and_then(|m| tree.spans()[*m].service.clone()).or_else(|| first_tool.and_then(|s| s.service.clone())).unwrap_or_default(),
                model::tool_glyph(&g.name, first_tool.and_then(|s| s.service.as_deref())),
            )
        }
    };
    Look {
        name,
        dim,
        glyph,
        kind: span.map(|s| s.kind),
        error: span.is_some_and(|s| s.state == State::Error),
        errors_below: if folded { errors_below } else { 0 },
        count: folded.then_some(count),
        running,
        start,
        end,
        label,
        tint,
        marks,
        slowest: matches!(row.item, Item::Span(i) if tree.slowest.contains(&i)),
        selected,
        axis: axis.clone(),
        playhead: live.then_some(now),
        tick_width: TICK_WIDTH,
        narrow: false,
    }
}

fn tint_color(p: &Palette, t: Tint) -> Rgba {
    match t {
        Tint::Model => p.highlight,
        Tint::Tool => p.accent,
        Tint::Error => p.alert,
        Tint::Parent => p.text,
    }
}

/// A row's bar: the axis's grid and breaks, the bar (a folded row's calls marked along it), its time and cost beside
/// it, SLOWEST, and the playhead while it's live.
pub fn lane(p: &Palette, l: Look) -> AnyElement {
    let x0 = l.axis.x(l.start).clamp(-0.01, 1.01);
    let x1 = l.axis.x(l.end.max(l.start)).clamp(-0.01, 1.01);
    let label_color = if l.error { p.alert } else { p.dim };
    let label = div()
        .flex()
        .items_center()
        .gap_1()
        .whitespace_nowrap()
        .typed(TypeStyle::Caption, p)
        .text_color(label_color)
        .child(l.label.clone())
        .when(l.slowest, |d| {
            d.child(div().px_1().rounded_sm().bg(tint(p.warm, 0.18)).text_color(p.warm).font_weight(FontWeight::BOLD).text_size(rems(0.6)).child("SLOWEST"))
        });
    // after the bar, else before it, else inside its end on a backing
    let placed = if x1 < 0.78 {
        div().absolute().top_0().bottom_0().flex().items_center().left(relative(x1 as f32)).pl(rems(0.4)).child(label)
    } else if x0 > 0.25 {
        div().absolute().top_0().bottom_0().flex().items_center().right(relative((1. - x0) as f32)).pr(rems(0.4)).child(label)
    } else {
        div()
            .absolute()
            .top_0()
            .bottom_0()
            .flex()
            .items_center()
            .right(relative((1. - x1.min(1.)) as f32))
            .pr(rems(0.3))
            .child(div().px_1().rounded_sm().bg(p.top).child(label))
    };
    let colors = LaneColors {
        grid: tint(p.text, 0.06),
        brk: tint(p.text, 0.05),
        bar: tint_color(p, l.tint),
        model: p.highlight,
        tool: p.accent,
        error: p.alert,
        playhead: tint(p.accent, 0.75),
    };
    div()
        .relative()
        .flex_1()
        .h_full()
        .mr_3()
        .child(canvas(|b, _, _| b, move |b, _: Bounds<Pixels>, window, _| paint_lane(&l, &colors, b, window)).absolute().size_full())
        .child(placed)
        .into_any_element()
}

#[derive(Clone, Copy)]
struct LaneColors {
    grid: Hsla,
    brk: Hsla,
    bar: Rgba,
    model: Rgba,
    tool: Rgba,
    error: Rgba,
    playhead: Hsla,
}

fn paint_lane(l: &Look, c: &LaneColors, b: Bounds<Pixels>, window: &mut Window) {
    let w = f32::from(b.size.width);
    let h = f32::from(b.size.height);
    let (ox, oy) = (f32::from(b.origin.x), f32::from(b.origin.y));
    let rect = |x: f32, y: f32, ww: f32, hh: f32| Bounds::new(point(px(ox + x), px(oy + y)), size(px(ww), px(hh)));
    // the header's ticks: worked out for a 600-point lane and placed by fraction, so they line up with its labels
    for (_, tx) in l.axis.ticks(l.tick_width, 90., 44.) {
        if tx > 0.5 {
            window.paint_quad(fill(rect((tx / l.tick_width) as f32 * w, 0., 1., h), c.grid));
        }
    }
    // the breaks' slivers, those less than a point apart as one: a trace of many days has hundreds, a hair apart
    let mut sliver: Option<(f32, f32)> = None;
    for brk in &l.axis.breaks {
        let (a, z) = l.axis.place(brk);
        let (a, z) = (a as f32 * w, a as f32 * w + ((z - a) as f32 * w).max(3.));
        sliver = match sliver {
            Some((s, e)) if a <= e + 1. => Some((s, e.max(z))),
            Some((s, e)) => {
                window.paint_quad(fill(rect(s, 0., e - s, h), c.brk));
                Some((a, z))
            }
            None => Some((a, z)),
        };
    }
    if let Some((s, e)) = sliver {
        window.paint_quad(fill(rect(s, 0., e - s, h), c.brk));
    }
    let x0 = l.axis.x(l.start) as f32 * w;
    let x1 = (l.axis.x(l.end.max(l.start)) as f32 * w).max(x0 + 2.);
    let (left, right) = (x0.max(-4.), x1.min(w + 4.));
    let bar_h = if l.narrow { h.min(12.) } else { (h * 0.5).min(16.) };
    let bar = rect(left, (h - bar_h) / 2., (right - left).max(2.), bar_h);
    let radius = px((bar_h / 3.).min(5.));
    if right >= 0. && left <= w {
        let base = Hsla::from(c.bar);
        let (bg, edge) = match l.tint {
            Tint::Parent => (base.opacity(0.07), base.opacity(if l.selected { 0.5 } else { 0.22 })),
            _ if l.running => (base.opacity(0.35), base.opacity(0.7)),
            Tint::Error => (base.opacity(0.3), base.opacity(if l.selected { 1. } else { 0.6 })),
            _ => (base.opacity(0.2), base.opacity(if l.selected { 1. } else { 0.6 })),
        };
        let style = if l.running { BorderStyle::Dashed } else { BorderStyle::Solid };
        window.paint_quad(quad(bar, radius, bg, px(1.), edge, style));
        // a folded row's calls, as marks along its bar
        let top = f32::from(bar.origin.y) + 3.;
        let mh = (bar_h - 6.).max(3.);
        // marks across the bar, in the lane's own coordinates
        let (bl, br) = (left + 1., left + (right - left).max(2.) - 1.);
        for (s, e, t) in &l.marks {
            let a = (l.axis.x(*s) as f32 * w).max(bl);
            let z = (l.axis.x(*e) as f32 * w).max(a + 1.).min(br);
            if z <= a {
                continue;
            }
            let color = match t {
                Tint::Model => Hsla::from(c.model).opacity(0.85),
                Tint::Error => Hsla::from(c.error),
                _ => Hsla::from(c.tool).opacity(0.85),
            };
            window.paint_quad(fill(Bounds::new(point(px(ox + a), px(top)), size(px((z - a).max(1.)), px(mh))), color));
        }
    }
    if let Some(now) = l.playhead {
        let x = l.axis.x(now) as f32 * w;
        if (0. ..=w).contains(&x) {
            window.paint_quad(fill(rect(x, 0., 1.5, h), c.playhead));
        }
    }
}

/// The axis's times over the bars, and each folded gap marked with how long it was idle.
fn axis_header(p: &Palette, axis: &Axis, lane_width: Rc<std::cell::Cell<f64>>, narrow: bool) -> impl IntoElement {
    let tick_width = lane_width.get();
    let ticks_axis = axis.clone();
    let grid = tint(p.text, 0.08);
    let breaks: Vec<(f64, f64, String)> =
        axis.breaks.iter().map(|b| (axis.place(b).0, axis.place(b).1, format!("{} idle", model::tick(b.length())))).collect();
    let dim = p.dim;
    div()
        .flex()
        .items_center()
        .h(rems(1.75))
        .typed(TypeStyle::Caption, p)
        .text_color(p.dim)
        // narrow: no SPAN column, the times as wide as the rows' bars (from Space.m in)
        .when(!narrow, |d| d.child(div().w(relative(0.36)).min_w(rems(14.)).max_w(rems(24.)).flex_none().pl_3().font_weight(FontWeight::SEMIBOLD).child("SPAN")))
        .child(
            div()
                .relative()
                .flex_1()
                .h_full()
                .when(narrow, |d| d.ml_3())
                .mr_3()
                .child(
                    canvas(|b, _, _| b, move |b, _: Bounds<Pixels>, window, _| {
                        let w = f32::from(b.size.width);
                        let h = f32::from(b.size.height);
                        // the lanes are as wide as this: the next frame's ticks are worked out for it
                        if (lane_width.get() - w as f64).abs() > 1. {
                            lane_width.set(w as f64);
                            window.refresh();
                        }
                        // as the lanes' slivers: those less than a point apart as one
                        let mut marks: Vec<(f32, f32)> = vec![];
                        for brk in &ticks_axis.breaks {
                            let (a, z) = ticks_axis.place(brk);
                            let (a, z) = (a as f32 * w, a as f32 * w + ((z - a) as f32 * w).max(3.));
                            match marks.last_mut() {
                                Some((_, e)) if a <= *e + 1. => *e = e.max(z),
                                _ => marks.push((a, z)),
                            }
                        }
                        for (a, z) in marks {
                            let r = Bounds::new(point(b.origin.x + px(a), b.origin.y + px(4.)), size(px(z - a), px(h - 8.)));
                            window.paint_quad(quad(r, px(2.), grid, px(0.), grid, BorderStyle::Solid));
                        }
                    })
                    .absolute()
                    .size_full(),
                )
                // tick labels where the lanes' grid lines fall
                .children(axis.ticks(tick_width, 90., 44.).into_iter().map(move |(ms, x)| {
                    div().absolute().top_0().bottom_0().flex().items_center().left(relative((x / tick_width) as f32)).pl_1().child(model::tick(ms))
                }))
                .children(breaks.into_iter().filter(|(a, z, _)| z - a > 0.06).map(move |(a, z, words)| {
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left(relative(a as f32))
                        .w(relative((z - a) as f32))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(dim)
                        .child(words)
                })),
        )
}

impl Focusable for TraceView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for TraceView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        forget(&self.rects, A_ROOT..A_END);
        self.row_nodes.borrow_mut().clear();
        a11y::request(window, cx);
        if std::mem::take(&mut self.want_rows_focus) {
            window.focus(&self.focus);
        }
        if let Some((ix, left)) = self.reveal.take() {
            self.list.scroll_to_reveal_item(ix);
            if left > 0 {
                self.reveal = Some((ix, left - 1));
                cx.notify();
            }
        }
        let narrow = self.is_narrow();
        if narrow != self.narrow {
            // every row's height changes: measure them all again, the row at the top staying at the top
            self.narrow = narrow;
            let top = self.list.logical_scroll_top();
            let n = self.rows.len();
            self.list.splice(0..n, n);
            self.list.scroll_to(ListOffset { item_ix: top.item_ix.min(n.saturating_sub(1)), offset_in_item: px(0.) });
        }
        let p = palette(cx).clone();
        let width = self.width.clone();
        let root = div()
            .id("trace")
            .key_context("Trace")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .child(track(&self.rects, A_ROOT))
            // how wide it is: crossing NARROW_BELOW draws it again, in the other layout
            .child(
                canvas(
                    move |b, window, _| {
                        let w = f32::from(b.size.width);
                        let was = width.get();
                        width.set(w);
                        if (w > 0. && w < NARROW_BELOW) != (was > 0. && was < NARROW_BELOW) {
                            window.refresh();
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            );
        let Some(tree) = self.tree.clone() else {
            let words = match &self.thread {
                Some(t) => format!("No agent work in channel {} yet.", t.trim_start_matches("ch_")),
                None if self.opening => "Loading…".into(),
                None => "Pick a trace.".into(),
            };
            return root.child(div().flex_1().flex().items_center().justify_center().text_color(p.dim).child(words));
        };
        let now = self.now();
        let axis = tree.axis(self.scope_item(), now);
        let me = cx.entity();
        let empty = self.rows.is_empty();
        let filter = self.filter_text.clone();
        root.child(self.header(&p, &tree, now, cx))
            .child(axis_header(&p, &axis, self.lane_width.clone(), narrow))
            .child(div().h(px(1.)).w_full().bg(p.edge))
            .child(
                div().relative().flex_1().min_h_0().w_full().child(track(&self.rects, A_SPANS)).child(
                    list(self.list.clone(), move |ix, _, cx| me.update(cx, |v, cx| v.row(ix, &axis, now, cx))).size_full(),
                ),
            )
            .when(empty, |d| {
                d.child(
                    div()
                        .absolute()
                        .top(rems(16.))
                        .w_full()
                        .flex()
                        .justify_center()
                        .text_color(p.dim)
                        .child(if filter.is_empty() { "Nothing has started yet.".to_string() } else { format!("No span matches “{filter}”. Esc clears the filter.") }),
                )
            })
    }
}

impl Screen for TraceView {
    fn rects(&self) -> Rects {
        self.rects.clone()
    }

    fn focus(&self, window: &Window, cx: &App) -> Option<NodeId> {
        if self.filter.focus_handle(cx).is_focused(window) {
            return Some(NodeId(A_FILTER));
        }
        if self.focus.is_focused(window) {
            let at = self.selected().and_then(|s| self.rows.iter().position(|r| r.id == s));
            return Some(NodeId(at.map_or(A_ROOT, |ix| A_ROW0 + ix as u64 % ROW_SLOTS)));
        }
        None
    }

    fn focus_handles(&self, cx: &App) -> Vec<(NodeId, gpui::FocusHandle)> {
        vec![(NodeId(A_FILTER), self.filter.focus_handle(cx))]
    }

    fn fragment(&self, cx: &App) -> Fragment {
        let rects = self.rects.borrow();
        let mut nodes = vec![];
        let mut kids = vec![];
        let add = |id: u64, mut n: Node, nodes: &mut Vec<(NodeId, Node)>| {
            if let Some(b) = rects.get(&id) {
                n.set_bounds(arect(*b));
            }
            nodes.push((NodeId(id), n));
            NodeId(id)
        };
        let mut root = Node::new(Role::Group);
        let Some(tree) = &self.tree else {
            root.set_label("Trace: none picked");
            return Fragment { root: add(A_ROOT, root, &mut nodes), nodes, focus: None };
        };
        let t = &tree.trace;
        root.set_label(format!("Trace: {}, {}", t.title, if t.live { "live" } else { "done" }));
        if rects.contains_key(&A_FILTER) {
            let mut n = Node::new(Role::TextInput);
            n.set_label("Filter by name");
            n.set_value(self.filter_text.clone());
            n.add_action(A11yAction::Focus);
            n.add_action(A11yAction::SetValue);
            kids.push(add(A_FILTER, n, &mut nodes));
        }
        if rects.contains_key(&A_FOLD) {
            let mut n = Node::new(Role::Button);
            n.set_label("Fold to agents");
            n.add_action(A11yAction::Click);
            kids.push(add(A_FOLD, n, &mut nodes));
        }
        // the tiles: what each says
        let mut stats = Node::new(Role::Group);
        stats.set_label("Totals");
        let mut tiles = vec![];
        for k in 0..6u64 {
            if let Some(b) = rects.get(&(A_STAT0 + k)) {
                let mut n = Node::new(Role::Label);
                n.set_bounds(arect(*b));
                n.set_label(self.tile_words(tree, k as usize));
                nodes.push((NodeId(A_STAT0 + k), n));
                tiles.push(NodeId(A_STAT0 + k));
            }
        }
        stats.set_children(tiles);
        kids.push(add(A_STATS, stats, &mut nodes));
        // the rows drawn this frame
        let now = self.now();
        let axis = tree.axis(self.scope_item(), now);
        let sel = self.selected();
        let mut list = Node::new(Role::Tree);
        list.set_label(format!("Spans: {} rows", self.rows.len()));
        let mut shown: Vec<(u64, usize)> = self.row_nodes.borrow().iter().map(|(k, v)| (*k, *v)).filter(|(k, _)| rects.contains_key(k)).collect();
        shown.sort_by_key(|x| x.1);
        let mut row_ids = vec![];
        for (node, ix) in shown {
            let Some(row) = self.rows.get(ix) else { continue };
            let l = look(tree, row, &axis, now, sel.as_ref() == Some(&row.id));
            let mut n = Node::new(Role::TreeItem);
            n.set_label(l.words());
            n.set_level(row.depth + 1);
            n.set_selected(sel.as_ref() == Some(&row.id));
            n.add_action(A11yAction::Click);
            if row.foldable {
                n.set_expanded(row.open);
                n.add_action(if row.open { A11yAction::Collapse } else { A11yAction::Expand });
                // its chevron, a button of its own
                let chevron = A_CHEVRON0 + (node - A_ROW0);
                if let Some(b) = rects.get(&chevron) {
                    let mut c = Node::new(Role::Button);
                    c.set_label(format!("{} {}", if row.open { "Fold" } else { "Unfold" }, l.name));
                    c.add_action(A11yAction::Click);
                    c.set_bounds(arect(*b));
                    nodes.push((NodeId(chevron), c));
                    n.set_children(vec![NodeId(chevron)]);
                }
            }
            if let Some(b) = rects.get(&node) {
                n.set_bounds(arect(*b));
            }
            nodes.push((NodeId(node), n));
            row_ids.push(NodeId(node));
        }
        list.set_children(row_ids);
        if let Some(b) = rects.get(&A_SPANS) {
            list.set_bounds(arect(*b));
        }
        nodes.push((NodeId(A_SPANS), list));
        kids.push(NodeId(A_SPANS));
        // the card
        if let (Some(card), Some(b)) = (&self.card, rects.get(&A_CARD))
            && let Some(i) = tree.index.get(card)
        {
            let s = &tree.spans()[*i];
            let mut n = Node::new(Role::Group);
            n.set_bounds(arect(*b));
            n.set_label(format!("{}: {}", s.name, model::kind_words(s)));
            let mut card_kids = vec![];
            let running = s.state == State::Running && t.live;
            let end = if running { now } else { s.end.unwrap_or(now).max(s.start) };
            for (k, (label, value, _)) in card_cells(tree, *i, end, running).into_iter().enumerate() {
                let id = A_CARD_CELL0 + k as u64;
                if let Some(b) = rects.get(&id) {
                    let mut c = Node::new(Role::Label);
                    c.set_bounds(arect(*b));
                    c.set_label(format!("{label}: {value}"));
                    nodes.push((NodeId(id), c));
                    card_kids.push(NodeId(id));
                }
            }
            for (k, (label, text)) in [("Input", &s.input), ("Output", &s.output)].into_iter().enumerate() {
                let id = A_CARD_IO0 + k as u64;
                if let Some(b) = rects.get(&id) {
                    let mut c = Node::new(Role::Label);
                    c.set_bounds(arect(*b));
                    c.set_label(format!("{label}: {}", text.clone().unwrap_or_else(|| "none recorded".into())));
                    nodes.push((NodeId(id), c));
                    card_kids.push(NodeId(id));
                }
            }
            if let Some(b) = rects.get(&A_CARD_CLOSE) {
                let mut c = Node::new(Role::Button);
                c.set_bounds(arect(*b));
                c.set_label("Close the card");
                c.add_action(A11yAction::Click);
                nodes.push((NodeId(A_CARD_CLOSE), c));
                card_kids.push(NodeId(A_CARD_CLOSE));
            }
            n.set_children(card_kids);
            nodes.push((NodeId(A_CARD), n));
            kids.push(NodeId(A_CARD));
        }
        root.set_children(kids);
        let _ = cx;
        let focus = None;
        Fragment { root: add(A_ROOT, root, &mut nodes), nodes, focus }
    }

    fn act(&mut self, req: &accesskit::ActionRequest, cx: &mut Context<Self>) -> bool {
        let id = req.target_node.0;
        if !(A_ROOT..A_END).contains(&id) {
            return false;
        }
        match (id, req.action) {
            (A_FOLD, A11yAction::Click) => self.fold_all(cx),
            (A_CARD_CLOSE, A11yAction::Click) => {
                self.card = None;
                self.list.splice(0..self.rows.len(), self.rows.len());
                cx.notify();
            }
            (A_FILTER, A11yAction::SetValue) => {
                if let Some(accesskit::ActionData::Value(v)) = &req.data {
                    let v = v.to_string();
                    self.set_filter(&v, cx);
                }
            }
            _ if (A_CHEVRON0..A_CHEVRON0 + ROW_SLOTS).contains(&id) && req.action == A11yAction::Click => {
                let Some(ix) = self.row_nodes.borrow().get(&(A_ROW0 + id - A_CHEVRON0)).copied() else { return false };
                let Some(row) = self.rows.get(ix).cloned() else { return false };
                self.selected = Some(row.id.clone());
                self.flip(&row.id, cx);
            }
            _ if (A_ROW0..A_ROW0 + ROW_SLOTS).contains(&id) => {
                let Some(ix) = self.row_nodes.borrow().get(&id).copied() else { return false };
                let Some(row) = self.rows.get(ix).cloned() else { return false };
                self.selected = Some(row.id.clone());
                match req.action {
                    A11yAction::Click => {
                        self.select_ix(ix, cx);
                        self.enter(cx);
                    }
                    A11yAction::Expand if !row.open => self.flip(&row.id, cx),
                    A11yAction::Collapse if row.open => self.flip(&row.id, cx),
                    _ => cx.notify(),
                }
            }
            _ => return false,
        }
        true
    }
}

impl TraceView {
    fn tile_words(&self, tree: &Tree, k: usize) -> String {
        let t = &tree.trace;
        let now = self.now();
        let first = t.spans.iter().map(|s| s.start).fold(f64::INFINITY, f64::min);
        let first = if first.is_finite() { first } else { 0. };
        match k {
            0 => format!("Duration: {}", model::duration(if t.live { now - first } else { t.totals.ms.unwrap_or(t.last() - first) })),
            1 => format!("Cost: {}", model::money(t.totals.cost)),
            2 => format!("Tokens: {}", model::count(t.totals.tokens)),
            3 => format!("Model calls: {}", model::count(t.totals.llm_calls)),
            4 => format!("Tool calls: {}", model::count(t.totals.tool_calls)),
            _ => format!("Errors: {}", model::count(t.totals.errors)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::TestAppContext;

    fn trace(cx: &mut TestAppContext) -> Entity<TraceView> {
        cx.update(|cx| next_theme::install(cx, "night"));
        let board = next_board::fixture();
        cx.update(|cx| new(board, Some("ch_28818".into()), cx))
    }

    /// VEL-103: a pane's trace is its block's, not the board's, with no older pages; a span's card asks the pane's
    /// extension for its input and output once; given again with what changed, what's open and the card stay.
    #[gpui::test]
    fn a_panes_trace_is_its_blocks_and_a_card_asks_for_its_words_once(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "night"));
        let board = next_board::fixture();
        let view = board.borrow().trace("ch_28818").expect("the fixture's trace");
        let v = cx.update(|cx| new(board, None, cx));
        let heard = Rc::new(RefCell::new(vec![]));
        let h = heard.clone();
        cx.update(|cx| cx.subscribe(&v, move |_, e: &TraceEvent, _| h.borrow_mut().push(e.clone())).detach());
        v.update(cx, |v, cx| v.given("fall", &view, cx));
        v.read_with(cx, |v, _| {
            assert_eq!(v.block(), Some("fall"));
            assert!(v.thread().is_none(), "nothing is asked of the board");
            assert_eq!(v.older(), Older::None, "a pane's trace has no older pages");
            assert!(!v.rows().is_empty() && v.rows().iter().all(|r| r.depth == 0), "folded to agents");
        });
        v.update(cx, |v, cx| {
            v.right(cx); // the first agent open
            v.right(cx); // on its first row
            v.enter(cx); // its card
        });
        let card = v.read_with(cx, |v, _| v.card().map(str::to_string)).expect("a span's card");
        v.update(cx, |v, cx| {
            v.enter(cx); // closed
            v.enter(cx); // and open again
        });
        assert_eq!(*heard.borrow(), vec![TraceEvent::OpenSpan(card.clone())], "its words are asked for once");
        v.read_with(cx, |v, _| {
            let s = &v.tree().unwrap().spans()[v.tree().unwrap().index[&card]];
            assert_eq!(v.asking(s), s.input.is_none() && s.output.is_none(), "Loading… while none has come");
        });
        let mut more = view.clone();
        let mut extra = more.spans[0].clone();
        extra.id = "sp_new".into();
        extra.parent = None;
        more.spans.push(extra);
        v.update(cx, |v, cx| v.given("fall", &more, cx));
        v.read_with(cx, |v, _| {
            assert!(v.tree().unwrap().index.contains_key("sp_new"), "what the pane has now shows");
            assert_eq!(v.card(), Some(card.as_str()), "the card stays open");
            assert!(v.rows().iter().any(|r| r.id == card), "and its row, under the agent still open");
        });
        // another pane's trace starts over
        v.update(cx, |v, cx| v.given("other", &view, cx));
        v.read_with(cx, |v, _| {
            assert_eq!(v.block(), Some("other"));
            assert!(v.card().is_none() && v.rows().iter().all(|r| r.depth == 0));
        });
    }

    #[gpui::test]
    fn it_opens_folded_to_agents(cx: &mut TestAppContext) {
        let v = trace(cx);
        v.read_with(cx, |v, _| {
            assert!(v.tree().unwrap().trace.live);
            assert!(v.rows().iter().all(|r| r.depth == 0));
            assert_eq!(v.selected().as_deref(), Some(v.rows()[0].id.as_str()));
        });
    }

    #[gpui::test]
    fn unfold_move_card_fit_and_fold_back(cx: &mut TestAppContext) {
        let v = trace(cx);
        let before = v.read_with(cx, |v, _| v.rows().len());
        v.update(cx, |v, cx| v.right(cx)); // l: unfold the first agent
        let after = v.read_with(cx, |v, _| v.rows().len());
        assert!(after > before);
        v.update(cx, |v, cx| v.right(cx)); // l again: to its first row
        v.read_with(cx, |v, _| assert_eq!(v.rows()[1].id, v.selected().unwrap()));
        v.update(cx, |v, cx| v.enter(cx)); // ↩: its card
        v.read_with(cx, |v, _| assert_eq!(v.card(), v.selected().as_deref()));
        v.update(cx, |v, cx| v.step(1, cx)); // the card follows the selection
        v.read_with(cx, |v, _| {
            let sel = v.selected().unwrap();
            let is_span = v.tree().unwrap().index.contains_key(&sel);
            assert_eq!(v.card().is_some(), is_span);
        });
        v.update(cx, |v, cx| {
            v.fit(cx);
            assert!(v.pinned().is_some());
            assert!(v.escape(cx)); // the card
            if v.card().is_none() && v.pinned().is_some() {
                assert!(v.escape(cx)); // the fit
            }
            assert!(!v.escape(cx), "nothing left to close");
            v.fold_all(cx);
        });
        v.read_with(cx, |v, _| assert_eq!(v.rows().len(), before));
    }

    #[gpui::test]
    fn the_filter_narrows_and_esc_clears(cx: &mut TestAppContext) {
        let v = trace(cx);
        v.update(cx, |v, cx| v.set_filter("cargo", cx));
        v.read_with(cx, |v, _| {
            assert!(!v.rows().is_empty());
            let tree = v.tree().unwrap();
            assert!(v.rows().iter().any(|r| matches!(r.item, Item::Span(i) if model::matches(&tree.spans()[i], "cargo"))));
        });
        v.update(cx, |v, cx| assert!(v.escape(cx)));
        v.read_with(cx, |v, _| assert!(v.rows().iter().all(|r| r.depth == 0)));
    }

    /// VEL-152: the filter keeps the keys, as Spotlight's: what's typed puts the selection on the first match, ↓ ↑ move
    /// it, the next letter still filters, and ↩ opens the selected row.
    #[gpui::test]
    fn the_filter_keeps_the_keys_while_arrows_move_the_selection_and_return_opens_it(cx: &mut TestAppContext) {
        cx.update(|cx| {
            next_theme::install(cx, "night");
            next_ui::text_input::bind_keys(cx);
        });
        let (v, cx) = cx.add_window_view(|_, cx| TraceViewHost(new(next_board::fixture(), Some("ch_28818".into()), cx)));
        let v = v.read_with(cx, |h, _| h.0.clone());
        cx.update(|window, cx| {
            window.focus(&v.read(cx).filter.focus_handle(cx));
            window.draw(cx).clear();
        });
        let typing = |v: &Entity<TraceView>, cx: &mut gpui::VisualTestContext| {
            cx.update(|window, cx| (v.read(cx).filter.focus_handle(cx).is_focused(window), v.read(cx).filter.read(cx).value().to_string()))
        };
        cx.simulate_input("carg");
        cx.run_until_parked();
        let (rows, first) = v.read_with(cx, |v, _| (v.rows().iter().map(|r| r.id.clone()).collect::<Vec<_>>(), v.selected()));
        let wanted = v.read_with(cx, |v, _| {
            let tree = v.tree().unwrap();
            v.rows()
                .iter()
                .find(|r| match r.item {
                    Item::Span(i) => model::matches(&tree.spans()[i], "carg"),
                    Item::Group(g) => tree.groups[g].title().to_lowercase().contains("carg"),
                })
                .map(|r| r.id.clone())
        });
        assert!(wanted.is_some(), "the fixture's trace has a row for carg");
        assert_eq!(first, wanted, "what's typed puts the selection on the first match");
        let at = rows.iter().position(|r| Some(r) == first.as_ref()).unwrap();
        assert!(rows.len() > at + 1, "a row under the first match: {rows:?}");

        cx.simulate_keystrokes("down");
        assert_eq!(v.read_with(cx, |v, _| v.selected()).as_ref(), Some(&rows[at + 1]), "↓: the next row");
        assert_eq!(typing(&v, cx), (true, "carg".to_string()), "↓ leaves the keys and the words in the filter");
        cx.simulate_keystrokes("up");
        assert_eq!(v.read_with(cx, |v, _| v.selected()), first, "↑: back up");
        assert_eq!(typing(&v, cx), (true, "carg".to_string()));

        cx.simulate_keystrokes("down");
        cx.simulate_input("o");
        cx.run_until_parked();
        assert_eq!(typing(&v, cx), (true, "cargo".to_string()), "the next letter still filters");

        let sel = v.read_with(cx, |v, _| v.selected()).unwrap();
        let before = v.read_with(cx, |v, _| (v.card.clone(), v.open.contains(&sel)));
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        let after = v.read_with(cx, |v, _| (v.card.clone(), v.open.contains(&sel)));
        assert_ne!(after, before, "↩ opened the selected row (its card, or the group)");
        assert_eq!(typing(&v, cx), (true, "cargo".to_string()), "↩ keeps the words and the keys in the filter");
    }

    #[gpui::test]
    fn a_thread_without_work_says_so(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "night"));
        let v = cx.update(|cx| new(next_board::fixture(), Some("ch_nope".into()), cx));
        v.read_with(cx, |v, _| {
            assert!(v.tree().is_none());
            assert!(v.rows().is_empty());
        });
    }

    #[test]
    fn a_card_has_its_numbers() {
        let b = next_board::fixture();
        let tree = Tree::new(Trace::from_pb(&b.borrow().trace("ch_28818").unwrap()));
        let llm = tree.spans().iter().position(|s| s.kind == Kind::Llm && s.end.is_some()).unwrap();
        let cells = card_cells(&tree, llm, tree.spans()[llm].end.unwrap(), false);
        assert_eq!(cells.iter().map(|c| c.0).collect::<Vec<_>>(), ["Duration", "Started", "Cost", "Tokens in", "Tokens out", "Cached"]);
        let agent = tree.roots[0];
        let cells = card_cells(&tree, agent, tree.trace.last(), false);
        assert!(cells.iter().any(|c| c.0 == "Runs"));
    }

    #[gpui::test]
    fn the_trees_focus_is_the_input_that_has_it(cx: &mut TestAppContext) {
        cx.update(|cx| {
            next_theme::install(cx, "night");
            next_ui::text_input::bind_keys(cx);
        });
        let (v, cx) = cx.add_window_view(|_, cx| TraceViewHost(new(next_board::fixture(), Some("ch_28818".into()), cx)));
        let v = v.read_with(cx, |h, _| h.0.clone());
        cx.update(|window, cx| {
            next_ui::a11y::attach_untethered(window, cx, "test");
            next_ui::a11y::add_screen(cx, &v);
            window.focus(&v.read(cx).filter.focus_handle(cx));
            window.draw(cx).clear();
            assert_eq!(next_ui::a11y::focused(cx, window), NodeId(A_FILTER));
            window.focus(&v.read(cx).focus);
            window.draw(cx).clear();
            assert_eq!(next_ui::a11y::focused(cx, window), NodeId(A_ROW0), "the selected row");
        });
    }

    #[gpui::test]
    fn a_focus_request_on_the_filter_gives_the_input_gpui_focus(cx: &mut TestAppContext) {
        cx.update(|cx| {
            next_theme::install(cx, "night");
            next_ui::text_input::bind_keys(cx);
        });
        let (v, cx) = cx.add_window_view(|_, cx| TraceViewHost(new(next_board::fixture(), Some("ch_28818".into()), cx)));
        let v = v.read_with(cx, |h, _| h.0.clone());
        let req = |action, data| accesskit::ActionRequest {
            action,
            target_tree: accesskit::TreeId::ROOT,
            target_node: NodeId(A_FILTER),
            data,
        };
        cx.update(|window, cx| {
            next_ui::a11y::attach_untethered(window, cx, "test");
            next_ui::a11y::add_screen(cx, &v);
            window.focus(&v.read(cx).focus);
            window.draw(cx).clear();
            assert!(!v.read(cx).filter.focus_handle(cx).is_focused(window));
            next_ui::a11y::perform(cx, window, req(A11yAction::Focus, None));
            window.draw(cx).clear();
            assert!(v.read(cx).filter.focus_handle(cx).is_focused(window), "Focus puts GPUI's focus on the input");
            assert_eq!(next_ui::a11y::focused(cx, window), NodeId(A_FILTER));
            // set-value on an input focuses it too
            window.focus(&v.read(cx).focus);
            window.draw(cx).clear();
            let data = Some(accesskit::ActionData::Value("openrouter".into()));
            next_ui::a11y::perform(cx, window, req(A11yAction::SetValue, data));
            window.draw(cx).clear();
            assert!(v.read(cx).filter.focus_handle(cx).is_focused(window));
            assert_eq!(v.read(cx).filter.read(cx).value(), "openrouter");
        });
    }

    #[gpui::test]
    fn narrower_than_560_points_each_row_s_bar_goes_under_its_name(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "night"));
        let (host, cx) = cx.add_window_view(|_, cx| TraceViewHost(new(next_board::fixture(), Some("ch_28818".into()), cx)));
        let v = host.read_with(cx, |h, _| h.0.clone());
        let draw = |cx: &mut gpui::VisualTestContext| {
            for _ in 0..2 {
                cx.update(|w, cx| {
                    w.refresh();
                    w.draw(cx).clear();
                });
                cx.run_until_parked();
            }
        };
        let row_h = |v: &TraceView, ix: usize| f32::from(v.list.bounds_for_item(ix).expect("the row is drawn").size.height);
        cx.simulate_resize(size(px(1000.), px(700.)));
        v.update(cx, |v, cx| {
            open_all(v);
            v.relayout(cx);
            v.reveal = None;
        });
        draw(cx);
        let n = v.read_with(cx, |v, _| v.rows().len());
        assert!(n > 6, "enough rows to scroll: {n}");
        v.update(cx, |v, _| v.list.scroll_to(ListOffset { item_ix: 3, offset_in_item: px(0.) }));
        draw(cx);
        v.read_with(cx, |v, _| {
            assert!(!v.is_narrow());
            assert!((row_h(v, 3) - 32.).abs() < 0.5, "a wide row is 32 high: {}", row_h(v, 3));
        });
        cx.simulate_resize(size(px(420.), px(700.)));
        draw(cx);
        v.read_with(cx, |v, _| {
            assert!(v.is_narrow(), "420 points is narrow");
            assert!((row_h(v, 3) - 50.).abs() < 0.5, "a narrow row is 50 high, its bar under its name: {}", row_h(v, 3));
            assert_eq!(v.list.logical_scroll_top().item_ix, 3, "the row at the top stays at the top");
        });
        cx.simulate_resize(size(px(800.), px(700.)));
        draw(cx);
        v.read_with(cx, |v, _| {
            assert!(!v.is_narrow());
            assert!((row_h(v, 3) - 32.).abs() < 0.5, "wide again: {}", row_h(v, 3));
            assert_eq!(v.list.logical_scroll_top().item_ix, 3);
        });
    }

    /// Every row that folds, opened: the whole tree shows.
    fn open_all(v: &mut TraceView) {
        let tree = v.tree.clone().unwrap();
        for (i, kids) in tree.items.iter().enumerate() {
            if !kids.is_empty() {
                v.open.insert(tree.spans()[i].id.clone());
            }
        }
        v.open.extend(tree.groups.iter().map(|g| g.id.clone()));
    }

    /// Where a row is drawn, from the top of the list's viewport.
    fn row_y(v: &TraceView, ix: usize) -> f32 {
        let b = v.list.bounds_for_item(ix).expect("the row is drawn");
        f32::from(b.origin.y - v.list.viewport_bounds().origin.y)
    }

    fn pct(v: &mut [f64], q: f64) -> f64 {
        v.sort_by(f64::total_cmp);
        v[((v.len() - 1) as f64 * q).round() as usize]
    }

    #[gpui::test]
    fn older_days_come_in_above_as_its_scrolled_up_and_the_rows_on_screen_stay_put(cx: &mut TestAppContext) {
        use gpui::{ScrollDelta, ScrollWheelEvent};
        cx.update(|cx| next_theme::install(cx, "night"));
        let thread = next_board::trace_pages::THREAD;
        let (host, cx) = cx.add_window_view(|_, cx| TraceViewHost(new(next_board::fixture(), Some(thread.into()), cx)));
        let v = host.read_with(cx, |h, _| h.0.clone());
        let draw = |cx: &mut gpui::VisualTestContext| cx.update(|window, cx| window.draw(cx).clear());
        // the newest day, its agents and runs open: 2 agents, 50 runs, 450 calls
        v.update(cx, |v, cx| {
            open_all(v);
            v.relayout(cx);
        });
        draw(cx);
        let (rows, anchor_id, y0, middle) = v.read_with(cx, |v, _| {
            assert_eq!(v.pages(), 1);
            assert_eq!(v.older(), Older::Ask);
            let ids: Vec<&str> = v.rows().iter().take(3).map(|r| r.id.as_str()).collect();
            assert_eq!(ids, ["a:vel29-term2", "r:0.0", "l:0.0.0"], "an open agent, its open run, then a call");
            (v.rows().len(), v.rows()[2].id.clone(), row_y(v, 2), v.list.viewport_bounds().center())
        });
        assert_eq!(rows, 502);
        let wheel = |cx: &mut gpui::VisualTestContext, dy: f32| {
            cx.simulate_event(ScrollWheelEvent { position: middle, delta: ScrollDelta::Pixels(point(px(0.), px(dy))), ..Default::default() });
            cx.run_until_parked();
        };
        // frame time, headless: a 120 px scroll and its frame (layout, prepaint, paint; GPUI's test platform shapes no
        // text and has no GPU, so the real window's is more), down then back, never up to the top
        let time = |cx: &mut gpui::VisualTestContext, n: usize| -> Vec<f64> {
            (0..n)
                .map(|i| {
                    wheel(cx, if (i / 20) % 2 == 0 { -120. } else { 120. });
                    let t = Instant::now();
                    draw(cx);
                    t.elapsed().as_secs_f64() * 1000.
                })
                .collect()
        };
        // the newest day alone, for comparison
        // (the selected row's reveal, from opening them all, would put it back at the top)
        v.update(cx, |v, _| {
            v.reveal = None;
            v.list.scroll_to(ListOffset { item_ix: 250, offset_in_item: px(0.) });
        });
        draw(cx);
        let mut small = time(cx, 80);
        assert!(v.read_with(cx, |v, _| v.list.logical_scroll_top().item_ix) > 200, "timed in the middle");
        v.update(cx, |v, cx| {
            v.list.scroll_to(ListOffset::default());
            v.last_top = (0, 0.);
            cx.notify();
        });
        draw(cx);
        assert_eq!(v.read_with(cx, |v, _| (v.pages(), v.list.logical_scroll_top().item_ix)), (1, 0));

        // at the top, scrolled up: the day before comes in above; the first row on screen that isn't open stays put
        wheel(cx, 200.);
        draw(cx);
        v.read_with(cx, |v, _| {
            assert_eq!(v.pages(), 2);
            assert_eq!(v.rows().len(), 552, "the day before's 50 runs, folded, under the agents they're of");
            let ix = v.rows().iter().position(|r| r.id == anchor_id).unwrap();
            assert_eq!(ix, 27, "the first agent's 25 older runs came in above its newest run");
            assert_eq!(v.list.logical_scroll_top().item_ix, 25);
            assert!((row_y(v, ix) - y0).abs() < 0.5, "{anchor_id} was at {y0}, now at {}", row_y(v, ix));
            assert_eq!(v.rows()[0].id, "a:vel29-term2", "the agent now starts a day earlier, above");
        });

        // down asks for nothing
        wheel(cx, -100.);
        assert_eq!(v.read_with(cx, |v, _| v.pages()), 2);

        // up and up: a day at a time, until the board has no more
        for _ in 0..40 {
            if v.read_with(cx, |v, _| v.older()) == Older::None {
                break;
            }
            wheel(cx, 4_000.);
            draw(cx);
        }
        v.read_with(cx, |v, _| {
            assert_eq!(v.older(), Older::None);
            assert_eq!(v.pages(), 10);
            assert_eq!(v.rows().len(), 502 + 9 * 50);
            assert_eq!(v.tree().unwrap().spans().len(), 5_002, "5,000 runs and calls, and the 2 agents, once each");
        });

        // the whole of it open: 5,002 rows, and only those on screen are drawn
        v.update(cx, |v, cx| {
            open_all(v);
            v.relayout(cx);
            v.reveal = None;
            v.list.scroll_to(ListOffset { item_ix: 2_500, offset_in_item: px(0.) });
        });
        draw(cx);
        let (drawn, on_screen) = v.read_with(cx, |v, _| {
            assert_eq!(v.rows().len(), 5_002);
            let on_screen = (f32::from(v.list.viewport_bounds().size.height) / 32.).ceil() as usize;
            (v.row_nodes.borrow().len(), on_screen)
        });
        // the list draws what's on screen and 400 px more (overdraw, 12½ rows)
        assert!(drawn >= on_screen && drawn <= on_screen + 14, "{drawn} rows drawn, {on_screen} fit on screen");

        let mut big = time(cx, 80);
        assert!(v.read_with(cx, |v, _| v.list.logical_scroll_top().item_ix) > 2_400, "timed in the middle");
        let (p50, p95, max) = (pct(&mut big, 0.5), pct(&mut big, 0.95), pct(&mut big, 1.));
        let (s50, s95) = (pct(&mut small, 0.5), pct(&mut small, 0.95));
        eprintln!("trace frame, headless: 502 rows p50 {s50:.2} ms p95 {s95:.2} ms; 5,002 rows ({drawn} drawn) p50 {p50:.2} ms p95 {p95:.2} ms max {max:.2} ms");
        assert_eq!(v.read_with(cx, |v, _| v.pages()), 10, "scrolling in the middle asks for nothing");
        // generous, for a busy machine: it was 2.2 s before the axis kept its sums and the slivers were merged
        assert!(p95 < 100., "a frame of 5,002 rows takes {p95:.1} ms at p95");
    }

    /// A board as a live one is to a trace: no page until core's answer comes, then the page as core sends it again
    /// while its runs stream, the version going up with each.
    struct Streaming {
        fixture: next_board::FixtureBoard,
        page: Option<next_board::pb::WaterfallView>,
        version: u64,
    }

    impl next_board::Board for Streaming {
        fn me(&self) -> String {
            self.fixture.me()
        }
        fn counts(&self) -> next_board::Counts {
            self.fixture.counts()
        }
        fn projects(&self) -> Vec<next_board::Project> {
            vec![]
        }
        fn channels(&self) -> Vec<next_board::Channel> {
            vec![]
        }
        fn groups(&self) -> Vec<next_board::Group> {
            vec![]
        }
        fn inbox(&self) -> Vec<next_board::Thread> {
            vec![]
        }
        fn needs_you(&self) -> Vec<next_board::Thread> {
            vec![]
        }
        fn tasks(&self, _: &str) -> Vec<next_board::Task> {
            vec![]
        }
        fn panes(&self) -> Vec<next_board::Pane> {
            vec![]
        }
        fn posts(&self, _: &str) -> Vec<next_board::Post> {
            vec![]
        }
        fn reply(&mut self, _: &str, _: &str) -> Option<next_board::Post> {
            None
        }
        fn read(&mut self, _: &str) {}
        fn version(&self) -> u64 {
            self.version
        }
        fn trace(&self, _: &str) -> Option<next_board::pb::WaterfallView> {
            self.page.clone()
        }
    }

    #[gpui::test]
    fn a_live_boards_trace_shows_once_it_comes_and_grows_as_its_runs_stream_keeping_the_rows_on_screen_put(cx: &mut TestAppContext) {
        use next_board::Board;
        cx.update(|cx| next_theme::install(cx, "night"));
        let thread = next_board::trace_pages::THREAD;
        let fixture = next_board::FixtureBoard::new();
        let newest = fixture.trace(thread).unwrap();
        let live = Rc::new(RefCell::new(Streaming { fixture, page: None, version: 1 }));
        let board: next_board::SharedBoard = live.clone();
        let (host, cx) = cx.add_window_view(|_, cx| TraceViewHost(new(board, Some(thread.into()), cx)));
        let v = host.read_with(cx, |h, _| h.0.clone());
        let draw = |cx: &mut gpui::VisualTestContext| cx.update(|window, cx| window.draw(cx).clear());
        // (the ticker looks every ¼ s while a page is on its way or the trace is live, else every second)
        let tick = |cx: &mut gpui::VisualTestContext| {
            cx.executor().advance_clock(Duration::from_millis(1_100));
            cx.run_until_parked();
        };
        // core hasn't answered: nothing to show, and it keeps looking
        tick(cx);
        assert!(v.read_with(cx, |v, _| v.tree().is_none()));
        // its answer: the trace, folded to its agents
        {
            let mut b = live.borrow_mut();
            b.page = Some(newest.clone());
            b.version += 1;
        }
        tick(cx);
        let rows = v.read_with(cx, |v, _| {
            assert_eq!(v.tree().map(|t| t.spans().len()), Some(502));
            assert!(v.rows().iter().all(|r| r.depth == 0));
            v.rows().len()
        });
        assert_eq!(rows, 2, "its 2 agents");
        // opened, and scrolled down into the second agent's runs
        v.update(cx, |v, cx| {
            open_all(v);
            v.relayout(cx);
            v.reveal = None;
            v.list.scroll_to(ListOffset { item_ix: 400, offset_in_item: px(6.) });
        });
        draw(cx);
        let (top_id, ix0, y0) = v.read_with(cx, |v, _| {
            let ix = v.list.logical_scroll_top().item_ix + 1;
            (v.rows()[ix].id.clone(), ix, row_y(v, ix))
        });
        // the board changes but not the trace (a post elsewhere): nothing moves
        live.borrow_mut().version += 1;
        tick(cx);
        assert_eq!(v.read_with(cx, |v, _| v.rows().len()), 502);
        // core streams the first agent's run: a new run in its page, under that agent's last, above what's on screen
        let mut grown = newest.clone();
        let mut run = grown.spans.iter().find(|s| s.id == "r:0.0").unwrap().clone();
        run.id = "r:live".into();
        run.start_ms = grown.spans.iter().map(|s| s.end_ms.unwrap_or(s.start_ms)).max().unwrap() + 1_000;
        run.end_ms = None;
        let at = grown.spans.iter().rposition(|s| s.id.starts_with("r:0.") || s.id.starts_with("l:0.")).unwrap() + 1;
        grown.spans.insert(at, run);
        {
            let mut b = live.borrow_mut();
            b.page = Some(grown);
            b.version += 1;
        }
        tick(cx);
        draw(cx);
        v.read_with(cx, |v, _| {
            assert_eq!(v.tree().map(|t| t.spans().len()), Some(503));
            assert_eq!(v.rows().len(), 503, "the new run, as one row");
            let new_ix = v.rows().iter().position(|r| r.id == "r:live").expect("the new run's row");
            let ix = v.rows().iter().position(|r| r.id == top_id).unwrap();
            assert!(new_ix < ix, "it came in above what's on screen: {new_ix} < {ix}");
            assert_eq!(ix, ix0 + 1);
            assert!((row_y(v, ix) - y0).abs() < 0.5, "{top_id} was at {y0}, now at {}", row_y(v, ix));
        });
    }

    struct TraceViewHost(Entity<TraceView>);
    impl Render for TraceViewHost {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size_full().child(self.0.clone())
        }
    }
}
