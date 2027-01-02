//! The extensions manager (VEL-189): a grid of the workspace's extensions and then the marketplace's, as cards,
//! and each one's page: what it is, the machines it's on with each one's version and state, its panes, its commands, what
//! it can do, and Install, Add, Update and Remove. What it says and does is iOS's (ios/MessageBoard/Marketplace/ExtensionsManager.swift).
//!
//! Wide, a rail of filters stands left of the grid (All, Installed, Needs you, Just added, then the kinds there are);
//! narrower, they're chips over it. A page opens over the grid; very wide, beside it. Nothing here is a pop-up: Remove,
//! and Install from a publisher Pointman hasn't verified, are asked on the page. Its lines are page.rs's and the drawing draw.rs's.
//!
//! Keys are keys.toml's `extensions.*`: h j k l and the arrows move in the grid and past its edge into the filters, ↩
//! opens a page, / searches, c takes the next kind and b all of them, i adds (m picks the machine), u updates, ⌫ or dd
//! removes. On a page j and k move through its buttons, ↩ presses one, h or Esc goes back. A letter typed in the grid
//! that none of these is goes nowhere: searching starts with /.
//!
//! All and the kinds show the marketplace after what's here, the search's words asked of the index once they settle; the
//! other filters are this workspace's alone. A card from there has `publisher/id` for an id until the workspace has it.
//!
//! Not here yet: a page's README and versions, accounts (EXT-178's form). Node ids 250_000 to 259_999.

mod draw;
pub mod page;
mod sharp;

use next_actions::hints::Hints;
use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{App, Context, Entity, EventEmitter, FocusHandle, Focusable, KeyDownEvent, ScrollHandle, Window, point, prelude::*, px};
use next_actions::{Keys, Outcome, Stroke};
use next_board::agents_writes::{Change, REMOVE_WHY, REMOVE_YES, remove_ask};
use next_board::extensions::{self as words, Step};
use next_board::marketplace::{self as mk, Answer, Card, Query};
use next_board::{Extension, ListLoad, Pane, SharedBoard};
use next_ui::a11y::{Fragment, Screen};
use next_ui::accesskit::{self, Action as A11yAction, ActionData, Node, NodeId, Role};
use next_ui::text_input::{Changed, MenuKey};
use next_ui::{LoadFailure, Rects, TextInput, arect};
use serde_json::{Map, Value};

pub use draw::monogram;
use page::{Button, Given, Line, Stop};

/// this screen's node ids: 250_000 to 259_999
pub const A_ROOT: u64 = 250_000;
pub const A_GRID: u64 = 250_001;
/// loading, why it couldn't load, nothing here, or nothing that matches
pub const A_STATE: u64 = 250_002;
pub const A_RETRY: u64 = 250_003;
pub const A_PAGE: u64 = 250_004;
/// the page's name, and what a change of it is doing
pub const A_NAME: u64 = 250_005;
pub const A_STEP: u64 = 250_006;
pub const A_BACK: u64 = 250_007;
/// Remove's question, its yes and no
pub const A_ASK: u64 = 250_008;
pub const A_YES: u64 = 250_009;
pub const A_NO: u64 = 250_010;
pub const A_FIELD: u64 = 250_011;
/// the header's Installed
pub const A_INSTALLED: u64 = 250_012;
/// the marketplace's line under the grid, and its button (Show More, Retry)
pub const A_MARKET: u64 = 250_013;
pub const A_MORE: u64 = 250_014;
/// a filter: + its place
pub const A_FILTER0: u64 = 250_020;
/// an extension's card: + its place (up to `CARDS`)
pub const A_CARD0: u64 = 250_100;
/// a page's line: + its place
pub const A_LINE0: u64 = 252_000;
/// a page's button: + its place among them
pub const A_BUTTON0: u64 = 254_000;
const A_END: u64 = 260_000;
const CARDS: usize = 800;
const LINES: usize = 1_000;

/// keys.toml's place for these keys
pub const PLACE: &str = "extensions";

/// The panel's widths, in points: the rail and three columns from `WIDE`; two from `TWO`; one under it. From `BESIDE`,
/// a page stands beside the grid.
pub const WIDE: f32 = 760.;
pub const TWO: f32 = 460.;
pub const BESIDE: f32 = 1_280.;

pub const LOADING: &str = "Loading\u{2026}";
pub const EMPTY_TITLE: &str = "No extensions yet";
pub const EMPTY_NOTE: &str = "What this workspace adds shows here: commands and tools for agents, panes, MCP servers.";
pub const NONE_TITLE: &str = "Nothing here";
pub const SEARCH: &str = "Search extensions";
pub const SEARCHING: &str = "Searching the marketplace\u{2026}";
pub const MORE: &str = "Show More";
/// how long the search's words settle before the index is asked
const SETTLE: Duration = Duration::from_millis(300);

/// What the manager asks of the window it's in.
#[derive(Clone, Debug, PartialEq)]
pub enum ManagerEvent {
    /// a pane in a panel of its own
    OpenPane(Map<String, Value>),
    /// an MCP server made here: its form is in Settings › Agents & Extensions
    OpenSettings,
    /// something to say in the window's status line
    Notice(String),
    /// the keys go back to the sidebar
    Left,
}

/// Which of them the grid shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Filter {
    #[default]
    All,
    Installed,
    NeedsYou,
    JustAdded,
    /// a kind, by its place in next_board's KINDS
    Kind(usize),
}

impl Filter {
    pub fn words(self) -> &'static str {
        match self {
            Filter::All => "All",
            Filter::Installed => "Installed",
            Filter::NeedsYou => "Needs you",
            Filter::JustAdded => "Just added",
            Filter::Kind(i) => words::KINDS[i].1,
        }
    }

    fn icon(self) -> &'static str {
        match self {
            Filter::All => "square.grid.2x2",
            Filter::Installed => "checkmark.circle",
            Filter::NeedsYou => "hand.point.up.left",
            Filter::JustAdded => "calendar",
            Filter::Kind(i) => match words::KINDS[i].0 {
                "pane" => "square.on.square",
                "mcp" => "point.3.connected.trianglepath.dotted",
                "behavior" => "text.book.closed",
                "configuration" => "slider.horizontal.3",
                "harness" => "apple.terminal",
                "commands" => "command",
                "video" => "play.rectangle",
                "board" => "rectangle.split.3x1",
                "links" => "link",
                _ => "person.crop.circle",
            },
        }
    }

    fn takes(self, e: &Extension, now: i64) -> bool {
        match self {
            Filter::All => true,
            Filter::Installed => words::installed(e),
            Filter::NeedsYou => words::installed(e) && words::problem(e).is_some(),
            Filter::JustAdded => words::added_at(e).is_some_and(|t| now - t < words::JUST_ADDED),
            Filter::Kind(i) => words::is_kind(e, words::KINDS[i].0),
        }
    }
}

/// Where the keys are.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Zone {
    #[default]
    Grid,
    Filters,
    Page,
}

/// What it shows, read from the board (`reload`).
#[derive(Clone, Debug, Default)]
pub struct Shown {
    /// what needs you first, then what's ready, then what's not added
    pub all: Vec<Extension>,
    /// the online machines, by name
    pub online: Vec<String>,
    /// this Mac's machine, where its node says
    pub here: Option<String>,
    pub panes: Vec<Pane>,
    /// you're the workspace's owner or an admin
    pub edits: bool,
    /// why the last read failed, and whether core couldn't be reached
    pub failed: Option<(String, bool)>,
    pub loading: bool,
}

impl Shown {
    fn read(board: &SharedBoard) -> Shown {
        let b = board.borrow();
        let load = b.extensions_load();
        Shown {
            all: words::ordered(&b.extensions()),
            online: words::online(&b.nodes()),
            here: b.this_machine(),
            panes: b.panes(),
            edits: b.owns_workspace() == Some(true),
            loading: load == ListLoad::Loading,
            failed: match load {
                ListLoad::Failed { why, offline } => Some((why, offline)),
                _ => None,
            },
        }
    }

    fn get(&self, id: &str) -> Option<&Extension> {
        self.all.iter().find(|e| e.id == id)
    }
}

pub struct ManagerView {
    board: SharedBoard,
    pub shown: Shown,
    pub filter: Filter,
    /// the card the keys are on
    pub at: Option<String>,
    pub zone: Zone,
    /// the page's button the keys are on, by its place
    pub button: usize,
    /// Remove, asked on the page: from every machine (None), or these
    pub asking: Option<Option<Vec<String>>>,
    /// Install's warning, asked on the page: onto every machine (None), or these
    pub warning: Option<Option<Vec<String>>>,
    /// the page's button whose menu is open (Stop::Menu)
    pub menu: Option<usize>,
    /// what the marketplace answered for `query`, and each of its cards as the grid takes one
    pub market: Answer,
    found: Vec<(Card, Extension)>,
    pub query: Query,
    /// the kinds the marketplace has
    kinds: Vec<usize>,
    /// how many times the search's words changed
    typed: usize,
    /// where Add puts it: every machine, or this one
    pub target: Option<String>,
    pub field: Entity<TextInput>,
    keys: Keys,
    focus: FocusHandle,
    rects: Rects,
    grid_scroll: ScrollHandle,
    page_scroll: ScrollHandle,
    /// what the keys moved to is scrolled into view at the next render
    reveal: bool,
    /// the panel's width in points, as last drawn
    width: Rc<Cell<f32>>,
    /// a point's pixels on the screen, as last drawn (the zoom and the display's scale): icons are made at that size
    px: f32,
    /// the page to open once the board has it
    wanted: Option<String>,
    /// the keys go back from the field at the next draw, which has the window
    keys_back: bool,
    /// a timer draws again while a change is on its way
    ticking: bool,
}

impl EventEmitter<ManagerEvent> for ManagerView {}

/// The manager, on the board's extensions.
pub fn view(board: SharedBoard, cx: &mut App) -> Entity<ManagerView> {
    cx.new(|cx| ManagerView::new(board, cx))
}

impl ManagerView {
    pub fn new(board: SharedBoard, cx: &mut Context<Self>) -> ManagerView {
        let shown = Shown::read(&board);
        let mut keys = Keys::builtin();
        keys.adopt(&board.borrow().your_keys());
        let field = cx.new(|cx| {
            let mut t = TextInput::new(cx, SEARCH).plain();
            // ↓ ↩ and Esc are the grid's; ↑ does nothing
            t.set_menu_open(true);
            t
        });
        cx.subscribe(&field, |v, _, _: &Changed, cx| {
            v.at = None;
            v.settle(cx);
            cx.notify();
        })
        .detach();
        cx.subscribe(&field, |v, f, e: &MenuKey, cx| {
            match e {
                MenuKey::Accept => v.open_picked(cx),
                MenuKey::Cancel if !f.read(cx).value().is_empty() => {
                    f.update(cx, |t, cx| t.set_text("", cx));
                    v.at = None;
                    return v.ask_market(cx);
                }
                MenuKey::Cancel => {}
                // into the cards, whatever had the keys before the field was clicked
                MenuKey::Down => {
                    v.leave_page();
                    v.zone = Zone::Grid;
                    v.reveal = true;
                }
                // nothing is above it
                MenuKey::Up => return,
            }
            v.keys_back = true;
            cx.notify();
        })
        .detach();
        cx.observe(&field, |_, _, cx| cx.notify()).detach();
        let mut v = ManagerView {
            board,
            shown,
            filter: Filter::All,
            at: None,
            zone: Zone::Grid,
            button: 0,
            asking: None,
            menu: None,
            warning: None,
            market: Answer::default(),
            found: vec![],
            query: Query::default(),
            kinds: vec![],
            typed: 0,
            target: None,
            field,
            keys,
            focus: cx.focus_handle(),
            rects: Rects::default(),
            grid_scroll: ScrollHandle::new(),
            page_scroll: ScrollHandle::new(),
            reveal: false,
            width: Rc::default(),
            px: 2.,
            wanted: None,
            keys_back: false,
            ticking: false,
        };
        v.read_market();
        v
    }

    /// Reads it all again from the board. The keys stay on their card while it's still there, else go to the grid's first;
    /// a question about one that's gone goes.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        self.shown = Shown::read(&self.board);
        self.keys.adopt(&self.board.borrow().your_keys());
        self.read_market();
        // one from the marketplace that's in the workspace now is the workspace's
        if let Some(id) = self.at.as_deref().and_then(|at| self.find(at)).map(|e| e.id) {
            self.at = Some(id);
        }
        let (gone, on_page) = (self.at.as_ref().is_some_and(|id| self.find(id).is_none()), self.zone == Zone::Page);
        // a page asked for by its address is on its way
        if gone && !(on_page && self.at.as_deref().is_some_and(mk::is_path)) {
            self.at = None;
            self.leave_page();
        }
        if !self.filters().contains(&self.filter) {
            self.filter = Filter::All;
        }
        if !self.shown.loading
            && let Some(id) = self.wanted.take()
        {
            self.point_at(&id, cx);
        }
        if self.target.as_ref().is_some_and(|t| !self.shown.online.contains(t)) {
            self.target = None;
        }
        cx.notify();
    }

    /// Asks the board for them again (Retry).
    pub fn ask_again(&mut self, cx: &mut Context<Self>) {
        self.board.borrow_mut().reload_extensions();
        self.market_again();
        self.reload(cx);
    }

    // ---- the marketplace

    /// Reads what the index answered for `query` (the board asks it), and the kinds its first page has.
    fn read_market(&mut self) {
        let b = self.board.borrow();
        self.market = b.market(&self.query);
        let first = b.market(&Query::default());
        drop(b);
        self.found = self.market.cards.iter().map(|c| (c.clone(), c.extension())).collect();
        self.kinds = (0..words::KINDS.len()).filter(|i| first.cards.iter().any(|c| c.is_kind(words::KINDS[*i].0))).collect();
    }

    /// The marketplace is shown: every filter but this workspace's own, once what's here is known.
    fn in_market(&self) -> bool {
        let known = !self.shown.all.is_empty() || (!self.shown.loading && self.shown.failed.is_none());
        known && matches!(self.filter, Filter::All | Filter::Kind(_))
    }

    fn words(&self, cx: &App) -> String {
        self.field.read(cx).value().trim().to_lowercase()
    }

    /// Asks the index for the filter and the words there are now.
    fn ask_market(&mut self, cx: &mut Context<Self>) {
        let kind = match self.filter {
            Filter::Kind(i) => Some(words::KINDS[i].0),
            _ => None,
        };
        self.query = Query { words: self.words(cx), kind };
        self.read_market();
        cx.notify();
    }

    /// The same, once the words have settled.
    fn settle(&mut self, cx: &mut Context<Self>) {
        self.typed += 1;
        let typed = self.typed;
        cx.spawn(async move |v, cx| {
            cx.background_executor().timer(SETTLE).await;
            let _ = v.update(cx, |v, cx| {
                if v.typed == typed {
                    v.ask_market(cx);
                }
            });
        })
        .detach();
    }

    /// Retry, where the index couldn't be asked.
    fn market_again(&mut self) {
        if matches!(self.market.load, ListLoad::Failed { .. }) {
            self.board.borrow_mut().market_retry(&self.query);
        }
    }

    /// The line under the grid, and its button's words: still searching, why it couldn't be, or more to show.
    pub fn market_line(&self) -> (String, Option<&'static str>) {
        if !self.in_market() {
            return (String::new(), None);
        }
        match &self.market.load {
            ListLoad::Loading => (SEARCHING.into(), None),
            ListLoad::Failed { why, .. } => (why.clone(), Some("Retry")),
            ListLoad::Loaded => (String::new(), self.market.more.then_some(MORE)),
        }
    }

    /// The line's button.
    pub fn market_press(&mut self, cx: &mut Context<Self>) {
        match self.market.load {
            ListLoad::Failed { .. } => self.market_again(),
            _ => self.board.borrow_mut().market_more(&self.query),
        }
        self.reload(cx);
    }

    /// A card of the marketplace's, by its path, where the workspace hasn't got it.
    pub fn card_of(&self, id: &str) -> Option<Card> {
        if !mk::is_path(id) {
            return None;
        }
        let listed = self.found.iter().find(|(c, _)| c.path() == id).map(|(c, _)| c.clone());
        listed.or_else(|| self.board.borrow().market_page(id).0.map(|d| d.card)).filter(|c| mk::record(c, &self.shown.all).is_none())
    }

    /// By its id here, or its path in the marketplace: the workspace's own where it has it.
    fn find(&self, id: &str) -> Option<Extension> {
        if let Some(e) = self.shown.get(id) {
            return Some(e.clone());
        }
        let name = id.split_once('/')?.1;
        // the workspace's, unless it's an MCP server made here that shares the id
        match self.shown.get(name).filter(|e| !next_board::mcp_writes::is_server(e)) {
            Some(e) => Some(e.clone()),
            None => self.card_of(id).map(|c| c.extension()),
        }
    }

    /// Its icon on this Mac: its card's, or its publisher's card's for one that's here.
    fn icon_of(&self, e: &Extension) -> Option<std::path::PathBuf> {
        let b = self.board.borrow();
        let url = match self.found.iter().find(|(c, _)| c.path() == e.id) {
            Some((c, _)) => c.icon.clone(),
            None if mk::is_path(&e.id) => b.market_page(&e.id).0?.card.icon,
            None => {
                let owner = e.source.as_option()?.repo.split_once('/')?.0.to_string();
                b.market_of(&owner).into_iter().find(|c| c.id == e.id)?.icon
            }
        };
        if url.is_empty() { None } else { b.market_icon(&url) }
    }

    /// What it can do, as its page in the marketplace says: its lines, else how that's got.
    fn can(&self, e: &Extension) -> Result<Vec<mk::Can>, String> {
        let Some(path) = path_of(e) else { return Ok(vec![]) };
        match self.board.borrow().market_page(&path) {
            (Some(d), _) => Ok(mk::can(&d)),
            (None, ListLoad::Loading) => Err(LOADING.into()),
            (None, ListLoad::Failed { why, .. }) if mk::is_path(&e.id) => Err(why),
            // one that's here and not in the index says nothing
            _ => Ok(vec![]),
        }
    }

    /// What a page asked for by its address says until it's here: that it's loading, or why it isn't there.
    fn missing(&self) -> Option<String> {
        let at = self.at.as_deref().filter(|at| self.zone == Zone::Page && self.find(at).is_none())?;
        Some(match self.board.borrow().market_page(at).1 {
            ListLoad::Failed { why, .. } => why,
            _ => LOADING.into(),
        })
    }

    fn install(&mut self, card: &Card, machines: Option<Vec<String>>, confirmed: bool, cx: &mut Context<Self>) {
        // core wanted the warning confirmed where the index didn't
        let asked_back = self.board.borrow().extension_change(&card.id).is_some_and(|c| c.refused.as_deref() == Some(mk::UNVERIFIED));
        if !confirmed && (card.unverified() || asked_back) {
            self.warning = Some(machines);
            self.page_scroll.set_offset(point(px(0.), px(0.)));
            return;
        }
        let done = self.board.borrow_mut().install_from_market(card, machines, confirmed);
        if let Err(why) = done {
            cx.emit(ManagerEvent::Notice(why));
        }
        self.button = 0;
        self.reload(cx);
    }

    fn question(&self) -> bool {
        self.asking.is_some() || self.warning.is_some()
    }

    // ---- the grid

    /// The filters: the four, then each kind something here or in the marketplace is.
    pub fn filters(&self) -> Vec<Filter> {
        let kinds = (0..words::KINDS.len()).filter(|i| self.kinds.contains(i) || self.shown.all.iter().any(|e| words::is_kind(e, words::KINDS[*i].0)));
        [Filter::All, Filter::Installed, Filter::NeedsYou, Filter::JustAdded].into_iter().chain(kinds.map(Filter::Kind)).collect()
    }

    /// The cards the filter and the search leave, in order (Just added, the newest first), then the marketplace's. One
    /// that's here and only the index matches comes in its place there.
    pub fn cards(&self, cx: &App) -> Vec<Extension> {
        let (now, q) = (next_board::unix_now(), self.words(cx));
        let has = |e: &Extension| [e.name.as_str(), e.id.as_str(), e.summary.as_deref().unwrap_or_default()].iter().any(|w| w.to_lowercase().contains(&q));
        let mut out: Vec<Extension> = self.shown.all.iter().filter(|e| self.filter.takes(e, now) && has(e)).take(CARDS).cloned().collect();
        if self.filter == Filter::JustAdded {
            out.sort_by_key(|e| std::cmp::Reverse(words::added_at(e)));
        }
        if self.in_market() {
            // until the index answers these words, what it gave for the last ones that has them
            let settled = self.query.words == q;
            for (c, e) in self.found.iter().filter(|(_, e)| settled || has(e)) {
                let e = mk::record(c, &self.shown.all).unwrap_or(e);
                if out.len() < CARDS && !out.iter().any(|o| o.id == e.id) {
                    out.push(e.clone());
                }
            }
        }
        out
    }

    fn columns(&self) -> usize {
        let w = self.width.get();
        if w >= BESIDE && self.zone == Zone::Page {
            2
        } else if w >= WIDE {
            3
        } else if w >= TWO {
            2
        } else {
            1
        }
    }

    fn wide(&self) -> bool {
        self.width.get() >= WIDE
    }

    fn set_filter(&mut self, f: Filter, cx: &mut Context<Self>) {
        self.filter = f;
        self.at = None;
        self.grid_scroll.set_offset(point(px(0.), px(0.)));
        self.ask_market(cx);
    }

    /// The card with the keys, else the first shown: whose page it is.
    pub fn picked(&self, cx: &App) -> Option<Extension> {
        match self.at.as_deref() {
            Some(at) if self.zone == Zone::Page => self.find(at),
            at => at.and_then(|id| self.find(id)).or_else(|| self.cards(cx).into_iter().next()),
        }
    }

    /// Moves the keys in the grid. Past its left edge (up past its top, where the filters are chips) they go to the
    /// filters; left again, to the sidebar.
    fn move_in_grid(&mut self, dx: isize, dy: isize, cx: &mut Context<Self>) {
        let cards = self.cards(cx);
        let cols = self.columns();
        let Some(i) = self.at.as_ref().and_then(|id| cards.iter().position(|e| &e.id == id)).or((!cards.is_empty()).then_some(0)) else {
            self.zone = Zone::Filters;
            return;
        };
        let to = match (dx, dy) {
            (-1, 0) if i % cols == 0 => {
                if self.wide() { self.zone = Zone::Filters } else { cx.emit(ManagerEvent::Left) }
                return;
            }
            (0, -1) if i < cols => {
                if !self.wide() {
                    self.zone = Zone::Filters;
                }
                return;
            }
            (1, 0) if i % cols == cols - 1 => i,
            // down to a short last row: its last card
            (0, 1) if i + cols >= cards.len() && i / cols < (cards.len() - 1) / cols => cards.len() - 1,
            _ => (i as isize + dx + dy * cols as isize).max(0) as usize,
        };
        // onto the last row: the next page comes
        if to + cols >= cards.len() && self.in_market() && self.market.more {
            self.board.borrow_mut().market_more(&self.query);
        }
        self.at = cards.get(to).or(cards.get(i)).map(|e| e.id.clone());
        self.reveal = true;
    }

    fn move_in_filters(&mut self, dx: isize, dy: isize, cx: &mut Context<Self>) {
        // along them, and back into the grid: down and right in a rail, right and down in chips
        let (along, across) = if self.wide() { (dy, dx) } else { (dx, dy) };
        match across {
            1 => self.zone = Zone::Grid,
            -1 if self.wide() => cx.emit(ManagerEvent::Left),
            _ => {}
        }
        let all = self.filters();
        let i = all.iter().position(|f| *f == self.filter).unwrap_or(0);
        if !self.wide() && along == -1 && i == 0 {
            return cx.emit(ManagerEvent::Left);
        }
        let to = (i as isize + along).clamp(0, all.len() as isize - 1) as usize;
        if to != i {
            self.set_filter(all[to], cx);
        }
    }

    fn go(&mut self, dx: isize, dy: isize, cx: &mut Context<Self>) {
        match self.zone {
            Zone::Grid => self.move_in_grid(dx, dy, cx),
            Zone::Filters => self.move_in_filters(dx, dy, cx),
            Zone::Page => {
                let n = self.buttons(cx).len() as isize;
                if n > 0 {
                    self.button = (self.button as isize + dy).clamp(0, n - 1) as usize;
                    self.reveal = true;
                }
            }
        }
    }

    // ---- the page

    fn step_of(&self, id: &str) -> Option<Step> {
        // a change is kept by the workspace's id, which a path ends with
        let id = id.rsplit('/').next().unwrap_or(id);
        let c = self.board.borrow().extension_change(id)?;
        words::step(&c, self.shown.get(id), &self.shown.online, next_board::unix_now())
    }

    fn working(&self, id: &str) -> bool {
        matches!(self.step_of(id), Some(Step::Working(_)))
    }

    /// The picked one's page.
    pub fn lines(&self, cx: &App) -> Vec<Line> {
        let Some(e) = self.picked(cx) else { return vec![] };
        let mut l = page::lines(&Given {
            e: &e,
            online: &self.shown.online,
            panes: &self.shown.panes,
            edits: self.shown.edits,
            busy: self.working(&e.id),
            target: self.target.as_deref(),
            card: self.card_of(&e.id).as_ref(),
            can: &self.can(&e),
        });
        l.truncate(LINES);
        l
    }

    /// The page's buttons, in order.
    pub fn buttons(&self, cx: &App) -> Vec<Button> {
        self.lines(cx)
            .into_iter()
            .flat_map(|l| match l {
                Line::Actions(b) | Line::Row { buttons: b, .. } => b,
                _ => vec![],
            })
            .collect()
    }

    fn leave_page(&mut self) {
        if self.zone == Zone::Page {
            self.zone = Zone::Grid;
            self.reveal = true;
        }
        self.asking = None;
        self.warning = None;
        self.button = 0;
        self.page_scroll.set_offset(point(px(0.), px(0.)));
    }

    /// Its page, with the keys; an MCP server made here opens Settings, where its form is.
    pub fn open(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(e) = self.find(id) else { return };
        self.leave_page();
        self.at = Some(e.id.clone());
        if next_board::mcp_writes::is_server(&e) {
            cx.emit(ManagerEvent::OpenSettings);
        } else {
            self.zone = Zone::Page;
        }
        cx.notify();
    }

    fn open_picked(&mut self, cx: &mut Context<Self>) {
        if let Some(e) = self.picked(cx) {
            self.open(&e.id, cx);
        }
    }

    /// Opens an extension's page by its id or its `publisher/id` (a link's, a kept panel's): the workspace's, else the
    /// marketplace's. False: an id the workspace hasn't got.
    pub fn point_at(&mut self, id: &str, cx: &mut Context<Self>) -> bool {
        if self.find(id).is_some() {
            self.open(id, cx);
            return true;
        }
        if !mk::is_path(id) {
            return false;
        }
        if self.shown.loading {
            self.wanted = Some(id.to_string());
            return true;
        }
        // its page, once the index has answered for it
        self.leave_page();
        (self.at, self.zone) = (Some(id.to_string()), Zone::Page);
        cx.notify();
        true
    }

    /// The page it's on as the Mac app keeps it, `publisher/id` (its repo's owner, pointman-ai for core's own); None: its
    /// grid, or one with no page.
    pub fn listing(&self) -> Option<String> {
        let at = self.at.as_deref().filter(|_| self.zone == Zone::Page)?;
        if mk::is_path(at) {
            return Some(at.to_string());
        }
        let e = self.shown.get(at)?;
        Some(path_of(e).unwrap_or_else(|| format!("pointman-ai/{}", e.id)))
    }

    /// A kept `publisher/id`'s page, now or once the board has it (it's still loading at launch).
    pub fn open_listing(&mut self, listing: &str, cx: &mut Context<Self>) {
        if !self.point_at(listing, cx) && self.shown.loading {
            self.wanted = Some(listing.to_string());
        }
    }

    // ---- keys

    /// The keys to the manager, on its first card if none has them.
    pub fn take_keys(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus);
        cx.notify();
    }

    /// The keys to its search (⇧⌘X, /).
    pub fn search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.leave_page();
        self.zone = Zone::Grid;
        window.focus(&self.field.focus_handle(cx));
        cx.notify();
    }

    /// keys.toml's `extensions.*`. False: not one it does, or nothing here to do it to.
    pub fn run(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let on_page = self.zone == Zone::Page;
        match id {
            "extensions.next" => self.go(0, 1, cx),
            "extensions.previous" => self.go(0, -1, cx),
            "extensions.right" if !on_page => self.go(1, 0, cx),
            "extensions.back" if on_page => self.leave_page(),
            "extensions.back" => self.go(-1, 0, cx),
            "extensions.first" | "extensions.last" => {
                let last = id == "extensions.last";
                if on_page {
                    self.button = if last { self.buttons(cx).len().saturating_sub(1) } else { 0 };
                } else {
                    let cards = self.cards(cx);
                    self.zone = Zone::Grid;
                    self.at = if last { cards.last() } else { cards.first() }.map(|e| e.id.clone());
                }
                self.reveal = true;
            }
            "extensions.open" => match self.zone {
                Zone::Filters => self.zone = Zone::Grid,
                Zone::Grid => self.open_picked(cx),
                Zone::Page => match self.buttons(cx).get(self.button).cloned() {
                    Some(b) => self.press(&b.stop, cx),
                    None => return false,
                },
            },
            "extensions.search" => self.search(window, cx),
            "extensions.browse" if !on_page => {
                self.market_again();
                self.set_filter(Filter::All, cx);
            }
            // the kinds in turn, then all
            "extensions.kind" if !on_page => {
                let kinds: Vec<Filter> = self.filters().into_iter().filter(|f| matches!(f, Filter::Kind(_))).collect();
                let next = kinds.iter().position(|f| *f == self.filter).map_or(0, |i| i + 1);
                self.set_filter(kinds.get(next).copied().unwrap_or_default(), cx);
            }
            "extensions.machine" => self.next_target(),
            "extensions.install" | "extensions.update" | "extensions.remove" => {
                let Some(e) = self.picked(cx).filter(|e| !next_board::mcp_writes::is_server(e)) else { return false };
                if !self.shown.edits {
                    cx.emit(ManagerEvent::Notice(page::MEMBERS.into()));
                    return true;
                }
                if self.working(&e.id) {
                    return true;
                }
                let stop = match id {
                    "extensions.install" if mk::is_path(&e.id) => Some(Stop::Install(self.target.clone().map(|t| vec![t]))),
                    "extensions.install" => page::add(&e, &self.shown.online, self.target.as_deref()).map(Stop::Change),
                    "extensions.update" => page::update(&e).map(Stop::Change),
                    _ => page::remove(&e).map(Stop::Remove),
                };
                let Some(stop) = stop else { return false };
                self.at = Some(e.id);
                self.press(&stop, cx);
            }
            _ => return false,
        }
        cx.notify();
        true
    }

    /// m: every machine, then each online one, then every machine again.
    fn next_target(&mut self) {
        let on = &self.shown.online;
        self.target = match self.target.as_ref().and_then(|t| on.iter().position(|m| m == t)) {
            None => on.first().cloned(),
            Some(i) => on.get(i + 1).cloned(),
        };
    }

    /// A button's press on the picked one's page: Remove asks on the page first.
    pub fn press(&mut self, stop: &Stop, cx: &mut Context<Self>) {
        match stop {
            Stop::Pane(spec) => cx.emit(ManagerEvent::OpenPane(spec.clone())),
            Stop::Remove(from) => {
                self.zone = Zone::Page;
                self.asking = Some(from.clone());
                self.page_scroll.set_offset(point(px(0.), px(0.)));
            }
            Stop::Change(change) => self.send(change.clone(), cx),
            Stop::Menu(_) => self.menu = if self.menu == Some(self.button) { None } else { Some(self.button) },
            Stop::Install(machines) => {
                let Some(card) = self.picked(cx).and_then(|e| self.card_of(&e.id)) else { return };
                if self.shown.online.is_empty() && card.kind != "core" {
                    return cx.emit(ManagerEvent::Notice(page::NO_MACHINE.into()));
                }
                self.zone = Zone::Page;
                self.install(&card, machines.clone(), false, cx);
            }
        }
        cx.notify();
    }

    fn send(&mut self, change: Change, cx: &mut Context<Self>) {
        let Some(id) = self.picked(cx).map(|e| e.id) else { return };
        let done = self.board.borrow_mut().change_extension(&id, change);
        if let Err(why) = done {
            cx.emit(ManagerEvent::Notice(why));
        }
        self.button = 0;
        self.menu = None;
        self.reload(cx);
    }

    /// Remove's yes, or the warning's.
    pub fn confirm(&mut self, cx: &mut Context<Self>) {
        if let Some(from) = self.asking.take() {
            self.send(Change::Remove(from), cx);
        } else if let Some(machines) = self.warning.take()
            && let Some(card) = self.picked(cx).and_then(|e| self.card_of(&e.id))
        {
            self.install(&card, machines, true, cx);
        }
    }

    /// Its no.
    pub fn cancel(&mut self, cx: &mut Context<Self>) {
        self.asking = None;
        self.warning = None;
        cx.notify();
    }

    fn on_key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // the field's keys are the field's
        if !self.focus.is_focused(window) {
            return;
        }
        let plain = e.keystroke.modifiers.number_of_modifiers() == 0;
        // the question has the keys: Return is its yes, Esc its no
        if self.question() && plain {
            match e.keystroke.key.as_str() {
                "enter" => self.confirm(cx),
                "escape" => self.cancel(cx),
                _ => {}
            }
            cx.stop_propagation();
            return;
        }
        let Some(stroke) = Stroke::from_gpui(&e.keystroke) else { return };
        match self.keys.feed(&stroke, PLACE, false, false, Instant::now()) {
            Outcome::Act(id) => {
                if self.run(&id, window, cx) {
                    cx.stop_propagation();
                }
            }
            Outcome::Hold => cx.stop_propagation(),
            Outcome::Pass if plain && e.keystroke.key == "escape" => {
                // Esc: from a page to the grid, from the filters to the grid, then the search cleared
                match self.zone {
                    Zone::Page => self.leave_page(),
                    Zone::Filters => self.zone = Zone::Grid,
                    Zone::Grid if !self.field.read(cx).value().is_empty() => {
                        self.field.update(cx, |t, cx| t.set_text("", cx));
                        self.at = None;
                        self.ask_market(cx);
                    }
                    Zone::Grid => return,
                }
                cx.stop_propagation();
                cx.notify();
            }
            Outcome::Pass => {}
        }
    }

    /// While a change is on its way, the screen looks again each second: the machines' time to say runs out by itself.
    fn tick(&mut self, cx: &mut Context<Self>) {
        if self.ticking || !self.shown.all.iter().chain(self.found.iter().map(|(_, e)| e)).any(|e| self.working(&e.id)) {
            return;
        }
        self.ticking = true;
        cx.spawn(async move |v, cx| {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            let _ = v.update(cx, |v, cx| {
                v.ticking = false;
                cx.notify();
            });
        })
        .detach();
    }

    /// Nothing to show: loading, why it couldn't load with Retry, none yet, or none that match.
    fn state_words(&self) -> (Option<&'static str>, String, String) {
        match &self.shown.failed {
            _ if !self.shown.all.is_empty() || (self.in_market() && (self.market.load != ListLoad::Loaded || !self.query.words.is_empty())) => match &self.market.load {
                ListLoad::Loading if self.in_market() => (None, SEARCHING.into(), String::new()),
                ListLoad::Failed { why, .. } if self.in_market() => (None, NONE_TITLE.into(), why.clone()),
                _ => (None, NONE_TITLE.into(), format!("No extension matches {}.", self.filter.words())),
            },
            Some((why, offline)) => {
                let f = LoadFailure::of(why, *offline);
                (Some(f.icon()), f.title().into(), f.message)
            }
            None if self.shown.loading => (None, LOADING.into(), String::new()),
            None => (Some("puzzlepiece.extension"), EMPTY_TITLE.into(), EMPTY_NOTE.into()),
        }
    }
}

impl ManagerView {
    /// The keys that work here now, for the window's hints bar (MB-1254).
    pub fn key_hints<'k>(&self, keys: &'k Keys, window: &Window, cx: &App) -> Hints<'k> {
        let h = Hints::new("Extensions", keys);
        if self.field.focus_handle(cx).is_focused(window) {
            return h.key(&["enter"], "Results").key(&["escape"], "Clear");
        }
        if self.question() {
            return h.key_said(&["enter"], "Yes").key(&["escape"], "No");
        }
        let e = self.picked(cx).filter(|e| !next_board::mcp_writes::is_server(e));
        let can = |f: &dyn Fn(&Extension) -> bool| self.shown.edits && e.as_ref().is_some_and(|e| !self.working(&e.id) && f(e));
        let install = can(&|e| mk::is_path(&e.id) || page::add(e, &self.shown.online, self.target.as_deref()).is_some());
        let (update, remove) = (can(&|e| page::update(e).is_some()), can(&|e| page::remove(e).is_some()));
        let h = h.act(&["extensions.next", "extensions.previous"], "Move");
        let change = |h: Hints<'k>| {
            h.when(install, |h| h.act_said(&["extensions.install"], "Install"))
                .when(update, |h| h.act_said(&["extensions.update"], "Update"))
                .when(remove, |h| h.act_said(&["extensions.remove"], "Remove"))
        };
        match self.zone {
            Zone::Page => change(h.when(!self.buttons(cx).is_empty(), |h| h.act_said(&["extensions.open"], "Press")).act(&["extensions.back"], "Back")),
            Zone::Filters => h.act(&["extensions.open"], "To the extensions").act(&["extensions.search"], "Search"),
            Zone::Grid => change(h.act(&["extensions.open"], "Open"))
                .act(&["extensions.search"], "Search")
                .act(&["extensions.kind"], "Next kind")
                .act(&["extensions.machine"], "Machines")
                .when(!self.in_market(), |h| h.act(&["extensions.browse"], "Marketplace")),
        }
    }
}

impl Focusable for ManagerView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Screen for ManagerView {
    fn rects(&self) -> Rects {
        self.rects.clone()
    }

    fn focus(&self, window: &Window, cx: &App) -> Option<NodeId> {
        if self.field.focus_handle(cx).is_focused(window) {
            return Some(NodeId(A_FIELD));
        }
        if !self.focus.is_focused(window) {
            return None;
        }
        let here = match self.zone {
            _ if self.question() => A_YES,
            Zone::Page if self.buttons(cx).is_empty() => A_PAGE,
            Zone::Page => A_BUTTON0 + self.button as u64,
            Zone::Filters => A_FILTER0 + self.filters().iter().position(|f| *f == self.filter).unwrap_or(0) as u64,
            Zone::Grid => {
                let cards = self.cards(cx);
                let at = self.at.as_ref().and_then(|id| cards.iter().position(|e| &e.id == id)).unwrap_or(0);
                if cards.is_empty() { A_ROOT } else { A_CARD0 + at as u64 }
            }
        };
        Some(NodeId(here))
    }

    fn focus_handles(&self, cx: &App) -> Vec<(NodeId, FocusHandle)> {
        vec![(NodeId(A_FIELD), self.field.focus_handle(cx))]
    }

    fn fragment(&self, cx: &App) -> Fragment {
        let rects = self.rects.borrow();
        let mut nodes: Vec<(NodeId, Node)> = vec![];
        let mut put = |id: u64, role: Role, label: String, author: String, press: bool, on: Option<bool>, kids: Vec<NodeId>| -> Option<NodeId> {
            let b = rects.get(&id)?;
            let mut n = Node::new(role);
            n.set_label(label);
            if !author.is_empty() {
                n.set_author_id(author);
            }
            if press {
                n.add_action(A11yAction::Click);
                n.add_action(A11yAction::Focus);
            }
            if let Some(on) = on {
                n.set_selected(on);
            }
            n.set_children(kids);
            n.set_bounds(arect(*b));
            nodes.push((NodeId(id), n));
            Some(NodeId(id))
        };
        let mut kids = vec![];
        kids.extend(put(A_FIELD, Role::SearchInput, SEARCH.into(), "extensions-search".into(), true, None, vec![]));
        let on = self.filter == Filter::Installed;
        kids.extend(put(A_INSTALLED, Role::Button, Filter::Installed.words().into(), "extensions-installed".into(), true, Some(on), vec![]));
        for (i, f) in self.filters().into_iter().enumerate() {
            let author = format!("extensions-filter-{}", f.words().to_lowercase().replace(' ', "-"));
            kids.extend(put(A_FILTER0 + i as u64, Role::Button, f.words().into(), author, true, Some(f == self.filter), vec![]));
        }
        let (_, title, note) = self.state_words();
        let label = if note.is_empty() { title } else { format!("{title}. {note}") };
        kids.extend(put(A_STATE, Role::Label, label, "extensions-state".into(), false, None, vec![]));
        kids.extend(put(A_RETRY, Role::Button, "Retry".into(), "extensions-retry".into(), true, None, vec![]));
        let picked = self.picked(cx);
        let mut cards = vec![];
        for (i, e) in self.cards(cx).iter().enumerate() {
            let badge = words::badge(e, &self.shown.online, self.working(&e.id)).map(|b| b.words().to_string());
            let said: Vec<String> = [Some(e.name.clone()), Some(self.under_name(e)), badge, words::problem(e), e.summary.clone()].into_iter().flatten().collect();
            let on = picked.as_ref().is_some_and(|p| p.id == e.id);
            cards.extend(put(A_CARD0 + i as u64, Role::ListItem, said.join(", "), format!("extension-{}", e.id), true, Some(on), vec![]));
        }
        kids.extend(put(A_GRID, Role::List, "Extensions".into(), "extensions-grid".into(), false, None, cards));
        let (line, press) = self.market_line();
        kids.extend(put(A_MARKET, Role::Status, line, "extensions-market".into(), false, None, vec![]));
        kids.extend(put(A_MORE, Role::Button, press.unwrap_or_default().into(), "extensions-more".into(), true, None, vec![]));
        if let Some(e) = picked.filter(|_| self.zone == Zone::Page) {
            let mut page = vec![];
            page.extend(put(A_BACK, Role::Button, "Extensions".into(), "extension-back".into(), true, None, vec![]));
            let named: Vec<String> = [Some(e.name.clone()), Some(self.under_name(&e)), e.summary.clone(), words::adds(&e), words::problem(&e)].into_iter().flatten().collect();
            page.extend(put(A_NAME, Role::Heading, named.join(", "), "extension-name".into(), false, None, vec![]));
            let step = match self.step_of(&e.id) {
                Some(Step::Working(w) | Step::Done(w) | Step::Failed(w)) => w,
                None => String::new(),
            };
            page.extend(put(A_STEP, Role::Status, step, "extension-step".into(), false, None, vec![]));
            if let Some((ask, why, word)) = self.ask_words(&e) {
                let yes = put(A_YES, Role::Button, word.into(), "extension-yes".into(), true, None, vec![]);
                let no = put(A_NO, Role::Button, "Cancel".into(), "extension-no".into(), true, None, vec![]);
                let ask = [ask, why].into_iter().filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ");
                page.extend(put(A_ASK, Role::Group, ask, "extension-ask".into(), false, None, yes.into_iter().chain(no).collect()));
            }
            let mut b = 0;
            for (i, l) in self.lines(cx).into_iter().enumerate() {
                let (role, label, buttons) = match l {
                    Line::Heading(t) => (Role::Heading, t.to_string(), vec![]),
                    Line::Note(t) => (Role::Label, t.to_string(), vec![]),
                    Line::Actions(list) => (Role::Group, "Actions".to_string(), list),
                    Line::Row { title, detail, buttons, .. } => (Role::Group, [title, detail].into_iter().filter(|w| !w.is_empty()).collect::<Vec<_>>().join(", "), buttons),
                };
                let mut mine = vec![];
                for x in buttons {
                    mine.extend(put(A_BUTTON0 + b, Role::Button, x.words, format!("extension-button-{b}"), true, None, vec![]));
                    b += 1;
                }
                page.extend(put(A_LINE0 + i as u64, role, label, String::new(), false, None, mine));
            }
            kids.extend(put(A_PAGE, Role::Group, e.name.clone(), "extension-page".into(), false, None, page));
        }
        if let Some(why) = self.missing() {
            let back = put(A_BACK, Role::Button, "Extensions".into(), "extension-back".into(), true, None, vec![]);
            kids.extend(put(A_PAGE, Role::Group, why, "extension-page".into(), false, None, back.into_iter().collect()));
        }
        let mut root = Node::new(Role::Group);
        root.set_label("Extensions");
        root.set_children(kids);
        if let Some(b) = rects.get(&A_ROOT) {
            root.set_bounds(arect(*b));
        }
        nodes.push((NodeId(A_ROOT), root));
        Fragment { root: NodeId(A_ROOT), nodes, focus: None }
    }

    fn act(&mut self, req: &accesskit::ActionRequest, cx: &mut Context<Self>) -> bool {
        let id = req.target_node.0;
        let click = req.action == A11yAction::Click;
        let place = |base: u64, most: usize| id.checked_sub(base).map(|i| i as usize).filter(|i| *i < most);
        match id {
            A_RETRY if click => self.ask_again(cx),
            A_MORE if click => self.market_press(cx),
            A_BACK if click => self.leave_page(),
            A_YES if click => self.confirm(cx),
            A_NO if click => self.cancel(cx),
            A_INSTALLED if click => self.toggle_installed(cx),
            A_FIELD => match &req.data {
                Some(ActionData::Value(v)) => {
                    let (len, v) = (self.field.read(cx).value().len(), v.to_string());
                    self.field.update(cx, |t, cx| t.replace_range(0..len, &v, cx));
                }
                _ => return true,
            },
            _ => {
                if let Some(f) = place(A_FILTER0, 80).and_then(|i| self.filters().get(i).copied()) {
                    self.zone = Zone::Filters;
                    self.set_filter(f, cx);
                } else if let Some(i) = place(A_CARD0, CARDS) {
                    let Some(e) = self.cards(cx).get(i).map(|e| e.id.clone()) else { return false };
                    if click {
                        self.open(&e, cx);
                    } else {
                        self.leave_page();
                        self.at = Some(e);
                        self.zone = Zone::Grid;
                    }
                } else if let Some(i) = place(A_BUTTON0, LINES) {
                    let Some(b) = self.buttons(cx).get(i).cloned() else { return false };
                    self.button = i;
                    if click {
                        self.press(&b.stop, cx);
                    }
                } else {
                    return (A_ROOT..A_END).contains(&id) && req.action == A11yAction::Focus;
                }
            }
        }
        cx.notify();
        true
    }
}

/// An extension's page in the marketplace: its own path, or its repo's owner and its id; None for one of core's own or
/// an MCP server made here.
fn path_of(e: &Extension) -> Option<String> {
    if mk::is_path(&e.id) {
        return Some(e.id.clone());
    }
    let owner = e.source.as_option()?.repo.split_once('/')?.0;
    Some(format!("{owner}/{}", e.id))
}

impl ManagerView {
    /// "Extension · 0.9.1"; a marketplace card's says who publishes it.
    fn under_name(&self, e: &Extension) -> String {
        self.card_of(&e.id).map_or_else(|| page::under_name(e, self.shown.here.as_deref()), |c| c.under_name())
    }

    /// The question on the page, what it means, and its yes: Remove's, or the unverified publisher's warning.
    fn ask_words(&self, e: &Extension) -> Option<(String, String, &'static str)> {
        if let Some(from) = &self.asking {
            return Some((remove_ask(&e.name, from), REMOVE_WHY.into(), REMOVE_YES));
        }
        self.warning.as_ref()?;
        let card = self.card_of(&e.id)?;
        Some((format!("Install {}?", card.name), mk::warning(&card), mk::INSTALL_YES))
    }

    /// The header's Installed: only those, or all again.
    fn toggle_installed(&mut self, cx: &mut Context<Self>) {
        let f = if self.filter == Filter::Installed { Filter::All } else { Filter::Installed };
        self.leave_page();
        self.set_filter(f, cx);
    }
}

#[cfg(test)]
mod tests;
