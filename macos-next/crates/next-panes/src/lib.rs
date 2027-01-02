//! The pane area beside a thread (VEL-29, wave 2): the tile tree, open/close/move, and the panes an extension
//! describes through the API (`Pane` from `Board::panes()`): a board's columns, a blocks pane's lines.
//!
//!   - `tiles.rs`: the tree itself (splits, focus, swap, move, resize, zoom, reopen), no GPUI, tested.
//!   - `content.rs`: a `Pane`'s snapshot as plain data to draw (a board's cards, blocks' lines).
//!   - `blocks.rs`: a blocks pane's lines as elements: next-trace's charts, next-posts' lists, files and code.
//!   - `inputs.rs`: its buttons, checklists and forms, which send to the pane's extension (`Board::pane_input`), and a
//!     credential, read-only; and what tables, lists and tabs take (rows tapped, swipe actions in a row's menu, a tab
//!     picked, more asked for at a list's end).
//!   - `slot.rs`: where a native view (a web page) goes, and what its owner must do (`NativeHost`). Not built here.
//!   - `video.rs`: a video pane's pictures, drawn by GPUI (dd-files).
//!   - `board_edit.rs`: a board pane's gestures, as Swift's: cards moved, ranked, opened, edited, commented on and made.
//!   - `traces.rs`: a pane's trace blocks (a `waterfall`, a `traces` list), drawn by next-trace's views held here; what
//!     they ask (a span's words, older traces, a picked trace's pane) goes to the pane's extension (VEL-103).
//!   - this file: the view, its actions and its accessibility tree (node ids 130_000 to 139_999).
//!
//! Terminal and call panes are later waves: a tile for one says so. Sizes are rems, colours `palette(cx)`, data `Board`.

#[macro_use(eprintln)]
extern crate next_board;

pub mod blocks;
pub mod board_edit;
pub mod content;
// dd-panes (VEL-103): a screen pane's Control (EXT-60)
pub mod control;
pub mod inputs;
pub mod one;
pub mod page_pane;
pub mod slot;
pub mod web;
pub mod tiles;
pub mod traces;
pub mod video;

use next_actions::hints::Hints;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, Focusable, IntoElement, KeyDownEvent, MouseButton, Pixels, Point, Render, Window, anchored,
    deferred, div, prelude::*, px, relative,
};
use next_actions::Action;
use next_board::pb::{self, PaneFormat};
use next_board::{Pane, PaneAnswer, PaneInput, SharedBoard};
use next_posts::{PostCtx, PostEvent};
use next_theme::tokens::{Fill, Parts, Radius, Space, TypeStyle, Typed, alpha, pt, sky};
use next_theme::{Palette, icon, palette};
use next_ui::a11y::{self, Fragment, Screen};
use next_ui::accesskit::{self, Action as A11yAction, Node, NodeId, Role};
use next_ui::{Rects, Submitted, TextInput, arect, forget, track};

use content::{Body, Line};
use inputs::{Control, Gesture, PaneState, Seen};
use slot::SharedHost;
use tiles::{Axis, Content, Dir, Node as TreeNode, Tile, TileId, Tiles};

/// how long a pane may take to open before its panel says it hasn't (as iOS's `slowAfter`)
const SLOW: Duration = Duration::from_secs(20);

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
/// dd-panes (VEL-103): a screen pane's Control switch
const T_CONTROL: u64 = 5;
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
    /// a timer moves on what the native views wait on (`NativeHost::tick`) while any shows
    ticking: bool,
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
    /// a row's menu, open: its tile, the row's control (a checklist's `Check`, a list's `Row`) and where it was asked for
    menu: Option<(TileId, Control, Point<Pixels>)>,
    /// the keys go back to the view at the next draw (a row's box left, a menu opened from a box)
    keys_back: bool,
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
    /// as a panel of its own: its panel's edge (points), drawn over what it shows, and whether no bar is over its top
    /// (`set_frame`)
    frame: (f32, bool),
    /// what came of asking the board to open the spec's pane while none it lists is it: None, not asked
    asked: Option<Result<(), String>>,
    /// asked for SLOW ago and still not listed: it says so (EXT-278)
    slow: bool,
    /// the panes' ids the board listed when it was asked: the one that comes after is the spec's (one::newly_opened)
    before: Vec<String>,
    /// dd-calls (VEL-109): a call's panel (a spec `{kind: call, call, machine}`, Swift's PaneLayout.Spec.call): the
    /// call's own view in place of a pane's
    call: Option<Entity<next_call::pane::CallView>>,
    /// each board pane's gestures: the card open, what's out and waiting its turn, the keys (board_edit.rs, VEL-103)
    boards: board_edit::Boards,
    /// VEL-103: the views of the panes' trace blocks, by the pane's key and the block's name (traces.rs), and the next
    /// one's place in the tree
    held: RefCell<HashMap<(String, String), traces::Held>>,
    next_embed: Cell<u64>,
}

/// What a pane panel asks of the window it's in.
#[derive(Clone, Debug, PartialEq)]
pub enum PanesEvent {
    /// close it (a call's Leave, its Close)
    Close,
    /// VEL-103: a credential block's Add: the app's store sheet on `form` (`label` filled in if the block gives a good
    /// one); once it's stored, the app calls `credential_added(pane, block)`
    Credential { form: next_board::ext_forms::ExtensionForm, label: Option<String>, pane: String, block: String },
    /// VEL-103: a pane's trace popped out of its navigator (⌥↩, its button): this spec (`{extension, open: "trace",
    /// target: {thread}}`) in a panel of its own, as Swift's TraceNavigator.popOut
    Panel(serde_json::Map<String, serde_json::Value>),
    /// VEL-103: what a pane's lists and files say, as a post's: a row's link (`Open`), a file tile (`OpenFile`). The
    /// window opens it as it opens a post's
    Post(PostEvent),
    /// EXT-223: the person clicked in a tile's page, a native view GPUI never hears: its panel takes the focus
    Clicked,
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
        // VEL-103: a row's link, a file tile: up to the window, which opens it as a post's (PanesEvent::Post); after the
        // update it came in, as a row pressed by keys says it from inside this view's
        let weak = cx.entity().downgrade();
        posts.on_event = Rc::new(move |e, cx| {
            let weak = weak.clone();
            cx.defer(move |cx| {
                let _ = weak.update(cx, |_, cx| cx.emit(PanesEvent::Post(e)));
            });
        });
        let pages: SharedHost = Rc::new(RefCell::new(page_pane::PagePanes::new(board.clone())));
        PanesView {
            board,
            tiles,
            rects: Rects::default(),
            focus: cx.focus_handle(),
            native: Some(pages),
            ticking: false,
            overlay: false,
            placed: HashSet::new(),
            available,
            posts: Rc::new(posts),
            inputs: HashMap::new(),
            texts: HashMap::new(),
            text_basis: HashMap::new(),
            at: None,
            menu: None,
            keys_back: false,
            seen: HashMap::new(),
            scrolls: Default::default(),
            videos: Default::default(),
            videos_drawn: Default::default(),
            polling: false,
            seen_version: 0,
            one: None,
            frame: (1., false),
            asked: None,
            slow: false,
            before: vec![],
            call: None,
            boards: Default::default(),
            held: Default::default(),
            next_embed: Cell::new(0),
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
        cx.spawn(async move |v, cx| {
            cx.background_executor().timer(SLOW).await;
            let _ = v.update(cx, |v, cx| {
                v.slow = true;
                cx.notify();
            });
        })
        .detach();
        v
    }

    /// A call's panel's view, when it's one (dd-calls).
    pub fn call_view(&self) -> Option<Entity<next_call::pane::CallView>> {
        self.call.clone()
    }

    /// As a panel of its own, its panel's edge (points) and whether its top is the panel's (no bar): what it shows sits
    /// inside that edge, since a page's web view covers whatever GPUI draws where it is.
    pub fn set_frame(&mut self, edge: f32, top: bool) {
        self.frame = (edge, top);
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
                _ if self.slow => Some("not open yet".into()),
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
        // dd-panes (VEL-103): a video pane can be controlled from it while the switch is on (control.rs), once it says
        // it can (the view asks its feed: its `opened` may come after the view is made)
        let ext = match content {
            Content::Extension(p) if control::switched_on() => p.extension.as_option().map(|e| e.id.clone()),
            _ => None,
        };
        // EXT-219: the browser's sign-in may be in a visible window on its machine, and then says so in place of video
        let window = match content {
            Content::Extension(p) if p.extension.as_option().is_some_and(|e| next_board::agents_writes::browser_sign_in(&e.id, &p.open)) => {
                let here = self.board.borrow().this_machine().is_some_and(|m| m == machine);
                Some(next_board::agents_writes::in_window(&machine, here))
            }
            _ => None,
        };
        let board = self.board.clone();
        let v = cx.new(|cx| {
            let v = video::VideoView::new(feed, machine, cx);
            let v = match window {
                Some(words) => v.sign_in(words),
                None => v,
            };
            match ext {
                Some(ext) => v.with_control(board, key.to_string(), ext, cx),
                None => v,
            }
        });
        self.videos.borrow_mut().insert(key.to_string(), v.clone());
        Some(v)
    }

    /// The video view of the focused tile, if it's a video pane drawn here.
    fn focused_video(&self) -> Option<Entity<video::VideoView>> {
        let t = self.tiles.leaves().into_iter().find(|t| t.id == self.tiles.focused)?;
        let Content::Extension(p) = &t.content else { return None };
        self.videos.borrow().get(&tiles::pane_key(p)).cloned()
    }

    /// dd-panes (VEL-103): a screen pane's Mac has the keys: control is on and its surface has the focus. The
    /// window's key monitor then hands it every key (root.rs).
    pub fn controlling(&self, window: &Window, cx: &App) -> bool {
        self.videos.borrow().values().any(|v| v.read(cx).controlling(window))
    }

    /// A key down for the controlled Mac (root.rs hands it every one while `controlling`).
    pub fn remote_key(&mut self, ks: &gpui::Keystroke, window: &mut Window, cx: &mut Context<Self>) {
        let v = self.videos.borrow().values().find(|v| v.read(cx).controlling(window)).cloned();
        if let Some(v) = v {
            v.update(cx, |v, cx| v.remote_key(ks, window, cx));
        }
    }

    /// Control the Screen (⌃⌘R, `screen.control`): the screen pane that has the keys gives them back; else the
    /// focused tile's screen pane asks for them. False: no screen pane here to control.
    pub fn toggle_control(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let v = self.videos.borrow().values().find(|v| v.read(cx).controlling(window)).cloned().or_else(|| self.focused_video());
        let Some(v) = v.filter(|v| v.read(cx).control().is_some()) else { return false };
        v.update(cx, |v, cx| v.toggle_control(Some(window), cx));
        cx.notify();
        true
    }

    /// A screen pane's Control switch (Swift's PaneControlSwitch): in the tile's strip, or over the picture's top left
    /// where there's none (`over`). On, it's the accent's capsule; asked for, a spinner's place; it can't be pressed
    /// until the picture's path is live (unless it's on or asked).
    fn control_switch(&self, base: u64, v: &Entity<video::VideoView>, over: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (on, asking, live) = v.read(cx).switch_state()?;
        let p = palette(cx).clone();
        let words = control::switch_words(on, over);
        let symbol = if asking { "ellipsis" } else { "cursorarrow.click.2" };
        let (fg, bg): (gpui::Rgba, Option<gpui::Rgba>) = if on {
            (gpui::rgb(0xffffff), Some(p.accent))
        } else if over {
            (gpui::rgb(0xffffff), Some(gpui::rgba(0x0000008c)))
        } else {
            (p.dim, None)
        };
        let v = v.clone();
        Some(
            div()
                .id("pane-control")
                .relative()
                .flex()
                .flex_row()
                .flex_none()
                .items_center()
                .gap(pt(Space::XS))
                .h(pt(if over { 30. } else { 22. }))
                .when(on || over, |d| d.px(pt(Space::S)))
                .rounded_full()
                .when_some(bg, |d, bg| d.bg(bg))
                .when(!live, |d| d.opacity(0.4))
                .when(live, |d| d.cursor_pointer())
                .typed(TypeStyle::Callout, &p)
                .when(over, |d| d.font_weight(gpui::FontWeight::SEMIBOLD))
                .text_color(fg)
                .child(track(&self.rects, base + T_CONTROL))
                .child(icon(symbol).color(fg))
                .child(div().whitespace_nowrap().child(words))
                .on_click(cx.listener(move |_, _, window, cx| {
                    if live {
                        v.update(cx, |v, cx| v.toggle_control(Some(window), cx));
                        cx.notify();
                    }
                }))
                .into_any_element(),
        )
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

    /// Starts the native host's timer, if it shows a view and the timer isn't going: each tick moves on what its views
    /// wait on (a page's files and messages), and a view clicked takes its tile's focus.
    fn tick_native(&mut self, cx: &mut Context<Self>) {
        if self.ticking || !self.native.as_ref().is_some_and(|h| h.borrow().showing()) {
            return;
        }
        self.ticking = true;
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(NATIVE_TICK).await;
                let more = this
                    .update(cx, |v, cx| {
                        let Some(host) = v.native.clone() else { return false };
                        let clicked = host.borrow_mut().tick();
                        for pane in clicked {
                            let tile = v.tiles.leaves().iter().find(|t| matches!(&t.content, Content::Extension(p) if tiles::pane_key(p) == pane)).map(|t| t.id);
                            if let Some(t) = tile {
                                v.slot_took_focus(t, cx);
                            }
                        }
                        let more = host.borrow().showing();
                        v.ticking = more;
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
        cx.emit(PanesEvent::Clicked);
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
                // VEL-103: what's in it can't make it bigger than its share, as the first's ratio can't: a picture's
                // width at the tile's height took the panel's whole width and ran the second tile off its edge
                let second = div().flex_1().min_w_0().min_h_0().size_full().child(b);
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
        // the frame it sits inside: its panel's, or its own edge (the keys' while focused), under its strip
        let (edge, top) = if lone { self.frame } else { (if focused { Parts::KEYS_EDGE } else { 1. }, false) };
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
        // dd-panes (VEL-103): a screen pane's Control switch, in the strip, or over the picture in a panel of its own or a
        // tile too narrow for it there (control::NARROW)
        let switch = match &body {
            Some((key, Body::Video, _)) => self.video_view(key, &t.content, cx).and_then(|v| {
                let over = lone || v.read(cx).narrow();
                self.control_switch(base, &v, over, cx).map(|s| (s, over))
            }),
            _ => None,
        };
        let (strip_switch, over_switch) = match switch {
            Some((s, true)) => (None, Some(s)),
            Some((s, false)) => (Some(s), None),
            None => (None, None),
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
            .children(strip_switch)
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
                    _ if self.slow => "It hasn't opened yet. Close this panel and open it again to retry.".into(),
                    _ => "Opening…".into(),
                };
                main = main.child(note_text(&p, why));
            }
            // nothing on offer (no machine of yours online with an extension that has a pane): there's no bar to point at
            None if self.available.is_empty() => {
                main = main.child(note_text(&p, "No panes to open: none of your machines offers one right now.".into()));
            }
            None => {
                main = main.child(note_text(&p, "Nothing open. An extension's page in Extensions opens its panes.".into()));
            }
            Some((key, Body::Board(b), away)) => {
                main = main.when(away, |d| d.opacity(0.55)).child(self.board(id, &b, cx));
                let _ = key;
            }
            Some((key, Body::Blocks(lines), away)) => {
                // VEL-103: a pane's trace blocks have views of their own, given their blocks (traces.rs): one trace or
                // the navigator fills the tile; compact traces alone are the Live pane; else they sit among the blocks
                let shape = traces::whole(&lines);
                let live: Vec<&pb::WaterfallView> = match &shape {
                    Some(traces::Whole::Navigator { live, .. }) => live.clone(),
                    _ => vec![],
                };
                let views = self.trace_views(&key, &lines, &live, cx);
                match shape {
                    Some(traces::Whole::Trace(_, name) | traces::Whole::Navigator { name, .. }) => {
                        main = main.p_0().children(views.get(name).cloned().map(|v| div().size_full().when(away, |d| d.opacity(0.55)).child(v)));
                    }
                    Some(traces::Whole::Live(list)) => {
                        let scroll = self.scrolls.borrow_mut().entry(id).or_default().clone();
                        let rows: Vec<AnyElement> = list
                            .into_iter()
                            .enumerate()
                            .map(|(i, (w, _))| {
                                let w = w.clone();
                                let compact = traces::compact(&p, &w);
                                div()
                                    .id(("trace-live", id as usize * 1000 + i))
                                    .cursor_pointer()
                                    .child(compact)
                                    .on_click(cx.listener(move |v, _, _, _| v.open_whole(&w)))
                                    .into_any_element()
                            })
                            .collect();
                        main = main.child(
                            div()
                                .id(("tile-live", id as usize))
                                .size_full()
                                .overflow_y_scroll()
                                .track_scroll(&scroll)
                                .when(away, |d| d.opacity(0.55))
                                .child(div().flex().flex_col().gap(pt(Space::M)).children(rows)),
                        );
                    }
                    None => {
                        let none_state = PaneState::default();
                        let none_texts = HashMap::new();
                        let seen = self.seen.get(&id).cloned().unwrap_or_default();
                        let weak = cx.entity().downgrade();
                        let weak_g = cx.entity().downgrade();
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
                            gesture: Rc::new(move |g, window, cx| {
                                let _ = weak_g.update(cx, |v, cx| v.gesture(id, g, window, cx));
                            }),
                        };
                        let scroll = self.scrolls.borrow_mut().entry(id).or_default().clone();
                        let d = blocks::Draw { p: &p, ctx: &self.posts, key: &key, rects: &self.rects, node: A_BLOCK0 + s * blocks::NODES as u64, inputs: &inp, views: &views };
                        main = main.child(
                            div()
                                .id(("tile-blocks", id as usize))
                                .size_full()
                                .overflow_y_scroll()
                                .track_scroll(&scroll)
                                .when(away, |d| d.opacity(0.55))
                                .child(blocks::lines(&lines, &d)),
                        );
                        // a row's menu, over the tile (its items are its last controls)
                        main = main.children(self.menu_el(id, &p, &inp, cx));
                    }
                }
            }
            Some((key, Body::Native(fmt), _)) => {
                shown.insert(key.clone());
                let name = if fmt == PaneFormat::PANE_FORMAT_VIDEO { "video" } else { "page" };
                main = main
                    .p_0()
                    .child(track(&self.rects, base + T_SLOT))
                    .child(slot::canvas(self.native.clone(), key, fmt, (edge, top), !self.overlay))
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
                        main = main.children(over_switch.map(|sw| div().absolute().top(pt(Space::S)).left(pt(Space::S)).child(sw)));
                    }
                    // its key is its opener's (Swift's words)
                    None => main = main.child(note_text(&p, "This video was opened on another device.".into())),
                }
            }
            Some((_, Body::Later(what), _)) => {
                main = main.child(note_text(&p, format!("The {what} pane comes in a later wave.")));
            }
            Some((_, Body::Nothing, _)) => {
                let Content::Extension(pane) = &t.content else { unreachable!("only a pane has a body") };
                main = main.child(note_text(&p, content::nothing_words(pane)));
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
            // alone in its panel, a clear edge the panel's is drawn over, so what it shows sits inside it as in a tile
            .border(px(edge))
            .when(lone && !top, |d| d.border_t_0())
            .when(!lone, |d| d.rounded(pt(Radius::CARD)).bg(sky(&p)).border_color(if focused { p.chrome } else { p.edge }))
            .child(track(&self.rects, base + T_TILE))
            .when(!lone, |d| d.child(header))
            .child(main)
            // VEL-151: the tile takes the keys on the way down, before what's clicked in it: a field (a form's Note, a
            // checklist's Add, a card's boxes) then takes them from it, so one click puts the caret there
            .capture_any_mouse_down(cx.listener(move |v, e: &gpui::MouseDownEvent, window, cx| {
                if e.button == MouseButton::Left {
                    window.focus(&v.focus);
                    v.focus_tile(id, cx);
                }
            }))
            .into_any_element()
    }

    /// A board's columns and cards, each card dragged, dropped on, opened and edited as Swift's (board_edit.rs).
    fn board(&self, tile: TileId, b: &content::BoardView, cx: &mut Context<Self>) -> AnyElement {
        self.board_draw(tile, b, cx)
    }
}

/// how often the view asks the board what came of an input, while one waits
const POLL: Duration = Duration::from_millis(150);
/// how often a native view's loads and messages move on while one shows (an extension's page: page_pane.rs)
const NATIVE_TICK: Duration = Duration::from_millis(50);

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
            // a checklist's add field, and the text in its boxes as it's drawn
            let mut found = vec![];
            inputs::each_input(&lines, &mut found);
            let adds: Vec<(String, String)> = found
                .iter()
                .filter_map(|(b, i)| match &i.kind {
                    Some(pb::__buffa::oneof::input::Kind::Checklist(c)) if c.add => {
                        Some((b.to_string(), c.placeholder.clone().filter(|w| !w.is_empty()).unwrap_or_else(|| "Add…".into())))
                    }
                    _ => None,
                })
                .collect();
            for (block, words) in adds {
                self.add_box(&key, &block, &words, cx);
            }
            if let Some(m) = self.texts.get_mut(&key) {
                for ((_, field), slot) in m.iter_mut() {
                    if field == inputs::ADD_BOX || field == inputs::EDIT_BOX {
                        slot.1 = slot.0.read(cx).value().to_string();
                    }
                }
            }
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
    /// ticks, a toggle switches, a choice steps on, a text box takes the keys (a row's text into its own box first),
    /// Submit sends; a table's or list's row opens its link, taps, or opens its menu; a tab is picked; a menu's item does
    /// what it says; a list's end asks for more (by itself, the keys staying where they are).
    pub fn press(&mut self, tile: TileId, c: Control, window: Option<&mut Window>, cx: &mut Context<Self>) {
        use pb::__buffa::oneof::input::Kind as K;
        let Some(Content::Extension(pane)) = self.tiles.tile(tile).map(|t| t.content.clone()) else { return };
        if content::is_still(&pane) {
            return;
        }
        let Body::Blocks(lines) = content::body(&pane) else { return };
        let key = tiles::pane_key(&pane);
        let Some(line) = inputs::find_block(&lines, c.block()).cloned() else { return };
        if let (Control::More { block }, Line::List(_, l, _)) = (&c, &line) {
            if l.more && self.ask_more(&key, &pane, block, l.items.len(), cx) {
                cx.notify();
            }
            return;
        }
        let input = match &line {
            Line::Input(_, i, _) => i.kind.clone(),
            _ => None,
        };
        self.tiles.focus(tile);
        self.at = Some((tile, c.clone()));
        if !matches!(c, Control::Menu { .. }) {
            self.menu = None;
        }
        let mut text_box = None;
        match (&c, &input) {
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
            (Control::Check { block, item }, Some(K::Checklist(list))) => self.tick(&key, &pane, block, item, list, cx),
            (Control::Field { block, field }, Some(K::Form(f))) => {
                let Some(x) = f.fields.iter().find(|x| &x.id == field) else { return };
                if inputs::typed(x) {
                    text_box = self.text_box(&key, block, field);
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
            (Control::Add { block }, Some(K::Checklist(_))) => text_box = self.text_box(&key, block, inputs::ADD_BOX),
            (Control::Edit { block, item }, Some(K::Checklist(list))) => text_box = self.start_edit(tile, &key, block, item, list, cx),
            (Control::Menu { block, item, run }, _) => {
                self.menu = None;
                text_box = self.run_menu(tile, &key, &pane, &line, block, item, run, cx);
            }
            (Control::Row { block, item }, _) => self.press_row(tile, &key, &pane, &line, block, item, cx),
            (Control::Tab { block, tab }, _) => {
                if let Line::Tabs { tabs, selected, .. } = &line {
                    let ids: Vec<String> = tabs.iter().map(|t| t.id.clone()).collect();
                    let st = self.inputs.entry(key.clone()).or_default();
                    // the one shown already: nothing (Swift's `guard !on`); one at a time
                    if st.tab(block, selected.as_deref(), &ids).as_deref() != Some(tab.as_str()) && ids.contains(tab) && !st.busy(block) {
                        let pick = st.pick_tab(block, tab, selected.as_deref(), &ids);
                        self.send(&key, &pane, pick, cx);
                    }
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

    /// a pane's text box by (block, field): a form's field's, or a checklist's (`inputs::ADD_BOX`, `inputs::EDIT_BOX`)
    fn text_box(&self, key: &str, block: &str, field: &str) -> Option<Entity<TextInput>> {
        self.texts.get(key).and_then(|m| m.get(&(block.to_string(), field.to_string()))).map(|t| t.0.clone())
    }

    /// the box a control types into, if it's one that does (a form's text or number field, a checklist's add field, a
    /// row's text being changed)
    fn box_for(&self, tile: TileId, c: &Control) -> Option<Entity<TextInput>> {
        let Some(Content::Extension(p)) = self.tiles.tile(tile).map(|t| &t.content) else { return None };
        let (block, field) = match c {
            Control::Field { block, field } => (block, field.as_str()),
            Control::Add { block } => (block, inputs::ADD_BOX),
            Control::Edit { block, .. } => (block, inputs::EDIT_BOX),
            _ => return None,
        };
        self.text_box(&tiles::pane_key(p), block, field)
    }

    /// the tile showing the pane with this key
    fn tile_of(&self, key: &str) -> Option<TileId> {
        self.tiles.leaves().iter().find(|t| matches!(&t.content, Content::Extension(p) if tiles::pane_key(p) == key)).map(|t| t.id)
    }

    /// The pane a tile shows, if it can take input now: its key, the pane and its lines.
    fn live_blocks(&self, tile: TileId) -> Option<(String, Pane, Vec<Line>)> {
        let Some(Content::Extension(pane)) = self.tiles.tile(tile).map(|t| t.content.clone()) else { return None };
        if content::is_still(&pane) {
            return None;
        }
        let Body::Blocks(lines) = content::body(&pane) else { return None };
        Some((tiles::pane_key(&pane), pane, lines))
    }

    /// A checklist's row ticked or unticked: at once, and `check` or `uncheck` sent (one at a time per block, so a
    /// refusal is about the tick that's out).
    fn tick(&mut self, key: &str, pane: &Pane, block: &str, item: &str, list: &pb::input::Checklist, cx: &mut Context<Self>) {
        let Some(it) = list.items.iter().find(|i| i.id == item) else { return };
        let st = self.inputs.entry(key.to_string()).or_default();
        if st.busy(block) {
            return;
        }
        let tick = st.tick(block, it);
        self.send(key, pane, tick, cx);
    }

    /// A checklist's row added, changed, moved or deleted: shown at once and sent, unless the block's last input is still
    /// out (one at a time, as the board takes them). Whether it went.
    fn change_rows(&mut self, key: &str, pane: &Pane, block: &str, content: &[pb::input::checklist::Item], input: PaneInput, cx: &mut Context<Self>) -> bool {
        let st = self.inputs.entry(key.to_string()).or_default();
        if st.busy(block) {
            return false;
        }
        st.change_rows(block, content, &input);
        self.send(key, pane, input, cx);
        true
    }

    /// A row's text into its own box to change (↩ on it, a click on its words, Edit in its menu): the box starts from the
    /// text as it shows, and has the keys.
    fn start_edit(&mut self, tile: TileId, key: &str, block: &str, item: &str, list: &pb::input::Checklist, cx: &mut Context<Self>) -> Option<Entity<TextInput>> {
        let st = self.inputs.entry(key.to_string()).or_default();
        let it = st.items(block, &list.items).into_iter().find(|i| i.id == item)?;
        let again = st.editing.as_ref().is_some_and(|(b, i)| b == block && i == item);
        st.editing = Some((block.to_string(), item.to_string()));
        let e = self.edit_box(key, block, cx);
        if !again {
            e.update(cx, |t, cx| t.set_text(&it.text, cx));
        }
        self.at = Some((tile, Control::Edit { block: block.into(), item: item.into() }));
        Some(e)
    }

    /// a checklist's box a row's text is changed in, made the first time it's wanted: ↩ sends, Esc leaves it
    fn edit_box(&mut self, key: &str, block: &str, cx: &mut Context<Self>) -> Entity<TextInput> {
        if let Some(e) = self.text_box(key, block, inputs::EDIT_BOX) {
            return e;
        }
        // one line; multiline's Submitted keeps the text, so a refusal can't lose it
        let e = cx.new(|cx| TextInput::multiline(cx, "", 1));
        let (pk, b) = (key.to_string(), block.to_string());
        cx.subscribe(&e, move |v, _, s: &Submitted, cx| v.commit_edit(&pk, &b, &s.0, cx)).detach();
        let (pk, b) = (key.to_string(), block.to_string());
        cx.subscribe(&e, move |v, _, _: &next_ui::text_input::Escaped, cx| v.leave_edit(&pk, &b, cx)).detach();
        cx.subscribe(&e, |_, _, _: &next_ui::text_input::Changed, cx| cx.notify()).detach();
        self.texts.entry(key.to_string()).or_default().insert((block.to_string(), inputs::EDIT_BOX.to_string()), (e.clone(), String::new()));
        e
    }

    /// a checklist's field that adds a row, made once for each checklist with `add`: ↩ adds, Esc gives the keys back
    fn add_box(&mut self, key: &str, block: &str, placeholder: &str, cx: &mut Context<Self>) {
        if self.text_box(key, block, inputs::ADD_BOX).is_some() {
            return;
        }
        let e = cx.new(|cx| TextInput::multiline(cx, placeholder, 1));
        let (pk, b) = (key.to_string(), block.to_string());
        cx.subscribe(&e, move |v, _, s: &Submitted, cx| v.add_row(&pk, &b, &s.0, cx)).detach();
        let (pk, b) = (key.to_string(), block.to_string());
        cx.subscribe(&e, move |v, _, _: &next_ui::text_input::Escaped, cx| {
            if let Some(t) = v.tile_of(&pk) {
                v.at = Some((t, Control::Add { block: b.clone() }));
                v.keys_back = true;
                cx.notify();
            }
        })
        .detach();
        cx.subscribe(&e, |_, _, _: &next_ui::text_input::Changed, cx| cx.notify()).detach();
        self.texts.entry(key.to_string()).or_default().insert((block.to_string(), inputs::ADD_BOX.to_string()), (e, String::new()));
    }

    /// The pane with this key, if it takes input now, and its checklist block named `block`.
    fn checklist_in(&self, key: &str, block: &str) -> Option<(TileId, Pane, pb::input::Checklist)> {
        let tile = self.tile_of(key)?;
        let (_, pane, lines) = self.live_blocks(tile)?;
        let list = inputs::find_block(&lines, block).and_then(inputs::checklist_of)?.clone();
        Some((tile, pane, list))
    }

    /// ↩ in a row's box: its text as typed goes as `edit` (trimmed, at most 500 characters) unless it's empty or as it
    /// was; the box goes and the keys go back to the row (Swift's `commit`).
    fn commit_edit(&mut self, key: &str, block: &str, typed: &str, cx: &mut Context<Self>) {
        let Some((tile, pane, list)) = self.checklist_in(key, block) else { return };
        let st = self.inputs.entry(key.to_string()).or_default();
        let Some(item) = st.editing.as_ref().filter(|(b, _)| b == block).map(|(_, i)| i.clone()) else { return };
        st.editing = None;
        let was = st.items(block, &list.items).into_iter().find(|i| i.id == item).map(|i| i.text);
        self.at = Some((tile, Control::Check { block: block.into(), item: item.clone() }));
        self.keys_back = true;
        if let (Some(text), Some(was)) = (inputs::row_text(typed), was)
            && text != was
        {
            self.change_rows(key, &pane, block, &list.items, PaneInput::EditText { block: block.into(), item, text }, cx);
        }
        cx.notify();
    }

    /// Esc in a row's box: nothing sent, the keys back on the row.
    fn leave_edit(&mut self, key: &str, block: &str, cx: &mut Context<Self>) {
        let st = self.inputs.entry(key.to_string()).or_default();
        let Some(item) = st.editing.as_ref().filter(|(b, _)| b == block).map(|(_, i)| i.clone()) else { return };
        st.editing = None;
        if let Some(t) = self.tile_of(key) {
            self.at = Some((t, Control::Check { block: block.into(), item }));
        }
        self.keys_back = true;
        cx.notify();
    }

    /// ↩ in a checklist's add field: a row with what's typed (trimmed, at most 500 characters), at once; the field
    /// empties for the next (Swift's `add`). Nothing typed, or the block's last input still out: nothing.
    fn add_row(&mut self, key: &str, block: &str, typed: &str, cx: &mut Context<Self>) {
        let Some((_, pane, list)) = self.checklist_in(key, block) else { return };
        let Some(text) = inputs::row_text(typed) else { return };
        if self.change_rows(key, &pane, block, &list.items, PaneInput::Add { block: block.into(), text, after: None }, cx)
            && let Some(e) = self.text_box(key, block, inputs::ADD_BOX)
        {
            e.update(cx, |t, cx| t.set_text("", cx));
        }
        cx.notify();
    }

    /// ⌘⌫ on a row, Delete in its menu: it goes at once; the keys go to the row after it, else before, else the add field.
    fn delete_row(&mut self, tile: TileId, key: &str, pane: &Pane, block: &str, item: &str, list: &pb::input::Checklist, cx: &mut Context<Self>) {
        let shown = self.inputs.entry(key.to_string()).or_default().items(block, &list.items);
        let Some(i) = shown.iter().position(|x| x.id == item) else { return };
        let next = shown
            .get(i + 1)
            .or(i.checked_sub(1).and_then(|j| shown.get(j)))
            .map(|x| Control::Check { block: block.into(), item: x.id.clone() })
            .or(list.add.then(|| Control::Add { block: block.into() }));
        if self.change_rows(key, pane, block, &list.items, PaneInput::Delete { block: block.into(), item: item.into() }, cx) {
            self.at = next.map(|c| (tile, c));
        }
    }

    /// ⌥⌘↑ ⌥⌘↓ on a row, Move up or down in its menu (with `reorder`): one place, at once; the keys stay on it.
    fn move_row(&mut self, key: &str, pane: &Pane, block: &str, item: &str, by: i32, list: &pb::input::Checklist, cx: &mut Context<Self>) {
        if !list.reorder {
            return;
        }
        let shown = self.inputs.entry(key.to_string()).or_default().items(block, &list.items);
        if let Some(input) = inputs::step_row(block, &shown, item, by) {
            self.change_rows(key, pane, block, &list.items, input, cx);
        }
    }

    /// A checklist's row dragged onto another (with `reorder`): just before it, at once (Swift's `place`).
    fn drop_row(&mut self, tile: TileId, block: &str, item: &str, on: &str, cx: &mut Context<Self>) {
        let Some((key, pane, lines)) = self.live_blocks(tile) else { return };
        let Some(list) = inputs::find_block(&lines, block).and_then(inputs::checklist_of).cloned() else { return };
        let shown = self.inputs.entry(key.clone()).or_default().items(block, &list.items);
        if !list.reorder || item == on || !shown.iter().any(|x| x.id == item) || !shown.iter().any(|x| x.id == on) {
            return;
        }
        let input = PaneInput::Reorder { block: block.into(), item: item.into(), before: Some(on.into()), after: None };
        if self.change_rows(&key, &pane, block, &list.items, input, cx) {
            self.tiles.focus(tile);
            self.at = Some((tile, Control::Check { block: block.into(), item: item.into() }));
        }
        cx.notify();
    }

    /// An item of a row's menu (or the key that does the same): a list row's swipe action goes as `swipe`; a checklist
    /// row is ticked, edited (its box, returned to take the keys), moved or deleted. The keys go back to the row.
    #[allow(clippy::too_many_arguments)]
    fn run_menu(&mut self, tile: TileId, key: &str, pane: &Pane, line: &Line, block: &str, item: &str, run: &str, cx: &mut Context<Self>) -> Option<Entity<TextInput>> {
        if let Line::List(_, l, _) = line {
            self.at = Some((tile, Control::Row { block: block.into(), item: item.into() }));
            let offered = l.items.iter().find(|i| i.id == item).is_some_and(|i| i.swipe.iter().any(|b| b.id == run));
            if offered && !self.inputs.entry(key.to_string()).or_default().busy(block) {
                self.send(key, pane, PaneInput::Swipe { block: block.into(), item: item.into(), action: run.into() }, cx);
            }
            return None;
        }
        let list = inputs::checklist_of(line)?.clone();
        self.at = Some((tile, Control::Check { block: block.into(), item: item.into() }));
        match run {
            "tick" => self.tick(key, pane, block, item, &list, cx),
            "edit" => return self.start_edit(tile, key, block, item, &list, cx),
            "up" => self.move_row(key, pane, block, item, -1, &list, cx),
            "down" => self.move_row(key, pane, block, item, 1, &list, cx),
            "delete" => self.delete_row(tile, key, pane, block, item, &list, cx),
            _ => {}
        }
        None
    }

    /// A table's or list's row pressed: its link opened (as a click on it does), else `tap` with its id where the block
    /// takes taps, else (it offers `swipe` actions) its menu, beside it.
    #[allow(clippy::too_many_arguments)]
    fn press_row(&mut self, tile: TileId, key: &str, pane: &Pane, line: &Line, block: &str, item: &str, cx: &mut Context<Self>) {
        let tap = match line {
            Line::List(_, l, _) => {
                let Some(it) = l.items.iter().find(|i| i.id == item) else { return };
                if let Some(link) = &it.link {
                    self.posts.emit(PostEvent::Open(link.clone()), cx);
                    return;
                }
                if !l.tap {
                    if !it.swipe.is_empty() {
                        let at = self.at_node().and_then(|n| self.rects.borrow().get(&n).map(|b| gpui::point(b.origin.x + px(60.), b.origin.y + b.size.height / 2.)));
                        self.open_menu(tile, Control::Row { block: block.into(), item: item.into() }, at.unwrap_or_default(), cx);
                    }
                    return;
                }
                true
            }
            Line::Chart(_, c, _) => c.tap,
            _ => false,
        };
        if tap && !self.inputs.entry(key.to_string()).or_default().busy(block) {
            self.send(key, pane, PaneInput::Tap { block: block.into(), value: item.into() }, cx);
        }
    }

    /// A list with `more` seen to its end: `scroll_end`, once for each length it has, and not while its last input is
    /// out. Whether it asked.
    fn ask_more(&mut self, key: &str, pane: &Pane, block: &str, len: usize, cx: &mut Context<Self>) -> bool {
        let st = self.inputs.entry(key.to_string()).or_default();
        if !st.wants_more(block, len) {
            return false;
        }
        st.more_at.insert(block.to_string(), len);
        self.send(key, pane, PaneInput::ScrollEnd { block: block.into() }, cx);
        true
    }

    /// A row's menu, there (a right-click, VoiceOver's Show Menu, Space or ↩ on a row that only offers it): the keys on
    /// its first item it can do.
    fn open_menu(&mut self, tile: TileId, row: Control, at: Point<Pixels>, cx: &mut Context<Self>) {
        let items = self.menu_items(tile, &row);
        let Some(item) = row_item(&row).map(str::to_string) else { return };
        if items.is_empty() {
            return;
        }
        self.tiles.focus(tile);
        let first = items.iter().find(|i| i.2).map(|i| Control::Menu { block: row.block().into(), item: item.clone(), run: i.1.clone() });
        self.at = Some((tile, first.unwrap_or_else(|| row.clone())));
        self.menu = Some((tile, row, at));
        self.keys_back = true;
        cx.notify();
    }

    /// What a row's menu offers: (words, its `run`, usable, a line over it). A list's row: its swipe actions; a
    /// checklist's: Swift's Done, Edit, Move up, Move down, Delete (`inputs::check_menu`).
    fn menu_items(&self, tile: TileId, row: &Control) -> Vec<(String, String, bool, bool)> {
        let Some((key, _, lines)) = self.live_blocks(tile) else { return vec![] };
        let Some(line) = inputs::find_block(&lines, row.block()) else { return vec![] };
        match (row, line) {
            (Control::Row { item, .. }, Line::List(_, l, _)) => {
                l.items.iter().find(|i| &i.id == item).map(|i| i.swipe.iter().map(|b| (b.title.clone(), b.id.clone(), true, false)).collect()).unwrap_or_default()
            }
            (Control::Check { block, item }, _) => {
                let Some(list) = inputs::checklist_of(line) else { return vec![] };
                let none = PaneState::default();
                let st = self.inputs.get(&key).unwrap_or(&none);
                let shown = st.items(block, &list.items);
                let Some(it) = shown.iter().find(|i| &i.id == item) else { return vec![] };
                inputs::check_menu(&shown, item, st.done(block, it), list.reorder)
            }
            _ => vec![],
        }
    }

    /// The open menu, if it's this tile's: its items as the tile's last controls, where it was asked for, kept inside the
    /// window; a click outside it closes it (as Today's todo menu).
    fn menu_el(&self, tile: TileId, p: &Palette, d: &inputs::InputDraw, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (t, row, at) = self.menu.clone().filter(|(t, ..)| *t == tile)?;
        let item = row_item(&row)?.to_string();
        let mut rows = vec![];
        for (i, (words, run, usable, line)) in self.menu_items(t, &row).into_iter().enumerate() {
            if line {
                rows.push(div().my(pt(Space::XS)).h(px(1.)).bg(p.edge).into_any_element());
            }
            let c = Control::Menu { block: row.block().into(), item: item.clone(), run: run.clone() };
            let node = d.put(Seen { control: Some(c.clone()), ident: c.ident(), role: Role::MenuItem, label: words.clone(), value: None, toggled: None, disabled: !usable, selected: None, menu: false });
            let hi = alpha(p.accent, Fill::CHIP);
            rows.push(
                div()
                    .id(("pane-menu-item", i))
                    .relative()
                    .children(node)
                    .px(pt(Space::S))
                    .py(pt(Space::XS))
                    .rounded(pt(Radius::CHIP))
                    .whitespace_nowrap()
                    .when(run == "delete", |e| e.text_color(p.alert))
                    .when(!usable, |e| e.opacity(0.45))
                    .when(d.on(&c), |e| e.bg(hi))
                    .when(usable, |e| e.cursor_pointer().hover(move |s| s.bg(hi)).on_click(d.click(c.clone())))
                    .child(words)
                    .into_any_element(),
            );
        }
        if rows.is_empty() {
            return None;
        }
        Some(
            div()
                .id("pane-menu-away")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .on_mouse_down(MouseButton::Left, cx.listener(|v, _, _, cx| {
                    v.menu = None;
                    cx.notify();
                }))
                .child(
                    deferred(
                        anchored().position(at).snap_to_window_with_margin(gpui::Edges::all(px(8.))).child(
                            div()
                                .id("pane-menu")
                                .occlude()
                                // a file's Mac view under it comes off while it's up (VEL-147)
                                .child(next_ui::cover())
                                .min_w(pt(160.))
                                .p(pt(Space::XS))
                                .rounded(pt(Radius::CONTROL))
                                .border_1()
                                .border_color(p.edge)
                                .bg(p.surface)
                                .shadow_md()
                                .text_color(p.text)
                                .typed(TypeStyle::Callout, p)
                                .children(rows),
                        ),
                    )
                    .with_priority(1),
                )
                .into_any_element(),
        )
    }

    /// What's done to a control besides pressing it: its menu opened, a row dropped on another, a row's own link opened.
    fn gesture(&mut self, tile: TileId, g: Gesture, _window: &mut Window, cx: &mut Context<Self>) {
        match g {
            Gesture::Menu(row, at) => self.open_menu(tile, row, at, cx),
            Gesture::Drop { block, item, on } => self.drop_row(tile, &block, &item, &on, cx),
            Gesture::Open(link) => self.posts.emit(PostEvent::Open(link), cx),
        }
    }

    /// ⌘⌫ and ⌥⌘↑ ⌥⌘↓ on a checklist's row (Swift's PaneChecklist on the Mac): delete it, move it. False: not one of them.
    fn row_key(&mut self, tile: TileId, block: &str, item: &str, ks: &gpui::Keystroke, cx: &mut Context<Self>) -> bool {
        let Some(run) = row_key_run(ks) else { return false };
        self.press(tile, Control::Menu { block: block.into(), item: item.into(), run: run.into() }, None, cx);
        true
    }

    /// ↑ and ↓: between a checklist's rows and on to its add field (Swift's), or between an open menu's items. False:
    /// the keys aren't on one.
    fn arrow(&mut self, by: i32) -> bool {
        let Some((tile, c)) = self.at.clone() else { return false };
        let next = match &c {
            Control::Menu { block, item, .. } => {
                let Some((_, row, _)) = self.menu.clone() else { return false };
                let items: Vec<String> = self.menu_items(tile, &row).into_iter().filter(|i| i.2).map(|i| i.1).collect();
                let now = items.iter().position(|r| matches!(&c, Control::Menu { run, .. } if run == r));
                let to = now.and_then(|i| i.checked_add_signed(by as isize)).filter(|j| *j < items.len());
                to.map(|j| Control::Menu { block: block.clone(), item: item.clone(), run: items[j].clone() })
            }
            Control::Check { block, .. } | Control::Add { block } => {
                if matches!(c, Control::Add { .. }) && by > 0 {
                    return false;
                }
                let Some((key, _, lines)) = self.live_blocks(tile) else { return false };
                let Some(list) = inputs::find_block(&lines, block).and_then(inputs::checklist_of) else { return false };
                let none = PaneState::default();
                let shown = self.inputs.get(&key).unwrap_or(&none).items(block, &list.items);
                let row = |i: usize| shown.get(i).map(|x| Control::Check { block: block.clone(), item: x.id.clone() });
                let here = match &c {
                    Control::Check { item, .. } => shown.iter().position(|x| &x.id == item),
                    _ => None,
                };
                match (&c, here) {
                    (Control::Add { .. }, _) => shown.len().checked_sub(1).and_then(row),
                    (_, Some(i)) if by < 0 => i.checked_sub(1).and_then(row),
                    (_, Some(i)) => row(i + 1).or_else(|| list.add.then(|| Control::Add { block: block.clone() })),
                    _ => None,
                }
            }
            _ => return false,
        };
        let Some(next) = next else { return false };
        self.at = Some((tile, next));
        self.reveal_at();
        true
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
        // a board's next input goes once the last is answered (board_edit.rs)
        self.board_answers(cx);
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
        let text_box = self.box_for(tile, &c);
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

    /// Esc: a row's menu closes (the keys back on the row), a button's question goes unanswered, a row's box goes, else
    /// the keys leave the controls for the pane.
    fn escape(&mut self, window: &mut Window) -> bool {
        if let Some((tile, row, _)) = self.menu.take() {
            self.at = Some((tile, row));
            window.focus(&self.focus);
            return true;
        }
        let Some((tile, c)) = self.at.clone() else { return false };
        if let Control::Confirm { block, button, .. } = &c {
            if let Some(Content::Extension(p)) = self.tiles.tile(tile).map(|t| &t.content) {
                self.inputs.entry(tiles::pane_key(p)).or_default().confirming = None;
            }
            self.at = Some((tile, Control::Button { block: block.clone(), button: button.clone() }));
        } else if let Control::Edit { block, item } = &c {
            // a row's box the keys had left: it goes, nothing sent, the keys back on the row
            if let Some(Content::Extension(p)) = self.tiles.tile(tile).map(|t| &t.content) {
                self.inputs.entry(tiles::pane_key(p)).or_default().editing = None;
            }
            self.at = Some((tile, Control::Check { block: block.clone(), item: item.clone() }));
        } else {
            self.at = None;
        }
        window.focus(&self.focus);
        true
    }

    /// Whether a key is the panes' own while the keys are on a checklist's row in the focused tile: ⌘⌫ and ⌥⌘↑ ⌥⌘↓
    /// (Swift's), which the window's keys would take first (⌥⌘↑ selects a post), so the window can let them through as
    /// it does Today's (`next_today::owns`).
    pub fn takes_key(&self, ks: &gpui::Keystroke) -> bool {
        matches!(&self.at, Some((t, Control::Check { .. })) if *t == self.tiles.focused) && row_key_run(ks).is_some()
    }

    fn key_down(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let ks = &e.keystroke;
        let m = ks.modifiers;
        // VEL-103: a pane's trace or navigator has the keys: its own came first; Esc it let through gives them back
        if self.held_has_keys(window, cx) {
            if ks.key == "escape" && !m.modified() {
                window.focus(&self.focus);
                cx.stop_propagation();
                cx.notify();
            }
            return;
        }
        // ↩ on a pane that's one trace or the navigator gives it the keys
        if ks.key == "enter"
            && !m.modified()
            && self.focus.is_focused(window)
            && let Some(h) = self.focused_whole(cx)
        {
            window.focus(&h);
            cx.stop_propagation();
            cx.notify();
            return;
        }
        let typing = self.typing(window, cx);
        // on a checklist's row, ⌘⌫ deletes it and ⌥⌘↑ ⌥⌘↓ move it (Swift's PaneChecklist on the Mac)
        if !typing
            && let Some((tile, Control::Check { block, item })) = self.at.clone()
            && self.row_key(tile, &block, &item, ks, cx)
        {
            cx.stop_propagation();
            cx.notify();
            return;
        }
        // a card's description box: ⌘↩ saves it (its Return is a new line: board_edit.rs)
        if m.platform && !(m.shift || m.control || m.alt || m.function) && ks.key == "enter" && self.board_body_save(window, cx) {
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if m.platform || m.control || m.alt || m.function {
            return; // the app's keys
        }
        // a board's own keys first (board_edit.rs)
        if self.board_key(e, window, cx) {
            cx.stop_propagation();
            cx.notify();
            return;
        }
        let typing = self.typing(window, cx) || self.board_typing(window, cx);
        let done = match ks.key.as_str() {
            "tab" => self.step(if m.shift { -1 } else { 1 }, window, cx),
            // ↩ on a checklist's row changes its text (Swift's: Space ticks it)
            "enter" if !typing && matches!(self.at, Some((_, Control::Check { .. }))) => match self.at.clone() {
                Some((t, Control::Check { block, item })) => {
                    self.press(t, Control::Edit { block, item }, Some(window), cx);
                    true
                }
                _ => false,
            },
            "space" | "enter" if !typing => match self.at.clone() {
                Some((t, c)) => {
                    self.press(t, c, Some(window), cx);
                    true
                }
                None => false,
            },
            "up" | "down" if !typing => self.arrow(if ks.key == "up" { -1 } else { 1 }),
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

impl PanesView {
    /// The keys that work here now, for the window's hints bar (MB-1254).
    pub fn key_hints<'k>(&self, keys: &'k next_actions::Keys, window: &Window, cx: &App) -> Hints<'k> {
        if let Some(c) = &self.call {
            return c.read(cx).key_hints(keys);
        }
        if let Some(h) = self.held_hints(keys, window, cx) {
            return h.key(&["escape"], "Back to the pane");
        }
        let h = Hints::new(self.title(), keys);
        if self.focused_whole(cx).is_some() {
            return h.key(&["enter"], "Into the trace");
        }
        let tile = self.tiles.focused;
        if self.board_pane(tile).is_some() {
            return self.board_hints(h, tile, window, cx);
        }
        if self.typing(window, cx) {
            return h.key(&["enter"], "Done").key(&["tab"], "Next").key(&["escape"], "Stop typing");
        }
        let any = self.seen.get(&tile).is_some_and(|s| s.borrow().iter().any(|s| !s.disabled && s.control.is_some()));
        let screen = self.videos.borrow().values().any(|v| v.read(cx).switch_state().is_some_and(|(_, _, can)| can));
        let h = h.when(screen, |h| h.act(&["screen.control"], "Control the screen"));
        let on = self.at.as_ref().filter(|(t, _)| *t == tile).map(|(_, c)| c);
        match on {
            None => h,
            Some(Control::Check { .. }) => h
                .key(&["down", "up"], "Move")
                .key(&["space"], "Tick")
                .key(&["enter"], "Edit")
                .key(&["opt+cmd+down", "opt+cmd+up"], "Reorder")
                .key_said(&["cmd+delete"], "Delete"),
            Some(Control::Menu { .. }) => h.picker("Choose"),
            Some(Control::Field { .. }) => h.key(&["right", "left"], "Change"),
            Some(Control::Row { .. }) => h.key(&["enter"], "Open"),
            Some(Control::Tab { .. }) => h.key(&["enter"], "Show"),
            Some(Control::Confirm { yes, .. }) => if *yes { h.key_said(&["enter"], "Go ahead") } else { h.key(&["enter"], "Cancel") },
            Some(Control::Submit { .. }) => h.key_said(&["enter"], "Send"),
            Some(Control::Button { .. } | Control::Credential { .. } | Control::Add { .. } | Control::Edit { .. } | Control::More { .. }) => h.key_said(&["enter"], "Press"),
        }
        .when(any, |h| h.key(&["tab"], "Next control"))
        .when(on.is_some(), |h| h.key(&["escape"], "Let go"))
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

/// the row a row's control is on (or its menu's item, or its box)
fn row_item(c: &Control) -> Option<&str> {
    match c {
        Control::Row { item, .. } | Control::Check { item, .. } | Control::Edit { item, .. } | Control::Menu { item, .. } => Some(item),
        _ => None,
    }
}

/// what ⌘⌫ and ⌥⌘↑ ⌥⌘↓ do on a checklist's row (Swift's PaneChecklist on the Mac): its menu's `run`
fn row_key_run(ks: &gpui::Keystroke) -> Option<&'static str> {
    let m = ks.modifiers;
    if !m.platform || m.shift || m.control || m.function {
        return None;
    }
    match (ks.key.as_str(), m.alt) {
        ("backspace" | "delete", false) => Some("delete"),
        ("up", true) => Some("up"),
        ("down", true) => Some("down"),
        _ => None,
    }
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
        if std::mem::take(&mut self.keys_back) {
            window.focus(&self.focus);
        }
        self.board_focus(window);
        self.held_frame(cx);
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
        self.tick_native(cx);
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
        // VEL-103: a pane's trace or navigator has the keys: its own answer, at its place (traces.rs)
        if let Some(n) = self.held_focus(window, cx) {
            return Some(n);
        }
        // on a control (a box of its own has the keys while it's typed in): that control's node
        if self.focus.contains_focused(window, cx) {
            if let Some(n) = self.board_at_node().or_else(|| self.at_node()) {
                return Some(NodeId(n));
            }
        }
        self.focus.is_focused(window).then_some(NodeId(A_TILE0 + place(self.tiles.focused) * 10 + T_TILE))
    }

    fn focus_handles(&self, cx: &App) -> Vec<(NodeId, FocusHandle)> {
        // VEL-103: the held trace views' filters and searches
        self.held_handles(cx)
    }

    fn fragment(&self, cx: &App) -> Fragment {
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
            // dd-panes (VEL-103): a screen pane's Control (Swift's `pane-control`: Control, or Controlling mac-m4; on or off)
            let control = match &t.content {
                Content::Extension(p) => self.videos.borrow().get(&tiles::pane_key(p)).and_then(|v| {
                    let v = v.read(cx);
                    v.switch_state().map(|(on, _, live)| (on, live, v.machine().to_string()))
                }),
                _ => None,
            };
            if let Some((on, live, machine)) = control {
                let machine = if machine.is_empty() { "the Mac".to_string() } else { machine };
                let label = if on { format!("Controlling {machine}") } else { "Control".to_string() };
                if put(&mut nodes, base + T_CONTROL, Role::Button, label, live || on).is_some() {
                    if let Some((_, n)) = nodes.last_mut() {
                        n.set_author_id("pane-control".to_string());
                        n.set_value(if on { "on" } else { "off" });
                        if !(live || on) {
                            n.set_disabled();
                        }
                    }
                    kids.push(NodeId(base + T_CONTROL));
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
                    if let Some(on) = sn.selected {
                        node.set_selected(on);
                    }
                    if sn.disabled {
                        node.set_disabled();
                    } else if sn.control.is_some() {
                        node.add_action(A11yAction::Click);
                    }
                    if sn.menu {
                        node.add_action(A11yAction::ShowContextMenu);
                    }
                    node.set_bounds(arect(*b));
                    nodes.push((NodeId(id), node));
                    kids.push(NodeId(id));
                }
            } else {
                // a board's cards and controls, each a node of its own (board_edit.rs)
                for (n, node) in self.board_nodes(t.id, &rects) {
                    kids.push(n);
                    nodes.push((n, node));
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
                // VEL-103: its trace views drawn now, each its own nodes at its place (traces.rs)
                for f in self.held_nodes(&tile_ident, cx) {
                    kids.push(f.root);
                    nodes.extend(f.nodes);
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
        // VEL-103: a node of a pane's trace or navigator: that view's (traces.rs)
        if let Some(done) = self.held_act(req, cx) {
            return done;
        }
        let id = req.target_node.0;
        if req.action == A11yAction::ShowContextMenu && (A_CARD0..A_BLOCK0).contains(&id) {
            // a row's menu (a checklist's, a list row's that offers swipe actions), beside it
            let (s, n) = ((id - A_CARD0) / 100, ((id - A_CARD0) % 100) as usize);
            let Some(tile) = self.tile_with_place(s) else { return false };
            let c = self.seen.get(&tile).and_then(|v| v.borrow().get(n).filter(|x| x.menu).and_then(|x| x.control.clone()));
            let Some(c) = c else { return false };
            let at = self.rects.borrow().get(&id).map(|b| gpui::point(b.origin.x + px(60.), b.origin.y + b.size.height / 2.)).unwrap_or_default();
            self.open_menu(tile, c, at, cx);
            return true;
        }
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
            // a board's control (board_edit.rs)
            if let Some(done) = self.board_act(tile, n, cx) {
                return done;
            }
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
                // dd-panes (VEL-103): the Control switch, as a click on it
                T_CONTROL => {
                    let Some(v) = self.focused_video() else { return false };
                    if v.read(cx).switch_state().is_none() {
                        return false;
                    }
                    v.update(cx, |v, cx| v.toggle_control(None, cx));
                }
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
        fn place(&mut self, pane: &str, _: PaneFormat, _: gpui::Bounds<gpui::Pixels>, _: (f32, bool), visible: bool, _: &Window) {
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

    /// VEL-103: a screen pane beside another keeps to its share of the panel, though its picture (16:9 at the tile's
    /// height) is wider than that; in a tile under 360 pt its Control switch sits over the picture, not in a strip it
    /// would run off. aba773c83's stills had the second tile the panel's whole width, the switch and hint cut.
    #[gpui::test]
    fn a_screen_pane_beside_another_keeps_to_its_share_and_a_narrow_ones_switch_sits_over_its_picture(cx: &mut TestAppContext) {
        control::force(Some(true));
        cx.update(|cx| next_theme::install(cx, "night"));
        let fixture = Rc::new(RefCell::new(next_board::FixtureBoard::new()));
        fixture.borrow_mut().screen.shown = true;
        let board: next_board::SharedBoard = fixture.clone();
        let (v, cx) = cx.add_window_view(|_, cx| PanesView::new(board, cx));
        let screen = v.update(cx, |v, cx| {
            let n = v.available.iter().position(|p| p.id.as_deref() == Some(next_board::pane_control::FIXTURE_SCREEN)).expect("the screen pane");
            v.open_nth(n, cx).expect("opened")
        });
        assert_eq!(v.read_with(cx, |v, _| v.tiles.count()), 2, "beside the first");
        let base = A_TILE0 + place(screen) * 10;
        for (width, in_strip) in [(1200., true), (400., false), (1200., true)] {
            // the window itself at that width: after cx.draw a test window draws again at its own size (the test
            // display's 1920 × 1080), so a draw of the view at another width is gone before its rects are read
            cx.simulate_resize(size(px(width), px(800.)));
            cx.executor().advance_clock(Duration::from_millis(100));
            cx.run_until_parked();
            for _ in 0..2 {
                // become narrow, or no longer: its strip draws again on the next frame
                cx.update(|window, cx| window.draw(cx).clear());
            }
            let (tile, switch) = v.read_with(cx, |v, _| {
                let r = v.rects.borrow();
                (r.get(&(base + T_TILE)).copied().expect("the tile drawn"), r.get(&(base + T_CONTROL)).copied().expect("its switch drawn"))
            });
            assert!(f32::from(tile.right()) <= width, "{width}: the tile ends in the panel: {tile:?}");
            assert!(f32::from(tile.size.width) < width / 2., "{width}: no more than its share: {tile:?}");
            assert!(switch.right() <= tile.right(), "{width}: the switch is in its tile: {switch:?} {tile:?}");
            let strip = switch.origin.y < tile.origin.y + px(Parts::PANEL_STRIP);
            assert_eq!(strip, in_strip, "{width}: in the strip, or over the picture: {switch:?} {tile:?}");
        }
        control::force(None);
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
        selected: Option<bool>,
        menu: bool,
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
                    selected: n.is_selected(),
                    menu: n.supports_action(A11yAction::ShowContextMenu),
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

    /// VEL-151: one click in a pane's field puts the caret there. The tile takes the keys on the way down, so the field's
    /// own click keeps them; the tile used to take them back after it, and no click ever reached the field.
    #[gpui::test]
    fn one_click_in_a_forms_note_puts_the_typing_there(cx: &mut TestAppContext) {
        let (v, _fx, cx) = release(cx);
        // tall enough that the form's Note, low in Release 18, is on screen to click
        cx.simulate_resize(size(px(1200.), px(2400.)));
        cx.update(|window, cx| window.draw(cx).clear());
        let note = v
            .read_with(cx, |v, _| v.texts.values().flat_map(|m| m.iter()).find(|((b, f), _)| b == "form" && f == "note").map(|(_, (e, _))| e.clone()))
            .expect("the note's box");
        let spot = cx.update(|_, cx| note.read(cx).bounds()).expect("the note's box drawn").center();
        cx.simulate_click(spot, gpui::Modifiers::none());
        assert!(cx.update(|window, cx| note.focus_handle(cx).is_focused(window)), "one click: the note's box has the keys");
        assert_eq!(at(&v, cx), Some(Control::Field { block: "form".into(), field: "note".into() }), "and the tile's pick is the note");
        cx.simulate_input("ship it");
        assert_eq!(ctl(&ctls(&v, cx), "Note").value.as_deref(), Some("ship it"), "what's typed goes in at once");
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
        for _ in 0..16 {
            cx.simulate_keystrokes("tab");
            stops.push(at(&v, cx).unwrap());
        }
        assert!(stops.iter().all(|c| c.block() != "token"), "{stops:?}");
        let distinct: HashSet<_> = stops[..11].iter().cloned().collect();
        assert_eq!(distinct.len(), 11, "2 rows and the add field, 2 tabs, 2 buttons, 3 fields and Save: {stops:?}");
        assert_eq!(stops[0], stops[11], "then round to the first again");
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
            ("Add a step", "pane-add-todo"),
            ("Notes", "pane-tab-tabs-notes"),
            ("Raw", "pane-tab-tabs-raw"),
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
    fn a_click_in_a_tiles_page_focuses_it_and_tells_its_panel(cx: &mut TestAppContext) {
        let (v, _fx, cx) = release(cx);
        let heard = Rc::new(RefCell::new(Vec::<PanesEvent>::new()));
        let h = heard.clone();
        cx.update(|_, cx| cx.subscribe(&v, move |_, e: &PanesEvent, _| h.borrow_mut().push(e.clone())).detach());
        v.update(cx, |v, cx| {
            let t = v.tiles.focused;
            v.slot_took_focus(t, cx);
        });
        cx.run_until_parked();
        // EXT-223: the window's panel takes the focus too (panels.rs), as a click anywhere else in it does
        assert_eq!(*heard.borrow(), vec![PanesEvent::Clicked]);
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

    // ---- what tables, lists and tabs take, and a checklist's edits (VEL-103)

    /// Triage (a table whose rows tap, a list whose rows tap and offer swipe actions, one with more at its end) alone
    /// and zoomed, as `release`; drawn once, so the list's end has been seen.
    fn triage(cx: &mut TestAppContext) -> (Entity<PanesView>, Rc<RefCell<next_board::FixtureBoard>>, &mut gpui::VisualTestContext) {
        cx.update(|cx| {
            next_theme::install(cx, "night");
            next_ui::text_input::bind_keys(cx);
        });
        let fx = Rc::new(RefCell::new(next_board::FixtureBoard::new()));
        fx.borrow_mut().pane_delay = Duration::from_secs(3600);
        let board: SharedBoard = fx.clone();
        let (v, cx) = cx.add_window_view(|_, cx| PanesView::new(board, cx));
        let n = v.read_with(cx, |v, _| v.available.iter().position(|p| p.id.as_deref() == Some("pane_7")).expect("Triage is in the fixture"));
        v.update(cx, |v, cx| {
            v.tiles.close(None);
            v.open_nth(n, cx);
            v.run("panels.zoom", cx);
        });
        draw(&v, cx);
        cx.run_until_parked();
        cx.update(|window, cx| window.focus(&v.focus_handle(cx)));
        (v, fx, cx)
    }

    /// what went to the extension, the list's own asks for more left out
    fn sent_but_more(fx: &Rc<RefCell<next_board::FixtureBoard>>) -> Vec<PaneInput> {
        fx.borrow().pane_inputs.iter().map(|(_, i)| i.clone()).filter(|i| !matches!(i, PaneInput::ScrollEnd { .. })).collect()
    }

    /// a screen reader's action on a control's node
    fn act_on(v: &Entity<PanesView>, c: &Control, action: A11yAction, cx: &mut gpui::VisualTestContext) -> bool {
        draw(v, cx);
        let id = v.read_with(cx, |v, _| {
            let t = v.tiles.focused;
            let n = v.seen[&t].borrow().iter().position(|s| s.control.as_ref() == Some(c)).unwrap_or_else(|| panic!("no node for {c:?}"));
            A_CARD0 + place(t) * 100 + n as u64
        });
        let req = accesskit::ActionRequest { action, target_node: NodeId(id), target_tree: accesskit::TreeId::ROOT, data: None };
        v.update(cx, |v, cx| v.act(&req, cx))
    }

    /// Release 18's checklist rows as shown, in order
    fn steps(v: &Entity<PanesView>, cx: &mut gpui::VisualTestContext) -> Vec<String> {
        ctls(v, cx).into_iter().filter(|c| c.ident.starts_with("pane-check-todo-")).map(|c| c.label).collect()
    }

    fn row(block: &str, item: &str) -> Control {
        Control::Row { block: block.into(), item: item.into() }
    }

    fn check(item: &str) -> Control {
        Control::Check { block: "todo".into(), item: item.into() }
    }

    #[gpui::test]
    fn a_tables_row_taps_with_its_id_from_the_keys_or_a_screen_reader(cx: &mut TestAppContext) {
        let (v, fx, cx) = triage(cx);
        let all = ctls(&v, cx);
        let mb41 = ctl(&all, "MB-41 Slow sync, vel23");
        assert_eq!((mb41.role, mb41.clicks, mb41.ident.as_str()), (Role::Button, true, "pane-row-queue-mb41"), "a row is a button, its cells its words");
        tab_to(&v, row("queue", "mb40"), cx);
        cx.simulate_keystrokes("enter");
        assert_eq!(sent_but_more(&fx), vec![PaneInput::Tap { block: "queue".into(), value: "mb40".into() }], "its id, from data.row_ids");
        answer(&fx, cx);
        assert!(act_on(&v, &row("queue", "mb41"), A11yAction::Click, cx));
        assert_eq!(sent_but_more(&fx)[1], PaneInput::Tap { block: "queue".into(), value: "mb41".into() });
    }

    #[gpui::test]
    fn a_lists_row_taps_and_one_with_a_link_opens_that_instead(cx: &mut TestAppContext) {
        let (v, fx, cx) = triage(cx);
        let all = ctls(&v, cx);
        let m1 = ctl(&all, "Review the release notes. from velocity");
        assert_eq!((m1.role, m1.ident.as_str()), (Role::Button, "pane-row-inbox-m1"));
        assert_eq!(ctl(&all, "Read the plan").role, Role::Button, "a row with a link opens it");
        assert!(!all.iter().any(|c| c.label == "Last week's notes"), "a row that does nothing isn't a control");
        tab_to(&v, row("inbox", "m1"), cx);
        cx.simulate_keystrokes("space");
        assert_eq!(sent_but_more(&fx), vec![PaneInput::Tap { block: "inbox".into(), value: "m1".into() }]);
        cx.simulate_keystrokes("space");
        assert_eq!(sent_but_more(&fx).len(), 1, "not sent again while it's out");
        answer(&fx, cx);
        let heard = Rc::new(RefCell::new(Vec::<PanesEvent>::new()));
        let h = heard.clone();
        cx.update(|_, cx| cx.subscribe(&v, move |_, e: &PanesEvent, _| h.borrow_mut().push(e.clone())).detach());
        tab_to(&v, row("inbox", "m2"), cx);
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        assert_eq!(sent_but_more(&fx).len(), 1, "its link opens; nothing goes to the extension");
        // VEL-103: up to the window, which opens it as a post's link (it went nowhere before)
        assert_eq!(*heard.borrow(), vec![PanesEvent::Post(PostEvent::Open("https://example.com/plan".into()))]);
    }

    #[gpui::test]
    fn a_list_rows_menu_offers_its_swipe_actions_and_one_goes_as_swipe(cx: &mut TestAppContext) {
        let (v, fx, cx) = triage(cx);
        let all = ctls(&v, cx);
        assert!(ctl(&all, "Review the release notes. from velocity").menu, "VoiceOver can show its menu");
        assert!(!ctl(&all, "Read the plan").menu, "a row offering nothing has none");
        assert!(act_on(&v, &row("inbox", "m1"), A11yAction::ShowContextMenu, cx));
        let all = ctls(&v, cx);
        let (done, archive) = (ctl(&all, "Done"), ctl(&all, "Archive"));
        assert_eq!((done.role, done.ident.as_str()), (Role::MenuItem, "pane-menu-inbox-m1-done"));
        assert_eq!(archive.ident, "pane-menu-inbox-m1-archive");
        assert_eq!(at(&v, cx), Some(Control::Menu { block: "inbox".into(), item: "m1".into(), run: "done".into() }), "the keys on its first");
        cx.simulate_keystrokes("down enter");
        assert_eq!(sent_but_more(&fx), vec![PaneInput::Swipe { block: "inbox".into(), item: "m1".into(), action: "archive".into() }]);
        assert!(!ctls(&v, cx).iter().any(|c| c.role == Role::MenuItem), "the menu closes");
        assert_eq!(at(&v, cx), Some(row("inbox", "m1")), "the keys back on the row");
        // Esc closes it, nothing sent
        answer(&fx, cx);
        assert!(act_on(&v, &row("inbox", "m1"), A11yAction::ShowContextMenu, cx));
        cx.simulate_keystrokes("escape");
        assert!(!ctls(&v, cx).iter().any(|c| c.role == Role::MenuItem));
        assert_eq!(sent_but_more(&fx).len(), 1);
    }

    #[gpui::test]
    fn a_list_with_more_asks_once_for_each_length_when_its_end_is_seen(cx: &mut TestAppContext) {
        let (v, fx, cx) = triage(cx);
        let asks = |fx: &Rc<RefCell<next_board::FixtureBoard>>| fx.borrow().pane_inputs.iter().filter(|(_, i)| matches!(i, PaneInput::ScrollEnd { .. })).cloned().collect::<Vec<_>>();
        assert_eq!(asks(&fx), vec![("pane_7".to_string(), PaneInput::ScrollEnd { block: "older".into() })], "asked once its end was drawn in sight");
        let loader = ctl(&ctls(&v, cx), "Loading more");
        assert_eq!((loader.role, loader.ident.as_str(), loader.clicks), (Role::ProgressIndicator, "pane-more-older", false), "Swift's loader: not a control");
        answer(&fx, cx);
        for _ in 0..3 {
            draw(&v, cx);
            cx.run_until_parked();
        }
        assert_eq!(asks(&fx).len(), 1, "not again while the list is as long as when it asked");
        assert!(!v.read_with(cx, |v, _| v.at.as_ref().is_some_and(|(_, c)| matches!(c, Control::More { .. }))), "the keys never go to it");
    }

    #[gpui::test]
    fn a_tab_shows_at_once_goes_as_select_and_a_refusal_puts_the_content_back(cx: &mut TestAppContext) {
        let (v, fx, cx) = release(cx);
        let all = ctls(&v, cx);
        let (notes, raw) = (ctl(&all, "Notes"), ctl(&all, "Raw"));
        assert_eq!((notes.role, notes.selected, notes.ident.as_str()), (Role::Tab, Some(true), "pane-tab-tabs-notes"), "`selected`'s in front");
        assert_eq!(raw.selected, Some(false));
        v.update(cx, |v, cx| v.press(v.tiles.focused, Control::Tab { block: "tabs".into(), tab: "notes".into() }, None, cx));
        assert!(fx.borrow().pane_inputs.is_empty(), "the one in front: nothing");
        // refused: shown at once, then the content's again, and why
        fx.borrow_mut().pane_refuse = Some("Raw is for admins.".into());
        tab_to(&v, Control::Tab { block: "tabs".into(), tab: "raw".into() }, cx);
        cx.simulate_keystrokes("space");
        assert_eq!(ctl(&ctls(&v, cx), "Raw").selected, Some(true), "in front before any answer");
        assert_eq!(fx.borrow().pane_inputs, vec![("pane_6".to_string(), PaneInput::Select { block: "tabs".into(), value: "raw".into() })]);
        answer(&fx, cx);
        let all = ctls(&v, cx);
        assert_eq!((ctl(&all, "Notes").selected, ctl(&all, "Raw").selected), (Some(true), Some(false)), "taken back: {all:?}");
        assert_eq!(ctl(&all, "⚠ Raw is for admins.").ident, "pane-refused-tabs", "said under the block, as Swift's");
        // taken: it stays in front while the block is as it was picked on
        fx.borrow_mut().pane_refuse = None;
        cx.simulate_keystrokes("enter");
        answer(&fx, cx);
        assert_eq!(ctl(&ctls(&v, cx), "Raw").selected, Some(true));
        assert_eq!(fx.borrow().pane_inputs.len(), 2);
    }

    #[gpui::test]
    fn a_checklists_field_adds_a_row_at_once_and_empties_for_the_next(cx: &mut TestAppContext) {
        let (v, fx, cx) = release(cx);
        let add = ctl(&ctls(&v, cx), "Add a step");
        assert_eq!((add.role, add.disabled), (Role::TextInput, false));
        tab_to(&v, Control::Add { block: "todo".into() }, cx);
        assert!(cx.update(|window, cx| v.read(cx).typing(window, cx)), "its box has the keys");
        cx.simulate_input("  Changelog  ");
        cx.simulate_keystrokes("enter");
        assert_eq!(fx.borrow().pane_inputs, vec![("pane_6".to_string(), PaneInput::Add { block: "todo".into(), text: "Changelog".into(), after: None })], "trimmed");
        assert_eq!(steps(&v, cx), ["Release notes", "Screenshots", "Changelog"], "shown at once, after the last open row");
        assert_eq!(ctl(&ctls(&v, cx), "Add a step").value.as_deref(), Some(""), "the field empties for the next");
        answer(&fx, cx);
        let all = ctls(&v, cx);
        assert_eq!(ctl(&all, "Changelog").ident, "pane-check-todo-added-1", "the extension's row now");
        // at most 500 characters
        cx.simulate_input(&"x".repeat(600));
        cx.simulate_keystrokes("enter");
        let PaneInput::Add { text, .. } = &fx.borrow().pane_inputs[1].1 else { panic!("an add") };
        assert_eq!(text.chars().count(), 500);
        // nothing typed: nothing
        cx.simulate_keystrokes("enter");
        assert_eq!(fx.borrow().pane_inputs.len(), 2);
    }

    #[gpui::test]
    fn return_on_a_row_changes_its_text_in_a_box_and_esc_leaves_it_as_it_was(cx: &mut TestAppContext) {
        let (v, fx, cx) = release(cx);
        tab_to(&v, check("s"), cx);
        cx.simulate_keystrokes("enter");
        let edit = Control::Edit { block: "todo".into(), item: "s".into() };
        assert_eq!(at(&v, cx), Some(edit.clone()));
        assert!(cx.update(|window, cx| v.read(cx).typing(window, cx)), "its box has the keys");
        let boxed = ctls(&v, cx).into_iter().find(|c| c.ident == "pane-edit-todo-s").expect("its box");
        assert_eq!((boxed.role, boxed.value.as_deref()), (Role::TextInput, Some("Screenshots")), "starting from its text");
        assert!(fx.borrow().pane_inputs.is_empty(), "↩ didn't tick it");
        cx.simulate_input(" for iPad");
        cx.simulate_keystrokes("enter");
        assert_eq!(fx.borrow().pane_inputs, vec![("pane_6".to_string(), PaneInput::EditText { block: "todo".into(), item: "s".into(), text: "Screenshots for iPad".into() })]);
        assert_eq!(steps(&v, cx), ["Release notes", "Screenshots for iPad"], "shown at once");
        assert_eq!(at(&v, cx), Some(check("s")), "the keys back on the row");
        assert!(!cx.update(|window, cx| v.read(cx).typing(window, cx)));
        answer(&fx, cx);
        // a click on its words does what ↩ does; Esc leaves it, nothing sent
        v.update(cx, |v, cx| v.press(v.tiles.focused, edit.clone(), None, cx));
        let focus = v.read_with(cx, |v, cx| v.text_box("pane_6", "todo", inputs::EDIT_BOX).unwrap().read(cx).focus_handle(cx));
        cx.update(|window, _| window.focus(&focus));
        cx.simulate_input(" and Mac");
        cx.simulate_keystrokes("escape");
        assert_eq!(fx.borrow().pane_inputs.len(), 1, "Esc sends nothing");
        assert!(!ctls(&v, cx).iter().any(|c| c.ident.starts_with("pane-edit-")), "its box goes");
        assert_eq!(steps(&v, cx), ["Release notes", "Screenshots for iPad"]);
        // as it was: nothing sent either (its box drawn before the second ↩ reaches it)
        cx.simulate_keystrokes("enter");
        assert!(ctls(&v, cx).iter().any(|c| c.ident == "pane-edit-todo-s"));
        cx.simulate_keystrokes("enter");
        assert_eq!(fx.borrow().pane_inputs.len(), 1, "unchanged text isn't sent");
        assert_eq!(at(&v, cx), Some(check("s")));
    }

    #[gpui::test]
    fn cmd_backspace_deletes_a_row_at_once_a_refusal_brings_it_back_and_the_keys_go_on(cx: &mut TestAppContext) {
        let (v, fx, cx) = release(cx);
        fx.borrow_mut().pane_refuse = Some("Steps are kept.".into());
        tab_to(&v, check("n"), cx);
        cx.simulate_keystrokes("cmd-backspace");
        assert_eq!(fx.borrow().pane_inputs, vec![("pane_6".to_string(), PaneInput::Delete { block: "todo".into(), item: "n".into() })]);
        assert_eq!(steps(&v, cx), ["Screenshots"], "gone at once");
        assert_eq!(at(&v, cx), Some(check("s")), "the keys on the row after it");
        answer(&fx, cx);
        let all = ctls(&v, cx);
        assert_eq!(steps(&v, cx), ["Release notes", "Screenshots"], "back");
        assert_eq!(ctl(&all, "⚠ Steps are kept.").ident, "pane-refused-todo");
        fx.borrow_mut().pane_refuse = None;
        cx.simulate_keystrokes("cmd-backspace");
        answer(&fx, cx);
        assert_eq!(steps(&v, cx), ["Release notes"]);
        assert_eq!(at(&v, cx), Some(check("n")), "none after it: the one before");
    }

    #[gpui::test]
    fn a_row_moves_a_place_with_opt_cmd_arrows_its_menu_or_a_drag(cx: &mut TestAppContext) {
        let (v, fx, cx) = release(cx);
        let moved = |item: &str, before: Option<&str>, after: Option<&str>| PaneInput::Reorder {
            block: "todo".into(),
            item: item.into(),
            before: before.map(str::to_string),
            after: after.map(str::to_string),
        };
        tab_to(&v, check("n"), cx);
        cx.simulate_keystrokes("alt-cmd-down");
        assert_eq!(fx.borrow().pane_inputs, vec![("pane_6".to_string(), moved("n", None, Some("s")))], "just after the one below");
        assert_eq!(steps(&v, cx), ["Screenshots", "Release notes"], "at once");
        assert_eq!(at(&v, cx), Some(check("n")), "the keys stay on it");
        cx.simulate_keystrokes("alt-cmd-up");
        assert_eq!(fx.borrow().pane_inputs.len(), 1, "one at a time: the first is still out");
        answer(&fx, cx);
        // its menu: Swift's, Move down greyed at the end
        assert!(ctl(&ctls(&v, cx), "Release notes").menu);
        assert!(act_on(&v, &check("n"), A11yAction::ShowContextMenu, cx));
        let all = ctls(&v, cx);
        let menu: Vec<(String, bool)> = all.iter().filter(|c| c.role == Role::MenuItem).map(|c| (c.label.clone(), c.disabled)).collect();
        let want: Vec<(String, bool)> = [("Not done", false), ("Edit", false), ("Move up", false), ("Move down", true), ("Delete", false)].iter().map(|(w, d)| (w.to_string(), *d)).collect();
        assert_eq!(menu, want);
        assert!(act_on(&v, &Control::Menu { block: "todo".into(), item: "n".into(), run: "up".into() }, A11yAction::Click, cx));
        assert_eq!(fx.borrow().pane_inputs[1].1, moved("n", Some("s"), None), "just before the one above");
        answer(&fx, cx);
        assert_eq!(steps(&v, cx), ["Release notes", "Screenshots"]);
        // dragged onto another: just before it (Swift's drop)
        v.update(cx, |v, cx| v.drop_row(v.tiles.focused, "todo", "s", "n", cx));
        assert_eq!(fx.borrow().pane_inputs[2].1, moved("s", Some("n"), None));
        assert_eq!(steps(&v, cx), ["Screenshots", "Release notes"]);
        v.update(cx, |v, cx| v.drop_row(v.tiles.focused, "todo", "s", "s", cx));
        assert_eq!(fx.borrow().pane_inputs.len(), 3, "onto itself: nothing");
    }

    #[test]
    fn a_checklists_rows_change_as_swifts_applying_does() {
        let item = |id: &str, done: bool| pb::input::checklist::Item { id: id.into(), text: id.into(), done, ..Default::default() };
        let ids = |v: &[pb::input::checklist::Item]| v.iter().map(|i| i.id.clone()).collect::<Vec<_>>();
        let rows = vec![item("a", false), item("b", false), item("c", true)];
        let add = |after: Option<&str>| PaneInput::Add { block: "t".into(), text: "new".into(), after: after.map(str::to_string) };
        assert_eq!(ids(&inputs::applying(&rows, &add(None))), ["a", "b", "new:new", "c"], "after the last open row");
        assert_eq!(ids(&inputs::applying(&rows, &add(Some("a")))), ["a", "new:new", "b", "c"]);
        let edit = PaneInput::EditText { block: "t".into(), item: "b".into(), text: "B".into() };
        assert_eq!(inputs::applying(&rows, &edit)[1].text, "B");
        assert_eq!(inputs::step_row("t", &rows, "a", -1), None, "not past the top");
        assert_eq!(ids(&inputs::applying(&rows, &inputs::step_row("t", &rows, "a", 1).unwrap())), ["b", "a", "c"]);
        assert_eq!(ids(&inputs::applying(&rows, &PaneInput::Delete { block: "t".into(), item: "zz".into() })), ["a", "b", "c"], "a row that isn't there");
        assert_eq!(inputs::row_text("   "), None);
        assert_eq!(inputs::row_text(&"é".repeat(501)).map(|t| t.chars().count()), Some(500));
    }

    fn lone(spec: serde_json::Value, cx: &mut TestAppContext) -> (Entity<PanesView>, Rc<RefCell<next_board::FixtureBoard>>, &mut gpui::VisualTestContext) {
        cx.update(|cx| next_theme::install(cx, "night"));
        let fx = Rc::new(RefCell::new(next_board::FixtureBoard::new()));
        let board: SharedBoard = fx.clone();
        let spec = spec.as_object().cloned().unwrap();
        let (v, cx) = cx.add_window_view(move |_, cx| PanesView::one(board, spec, cx));
        (v, fx, cx)
    }

    /// VEL-103: Trace's navigator pane fills its panel with the pane's list; a picked trace opens Trace's `trace` pane for
    /// its thread, whose trace shows on the right; a span's card there asks that pane for its words, "Older traces" asks
    /// the navigator's pane; and both views are in the panes' tree, at their places.
    #[gpui::test]
    fn trace_panes_are_the_navigator_and_its_picked_trace_and_ask_their_extension(cx: &mut TestAppContext) {
        let (v, fx, cx) = lone(serde_json::json!({"extension": "trace", "open": "traces", "target": {}}), cx);
        for _ in 0..3 {
            draw(&v, cx);
        }
        let nav = v
            .read_with(cx, |v, _| {
                v.held.borrow().values().find_map(|h| match &h.view {
                    traces::HeldView::Nav(n) => Some(n.clone()),
                    traces::HeldView::Trace(_) => None,
                })
            })
            .expect("the navigator fills the panel");
        nav.read_with(cx, |n, _| {
            assert!(n.is_pane());
            assert_eq!(n.listed().len(), 14, "the pane's list");
        });
        nav.update(cx, |n, cx| n.open_selected(false, cx));
        let asked = fx.borrow().panes_asked.last().cloned().expect("the picked trace's pane asked for");
        assert_eq!(serde_json::Value::Object(asked), serde_json::json!({"extension": "trace", "open": "trace", "target": {"channel": 28818}}));
        for _ in 0..2 {
            draw(&v, cx);
        }
        let trace = nav.read_with(cx, |n, _| n.trace().clone());
        trace.read_with(cx, |t, _| {
            assert_eq!(t.block(), Some("fall"), "the trace pane's trace, on the right");
            assert!(t.tree().is_some());
        });
        trace.update(cx, |t, cx| {
            t.right(cx);
            t.right(cx);
            t.enter(cx);
        });
        let span = trace.read_with(cx, |t, _| t.card().map(str::to_string)).expect("a span's card");
        let oldest = nav.read_with(cx, |n, _| n.oldest_end()).expect("ended traces listed");
        // drawn to its end, the list may have asked already; asked again for the same, it's once
        nav.update(cx, |n, cx| {
            n.older(cx);
        });
        cx.run_until_parked();
        let sent = fx.borrow().pane_inputs.clone();
        assert!(sent.contains(&("pane_102".to_string(), PaneInput::OpenSpan { block: "fall".into(), span })), "its words, of the trace's pane: {sent:?}");
        assert!(sent.contains(&("pane_101".to_string(), PaneInput::More { block: "traces".into(), before: traces::iso_ms(oldest) })), "{sent:?}");
        draw(&v, cx);
        let frag = v.read_with(cx, |v, cx| v.fragment(cx));
        let held: Vec<String> = frag.nodes.iter().filter(|(i, _)| i.0 >= traces::EMBED0).filter_map(|(_, n)| n.label().map(str::to_string)).collect();
        assert!(held.iter().any(|l| l == "Trace navigator"), "{held:?}");
        assert!(held.iter().any(|l| l.starts_with("Trace: ")), "the trace on its right: {held:?}");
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
        // never listed: it says so rather than "opening…" for good
        cx.executor().advance_clock(SLOW);
        cx.run_until_parked();
        v.read_with(cx, |v, _| assert_eq!(v.note().as_deref(), Some("not open yet")));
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
        fx.borrow_mut().open_refuse = Some("Writes go to the scratch channel only.".into());
        let board: SharedBoard = fx.clone();
        let spec = serde_json::json!({"extension": "screen", "open": "live"}).as_object().cloned().unwrap();
        let (v, cx) = cx.add_window_view(move |_, cx| PanesView::one(board, spec, cx));
        draw(&v, cx);
        v.read_with(cx, |v, _| {
            assert_eq!(v.note().as_deref(), Some("Writes go to the scratch channel only."));
            assert!(v.shown_pane().is_none());
        });
        assert!(fx.borrow().panes_asked.is_empty());
        // the board changes (a post arrives) and still lists no such pane: it isn't asked again
        fx.borrow_mut().set_status("ch_28818", vec![]);
        v.update(cx, |v, cx| v.prepare_inputs(cx));
        fx.borrow_mut().set_status("ch_28818", vec![]);
        v.update(cx, |v, cx| v.prepare_inputs(cx));
        assert_eq!(fx.borrow().open_tries, 1, "asked once, however often the board changes");
    }
}
