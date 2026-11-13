//! The pane area beside a thread (VEL-29, wave 2): the tile tree, open/close/move, and the panes an extension
//! describes through the API (`Pane` from `Board::panes()`): a board's columns, a blocks pane's lines.
//!
//!   - `tiles.rs`: the tree itself (splits, focus, swap, move, resize, zoom, reopen), no GPUI, tested.
//!   - `content.rs`: a `Pane`'s snapshot as plain data to draw (a board's cards, blocks' lines).
//!   - `blocks.rs`: a blocks pane's lines as elements: next-trace's charts, next-posts' lists, files and code.
//!   - `inputs.rs`: its buttons, checklists and forms, which send to the pane's extension (`Board::pane_input`), and a
//!     credential, read-only.
//!   - `slot.rs`: where a native view (a web page) goes, and what its owner must do (`NativeHost`). Not built here.
//!   - `video.rs`: a video pane's pictures, drawn by GPUI (dd-files).
//!   - this file: the view, its actions and its accessibility tree (node ids 130_000 to 139_999).
//!
//! Terminal and call panes are later waves: a tile for one says so. Sizes are rems, colours `palette(cx)`, data `Board`.

pub mod blocks;
pub mod content;
pub mod inputs;
pub mod one;
pub mod slot;
pub mod web;
pub mod tiles;
pub mod video;

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, Focusable, IntoElement, KeyDownEvent, MouseButton, Render, Window, div, prelude::*,
    px, relative, rems,
};
use next_actions::Action;
use next_board::pb::{self, PaneFormat};
use next_board::{Pane, PaneAnswer, PaneInput, SharedBoard};
use next_posts::PostCtx;
use next_theme::tokens::{Fill, Parts, Radius, Space, TypeStyle, Typed, alpha, pt, sky};
use next_theme::{Palette, icon, palette};
use next_ui::a11y::{self, Fragment, Screen};
use next_ui::accesskit::{self, Action as A11yAction, Node, NodeId, Role};
use next_ui::{Rects, Submitted, TextInput, arect, forget, track};

use content::{Body, Line};
use inputs::{Control, PaneState, Seen};
use slot::SharedHost;
use tiles::{Axis, Content, Dir, Node as TreeNode, Tile, TileId, Tiles};

/// this screen's node ids: 130_000 to 139_999
const A_ROOT: u64 = 130_000;
const A_SPLIT_H: u64 = 130_001;
const A_SPLIT_V: u64 = 130_002;
const A_REOPEN: u64 = 130_003;
/// the bar's "open" buttons, one per pane the board lists (up to 30)
const A_OPEN0: u64 = 130_010;
/// a tile's nodes: 131_000 + 10 a place (the tile's id mod 60) + one of these
const A_TILE0: u64 = 131_000;
const T_TILE: u64 = 0;
const T_CLOSE: u64 = 1;
const T_LEFT: u64 = 2;
const T_RIGHT: u64 = 3;
const T_ZOOM: u64 = 4;
const T_SLOT: u64 = 6;
/// a tile's cards: 132_000 + 100 a place + the card's number; a blocks tile's controls (inputs.rs) in the same 100, as
/// a tile is a board or blocks, never both
const A_CARD0: u64 = 132_000;
/// a blocks tile's top-level blocks: 138_000 + 30 a place + the block's number (below 139_800)
const A_BLOCK0: u64 = 138_000;
const A_END: u64 = 140_000;

fn place(id: TileId) -> u64 {
    id % 60
}

/// the `panels.*` actions this view handles are keys.toml's own; it adds none
pub fn actions() -> Vec<Action> {
    vec![]
}

pub struct PanesView {
    board: SharedBoard,
    pub tiles: Tiles,
    rects: Rects,
    focus: FocusHandle,
    native: Option<SharedHost>,
    /// something of GPUI's is drawn over the panes: native views are hidden meanwhile
    overlay: bool,
    /// the native panes the host was told of, so one that stops being drawn is removed there
    placed: HashSet<String>,
    /// the panes the board listed when the view was made
    available: Vec<Pane>,
    /// what next-posts' drawers draw a blocks pane's lists and files with; its tabs and "Show all" redraw this view
    posts: Rc<PostCtx>,
    /// what's been done in each pane's inputs, by the pane's key
    inputs: HashMap<String, PaneState>,
    /// each pane's text and number boxes, by its key then (block, field): the box, its text as last read, and the
    /// field's value it was last set from
    texts: HashMap<String, HashMap<(String, String), (Entity<TextInput>, String)>>,
    text_basis: HashMap<(String, String, String), Option<String>>,
    /// the control the keys are on: its tile and which
    at: Option<(TileId, Control)>,
    /// each blocks tile's controls as last drawn, in order: Tab's order and their accessibility nodes
    seen: HashMap<TileId, Rc<RefCell<Vec<Seen>>>>,
    /// each blocks tile's scroll, so the control the keys are on can be brought into view
    scrolls: RefCell<HashMap<TileId, gpui::ScrollHandle>>,
    /// each video pane's view, by the pane's id (video.rs), and those drawn this frame: one not drawn is out of sight
    videos: RefCell<HashMap<String, Entity<video::VideoView>>>,
    videos_drawn: RefCell<HashSet<String>>,
    /// a timer asks the board what came of the inputs while any waits
    polling: bool,
    /// the board's version when its panes were last read
    seen_version: u64,
    /// a panel of its own showing one pane (VEL-89, one.rs): its spec as kept, with the pane's id once found. None: the
    /// Extensions panel, its bar and tiles
    one: Option<serde_json::Map<String, serde_json::Value>>,
    /// what came of asking the board to open the spec's pane while none it lists is it: None, not asked
    asked: Option<Result<(), String>>,
    /// the panes' ids the board listed when it was asked: the one that comes after is the spec's (one::newly_opened)
    before: Vec<String>,
    /// dd-calls (VEL-109): a call's panel (a spec `{kind: call, call, machine}`, Swift's PaneLayout.Spec.call): the
    /// call's own view in place of a pane's
    call: Option<Entity<next_call::pane::CallView>>,
}

/// What a pane panel asks of the window it's in.
#[derive(Clone, Debug, PartialEq)]
pub enum PanesEvent {
    /// close it (a call's Leave, its Close)
    Close,
    /// VEL-103: a credential block's Add: the app's store sheet on `form` (`label` filled in if the block gives a good
    /// one); once it's stored, the app calls `credential_added(pane, block)`
    Credential { form: next_board::ext_forms::ExtensionForm, label: Option<String>, pane: String, block: String },
}

impl gpui::EventEmitter<PanesEvent> for PanesView {}

/// The pane area: Linear's pane open first (the fixture's first), the rest in the bar to open.
pub fn view(board: SharedBoard, cx: &mut App) -> Entity<PanesView> {
    cx.new(|cx| PanesView::new(board, cx))
}

/// One extension's pane in a panel of its own (VEL-89), as the Mac app's `.pane` panel: the board's pane its spec is
/// (one.rs), drawn without the Extensions panel's bar or a strip of its own, as the panel's bar names it. Until the
/// board lists it, the board is asked once to open it (Swift's pane panel asks core once it's shown).
pub fn one_view(board: SharedBoard, spec: serde_json::Map<String, serde_json::Value>, cx: &mut App) -> Entity<PanesView> {
    cx.new(|cx| PanesView::one(board, spec, cx))
}

impl PanesView {
    pub fn new(board: SharedBoard, cx: &mut Context<Self>) -> PanesView {
        let available = board.borrow().panes();
        let mut tiles = Tiles::new();
        if let Some(first) = available.first() {
            tiles.open(Content::Extension(first.clone()));
        }
        let mut posts = PostCtx::new(board.clone(), "");
        let weak = cx.entity().downgrade();
        posts.refresh = Rc::new(move |_, cx| {
            let _ = weak.update(cx, |_, cx| cx.notify());
        });
        PanesView {
            board,
            tiles,
            rects: Rects::default(),
            focus: cx.focus_handle(),
            native: None,
            overlay: false,
            placed: HashSet::new(),
            available,
            posts: Rc::new(posts),
            inputs: HashMap::new(),
            texts: HashMap::new(),
            text_basis: HashMap::new(),
            at: None,
            seen: HashMap::new(),
            scrolls: Default::default(),
            videos: Default::default(),
            videos_drawn: Default::default(),
            polling: false,
            seen_version: 0,
            one: None,
            asked: None,
            before: vec![],
            call: None,
        }
    }
}

// ---- one pane in a panel of its own (VEL-89)
impl PanesView {
    /// See `one_view`.
    pub fn one(board: SharedBoard, spec: serde_json::Map<String, serde_json::Value>, cx: &mut Context<Self>) -> PanesView {
        let mut v = PanesView::new(board, cx);
        v.tiles = Tiles::new();
        // dd-calls: a call's panel shows the call (next-call's view), never a pane of the board's
        if let Some(call) = one::call(&spec) {
            let c = next_call::pane::view(v.board.clone(), call, cx);
            cx.subscribe(&c, |_, _, e: &next_call::pane::CallEvent, cx| match e {
                next_call::pane::CallEvent::Close => cx.emit(PanesEvent::Close),
            })
            .detach();
            v.call = Some(c);
            v.one = Some(spec);
            return v;
        }
        v.one = Some(spec);
        v.find_one();
        v
    }

    /// A call's panel's view, when it's one (dd-calls).
    pub fn call_view(&self) -> Option<Entity<next_call::pane::CallView>> {
        self.call.clone()
    }

    /// Its spec as a layout keeps it (one.rs), with the pane's id once it's found; None for the Extensions panel.
    pub fn spec(&self) -> Option<serde_json::Map<String, serde_json::Value>> {
        self.one.clone()
    }

    /// The pane it shows, once the board lists it.
    pub fn shown_pane(&self) -> Option<&Pane> {
        match self.tiles.tile(self.tiles.focused).map(|t| &t.content) {
            Some(Content::Extension(p)) => Some(p),
            _ => None,
        }
    }

    /// Its name: its pane's title once listed, else its extension's (Swift's paneTitle); the Extensions panel's,
    /// "Extensions".
    pub fn title(&self) -> String {
        if self.call.is_some() {
            return "Call".into();
        }
        match (&self.one, self.shown_pane()) {
            (None, _) => "Extensions".into(),
            (Some(_), Some(p)) => content::title(p),
            (Some(s), None) => one::title(s),
        }
    }

    /// What's up with its pane, said beside its name: opening, away, closed, or why it couldn't be asked for.
    pub fn note(&self) -> Option<String> {
        self.one.as_ref()?;
        // a call's own view says how it's going
        if self.call.is_some() {
            return None;
        }
        match self.shown_pane() {
            Some(p) if content::is_away(p) => Some("away: as it was".into()),
            Some(p) => content::closed_words(p).or_else(|| content::is_opening(p).then(|| "opening…".into())),
            None => match &self.asked {
                Some(Err(why)) => Some(why.clone()),
                _ => Some("opening…".into()),
            },
        }
    }

    /// What its panel's bar names under its name (Swift's PanelTitles.subtitle): what's up with it, else the agent
    /// that opened it (not you), else its machine.
    pub fn subtitle(&self) -> Option<String> {
        self.note().or_else(|| {
            let p = self.shown_pane()?;
            let me = self.board.borrow().me();
            let by = p.opened_by.as_option().map(|m| m.name.clone()).filter(|n| !n.is_empty() && *n != me);
            by.map(|n| format!("@{n}")).or_else(|| p.machine.as_option().map(|m| m.name.clone()).filter(|n| !n.is_empty()))
        })
    }

    /// Whether it shows this pane (by id, else its extension and open).
    pub fn shows(&self, p: &Pane) -> bool {
        self.one.as_ref().is_some_and(|s| one::same(s, p))
    }

    /// Its spec's pane among the board's, into its one tile, the spec taking the pane's id; none listed: the board is
    /// asked once to open it.
    fn find_one(&mut self) {
        if self.call.is_some() {
            return;
        }
        let Some(spec) = self.one.clone() else { return };
        // dd-files: a video pane is its opener's only, so one this app holds no key for (another device's, or this
        // app's before it was quit) isn't the spec's: it opens one of its own, as Swift's restored layout does
        let board = self.board.clone();
        let mine: Vec<Pane> = self
            .available
            .iter()
            .filter(|p| !content::is_video(p) || p.id.as_deref().is_some_and(|id| board.borrow().video_feed(id).is_some()))
            .cloned()
            .collect();
        let came = match &self.asked {
            Some(Ok(())) => one::newly_opened(&spec, &mine, &self.before),
            _ => None,
        };
        match one::find(&spec, &mine).or(came).cloned() {
            Some(p) => {
                if let (Some(s), Some(id)) = (self.one.as_mut(), p.id.clone()) {
                    s.insert("id".into(), serde_json::Value::String(id));
                }
                let t = self.tiles.focused;
                self.tiles.set_content(t, Content::Extension(p));
            }
            None if self.asked.is_none() => {
                let mut ask = spec.clone();
                ask.remove("id");
                self.before = self.available.iter().filter_map(|p| p.id.clone()).collect();
                self.asked = Some(self.board.borrow_mut().open_pane(&ask));
            }
            None => {}
        }
    }
}

impl PanesView {
    // dd-files
    /// A video pane's view: made the first time its tile draws, while the board holds its feed (it was opened here).
    fn video_view(&self, key: &str, content: &Content, cx: &mut Context<Self>) -> Option<Entity<video::VideoView>> {
        if let Some(v) = self.videos.borrow().get(key) {
            return Some(v.clone());
        }
        let feed = self.board.borrow().video_feed(key)?;
        let machine = match content {
            Content::Extension(p) => p.machine.as_option().map(|m| if m.name.is_empty() { m.id.clone() } else { m.name.clone() }).unwrap_or_default(),
            _ => String::new(),
        };
        let v = cx.new(|cx| video::VideoView::new(feed, machine, cx));
        self.videos.borrow_mut().insert(key.to_string(), v.clone());
        Some(v)
    }

    /// After a frame: a video whose tile wasn't drawn is out of sight (paused), and one whose pane the board no longer
    /// lists goes.
    fn videos_seen(&self, cx: &mut Context<Self>) {
        let listed: HashSet<String> = self.board.borrow().panes().iter().filter_map(|p| p.id.clone()).collect();
        self.videos.borrow_mut().retain(|k, _| listed.contains(k));
        let drawn = self.videos_drawn.borrow().clone();
        for (k, v) in self.videos.borrow().iter() {
            if !drawn.contains(k) {
                v.update(cx, |v, _| v.set_visible(false));
            }
        }
    }

    /// The owner of the native views gives its host here (see slot.rs).
    pub fn set_native(&mut self, host: SharedHost, cx: &mut Context<Self>) {
        self.native = Some(host);
        cx.notify();
    }

    /// A menu, popover or sheet opened (or closed) over the panes: a native view can't be covered, so it hides.
    pub fn set_overlay(&mut self, open: bool, cx: &mut Context<Self>) {
        if self.overlay != open {
            self.overlay = open;
            cx.notify();
        }
    }

    /// A native view took a click: the tiles' focus follows it.
    pub fn slot_took_focus(&mut self, tile: TileId, cx: &mut Context<Self>) {
        self.tiles.focus(tile);
        cx.notify();
    }

    /// Reloads the list of panes the board offers.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        self.board.borrow_mut().refresh();
        self.available = self.board.borrow().panes();
        cx.notify();
    }

    /// Opens (or brings forward) an extension's pane.
    pub fn open(&mut self, pane: Pane, cx: &mut Context<Self>) -> TileId {
        let id = self.tiles.open(Content::Extension(pane));
        self.focus_changed();
        cx.notify();
        id
    }

    /// Opens the nth pane the bar lists.
    pub fn open_nth(&mut self, n: usize, cx: &mut Context<Self>) -> Option<TileId> {
        let p = self.available.get(n)?.clone();
        Some(self.open(p, cx))
    }

    pub fn focus_tile(&mut self, id: TileId, cx: &mut Context<Self>) {
        self.tiles.focus(id);
        self.focus_changed();
        cx.notify();
    }

    /// The tile in front changed: a native view's pane takes the key view, anything else gives it back to GPUI.
    fn focus_changed(&mut self) {
        let Some(host) = self.native.clone() else { return };
        match self.tiles.tile(self.tiles.focused).map(|t| &t.content) {
            Some(Content::Extension(p)) if matches!(content::body(p), Body::Native(_)) => {
                host.borrow_mut().take_focus(&tiles::pane_key(p));
            }
            _ => host.borrow_mut().release_focus(),
        }
    }

    /// The panels.* actions of keys.toml, by id. Whether it was one of this view's.
    pub fn run(&mut self, action: &str, cx: &mut Context<Self>) -> bool {
        let t = &mut self.tiles;
        let done = match action {
            "panels.new" | "panels.split_right" => {
                t.split(Axis::H);
                true
            }
            "panels.split_down" => {
                t.split(Axis::V);
                true
            }
            "panels.close" => t.close(None),
            "panels.reopen" => t.reopen().is_some(),
            "panels.zoom" => {
                t.toggle_zoom();
                true
            }
            "panels.even" => {
                t.even();
                true
            }
            "panels.focus_next" => {
                t.step(1);
                true
            }
            "panels.focus_previous" => {
                t.step(-1);
                true
            }
            "panels.focus_left" => t.move_focus(Dir::Left),
            "panels.focus_right" => t.move_focus(Dir::Right),
            "panels.focus_up" => t.move_focus(Dir::Up),
            "panels.focus_down" => t.move_focus(Dir::Down),
            "panels.resize_left" => dir(|| t.resize(Dir::Left)),
            "panels.resize_right" => dir(|| t.resize(Dir::Right)),
            "panels.resize_up" => dir(|| t.resize(Dir::Up)),
            "panels.resize_down" => dir(|| t.resize(Dir::Down)),
            "panels.swap_left" => t.swap(Dir::Left),
            "panels.swap_right" => t.swap(Dir::Right),
            "panels.swap_up" => t.swap(Dir::Up),
            "panels.swap_down" => t.swap(Dir::Down),
            _ => return false,
        };
        if done {
            self.focus_changed();
            cx.notify();
        }
        true
    }

    fn tile_with_place(&self, s: u64) -> Option<TileId> {
        self.tiles.leaves().iter().find(|t| place(t.id) == s).map(|t| t.id)
    }

    fn button(
        &self,
        key: (&'static str, usize),
        node: u64,
        glyph: String,
        cx: &mut Context<Self>,
        f: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> AnyElement {
        let p = palette(cx).clone();
        div()
            .id(key)
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .px(pt(Space::S))
            .h(pt(22.))
            .rounded(pt(Radius::CHIP))
            .cursor_pointer()
            .whitespace_nowrap()
            .text_color(p.text)
            .hover(|d| d.bg(alpha(p.text, Fill::HOVER_TARGET)))
            .child(track(&self.rects, node))
            .child(glyph)
            .on_click(cx.listener(move |v, _, window, cx| {
                window.focus(&v.focus);
                f(v, cx);
            }))
            .into_any_element()
    }

    /// An icon button, as a panel's strip has them (HoverTarget: 24 pt, the text at 8% under the pointer).
    fn icon_button(
        &self,
        key: (&'static str, usize),
        node: u64,
        symbol: &'static str,
        cx: &mut Context<Self>,
        f: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> AnyElement {
        let p = palette(cx).clone();
        div()
            .id(key)
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .min_w(pt(Parts::HOVER_TARGET))
            .h(pt(Parts::HOVER_TARGET))
            .rounded(pt(Radius::CHIP))
            .cursor_pointer()
            .hover(|d| d.bg(alpha(p.text, Fill::HOVER_TARGET)))
            .child(track(&self.rects, node))
            .child(icon(symbol).color(p.dim))
            .on_click(cx.listener(move |v, _, window, cx| {
                window.focus(&v.focus);
                f(v, cx);
            }))
            .into_any_element()
    }

    fn bar(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx).clone();
        // a 30 pt row of the panes there are, each a chip (the open ones in the accent, as the status line's layout in
        // use), then Split right, Split down and Reopen
        let mut row = div()
            .flex()
            .flex_row()
            .flex_none()
            .items_center()
            .gap(pt(Space::S))
            .h(pt(Parts::PANEL_STRIP))
            .px(pt(Space::S))
            .border_b_1()
            .border_color(p.edge)
            .typed(TypeStyle::Callout, &p)
            .overflow_hidden();
        for (i, pane) in self.available.iter().enumerate() {
            let open = pane.id.as_deref().and_then(|id| self.tiles.showing(id)).is_some();
            let title = content::title(pane);
            let chip = self.button(("open-pane", i), A_OPEN0 + i.min(29) as u64, title, cx, move |v, cx| {
                v.open_nth(i, cx);
            });
            row = row.child(div().flex_none().rounded(pt(Radius::CHIP)).when(open, |d| d.bg(alpha(p.accent, Fill::CHIP)).font_weight(gpui::FontWeight::SEMIBOLD)).child(chip));
        }
        row.child(div().flex_1())
            .child(self.icon_button(("split-h", 0), A_SPLIT_H, "rectangle.split.2x1", cx, |v, cx| {
                v.run("panels.split_right", cx);
            }))
            .child(self.icon_button(("split-v", 0), A_SPLIT_V, "rectangle.split.1x2", cx, |v, cx| {
                v.run("panels.split_down", cx);
            }))
            .child(self.button(("reopen", 0), A_REOPEN, "Reopen".into(), cx, |v, cx| {
                v.run("panels.reopen", cx);
            }))
            .into_any_element()
    }

    fn node(&self, n: &TreeNode, shown: &mut HashSet<String>, cx: &mut Context<Self>) -> AnyElement {
        match n {
            TreeNode::Leaf(t) => self.tile(t, shown, cx),
            TreeNode::Split { axis, ratio, a, b } => {
                let (a, b) = (self.node(a, shown, cx), self.node(b, shown, cx));
                let first = div().size_full().child(a);
                let first = match axis {
                    Axis::H => first.w(relative(*ratio)).h_full(),
                    Axis::V => first.h(relative(*ratio)).w_full(),
                };
                let second = div().flex_1().size_full().child(b);
                let split = div().size_full().flex().gap(pt(Parts::PANEL_GAP));
                match axis {
                    Axis::H => split.flex_row(),
                    Axis::V => split.flex_col(),
                }
                .child(first.flex_none())
                .child(second)
                .into_any_element()
            }
        }
    }

    fn tile(&self, t: &Tile, shown: &mut HashSet<String>, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx).clone();
        let id = t.id;
        let s = place(id);
        let base = A_TILE0 + s * 10;
        let focused = id == self.tiles.focused;
        let alone = self.tiles.count() == 1;
        // a panel of its own (VEL-89): the panel's bar names it and its frame marks the keys, so no strip or frame here
        let lone = self.one.is_some();
        let (title, note, body) = match &t.content {
            Content::Empty | Content::Host(_) => ("New pane".to_string(), None, None),
            Content::Extension(pane) => {
                let note = if content::is_away(pane) {
                    Some("away: as it was".to_string())
                } else if let Some(why) = content::closed_words(pane) {
                    Some(why)
                } else if content::is_opening(pane) {
                    Some("opening…".to_string())
                } else {
                    None
                };
                (content::title(pane), note, Some((tiles::pane_key(pane), content::body(pane), content::is_still(pane))))
            }
        };
        // a pane's strip, as a panel's (PanelsView.swift's strip): 30 pt on the sky's top colour under its rounded top
        // corners, its title, what's up with it dimmed, then its buttons
        let words = |d: gpui::Div| d.min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis();
        let header = div()
            .id(("tile-head", id as usize))
            .flex()
            .flex_row()
            .flex_none()
            .items_center()
            .gap(pt(Space::S))
            .h(pt(Parts::PANEL_STRIP))
            .px(pt(Space::S))
            .rounded_t(pt(Radius::CARD))
            .bg(p.top)
            .border_b_1()
            .border_color(p.edge)
            .typed(TypeStyle::Callout, &p)
            .child(words(div()).font_weight(gpui::FontWeight::SEMIBOLD).text_color(p.text).child(title.clone()))
            .children(note.map(|n| words(div()).text_color(p.dim).child(n)))
            .child(div().flex_1().min_w(pt(Space::S)))
            .child(self.icon_button(("tile-left", id as usize), base + T_LEFT, "chevron.left", cx, move |v, cx| {
                v.tiles.focus(id);
                v.run("panels.swap_left", cx);
                v.run("panels.swap_up", cx);
            }))
            .child(self.icon_button(("tile-right", id as usize), base + T_RIGHT, "chevron.right", cx, move |v, cx| {
                v.tiles.focus(id);
                v.run("panels.swap_right", cx);
                v.run("panels.swap_down", cx);
            }))
            .children((!alone).then(|| {
                let zoom = if self.tiles.zoomed == Some(id) { "arrow.down.right.and.arrow.up.left" } else { "arrow.up.left.and.arrow.down.right" };
                self.icon_button(("tile-zoom", id as usize), base + T_ZOOM, zoom, cx, move |v, cx| {
                    v.tiles.focus(id);
                    v.run("panels.zoom", cx);
                })
            }))
            .child(self.icon_button(("tile-close", id as usize), base + T_CLOSE, "xmark", cx, move |v, cx| {
                v.tiles.close(Some(id));
                v.focus_changed();
                cx.notify();
            }));
        let mut main = div().id(("tile-body", id as usize)).relative().flex_1().min_h_0().overflow_hidden().p_2();
        match body {
            None if lone => {
                let why = match &self.asked {
                    Some(Err(why)) => format!("Couldn't open it: {why}"),
                    _ => "Opening…".into(),
                };
                main = main.child(note_text(&p, why));
            }
            None => {
                main = main.child(note_text(&p, "Empty: open a pane from the bar above.".into()));
            }
            Some((key, Body::Board(b), away)) => {
                main = main.when(away, |d| d.opacity(0.55)).child(self.board(id, &b, cx));
                let _ = key;
            }
            Some((key, Body::Blocks(lines), away)) => {
                let none_state = PaneState::default();
                let none_texts = HashMap::new();
                let seen = self.seen.get(&id).cloned().unwrap_or_default();
                let weak = cx.entity().downgrade();
                let vault: Vec<String> = self.board.borrow().secrets().into_iter().map(|s| s.name).collect();
                let forms = self.board.borrow().extension_forms();
                let (ext, machine) = self.source(id);
                let inp = inputs::InputDraw {
                    state: self.inputs.get(&key).unwrap_or(&none_state),
                    at: self.at.as_ref().filter(|(t, _)| *t == id).map(|(_, c)| c),
                    texts: self.texts.get(&key).unwrap_or(&none_texts),
                    seen: &seen,
                    rects: &self.rects,
                    node: A_CARD0 + s * 100,
                    act: Rc::new(move |c, window, cx| {
                        let _ = weak.update(cx, |v, cx| v.press(id, c, Some(window), cx));
                    }),
                    live: !away,
                    vault: &vault,
                    forms: &forms,
                    source: (!ext.is_empty()).then_some((ext.as_str(), machine.as_deref())),
                };
                let scroll = self.scrolls.borrow_mut().entry(id).or_default().clone();
                let d = blocks::Draw { p: &p, ctx: &self.posts, key: &key, rects: &self.rects, node: A_BLOCK0 + s * blocks::NODES as u64, inputs: &inp };
                main = main.child(
                    div()
                        .id(("tile-blocks", id as usize))
                        .size_full()
                        .overflow_y_scroll()
                        .track_scroll(&scroll)
                        .when(away, |d| d.opacity(0.55))
                        .child(blocks::lines(&lines, &d)),
                );
            }
            Some((key, Body::Native(fmt), _)) => {
                shown.insert(key.clone());
                let name = if fmt == PaneFormat::PANE_FORMAT_VIDEO { "video" } else { "page" };
                main = main
                    .p_0()
                    .child(track(&self.rects, base + T_SLOT))
                    .child(slot::canvas(self.native.clone(), key, fmt, !self.overlay))
                    .children(self.native.is_none().then(|| {
                        div()
                            .size_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_sm()
                            .text_color(p.dim)
                            .typed(TypeStyle::Callout, &p)
                            .child(format!("A native {name} view goes here."))
                    }));
            }
            Some((key, Body::Video, _)) => {
                self.videos_drawn.borrow_mut().insert(key.clone());
                main = main.p_0().child(track(&self.rects, base + T_SLOT));
                match self.video_view(&key, &t.content, cx) {
                    Some(v) => {
                        v.update(cx, |v, _| v.set_visible(true));
                        main = main.child(v);
                    }
                    // its key is its opener's (Swift's words)
                    None => main = main.child(note_text(&p, "This video was opened on another device.".into())),
                }
            }
            Some((_, Body::Later(what), _)) => {
                main = main.child(note_text(&p, format!("The {what} pane comes in a later wave.")));
            }
            Some((_, Body::Nothing, _)) => {
                main = main.child(note_text(&p, "Waiting for its extension…".into()));
            }
        }
        div()
            .id(("tile", id as usize))
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            // as a panel (PanelsView.swift's PanelFrame): rounded 12, its own sky, the theme's edge, or the keys' mark in
            // the chrome at 1.5
            .when(!lone, |d| {
                d.rounded(pt(Radius::CARD))
                    .bg(sky(&p))
                    .border(px(if focused { Parts::KEYS_EDGE } else { 1. }))
                    .border_color(if focused { p.chrome } else { p.edge })
            })
            .child(track(&self.rects, base + T_TILE))
            .when(!lone, |d| d.child(header))
            .child(main)
            .on_mouse_down(MouseButton::Left, cx.listener(move |v, _, window, cx| {
                window.focus(&v.focus);
                v.focus_tile(id, cx);
            }))
            .into_any_element()
    }

    fn board(&self, tile: TileId, b: &content::BoardView, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx).clone();
        let s = place(tile);
        let mut n = 0u64;
        let mut cols = div().id(("board", tile as usize)).flex().flex_row().gap_2().size_full().overflow_x_scroll();
        for (ci, c) in b.columns.iter().enumerate() {
            let mut col = div()
                .id(("column", tile as usize * 100 + ci))
                .flex_none()
                .w(rems(13.))
                .h_full()
                .flex()
                .flex_col()
                .gap_1()
                .overflow_y_scroll()
                .child(
                    div()
                        .text_xs()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(p.dim)
                        .child(format!("{} · {}", c.name, c.cards.len())),
                );
            for card in &c.cards {
                let node = A_CARD0 + s * 100 + n.min(99);
                n += 1;
                col = col.child(
                    div()
                        .relative()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .p_2()
                        .rounded_md()
                        .border_1()
                        .border_color(p.edge)
                        .child(track(&self.rects, node))
                        .child(div().text_xs().text_color(p.dim).child(card.reference.clone()))
                        .child(div().text_sm().child(card.title.clone()))
                        .child(div().text_xs().text_color(p.dim).child(
                            [card.owner.clone(), card.priority.clone()].into_iter().flatten().collect::<Vec<_>>().join(" · "),
                        )),
                );
            }
            cols = cols.child(col);
        }
        cols.into_any_element()
    }
}

/// how often the view asks the board what came of an input, while one waits
const POLL: Duration = Duration::from_millis(150);

// ---- a blocks pane's inputs (inputs.rs draws them; here, what they do)
impl PanesView {
    /// Before drawing: the panes anew if the board has changed, each blocks tile's controls list emptied for the
    /// draw to fill, and a box for each text or number field, set from the field's value when that moves.
    fn prepare_inputs(&mut self, cx: &mut Context<Self>) {
        let v = self.board.borrow().version();
        if v != self.seen_version {
            self.seen_version = v;
            self.refresh_content();
        }
        let leaves: Vec<(TileId, Pane)> = self
            .tiles
            .leaves()
            .iter()
            .filter_map(|t| match &t.content {
                Content::Extension(p) => Some((t.id, p.clone())),
                _ => None,
            })
            .collect();
        self.seen.retain(|id, _| leaves.iter().any(|(t, _)| t == id));
        for (tile, pane) in leaves {
            let Body::Blocks(lines) = content::body(&pane) else { continue };
            self.seen.entry(tile).or_default().borrow_mut().clear();
            let key = tiles::pane_key(&pane);
            for (block, f) in forms(&lines) {
                for x in f.fields.iter().filter(|x| inputs::typed(x)) {
                    let k = (block.clone(), x.id.clone());
                    let basis = (key.clone(), block.clone(), x.id.clone());
                    let value = x.value.clone().filter(|v| !v.is_empty());
                    let text_box = match self.texts.get(&key).and_then(|m| m.get(&k)) {
                        Some((e, _)) => e.clone(),
                        None => {
                            let label = if x.label.is_empty() { x.id.clone() } else { x.label.clone() };
                            // one line; ↩ sends the form (multiline's Submitted keeps the text, as a form must)
                            let e = cx.new(|cx| TextInput::multiline(cx, &label, 1));
                            let (pk, b) = (key.clone(), block.clone());
                            cx.subscribe(&e, move |v, _, _: &Submitted, cx| v.submit(&pk, &b, cx)).detach();
                            cx.subscribe(&e, |_, _, _: &next_ui::text_input::Changed, cx| cx.notify()).detach();
                            self.texts.entry(key.clone()).or_default().insert(k.clone(), (e.clone(), String::new()));
                            e
                        }
                    };
                    // the field's value moved (or the box is new): it starts from it, as Swift's form drops its typing
                    if self.text_basis.get(&basis) != Some(&value) {
                        text_box.update(cx, |t, cx| t.set_text(value.as_deref().unwrap_or(""), cx));
                        self.text_basis.insert(basis, value);
                    }
                    let now = text_box.read(cx).value().to_string();
                    if let Some(slot) = self.texts.get_mut(&key).and_then(|m| m.get_mut(&k)) {
                        slot.1 = now;
                    }
                }
            }
        }
    }

    /// The board's panes anew, and each open tile's pane with them (its content as the extension sent it last).
    fn refresh_content(&mut self) {
        self.available = self.board.borrow().panes();
        let fresh: Vec<(TileId, Pane)> = self
            .tiles
            .leaves()
            .iter()
            .filter_map(|t| match &t.content {
                Content::Extension(p) => {
                    let id = p.id.as_ref()?;
                    self.available.iter().find(|a| a.id.as_ref() == Some(id)).filter(|a| *a != p).map(|a| (t.id, a.clone()))
                }
                _ => None,
            })
            .collect();
        for (t, p) in fresh {
            self.tiles.set_content(t, Content::Extension(p));
        }
        if self.one.is_some() && self.shown_pane().is_none() {
            self.find_one();
        }
    }

    /// The control the keys are on, as an accessibility node (if it's in the focused tile and has one).
    /// Scrolls the focused tile's pane so the control the keys are on is in view (it reads the rects of the last frame,
    /// which a render clears: call it as the keys move, before the next render)
    fn reveal_at(&self) {
        let Some(n) = self.at_node() else { return };
        let Some(r) = self.rects.borrow().get(&n).copied() else { return };
        let Some(scroll) = self.scrolls.borrow().get(&self.tiles.focused).cloned() else { return };
        let view = scroll.bounds();
        if view.size.height <= px(0.) {
            return;
        }
        let margin = px(8.);
        let dy = if r.bottom() > view.bottom() - margin {
            view.bottom() - margin - r.bottom()
        } else if r.top() < view.top() + margin {
            view.top() + margin - r.top()
        } else {
            return;
        };
        let o = scroll.offset();
        scroll.set_offset(gpui::point(o.x, (o.y + dy).min(px(0.))));
    }

    fn at_node(&self) -> Option<u64> {
        let (t, c) = self.at.as_ref().filter(|(t, _)| *t == self.tiles.focused)?;
        let n = self.seen.get(t)?.borrow().iter().position(|x| x.control.as_ref() == Some(c))?;
        (n < inputs::MAX).then(|| A_CARD0 + place(*t) * 100 + n as u64)
    }

    /// Does what a control does, clicked or with Space or ↩ on it: a button taps (asking its `confirm` first), a row
    /// ticks, a toggle switches, a choice steps on, a text box takes the keys, Submit sends.
    pub fn press(&mut self, tile: TileId, c: Control, window: Option<&mut Window>, cx: &mut Context<Self>) {
        use pb::__buffa::oneof::input::Kind as K;
        let Some(Content::Extension(pane)) = self.tiles.tile(tile).map(|t| t.content.clone()) else { return };
        if content::is_still(&pane) {
            return;
        }
        let Body::Blocks(lines) = content::body(&pane) else { return };
        let key = tiles::pane_key(&pane);
        let mut found = vec![];
        inputs::each_input(&lines, &mut found);
        let Some(input) = found.iter().find(|(b, _)| *b == c.block()).map(|(_, i)| (*i).clone()) else { return };
        self.tiles.focus(tile);
        self.at = Some((tile, c.clone()));
        let mut text_box = None;
        match (&c, &input.kind) {
            (Control::Button { block, button }, Some(K::Actions(a))) => {
                let st = self.inputs.entry(key.clone()).or_default();
                let Some(b) = a.buttons.iter().find(|b| &b.id == button) else { return };
                if st.busy(block) {
                    return;
                }
                let asking = (block.clone(), button.clone());
                if b.confirm.as_deref().is_some_and(|q| !q.is_empty()) && st.confirming.as_ref() != Some(&asking) {
                    st.confirming = Some(asking);
                    self.at = Some((tile, Control::Confirm { block: block.clone(), button: button.clone(), yes: true }));
                } else {
                    st.confirming = None;
                    self.send(&key, &pane, PaneInput::Tap { block: block.clone(), value: button.clone() }, cx);
                }
            }
            (Control::Confirm { block, button, yes }, Some(K::Actions(_))) => {
                self.inputs.entry(key.clone()).or_default().confirming = None;
                self.at = Some((tile, Control::Button { block: block.clone(), button: button.clone() }));
                if *yes {
                    self.send(&key, &pane, PaneInput::Tap { block: block.clone(), value: button.clone() }, cx);
                }
            }
            (Control::Check { block, item }, Some(K::Checklist(list))) => {
                let Some(it) = list.items.iter().find(|i| &i.id == item) else { return };
                let st = self.inputs.entry(key.clone()).or_default();
                if st.busy(block) {
                    return; // one at a time per block, so a refusal is about the tick that's out
                }
                let tick = st.tick(block, it);
                self.send(&key, &pane, tick, cx);
            }
            (Control::Field { block, field }, Some(K::Form(f))) => {
                let Some(x) = f.fields.iter().find(|x| &x.id == field) else { return };
                if inputs::typed(x) {
                    text_box = self.texts.get(&key).and_then(|m| m.get(&(block.clone(), field.clone()))).map(|t| t.0.clone());
                } else {
                    self.change(&key, block, x, 1);
                }
            }
            (Control::Submit { block }, Some(K::Form(_))) => self.submit(&key, block, cx),
            (Control::Credential { block }, Some(K::Credential(c))) => {
                let forms = self.board.borrow().extension_forms();
                let (ext, machine) = self.source(tile);
                let source = (!ext.is_empty()).then_some((ext.as_str(), machine.as_deref()));
                if let (Some(f), Some(id)) = (inputs::credential_form(c, &forms, source), pane.id.clone())
                    && !self.inputs.get(&key).is_some_and(|st| st.busy(block))
                {
                    let label = Some(c.label.clone()).filter(|l| f.form.label_ok(l) && !l.is_empty());
                    cx.emit(PanesEvent::Credential { form: f.clone(), label, pane: id, block: block.clone() });
                }
            }
            _ => {}
        }
        if let Some(w) = window {
            match text_box {
                Some(e) => {
                    let h = e.read(cx).focus_handle(cx);
                    w.focus(&h);
                }
                None => w.focus(&self.focus),
            }
        }
        cx.notify();
    }

    /// The pane in tile `tile`: its extension's id and its machine's name, as a credential's form is found by.
    fn source(&self, tile: TileId) -> (String, Option<String>) {
        match self.tiles.tile(tile).map(|t| &t.content) {
            Some(Content::Extension(p)) => (
                p.extension.as_option().map(|e| e.id.clone()).unwrap_or_default(),
                p.machine.as_option().map(|m| if m.name.is_empty() { m.id.clone() } else { m.name.clone() }).filter(|m| !m.is_empty()),
            ),
            _ => (String::new(), None),
        }
    }

    /// VEL-103: a credential the app's store sheet stored for pane `pane`'s block `block`: the extension hears
    /// `tap {block, value: "added"}`, as Swift's `onStored`.
    pub fn credential_added(&mut self, pane: &str, block: &str, cx: &mut Context<Self>) {
        let found = self.tiles.leaves().iter().find_map(|t| match &t.content {
            Content::Extension(p) if p.id.as_deref() == Some(pane) => Some(p.clone()),
            _ => None,
        });
        if let Some(p) = found {
            let key = tiles::pane_key(&p);
            self.send(&key, &p, PaneInput::Tap { block: block.to_string(), value: "added".into() }, cx);
            cx.notify();
        }
    }

    /// A toggle switched, or a choice stepped by `by` (a secret-ref with no choices of its own: the vault's names).
    fn change(&mut self, key: &str, block: &str, x: &pb::input::form::Field, by: i32) {
        let vault: Vec<String> = self.board.borrow().secrets().into_iter().map(|s| s.name).collect();
        let st = self.inputs.entry(key.to_string()).or_default();
        let now = st.value(block, x);
        let next = if x.kind.as_known() == Some(pb::input::form::field::Kind::KIND_TOGGLE) {
            Some(if now.as_deref() == Some("true") { "false" } else { "true" }.to_string())
        } else {
            inputs::step_choice(inputs::choices(x, &vault), now.as_deref(), by)
        };
        if let Some(v) = next {
            st.values.insert((block.to_string(), x.id.clone()), v);
        }
    }

    /// Sends an input to the pane's extension; what came of it is asked for until it's in.
    fn send(&mut self, key: &str, pane: &Pane, input: PaneInput, cx: &mut Context<Self>) {
        let r = match pane.id.as_deref() {
            Some(id) => self.board.borrow_mut().pane_input(id, input.clone()),
            None => Err("This pane has no id to send to.".to_string()),
        };
        let ok = r.is_ok();
        self.inputs.entry(key.to_string()).or_default().sent(input, r);
        if ok {
            self.watch(cx);
        }
    }

    /// Sends a form: every field's value, unless a number field isn't one or the last is still out.
    fn submit(&mut self, key: &str, block: &str, cx: &mut Context<Self>) {
        let Some(pane) = self.tiles.leaves().iter().find_map(|t| match &t.content {
            Content::Extension(p) if tiles::pane_key(p) == key => Some(p.clone()),
            _ => None,
        }) else {
            return;
        };
        if content::is_still(&pane) {
            return;
        }
        let Body::Blocks(lines) = content::body(&pane) else { return };
        let Some((_, f)) = forms(&lines).into_iter().find(|(b, _)| b == block) else { return };
        let typed: HashMap<String, String> = self
            .texts
            .get(key)
            .map(|m| m.iter().filter(|((b, _), _)| b == block).map(|((_, id), (e, _))| (id.clone(), e.read(cx).value().to_string())).collect())
            .unwrap_or_default();
        let text = |id: &str| typed.get(id).cloned().unwrap_or_default();
        let st = self.inputs.entry(key.to_string()).or_default();
        if st.busy(block) || !inputs::fits(&f, text) {
            return;
        }
        let values = inputs::form_values(block, &f, st, text);
        self.send(key, &pane, PaneInput::Submit { block: block.to_string(), values }, cx);
        cx.notify();
    }

    /// Asks the board what came of each input still out; the panes anew once any answer is in.
    fn poll(&mut self, cx: &mut Context<Self>) -> bool {
        let mut moved = false;
        let mut emptied: Vec<(String, String)> = vec![];
        {
            let board = self.board.borrow();
            for (key, st) in self.inputs.iter_mut() {
                let out: Vec<(String, u64)> =
                    st.sent.iter().filter(|(_, s)| s.answer == PaneAnswer::Waiting).map(|(b, s)| (b.clone(), s.ticket)).collect();
                for (block, ticket) in out {
                    let answer = match board.pane_answer(ticket) {
                        Some(PaneAnswer::Waiting) => continue,
                        Some(a) => a,
                        None => PaneAnswer::Refused("The board doesn't know that input.".into()),
                    };
                    moved = true;
                    if st.answered(&block, answer) {
                        emptied.push((key.clone(), block));
                    }
                }
            }
        }
        // a form taken: its boxes start again from the content
        for (key, block) in emptied {
            self.text_basis.retain(|(k, b, _), _| !(k == &key && b == &block));
        }
        let v = self.board.borrow().version();
        if moved || v != self.seen_version {
            self.seen_version = v;
            self.refresh_content();
            cx.notify();
        }
        self.inputs.values().any(|s| s.waiting())
    }

    /// Starts asking for answers, if it isn't already.
    fn watch(&mut self, cx: &mut Context<Self>) {
        if self.polling {
            return;
        }
        self.polling = true;
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(POLL).await;
                let more = this
                    .update(cx, |v, cx| {
                        let more = v.poll(cx);
                        v.polling = more;
                        more
                    })
                    .unwrap_or(false);
                if !more {
                    break;
                }
            }
        })
        .detach();
    }

    /// whether one of the panes' text boxes has the keys
    fn typing(&self, window: &Window, cx: &App) -> bool {
        self.texts.values().flat_map(|m| m.values()).any(|(e, _)| e.read(cx).focus_handle(cx).is_focused(window))
    }

    /// Tab and ⇧Tab: on to the next control in the focused tile (round), a text box taking the keys.
    fn step(&mut self, by: i32, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let tile = self.tiles.focused;
        let Some(seen) = self.seen.get(&tile) else { return false };
        let stops: Vec<Control> = seen.borrow().iter().filter(|s| !s.disabled).filter_map(|s| s.control.clone()).collect();
        if stops.is_empty() {
            return false;
        }
        let n = stops.len() as i32;
        let now = self.at.as_ref().filter(|(t, _)| *t == tile).and_then(|(_, c)| stops.iter().position(|x| x == c));
        let next = match now {
            Some(i) => (i as i32 + by).rem_euclid(n),
            None if by < 0 => n - 1,
            None => 0,
        } as usize;
        let c = stops[next].clone();
        self.at = Some((tile, c.clone()));
        self.reveal_at();
        let text_box = match (&c, self.tiles.tile(tile).map(|t| &t.content)) {
            (Control::Field { block, field }, Some(Content::Extension(p))) => {
                self.texts.get(&tiles::pane_key(p)).and_then(|m| m.get(&(block.clone(), field.clone()))).map(|t| t.0.clone())
            }
            _ => None,
        };
        match text_box {
            Some(e) => {
                let h = e.read(cx).focus_handle(cx);
                window.focus(&h);
            }
            None => window.focus(&self.focus),
        }
        true
    }

    /// ← and → on a choice: the one before or after (a toggle switches).
    fn change_at(&mut self, by: i32) -> bool {
        let Some((tile, Control::Field { block, field })) = self.at.clone() else { return false };
        let Some(Content::Extension(pane)) = self.tiles.tile(tile).map(|t| t.content.clone()) else { return false };
        if content::is_still(&pane) {
            return false;
        }
        let Body::Blocks(lines) = content::body(&pane) else { return false };
        let Some(x) = forms(&lines).into_iter().find(|(b, _)| *b == block).and_then(|(_, f)| f.fields.into_iter().find(|x| x.id == field)) else {
            return false;
        };
        if inputs::typed(&x) {
            return false;
        }
        self.change(&tiles::pane_key(&pane), &block, &x, by);
        true
    }

    /// Esc: a button's question goes unanswered, else the keys leave the controls for the pane.
    fn escape(&mut self, window: &mut Window) -> bool {
        let Some((tile, c)) = self.at.clone() else { return false };
        if let Control::Confirm { block, button, .. } = &c {
            if let Some(Content::Extension(p)) = self.tiles.tile(tile).map(|t| &t.content) {
                self.inputs.entry(tiles::pane_key(p)).or_default().confirming = None;
            }
            self.at = Some((tile, Control::Button { block: block.clone(), button: button.clone() }));
        } else {
            self.at = None;
        }
        window.focus(&self.focus);
        true
    }

    fn key_down(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let ks = &e.keystroke;
        let m = ks.modifiers;
        if m.platform || m.control || m.alt || m.function {
            return; // the app's keys
        }
        let typing = self.typing(window, cx);
        let done = match ks.key.as_str() {
            "tab" => self.step(if m.shift { -1 } else { 1 }, window, cx),
            "space" | "enter" if !typing => match self.at.clone() {
                Some((t, c)) => {
                    self.press(t, c, Some(window), cx);
                    true
                }
                None => false,
            },
            "left" | "right" if !typing => self.change_at(if ks.key == "left" { -1 } else { 1 }),
            "escape" => self.escape(window),
            _ => false,
        };
        if done {
            cx.stop_propagation();
            cx.notify();
        }
    }
}

/// a pane's forms, in stacks and every tab too: (the block's name, the form)
fn forms(lines: &[Line]) -> Vec<(String, pb::input::Form)> {
    use pb::__buffa::oneof::input::Kind as K;
    let mut found = vec![];
    inputs::each_input(lines, &mut found);
    found
        .into_iter()
        .filter_map(|(b, i)| match &i.kind {
            Some(K::Form(f)) => Some((b.to_string(), (**f).clone())),
            _ => None,
        })
        .collect()
}

fn dir(f: impl FnOnce()) -> bool {
    f();
    true
}

/// What a pane says in place of what it shows (empty, waiting, later): centred in it, dimmed, as the Mac app's empty
/// panels are.
fn note_text(p: &Palette, text: String) -> gpui::Div {
    div().size_full().flex().items_center().justify_center().text_center().p(pt(Space::XL)).typed(TypeStyle::Callout, p).text_color(p.dim).child(text)
}

impl Focusable for PanesView {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        // dd-calls: a call's panel's keys are the call view's (call.*)
        match &self.call {
            Some(c) => c.focus_handle(cx),
            None => self.focus.clone(),
        }
    }
}

impl Render for PanesView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        forget(&self.rects, A_ROOT..A_END);
        a11y::request(window, cx);
        self.prepare_inputs(cx);
        self.videos_drawn.borrow_mut().clear();
        let mut shown = HashSet::new();
        let area = match (self.call.clone(), self.tiles.zoomed.and_then(|z| self.tiles.tile(z).cloned())) {
            // dd-calls: a call's panel draws the call
            (Some(c), _) => c.into_any_element(),
            (None, Some(t)) => self.tile(&t, &mut shown, cx).into_any_element(),
            (None, None) => {
                let root = self.tiles.root.clone();
                self.node(&root, &mut shown, cx).into_any_element()
            }
        };
        // a native view whose tile isn't drawn now (closed, or another zoomed) is taken from the host
        if let Some(host) = self.native.clone() {
            for gone in self.placed.difference(&shown) {
                host.borrow_mut().remove(gone);
            }
        }
        self.placed = shown;
        self.videos_seen(cx);
        div()
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key_down))
            .child(track(&self.rects, A_ROOT))
            .when(self.one.is_none(), |d| d.child(self.bar(cx)))
            .child(div().flex_1().min_h_0().when(self.one.is_none(), |d| d.p(pt(Parts::PANEL_GAP))).child(area))
    }
}

impl Screen for PanesView {
    fn rects(&self) -> Rects {
        self.rects.clone()
    }

    fn focus(&self, window: &Window, cx: &App) -> Option<NodeId> {
        // on a control (a box of its own has the keys while it's typed in): that control's node
        if self.focus.contains_focused(window, cx) {
            if let Some(n) = self.at_node() {
                return Some(NodeId(n));
            }
        }
        self.focus.is_focused(window).then_some(NodeId(A_TILE0 + place(self.tiles.focused) * 10 + T_TILE))
    }

    fn fragment(&self, _cx: &App) -> Fragment {
        let rects = self.rects.borrow();
        let mut nodes: Vec<(NodeId, Node)> = vec![];
        let mut root_children: Vec<NodeId> = vec![];
        let put = |nodes: &mut Vec<(NodeId, Node)>, id: u64, role: Role, label: String, click: bool| -> Option<NodeId> {
            let b = rects.get(&id)?;
            let mut n = Node::new(role);
            n.set_label(label);
            if click {
                n.add_action(A11yAction::Click);
            }
            n.set_bounds(arect(*b));
            nodes.push((NodeId(id), n));
            Some(NodeId(id))
        };
        // each node a script can act on carries an identifier (AXIdentifier) that doesn't move with the tiles: the pane's
        // id, not its place
        let ident = |nodes: &mut Vec<(NodeId, Node)>, id: String| {
            if let Some((_, n)) = nodes.last_mut() {
                n.set_author_id(id);
            }
        };
        for (i, pane) in self.available.iter().enumerate() {
            if let Some(n) = put(&mut nodes, A_OPEN0 + i.min(29) as u64, Role::Button, format!("Open {}", content::title(pane)), true) {
                ident(&mut nodes, format!("pane-open-{}", tiles::pane_key(pane)));
                root_children.push(n);
            }
        }
        for (id, label, name) in [(A_SPLIT_H, "Split right", "panes-split-right"), (A_SPLIT_V, "Split down", "panes-split-down"), (A_REOPEN, "Reopen the closed pane", "panes-reopen")] {
            if let Some(n) = put(&mut nodes, id, Role::Button, label.into(), true) {
                ident(&mut nodes, name.into());
                root_children.push(n);
            }
        }
        let mut tile_nodes: Vec<(u64, Vec<NodeId>, String, bool, String)> = vec![];
        for t in self.tiles.leaves() {
            let s = place(t.id);
            let base = A_TILE0 + s * 10;
            let title = match &t.content {
                Content::Empty | Content::Host(_) => "New pane".to_string(),
                Content::Extension(p) => content::title(p),
            };
            let tile_ident = match &t.content {
                Content::Extension(p) => tiles::pane_key(p),
                _ => format!("new-{}", t.id),
            };
            let mut kids = vec![];
            for (k, label, name) in [(T_LEFT, "Move left", "left"), (T_RIGHT, "Move right", "right"), (T_ZOOM, "Zoom", "zoom"), (T_CLOSE, "Close", "close")] {
                if let Some(n) = put(&mut nodes, base + k, Role::Button, format!("{label}: {title}"), true) {
                    ident(&mut nodes, format!("pane-{name}-{tile_ident}"));
                    kids.push(n);
                }
            }
            let video = matches!(&t.content, Content::Extension(p) if content::is_video(p));
            let slot = if video { format!("{title}: video") } else { format!("{title}: native view") };
            if let Some(n) = put(&mut nodes, base + T_SLOT, Role::GenericContainer, slot, false) {
                kids.push(n);
            }
            let blocks_tile = matches!(&t.content, Content::Extension(p) if matches!(content::body(p), Body::Blocks(_)));
            if blocks_tile {
                // its controls, each a node of its own (inputs.rs)
                for (n, sn) in self.seen.get(&t.id).map(|v| v.borrow().clone()).unwrap_or_default().into_iter().take(inputs::MAX).enumerate() {
                    let id = A_CARD0 + s * 100 + n as u64;
                    let Some(b) = rects.get(&id) else { continue };
                    let mut node = Node::new(sn.role);
                    node.set_label(sn.label);
                    node.set_author_id(sn.ident);
                    if let Some(v) = sn.value {
                        node.set_value(v);
                    }
                    if let Some(on) = sn.toggled {
                        node.set_toggled(if on { accesskit::Toggled::True } else { accesskit::Toggled::False });
                    }
                    if sn.disabled {
                        node.set_disabled();
                    } else if sn.control.is_some() {
                        node.add_action(A11yAction::Click);
                    }
                    node.set_bounds(arect(*b));
                    nodes.push((NodeId(id), node));
                    kids.push(NodeId(id));
                }
            } else {
                let mut c = 0;
                while let Some(n) = put(&mut nodes, A_CARD0 + s * 100 + c, Role::ListItem, String::new(), false) {
                    kids.push(n);
                    c += 1;
                }
            }
            if let Content::Extension(p) = &t.content {
                if let Body::Blocks(lines) = content::body(p) {
                    for (i, l) in lines.iter().take(blocks::NODES).enumerate() {
                        let (role, label) = content::words(l);
                        if let Some(n) = put(&mut nodes, A_BLOCK0 + s * blocks::NODES as u64 + i as u64, block_role(role), label, false) {
                            kids.push(n);
                        }
                    }
                }
            }
            tile_nodes.push((base + T_TILE, kids, title, t.id == self.tiles.focused, tile_ident));
        }
        for (id, kids, title, focused, tile_ident) in tile_nodes {
            if let Some(b) = rects.get(&id) {
                let mut n = Node::new(Role::Pane);
                n.set_label(title);
                n.set_author_id(format!("pane-{tile_ident}"));
                n.set_selected(focused);
                n.add_action(A11yAction::Click);
                n.set_bounds(arect(*b));
                n.set_children(kids);
                nodes.push((NodeId(id), n));
                root_children.push(NodeId(id));
            }
        }
        // cards carry their words: the label of a card node is its reference and title
        let labels = self.card_labels();
        for (id, n) in nodes.iter_mut() {
            if (A_CARD0..A_END).contains(&id.0) {
                if let Some(l) = labels.get(&id.0) {
                    n.set_label(l.clone());
                }
            }
        }
        let mut root = Node::new(Role::Group);
        root.set_label("Panes");
        if let Some(b) = rects.get(&A_ROOT) {
            root.set_bounds(arect(*b));
        }
        root.set_children(root_children);
        nodes.push((NodeId(A_ROOT), root));
        Fragment { root: NodeId(A_ROOT), nodes, focus: None }
    }

    fn act(&mut self, req: &accesskit::ActionRequest, cx: &mut Context<Self>) -> bool {
        let id = req.target_node.0;
        if req.action != A11yAction::Click || !(A_ROOT..A_END).contains(&id) {
            return false;
        }
        match id {
            A_SPLIT_H => return self.run("panels.split_right", cx),
            A_SPLIT_V => return self.run("panels.split_down", cx),
            A_REOPEN => return self.run("panels.reopen", cx),
            _ => {}
        }
        if (A_OPEN0..A_OPEN0 + 30).contains(&id) {
            return self.open_nth((id - A_OPEN0) as usize, cx).is_some();
        }
        if (A_CARD0..A_BLOCK0).contains(&id) {
            // a blocks tile's control: what a click on it does
            let (s, n) = ((id - A_CARD0) / 100, ((id - A_CARD0) % 100) as usize);
            let Some(tile) = self.tile_with_place(s) else { return false };
            let c = self.seen.get(&tile).and_then(|v| v.borrow().get(n).filter(|x| !x.disabled).and_then(|x| x.control.clone()));
            let Some(c) = c else { return false };
            self.press(tile, c, None, cx);
            return true;
        }
        if (A_TILE0..A_CARD0).contains(&id) {
            let (s, k) = ((id - A_TILE0) / 10, (id - A_TILE0) % 10);
            let Some(tile) = self.tile_with_place(s) else { return false };
            self.tiles.focus(tile);
            match k {
                T_TILE => {}
                T_CLOSE => {
                    self.tiles.close(Some(tile));
                }
                T_LEFT => {
                    if !self.tiles.swap(Dir::Left) {
                        self.tiles.swap(Dir::Up);
                    }
                }
                T_RIGHT => {
                    if !self.tiles.swap(Dir::Right) {
                        self.tiles.swap(Dir::Down);
                    }
                }
                T_ZOOM => self.tiles.toggle_zoom(),
                _ => return false,
            }
            self.focus_changed();
            cx.notify();
            return true;
        }
        false
    }
}

/// a block's role, from the name `content::words` gives it
fn block_role(name: &str) -> Role {
    match name {
        "heading" => Role::Heading,
        "text" => Role::Paragraph,
        "stat" | "empty" | "other" => Role::Label,
        "meter" | "ring" => Role::Meter,
        "table" => Role::Table,
        "chart" | "image" => Role::Image,
        "list" | "timeline" | "checklist" => Role::List,
        "code" | "diff" => Role::Code,
        "tabs" => Role::TabList,
        "form" => Role::Form,
        _ => Role::Group,
    }
}

impl PanesView {
    /// "VEL-29 Rewrite…, james, high" by a card's node id, for the tiles showing a board
    fn card_labels(&self) -> std::collections::HashMap<u64, String> {
        let mut out = std::collections::HashMap::new();
        for t in self.tiles.leaves() {
            if let Content::Extension(p) = &t.content {
                if let Body::Board(b) = content::body(p) {
                    let mut n = 0;
                    for c in b.columns.iter().flat_map(|c| c.cards.iter().map(move |card| (c, card))) {
                        let (col, card) = c;
                        let owner = card.owner.clone().map(|o| format!(", {o}")).unwrap_or_default();
                        out.insert(A_CARD0 + place(t.id) * 100 + n.min(99), format!("{} {}, {}{owner}", card.reference, card.title, col.name));
                        n += 1;
                    }
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{TestAppContext, point, px, size};
    use next_board::pb;
    use std::cell::RefCell;
    use std::rc::Rc;

    #[derive(Default)]
    struct Log {
        placed: Vec<(String, bool)>,
        removed: Vec<String>,
        released: usize,
        taken: Vec<String>,
    }

    struct Host(Rc<RefCell<Log>>);

    impl slot::NativeHost for Host {
        fn place(&mut self, pane: &str, _: PaneFormat, _: gpui::Bounds<gpui::Pixels>, visible: bool) {
            self.0.borrow_mut().placed.push((pane.into(), visible));
        }
        fn remove(&mut self, pane: &str) {
            self.0.borrow_mut().removed.push(pane.into());
        }
        fn release_focus(&mut self) {
            self.0.borrow_mut().released += 1;
        }
        fn take_focus(&mut self, pane: &str) {
            self.0.borrow_mut().taken.push(pane.into());
        }
    }

    fn setup(cx: &mut TestAppContext) -> (Entity<PanesView>, &mut gpui::VisualTestContext) {
        cx.update(|cx| next_theme::install(cx, "night"));
        let board = next_board::fixture();
        cx.add_window_view(|_, cx| PanesView::new(board, cx))
    }

    fn draw(v: &Entity<PanesView>, cx: &mut gpui::VisualTestContext) {
        let v = v.clone();
        cx.draw(point(px(0.), px(0.)), size(px(1200.), px(800.)), move |_, _| div().size_full().child(v));
    }

    #[gpui::test]
    fn linear_opens_as_a_board_and_the_rest_open_beside_it(cx: &mut TestAppContext) {
        let (v, cx) = setup(cx);
        v.update(cx, |v, cx| {
            v.open_nth(0, cx);
            v.open_nth(1, cx);
            assert_eq!(v.tiles.count(), 2);
            v.open_nth(0, cx);
            assert_eq!(v.tiles.count(), 2, "one view is one tile");
        });
        draw(&v, cx);
        let frag = v.read_with(cx, |v, cx| v.fragment(cx));
        let ids: Vec<u64> = frag.nodes.iter().map(|(i, _)| i.0).collect();
        assert!(ids.iter().all(|i| (130_000..140_000).contains(i)), "inside this view's node range: {ids:?}");
        assert!(ids.iter().any(|i| *i >= A_CARD0 && *i < A_END), "cards are in the tree");
    }

    #[gpui::test]
    fn the_actions_open_split_close_and_reopen(cx: &mut TestAppContext) {
        let (v, cx) = setup(cx);
        v.update(cx, |v, cx| {
            v.open_nth(0, cx);
            assert!(v.run("panels.split_right", cx));
            assert_eq!(v.tiles.count(), 2);
            assert!(v.run("panels.close", cx));
            assert_eq!(v.tiles.count(), 1);
            assert!(v.run("panels.close", cx), "the last pane closes to an empty tile");
            assert!(v.run("panels.reopen", cx));
            assert_eq!(v.tiles.leaves()[0].content.key().as_deref(), Some("pane_1"));
            assert!(!v.run("thread.next", cx), "not this view's");
        });
    }

    #[gpui::test]
    fn the_accessibility_clicks_do_what_the_buttons_do(cx: &mut TestAppContext) {
        let (v, cx) = setup(cx);
        draw(&v, cx);
        let click = |id: u64| accesskit::ActionRequest {
            action: A11yAction::Click,
            target_node: NodeId(id),
            target_tree: accesskit::TreeId::ROOT,
            data: None,
        };
        v.update(cx, |v, cx| {
            assert!(v.act(&click(A_OPEN0 + 1), cx), "Open GitHub");
            assert_eq!(v.tiles.count(), 2, "beside Linear");
            assert!(v.act(&click(A_OPEN0), cx), "Linear is open already: it comes forward");
            assert_eq!(v.tiles.count(), 2);
            assert!(v.act(&click(A_SPLIT_V), cx));
            assert_eq!(v.tiles.count(), 3);
            assert!(!v.act(&click(50_000), cx), "another screen's");
        });
    }

    #[gpui::test]
    fn a_native_slot_reports_its_bounds_hides_for_an_overlay_and_leaves_with_its_tile(cx: &mut TestAppContext) {
        let (v, cx) = setup(cx);
        let log = Rc::new(RefCell::new(Log::default()));
        v.update(cx, |v, cx| {
            v.set_native(Rc::new(RefCell::new(Host(log.clone()))), cx);
            v.open_nth(2, cx); // the page pane
        });
        assert_eq!(log.borrow().taken, ["pane_3"], "a native tile in front has the key view");
        draw(&v, cx);
        assert_eq!(log.borrow().placed.last(), Some(&("pane_3".to_string(), true)), "bounds each frame");
        v.update(cx, |v, cx| v.set_overlay(true, cx));
        draw(&v, cx);
        assert_eq!(log.borrow().placed.last(), Some(&("pane_3".to_string(), false)), "hidden while a menu is open");
        v.update(cx, |v, cx| v.set_overlay(false, cx));
        draw(&v, cx);
        assert_eq!(log.borrow().placed.last(), Some(&("pane_3".to_string(), true)));
        v.update(cx, |v, cx| {
            v.run("panels.close", cx);
        });
        assert!(log.borrow().released >= 1, "the key view goes back to GPUI");
        draw(&v, cx);
        assert_eq!(log.borrow().removed, ["pane_3"]);
    }

    #[gpui::test]
    fn a_video_pane_draws_its_pictures_in_its_tile_and_is_out_of_sight_when_another_is_zoomed(cx: &mut TestAppContext) {
        let (v, cx) = setup(cx);
        v.update(cx, |v, cx| {
            v.open_nth(3, cx); // Demo cut: the fixture's video pane, its test card
        });
        draw(&v, cx);
        cx.executor().advance_clock(Duration::from_millis(100));
        cx.run_until_parked();
        draw(&v, cx);
        let video = v.read_with(cx, |v, _| v.videos.borrow().get("pane_4").cloned()).expect("its view");
        video.read_with(cx, |vv, _| {
            assert!(vv.has_picture(), "its picture drawn");
            assert_eq!(vv.status(), None, "nothing over it");
            assert!(vv.is_visible());
        });
        let frag = v.read_with(cx, |v, cx| v.fragment(cx));
        assert!(frag.nodes.iter().any(|(_, n)| n.label().is_some_and(|l| l == "Demo cut: video")), "named as a video for VoiceOver");
        v.update(cx, |v, cx| {
            v.open_nth(0, cx);
            v.run("panels.zoom", cx);
        });
        draw(&v, cx);
        video.read_with(cx, |vv, _| assert!(!vv.is_visible(), "another tile zoomed: out of sight, so paused"));
        v.update(cx, |v, cx| v.run("panels.zoom", cx));
        draw(&v, cx);
        video.read_with(cx, |vv, _| assert!(vv.is_visible(), "back in sight"));
    }

    #[gpui::test]
    fn a_blocks_pane_draws_its_chart_list_code_and_image_not_the_fallback(cx: &mut TestAppContext) {
        let (v, cx) = setup(cx);
        let last = v.read_with(cx, |v, _| v.available.len() - 1);
        v.update(cx, |v, cx| {
            v.tiles.close(None);
            v.open_nth(last, cx); // Release 18: every kind
            v.run("panels.zoom", cx);
        });
        draw(&v, cx);
        let frag = v.read_with(cx, |v, cx| v.fragment(cx));
        let ids: Vec<u64> = frag.nodes.iter().map(|(i, _)| i.0).collect();
        assert!(ids.iter().all(|i| (130_000..140_000).contains(i)), "inside this view's node range: {ids:?}");
        let blocks: Vec<(Role, String)> = frag
            .nodes
            .iter()
            .filter(|(i, _)| (A_BLOCK0..A_BLOCK0 + 1800).contains(&i.0))
            .map(|(_, n)| (n.role(), n.label().unwrap_or_default().to_string()))
            .collect();
        assert_eq!(blocks.len(), 16, "a node for each block drawn: {blocks:?}");
        let has = |role: Role, words: &str| blocks.iter().any(|(r, l)| *r == role && l.contains(words));
        assert!(has(Role::Image, "Runs") && has(Role::Image, "Mon, 12"), "the chart: {blocks:?}");
        assert!(has(Role::Table, "Android, fail"), "the table");
        assert!(has(Role::List, "MB-12 Ship the GPUI app"), "the list");
        assert!(has(Role::Code, "src/main.rs"), "the code");
        assert!(!blocks.iter().any(|(_, l)| l.contains("not drawn here yet")), "nothing falls back");
        // each was laid out with a height of its own, and the image is next-posts' file tile
        let (heights, file) = v.read_with(cx, |v, _| {
            let r = v.rects.borrow();
            let place = place(v.tiles.focused) * blocks::NODES as u64;
            let h = |n: u64| r.get(&(A_BLOCK0 + place + n)).map(|b| f32::from(b.size.height)).unwrap_or(0.);
            ([h(3), h(4), h(5), h(8)], v.posts.rects.borrow().contains_key(&(139_900 + next_posts::blocks::OFF_FILE)))
        });
        assert!(heights[0] > 60. && heights[1] > 100., "the table and the bars are drawn, not a line of text: {heights:?}");
        assert!(heights[2] > 30. && heights[3] > 40., "the list's two rows and the code's three lines: {heights:?}");
        assert!(file, "the image tile is next-posts' files drawer's");
    }

    #[test]
    fn a_pane_with_no_id_is_one_view_by_its_extension_and_name() {
        let mut p = pb::Pane::default();
        p.open = "board".into();
        assert_eq!(tiles::pane_key(&p), ":board");
    }

    #[gpui::test]
    fn the_trees_focus_is_the_focused_tile_while_the_panes_have_it(cx: &mut TestAppContext) {
        let (v, cx) = setup(cx);
        cx.update(|window, cx| {
            next_ui::a11y::attach_untethered(window, cx, "test");
            next_ui::a11y::add_screen(cx, &v);
            window.focus(&v.read(cx).focus);
        });
        draw(&v, cx);
        let want = v.read_with(cx, |v, _| NodeId(A_TILE0 + place(v.tiles.focused) * 10 + T_TILE));
        cx.update(|window, cx| {
            let got = next_ui::a11y::focused(cx, window);
            assert_ne!(got, NodeId(0));
            assert_eq!(got, want);
        });
    }

    // ---- inputs (inputs.rs): each kind used with the keys and through its accessibility node

    /// One control's node as a screen reader has it.
    #[derive(Clone, Debug, PartialEq)]
    struct Ctl {
        role: Role,
        label: String,
        toggled: Option<bool>,
        disabled: bool,
        clicks: bool,
        value: Option<String>,
        ident: String,
    }

    /// Release 18 (every kind) alone and zoomed, on a fixture whose extension doesn't answer until told; the keys in
    /// the panes.
    fn release(cx: &mut TestAppContext) -> (Entity<PanesView>, Rc<RefCell<next_board::FixtureBoard>>, &mut gpui::VisualTestContext) {
        cx.update(|cx| {
            next_theme::install(cx, "night");
            next_ui::text_input::bind_keys(cx);
        });
        let fx = Rc::new(RefCell::new(next_board::FixtureBoard::new()));
        fx.borrow_mut().pane_delay = Duration::from_secs(3600);
        let board: SharedBoard = fx.clone();
        let (v, cx) = cx.add_window_view(|_, cx| PanesView::new(board, cx));
        let last = v.read_with(cx, |v, _| v.available.len() - 1);
        v.update(cx, |v, cx| {
            v.tiles.close(None);
            v.open_nth(last, cx);
            v.run("panels.zoom", cx);
        });
        draw(&v, cx);
        cx.update(|window, cx| window.focus(&v.focus_handle(cx)));
        (v, fx, cx)
    }

    /// the focused tile's control nodes, in order
    fn ctls(v: &Entity<PanesView>, cx: &mut gpui::VisualTestContext) -> Vec<Ctl> {
        draw(v, cx);
        let (frag, base) = v.read_with(cx, |v, cx| (v.fragment(cx), A_CARD0 + place(v.tiles.focused) * 100));
        let mut out: Vec<(u64, Ctl)> = frag
            .nodes
            .iter()
            .filter(|(i, _)| (base..base + 100).contains(&i.0))
            .map(|(i, n)| {
                (i.0, Ctl {
                    role: n.role(),
                    label: n.label().unwrap_or_default().to_string(),
                    toggled: n.toggled().map(|t| t == accesskit::Toggled::True),
                    disabled: n.is_disabled(),
                    clicks: n.supports_action(A11yAction::Click),
                    value: n.value().map(str::to_string),
                    ident: n.author_id().unwrap_or_default().to_string(),
                })
            })
            .collect();
        out.sort_by_key(|(i, _)| *i);
        out.into_iter().map(|(_, c)| c).collect()
    }

    fn ctl(all: &[Ctl], label: &str) -> Ctl {
        all.iter().find(|c| c.label == label).cloned().unwrap_or_else(|| panic!("no control {label}: {all:?}"))
    }

    /// the extension answers now, and the view's timer asks
    fn answer(fx: &Rc<RefCell<next_board::FixtureBoard>>, cx: &mut gpui::VisualTestContext) {
        fx.borrow_mut().pane_delay = Duration::ZERO;
        cx.executor().advance_clock(POLL * 2);
        cx.run_until_parked();
    }

    fn at(v: &Entity<PanesView>, cx: &mut gpui::VisualTestContext) -> Option<Control> {
        v.read_with(cx, |v, _| v.at.clone().map(|(_, c)| c))
    }

    /// Tab until the keys are on `c` (at most 20 presses)
    fn tab_to(v: &Entity<PanesView>, c: Control, cx: &mut gpui::VisualTestContext) {
        for _ in 0..20 {
            if at(v, cx).as_ref() == Some(&c) {
                return;
            }
            cx.simulate_keystrokes("tab");
            draw(v, cx);
        }
        panic!("Tab never reached {c:?}");
    }

    #[gpui::test]
    fn a_button_taps_with_the_keys_waits_then_says_what_came_of_it(cx: &mut TestAppContext) {
        let (v, fx, cx) = release(cx);
        let all = ctls(&v, cx);
        let ship = ctl(&all, "Ship");
        assert_eq!((ship.role, ship.disabled, ship.clicks), (Role::Button, false, true), "a button that can be used");
        tab_to(&v, Control::Button { block: "go".into(), button: "ship".into() }, cx);
        let (want, got) = cx.update(|window, cx| (v.read(cx).at_node(), v.read(cx).focus(window, cx)));
        assert_eq!(got.map(|n| n.0), want, "a screen reader's focus is on the button the keys are on");
        assert!(want.is_some());
        cx.simulate_keystrokes("enter");
        assert_eq!(fx.borrow().pane_inputs, vec![("pane_6".to_string(), PaneInput::Tap { block: "go".into(), value: "ship".into() })], "logged once");
        let all = ctls(&v, cx);
        assert!(ctl(&all, "Ship").disabled && ctl(&all, "Hold").disabled, "the buttons wait while it's out: {all:?}");
        assert_eq!(ctl(&all, "Working…").role, Role::Status);
        cx.simulate_keystrokes("enter");
        assert_eq!(fx.borrow().pane_inputs.len(), 1, "not sent twice while it's out");
        answer(&fx, cx);
        let all = ctls(&v, cx);
        assert!(!ctl(&all, "Ship").disabled, "usable again");
        assert_eq!(ctl(&all, "✓ Done").role, Role::Status, "what came of it, under the block");
    }

    #[gpui::test]
    fn a_buttons_confirm_is_asked_first_esc_drops_it_and_a_refusal_says_why(cx: &mut TestAppContext) {
        let (v, fx, cx) = release(cx);
        tab_to(&v, Control::Button { block: "go".into(), button: "hold".into() }, cx);
        cx.simulate_keystrokes("space");
        let all = ctls(&v, cx);
        assert!(all.iter().any(|c| c.label == "Cancel Hold"), "its question, with Hold and Cancel: {all:?}");
        assert_eq!(at(&v, cx), Some(Control::Confirm { block: "go".into(), button: "hold".into(), yes: true }), "the keys on its answer");
        assert!(fx.borrow().pane_inputs.is_empty(), "nothing sent before it's answered");
        cx.simulate_keystrokes("escape");
        assert!(!ctls(&v, cx).iter().any(|c| c.label == "Cancel Hold"), "Esc: no question");
        assert!(fx.borrow().pane_inputs.is_empty());
        // asked again and answered through the accessibility tree, with the extension refusing
        fx.borrow_mut().pane_refuse = Some("Release 18 is already out.".into());
        cx.simulate_keystrokes("enter");
        let yes = v.read_with(cx, |v, _| {
            let t = v.tiles.focused;
            let n = v.seen[&t].borrow().iter().position(|s| s.control == Some(Control::Confirm { block: "go".into(), button: "hold".into(), yes: true })).unwrap();
            A_CARD0 + place(t) * 100 + n as u64
        });
        let req = accesskit::ActionRequest { action: A11yAction::Click, target_node: NodeId(yes), target_tree: accesskit::TreeId::ROOT, data: None };
        assert!(v.update(cx, |v, cx| v.act(&req, cx)));
        assert_eq!(fx.borrow().pane_inputs, vec![("pane_6".to_string(), PaneInput::Tap { block: "go".into(), value: "hold".into() })]);
        answer(&fx, cx);
        assert_eq!(ctl(&ctls(&v, cx), "⚠ Release 18 is already out.").role, Role::Status, "the refusal, under the block");
    }

    #[gpui::test]
    fn a_tick_shows_at_once_goes_as_check_and_a_refusal_takes_it_back(cx: &mut TestAppContext) {
        let (v, fx, cx) = release(cx);
        let all = ctls(&v, cx);
        assert_eq!(ctl(&all, "Screenshots").role, Role::CheckBox);
        assert_eq!(ctl(&all, "Screenshots").toggled, Some(false));
        assert_eq!(ctl(&all, "Release notes").toggled, Some(true));
        cx.simulate_keystrokes("tab");
        assert_eq!(at(&v, cx), Some(Control::Check { block: "todo".into(), item: "n".into() }), "the first control in the pane");
        cx.simulate_keystrokes("tab space");
        assert_eq!(ctl(&ctls(&v, cx), "Screenshots").toggled, Some(true), "ticked before any answer");
        assert_eq!(fx.borrow().pane_inputs, vec![("pane_6".to_string(), PaneInput::Check { block: "todo".into(), item: "s".into(), done: true })]);
        answer(&fx, cx);
        assert_eq!(ctl(&ctls(&v, cx), "Screenshots").toggled, Some(true), "taken: the content says so now");
        // refused: back as it was, and why
        fx.borrow_mut().pane_delay = Duration::from_secs(3600);
        fx.borrow_mut().pane_refuse = Some("Notes are locked.".into());
        cx.simulate_keystrokes("shift-tab space");
        assert_eq!(ctl(&ctls(&v, cx), "Release notes").toggled, Some(false), "unticked at once");
        assert_eq!(fx.borrow().pane_inputs[1].1, PaneInput::Check { block: "todo".into(), item: "n".into(), done: false }, "as uncheck");
        answer(&fx, cx);
        let all = ctls(&v, cx);
        assert_eq!(ctl(&all, "Release notes").toggled, Some(true), "taken back: {all:?}");
        assert_eq!(ctl(&all, "⚠ Notes are locked.").role, Role::Status);
    }

    #[gpui::test]
    fn a_form_takes_typing_tab_moves_through_it_and_return_sends_it(cx: &mut TestAppContext) {
        let (v, fx, cx) = release(cx);
        let all = ctls(&v, cx);
        assert_eq!((ctl(&all, "Channel").role, ctl(&all, "Channel").value.as_deref()), (Role::ComboBox, Some("beta")));
        assert_eq!((ctl(&all, "Tell testers").role, ctl(&all, "Tell testers").toggled), (Role::CheckBox, Some(true)));
        assert_eq!(ctl(&all, "Note").role, Role::TextInput);
        assert_eq!(ctl(&all, "Save").role, Role::Button);
        // a choice steps with →, a toggle switches with Space
        tab_to(&v, Control::Field { block: "form".into(), field: "channel".into() }, cx);
        cx.simulate_keystrokes("right");
        assert_eq!(ctl(&ctls(&v, cx), "Channel").value.as_deref(), Some("stable"));
        cx.simulate_keystrokes("tab space");
        assert_eq!(ctl(&ctls(&v, cx), "Tell testers").toggled, Some(false));
        // Tab into the note: its box has the keys, and what's typed goes in it
        cx.simulate_keystrokes("tab");
        assert_eq!(at(&v, cx), Some(Control::Field { block: "form".into(), field: "note".into() }));
        assert!(cx.update(|window, cx| v.read(cx).typing(window, cx)), "the note's box has the keys");
        cx.simulate_input("ship it");
        assert_eq!(ctl(&ctls(&v, cx), "Note").value.as_deref(), Some("ship it"));
        // Tab from inside the box moves on to Save, and Return there sends
        cx.simulate_keystrokes("tab");
        assert_eq!(at(&v, cx), Some(Control::Submit { block: "form".into() }), "Tab leaves the box");
        assert!(!cx.update(|window, cx| v.read(cx).typing(window, cx)));
        cx.simulate_keystrokes("enter");
        let mut values = serde_json::Map::new();
        values.insert("channel".into(), serde_json::json!("stable"));
        values.insert("notify".into(), serde_json::json!(false));
        values.insert("note".into(), serde_json::json!("ship it"));
        assert_eq!(fx.borrow().pane_inputs, vec![("pane_6".to_string(), PaneInput::Submit { block: "form".into(), values })]);
        let all = ctls(&v, cx);
        assert!(ctl(&all, "Save").disabled, "Save waits while it's out");
        assert!(all.iter().any(|c| c.label == "Sending…"));
        answer(&fx, cx);
        let all = ctls(&v, cx);
        assert_eq!(ctl(&all, "✓ Sent").role, Role::Status);
        assert_eq!(ctl(&all, "Note").value.as_deref(), Some("ship it"), "the box starts again from the field's value the extension kept");
        // ↩ in the box sends the form too
        tab_to(&v, Control::Field { block: "form".into(), field: "note".into() }, cx);
        cx.simulate_input(", now");
        cx.simulate_keystrokes("enter");
        assert_eq!(fx.borrow().pane_inputs.len(), 2, "↩ in a box sends its form");
        let PaneInput::Submit { values, .. } = &fx.borrow().pane_inputs[1].1 else { panic!() };
        assert_eq!(values["note"], serde_json::json!("ship it, now"));
    }

    /// A credential whose extension no node has a form for (the fixture's release pane): why it can't be added here, and
    /// nothing to press (VEL-103's form is below)
    #[gpui::test]
    fn a_credential_with_no_form_here_says_why_and_takes_nothing(cx: &mut TestAppContext) {
        let (v, fx, cx) = release(cx);
        let all = ctls(&v, cx);
        let cred = ctl(&all, "Add a GitHub token. Its machine hasn't said what release needs yet.");
        assert_eq!((cred.role, cred.clicks, cred.value.clone()), (Role::Label, false, None), "read-only, no value");
        assert!(!all.iter().any(|c| c.role == Role::TextInput && c.label.to_lowercase().contains("github")), "no box for a value");
        // Tab goes round every control and never stops on it
        let mut stops = vec![];
        for _ in 0..12 {
            cx.simulate_keystrokes("tab");
            stops.push(at(&v, cx).unwrap());
        }
        assert!(stops.iter().all(|c| c.block() != "token"), "{stops:?}");
        let distinct: HashSet<_> = stops[..8].iter().cloned().collect();
        assert_eq!(distinct.len(), 8, "2 rows, 2 buttons, 3 fields and Save: {stops:?}");
        assert_eq!(stops[0], stops[8], "then round to the first again");
        let n = v.read_with(cx, |v, _| v.seen[&v.tiles.focused].borrow().iter().position(|s| s.label.starts_with("Add a GitHub")).unwrap());
        let id = v.read_with(cx, |v, _| A_CARD0 + place(v.tiles.focused) * 100 + n as u64);
        let req = accesskit::ActionRequest { action: A11yAction::Click, target_node: NodeId(id), target_tree: accesskit::TreeId::ROOT, data: None };
        assert!(!v.update(cx, |v, cx| v.act(&req, cx)), "a click on it does nothing");
        assert!(fx.borrow().pane_inputs.is_empty());
    }

    /// VEL-103: with its extension's form known, a credential is Add a GitHub token: a button the keys reach; pressed,
    /// it asks the app for the form's sheet (the block's label filled in), and only once the app says it's stored does
    /// the extension hear `tap "added"`.
    #[gpui::test]
    fn a_credentials_add_asks_the_app_for_its_form_and_once_stored_says_added(cx: &mut TestAppContext) {
        let (v, fx, cx) = release(cx);
        let form = next_board::ext_forms::ExtensionForm {
            ext: "release".into(),
            machine: "mac-m4".into(),
            form: next_board::ext_forms::CredentialForm {
                id: "github".into(),
                title: "GitHub token".into(),
                item: "github.{label}".into(),
                value: Some("gh[pousr]_[A-Za-z0-9]+".into()),
                placeholder: Some("ghp_…".into()),
                needed: 1,
                ..Default::default()
            },
        };
        fx.borrow_mut().extension_forms.push(form.clone());
        let events: Rc<RefCell<Vec<PanesEvent>>> = Rc::new(RefCell::new(vec![]));
        let got = events.clone();
        cx.update(|_, cx| cx.subscribe(&v, move |_, e: &PanesEvent, _| got.borrow_mut().push(e.clone())).detach());
        let all = ctls(&v, cx);
        let add = ctl(&all, "Add a GitHub token");
        assert_eq!((add.role, add.clicks, add.ident.as_str()), (Role::Button, true, "pane-credential-token"));
        tab_to(&v, Control::Credential { block: "token".into() }, cx);
        cx.simulate_keystrokes("enter");
        let want = PanesEvent::Credential { form, label: Some("work".into()), pane: "pane_6".into(), block: "token".into() };
        assert_eq!(events.borrow().as_slice(), [want], "the app's sheet, on its form, with the block's label");
        assert!(fx.borrow().pane_inputs.is_empty(), "nothing goes to the extension before it's stored");
        v.update(cx, |v, cx| v.credential_added("pane_6", "token", cx));
        assert_eq!(fx.borrow().pane_inputs, vec![("pane_6".to_string(), PaneInput::Tap { block: "token".into(), value: "added".into() })]);
    }

    #[gpui::test]
    fn every_control_has_swifts_identifier_whatever_its_place(cx: &mut TestAppContext) {
        let (v, _fx, cx) = release(cx);
        let ids = |cx: &mut gpui::VisualTestContext| -> Vec<(String, String)> { ctls(&v, cx).into_iter().map(|c| (c.label, c.ident)).collect() };
        let all = ids(cx);
        let want = [
            ("Release notes", "pane-check-todo-n"),
            ("Screenshots", "pane-check-todo-s"),
            ("Ship", "pane-button-go-ship"),
            ("Hold", "pane-button-go-hold"),
            ("Channel", "pane-field-form-channel"),
            ("Tell testers", "pane-field-form-notify"),
            ("Note", "pane-field-form-note"),
            ("Save", "pane-submit-form"),
            ("Add a GitHub token. Its machine hasn't said what release needs yet.", "pane-credential-token"),
        ];
        for (label, id) in want {
            assert!(all.contains(&(label.to_string(), id.to_string())), "{label} as {id}: {all:?}");
        }
        assert_eq!(all.len(), want.len(), "every control has one, none twice: {all:?}");
        // the same pane in another tile, at another place: the same identifiers
        v.update(cx, |v, cx| {
            v.run("panels.zoom", cx);
            v.run("panels.split_right", cx);
            let last = v.available.len() - 1;
            v.open_nth(last, cx);
        });
        let moved: HashSet<_> = ids(cx).into_iter().map(|(_, i)| i).collect();
        assert!(want.iter().all(|(_, id)| moved.contains(*id)), "{moved:?}");
        // the view's own buttons, by the pane's id
        let frag = v.read_with(cx, |v, cx| v.fragment(cx));
        for id in ["pane-open-pane_6", "pane-pane_6", "pane-close-pane_6", "pane-zoom-pane_6", "panes-split-right", "panes-reopen"] {
            assert!(frag.nodes.iter().any(|(_, n)| n.author_id() == Some(id)), "{id}");
        }
        // the line under a block: Swift's pane-refused- once refused
        v.update(cx, |v, cx| v.press(v.tiles.focused, Control::Button { block: "go".into(), button: "ship".into() }, None, cx));
        assert!(ids(cx).contains(&("Working…".to_string(), "pane-answer-go".to_string())));
    }

    #[gpui::test]
    fn an_input_never_answered_lapses_quietly_and_only_a_tick_goes_back(cx: &mut TestAppContext) {
        let (v, fx, cx) = release(cx);
        fx.borrow_mut().pane_lapse = true;
        // a button: Working…, then just usable again, nothing said
        tab_to(&v, Control::Button { block: "go".into(), button: "ship".into() }, cx);
        cx.simulate_keystrokes("enter");
        assert!(ctl(&ctls(&v, cx), "Ship").disabled);
        // a tick: shown at once
        tab_to(&v, Control::Check { block: "todo".into(), item: "s".into() }, cx);
        cx.simulate_keystrokes("space");
        assert_eq!(ctl(&ctls(&v, cx), "Screenshots").toggled, Some(true));
        // a form: what's typed stays
        tab_to(&v, Control::Field { block: "form".into(), field: "note".into() }, cx);
        cx.simulate_input("ship it");
        cx.simulate_keystrokes("enter");
        assert_eq!(fx.borrow().pane_inputs.len(), 3, "all three went");
        assert!(ctl(&ctls(&v, cx), "Save").disabled, "Save waits");
        answer(&fx, cx);
        let all = ctls(&v, cx);
        assert!(!ctl(&all, "Ship").disabled && !ctl(&all, "Save").disabled, "both stop waiting: {all:?}");
        assert!(all.iter().all(|c| c.role != Role::Status), "and say nothing (no Done, Sent or refusal): {all:?}");
        assert_eq!(ctl(&all, "Screenshots").toggled, Some(false), "the tick goes back");
        assert_eq!(ctl(&all, "Note").value.as_deref(), Some("ship it"), "the typing is kept to send again");
    }

    #[gpui::test]
    fn a_closed_pane_says_why_in_swifts_words_and_takes_nothing(cx: &mut TestAppContext) {
        let (v, fx, cx) = release(cx);
        v.update(cx, |v, cx| {
            let mut p = v.available.last().cloned().unwrap();
            p.state = pb::pane::State::STATE_CLOSED.into();
            p.close_reason = Some("gone".into());
            assert_eq!(content::closed_words(&p).as_deref(), Some("It closed while this app was away."), "PaneSession.reason's words");
            let t = v.tiles.focused;
            v.tiles.set_content(t, Content::Extension(p));
            cx.notify();
        });
        let all = ctls(&v, cx);
        let used: Vec<_> = all.iter().filter(|c| c.role != Role::Label).collect();
        assert!(!used.is_empty() && used.iter().all(|c| c.disabled && !c.clicks), "every control greyed: {all:?}");
        v.update(cx, |v, cx| v.press(v.tiles.focused, Control::Button { block: "go".into(), button: "ship".into() }, None, cx));
        cx.simulate_keystrokes("tab space");
        assert!(fx.borrow().pane_inputs.is_empty(), "nothing goes to a closed pane");
    }

    #[gpui::test]
    fn with_its_machine_away_a_panes_inputs_grey_and_take_nothing(cx: &mut TestAppContext) {
        let (v, fx, cx) = release(cx);
        v.update(cx, |v, cx| {
            let mut p = v.available.last().cloned().unwrap();
            p.state = pb::pane::State::STATE_AWAY.into();
            let t = v.tiles.focused;
            v.tiles.set_content(t, Content::Extension(p));
            cx.notify();
        });
        let all = ctls(&v, cx);
        let used: Vec<_> = all.iter().filter(|c| c.role != Role::Label).collect();
        assert!(!used.is_empty() && used.iter().all(|c| c.disabled && !c.clicks), "every control greyed: {all:?}");
        cx.simulate_keystrokes("tab space");
        assert_eq!(at(&v, cx), None, "Tab finds nothing to stop on");
        v.update(cx, |v, cx| v.press(v.tiles.focused, Control::Button { block: "go".into(), button: "ship".into() }, None, cx));
        assert!(fx.borrow().pane_inputs.is_empty(), "nothing goes to a machine that's away");
    }

    fn lone(spec: serde_json::Value, cx: &mut TestAppContext) -> (Entity<PanesView>, Rc<RefCell<next_board::FixtureBoard>>, &mut gpui::VisualTestContext) {
        cx.update(|cx| next_theme::install(cx, "night"));
        let fx = Rc::new(RefCell::new(next_board::FixtureBoard::new()));
        let board: SharedBoard = fx.clone();
        let spec = spec.as_object().cloned().unwrap();
        let (v, cx) = cx.add_window_view(move |_, cx| PanesView::one(board, spec, cx));
        (v, fx, cx)
    }

    #[gpui::test]
    fn a_panel_of_its_own_shows_the_one_pane_its_spec_is_with_no_bar_or_strip(cx: &mut TestAppContext) {
        let (v, fx, cx) = lone(serde_json::json!({"extension": "github", "open": "view", "target": {}}), cx);
        draw(&v, cx);
        v.read_with(cx, |v, _| {
            assert_eq!(v.shown_pane().and_then(|p| p.id.as_deref()), Some("pane_2"));
            assert_eq!(v.title(), "GitHub");
            assert_eq!(v.note(), None);
            assert_eq!(v.spec().and_then(|s| s.get("id").cloned()), Some(serde_json::json!("pane_2")), "kept with its pane's id");
            assert_eq!(v.tiles.count(), 1);
        });
        assert!(fx.borrow().panes_asked.is_empty(), "a listed pane isn't asked for");
        let frag = v.read_with(cx, |v, cx| v.fragment(cx));
        let labels: Vec<String> = frag.nodes.iter().filter_map(|(_, n)| n.label().map(str::to_string)).collect();
        assert!(!labels.iter().any(|l| l.starts_with("Open ") || l.starts_with("Close:") || l == "Split right"), "no bar, no strip: {labels:?}");
        assert!(frag.nodes.iter().any(|(i, _)| (A_BLOCK0..A_END).contains(&i.0)), "its blocks are in the tree");
    }

    #[gpui::test]
    fn a_pane_not_listed_is_asked_for_once_and_shown_when_it_comes(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "night"));
        let fx = Rc::new(RefCell::new(next_board::FixtureBoard::new()));
        let board: SharedBoard = fx.clone();
        let spec = serde_json::json!({"extension": "screen", "open": "live", "target": {"display": "main"}, "id": "pane_77"});
        // made, not drawn yet: the board's been asked, and the pane isn't listed yet
        let v = cx.update(|cx| one_view(board, spec.as_object().cloned().unwrap(), cx));
        v.read_with(cx, |v, _| {
            assert!(v.shown_pane().is_none());
            assert_eq!(v.title(), "Screen", "its extension's name until it's listed");
            assert_eq!(v.note().as_deref(), Some("opening…"));
        });
        // each draw reads the board anew: the pane it asked for is listed now
        for _ in 0..3 {
            v.update(cx, |v, cx| v.prepare_inputs(cx));
        }
        let asked = fx.borrow().panes_asked.clone();
        assert_eq!(asked.len(), 1, "asked once, however often it's drawn");
        assert_eq!(serde_json::Value::Object(asked[0].clone()), serde_json::json!({"extension": "screen", "open": "live", "target": {"display": "main"}}),
            "Swift's spec as it was kept, without the old pane's id");
        v.read_with(cx, |v, _| {
            assert_eq!(v.shown_pane().and_then(|p| p.id.as_deref()), Some("pane_101"));
            assert_eq!(v.title(), "screen live");
            assert_eq!(v.note(), None);
            assert_eq!(v.spec().and_then(|s| s.get("id").cloned()), Some(serde_json::json!("pane_101")));
        });
    }

    #[gpui::test]
    fn a_spec_with_a_target_asks_for_its_own_pane_and_takes_the_one_that_comes(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "night"));
        let fx = Rc::new(RefCell::new(next_board::FixtureBoard::new()));
        let board: SharedBoard = fx.clone();
        // the fixture lists Linear's board (pane_1): an issue's Linear board isn't it
        let spec = serde_json::json!({"extension": "linear", "open": "board", "target": {"issue": "VEL-29"}});
        let v = cx.update(|cx| one_view(board, spec.as_object().cloned().unwrap(), cx));
        v.read_with(cx, |v, _| assert!(v.shown_pane().is_none(), "not pane_1"));
        assert_eq!(fx.borrow().panes_asked.len(), 1, "asked for its own");
        v.update(cx, |v, cx| v.prepare_inputs(cx));
        v.read_with(cx, |v, _| {
            assert_eq!(v.shown_pane().and_then(|p| p.id.as_deref()), Some("pane_101"), "the one that came with the ask");
            assert_eq!(v.spec().and_then(|s| s.get("id").cloned()), Some(serde_json::json!("pane_101")));
        });
    }

    #[gpui::test]
    fn a_pane_the_board_wont_open_says_why(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "night"));
        let fx = Rc::new(RefCell::new(next_board::FixtureBoard::new()));
        fx.borrow_mut().open_refuse = Some("Writes go to the scratch thread only.".into());
        let board: SharedBoard = fx.clone();
        let spec = serde_json::json!({"extension": "screen", "open": "live"}).as_object().cloned().unwrap();
        let (v, cx) = cx.add_window_view(move |_, cx| PanesView::one(board, spec, cx));
        draw(&v, cx);
        v.read_with(cx, |v, _| {
            assert_eq!(v.note().as_deref(), Some("Writes go to the scratch thread only."));
            assert!(v.shown_pane().is_none());
        });
        assert!(fx.borrow().panes_asked.is_empty());
        // the board changes (a post arrives) and still lists no such pane: it isn't asked again
        fx.borrow_mut().set_status("thr_28818", vec![]);
        v.update(cx, |v, cx| v.prepare_inputs(cx));
        fx.borrow_mut().set_status("thr_28818", vec![]);
        v.update(cx, |v, cx| v.prepare_inputs(cx));
        assert_eq!(fx.borrow().open_tries, 1, "asked once, however often the board changes");
    }
}
