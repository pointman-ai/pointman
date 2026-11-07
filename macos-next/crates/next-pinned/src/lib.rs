//! Pinned (MB-624; docs/dev/pins.md): your pinned posts and side threads, the newest pin first, as the Mac app's
//! Pinned panel (macos/MessageBoardMac/Views/PinnedListView.swift, its rows PostPins.swift's `PinnedRow`). A row: its
//! author, their words (or "Deleted post"), its thread and channel, and when you pinned it. A click or ↩ (l) opens it:
//! its post where it is, a side pin's side thread beside its thread, a deleted post's thread at its start
//! (`PinnedEvent::Open`, which the app follows). keys.toml's `pinned.*` move through the rows: j k ↑↓, gg Home, ⇧G End.
//!
//! ⌫ or ⇧P (`pinned.unpin`) unpins the selected one (`PinnedEvent::Unpin`: the window does the write, at once with
//! Undo, as it does ⇧P on a post), the selection on to the next. Not here: the row's right-click menu, the stale banner and "Pins need an
//! update" (the board doesn't say why pins aren't read yet), the pinned tint (the themes' `pinned` hue isn't in
//! next-theme's palette: the pin is drawn in `warm`), and a row's references (⌥⌘L).
//!
//! Node ids 220_000 to 229_999.

use std::time::Instant;

use gpui::{
    App, Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight, IntoElement, KeyDownEvent, Render, ScrollHandle,
    SharedString, Window, div, prelude::*, rems,
};
use next_actions::{Keys, Outcome, Stroke};
use next_board::{Pin, SharedBoard};
use next_posts::text::with_alpha;
use next_theme::palette;
use next_ui::a11y::{self, Fragment, Screen};
use next_ui::accesskit::{self, Action as A11yAction, Node, NodeId, Role};
use next_ui::{Rects, arect, forget, track};

/// this screen's node ids: 220_000 to 229_999
pub const A_ROOT: u64 = 220_000;
pub const A_HEADER: u64 = 220_001;
pub const A_LIST: u64 = 220_002;
/// nothing pinned yet, or not read yet
pub const A_EMPTY: u64 = 220_003;
/// a pin's row: + its place (up to `ROWS`)
pub const A_ROW0: u64 = 220_100;
const A_END: u64 = 230_000;
const ROWS: usize = 800;

/// keys.toml's place for these keys
pub const PLACE: &str = "pinned";
/// the `pinned.*` actions this panel does
pub const RUNS: [&str; 6] = ["pinned.next", "pinned.previous", "pinned.first", "pinned.last", "pinned.open", "pinned.unpin"];

/// The empty list's words (PinnedEmpty).
pub const EMPTY_TITLE: &str = "Nothing pinned yet";
pub const EMPTY_NOTE: &str = "Pin a post or a side thread from its menu: it keeps its tint in the thread, and shows up here.";
/// before the board has read them (LoadingView)
pub const LOADING: &str = "Loading…";

/// What Pinned asks of the window it's in.
#[derive(Clone, Debug, PartialEq)]
pub enum PinnedEvent {
    /// open a pin: its post in its thread, or (`side`) the side thread of `post` beside its thread
    Open { thread: String, post: String, side: bool },
    /// unpin it (⌫, ⇧P): the window does it, with Undo, and Pinned reads the board again
    Unpin { post: String },
}

/// The move a key makes (ListKeys.Move).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Move {
    Next,
    Previous,
    First,
    Last,
}

impl Move {
    /// The row it lands on from the selected one (none: the next is the first, the previous the last); None past an
    /// end (ListKeys.Move.index).
    pub fn index(self, here: Option<usize>, count: usize) -> Option<usize> {
        let i: isize = match self {
            Move::Next => here.map_or(0, |h| h as isize + 1),
            Move::Previous => here.map_or(count as isize - 1, |h| h as isize - 1),
            Move::First => 0,
            Move::Last => count as isize - 1,
        };
        (0..count as isize).contains(&i).then_some(i as usize)
    }
}

pub struct PinnedView {
    board: SharedBoard,
    /// the board's pins as last read; None: not read yet
    pins: Option<Vec<Pin>>,
    /// the selected pin's post
    pub selected: Option<String>,
    keys: Keys,
    focus: FocusHandle,
    rects: Rects,
    scroll: ScrollHandle,
    /// the time "pinned 4 min. ago" counts from (unix seconds); None: the clock's
    pub now: Option<i64>,
}

/// The panel, on the board's pins.
pub fn view(board: SharedBoard, cx: &mut App) -> Entity<PinnedView> {
    cx.new(|cx| PinnedView::new(board, cx))
}

impl EventEmitter<PinnedEvent> for PinnedView {}

impl PinnedView {
    pub fn new(board: SharedBoard, cx: &mut Context<Self>) -> PinnedView {
        let pins = board.borrow().pins();
        PinnedView {
            board,
            pins,
            selected: None,
            keys: Keys::builtin(),
            focus: cx.focus_handle(),
            rects: Rects::default(),
            scroll: ScrollHandle::new(),
            now: None,
        }
    }

    /// The pins as shown, newest first; none until read.
    pub fn pins(&self) -> &[Pin] {
        self.pins.as_deref().unwrap_or_default()
    }

    /// whether the board has read them
    pub fn loaded(&self) -> bool {
        self.pins.is_some()
    }

    /// Reads the pins again from the board. The selected one gone (unpinned on another device): the one now in its
    /// place, else the last, else none.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        let old: Vec<String> = self.pins().iter().map(|p| p.post.clone()).collect();
        self.pins = self.board.borrow().pins();
        if let Some(id) = self.selected.clone()
            && !self.pins().iter().any(|p| p.post == id)
        {
            let at = old.iter().position(|p| *p == id).unwrap_or(0);
            let new = self.pins();
            self.selected = (!new.is_empty()).then(|| new[at.min(new.len() - 1)].post.clone());
        }
        cx.notify();
    }

    /// Your key settings (`app.keys.*`), for `pinned.*`'s keys.
    pub fn adopt_keys(&mut self, values: &std::collections::HashMap<String, Vec<String>>) {
        self.keys.adopt(values);
    }

    fn index(&self) -> Option<usize> {
        let id = self.selected.as_ref()?;
        self.pins().iter().position(|p| &p.post == id)
    }

    /// The selected pin, if one is.
    pub fn picked(&self) -> Option<&Pin> {
        self.index().map(|i| &self.pins()[i])
    }

    pub fn move_by(&mut self, m: Move, cx: &mut Context<Self>) {
        if let Some(i) = m.index(self.index(), self.pins().len()) {
            self.selected = Some(self.pins()[i].post.clone());
            self.scroll.scroll_to_item(i);
            cx.notify();
        }
    }

    /// Selects a pin and opens it where it opens; a deleted post whose thread is gone too opens nothing.
    pub fn open(&mut self, post: &str, cx: &mut Context<Self>) {
        let Some(pin) = self.pins().iter().find(|p| p.post == post).cloned() else { return };
        self.selected = Some(pin.post.clone());
        if let Some(at) = pin.opens() {
            cx.emit(PinnedEvent::Open { thread: at.thread, post: at.post, side: at.side });
        }
        cx.notify();
    }

    /// The keys to Pinned (the selected row, else the newest).
    pub fn take_keys(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.index().is_none() {
            self.selected = self.pins().first().map(|p| p.post.clone());
        }
        window.focus(&self.focus);
        cx.notify();
    }

    /// whether Pinned has the keys
    pub fn has_keys(&self, window: &Window, _cx: &App) -> bool {
        self.focus.is_focused(window)
    }

    /// keys.toml's `pinned.*` that Pinned does: Next, Previous, Newest and Oldest Pin, and Open (with a pin selected).
    /// False: not one it does, or nothing selected for Open or Unpin.
    pub fn run(&mut self, id: &str, _window: &mut Window, cx: &mut Context<Self>) -> bool {
        match id {
            "pinned.next" => self.move_by(Move::Next, cx),
            "pinned.previous" => self.move_by(Move::Previous, cx),
            "pinned.first" => self.move_by(Move::First, cx),
            "pinned.last" => self.move_by(Move::Last, cx),
            "pinned.open" => match self.selected.clone() {
                Some(post) if self.index().is_some() => self.open(&post, cx),
                _ => return false,
            },
            "pinned.unpin" => match self.selected.clone() {
                Some(post) if self.index().is_some() => cx.emit(PinnedEvent::Unpin { post }),
                _ => return false,
            },
            _ => return false,
        }
        true
    }

    fn on_key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(stroke) = Stroke::from_gpui(&e.keystroke) else { return };
        match self.keys.feed(&stroke, PLACE, false, false, Instant::now()) {
            Outcome::Act(id) => {
                if self.run(&id, window, cx) {
                    cx.stop_propagation();
                }
            }
            // the first of a sequence (g of gg), or the Esc that dropped one
            Outcome::Hold => cx.stop_propagation(),
            Outcome::Pass => {}
        }
    }

    fn now(&self) -> i64 {
        self.now.unwrap_or_else(next_posts::fmt::now)
    }
}

/// Whether a key is Pinned's own while it has the keys, so the window lets it through: one of the `pinned.*` it does
/// (as you've set them), the next of a sequence it's waiting on, or the Esc that drops one. ⌫ and ⇧P (Unpin) aren't.
pub fn owns(ks: &gpui::Keystroke, v: &PinnedView, window: &Window, cx: &App) -> bool {
    if !v.has_keys(window, cx) {
        return false;
    }
    let Some(stroke) = Stroke::from_gpui(ks) else { return false };
    let waiting = v.keys.waiting(PLACE, Instant::now());
    if waiting && stroke.key == "escape" && stroke.mods == 0 {
        return true;
    }
    let mut after: Vec<Stroke> = if waiting { v.keys.pending.as_ref().map(|p| p.steps.clone()).unwrap_or_default() } else { vec![] };
    after.push(stroke.clone());
    let alone = vec![stroke];
    RUNS.iter().flat_map(|id| v.keys.keys(id)).any(|t| [&after, &alone].iter().any(|steps| t.steps == **steps || t.continues(steps)))
}

/// "just now", "4 min. ago", "3 hr. ago", "2 days ago", "1 wk. ago", "5 mo. ago", "1 yr. ago": Swift's `Fmt.ago`
/// (RelativeDateTimeFormatter, short).
pub fn ago(then: i64, now: i64) -> String {
    if then <= 0 {
        return "never".into();
    }
    let s = now - then;
    if s < 45 {
        return "just now".into();
    }
    let (n, unit) = match s {
        45..3_600 => (((s as f64) / 60.).round().clamp(1., 59.) as i64, "min."),
        3_600..86_400 => (s / 3_600, "hr."),
        86_400..604_800 => (s / 86_400, if s < 172_800 { "day" } else { "days" }),
        604_800..2_592_000 => (s / 604_800, "wk."),
        2_592_000..31_536_000 => (s / 2_592_000, "mo."),
        _ => (s / 31_536_000, "yr."),
    };
    format!("{n} {unit} ago")
}

/// For VoiceOver: what it is, by whom and where, and when you pinned it (PostPin.spoken).
pub fn spoken(pin: &Pin, now: i64) -> String {
    let words = if pin.missing { "Deleted post" } else { pin.excerpt.as_str() };
    format!("{words}, by {}, in {}, pinned {}", pin.author_name, pin.place(), ago(pin.pinned_at, now))
}

/// Swift's identifier for a pin's row: `pinned-<its post's number>`.
pub fn row_id(pin: &Pin) -> String {
    format!("pinned-{}", pin.post.strip_prefix("post_").unwrap_or(&pin.post))
}

// ---- drawing

impl PinnedView {
    fn row(&self, ix: usize, pin: &Pin, keys_here: bool, cx: &mut Context<Self>) -> gpui::AnyElement {
        let p = palette(cx).clone();
        let on = self.selected.as_deref() == Some(pin.post.as_str());
        let post = pin.post.clone();
        let words = if pin.missing {
            div().text_sm().italic().text_color(p.dim).child("Deleted post")
        } else {
            div().text_sm().text_color(p.text).line_clamp(3).child(pin.excerpt.clone())
        };
        let place = pin.place();
        div()
            .id(SharedString::from(row_id(pin)))
            .relative()
            .flex()
            .items_start()
            .gap(rems(0.6))
            .px(rems(0.6))
            .py(rems(0.45))
            .rounded(rems(0.4))
            .cursor_pointer()
            .when(on && keys_here, |d| d.bg(with_alpha(p.accent, 0.22)).border_1().border_color(with_alpha(p.accent, 0.6)))
            .when(on && !keys_here, |d| d.bg(with_alpha(p.text, 0.08)).border_1().border_color(gpui::transparent_black()))
            .when(!on, |d| d.border_1().border_color(gpui::transparent_black()))
            .child(track(&self.rects, A_ROW0 + ix as u64))
            .child(next_posts::post::avatar(&pin.author_name, false, &p).flex_none())
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(rems(0.15))
                    .child(
                        div()
                            .flex()
                            .items_baseline()
                            .gap(rems(0.35))
                            .child(div().flex_none().text_xs().text_color(p.warm).child(if pin.side { "◉" } else { "📌" }))
                            .child(div().min_w_0().truncate().text_sm().font_weight(FontWeight::SEMIBOLD).text_color(p.text).child(pin.author_name.clone()))
                            .child(div().flex_1())
                            .child(div().flex_none().text_xs().text_color(p.dim).child(ago(pin.pinned_at, self.now()))),
                    )
                    .child(words)
                    .when(!place.is_empty(), |d| d.child(div().truncate().text_xs().text_color(p.dim).child(place))),
            )
            .on_click(cx.listener(move |v, _, window, cx| {
                window.focus(&v.focus);
                v.open(&post, cx);
            }))
            .into_any_element()
    }
}

impl Focusable for PinnedView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for PinnedView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        forget(&self.rects, A_ROOT..A_END);
        a11y::request(window, cx);
        let p = palette(cx).clone();
        let keys_here = self.focus.is_focused(window);
        let count = self.pins().len();
        let header = div()
            .relative()
            .flex()
            .items_baseline()
            .gap(rems(0.6))
            .px(rems(1.25))
            .pt(rems(1.0))
            .pb(rems(0.5))
            .child(track(&self.rects, A_HEADER))
            .child(div().text_size(rems(1.4)).font_weight(FontWeight::BOLD).text_color(p.text).child("Pinned"))
            .when(count > 0, |d| d.child(div().text_sm().text_color(p.dim).child(format!("{count} pinned"))));
        let body = if count == 0 {
            let (title, note) = if self.loaded() { (EMPTY_TITLE, Some(EMPTY_NOTE)) } else { (LOADING, None) };
            div()
                .relative()
                .flex_1()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(rems(0.4))
                .px(rems(2.0))
                .child(track(&self.rects, A_EMPTY))
                .child(div().text_size(rems(1.1)).font_weight(FontWeight::SEMIBOLD).text_color(if note.is_some() { p.text } else { p.dim }).child(title))
                .children(note.map(|n| div().max_w(rems(24.0)).text_sm().text_color(p.dim).text_center().child(n)))
                .into_any_element()
        } else {
            let rows: Vec<gpui::AnyElement> =
                self.pins().to_vec().iter().take(ROWS).enumerate().map(|(i, pin)| self.row(i, pin, keys_here, cx)).collect();
            div()
                .id("pinned-list")
                .relative()
                .flex_1()
                .min_h_0()
                .child(track(&self.rects, A_LIST))
                .child(
                    div()
                        .id("pinned-scroll")
                        .size_full()
                        .overflow_y_scroll()
                        .track_scroll(&self.scroll)
                        .flex()
                        .flex_col()
                        .gap(rems(0.1))
                        .px(rems(0.6))
                        .pb(rems(1.0))
                        .children(rows),
                )
                .into_any_element()
        };
        div()
            .id("pinned")
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(p.top)
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .child(track(&self.rects, A_ROOT))
            .child(header)
            .child(body)
    }
}

impl Screen for PinnedView {
    fn rects(&self) -> Rects {
        self.rects.clone()
    }

    fn focus(&self, window: &Window, _cx: &App) -> Option<NodeId> {
        if !self.focus.is_focused(window) {
            return None;
        }
        Some(NodeId(match self.index() {
            Some(i) if i < ROWS => A_ROW0 + i as u64,
            _ if self.pins().is_empty() => A_ROOT,
            _ => A_LIST,
        }))
    }

    fn fragment(&self, _cx: &App) -> Fragment {
        let rects = self.rects.borrow();
        let mut nodes: Vec<(NodeId, Node)> = vec![];
        let put = |nodes: &mut Vec<(NodeId, Node)>, id: u64, mut n: Node| -> Option<NodeId> {
            let b = rects.get(&id)?;
            n.set_bounds(arect(*b));
            nodes.push((NodeId(id), n));
            Some(NodeId(id))
        };
        let pins = self.pins();
        let mut kids = vec![];
        let mut h = Node::new(Role::Heading);
        h.set_label(if pins.is_empty() { "Pinned".to_string() } else { format!("Pinned, {} pinned", pins.len()) });
        kids.extend(put(&mut nodes, A_HEADER, h));
        if pins.is_empty() {
            let mut e = Node::new(Role::Label);
            e.set_label(if self.loaded() { EMPTY_TITLE } else { LOADING });
            if self.loaded() {
                e.set_description(EMPTY_NOTE);
            }
            e.set_author_id(if self.loaded() { "pinned-empty" } else { "loading" });
            kids.extend(put(&mut nodes, A_EMPTY, e));
        } else {
            let now = self.now();
            let mut rows = vec![];
            for (i, pin) in pins.iter().enumerate().take(ROWS) {
                let mut n = Node::new(Role::ListItem);
                n.set_label(spoken(pin, now));
                n.set_author_id(row_id(pin));
                n.set_selected(self.selected.as_deref() == Some(pin.post.as_str()));
                n.add_action(A11yAction::Click);
                n.add_action(A11yAction::Focus);
                rows.extend(put(&mut nodes, A_ROW0 + i as u64, n));
            }
            let mut list = Node::new(Role::List);
            list.set_label("Pinned");
            list.set_author_id("pinned-list");
            list.set_children(rows);
            kids.extend(put(&mut nodes, A_LIST, list));
        }
        let mut root = Node::new(Role::Group);
        root.set_label("Pinned");
        root.set_children(kids);
        if let Some(b) = rects.get(&A_ROOT) {
            root.set_bounds(arect(*b));
        }
        nodes.push((NodeId(A_ROOT), root));
        Fragment { root: NodeId(A_ROOT), nodes, focus: None }
    }

    fn act(&mut self, req: &accesskit::ActionRequest, cx: &mut Context<Self>) -> bool {
        let id = req.target_node.0;
        if !(A_ROW0..A_ROW0 + ROWS as u64).contains(&id) {
            return (A_ROOT..A_END).contains(&id) && req.action == A11yAction::Focus;
        }
        let Some(post) = self.pins().get((id - A_ROW0) as usize).map(|p| p.post.clone()) else { return false };
        match req.action {
            A11yAction::Click => self.open(&post, cx),
            A11yAction::Focus => {
                self.selected = Some(post);
                cx.notify();
            }
            _ => return false,
        }
        true
    }
}

#[cfg(test)]
mod tests;
