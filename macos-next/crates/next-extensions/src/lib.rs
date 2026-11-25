//! The extensions manager (VEL-189), as iOS's (ios/MessageBoard/Marketplace/ExtensionsManager.swift, MarketplacePage.swift):
//! what the workspace has installed, what needs you first, then what's in its catalogue and not added; and each one's
//! page: what it is, the machines it's on with each one's version and state, its panes, its commands, and Add, Update and
//! Remove. Wide, the page of the row the keys are on shows beside the list; narrow, it takes the list's place.
//!
//! Nothing here is a pop-up: Remove is asked on the page. The page's lines are page.rs's, plain data.
//!
//! Keys are keys.toml's `extensions.*`: the list's j k gg ⇧G, l or ↩ to its page, i Add (m picks the machine), u Update,
//! ⌫ or dd Remove. On a page j and k move through its buttons, ↩ presses one, h or Esc goes back to the list.
//!
//! Not here yet: searching the marketplace, its icons, a page's README and versions, accounts (EXT-178's form). Node ids
//! 250_000 to 259_999.

pub mod page;

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, App, Context, Div, Entity, EventEmitter, FocusHandle, Focusable, FontWeight, IntoElement, KeyDownEvent, Render, ScrollHandle,
    SharedString, Window, canvas, div, point, prelude::*, px,
};
use next_actions::{Keys, Outcome, Stroke};
use next_board::agents_writes::{Change, REMOVE_WHY, REMOVE_YES, remove_ask};
use next_board::extensions::{self as words, Step};
use next_board::{Extension, ListLoad, Pane, SharedBoard};
use next_theme::tokens::{Fill, Radius, Shell, Space, TypeStyle, Typed, alpha, pt};
use next_theme::{Palette, icon, palette};
use next_ui::a11y::{self, Fragment, Screen};
use next_ui::accesskit::{self, Action as A11yAction, Node, NodeId, Role};
use next_ui::{LoadFailure, Rects, arect, forget, stale_banner, track};
use serde_json::{Map, Value};

use page::{Button, Given, Line, Stop};

/// this screen's node ids: 250_000 to 259_999
pub const A_ROOT: u64 = 250_000;
pub const A_LIST: u64 = 250_001;
/// loading, why it couldn't load, or nothing installed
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
/// an extension's row: + its place (up to `ROWS`)
pub const A_ROW0: u64 = 250_100;
/// a page's line: + its place
pub const A_LINE0: u64 = 252_000;
/// a page's button: + its place among them
pub const A_BUTTON0: u64 = 254_000;
const A_END: u64 = 260_000;
const ROWS: usize = 800;
const LINES: usize = 1_000;

/// keys.toml's place for these keys
pub const PLACE: &str = "extensions";

/// wide enough for the list and a page side by side, and the list's width there (ExtensionsManager.sideBySide)
pub const SIDE_BY_SIDE: f32 = 760.;
const LIST_WIDTH: f32 = 360.;
const ICON: f32 = 40.;
const PAGE_ICON: f32 = 64.;
const PAGE_WIDTH: f32 = 720.;
const SEPARATOR: f32 = 0.1;

pub const INSTALLED: &str = "Installed";
pub const CATALOGUE: &str = "Not added";
pub const LOADING: &str = "Loading\u{2026}";
pub const EMPTY_TITLE: &str = "No extensions yet";
pub const EMPTY_NOTE: &str = "What this workspace adds shows here: commands and tools for agents, panes, MCP servers.";
pub const PICK: &str = "Pick an extension to see what it does";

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

/// What it shows, read from the board (`reload`).
#[derive(Clone, Debug, Default)]
pub struct Shown {
    pub installed: Vec<Extension>,
    pub catalogue: Vec<Extension>,
    /// the online machines, by name
    pub online: Vec<String>,
    pub panes: Vec<Pane>,
    /// you're the workspace's owner or an admin
    pub edits: bool,
    /// how the last read went; None: it's fine
    pub failed: Option<(String, bool)>,
    pub loading: bool,
}

impl Shown {
    fn read(board: &SharedBoard) -> Shown {
        let b = board.borrow();
        let (installed, catalogue) = words::ordered(&b.extensions()).into_iter().partition(words::installed);
        let load = b.extensions_load();
        Shown {
            installed,
            catalogue,
            online: words::online(&b.nodes()),
            panes: b.panes(),
            edits: b.owns_workspace() == Some(true),
            loading: load == ListLoad::Loading,
            failed: match load {
                ListLoad::Failed { why, offline } => Some((why, offline)),
                _ => None,
            },
        }
    }

    /// The rows, in order.
    pub fn rows(&self) -> impl Iterator<Item = &Extension> {
        self.installed.iter().chain(&self.catalogue)
    }

    fn get(&self, id: &str) -> Option<&Extension> {
        self.rows().find(|e| e.id == id)
    }
}

pub struct ManagerView {
    board: SharedBoard,
    pub shown: Shown,
    /// the row the keys are on
    pub at: Option<String>,
    /// the keys are on its page (narrow: the page shows)
    pub on_page: bool,
    /// the page's button the keys are on, by its place
    pub button: usize,
    /// Remove, asked on the page: from every machine (None), or these
    pub asking: Option<Option<Vec<String>>>,
    /// where Add puts it: every machine, or this one
    pub target: Option<String>,
    keys: Keys,
    focus: FocusHandle,
    rects: Rects,
    list_scroll: ScrollHandle,
    page_scroll: ScrollHandle,
    /// the button with the keys moved: the next render scrolls it into view
    reveal: bool,
    wide: Rc<Cell<bool>>,
    /// the page to open once the board has it
    wanted: Option<String>,
    /// a timer reads again while a change is on its way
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
        ManagerView {
            board,
            shown,
            at: None,
            on_page: false,
            button: 0,
            asking: None,
            target: None,
            keys,
            focus: cx.focus_handle(),
            rects: Rects::default(),
            list_scroll: ScrollHandle::new(),
            page_scroll: ScrollHandle::new(),
            reveal: false,
            wide: Rc::default(),
            wanted: None,
            ticking: false,
        }
    }

    /// Reads it all again from the board. The keys stay on their row while it's still there, else the row now in its
    /// place; a question about one that's gone goes.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        let was: Vec<String> = self.shown.rows().map(|e| e.id.clone()).collect();
        self.shown = Shown::read(&self.board);
        self.keys.adopt(&self.board.borrow().your_keys());
        if let Some(id) = self.at.clone()
            && self.shown.get(&id).is_none()
        {
            let i = was.iter().position(|w| *w == id).unwrap_or(0);
            let n = self.shown.rows().count();
            self.at = self.shown.rows().nth(i.min(n.saturating_sub(1))).map(|e| e.id.clone());
            self.leave_page();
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

    /// Asks the board for them again (it's shown, Retry).
    pub fn ask_again(&mut self, cx: &mut Context<Self>) {
        self.board.borrow_mut().reload_extensions();
        self.reload(cx);
    }

    /// The row with the keys, else the first: whose page shows.
    pub fn picked(&self) -> Option<&Extension> {
        self.at.as_deref().and_then(|id| self.shown.get(id)).or_else(|| self.shown.rows().next())
    }

    fn step_of(&self, id: &str) -> Option<Step> {
        let c = self.board.borrow().extension_change(id)?;
        words::step(&c, self.shown.get(id), &self.shown.online, next_board::unix_now())
    }

    /// The picked one's page.
    pub fn lines(&self) -> Vec<Line> {
        let Some(e) = self.picked() else { return vec![] };
        let busy = matches!(self.step_of(&e.id), Some(Step::Working(_)));
        let mut l = page::lines(&Given {
            e,
            online: &self.shown.online,
            panes: &self.shown.panes,
            edits: self.shown.edits,
            busy,
            target: self.target.as_deref(),
        });
        l.truncate(LINES);
        l
    }

    /// The page's buttons, in order.
    pub fn buttons(&self) -> Vec<Button> {
        self.lines()
            .into_iter()
            .flat_map(|l| match l {
                Line::Actions(b) | Line::Row { buttons: b, .. } => b,
                _ => vec![],
            })
            .collect()
    }

    fn leave_page(&mut self) {
        self.on_page = false;
        self.asking = None;
        self.button = 0;
        self.page_scroll.set_offset(point(px(0.), px(0.)));
    }

    /// Its page, with the keys; an MCP server made here opens Settings, where its form is.
    pub fn open(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(e) = self.shown.get(id).cloned() else { return };
        self.at = Some(e.id.clone());
        self.leave_page();
        if next_board::mcp_writes::is_server(&e) {
            cx.emit(ManagerEvent::OpenSettings);
        } else {
            self.on_page = true;
        }
        cx.notify();
    }

    /// Opens an extension's page by its id (a link's, a kept panel's). False: the workspace hasn't got it.
    pub fn point_at(&mut self, id: &str, cx: &mut Context<Self>) -> bool {
        if self.shown.get(id).is_none() {
            return false;
        }
        self.open(id, cx);
        true
    }

    /// The page it's on as the Mac app keeps it, `publisher/id` (its repo's owner, pointman-ai for core's own); None: its
    /// list, or one with no page.
    pub fn listing(&self) -> Option<String> {
        let e = self.picked().filter(|_| self.on_page)?;
        let owner = e.source.as_option().and_then(|s| s.repo.split_once('/')).map_or("pointman-ai", |(o, _)| o);
        Some(format!("{owner}/{}", e.id))
    }

    /// A kept `publisher/id`'s page, now or once the board has it (it's still loading at launch).
    pub fn open_listing(&mut self, listing: &str, cx: &mut Context<Self>) {
        let id = listing.rsplit('/').next().unwrap_or(listing).to_string();
        if !self.point_at(&id, cx) && self.shown.loading {
            self.wanted = Some(id);
        }
    }

    /// The keys to the manager, on its first row if none has them.
    pub fn take_keys(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.at.is_none() {
            self.at = self.shown.rows().next().map(|e| e.id.clone());
        }
        window.focus(&self.focus);
        cx.notify();
    }

    fn select(&mut self, i: usize) {
        self.at = self.shown.rows().nth(i).map(|e| e.id.clone());
        self.leave_page();
        // past a section's heading, which is an item of the scroll's too
        let headings = 1 + usize::from(i >= self.shown.installed.len() && !self.shown.installed.is_empty());
        self.list_scroll.scroll_to_item(i + headings);
    }

    fn move_by(&mut self, by: isize) {
        if self.on_page {
            let n = self.buttons().len();
            if n > 0 {
                self.button = (self.button as isize + by).clamp(0, n as isize - 1) as usize;
                self.reveal = true;
            }
            return;
        }
        let n = self.shown.rows().count();
        if n == 0 {
            return;
        }
        let here = self.at.as_ref().and_then(|id| self.shown.rows().position(|e| &e.id == id));
        self.select(match here {
            Some(i) => (i as isize + by).clamp(0, n as isize - 1) as usize,
            None => 0,
        });
    }

    /// keys.toml's `extensions.*`. False: not one it does, or nothing here to do it to.
    pub fn run(&mut self, id: &str, cx: &mut Context<Self>) -> bool {
        let end = if self.on_page { self.buttons().len() } else { self.shown.rows().count() } as isize;
        match id {
            "extensions.next" => self.move_by(1),
            "extensions.previous" => self.move_by(-1),
            "extensions.first" => self.move_by(-end),
            "extensions.last" => self.move_by(end),
            "extensions.open" if self.on_page => match self.buttons().get(self.button).cloned() {
                Some(b) => self.press(&b.stop, cx),
                None => return false,
            },
            "extensions.open" => match self.picked().map(|e| e.id.clone()) {
                Some(e) => self.open(&e, cx),
                None => return false,
            },
            "extensions.back" if self.on_page => self.leave_page(),
            "extensions.back" => cx.emit(ManagerEvent::Left),
            "extensions.machine" => self.next_target(),
            "extensions.install" | "extensions.update" | "extensions.remove" => {
                let Some(e) = self.picked().filter(|e| !next_board::mcp_writes::is_server(e)).cloned() else { return false };
                if !self.shown.edits {
                    cx.emit(ManagerEvent::Notice(page::MEMBERS.into()));
                    return true;
                }
                if matches!(self.step_of(&e.id), Some(Step::Working(_))) {
                    return true;
                }
                let stop = match id {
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
                self.on_page = true;
                self.asking = Some(from.clone());
                self.page_scroll.set_offset(point(px(0.), px(0.)));
            }
            Stop::Change(change) => self.send(change.clone(), cx),
        }
        cx.notify();
    }

    fn send(&mut self, change: Change, cx: &mut Context<Self>) {
        let Some(id) = self.picked().map(|e| e.id.clone()) else { return };
        let done = self.board.borrow_mut().change_extension(&id, change);
        if let Err(why) = done {
            cx.emit(ManagerEvent::Notice(why));
        }
        self.button = 0;
        self.reload(cx);
    }

    /// Remove's yes.
    pub fn confirm(&mut self, cx: &mut Context<Self>) {
        if let Some(from) = self.asking.take() {
            self.send(Change::Remove(from), cx);
        }
    }

    /// Remove's no.
    pub fn cancel(&mut self, cx: &mut Context<Self>) {
        self.asking = None;
        cx.notify();
    }

    fn on_key(&mut self, e: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let plain = e.keystroke.modifiers.number_of_modifiers() == 0;
        // the question has the keys: Return is its yes, Esc its no
        if self.asking.is_some() && plain {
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
                if self.run(&id, cx) {
                    cx.stop_propagation();
                }
            }
            Outcome::Hold => cx.stop_propagation(),
            Outcome::Pass if plain && e.keystroke.key == "escape" && self.on_page => {
                self.leave_page();
                cx.stop_propagation();
                cx.notify();
            }
            Outcome::Pass => {}
        }
    }

    /// While a change is on its way, the screen looks again each second: the machines' time to say runs out by itself.
    fn tick(&mut self, cx: &mut Context<Self>) {
        let busy = self.shown.rows().any(|e| matches!(self.step_of(&e.id), Some(Step::Working(_))));
        if !busy || self.ticking {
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

    /// Scrolls the button with the keys into view, from where it was drawn last; the first, to the page's top.
    fn scroll_to_button(&self) {
        if self.button == 0 {
            return self.page_scroll.set_offset(point(px(0.), px(0.)));
        }
        let Some(r) = self.rects.borrow().get(&(A_BUTTON0 + self.button as u64)).copied() else { return };
        let (b, mut off, pad) = (self.page_scroll.bounds(), self.page_scroll.offset(), px(Space::S));
        if r.bottom() + pad > b.bottom() {
            off.y -= r.bottom() + pad - b.bottom();
        }
        if r.top() - pad < b.top() {
            off.y += b.top() - (r.top() - pad);
        }
        off.y = off.y.min(px(0.)).max(-self.page_scroll.max_offset().height);
        self.page_scroll.set_offset(off);
    }
}

// ---- drawing

/// The letters in place of an icon: its name's first letters, two at most (Marketplace.monogram).
pub fn monogram(name: &str, id: &str) -> String {
    let letters: String = name.split(|c: char| !c.is_alphanumeric()).filter_map(|w| w.chars().next()).take(2).collect();
    let letters = if letters.is_empty() { id.chars().take(1).collect() } else { letters };
    letters.to_uppercase()
}

fn face(e: &Extension, size: f32, p: &Palette) -> Div {
    div()
        .flex_none()
        .size(pt(size))
        .rounded(pt(Radius::CONTROL))
        .bg(p.quaternary)
        .flex()
        .items_center()
        .justify_center()
        .typed(if size > ICON { TypeStyle::Title2 } else { TypeStyle::Headline }, p)
        .text_color(p.dim)
        .child(monogram(&e.name, &e.id))
}

fn heading(title: String, p: &Palette) -> Div {
    div().px(pt(Shell::ROW_INSET)).pt(pt(Space::M)).pb(pt(Space::XS)).typed(TypeStyle::Caption, p).font_weight(FontWeight::BOLD).text_color(p.dim).child(title)
}

impl ManagerView {
    /// A row (InstalledExtensionRow): its icon, name and version, an update waiting, what needs you, and where it is.
    fn row(&self, ix: usize, e: &Extension, keys_here: bool, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let on = self.picked().is_some_and(|x| x.id == e.id) && (self.at.is_some() || self.wide.get());
        let tint = if keys_here && !self.on_page { p.accent } else { p.highlight };
        let id = e.id.clone();
        let note = match self.step_of(&e.id) {
            Some(Step::Working(_)) => Some("Working\u{2026}".to_string()),
            _ => words::update_to(e).map(|v| format!("Update to {v}")),
        };
        div()
            .id(SharedString::from(format!("extension-{id}")))
            .relative()
            .flex()
            .items_start()
            .gap(pt(Space::M))
            .px(pt(Shell::ROW_INSET))
            .py(pt(Space::S))
            .rounded(pt(Radius::CONTROL))
            .cursor_pointer()
            .when(on, |d| d.bg(alpha(tint, Fill::CHIP)))
            .child(track(&self.rects, A_ROW0 + ix as u64))
            .child(face(e, ICON, p))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(pt(2.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(pt(Space::XS + 2.))
                            .child(div().min_w_0().truncate().typed(TypeStyle::Body, p).font_weight(FontWeight::SEMIBOLD).text_color(p.text).child(e.name.clone()))
                            .children(words::version(e).map(|v| div().flex_none().mono(TypeStyle::Caption).text_color(p.faint).child(v)))
                            .child(div().flex_1().min_w(pt(Space::XS)))
                            .children(note.map(|n| div().flex_none().typed(TypeStyle::Caption, p).font_weight(FontWeight::SEMIBOLD).text_color(p.accent).child(n))),
                    )
                    .children(words::problem(e).map(|w| div().typed(TypeStyle::Caption, p).font_weight(FontWeight::MEDIUM).text_color(p.alert).child(w)))
                    .child(div().typed(TypeStyle::Caption, p).text_color(p.dim).line_clamp(2).child(words::place(e))),
            )
            .on_click(cx.listener(move |v, _, window, cx| {
                window.focus(&v.focus);
                v.open(&id, cx);
            }))
            .into_any_element()
    }

    fn list_el(&self, keys_here: bool, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let s = &self.shown;
        let mut items: Vec<AnyElement> = vec![];
        let mut ix = 0;
        for (title, list) in [(INSTALLED, &s.installed), (CATALOGUE, &s.catalogue)] {
            if list.is_empty() {
                continue;
            }
            items.push(heading(format!("{title} \u{b7} {}", list.len()), p).into_any_element());
            for e in list {
                if ix < ROWS {
                    items.push(self.row(ix, e, keys_here, p, cx));
                }
                ix += 1;
            }
        }
        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .child(track(&self.rects, A_LIST))
            .child(
                div()
                    .id("extensions-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.list_scroll)
                    .flex()
                    .flex_col()
                    .px(pt(Shell::ROW_INSET))
                    .pb(pt(Space::S))
                    .children(items),
            )
            .child(self.hints(p))
            .into_any_element()
    }

    /// The keys, at the foot of the list.
    fn hints(&self, p: &Palette) -> Div {
        let k = |id: &str| self.keys.keys(id).first().map(|t| t.symbol()).unwrap_or_default();
        let to = self.target.clone().unwrap_or_else(|| "every machine".into());
        let line = if self.shown.edits {
            format!(
                "{}/{} Move \u{b7} {} Open \u{b7} {} Update \u{b7} {} Add on {to} ({} picks)",
                k("extensions.next"),
                k("extensions.previous"),
                k("extensions.open"),
                k("extensions.update"),
                k("extensions.install"),
                k("extensions.machine")
            )
        } else {
            format!("{}/{} Move \u{b7} {} Open", k("extensions.next"), k("extensions.previous"), k("extensions.open"))
        };
        div().flex_none().px(pt(Shell::ROW_INSET * 2.)).py(pt(Space::S)).border_t_1().border_color(p.edge).typed(TypeStyle::Caption, p).text_color(p.dim).child(line)
    }

    fn button_el(&self, ix: usize, b: &Button, keys_here: bool, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let on = keys_here && self.on_page && self.asking.is_none() && self.button == ix;
        let stop = b.stop.clone();
        press_el(("extension-button", ix), b.words.clone(), if b.main { Look::Main } else { Look::Plain }, on, p)
            .child(track(&self.rects, A_BUTTON0 + ix as u64))
            .on_click(cx.listener(move |v, _, window, cx| {
                window.focus(&v.focus);
                // what it's pressed on is the page showing
                v.at = v.picked().map(|e| e.id.clone());
                v.on_page = true;
                v.button = ix;
                v.press(&stop, cx);
            }))
            .into_any_element()
    }

    /// The page of `e`: its name, its change's line or Remove's question, then its lines.
    fn page_el(&self, e: &Extension, keys_here: bool, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let step = self.step_of(&e.id).map(|s| match s {
            Step::Working(w) => (w, p.dim),
            Step::Done(w) => (w, p.done),
            Step::Failed(w) => (w, p.alert),
        });
        let mut body = div().flex().flex_col().gap(pt(Space::S)).max_w(pt(PAGE_WIDTH)).p(pt(Space::L));
        if !self.wide.get() {
            body = body.child(
                div()
                    .id("extension-back")
                    .relative()
                    .flex()
                    .items_center()
                    .gap(pt(Space::XS))
                    .cursor_pointer()
                    .typed(TypeStyle::Callout, p)
                    .text_color(p.accent)
                    .child(track(&self.rects, A_BACK))
                    .child(icon("chevron.left").size(TypeStyle::Caption.size()).color(p.accent))
                    .child("Extensions")
                    .on_click(cx.listener(|v, _, _, cx| {
                        v.leave_page();
                        cx.notify();
                    })),
            );
        }
        body = body.child(
            div()
                .relative()
                .flex()
                .items_start()
                .gap(pt(Space::M))
                .child(track(&self.rects, A_NAME))
                .child(face(e, PAGE_ICON, p))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(pt(Space::XS))
                        .child(div().typed(TypeStyle::Title2, p).font_weight(FontWeight::BOLD).text_color(p.text).child(e.name.clone()))
                        .child(div().typed(TypeStyle::Caption, p).text_color(p.dim).child(page::under_name(e)))
                        .children(e.summary.clone().filter(|s| !s.is_empty()).map(|s| div().typed(TypeStyle::Body, p).text_color(p.text).child(s)))
                        .children(words::adds(e).map(|a| div().typed(TypeStyle::Caption, p).text_color(p.dim).child(a)))
                        .children(words::problem(e).map(|w| div().typed(TypeStyle::Callout, p).font_weight(FontWeight::MEDIUM).text_color(p.alert).child(w))),
                ),
        );
        body = body.children(step.map(|(w, c)| div().relative().typed(TypeStyle::Callout, p).text_color(c).child(track(&self.rects, A_STEP)).child(w)));
        if let Some(from) = &self.asking {
            body = body.child(self.ask_el(e, from, p, cx));
        }
        let mut ix = 0;
        for (i, l) in self.lines().iter().enumerate() {
            let row = div().relative().child(track(&self.rects, A_LINE0 + i as u64));
            let mut buttons = |list: &[Button]| -> Vec<AnyElement> {
                list.iter()
                    .map(|b| {
                        ix += 1;
                        self.button_el(ix - 1, b, keys_here, p, cx)
                    })
                    .collect()
            };
            body = body.child(match l {
                Line::Heading(t) => row.pt(pt(Space::M)).typed(TypeStyle::Headline, p).font_weight(FontWeight::SEMIBOLD).text_color(p.text).child(*t),
                Line::Note(t) => row.typed(TypeStyle::Caption, p).text_color(p.dim).child(*t),
                Line::Actions(list) => row.flex().flex_wrap().gap(pt(Space::S)).children(buttons(list)),
                Line::Row { title, detail, alert, buttons: list } => row
                    .flex()
                    .items_center()
                    .gap(pt(Space::M))
                    .py(pt(Space::XS))
                    .border_b_1()
                    .border_color(alpha(p.text, SEPARATOR))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(div().typed(TypeStyle::Body, p).text_color(p.text).child(title.clone()))
                            .when(!detail.is_empty(), |d| d.child(div().typed(TypeStyle::Caption, p).text_color(if *alert { p.alert } else { p.dim }).child(detail.clone()))),
                    )
                    .children(buttons(list)),
            });
        }
        div()
            .id("extension-page")
            .relative()
            .size_full()
            .child(track(&self.rects, A_PAGE))
            .child(div().id("extension-page-scroll").size_full().overflow_y_scroll().track_scroll(&self.page_scroll).child(body))
            .into_any_element()
    }

    /// Remove's question, on the page: what it does, its yes (↩) and no (Esc).
    fn ask_el(&self, e: &Extension, from: &Option<Vec<String>>, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        div()
            .relative()
            .flex()
            .flex_col()
            .gap(pt(Space::S))
            .p(pt(Space::M))
            .rounded(pt(Radius::CARD))
            .bg(alpha(p.alert, Fill::CARD))
            .border_1()
            .border_color(alpha(p.alert, Fill::EDGE))
            .child(track(&self.rects, A_ASK))
            .child(div().typed(TypeStyle::Body, p).font_weight(FontWeight::SEMIBOLD).text_color(p.text).child(remove_ask(&e.name, from)))
            .child(div().typed(TypeStyle::Callout, p).text_color(p.dim).child(REMOVE_WHY))
            .child(
                div()
                    .flex()
                    .gap(pt(Space::S))
                    .child(
                        press_el(("extension-ask", 0usize), format!("{REMOVE_YES} \u{21a9}"), Look::Alert, false, p)
                            .child(track(&self.rects, A_YES))
                            .on_click(cx.listener(|v, _, _, cx| v.confirm(cx))),
                    )
                    .child(
                        press_el(("extension-ask", 1usize), "Cancel \u{238b}".to_string(), Look::Plain, false, p)
                            .child(track(&self.rects, A_NO))
                            .on_click(cx.listener(|v, _, _, cx| v.cancel(cx))),
                    ),
            )
            .into_any_element()
    }

    /// Nothing to list: loading, why it couldn't load with Retry, or none yet.
    fn state_words(&self) -> (Option<&'static str>, String, String) {
        match &self.shown.failed {
            Some((why, offline)) => {
                let f = LoadFailure::of(why, *offline);
                (Some(f.icon()), f.title().into(), f.message)
            }
            None if self.shown.loading => (None, LOADING.into(), String::new()),
            None => (Some("puzzlepiece.extension"), EMPTY_TITLE.into(), EMPTY_NOTE.into()),
        }
    }

    fn state_el(&self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let (symbol, title, note) = self.state_words();
        let big = symbol.is_some();
        div()
            .relative()
            .flex_1()
            .flex()
            .items_center()
            .justify_center()
            .child(track(&self.rects, A_STATE))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(pt(Space::M))
                    .p(pt(Space::XL))
                    .max_w(pt(420.))
                    .children(symbol.map(|s| icon(s).size(44.).color(p.dim)))
                    .child(
                        div()
                            .typed(if big { TypeStyle::Title2 } else { TypeStyle::Callout }, p)
                            .when(big, |d| d.font_weight(FontWeight::BOLD))
                            .text_color(if big { p.text } else { p.dim })
                            .text_center()
                            .child(title),
                    )
                    .when(!note.is_empty(), |d| d.child(div().typed(TypeStyle::Callout, p).text_color(p.dim).text_center().child(note)))
                    .when(self.shown.failed.is_some(), |d| {
                        d.child(
                            press_el(("extension-retry", 0usize), "Retry".to_string(), Look::Plain, false, p)
                                .child(track(&self.rects, A_RETRY))
                                .on_click(cx.listener(|v, _, _, cx| v.ask_again(cx))),
                        )
                    }),
            )
            .into_any_element()
    }
}

/// How a button looks.
#[derive(Clone, Copy, PartialEq)]
enum Look {
    Plain,
    Main,
    Alert,
}

/// A button: bordered, or filled in the accent or the alert; `on`, the keys' ring round it.
fn press_el(id: (&'static str, usize), words: String, look: Look, on: bool, p: &Palette) -> gpui::Stateful<Div> {
    let (bg, fg, edge) = match look {
        Look::Plain => (None, p.text, p.edge),
        Look::Main => (Some(p.accent), p.ink, p.accent),
        Look::Alert => (Some(p.alert), p.alert_ink, p.alert),
    };
    div()
        .id(id)
        .relative()
        .flex_none()
        .px(pt(Space::S + 2.))
        .py(pt(3.))
        .rounded(pt(Radius::CHIP))
        .border_1()
        .border_color(edge)
        .children(bg.map(|c| div().absolute().top_0().left_0().right_0().bottom_0().rounded(pt(Radius::CHIP - 1.)).bg(c)))
        // the keys' ring, off the button so it's seen round one of its own colour
        .when(on, |d| {
            d.child(div().absolute().top(px(-4.)).left(px(-4.)).right(px(-4.)).bottom(px(-4.)).rounded(pt(Radius::CHIP + 3.)).border_2().border_color(p.accent))
        })
        .cursor_pointer()
        .typed(TypeStyle::Callout, p)
        .text_color(fg)
        .child(div().relative().child(words))
}

impl Focusable for ManagerView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for ManagerView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if std::mem::take(&mut self.reveal) {
            self.scroll_to_button();
        }
        forget(&self.rects, A_ROOT..A_END);
        a11y::request(window, cx);
        self.tick(cx);
        let p = palette(cx).clone();
        let keys_here = self.focus.is_focused(window);
        let wide = self.wide.get();
        let none = self.shown.rows().next().is_none();
        let picked = self.picked().cloned();
        let body = if none {
            self.state_el(&p, cx)
        } else if wide {
            let page = match &picked {
                Some(e) if !next_board::mcp_writes::is_server(e) => self.page_el(e, keys_here, &p, cx),
                _ => div().size_full().flex().items_center().justify_center().typed(TypeStyle::Callout, &p).text_color(p.dim).child(PICK).into_any_element(),
            };
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .child(div().flex_none().w(pt(LIST_WIDTH)).h_full().child(self.list_el(keys_here, &p, cx)))
                .child(div().flex_none().w(px(1.)).h_full().bg(p.edge))
                .child(div().flex_1().min_w_0().h_full().child(page))
                .into_any_element()
        } else {
            let inner = match &picked {
                Some(e) if self.on_page => self.page_el(e, keys_here, &p, cx),
                _ => self.list_el(keys_here, &p, cx),
            };
            div().flex_1().min_h_0().child(inner).into_any_element()
        };
        // the list stays under the banner when it couldn't be read again
        let stale = self.shown.failed.clone().filter(|_| !none).map(|(why, offline)| {
            stale_banner("extensions-stale", &why, offline, &p, cx.listener(|v, _, _, cx| v.ask_again(cx))).relative().child(track(&self.rects, A_RETRY))
        });
        let (cell, me, need) = (self.wide.clone(), cx.entity().downgrade(), window.rem_size() * (SIDE_BY_SIDE / 16.));
        div()
            .id("extensions")
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .child(track(&self.rects, A_ROOT))
            // its width decides how it's laid out: drawn again when that changes
            .child(
                canvas(
                    move |b, _, cx| {
                        if cell.replace(b.size.width >= need) != (b.size.width >= need) {
                            cx.defer(move |cx| {
                                let _ = me.update(cx, |_, cx| cx.notify());
                            });
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .children(stale)
            .child(body)
    }
}

impl Screen for ManagerView {
    fn rects(&self) -> Rects {
        self.rects.clone()
    }

    fn focus(&self, window: &Window, _cx: &App) -> Option<NodeId> {
        if !self.focus.is_focused(window) {
            return None;
        }
        Some(NodeId(if self.asking.is_some() {
            A_YES
        } else if self.on_page {
            if self.buttons().is_empty() { A_PAGE } else { A_BUTTON0 + self.button as u64 }
        } else {
            match self.at.as_ref().and_then(|id| self.shown.rows().position(|e| &e.id == id)) {
                Some(i) if i < ROWS => A_ROW0 + i as u64,
                _ => A_ROOT,
            }
        }))
    }

    fn fragment(&self, _cx: &App) -> Fragment {
        let rects = self.rects.borrow();
        let mut nodes: Vec<(NodeId, Node)> = vec![];
        let mut put = |id: u64, role: Role, label: String, author: String, press: bool, kids: Vec<NodeId>| -> Option<NodeId> {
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
            n.set_children(kids);
            n.set_bounds(arect(*b));
            nodes.push((NodeId(id), n));
            Some(NodeId(id))
        };
        let mut kids = vec![];
        if self.shown.rows().next().is_none() {
            let (_, title, note) = self.state_words();
            let label = if note.is_empty() { title } else { format!("{title}. {note}") };
            kids.extend(put(A_STATE, Role::Label, label, "extensions-state".into(), false, vec![]));
            kids.extend(put(A_RETRY, Role::Button, "Retry".into(), "extensions-retry".into(), true, vec![]));
        } else {
            kids.extend(put(A_RETRY, Role::Button, "Retry".into(), "extensions-retry".into(), true, vec![]));
            let mut rows = vec![];
            for (i, e) in self.shown.rows().enumerate().take(ROWS) {
                let update = words::update_to(e).map(|v| format!("update to {v}"));
                let said: Vec<String> = [Some(e.name.clone()), words::version(e), words::problem(e), update, Some(words::place(e))].into_iter().flatten().collect();
                rows.extend(put(A_ROW0 + i as u64, Role::ListItem, said.join(", "), format!("extension-{}", e.id), true, vec![]));
            }
            kids.extend(put(A_LIST, Role::List, "Extensions".into(), "extensions-list".into(), false, rows));
            if let Some(e) = self.picked() {
                let mut page = vec![];
                page.extend(put(A_BACK, Role::Button, "Extensions".into(), "extension-back".into(), true, vec![]));
                let named: Vec<String> = [Some(e.name.clone()), Some(page::under_name(e)), e.summary.clone(), words::adds(e), words::problem(e)].into_iter().flatten().collect();
                page.extend(put(A_NAME, Role::Heading, named.join(", "), "extension-name".into(), false, vec![]));
                let step = match self.step_of(&e.id) {
                    Some(Step::Working(w) | Step::Done(w) | Step::Failed(w)) => w,
                    None => String::new(),
                };
                page.extend(put(A_STEP, Role::Status, step, "extension-step".into(), false, vec![]));
                if let Some(from) = &self.asking {
                    let yes = put(A_YES, Role::Button, REMOVE_YES.into(), "extension-yes".into(), true, vec![]);
                    let no = put(A_NO, Role::Button, "Cancel".into(), "extension-no".into(), true, vec![]);
                    let ask = format!("{} {REMOVE_WHY}", remove_ask(&e.name, from));
                    page.extend(put(A_ASK, Role::Group, ask, "extension-ask".into(), false, yes.into_iter().chain(no).collect()));
                }
                let mut b = 0;
                for (i, l) in self.lines().into_iter().enumerate() {
                    let (role, label, buttons) = match l {
                        Line::Heading(t) => (Role::Heading, t.to_string(), vec![]),
                        Line::Note(t) => (Role::Label, t.to_string(), vec![]),
                        Line::Actions(list) => (Role::Group, "Actions".to_string(), list),
                        Line::Row { title, detail, buttons, .. } => (Role::Group, [title, detail].into_iter().filter(|w| !w.is_empty()).collect::<Vec<_>>().join(", "), buttons),
                    };
                    let mut mine = vec![];
                    for x in buttons {
                        mine.extend(put(A_BUTTON0 + b, Role::Button, x.words, format!("extension-button-{b}"), true, vec![]));
                        b += 1;
                    }
                    page.extend(put(A_LINE0 + i as u64, role, label, String::new(), false, mine));
                }
                kids.extend(put(A_PAGE, Role::Group, e.name.clone(), "extension-page".into(), false, page));
            }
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
        let row = |base: u64, most: usize| id.checked_sub(base).map(|i| i as usize).filter(|i| *i < most);
        match id {
            A_RETRY if click => self.ask_again(cx),
            A_BACK if click => self.leave_page(),
            A_YES if click => self.confirm(cx),
            A_NO if click => self.cancel(cx),
            _ => {
                if let Some(i) = row(A_ROW0, ROWS) {
                    let Some(e) = self.shown.rows().nth(i).map(|e| e.id.clone()) else { return false };
                    if click { self.open(&e, cx) } else { self.select(i) }
                } else if let Some(i) = row(A_BUTTON0, LINES) {
                    let Some(b) = self.buttons().get(i).cloned() else { return false };
                    self.at = self.picked().map(|e| e.id.clone());
                    self.on_page = true;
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

#[cfg(test)]
mod tests;
