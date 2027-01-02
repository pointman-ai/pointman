//! Settings: the Mac app's Settings window (macos/MessageBoardMac/Views/SettingsView.swift and the shared pages in
//! ios/MessageBoard/Settings), on GPUI. A sidebar of pages beside the page, as System Settings is: the account card,
//! then General, Appearance, Keys; Terminals, Agents & Extensions, Machines, Privacy & Security; Advanced.
//!
//! What it changes is this Mac's own, in next-theme's settings file: the theme, the zoom, notifications and vim keys.
//! What core keeps (devices, machines' keys, extensions) it reads through `Board`, and shows read-only until the board
//! has a write for each: your settings kept in core (where web links open, Today's sections, your terminal panes'
//! settings, this Mac's checks for updates, your keys) change through `Board::set_config`, Traces kept for through
//! `set_trace_days`.
//!
//! All of it by keys, as the Mac's: ↑↓ (or j/k) go through the pages, showing each at once; → Tab or Return go into
//! the page, whose rows are stops (↑↓, Return/Space, ←→, ⌫), and ← or Esc come back. ⌃Tab and ⌃⇧Tab are the next and
//! previous page from anywhere. / or ⌘F search every setting: ↑↓ through what's found, Return lands on it.

pub mod awake;
// dd-notify (VEL-105 step 2): Account's buttons, questions and Pair a Device's sheet
pub mod account;
// dd-notify (VEL-105 step 4): Agents' extension menu, holding back an agent, signing in
pub mod agents;
pub mod mcp_form;
// dd-security (VEL-105 step 3): Privacy & Security's machine keys and vault
pub mod security;
pub mod pages;
// EXT-190: an installed extension's own page, after the built-in ones
pub mod ext_pages;
pub mod rows;
pub mod storage;
pub mod today_edit;
// VEL-105 step 7 (dd-machines): Keep awake's Update <machine>'s node
pub mod awake_update;

use std::cell::Cell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui::{
    AnyElement, App, Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight, IntoElement, Keystroke,
    ListAlignment, ListOffset, ListState, Render, Rgba, Subscription, Window, WindowId, div, linear_color_stop, linear_gradient,
    list, prelude::*, px, relative, rems,
};
use next_actions::{Action, Keys, Stroke, Trigger, WAIT};
use next_board::SharedBoard;
use next_theme::settings::{self, Settings};
use next_theme::tokens::{Fill, Radius, Space, TypeStyle, Typed, alpha, pt};
use next_theme::{Palette, icon, palette, zoom};
use next_ui::a11y::{self, Fragment, Screen};
use next_ui::accesskit::{self, Action as A11yAction, ActionData, Node, NodeId, Role, Toggled};
use next_ui::{Rects, Submitted, TextInput, arect, forget, track};

use pages::{Hit, Item, Page};
use rows::{Data, Kind, Row, RowButton, Tone};

// this screen's node ids: 150,000-159,999
const A_ROOT: u64 = 150_000;
const A_SEARCH: u64 = 150_001;
const A_PAGES: u64 = 150_002;
const A_TITLE: u64 = 150_003;
const A_BODY: u64 = 150_004;
const A_HINTS: u64 = 150_005;
const A_RESULTS: u64 = 150_006;
/// Traces kept for's question before a shorter time, its Cancel and its Delete Older Words
pub const A_ASK: u64 = 150_007;
pub const A_ASK_CANCEL: u64 = 150_008;
pub const A_ASK_YES: u64 = 150_009;
/// Today's sections' editor (a sheet over the page), its Cancel and Save, and its rows from A_EDIT_ROW0
pub const A_EDIT: u64 = 150_050;
pub const A_EDIT_CANCEL: u64 = 150_051;
pub const A_EDIT_SAVE: u64 = 150_052;
pub const A_EDIT_ROW0: u64 = 150_060;
/// + the page's place in `Page::ALL`
const A_PAGE0: u64 = 150_010;
/// the line under the page's title, while the page is scrolled from its top: not a node, only where it was drawn
const A_TITLE_EDGE: u64 = 150_040;
/// + a search result's place
const A_RESULT0: u64 = 150_100;
/// + a theme's place among the swatches
const A_THEME0: u64 = 150_500;
/// + a choice's option
const A_OPTION0: u64 = 151_000;
/// + the row's place on the page
const A_ROW0: u64 = 152_000;
/// VEL-105: the buttons of the page's rows of buttons (`Kind::Buttons`), in the page's order, past the rows' own ids
const A_BTN0: u64 = 159_000;
const A_END: u64 = 160_000;

/// How often it looks at the board's version.
const FOLLOW: std::time::Duration = std::time::Duration::from_millis(500);
/// An opacity is saved once it rests this long, so held keys are one change (OpacityRow's 400 ms).
const OPACITY_REST: std::time::Duration = std::time::Duration::from_millis(400);

/// Where the keys are: the search field, the list of pages (as one), or the page (its row being `stop`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Search,
    Pages,
    Page,
}

/// What the window that hosts it is asked to do.
#[derive(Clone, Debug, PartialEq)]
pub enum SettingsEvent {
    /// Esc with the keys in the sidebar: close Settings
    Close,
}

/// Today's sections' editor: the list, the row picked (by its id), and why it couldn't save.
pub struct Editing {
    pub order: today_edit::TodayOrder,
    picked: Option<String>,
    pub problem: Option<String>,
}

impl Editing {
    /// the row picked: the one moved to, else the first
    pub fn current(&self) -> Option<String> {
        let rows = self.order.rows();
        rows.iter().find(|r| Some(&r.id) == self.picked.as_ref()).or(rows.first()).map(|r| r.id.clone())
    }
}

struct Recording {
    action: String,
    /// as one more key, not in place of its keys
    adding: bool,
    steps: Vec<Stroke>,
    /// bumped by each press, so only the last one's wait ends it
    generation: u64,
    _intercept: Subscription,
}

pub struct SettingsView {
    board: SharedBoard,
    file: PathBuf,
    settings: Settings,
    keys: Keys,
    data: Data,
    /// the board's version when `data` was read: a later one is read again (`follow`)
    seen: u64,
    page: Page,
    rows: Vec<Row>,
    /// the row the keys are on (a stop), on the page
    stop: Option<usize>,
    side: Side,
    search: Entity<TextInput>,
    hits: Vec<Hit>,
    found: usize,
    recording: Option<Recording>,
    /// why the last press while recording can't be the action's
    hint: Option<String>,
    /// what's wrong with an action's change, by its id (a clash, a file that isn't TOML)
    problems: HashMap<String, String>,
    /// a change that couldn't be saved, or one core turned down
    status: Option<String>,
    /// a shorter Traces kept for picked, waiting for its question's answer (Swift's `TraceKeepState.asking`)
    asking: Option<i32>,
    /// Today's sections' editor, while it's open (EditToday.swift's sheet)
    editing: Option<Editing>,
    /// a slider's value while it moves, until it's saved (OpacityRow's and VignetteRow's `moving`), by its row's id; each
    /// move bumps `opacity_moves`
    opacity_moving: Option<(String, f64)>,
    opacity_moves: u64,
    /// The slider row a press is dragging: it follows the pointer anywhere in the window until the button comes up.
    slider_drag: Option<usize>,
    zoom_to_apply: Option<f32>,
    /// the page the window's title last named (Swift's Settings window is titled with its page: "General")
    titled: Option<Page>,
    list: ListState,
    rects: Rects,
    focus: FocusHandle,
    /// the search let go of the keys: the next render hands them to the pages
    focus_pages: bool,
    /// Extensions' MCP server form, GitHub's sheet, a server's removal (mcp_form.rs)
    mcp: mcp_form::Mcp,
    /// VEL-105: what the launch asked to open over the first page, until it has (`then_at_launch`)
    opens_then: Option<Then>,
    /// the choice row whose pop-up menu is open (a Picker's menu), by its row
    menu: Option<usize>,
    /// the Mac's own window greys in the theme's light or dark, read as it draws: Swift's Settings is a grouped Form on
    /// the window's background, not on the theme's sky
    sys: next_theme::SystemWindow,
    /// when a click outside last closed it, and whose: a click on its own button just then closes it, not opens it again
    menu_closed: Option<(usize, std::time::Instant)>,
    /// EXT-190: an extension page's text field: the input, the row it types for (by its id) while it does, and whether
    /// it takes the keys once it's drawn
    ext_field: Entity<TextInput>,
    ext_typing: Option<String>,
    ext_focus: bool,
    /// EXT-182: a pane of one extension's page (`pane`), by the extension's id: no sidebar, search or title of its own
    pane: Option<String>,
    /// whether the keys are in this view: a pane's row the keys are on is tinted only while they are (VEL-227)
    keyed: bool,
    _subs: Vec<Subscription>,
}

/// The screen, its changes going to the settings file the app reads (`next_theme::settings::path()`).
pub fn view(board: SharedBoard, cx: &mut App) -> Entity<SettingsView> {
    view_with(board, settings::path(), cx)
}

/// The screen, its changes going to `file`.
pub fn view_with(board: SharedBoard, file: PathBuf, cx: &mut App) -> Entity<SettingsView> {
    cx.new(|cx| SettingsView::new(board, file, None, cx))
}

/// EXT-182: an extension's page in Settings as a pane of its own (the ⌘D picker's row for it): this same view on that
/// one page, so its rows, what they write and how they follow the board are Settings' own. The panel's strip has its
/// title; there's no sidebar or search, and ⌃Tab stays on it.
pub fn pane(board: SharedBoard, extension: &str, cx: &mut App) -> Entity<SettingsView> {
    pane_with(board, settings::path(), extension, cx)
}

/// The pane, its changes going to `file`.
pub fn pane_with(board: SharedBoard, file: PathBuf, extension: &str, cx: &mut App) -> Entity<SettingsView> {
    cx.new(|cx| SettingsView::new(board, file, Some(extension.to_string()), cx))
}

/// The page a pane of `extension`'s shows, by its place among the extensions' pages now; one past them while it has
/// none (removed since: the pane shows nothing).
fn pane_page(data: &Data, extension: &str) -> Page {
    let i = data.ext_pages.iter().position(|p| p.ext == extension).unwrap_or(ext_pages::MOST);
    Page::Extension(i.min(u8::MAX as usize) as u8)
}

/// Its own actions, for the menus and the keys (the app registers them): ⌘, opens it, as on every Mac app. Its keys
/// inside the window (⌃Tab, ↑↓, /, Esc) are its own, as the Mac's are, not window actions: ⌃Tab is Workflows' too.
pub fn actions() -> Vec<Action> {
    vec![Action::custom("settings.open", "Settings…", &["cmd+,"])]
}

fn tint(c: Rgba, a: f32) -> Rgba {
    Rgba { a, ..c }
}


/// SwiftUI's `.secondary.opacity(0.14)`: a picked page in the sidebar, a key cap, the "/" chip (SettingsView.swift:153, 231).
fn secondary_fill(p: &Palette) -> Rgba {
    alpha(p.dim, 0.14)
}

/// What's drawn on a fill of the tint (Tokens.swift `Tone.onChrome`): the sky's own colour where the theme has a chrome
/// of its own (black on Night's white), else the ink, as on its accent.
fn on_chrome(p: &Palette) -> Rgba {
    if p.chrome != p.accent { p.top } else { p.ink }
}

/// The page the next Settings window opens on, when the app asks (`open_on`): POINTMAN_NEXT_OPEN=settings-general's
/// still shows the page Swift's Settings opens on, with no keys pressed in it. Used once.
struct OpensOn(Page);
impl gpui::Global for OpensOn {}

/// The next Settings window opens on `page`, not the Account.
pub fn open_on(page: Page, cx: &mut App) {
    cx.set_global(OpensOn(page));
}

/// The page a new window opens on: the one asked for (once), else the Account.
fn first_page(cx: &mut App) -> Page {
    if cx.has_global::<OpensOn>() { cx.remove_global::<OpensOn>().0 } else { Page::Account }
}

/// VEL-105: what the next Settings window opens over its page, for a still with no keys pressed (POINTMAN_NEXT_OPEN):
/// the vault's first item's page (on Privacy & Security), or Pair a Device's sheet (on Account), or a keep-awake time's
/// editor (on Machines: its first time's, else a new one's, when the machine is on a schedule); VEL-154: Add MCP Server's
/// form signing in with a header, ⌫'s question up for it (on Agents). Used once.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Then {
    VaultItem,
    Pair,
    AwakeTime,
    McpHeaderAsk,
}
struct OpensThen(Then);
impl gpui::Global for OpensThen {}

/// The next Settings window opens `then` over the page `open_on` gave it.
pub fn open_then(then: Then, cx: &mut App) {
    cx.set_global(OpensThen(then));
}

/// The brand's mark (Brand.mark): white by night, black by day; an avatar with no photo is its colour, its initials the
/// sky's (the Swift Settings stills).
fn brand_mark(p: &Palette) -> Rgba {
    if p.dark { gpui::white() } else { gpui::black() }.into()
}

/// Whether a row sits in a section's rounded group (a grouped Form's rows), not between them (a header, a footer).
fn grouped(kind: &Kind) -> bool {
    !matches!(kind, Kind::Section(_) | Kind::Note(_))
}

fn tone(p: &Palette, t: Tone) -> Rgba {
    match t {
        Tone::Plain => p.dim,
        Tone::Good => p.done,
        Tone::Warm => p.warm,
        Tone::Alert => p.alert,
    }
}

impl EventEmitter<SettingsEvent> for SettingsView {}

impl SettingsView {
    fn new(board: SharedBoard, file: PathBuf, pane: Option<String>, cx: &mut Context<Self>) -> SettingsView {
        let search = cx.new(|cx| TextInput::new(cx, "Search settings").plain());
        let (mcp, mcp_subs) = mcp_form::Mcp::new(cx);
        let mut subs = vec![
            // how the app's updater checks, as it moves on (Settings › General › Updates)
            cx.observe_global::<rows::Updates>(|v: &mut SettingsView, cx| {
                v.data.updates = cx.try_global::<rows::Updates>().cloned();
                v.rebuild(false);
                cx.notify();
            }),
            cx.observe(&search, |v: &mut SettingsView, _, cx| v.searched(cx)),
            cx.subscribe(&search, |v: &mut SettingsView, _, _: &Submitted, cx| v.go_found(cx)),
            // Esc in the search (the input takes the key itself and says so): clear it, then give the keys back
            cx.subscribe(&search, |v: &mut SettingsView, _, _: &next_ui::text_input::Escaped, cx| {
                if v.query(cx).is_empty() {
                    v.side = Side::Pages;
                    v.focus_pages = true;
                } else {
                    v.set_query("", cx);
                }
                cx.notify();
            }),
        ];
        subs.extend(mcp_subs);
        // EXT-190: an extension page's field: Return, ↑ and ↓ keep what's typed, Esc leaves it as it was
        let ext_field = cx.new(|cx| TextInput::new(cx, "").plain());
        subs.push(cx.subscribe(&ext_field, |v: &mut SettingsView, _, k: &next_ui::text_input::MenuKey, cx| {
            use next_ui::text_input::MenuKey;
            match k {
                MenuKey::Accept | MenuKey::Down => v.ext_leave_field(true, 1, cx),
                MenuKey::Up => v.ext_leave_field(true, -1, cx),
                MenuKey::Cancel => v.ext_leave_field(false, 0, cx),
            }
        }));
        let settings = Settings::load_from(&file);
        let mut keys = Keys::builtin();
        keys.adopt(&board.borrow().your_keys());
        let mut data = Data::of(&*board.borrow());
        data.updates = cx.try_global::<rows::Updates>().cloned();
        data.test_board = cx.try_global::<rows::TestBoard>().cloned();
        let seen = board.borrow().version();
        // a pane's page is its extension's, and it never takes the page or sheet the app asked a new window to open on
        let page = match &pane {
            Some(e) => pane_page(&data, e),
            None => first_page(cx),
        };
        let opens_then = if pane.is_none() && cx.has_global::<OpensThen>() { Some(cx.remove_global::<OpensThen>().0) } else { None };
        let mut v = SettingsView {
            board,
            file,
            settings,
            keys,
            data,
            seen,
            page,
            rows: vec![],
            stop: None,
            side: if pane.is_some() { Side::Page } else { Side::Pages },
            search,
            hits: vec![],
            found: 0,
            recording: None,
            menu: None,
            menu_closed: None,
            sys: next_theme::system_window(cx),
            hint: None,
            problems: HashMap::new(),
            status: None,
            asking: None,
            editing: None,
            opacity_moving: None,
            opacity_moves: 0,
            slider_drag: None,
            zoom_to_apply: None,
            titled: None,
            list: ListState::new(0, ListAlignment::Top, px(400.)),
            rects: Rects::default(),
            focus: cx.focus_handle(),
            focus_pages: false,
            mcp,
            ext_field,
            ext_typing: None,
            ext_focus: false,
            opens_then,
            pane,
            keyed: true,
            _subs: subs,
        };
        v.rebuild(true);
        v.measure(cx);
        v.then_at_launch(cx);
        SettingsView::follow(cx);
        v
    }

    /// Looks at the board's version every half second while the view lives, as the app's window does: a live board's
    /// answers come after Settings opened (Traces kept for, the vault, your terminals), and show without opening it again.
    fn follow(cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(FOLLOW).await;
                let followed = this.update(cx, |v, cx| {
                    let _s = gpui::frame_stats::span("Settings: follow (500 ms board re-read)");
                    if v.board.borrow().version() != v.seen {
                        v.read_board();
                        v.rebuild(false);
                        cx.notify();
                    }
                    // VEL-105 step 4: a sign-in's link opens once core has it (agents.rs)
                    v.agents_follow(cx);
                    // and what New Secret…'s store came to (mcp_form.rs)
                    v.follow_new_secret(cx);
                    // a launch's vault item, once a live board's vault is in
                    v.then_at_launch(cx);
                });
                if followed.is_err() {
                    return;
                }
            }
        })
        .detach();
    }

    /// VEL-105 step 5: Clear Images, or Clear Everything, Downloads Too (Swift's StorageSection): the folders emptied off
    /// the main thread (a file being written stays), the board told after, then all of it measured again; a file that
    /// wouldn't go says why under the page.
    pub fn clear_media(&mut self, offline: bool, cx: &mut Context<Self>) {
        let Some((images, downloads)) = self.board.borrow().media_folders() else { return };
        let task = cx.background_spawn(async move {
            let a = next_board::clear_folder(&images);
            let b = if offline { next_board::clear_folder(&downloads) } else { Ok(()) };
            a.and(b)
        });
        cx.spawn(async move |this, cx| {
            let r = task.await;
            let _ = this.update(cx, |v, cx| {
                v.board.borrow_mut().forget_media(offline);
                v.status = r.err().map(|e| format!("Couldn't clear all of it: {e}"));
                v.measure(cx);
                v.rebuild(false);
                cx.notify();
            });
        })
        .detach();
    }

    /// VEL-105: what the launch asked to open over the page (`open_then`), once it can: the vault's first item once
    /// the vault's listed, Pair a Device's sheet at once (on the fixture: a live board makes a real code).
    fn then_at_launch(&mut self, cx: &mut Context<Self>) {
        let Some(then) = self.opens_then else { return };
        let done = match then {
            Then::VaultItem => !self.data.secrets.is_empty() && self.security_activate("security.vault", cx),
            Then::Pair => self.account_activate(account::PAIR, cx),
            Then::AwakeTime => self.awake_time_at_launch(cx),
            Then::McpHeaderAsk => self.mcp_header_ask_at_launch(cx),
        };
        if done {
            self.opens_then = None;
        }
    }

    /// Measures Pointman Next's own folder (the settings file's) on the background executor; Storage's row shows it
    /// once it's in.
    fn measure(&mut self, cx: &mut Context<Self>) {
        // VEL-105 step 5: and the images' copies and the downloads, where this board keeps them
        if let Some((images, downloads)) = self.board.borrow().media_folders() {
            let task = cx.background_spawn(async move { (storage::measure(&images), storage::measure(&downloads)) });
            cx.spawn(async move |this, cx| {
                let measured = task.await;
                let _ = this.update(cx, |v, cx| {
                    v.data.media = Some(measured);
                    v.rebuild(false);
                    cx.notify();
                });
            })
            .detach();
        }
        let Some(folder) = self.file.parent().map(Path::to_path_buf) else { return };
        let task = cx.background_spawn(async move { storage::measure(&folder) });
        cx.spawn(async move |this, cx| {
            let measured = task.await;
            let _ = this.update(cx, |v, cx| {
                v.data.storage = Some(measured);
                v.rebuild(false);
                cx.notify();
            });
        })
        .detach();
    }

    // ---- what it shows

    pub fn page(&self) -> Page {
        self.page
    }

    /// EXT-182: the extension whose page this pane shows; None: Settings itself.
    pub fn pane_extension(&self) -> Option<&str> {
        self.pane.as_deref()
    }

    /// The pane's title: its extension's page's ("Ambient").
    pub fn pane_title(&self) -> String {
        self.page_title(self.page)
    }

    /// The panel's keys come to the pane: on its row, else its first.
    pub fn take_keys(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.side = Side::Page;
        if self.stop.is_none() {
            self.stop = self.stops().first().copied();
        }
        window.focus(&self.focus);
        cx.notify();
    }

    pub fn side(&self) -> Side {
        self.side
    }

    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    pub fn hits(&self) -> Vec<String> {
        self.hits.iter().map(|i| i.id.clone()).collect()
    }

    /// A page's title: a built-in page's own, an extension's as its page says it (EXT-190).
    pub fn page_title(&self, page: Page) -> String {
        match page {
            Page::Extension(i) => self.data.ext_pages.get(i as usize).map_or_else(|| page.title().to_string(), |p| p.title.clone()),
            p => p.title().to_string(),
        }
    }

    /// Every page in the sidebar's order: the built-in ones, then the extensions' (EXT-190).
    pub fn all_pages(&self) -> Vec<Page> {
        Page::with(self.data.ext_pages.len())
    }

    /// the stop the keys are on: its id
    pub fn stop_id(&self) -> Option<&str> {
        self.stop.and_then(|i| self.rows.get(i)).and_then(|r| r.id.as_deref())
    }

    pub fn recording(&self) -> Option<&str> {
        self.recording.as_ref().map(|r| r.action.as_str())
    }

    pub fn problem(&self, action: &str) -> Option<&str> {
        self.problems.get(action).map(String::as_str)
    }

    /// the shorter Traces kept for whose question is up
    pub fn asking(&self) -> Option<i32> {
        self.asking
    }

    /// the line under the page: a change that couldn't be saved, or one core turned down
    pub fn status(&self) -> Option<&str> {
        self.status.as_deref()
    }

    /// Today's sections' editor, while it's open
    pub fn editing(&self) -> Option<&Editing> {
        self.editing.as_ref()
    }

    /// The settings file its changes go to
    pub fn file(&self) -> &Path {
        &self.file
    }

    fn file_text(&self) -> String {
        self.file.display().to_string().replace(&std::env::var("HOME").unwrap_or_default(), "~")
    }

    /// Builds the page's rows again from what it has; `fresh`: a new page, from its top.
    fn rebuild(&mut self, fresh: bool) {
        let stop_id = self.stop_id().map(str::to_string);
        let head = self.rows.first().cloned();
        self.rows = self.mcp_rows().unwrap_or_else(|| rows::rows(self.page, &self.data, &self.settings, &self.keys, &self.file_text()));
        if fresh {
            self.list.reset(self.rows.len());
            self.stop = None;
            self.menu = None;
        } else {
            // VEL-105: the same page drawn again keeps its place (a splice puts the list back at its top): a switch
            // turned at the foot of a long page, Storage measured, a board change while you read. Another page in its
            // place (a machine's, a vault item's, a form) starts at its top, as before.
            let top = self.list.logical_scroll_top();
            let n = self.list.item_count();
            self.list.splice(0..n, self.rows.len());
            if self.rows.first() == head.as_ref() && top.item_ix < self.rows.len() {
                self.list.scroll_to(top);
            }
            self.stop = stop_id.and_then(|id| self.rows.iter().position(|r| r.id.as_deref() == Some(&id)));
        }
    }

    /// Reads the board and the settings file again (the app's refresh, or a change from outside).
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        self.board.borrow_mut().refresh();
        self.read_board();
        self.reload_settings();
        self.measure(cx);
        cx.notify();
    }

    /// What the board has now, keeping what was measured here.
    fn read_board(&mut self) {
        let (storage, updates, test_board) = (self.data.storage.take(), self.data.updates.take(), self.data.test_board.take());
        let media = self.data.media.take();
        let here = std::mem::take(&mut self.data.awake);
        // VEL-105 step 2: Account's question or sheet stays up while the board's read again (account.rs)
        let account = std::mem::take(&mut self.data.account);
        let agents = std::mem::take(&mut self.data.agents);
        let security = security::keep(&mut self.data, &mut *self.board.borrow_mut());
        let board = self.board.borrow();
        self.seen = board.version();
        self.data = Data::of(&*board);
        // a pane follows its extension's page wherever the list puts it now
        if let Some(e) = &self.pane {
            self.page = pane_page(&self.data, e);
        }
        security::put(&mut self.data, &*board, security);
        self.data.account = account;
        self.data.agents = agents;
        // your keys as core has them now (VEL-108)
        self.keys.adopt(&board.your_keys());
        self.data.storage = storage;
        self.data.mac_off = next_board::notify::MAC_OFF.load(std::sync::atomic::Ordering::Relaxed);
        self.data.media = media;
        self.data.updates = updates;
        self.data.test_board = test_board;
        let now = self.data.awake.now;
        self.data.awake = awake::Here { now, offset: awake::tz_offset(now), ..here };
        // the opacity shows as it moves until it's saved; the editor follows your order changed elsewhere
        if let Some((id, v)) = &self.opacity_moving {
            rows::set_slider_value(&mut self.data, id, *v);
        }
        if let Some(e) = self.editing.as_mut() {
            e.order.follow(&self.data.today_sections);
        }
    }

    fn reload_settings(&mut self) {
        self.settings = Settings::load_from(&self.file);
        self.rebuild(false);
    }

    fn stops(&self) -> Vec<usize> {
        self.rows.iter().enumerate().filter(|(_, r)| r.id.is_some()).map(|(i, _)| i).collect()
    }

    // ---- moving about

    /// Shows a page, the keys in the sidebar.
    pub fn show(&mut self, page: Page, cx: &mut Context<Self>) {
        self.stop_recording();
        if page != self.page {
            self.data.awake.open = None;
            self.data.awake.asking = false;
            self.data.awake.editing = None;
            self.data.awake.removed = None;
            self.security_show(page);
            self.account_show(page);
            self.agents_show();
        }
        self.drop_mcp(cx);
        // EXT-190: a field being typed in on the page left goes as it was
        if page != self.page {
            self.ext_leave_field(false, 0, cx);
        }
        self.page = page;
        self.side = Side::Pages;
        self.rebuild(true);
        cx.notify();
    }

    /// The app asks for `page` from outside the window (the sidebar's avatar asks for the Account): the page as a new
    /// window opens on it, any search cleared and the keys in the sidebar. A sheet or question that's up stays, and so
    /// does its page: they're modal here, as they are to the keys.
    pub fn open_page(&mut self, page: Page, cx: &mut Context<Self>) {
        if self.editing.is_some() || self.asking.is_some() || self.mcp.github || self.mcp.removing.is_some() || self.data.security.asking.is_some()
            || self.data.account.asking.is_some()
            || self.data.account.pairing
            || self.data.agents.menu.is_some()
            || self.data.agents.asking.is_some()
            || self.data.agents.picker.is_some()
        {
            return;
        }
        self.set_query("", cx);
        self.show(page, cx);
        self.focus_pages = true;
    }

    /// The page `by` along (⌃Tab, ⌃⇧Tab, ↑↓ in the sidebar).
    pub fn step_page(&mut self, by: i32, cx: &mut Context<Self>) {
        self.show(self.page.step_in(by, self.data.ext_pages.len()), cx);
    }

    /// Into the page: its first stop.
    pub fn enter_page(&mut self, cx: &mut Context<Self>) {
        self.side = Side::Page;
        self.stop = self.stops().first().copied();
        self.reveal();
        cx.notify();
    }

    /// Back to the sidebar from the page.
    pub fn back(&mut self, cx: &mut Context<Self>) {
        self.stop_recording();
        self.side = Side::Pages;
        self.stop = None;
        cx.notify();
    }

    /// Puts the keys on a row of the page (a click, a search's landing).
    pub fn select(&mut self, ix: usize, cx: &mut Context<Self>) {
        if self.rows.get(ix).is_some_and(|r| r.id.is_some()) {
            if self.stop != Some(ix) {
                self.stop_recording();
            }
            self.side = Side::Page;
            self.stop = Some(ix);
            self.reveal();
            cx.notify();
        }
    }

    /// The next stop down (1) or up (-1); up from the first goes nowhere.
    pub fn move_stop(&mut self, by: i32, cx: &mut Context<Self>) {
        let stops = self.stops();
        let at = self.stop.and_then(|s| stops.iter().position(|x| *x == s));
        let next = match at {
            None => stops.first().copied(),
            Some(i) => stops.get((i as i32 + by).max(0) as usize).copied().or(Some(stops[i])),
        };
        if next != self.stop {
            self.stop_recording();
        }
        self.stop = next;
        self.reveal();
        cx.notify();
    }

    /// The keys' row brought into sight. A row the list has to scroll up to goes to its top, so a section's first row
    /// takes its header along (the header under the title, its own space above it scrolled past), and the page's
    /// first row the page's top (a machine's name and status over For now), else ↑ alone never shows them.
    fn reveal(&mut self) {
        let Some(ix) = self.stop else { return };
        // the rows that aren't stops right above this one: a section's header (and the note over it), or the page's head
        let mut from = ix;
        while from > 0 && self.rows.get(from - 1).is_some_and(|r| r.id.is_none()) {
            from -= 1;
        }
        let top = self.list.logical_scroll_top();
        if from == 0 {
            if top.item_ix > 0 || top.offset_in_item > px(0.) {
                self.list.scroll_to(ListOffset { item_ix: 0, offset_in_item: px(0.) });
            }
        } else if let Some(h) = (from..ix).rev().find(|&i| matches!(self.rows[i].kind, Kind::Section(_))) {
            let space = self.header_space();
            if top.item_ix > h || (top.item_ix == h && top.offset_in_item > space) {
                self.list.scroll_to(ListOffset { item_ix: h, offset_in_item: space });
            }
        }
        // a row the list hasn't laid out yet counts as no height to `scroll_to_reveal_item`, so one far below the
        // top (a jump to it, or a page longer than the window) stayed out of sight: put its section's head at the top
        // instead, and the next frame's measure keeps it in view
        if ix > top.item_ix && self.list.bounds_for_item(ix).is_none() {
            self.list.scroll_to(ListOffset { item_ix: from, offset_in_item: px(0.) });
            return;
        }
        self.list.scroll_to_reveal_item(ix);
    }

    /// The space over a section's header that isn't the page's first (row_el: XL + XS), in the list's pixels: a point
    /// is the zoom's pixels (pt: a rem is 16 px at 100%, and the zoom is the rem size).
    fn header_space(&self) -> gpui::Pixels {
        px((Space::XL + Space::XS) * next_theme::zoom::snap(self.settings.zoom))
    }

    // ---- what a stop does

    /// Return or Space on the stop: turns a switch, records a key.
    pub fn activate(&mut self, window: Option<&Window>, cx: &mut Context<Self>) {
        let Some(row) = self.stop.and_then(|i| self.rows.get(i)).cloned() else { return };
        if self.page == Page::Machines {
            if let Some(id) = row.id.as_deref() {
                if self.awake_activate(id, cx) {
                    return;
                }
            }
        }
        // VEL-105 step 2: Account's buttons (account.rs)
        if self.page == Page::Account && row.id.as_deref().is_some_and(|id| self.account_activate(id, cx)) {
            return;
        }
        // VEL-105 step 4: Agents' extension menus and held-back agents (agents.rs)
        if self.page == Page::Agents && row.id.as_deref().is_some_and(|id| self.agents_activate(id, cx)) {
            return;
        }
        if self.page == Page::Security && row.id.as_deref().is_some_and(|id| self.security_activate(id, cx)) {
            return;
        }
        // VEL-105 step 4: Return on a header's or variable's secret is New Secret… (Swift's stop's `activate`)
        if let Some(i) = row.id.as_deref().filter(|_| self.mcp.form.is_some()).and_then(mcp_form::secret_value_ix) {
            self.new_secret(i, cx);
            return;
        }
        match row.kind {
            Kind::Toggle { on, .. } => self.toggle(row.id.as_deref(), !on, cx),
            Kind::Key { action, .. } => self.record(action, false, window, cx),
            // the MCP server form's and the Extensions page's (mcp_form.rs)
            Kind::Field { .. } => self.start_typing(row.id.as_deref().unwrap_or_default(), cx),
            Kind::Button { .. } => self.press_button(row.id.as_deref().unwrap_or_default(), cx),
            // VEL-105: a row of buttons presses its picked one
            Kind::Buttons { buttons, picked } => {
                if let Some(b) = buttons.get(picked).filter(|b| b.enabled) {
                    self.press_button(&b.id, cx);
                }
            }
            Kind::Info { .. } if row.id.as_deref().is_some_and(rows::opens) => self.open_today(cx),
            Kind::Info { .. } => {
                self.open_row(row.id.as_deref().unwrap_or_default(), cx);
            }
            _ => {}
        }
    }

    // ---- Machines' Keep awake (awake.rs)

    /// Return on a row of Machines: a machine of the list opens its page; on a page, what the row does. False: not one
    /// of these.
    /// VEL-105: the launch's keep-awake time (`Then::AwakeTime`), once the nodes are in: Machines on the machine kept awake
    /// on a schedule (POINTMAN_NEXT_SCHEDULE=1 gives the fixture's Air one), else the list's first, and its first time's
    /// editor open (else a new one's); a machine on no schedule has no times, and shows as it is. Tried once.
    fn awake_time_at_launch(&mut self, cx: &mut Context<Self>) -> bool {
        use next_board::awake::{Mode, settings, shown_mode};
        if self.data.nodes.is_empty() {
            return false;
        }
        if awake::shown(&self.data).is_none() {
            let scheduled = self
                .data
                .nodes
                .iter()
                .find(|n| shown_mode(&settings(n)) == Mode::MODE_SCHEDULE)
                .and_then(|n| n.machine.as_option().map(|m| m.name.clone()));
            let id = scheduled.map(|m| format!("machines.machine.{m}")).unwrap_or_else(|| "machines.list".into());
            self.awake_activate(&id, cx);
        }
        // its first time's editor, else a new one's, each only if its row's there: "machines.time.0" with no time 0
        // opens nothing yet counts as done, and Add a time… on no schedule would leave an unseen draft
        let first = ["machines.time.0", "machines.time.add"].into_iter().find(|id| self.rows.iter().any(|r| r.id.as_deref() == Some(*id)));
        if let Some(first) = first {
            self.awake_activate(first, cx);
        }
        // the editor is under Times, below a window's fold: Times at the top, as if scrolled there. A reveal can't do
        // it yet: rows a rebuild made have no height until they're drawn, so it leaves the page at its top.
        // Its header's own space above it is scrolled past too, so Times sits under the title as a page's first
        // section does (row_el: XL + XS above a header that isn't first; loupe saw an empty band)
        if let Some(ix) = self.rows.iter().position(|r| matches!(&r.kind, Kind::Section(t) if t == "Times")) {
            self.list.scroll_to(ListOffset { item_ix: ix, offset_in_item: self.header_space() });
        }
        true
    }

    fn awake_activate(&mut self, id: &str, cx: &mut Context<Self>) -> bool {
        if awake::shown(&self.data).is_none() {
            let all = next_board::awake::machines(&self.data.nodes);
            let m = if id == "machines.list" { all.first().cloned() } else { id.strip_prefix("machines.machine.").map(str::to_string) };
            let Some(m) = m else { return false };
            self.data.awake.open = Some(m);
            self.data.awake.asking = false;
            self.data.awake.editing = None;
            self.data.awake.removed = None;
            self.rebuild(false);
            self.stop = self.stops().first().copied();
            self.reveal();
            cx.notify();
            return true;
        }
        // VEL-105 step 7 (dd-machines): Update <machine>'s node (awake_update.rs)
        if self.update_node(id, cx) {
            return true;
        }
        match awake::activate(&self.data, id) {
            Some(act) => {
                self.awake_act(act, cx);
                true
            }
            None => false,
        }
    }

    /// The machine page's own keys from any row (1–4, S, Z), ⌫ on a session, and Esc. True: it was the page's.
    fn awake_key(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        let Some(machine) = awake::shown(&self.data) else { return false };
        let several = next_board::awake::machines(&self.data.nodes).len() > 1;
        match key {
            // VEL-105 step 5a: Esc folds a time's editor away unsaved (Swift's Cancel)
            "escape" if awake::editing(&self.data).is_some() => self.awake_act(awake::Act::Close, cx),
            "escape" if self.data.awake.asking => self.awake_act(awake::Act::Fold(false), cx),
            "escape" if several => {
                // back to the list, the keys on the machine
                self.data.awake = awake::Here { open: None, asking: false, editing: None, removed: None, ..self.data.awake.clone() };
                self.rebuild(false);
                let all = next_board::awake::machines(&self.data.nodes);
                let id = match all.iter().position(|m| *m == machine) {
                    Some(0) | None => "machines.list".to_string(),
                    Some(_) => format!("machines.machine.{machine}"),
                };
                self.stop = self.rows.iter().position(|r| r.id.as_deref() == Some(&id));
                self.reveal();
                cx.notify();
            }
            // ⌫ on a session ends it; on a time (VEL-105 step 5a) removes it
            "delete" => match awake::delete(&self.data, self.stop_id().unwrap_or_default()) {
                Some(act) => self.awake_act(act, cx),
                None => return false,
            },
            k => match awake::key(&self.data, k) {
                Some(act) => self.awake_act(act, cx),
                None => return false,
            },
        }
        true
    }

    /// Does what a press on the machine page asked: a change to the board (yours to make only), or the date row.
    fn awake_act(&mut self, act: awake::Act, cx: &mut Context<Self>) {
        let Some(machine) = awake::shown(&self.data) else { return };
        match act {
            awake::Act::Save(edit) => {
                if !awake::can_change(&self.data, &machine) {
                    return;
                }
                let ended = matches!(edit, next_board::awake::Edit::Session(None)) && self.stop_id() == Some("machines.session");
                let from_row = matches!(edit, next_board::awake::Edit::Session(Some(_))) && self.stop_id() == Some("machines.untilrow");
                self.data.awake.asking &= !from_row;
                // another change: a removed time's Undo line goes
                self.data.awake.removed = None;
                let r = self.board.borrow_mut().keep_awake(&machine, edit);
                self.status = r.err();
                self.read_board();
                self.rebuild(false);
                if ended || from_row {
                    // the row went: the keys go on to the one it gave way to (Swift's session → hour, until row → its row)
                    let to = if ended { "machines.hour" } else { "machines.for" };
                    self.stop = self.rows.iter().position(|r| r.id.as_deref() == Some(to));
                }
            }
            awake::Act::Fold(open) => {
                if !awake::can_change(&self.data, &machine) {
                    return;
                }
                self.data.awake.asking = open;
                if open {
                    self.data.awake.until = next_quarter(self.data.awake.now + 3600);
                }
                self.rebuild(false);
                let to = if open { "machines.untilrow" } else { "machines.for" };
                self.stop = self.rows.iter().position(|r| r.id.as_deref() == Some(to));
                self.side = Side::Page;
            }
            awake::Act::Shift(by) => {
                self.data.awake.until = (self.data.awake.until + by as i64 * 900).max(self.data.awake.now);
                self.rebuild(false);
            }
            // VEL-105 step 5a: Times and the time's editor (awake.rs)
            act => {
                if !awake::can_change(&self.data, &machine) {
                    return;
                }
                let (save, to) = awake::times_act(&mut self.data, act);
                if let Some(edit) = save {
                    let r = self.board.borrow_mut().keep_awake(&machine, edit);
                    self.status = r.err();
                    self.read_board();
                }
                self.rebuild(false);
                if let Some(to) = to {
                    self.stop = self.rows.iter().position(|r| r.id.as_deref() == Some(to.as_str())).or(self.stop);
                }
                self.side = Side::Page;
            }
        }
        self.reveal();
        cx.notify();
    }

    /// ← or → on the stop: the choice before or after. False: nothing here to change.
    pub fn change(&mut self, by: i32, cx: &mut Context<Self>) -> bool {
        let Some(row) = self.stop.and_then(|i| self.rows.get(i)).cloned() else { return false };
        if let Some(act) = row.id.as_deref().filter(|_| self.page == Page::Machines).and_then(|id| awake::shift(id, by)) {
            self.awake_act(act, cx);
            return true;
        }
        match row.kind {
            Kind::Choice { options, current, .. } => {
                // ←→ go round the secrets, not New Secret… (Swift's `cycled`): Return or a click opens that
                let n = options.iter().filter(|o| *o != mcp_form::NEW_OPTION).count().max(1) as i32;
                let next = if row.id.as_deref().is_some_and(rows::wraps) { (current as i32 + by).rem_euclid(n) } else { (current as i32 + by).clamp(0, n - 1) };
                self.choose(row.id.as_deref(), next as usize, cx);
                true
            }
            Kind::Slider { value, least, .. } => {
                let next = rows::stepped(value, by, least);
                if next != value
                    && let Some(id) = &row.id
                {
                    self.set_slider(id, next, cx);
                }
                true
            }
            Kind::Themes { options, current } => {
                let next = (current as i32 + by).rem_euclid(options.len() as i32) as usize;
                self.set_theme(&options[next], cx);
                true
            }
            _ => false,
        }
    }

    /// A choice's `k`th option picked (←→, a click), by its row's id.
    fn choose(&mut self, id: Option<&str>, k: usize, cx: &mut Context<Self>) {
        if let Some(edit) = id.and_then(|i| awake::choose(i, k)) {
            self.awake_act(awake::Act::Save(edit), cx);
            return;
        }
        match id {
            Some("security.traces") => {
                if let Some(new) = self.data.trace_days.and_then(|d| rows::trace_choices(d).get(k).copied()) {
                    self.pick_trace(new, cx);
                }
            }
            Some("general.links") => {
                if let Some((open, _)) = rows::LINKS_CHOICES.get(k).filter(|(o, _)| *o != self.data.links_open) {
                    self.send_config(next_board::LINKS_KEY, serde_json::json!(open.word()), cx);
                }
            }
            Some("terminals.on-exit") => {
                if let Some(o) = next_board::OnExit::ALL.get(k).filter(|o| **o != self.data.terminal_config.on_exit) {
                    self.send_config(next_board::TERMINAL_ON_EXIT_KEY, serde_json::json!(o.word()), cx);
                }
            }
            Some("appearance.pane-bar") => {
                if let Some(b) = next_board::PaneBar::ALL.get(k).filter(|b| **b != self.data.look_config.bar) {
                    self.send_config(next_board::PANES_BAR_KEY, serde_json::json!(b.word()), cx);
                }
            }
            Some("terminals.theme") => {
                let themes = rows::terminal_themes();
                let now = themes.iter().position(|(id, _)| *id == self.data.terminal_config.theme).unwrap_or(0);
                if let Some((id, _)) = themes.get(k).filter(|_| k != now) {
                    self.send_config(next_board::TERMINAL_THEME_KEY, serde_json::json!(id), cx);
                }
            }
            Some(id) if id.starts_with("mcp.edit.") => self.mcp_choose(id, k, cx),
            // EXT-190: an extension page's choice, its word written to its key
            Some(id) if id.starts_with(ext_pages::PREFIX) => {
                if let Some(s) = ext_pages::setting(&self.data, id)
                    && let Some(v) = ext_pages::choice_value(&s, k)
                    && ext_pages::value(&self.data, &s) != v
                {
                    self.send_config(&s.key, v, cx);
                }
            }
            Some("general.notifications") => {
                if let Some(l) = next_board::notify::Level::ALL.get(k) {
                    self.set_notifications(*l, cx);
                }
            }
            // VEL-105 step 5b, dd-termapp
            Some("terminals.app") => {
                let (apps, now) = rows::terminal_app_choices(&self.data, &self.settings);
                if let Some(app) = apps.get(k).filter(|_| k != now) {
                    self.set_terminal_app(*app, cx);
                }
            }
            _ => self.set_zoom_step(k, cx),
        }
    }

    /// One of your settings kept in core (`Board::set_config`): shown at once, core told after. Why it couldn't be
    /// sent shows under the page, as Swift's notice ("Couldn't save that: …"); one core turns down comes back the same
    /// way (`refused`). This Mac's own says "for this Mac", as Swift's Updates does.
    fn send_config(&mut self, key: &str, value: serde_json::Value, cx: &mut Context<Self>) {
        let r = self.board.borrow_mut().set_config(vec![(key.to_string(), value)]);
        let line = next_board::config_writes::refused_line(&[key.to_string()]);
        self.status = r.err().map(|e| format!("{line}: {e}"));
        self.read_board();
        self.rebuild(false);
        cx.notify();
    }

    // ---- EXT-190: an extension page's text field

    /// The extension page's field the keys type in, by its row's id.
    pub fn ext_typing(&self) -> Option<&str> {
        self.ext_typing.as_deref()
    }

    /// Return on an extension page's field: the keys type in it, from its words now.
    pub fn ext_start_typing(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(row) = self.rows.iter().find(|r| r.id.as_deref() == Some(id)) else { return };
        let Kind::Field { value, placeholder, .. } = row.kind.clone() else { return };
        self.ext_typing = Some(id.to_string());
        self.ext_field.update(cx, |f, cx| {
            f.set_text(&value, cx);
            f.set_placeholder(&placeholder, cx);
            f.set_menu_open(true);
        });
        self.ext_focus = true;
        cx.notify();
    }

    /// Out of the field: `keep` writes what's typed to its key (empty: back to its default; a number's field that
    /// isn't one says so and keeps nothing), then the keys go `by` rows on.
    pub fn ext_leave_field(&mut self, keep: bool, by: i32, cx: &mut Context<Self>) {
        self.ext_leave(keep, by, true, cx);
    }

    /// As `ext_leave_field`; `refocus`: the page takes the keys back (not when another input has them already).
    fn ext_leave(&mut self, keep: bool, by: i32, refocus: bool, cx: &mut Context<Self>) {
        let Some(id) = self.ext_typing.take() else { return };
        let text = self.ext_field.read(cx).value().to_string();
        self.ext_field.update(cx, |f, cx| {
            f.set_menu_open(false);
            f.set_text("", cx);
        });
        self.focus_pages |= refocus;
        if keep && let Some(s) = ext_pages::setting(&self.data, &id) {
            match ext_pages::typed_value(&s, &text) {
                Some(v) if Some(&v) != self.data.config.get(&s.key).or(Some(&serde_json::Value::Null)) => self.send_config(&s.key, v, cx),
                Some(_) => {}
                None => self.status = Some(format!("{} takes a number", s.title)),
            }
        }
        self.rebuild(false);
        if by != 0 {
            self.move_stop(by, cx);
        }
        cx.notify();
    }

    /// The terminal opacity moved (←→, the tree): shown at once, and saved once it rests, so held keys are one change.
    pub fn set_opacity(&mut self, value: f64, cx: &mut Context<Self>) {
        self.set_slider("terminals.opacity", value, cx);
    }

    /// A slider moved (←→, the tree), by its row's id: the terminal's or the panes' opacity, or the vignette. Shown at once,
    /// and saved once it rests, so held keys are one change (OpacityRow, VignetteRow).
    pub fn set_slider(&mut self, id: &str, value: f64, cx: &mut Context<Self>) {
        let Some((_, least)) = rows::slider(&self.data, id) else { return };
        let value = rows::stepped(value, 0, least);
        if let Some((was, v)) = self.opacity_moving.take()
            && was != id
            && let Some((key, _)) = rows::slider(&self.data, &was)
        {
            // another slider's move, still resting: saved now, not lost
            self.send_config(&key, serde_json::json!(v), cx);
        }
        self.opacity_moving = Some((id.to_string(), value));
        rows::set_slider_value(&mut self.data, id, value);
        self.rebuild(false);
        self.opacity_moves += 1;
        let moves = self.opacity_moves;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(OPACITY_REST).await;
            let _ = this.update(cx, |v, cx| {
                if v.opacity_moves == moves {
                    v.save_opacity(cx);
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn save_opacity(&mut self, cx: &mut Context<Self>) {
        if let Some((id, v)) = self.opacity_moving.take()
            && let Some((key, _)) = rows::slider(&self.data, &id)
        {
            self.send_config(&key, serde_json::json!(v), cx);
        }
    }

    // ---- Today's sections' editor (EditToday.swift's Mac sheet)

    /// Return on Today's sections: the editor, from your order as it is.
    pub fn open_today(&mut self, cx: &mut Context<Self>) {
        self.editing = Some(Editing { order: today_edit::TodayOrder::new(&self.data.today_sections), picked: None, problem: None });
        cx.notify();
    }

    /// ↑↓ in the editor: the row before or after, stopping at either end.
    pub fn edit_step(&mut self, by: i32, cx: &mut Context<Self>) {
        let Some(e) = self.editing.as_mut() else { return };
        let rows: Vec<String> = e.order.rows().iter().map(|r| r.id.clone()).collect();
        let i = e.current().and_then(|c| rows.iter().position(|r| *r == c)).unwrap_or(0) as i32;
        e.picked = rows.get((i + by).clamp(0, rows.len() as i32 - 1) as usize).cloned();
        cx.notify();
    }

    /// ⌥↑↓: the row picked up or down, if it's shown.
    pub fn edit_move(&mut self, by: i32, cx: &mut Context<Self>) {
        let Some(e) = self.editing.as_mut() else { return };
        if let Some(id) = e.current() {
            e.order.move_by(&id, by);
            e.picked = Some(id);
        }
        cx.notify();
    }

    /// Space: the row picked hidden or shown, the pick staying on it (`id`: that row, a click's).
    pub fn edit_toggle(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        let Some(e) = self.editing.as_mut() else { return };
        if let Some(id) = id.or_else(|| e.current()) {
            e.order.toggle(&id);
            e.picked = Some(id);
        }
        cx.notify();
    }

    /// ⌫: the row picked hidden, if it's shown.
    pub fn edit_hide(&mut self, cx: &mut Context<Self>) {
        let Some(e) = self.editing.as_mut() else { return };
        if let Some(id) = e.current().filter(|id| e.order.is_shown(id)) {
            e.order.hide(&id);
            e.picked = Some(id);
        }
        cx.notify();
    }

    /// Save (Return): your order to the board, shown at once; nothing changed, it just closes. Why it couldn't be sent
    /// stays in the editor, as Swift's "Couldn't save: …".
    pub fn edit_save(&mut self, cx: &mut Context<Self>) {
        let Some(e) = self.editing.as_mut() else { return };
        if e.order.changed() {
            let ids = e.order.ids().to_vec();
            if let Err(why) = self.board.borrow_mut().set_config(vec![(next_board::TODAY_KEY.into(), serde_json::json!(ids))]) {
                e.problem = Some(format!("Couldn't save: {why}"));
                cx.notify();
                return;
            }
        }
        self.editing = None;
        self.read_board();
        self.rebuild(false);
        cx.notify();
    }

    /// Cancel (Esc): nothing sent.
    pub fn edit_cancel(&mut self, cx: &mut Context<Self>) {
        self.editing = None;
        cx.notify();
    }

    /// Traces kept for picked, by the workspace's owner or an admin (TraceKeepState.pick): a shorter time deletes words,
    /// so it asks first; a longer one goes at once.
    pub fn pick_trace(&mut self, new: i32, cx: &mut Context<Self>) {
        let Some(days) = self.data.trace_days else { return };
        if new == days || !self.data.owns_workspace {
            return;
        }
        if rows::trace_shortens(days, new) {
            self.asking = Some(new);
            cx.notify();
        } else {
            self.send_trace(new, cx);
        }
    }

    /// The question's Delete Older Words (↩): the shorter time goes.
    pub fn confirm_trace(&mut self, cx: &mut Context<Self>) {
        if let Some(new) = self.asking.take() {
            self.send_trace(new, cx);
        }
    }

    /// The question's Cancel (Esc): nothing sent.
    pub fn cancel_trace(&mut self, cx: &mut Context<Self>) {
        self.asking = None;
        cx.notify();
    }

    /// To the board: shown at once, core told after (`Board::set_trace_days`).
    fn send_trace(&mut self, new: i32, cx: &mut Context<Self>) {
        let r = self.board.borrow_mut().set_trace_days(new);
        self.status = r.err().map(|e| format!("{}: {e}", next_board::TRACES_REFUSED));
        self.read_board();
        self.rebuild(false);
        cx.notify();
    }

    /// A change core turned down, put back already (the app's window takes it from the board and hands it here): says
    /// why under the page, as Swift's does under the row.
    pub fn refused(&mut self, line: String, cx: &mut Context<Self>) {
        self.status = Some(line);
        self.read_board();
        self.rebuild(false);
        cx.notify();
    }

    fn saved(&mut self, r: Result<(), String>, cx: &mut Context<Self>) {
        self.status = r.err();
        self.reload_settings();
        cx.notify();
    }

    /// A switch's row (by its id) turned on or off.
    fn toggle(&mut self, id: Option<&str>, on: bool, cx: &mut Context<Self>) {
        if let Some(act) = id.and_then(|i| awake::toggle(i, on)) {
            self.awake_act(act, cx);
            return;
        }
        match id {
            Some(id) if id.starts_with("mcp.edit.") => {
                self.mcp_toggle(id, on, cx);
            }
            // EXT-190: an extension page's switch, written to its key
            Some(id) if id.starts_with(ext_pages::PREFIX) => {
                if let Some(s) = ext_pages::setting(&self.data, id) {
                    self.send_config(&s.key, serde_json::json!(on), cx);
                }
            }
            Some("keys.vim") => self.set_vim(on, cx),
            Some("keys.hints") => self.send_config(next_board::HINTS_KEY, serde_json::json!(on), cx),
            // this Mac's own, on its own layer (Swift's setMacUpdates)
            Some("general.updates") => self.send_config(next_board::MAC_UPDATES_KEY, serde_json::json!(on), cx),
            // dd-panes: every device's (app.toml), as Swift's AgentPanesSection saves it
            Some("agents.panes") => self.send_config(next_board::arranged::AGENTS_KEY, serde_json::json!(on), cx),
            Some("general.share-panes") => self.set_share_panes(on, cx),
            _ => {}
        }
    }

    /// VEL-105 step 5: Share panes with my other devices (Swift's SharePanesSection): the board's, shown at once, core
    /// told after; why it couldn't be sent shows under the page as Swift's notice ("Couldn't change that: …"), and one
    /// core turns down comes back the same way (`refused`).
    pub fn set_share_panes(&mut self, on: bool, cx: &mut Context<Self>) {
        let r = self.board.borrow_mut().share_panes(on);
        self.status = r.err().map(|e| format!("{}: {e}", next_board::SHARE_PANES_REFUSED));
        self.read_board();
        self.rebuild(false);
        cx.notify();
    }

    /// MB-1122: Notify me about, this Mac's own (`notifications` in the settings file)
    pub fn set_notifications(&mut self, level: next_board::notify::Level, cx: &mut Context<Self>) {
        let r = settings::edit(&self.file, |t| Ok(settings::with_field(t, "notifications", &format!("{:?}", level.word()))));
        self.saved(r, cx);
    }

    /// The reply box's vim keys (`[compose] vim`): the app's open box switches within a couple of seconds.
    pub fn set_vim(&mut self, on: bool, cx: &mut Context<Self>) {
        let r = settings::edit(&self.file, |t| settings::with_table_field(t, "compose", "vim", if on { "true" } else { "false" }));
        self.saved(r, cx);
    }

    /// VEL-105 step 5b, dd-termapp: Settings › Terminals › Open terminals in, this Mac's own (the Mac app keeps it in its
    /// defaults): `[terminal] app` in the settings file, the rest of it kept. Terminals opened from here open there.
    pub fn set_terminal_app(&mut self, app: next_board::TerminalApp, cx: &mut Context<Self>) {
        let r = settings::edit(&self.file, |t| settings::with_table_field(t, "terminal", "app", &format!("{:?}", app.id())));
        if r.is_ok() {
            // the main window takes it from the file too, within its 2 s look; the board has it at once
            self.board.borrow_mut().set_terminal_app(app.id());
        }
        self.saved(r, cx);
    }

    /// The zoom's `ix`th step, here at once and in the app within a couple of seconds.
    pub fn set_zoom_step(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(z) = zoom::steps().get(ix).copied() else { return };
        let r = settings::edit(&self.file, |t| Ok(settings::with_field(t, "zoom", &format!("{z}"))));
        self.zoom_to_apply = Some(z);
        self.saved(r, cx);
    }

    /// A theme's id, or "automatic": every window at once.
    pub fn set_theme(&mut self, id: &str, cx: &mut Context<Self>) {
        let r = settings::edit(&self.file, |t| Ok(settings::with_field(t, "theme", &format!("{id:?}"))));
        next_theme::install(cx, id);
        self.saved(r, cx);
    }

    /// Your keys for an action: `Some(list)` (empty: none), or `None`: its own again. Kept in core as `app.keys.<id>`
    /// for every device, as the Swift app's `setKeys` (VEL-108): shown at once, core told after. A key another action
    /// has, or one that starts another's, isn't saved: what's wrong shows under the action, as does why it couldn't be
    /// sent; one core turns down comes back as the page's notice (`refused`).
    pub fn set_keys(&mut self, id: &str, list: Option<Vec<String>>, cx: &mut Context<Self>) {
        let values = rows::keys_with(&self.board.borrow().your_keys(), id, list.as_deref());
        if let Some(clash) = self.keys.clash(&values) {
            self.problems.insert(id.to_string(), clash);
            cx.notify();
            return;
        }
        let value = list.map_or(serde_json::Value::Null, serde_json::Value::from);
        let r = self.board.borrow_mut().set_config(vec![(format!("{}{id}", next_board::KEYS_PREFIX), value)]);
        match r {
            Ok(()) => {
                self.problems.remove(id);
                self.read_board();
                self.rebuild(false);
            }
            Err(e) => {
                self.problems.insert(id.to_string(), format!("{}: {e}", next_board::config_writes::CONFIG_REFUSED));
            }
        }
        cx.notify();
    }

    /// ⌫ on an action: no key at all.
    pub fn remove(&mut self, cx: &mut Context<Self>) {
        if let Some(Kind::Key { action, .. }) = self.stop.and_then(|i| self.rows.get(i)).map(|r| r.kind.clone()) {
            self.set_keys(&action, Some(vec![]), cx);
        }
    }

    // ---- recording a key

    /// Starts recording a key for `action`, in place of its keys or as one more. Every press goes to it (⌘ ones too,
    /// before any menu) until it's done: a second within a second makes a sequence, up to three; Esc stops it.
    pub fn record(&mut self, action: String, adding: bool, window: Option<&Window>, cx: &mut Context<Self>) {
        self.stop_recording();
        let weak = cx.entity().downgrade();
        let here: Option<WindowId> = window.map(|w| w.window_handle().window_id());
        let intercept = cx.intercept_keystrokes(move |ev, window, cx| {
            if here.is_some_and(|id| id != window.window_handle().window_id()) {
                return;
            }
            if let Some(v) = weak.upgrade() {
                v.update(cx, |v, cx| v.press(&ev.keystroke, cx));
                cx.stop_propagation();
            }
        });
        self.hint = None;
        self.recording = Some(Recording { action, adding, steps: vec![], generation: 0, _intercept: intercept });
        cx.notify();
    }

    pub fn stop_recording(&mut self) {
        self.recording = None;
        self.hint = None;
    }

    /// A press while recording.
    pub fn press(&mut self, ks: &Keystroke, cx: &mut Context<Self>) {
        let Some(rec) = self.recording.as_mut() else { return };
        let Some(stroke) = Stroke::from_gpui(ks) else {
            // a modifier on its own, or a key keys.toml can't name
            if !matches!(ks.key.as_str(), "shift" | "control" | "alt" | "platform" | "function" | "capslock") {
                self.hint = Some(format!("{} can't be a key here", ks.key));
                cx.notify();
            }
            return;
        };
        if stroke.key == "escape" && stroke.mods == 0 {
            self.stop_recording();
            cx.notify();
            return;
        }
        if rec.steps.is_empty() {
            let takes = self.keys.action(&rec.action).is_none_or(|a| a.takes(&Trigger { steps: vec![stroke.clone()] }));
            if !takes {
                self.hint = Some("A key that works anywhere starts with ⌃, ⌥ or ⌘, or is F1 to F12".into());
                cx.notify();
                return;
            }
        }
        self.hint = None;
        rec.steps.push(stroke);
        rec.generation += 1;
        if rec.steps.len() >= Trigger::LONGEST {
            self.finish(cx);
            return;
        }
        let generation = rec.generation;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(WAIT).await;
            let _ = this.update(cx, |v, cx| {
                if v.recording.as_ref().is_some_and(|r| r.generation == generation) {
                    v.finish(cx);
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// The presses so far become the action's key.
    pub fn finish(&mut self, cx: &mut Context<Self>) {
        let Some(rec) = self.recording.take() else { return };
        if rec.steps.is_empty() {
            cx.notify();
            return;
        }
        let new = Trigger { steps: rec.steps }.text();
        let mut list: Vec<String> =
            if rec.adding { self.keys.keys(&rec.action).iter().map(Trigger::text).collect() } else { vec![] };
        if !list.contains(&new) {
            list.push(new);
        }
        self.set_keys(&rec.action, Some(list), cx);
    }

    // ---- search

    /// Puts the keys in the search field.
    pub fn focus_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.stop_recording();
        self.side = Side::Search;
        window.focus(&self.search.focus_handle(cx));
        cx.notify();
    }

    /// Searches for `text` (the a11y tree's set-value; typing does the same).
    pub fn set_query(&mut self, text: &str, cx: &mut Context<Self>) {
        self.search.update(cx, |s, cx| s.set_text(text, cx));
        self.searched(cx);
    }

    fn query(&self, cx: &App) -> String {
        self.search.read(cx).value().to_string()
    }

    fn searched(&mut self, cx: &mut Context<Self>) {
        let q = self.query(cx);
        let hits = pages::search_with(&q, &ext_pages::hits(&self.data));
        if hits.iter().map(|i| &i.id).ne(self.hits.iter().map(|i| &i.id)) {
            self.found = 0;
        }
        self.hits = hits;
        cx.notify();
    }

    fn go_found(&mut self, cx: &mut Context<Self>) {
        if let Some(hit) = self.hits.get(self.found).cloned() {
            self.go_hit(&hit, cx);
        }
    }

    /// A search's pick: its page, then its row, the keys on it.
    pub fn go(&mut self, item: &Item, cx: &mut Context<Self>) {
        self.go_hit(&Hit::from(item), cx);
    }

    /// The same for any search's find, an extension page's setting too.
    pub fn go_hit(&mut self, item: &Hit, cx: &mut Context<Self>) {
        self.set_query("", cx);
        self.show(item.page, cx);
        let ix = self.rows.iter().position(|r| r.id.as_deref() == Some(item.id.as_str())).or_else(|| self.stops().first().copied());
        if let Some(ix) = ix {
            self.select(ix, cx);
        }
    }

    // ---- keys

    /// A press in the window. True: it was Settings'.
    fn key(&mut self, ks: &Keystroke, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.recording.is_some() {
            return true;
        }
        let Some(s) = Stroke::from_gpui(ks) else { return false };
        if self.editing.is_some() {
            // the editor is a sheet, as Swift's: its keys, and nothing under it
            match s.key.as_str() {
                "up" | "down" if s.mods == 0 => self.edit_step(if s.key == "up" { -1 } else { 1 }, cx),
                "up" | "down" if s.mods == next_actions::OPT => self.edit_move(if s.key == "up" { -1 } else { 1 }, cx),
                "space" if s.mods == 0 => self.edit_toggle(None, cx),
                "delete" if s.mods == 0 => self.edit_hide(cx),
                "enter" if s.mods == 0 => self.edit_save(cx),
                "escape" if s.mods == 0 => self.edit_cancel(cx),
                _ => {}
            }
            return true;
        }
        if self.asking.is_some() {
            // the question is modal, as Swift's alert: ↩ deletes, Esc cancels, other keys do nothing
            match s.key.as_str() {
                "enter" if s.mods == 0 => self.confirm_trace(cx),
                "escape" if s.mods == 0 => self.cancel_trace(cx),
                _ => {}
            }
            return true;
        }
        // VEL-231: ⌘R while New Secret… couldn't check who's here (mcp_form.rs)
        if s.key == "r" && s.mods == next_actions::CMD && self.new_secret_unchecked() {
            self.retry_new_secret(cx);
            return true;
        }
        // VEL-105 step 2: Account's question and Pair a Device's sheet (account.rs)
        if let Some(handled) = self.account_key(&s, cx) {
            return handled;
        }
        // VEL-105 step 4: Agents' menu, list and question; ⌫ on a held-back agent (agents.rs)
        if let Some(handled) = self.agents_key(&s, cx) {
            return handled;
        }
        // EXT-190: an extension page's field has the keys while it's typed in (its ↩ ↑ ↓ Esc come as its MenuKey)
        if self.ext_typing.is_some() {
            if self.ext_field.focus_handle(cx).is_focused(window) {
                return false;
            }
            // it let go of the keys some other way (a click, the search): what's typed is kept, and whatever has the
            // keys now keeps them
            self.ext_leave(true, 0, false, cx);
        }
        // the GitHub sheet, a removal's question, the MCP server form and its field (mcp_form.rs)
        if let Some(handled) = self.mcp_key(&s, window, cx) {
            return handled;
        }
        if let Some(handled) = self.security_key(&s, cx) {
            return handled;
        }
        let typing = self.search.focus_handle(cx).is_focused(window);
        let ctrl = s.mods == next_actions::CTRL;
        let ctrl_shift = s.mods == next_actions::CTRL | next_actions::SHIFT;
        // EXT-182: a pane is its one page: no other page to go to, no search, and Esc (or ← past a row's control) is the
        // window's, as in any panel
        if let Some(done) = self.pane_key(&s, window, cx) {
            return done;
        }
        if s.key == "tab" && (ctrl || ctrl_shift) {
            self.step_page(if ctrl_shift { -1 } else { 1 }, cx);
            window.focus(&self.focus);
            return true;
        }
        if s.key == "f" && s.mods == next_actions::CMD {
            self.focus_search(window, cx);
            return true;
        }
        if typing {
            match s.key.as_str() {
                "down" if s.mods == 0 => self.found = (self.found + 1).min(self.hits.len().saturating_sub(1)),
                "up" if s.mods == 0 => self.found = self.found.saturating_sub(1),
                // Esc is the input's (it says `Escaped`, handled once, where the field is made)
                _ => return false,
            }
            cx.notify();
            return true;
        }
        if s.key == "/" && s.mods == 0 {
            self.focus_search(window, cx);
            return true;
        }
        let plain = s.mods == 0;
        let shift = s.mods == next_actions::SHIFT;
        if self.side == Side::Page && plain && self.page == Page::Machines && self.awake_key(&s.key, cx) {
            return true;
        }
        match self.side {
            Side::Search | Side::Pages => match s.key.as_str() {
                "down" | "j" if plain => self.step_page(1, cx),
                "up" | "k" if plain => self.step_page(-1, cx),
                "right" | "enter" | "tab" | "l" if plain => self.enter_page(cx),
                "escape" if plain => cx.emit(SettingsEvent::Close),
                _ => return false,
            },
            Side::Page => match s.key.as_str() {
                "down" | "j" if plain => self.move_stop(1, cx),
                "up" | "k" if plain => self.move_stop(-1, cx),
                "enter" | "space" if plain => self.activate(Some(window), cx),
                "right" | "l" if plain => {
                    self.change(1, cx);
                }
                "left" | "h" if plain => {
                    if !self.change(-1, cx) {
                        self.back(cx);
                    }
                }
                "escape" if plain => self.back(cx),
                "delete" if plain => self.remove(cx),
                "=" if shift => self.add_key(window, cx),
                "d" if plain => self.default_key(cx),
                _ => return false,
            },
        }
        true
    }

    /// A pane's keys: its rows' (↑↓, Return/Space, ←→), nothing else. None: not a pane.
    fn pane_key(&mut self, s: &Stroke, window: &mut Window, cx: &mut Context<Self>) -> Option<bool> {
        self.pane.as_ref()?;
        if s.mods != 0 {
            return Some(false);
        }
        self.side = Side::Page;
        match s.key.as_str() {
            "down" | "j" => self.move_stop(1, cx),
            "up" | "k" => self.move_stop(-1, cx),
            "enter" | "space" => self.activate(Some(window), cx),
            "right" | "l" => {
                self.change(1, cx);
            }
            "left" | "h" => return Some(self.change(-1, cx)),
            _ => return Some(false),
        }
        Some(true)
    }

    fn key_here(&self) -> Option<String> {
        match self.stop.and_then(|i| self.rows.get(i)).map(|r| &r.kind) {
            Some(Kind::Key { action, .. }) => Some(action.clone()),
            _ => None,
        }
    }

    fn add_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(a) = self.key_here() {
            self.record(a, true, Some(window), cx);
        }
    }

    fn default_key(&mut self, cx: &mut Context<Self>) {
        if let Some(a) = self.key_here() {
            self.set_keys(&a, None, cx);
        }
    }

    // ---- drawing

    fn sidebar(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx).clone();
        let searching = !self.query(cx).is_empty();
        let typing = self.side == Side::Search;
        let mut col = div()
            .relative()
            .flex()
            .flex_col()
            .flex_none()
            .w(pt(236.))
            .h_full()
            .px(pt(Space::S))
            .pt(pt(Space::M))
            .pb(pt(Space::S))
            .gap(pt(2.))
            // `.background(.background.secondary)` (SettingsView.swift:129): the system's grouped fill
            .bg(self.sys.grouped)
            .child(track(&self.rects, A_PAGES))
            .child(
                // SettingsView.swift:132-160: no edge at rest, the accent's 1.5 pt one while you type
                div()
                    .id("settings-search")
                    .relative()
                    .flex()
                    .items_center()
                    .gap(pt(6.))
                    .px(pt(Space::S))
                    .py(pt(6.))
                    .mb(pt(Space::S))
                    .rounded(pt(Radius::CONTROL))
                    .bg(alpha(p.quaternary, 0.6))
                    .border_pt(1.5)
                    .border_color(if typing { p.accent } else { alpha(p.accent, 0.) })
                    .child(track(&self.rects, A_SEARCH))
                    .child(icon("magnifyingglass").color(p.dim))
                    .child(div().flex_1().min_w_0().child(self.search.clone()))
                    .when(!searching, |d| {
                        d.child(
                            div()
                                .px(pt(5.))
                                .py(pt(1.))
                                .rounded(pt(Radius::CHIP))
                                .bg(secondary_fill(&p))
                                .mono(TypeStyle::Caption)
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.dim)
                                .child("/"),
                        )
                    })
                    .on_click(cx.listener(|v, _, window, cx| v.focus_search(window, cx))),
            );
        if searching {
            col = col.child(self.results(&p, cx));
            return col.into_any_element();
        }
        // the list sits 4 pt further in than the search (SettingsView.swift:103), its picked dot in that room
        col = col.child(div().pl(pt(Space::XS)).child(self.page_row(Page::Account, &p, cx))).child(div().h(pt(Space::XS)));
        for (g, group) in Page::GROUPS.iter().enumerate() {
            if g > 0 {
                col = col.child(div().ml(pt(Space::XS + Space::S)).mr(pt(Space::S)).my(pt(Space::XS)).h(px(1.)).bg(p.edge));
            }
            for page in group.iter() {
                col = col.child(div().pl(pt(Space::XS)).child(self.page_row(*page, &p, cx)));
            }
        }
        // EXT-190: the installed extensions' pages, a group of their own after Advanced
        let all = self.all_pages();
        let extensions = &all[Page::ALL.len()..];
        if !extensions.is_empty() {
            col = col.child(div().ml(pt(Space::XS + Space::S)).mr(pt(Space::S)).my(pt(Space::XS)).h(px(1.)).bg(p.edge));
        }
        for page in extensions {
            col = col.child(div().pl(pt(Space::XS)).child(self.page_row(*page, &p, cx)));
        }
        col.into_any_element()
    }

    fn page_row(&self, page: Page, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let i = self.all_pages().iter().position(|x| *x == page).unwrap_or(0);
        let picked = self.page == page;
        let keyed = picked && self.side == Side::Pages;
        let waiting = self.data.waiting(page);
        let account = page == Page::Account;
        let mark: AnyElement = if account {
            let initials = match self.rows.first().map(|r| &r.kind) {
                Some(Kind::Card { initials, .. }) if self.page == Page::Account => initials.clone(),
                _ => self.data.profile.as_ref().map(|m| m.name.split_whitespace().filter_map(|w| w.chars().next()).take(2).collect()).unwrap_or_default(),
            };
            // Avatar(member:size: 34) (SettingsView.swift:194): initials until Next draws a photo
            div()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(pt(34.))
                .rounded_full()
                .bg(brand_mark(p))
                .text_color(p.top)
                .typed(TypeStyle::Callout, p)
                .font_weight(FontWeight::SEMIBOLD)
                .child(initials)
                .into_any_element()
        } else {
            // SettingsView.swift:204-208: its symbol at 12 pt medium in a 22 pt tile of the quaternary, radius 6, in the
            // brand's mark (white by night, black by day) while its page shows
            let mark = brand_mark(p);
            div()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(pt(22.))
                .rounded(pt(Radius::CHIP))
                .bg(p.quaternary)
                .child(icon(page.symbol()).size(12.).weight(FontWeight::MEDIUM).color(if picked { mark } else { p.text }))
                .into_any_element()
        };
        let words: AnyElement = if account {
            let name = self.data.profile.as_ref().map(|m| m.name.clone()).unwrap_or_else(|| "Your account".into());
            div()
                .flex()
                .flex_col()
                .gap(pt(1.))
                .min_w_0()
                .child(div().font_weight(FontWeight::SEMIBOLD).truncate().child(name))
                .child(div().typed(TypeStyle::Caption, p).text_color(p.dim).child(page.title()))
                .into_any_element()
        } else {
            div().truncate().child(self.page_title(page)).into_any_element()
        };
        let brand = brand_mark(p);
        // SettingsView.swift:215-238: the keys' highlight while they're in the list, the secondary's tint once they've
        // gone into the page, and the brand mark's dot beside the page that shows
        div()
            .id(("settings-page", i))
            .relative()
            .flex()
            .items_center()
            .gap(pt(Space::S))
            .px(pt(Space::S))
            .py(pt(if account { 6. } else { 4. }))
            .rounded(pt(Radius::CONTROL))
            .cursor_pointer()
            .when(keyed, |d| d.bg(alpha(p.accent, Fill::CHIP)))
            .when(picked && !keyed, |d| d.bg(secondary_fill(p)))
            .when(picked, |d| {
                d.child(
                    div()
                        .absolute()
                        .left(pt(-6.))
                        .top_0()
                        .bottom_0()
                        .flex()
                        .items_center()
                        .child(div().size(pt(6.)).rounded_full().bg(brand)),
                )
            })
            .child(track(&self.rects, A_PAGE0 + i as u64))
            .child(mark)
            .child(div().flex_1().min_w_0().child(words))
            .when(waiting > 0, |d| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .min_w(pt(17.))
                        .h(pt(17.))
                        .px(pt(5.))
                        .rounded_full()
                        .bg(p.alert)
                        .text_color(p.alert_ink)
                        .typed(TypeStyle::Caption2, p)
                        .font_weight(FontWeight::BOLD)
                        .child(waiting.to_string()),
                )
            })
            .on_click(cx.listener(move |v, _, window, cx| {
                v.show(page, cx);
                window.focus(&v.focus);
            }))
            .into_any_element()
    }

    fn results(&self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        // SettingsView.swift:164-190
        let mut col = div().relative().flex().flex_col().gap(pt(2.)).child(track(&self.rects, A_RESULTS));
        if self.hits.is_empty() {
            col = col.child(div().p(pt(Space::S)).text_color(p.dim).child("Nothing called that"));
        }
        for (i, item) in self.hits.iter().enumerate() {
            let hit = item.clone();
            col = col.child(
                div()
                    .id(("settings-result", i))
                    .relative()
                    .flex()
                    .items_center()
                    .gap(pt(Space::S))
                    .px(pt(Space::S))
                    .py(pt(5.))
                    .rounded(pt(Radius::CONTROL))
                    .cursor_pointer()
                    .when(i == self.found, |d| d.bg(alpha(p.accent, Fill::CHIP)))
                    .child(track(&self.rects, A_RESULT0 + i as u64))
                    .child(div().flex().justify_center().w(pt(18.)).child(icon(item.page.symbol()).color(p.dim)))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(pt(1.))
                            .min_w_0()
                            .child(div().truncate().child(item.title.clone()))
                            .child(div().typed(TypeStyle::Caption, p).text_color(p.dim).child(item.page_title.clone())),
                    )
                    .on_click(cx.listener(move |v, _, window, cx| {
                        v.go_hit(&hit, cx);
                        window.focus(&v.focus);
                    })),
            );
        }
        col.into_any_element()
    }

    /// The keys that work here now, for the window's hints bar (MB-1254): a pane takes only its rows' (`pane_key`).
    pub fn key_hints<'k>(&self, keys: &'k next_actions::Keys, cx: &App) -> next_actions::hints::Hints<'k> {
        let mine: Vec<_> = self.hints(cx).into_iter().filter(|(k, _)| matches!(*k, "↑↓" | "←→" | "Return" | "Space")).collect();
        next_actions::hints::Hints::new("Settings", keys).worded(&mine)
    }

    fn hints(&self, cx: &App) -> Vec<(&'static str, &'static str)> {
        if self.recording.is_some() {
            return vec![("a key", "record it"), ("a second", "a sequence"), ("Esc", "stop recording")];
        }
        if self.asking.is_some() {
            return vec![("Return", "delete older words"), ("Esc", "cancel")];
        }
        if self.editing.is_some() {
            return vec![("↑↓", "pick"), ("⌥↑↓", "move"), ("Space", "hide or show"), ("Return", "save"), ("Esc", "cancel")];
        }
        if let Some(h) = self.account_hints() {
            return h;
        }
        if let Some(h) = self.agents_hints() {
            return h;
        }
        if let Some(h) = self.mcp_hints() {
            return h;
        }
        if let Some(h) = self.security_hints() {
            return h;
        }
        // VEL-105 step 5a: Times and the time's editor (awake.rs)
        if self.side == Side::Page
            && self.page == Page::Machines
            && let Some(h) = awake::hints(&self.data, self.stop_id())
        {
            return h;
        }
        let here = self.stop.and_then(|i| self.rows.get(i)).map(|r| &r.kind);
        match self.side {
            Side::Search => vec![("↑↓", "results"), ("Return", "go"), ("Esc", "clear")],
            Side::Page => match here {
                Some(Kind::Key { .. }) => {
                    vec![("↑↓", "rows"), ("Return", "record"), ("+", "add"), ("⌫", "none"), ("D", "default"), ("Esc", "back")]
                }
                Some(Kind::Toggle { .. }) => vec![("↑↓", "rows"), ("Return", "turn on or off"), ("Esc", "back"), ("⌃Tab", "next page")],
                Some(Kind::Action { .. }) if self.page == Page::Machines => {
                    vec![("↑↓", "rows"), ("Return", "do it"), ("1–4", "mode"), ("S", "until…"), ("Z", "sleep"), ("Esc", "back")]
                }
                Some(Kind::Action { .. }) => vec![("↑↓", "rows"), ("Return", "do it"), ("Esc", "back")],
                Some(Kind::Choice { .. } | Kind::Themes { .. } | Kind::Slider { .. }) => {
                    vec![("↑↓", "rows"), ("←→", "change"), ("Esc", "back"), ("⌃Tab", "next page")]
                }
                Some(Kind::Info { .. }) if self.stop_id().is_some_and(rows::opens) => {
                    vec![("↑↓", "rows"), ("Return", "edit"), ("Esc", "back"), ("⌃Tab", "next page")]
                }
                _ => vec![("↑↓", "rows"), ("Esc", "back"), ("⌃Tab", "next page")],
            },
            Side::Pages if self.query(cx).is_empty() => {
                vec![("↑↓", "pages"), ("→", "into the page"), ("/", "search"), ("⌃Tab", "next page"), ("Esc", "close")]
            }
            Side::Pages => vec![("↑↓", "results"), ("Return", "go"), ("Esc", "clear")],
        }
    }

    /// VEL-105: where a row of buttons' node ids start: each button of the page's rows of buttons has one, in order.
    pub(crate) fn button_base(&self, ix: usize) -> u64 {
        let before = &self.rows[..ix.min(self.rows.len())];
        A_BTN0 + before.iter().map(|r| if let Kind::Buttons { buttons, .. } = &r.kind { buttons.len() as u64 } else { 0 }).sum::<u64>()
    }

    /// The row and button the `k`th of the page's rows' buttons is.
    fn button_at(&self, k: u64) -> Option<(usize, RowButton)> {
        let mut base = 0;
        for (ix, r) in self.rows.iter().enumerate() {
            if let Kind::Buttons { buttons, .. } = &r.kind {
                if k < base + buttons.len() as u64 {
                    return buttons.get((k - base) as usize).map(|b| (ix, b.clone()));
                }
                base += buttons.len() as u64;
            }
        }
        None
    }

    /// Where a choice's options' node ids start: each choice on the page has a hundred of its own, in the page's order.
    fn option_base(&self, ix: usize) -> u64 {
        A_OPTION0 + 100 * self.rows[..ix.min(self.rows.len())].iter().filter(|r| matches!(r.kind, Kind::Choice { .. })).count() as u64
    }

    /// A row of a section's group, as a grouped Form draws it (SettingsView.swift:49-50): the section's rows share one
    /// rounded card of the theme's surface (Looks.swift `lookRow`) with a hairline between them. The row the keys are on
    /// carries the accent's tint, 8 pt round and reaching 8 pt past its words sideways and 4 pt up and down
    /// (SettingStop.swift:129-134), with no edge of its own.
    fn card(&self, ix: usize, p: &Palette) -> gpui::Stateful<gpui::Div> {
        let on = self.stop == Some(ix);
        let keyed = on && self.side == Side::Page && self.keyed;
        let first = ix == 0 || self.rows.get(ix - 1).is_none_or(|r| !grouped(&r.kind));
        let last = self.rows.get(ix + 1).is_none_or(|r| !grouped(&r.kind));
        let round = pt(Radius::CARD);
        div()
            .id(("settings-row", ix))
            .relative()
            .flex()
            .w_full()
            .px(pt(Space::M))
            .py(pt(Space::S))
            // a section's group in the system's grouped fill, no edge of its own (the Swift Settings stills)
            .bg(self.sys.grouped)
            .when(first, |d| d.rounded_t(round))
            .when(last, |d| d.rounded_b(round))
            .when(!first, |d| {
                d.child(div().absolute().top_0().left(pt(Space::M)).right_0().h(px(1.)).bg(p.edge))
            })
            .when(keyed, |d| {
                d.child(
                    div()
                        .absolute()
                        .left(pt(Space::M - Space::S))
                        .right(pt(Space::M - Space::S))
                        .top(pt(Space::S - Space::XS))
                        .bottom(pt(Space::S - Space::XS))
                        .rounded(pt(Radius::CONTROL))
                        .bg(alpha(p.accent, Fill::CHIP)),
                )
            })
            .child(track(&self.rects, A_ROW0 + ix as u64))
    }

    /// A line under the page's title while the page is scrolled from its top, as the line over the keys: what has
    /// scrolled up then goes under the title instead of looking cut off at it, mid-line.
    /// Decided as it's painted, over the list's top edge: the list settles its place (a reveal, a page's end) only as
    /// it's laid out, after this view is rendered.
    /// In the text at 10%, as AppKit's separator: the edge colour is made over the theme's black, so on the window's
    /// own grey at night (30) it's 31 and can't be seen; this is about 52 there, and 232 by day (the edge's 230).
    fn title_edge(&self, p: &Palette) -> AnyElement {
        let (list, rects, edge) = (self.list.clone(), self.rects.clone(), p.quaternary);
        gpui::canvas(
            |_, _, _| {},
            move |b, _, window, _| {
                let top = list.logical_scroll_top();
                if top.item_ix > 0 || top.offset_in_item > px(0.) {
                    let line = gpui::Bounds::new(b.origin, gpui::size(b.size.width, px(1.)));
                    window.paint_quad(gpui::fill(line, edge));
                    rects.borrow_mut().insert(A_TITLE_EDGE, line);
                }
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .right_0()
        .h(px(1.))
        .into_any_element()
    }

    fn row_el(&mut self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let Some(row) = self.rows.get(ix).cloned() else { return div().into_any_element() };
        let p = palette(cx).clone();
        let undo = row.id.as_deref() == Some(awake::UNDO);
        let body: AnyElement = match row.kind {
            // a Section's header as written, over its group: as the Swift Settings stills draw it, 13 pt regular in the
            // text's colour, about 30 pt below what's above it and 10 pt above its group
            Kind::Section(t) => div()
                .relative()
                .pt(pt(if ix == 0 { 0. } else { Space::XL + Space::XS }))
                .pb(pt(10.))
                .px(pt(Space::XS))
                .typed(TypeStyle::Subheadline, &p)
                .font_weight(FontWeight::NORMAL)
                .child(track(&self.rects, A_ROW0 + ix as u64))
                .child(t)
                .into_any_element(),
            // a Section's footer, under its group, in the secondary: 13 pt, as the rows' own size in the Swift stills
            Kind::Note(t) => div()
                .relative()
                .pt(pt(Space::M))
                .pb(pt(Space::XS))
                .px(pt(Space::XS))
                .typed(TypeStyle::Subheadline, &p)
                .font_weight(FontWeight::NORMAL)
                .text_color(p.dim)
                .child(track(&self.rects, A_ROW0 + ix as u64))
                .child(t)
                .into_any_element(),
            // ProfilePicture.swift:24-46: a 64 pt picture, the name in title3, the handle under it
            Kind::Card { initials, title, sub } => self
                .card(ix, &p)
                .items_center()
                .gap(pt(Space::M))
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_center()
                        .size(pt(64.))
                        .rounded_full()
                        .bg(brand_mark(&p))
                        .text_color(p.top)
                        .typed(TypeStyle::Title2, &p)
                        .child(initials),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(pt(2.))
                        .child(div().typed(TypeStyle::Title3, &p).child(title))
                        .child(div().typed(TypeStyle::Callout, &p).text_color(p.dim).child(sub)),
                )
                .on_click(cx.listener(move |v, _, _, cx| v.select(ix, cx)))
                .into_any_element(),
            // LabeledContent (SettingsPageContent.swift:80-85): its name on the left, what it is on the right in the
            // secondary; an extension's row (rows::stacked) has its lines under its name instead, as ExtensionRow
            Kind::Info { title, lines, badge, mono } => {
                let (under, lines) = if row.id.as_deref().is_some_and(rows::stacked) { (lines, vec![]) } else { (vec![], lines) };
                self.card(ix, &p)
                    .items_start()
                    .gap(pt(Space::M))
                    .child(div().flex().flex_col().flex_1().min_w_0().gap(pt(2.)).child(title).children(
                        under.into_iter().map(|l| div().typed(TypeStyle::Caption, &p).text_color(p.dim).child(l)),
                    ))
                    // VEL-105: at most 60% of the row, wrapping, so a long line (a key's note, a vault item's last use)
                    // leaves the name its width rather than squeezing it to a letter a line
                    .when(!lines.is_empty(), |d| {
                        d.child(div().flex().flex_col().flex_shrink().min_w_0().max_w(relative(0.6)).items_end().gap(pt(2.)).children(lines.into_iter().map(
                            |l| {
                                let line = div().text_color(p.dim).text_right();
                                if mono { line.mono(TypeStyle::Callout).font_weight(FontWeight::NORMAL) } else { line }.child(l)
                            },
                        )))
                    })
                    // a plain value is words in the secondary; a state (live, waiting, failed) has its dot in its colour
                    .children(badge.map(|(text, t)| {
                        let c = tone(&p, t);
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap(pt(6.))
                            .text_color(if t == Tone::Plain { p.dim } else { c })
                            .when(t != Tone::Plain, |d| d.child(div().size(pt(7.)).rounded_full().bg(c)))
                            .child(text)
                    }))
                    // a row that opens something has its button: Today's sections' "Edit…" (TodaySectionsRow.swift:19-24)
                    .when(row.id.as_deref().is_some_and(rows::opens), |d| {
                        d.child(
                            div()
                                .flex_none()
                                .px(pt(Space::S))
                                .py(pt(2.))
                                .rounded(pt(Radius::CHIP))
                                .bg(p.quaternary)
                                .typed(TypeStyle::Callout, &p)
                                .font_weight(FontWeight::NORMAL)
                                .child("Edit…"),
                        )
                    })
                    .when(row.id.is_some(), |d| {
                        let opens = row.id.as_deref().is_some_and(|i| rows::opens(i) || security::opens(&self.data, i));
                        d.when(opens, |d| d.cursor_pointer()).on_click(cx.listener(move |v, _, window, cx| {
                            v.select(ix, cx);
                            if opens {
                                v.activate(Some(window), cx);
                            }
                        }))
                    })
                    .into_any_element()
            }
            // the system's switch in the accent (Looks.swift:292 AccentToggle), its knob white
            Kind::Toggle { title, on } => self
                .card(ix, &p)
                .items_center()
                .gap(pt(Space::M))
                .cursor_pointer()
                .child(div().flex_1().child(title))
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        // as the Mac draws a Form's: 36 by 16, its knob a 22 by 13 capsule
                        .w(pt(36.))
                        .h(pt(16.))
                        .px(pt(1.5))
                        .rounded_full()
                        .bg(if on { p.accent } else { alpha(p.quaternary, 2.) })
                        .when(on, |d| d.justify_end())
                        .child(div().w(pt(22.)).h(pt(13.)).rounded_full().bg(gpui::white())),
                )
                .on_click(cx.listener(move |v, _, _, cx| {
                    v.select(ix, cx);
                    let id = v.rows.get(ix).and_then(|r| r.id.clone());
                    v.toggle(id.as_deref(), !on, cx);
                }))
                .into_any_element(),
            // a Picker (SettingsPageContent.swift:181-195): its name on the left, a pop-up button on the right showing
            // what's picked, its menu of every option under it once clicked (←→ still go round, as the Mac's stop)
            Kind::Choice { title, options, current } => {
                let base = self.option_base(ix);
                let open = self.menu == Some(ix);
                let picked = options.get(current).cloned().unwrap_or_default();
                let menu = open.then(|| {
                    let items = options.into_iter().enumerate().map(|(k, o)| {
                        let on = k == current;
                        div()
                            .id(("settings-option", k))
                            .relative()
                            .flex()
                            .items_center()
                            .gap(pt(6.))
                            .px(pt(Space::S))
                            .py(pt(3.))
                            .rounded(pt(Radius::CHIP))
                            .cursor_pointer()
                            .hover(|d| d.bg(alpha(p.accent, Fill::CHIP)))
                            .child(track(&self.rects, base + k as u64))
                            .child(div().flex().justify_center().w(pt(12.)).when(on, |d| d.child(icon("checkmark").size(11.).weight(FontWeight::SEMIBOLD))))
                            .child(o)
                            .on_click(cx.listener(move |v, _, _, cx| {
                                cx.stop_propagation();
                                v.menu = None;
                                v.select(ix, cx);
                                let id = v.rows.get(ix).and_then(|r| r.id.clone());
                                v.choose(id.as_deref(), k, cx);
                            }))
                    });
                    // under the button, its right edge on the button's
                    div().absolute().right_0().top(gpui::relative(1.)).child(gpui::deferred(
                        gpui::anchored().anchor(gpui::Corner::TopRight).child(
                            div()
                                .id("settings-menu")
                                .occlude()
                                // a file's Mac view under it comes off while it's up (VEL-147)
                                .child(next_ui::cover())
                                .mt(pt(Space::XS))
                                .min_w(pt(160.))
                                .max_h(pt(320.))
                                .overflow_y_scroll()
                                .p(pt(Space::XS))
                                .rounded(pt(Radius::CONTROL))
                                .bg(p.top)
                                .border_1()
                                .border_color(p.edge)
                                .shadow_lg()
                                .text_color(p.text)
                                .font_family(p.font.family())
                                .text_size(TypeStyle::Callout.rems())
                                .on_mouse_down_out(cx.listener(move |v, _, _, cx| {
                                    v.menu = None;
                                    v.menu_closed = Some((ix, std::time::Instant::now()));
                                    cx.notify();
                                }))
                                .children(items),
                        ),
                    )
                    .with_priority(1))
                });
                self.card(ix, &p)
                    .items_center()
                    .gap(pt(Space::M))
                    .child(div().flex_1().min_w_0().child(title))
                    // as the Swift stills draw a Form's pop-up: what's picked in plain words, then its ⌃⌄ in a 20 pt circle
                    .child(
                        div()
                            .id(("settings-pop-up", ix))
                            .relative()
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap(pt(Space::M))
                            .cursor_pointer()
                            .child(picked)
                            .child(
                                div()
                                    .flex()
                                    .flex_none()
                                    .items_center()
                                    .justify_center()
                                    .size(pt(20.))
                                    .rounded_full()
                                    .bg(p.quaternary)
                                    .child(icon("chevron.up.chevron.down").size(9.).weight(FontWeight::SEMIBOLD).color(p.text)),
                            )
                            .children(menu)
                            .on_click(cx.listener(move |v, _, _, cx| {
                                cx.stop_propagation();
                                v.select(ix, cx);
                                let just_closed = v.menu_closed.take().is_some_and(|(r, at)| r == ix && at.elapsed().as_millis() < 500);
                                v.menu = if v.menu == Some(ix) || just_closed { None } else { Some(ix) };
                                cx.notify();
                            })),
                    )
                    .on_click(cx.listener(move |v, _, _, cx| v.select(ix, cx)))
                    .into_any_element()
            }
            // a row that does something: KeepAwakeViews.swift:452 ticks the mode that's on in the accent
            Kind::Action { title, detail, shortcut, on } => self
                .card(ix, &p)
                .items_center()
                .gap(pt(Space::M))
                .cursor_pointer()
                .child(div().flex().flex_none().justify_center().w(pt(14.)).when(on, |d| d.child(icon("checkmark").weight(FontWeight::SEMIBOLD).color(p.accent))))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .gap(pt(2.))
                        .child(title)
                        .children(detail.map(|d| div().typed(TypeStyle::Caption, &p).text_color(p.dim).child(d))),
                )
                // a removed time's Undo is pressed, not a key's name: in the action blue, as the editor's Save (in grey
                // it reads as a label)
                .children(shortcut.map(|k| div().flex_none().mono(TypeStyle::Caption).text_color(if undo { p.accent } else { p.dim }).child(k)))
                .on_click(cx.listener(move |v, _, window, cx| {
                    v.select(ix, cx);
                    v.activate(Some(window), cx);
                }))
                .into_any_element(),
            Kind::Slider { title, value, least, caption } => {
                let fill = ((value - least) / (1. - least).max(f64::EPSILON)).clamp(0., 1.) as f32;
                // a press or a drag along the track sets the value where the pointer is, as macOS's sliders do
                let at: Rc<Cell<Option<gpui::Bounds<gpui::Pixels>>>> = Rc::default();
                let to = {
                    let (at, id) = (at.clone(), row.id.clone());
                    move |v: &mut Self, x: gpui::Pixels, cx: &mut Context<Self>| {
                        let (Some(b), Some(id)) = (at.get(), id.as_deref()) else { return };
                        let next = rows::slid(f32::from(x - b.origin.x) / f32::from(b.size.width).max(1.), least);
                        v.select(ix, cx);
                        if next != value {
                            v.set_slider(id, next, cx);
                        }
                    }
                };
                let (drag, dragging, this) = (to.clone(), self.slider_drag == Some(ix), cx.weak_entity());
                self.card(ix, &p)
                    .items_center()
                    .gap(pt(Space::M))
                    // its title, and a caption under it in the secondary (VignetteRow's LabeledContent label)
                    .child(div().flex_1().min_w_0().flex().flex_col().gap(pt(2.)).child(title).when_some(caption, |d, c| {
                        d.child(div().typed(TypeStyle::Caption, &p).text_color(p.dim).child(c))
                    }))
                    // VEL-227: the slider and its value in one right column, the same on every row, at most half a narrow pane's
                    .child(div().flex().flex_none().items_center().gap(pt(Space::M)).w(rems(13.)).max_w(relative(0.5)).child(
                        div()
                            .relative()
                            .flex_1()
                            .min_w_0()
                            .h(pt(20.))
                            .flex()
                            .items_center()
                            .child(
                                gpui::canvas(
                                    move |b, _, _| at.set(Some(b)),
                                    move |_, _, window, _| {
                                        if !dragging {
                                            return;
                                        }
                                        // held: the window's moves, so it keeps following off the strip, as macOS's do
                                        let (this, up) = (this.clone(), this.clone());
                                        window.on_mouse_event(move |e: &gpui::MouseMoveEvent, phase, _, cx| {
                                            if phase == gpui::DispatchPhase::Bubble {
                                                let _ = this.update(cx, |v, cx| match e.pressed_button {
                                                    Some(gpui::MouseButton::Left) => drag(v, e.position.x, cx),
                                                    _ => v.slider_drag = None,
                                                });
                                            }
                                        });
                                        window.on_mouse_event(move |_: &gpui::MouseUpEvent, phase, _, cx| {
                                            if phase == gpui::DispatchPhase::Bubble {
                                                let _ = up.update(cx, |v, cx| {
                                                    v.slider_drag = None;
                                                    cx.notify();
                                                });
                                            }
                                        });
                                    },
                                )
                                .absolute()
                                .size_full(),
                            )
                            .child(
                                div().w_full().h(pt(4.)).rounded_full().bg(p.track).child(
                                    div().relative().h_full().w(gpui::relative(fill)).rounded_full().bg(p.accent).child(
                                        div().absolute().right(pt(-6.)).top(pt(-4.)).size(pt(12.)).rounded_full().bg(p.text),
                                    ),
                                ),
                            )
                            .on_mouse_down(
                                gpui::MouseButton::Left,
                                cx.listener(move |v, e: &gpui::MouseDownEvent, _, cx| {
                                    v.slider_drag = Some(ix);
                                    to(v, e.position.x, cx);
                                    cx.notify();
                                }),
                            ),
                    )
                    .child(
                        div()
                            .flex_none()
                            .w(pt(40.))
                            .text_right()
                            .mono(TypeStyle::Callout)
                            .font_weight(FontWeight::NORMAL)
                            .text_color(p.dim)
                            .child(rows::percent(value)),
                    ))
                    .on_click(cx.listener(move |v, _, _, cx| v.select(ix, cx)))
                    .into_any_element()
            }
            Kind::Themes { options, current } => self
                .card(ix, &p)
                .flex_wrap()
                .gap(pt(Space::S))
                .children(options.into_iter().enumerate().map(|(k, id)| self.swatch(ix, k, &id, k == current, &p, cx)))
                .into_any_element(),
            Kind::Key { action, name, keys, default, doc } => {
                let recording = self.recording.as_ref().filter(|r| r.action == action);
                let mut caps: Vec<AnyElement> = vec![];
                // KeySettings.swift:115-119: Geist Mono callout semibold on the secondary's tint, radius 6
                let cap = |text: String, live: bool| {
                    div()
                        .px(pt(6.))
                        .py(pt(2.))
                        .rounded(pt(Radius::CHIP))
                        .mono(TypeStyle::Callout)
                        .font_weight(FontWeight::SEMIBOLD)
                        .bg(if live { p.accent } else { secondary_fill(&p) })
                        .text_color(if live { p.ink } else { p.text })
                        .child(text)
                        .into_any_element()
                };
                match recording {
                    Some(r) => {
                        if r.adding {
                            caps.extend(keys.iter().map(|k| cap(k.clone(), false)));
                        }
                        let so_far = if r.steps.is_empty() {
                            "Press a key…".to_string()
                        } else {
                            r.steps.iter().map(Stroke::symbol).collect::<Vec<_>>().join(" ") + " …"
                        };
                        caps.push(cap(so_far, true));
                    }
                    None if keys.is_empty() => caps.push(div().text_color(p.dim).child("None").into_any_element()),
                    None => caps.extend(keys.iter().map(|k| cap(k.clone(), false))),
                }
                let below = if recording.is_some() { self.hint.clone() } else { self.problems.get(&action).cloned() };
                let a = action.clone();
                let a2 = action.clone();
                self.card(ix, &p)
                    .flex_col()
                    .gap(pt(Space::XS))
                    .cursor_pointer()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(pt(Space::S))
                            .child(div().flex_1().min_w_0().truncate().child(name))
                            .children(caps)
                            .when(!default && recording.is_none(), |d| {
                                // a borderless button, in the tint (the theme's chrome)
                                d.child(
                                    div()
                                        .id("settings-key-default")
                                        .typed(TypeStyle::Callout, &p)
                                        .text_color(p.chrome)
                                        .cursor_pointer()
                                        .child("Default")
                                        .on_click(cx.listener(move |v, _, _, cx| {
                                            cx.stop_propagation();
                                            v.set_keys(&a2, None, cx);
                                        })),
                                )
                            }),
                    )
                    .when(self.stop == Some(ix) && !doc.is_empty() && below.is_none(), |d| {
                        d.child(div().typed(TypeStyle::Caption, &p).text_color(p.dim).child(doc))
                    })
                    // a problem: a caption in the alert under its row (SettingsPageContent.swift:425-427)
                    .children(below.map(|b| div().typed(TypeStyle::Caption, &p).text_color(p.alert).child(b)))
                    .on_click(cx.listener(move |v, _, window, cx| {
                        v.select(ix, cx);
                        v.record(a.clone(), false, Some(window), cx);
                    }))
                    .into_any_element()
            }
            field @ Kind::Field { .. } => self.field_el(ix, field, &p, cx),
            Kind::Button { title, role, enabled } => self.button_el(ix, title, role, enabled, &p, cx),
            Kind::Buttons { buttons, picked } => self.buttons_el(ix, buttons, picked, &p, cx),
        };
        // the page's sides as the title's (SettingsView.swift:284); a section's rows touch, as one group
        div().px(pt(Space::XL)).child(body).into_any_element()
    }

    fn swatch(&self, row: usize, k: usize, id: &str, on: bool, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let face: AnyElement = if id == "automatic" {
            let half = |t: Option<next_theme::Palette>| {
                let t = t.unwrap_or_else(|| p.clone());
                div().flex_1().h_full().bg(linear_gradient(180., linear_color_stop(t.top, 0.), linear_color_stop(t.bottom, 1.)))
            };
            div()
                .flex()
                .size_full()
                .child(half(next_theme::theme::named("day")))
                .child(half(next_theme::theme::named("night")))
                .into_any_element()
        } else {
            let t = next_theme::theme::named(id).unwrap_or_else(|| p.clone());
            div()
                .flex()
                .flex_col()
                .justify_end()
                .gap(rems(0.1875))
                .p(rems(0.375))
                .size_full()
                .bg(linear_gradient(180., linear_color_stop(t.top, 0.), linear_color_stop(t.bottom, 1.)))
                .child(div().w(rems(2.5)).h(rems(0.375)).rounded_sm().bg(t.surface))
                .child(div().flex().gap(rems(0.1875)).child(div().size(rems(0.5)).rounded_full().bg(t.accent)).child(
                    div().size(rems(0.5)).rounded_full().bg(t.highlight),
                ))
                .into_any_element()
        };
        let id_owned = id.to_string();
        // Looks.swift:1226-1258 ThemePick: a swatch 1.6 times as wide as high, radius 8; the picked one ringed 2 pt in the
        // tint (the chrome) and ticked at its top right, its name semibold
        let chrome = p.chrome;
        let on_chrome = on_chrome(p);
        div()
            .id(("settings-theme", k))
            .relative()
            .flex()
            .flex_col()
            .gap(pt(Space::XS + 1.))
            .w(pt(104.))
            .cursor_pointer()
            .child(track(&self.rects, A_THEME0 + k as u64))
            .child(
                div()
                    .relative()
                    .h(pt(65.))
                    .w_full()
                    .child(div().size_full().rounded(pt(Radius::CONTROL)).overflow_hidden().child(face))
                    .when(on, |d| {
                        d.child(
                            div()
                                .absolute()
                                .top(pt(-2.))
                                .bottom(pt(-2.))
                                .left(pt(-2.))
                                .right(pt(-2.))
                                .rounded(pt(Radius::CONTROL + 2.))
                                .border_2()
                                .border_color(chrome),
                        )
                        .child(
                            div()
                                .absolute()
                                .top(pt(Space::XS))
                                .right(pt(Space::XS))
                                .flex()
                                .items_center()
                                .justify_center()
                                .size(pt(16.))
                                .rounded_full()
                                .bg(chrome)
                                .child(icon("checkmark").size(9.).weight(FontWeight::BOLD).color(on_chrome)),
                        )
                    }),
            )
            .child(
                div()
                    .typed(TypeStyle::Callout, p)
                    .font_weight(if on { FontWeight::SEMIBOLD } else { FontWeight::NORMAL })
                    .truncate()
                    .child(rows::theme_name(id)),
            )
            .on_click(cx.listener(move |v, _, _, cx| {
                v.select(row, cx);
                v.set_theme(&id_owned, cx);
            }))
            .into_any_element()
    }
}

impl Focusable for SettingsView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for SettingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sys = next_theme::system_window(cx);
        // a pane is in the app's window: its zoom and title are the window's own
        let pane = self.pane.is_some();
        if let Some(z) = self.zoom_to_apply.take()
            && !pane
        {
            zoom::apply(window, z);
        }
        if !pane && self.titled != Some(self.page) {
            self.titled = Some(self.page);
            window.set_window_title(&self.page_title(self.page));
        }
        if self.focus_pages {
            self.focus_pages = false;
            window.focus(&self.focus);
        }
        self.mcp_focus(window, cx);
        if self.ext_focus {
            self.ext_focus = false;
            window.focus(&self.ext_field.focus_handle(cx));
        }
        if !pane && window.focused(cx).is_none() {
            window.focus(&self.focus);
        }
        self.keyed = !pane || self.focus.contains_focused(window, cx);
        if self.side == Side::Search && !self.search.focus_handle(cx).is_focused(window) && self.query(cx).is_empty() {
            self.side = Side::Pages;
        }
        forget(&self.rects, A_ROOT..A_END);
        a11y::request(window, cx);
        let p = palette(cx).clone();
        let me = cx.entity();
        let mut hints = self.hints(cx);
        if pane {
            // no other page to go to, and Esc is the window's
            hints.retain(|(k, w)| *k != "⌃Tab" && (*k, *w) != ("Esc", "back"));
        }
        let sidebar = (!pane).then(|| self.sidebar(cx));
        let status = self.status.clone();
        let ask = self.asking.map(|days| self.ask_el(days, &p, cx));
        let edit = self.editing.is_some().then(|| self.edit_el(&p, cx));
        let account = self.account_overlay(&p, cx);
        let agents = self.agents_overlay(&p, cx);
        let mcp = self.mcp_overlay(&p, cx);
        let security = self.security_overlay(&p, cx);
        div()
            .id("settings")
            .key_context("Settings")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|v, e: &gpui::KeyDownEvent, window, cx| {
                if v.key(&e.keystroke, window, cx) {
                    cx.stop_propagation();
                }
            }))
            .relative()
            .flex()
            .size_full()
            // `.lookScheme()` round the window (MessageBoardMacApp.swift:62): the theme's own light or dark, its text,
            // and Geist at body size for what names no style of its own; the grouped Form on the window's own background
            // (a pane is on its panel's, as every panel's screen)
            .when(!pane, |d| d.bg(self.sys.window))
            .text_color(p.text)
            .font_family(p.font.family())
            .text_size(TypeStyle::Body.rems())
            .child(track(&self.rects, A_ROOT))
            .children(sidebar)
            .when(!pane, |d| d.child(div().flex_none().w(px(1.)).h_full().bg(p.edge)))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    // a pane's title is its panel's strip
                    .when(pane, |d| d.pt(pt(Space::M)))
                    .when(!pane, |d| d.child(
                        // the page's title, as SettingsView.swift:277-284 draws it
                        div()
                            .relative()
                            .px(pt(Space::XL))
                            .pt(pt(Space::L))
                            // its first group 35 pt below the title's middle, as in the Swift stills
                            .pb(pt(Space::XL))
                            .typed(TypeStyle::Title2, &p)
                            .font_weight(FontWeight::BOLD)
                            .child(track(&self.rects, A_TITLE))
                            .child(self.page_title(self.page)),
                    ))
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .w_full()
                            .min_h_0()
                            .child(track(&self.rects, A_BODY))
                            .child(
                                list(self.list.clone(), move |ix, _, cx| me.update(cx, |v, cx| v.row_el(ix, cx)))
                                    .size_full()
                                    .pb(pt(Space::XL)),
                            )
                            .child(self.title_edge(&p)),
                    )
                    .children(status.map(|s| {
                        div().px(pt(Space::XL)).py(pt(Space::XS)).typed(TypeStyle::Callout, &p).text_color(p.alert).child(s)
                    }))
                    .child(div().h(px(1.)).w_full().bg(p.edge))
                    .child(
                        // the key hints, as SettingsView.swift:287-304: Geist Mono caption, the key in the text's colour
                        // and semibold, then its word in the secondary, one line 28 pt high
                        div()
                            .relative()
                            .flex()
                            .items_center()
                            .gap(pt(Space::L))
                            .px(pt(Space::L))
                            .h(pt(28.))
                            .mono(TypeStyle::Caption)
                            .child(track(&self.rects, A_HINTS))
                            .children(hints.into_iter().map(|(k, w)| {
                                div()
                                    .flex()
                                    .child(div().font_weight(FontWeight::SEMIBOLD).text_color(p.text).child(k))
                                    .child(div().text_color(p.dim).child(format!("\u{a0}{w}")))
                            })),
                    ),
            )
            .children(ask)
            .children(edit)
            .children(account)
            .children(agents)
            .children(mcp)
            .children(security)
    }
}

impl SettingsView {
    /// Traces kept for's question before a shorter time (Swift's alert): what goes, why it can't come back, Cancel and
    /// Delete Older Words (the default: ↩). Modal: a click beside it reaches nothing under it.
    fn ask_el(&self, days: i32, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let button = |id: &'static str, a: u64, words: &'static str, default: bool| {
            div()
                .id(id)
                .relative()
                .px_3()
                .py_1()
                .rounded_md()
                .cursor_pointer()
                .typed(TypeStyle::Subheadline, p)
                .font_weight(if default { FontWeight::SEMIBOLD } else { FontWeight::NORMAL })
                .bg(if default { p.alert } else { p.edge })
                .text_color(if default { p.alert_ink } else { p.text })
                .child(track(&self.rects, a))
                .child(words)
        };
        let card = div()
            .relative()
            .w(rems(24.))
            .p_4()
            .flex()
            .flex_col()
            .gap_2()
            .rounded_lg()
            .border_1()
            .border_color(p.edge)
            .bg(p.top)
            .shadow_lg()
            .child(track(&self.rects, A_ASK))
            .child(div().font_weight(FontWeight::BOLD).child(rows::trace_ask(days)))
            .child(div().typed(TypeStyle::Subheadline, p).text_color(p.dim).child(rows::TRACE_ASK_WHY))
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .pt_2()
                    .child(button("trace-ask-cancel", A_ASK_CANCEL, "Cancel", false).on_click(cx.listener(|v, _, _, cx| v.cancel_trace(cx))))
                    .child(
                        button("trace-ask-yes", A_ASK_YES, rows::TRACE_ASK_YES, true).on_click(cx.listener(|v, _, _, cx| v.confirm_trace(cx))),
                    ),
            );
        div()
            .id("trace-ask")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .bg(tint(p.bottom, 0.5))
            .child(card)
            .into_any_element()
    }

    /// Today's sections' editor (EditToday.swift's Mac sheet): Shown, numbered, then More to add; what couldn't be
    /// saved under them; its keys, Cancel and Save. Modal: a click beside it reaches nothing under it.
    fn edit_el(&self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let Some(e) = self.editing.as_ref() else { return div().into_any_element() };
        let current = e.current();
        let shown = e.order.shown();
        let hidden = e.order.hidden();
        let row = |k: usize, s: &today_edit::Section, number: Option<usize>| {
            let on = current.as_deref() == Some(s.id.as_str());
            let id = s.id.clone();
            div()
                .id(("today-edit-row", k))
                .relative()
                .flex()
                .items_center()
                .gap_2()
                .px_2()
                .py_1()
                .rounded_md()
                .cursor_pointer()
                .bg(if on { tint(p.accent, 0.22) } else { tint(p.accent, 0.) })
                .border_1()
                .border_color(if on { tint(p.accent, 0.6) } else { tint(p.accent, 0.) })
                .child(track(&self.rects, A_EDIT_ROW0 + k as u64))
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_center()
                        .size(rems(1.125))
                        .rounded_sm()
                        .bg(p.edge)
                        .typed(TypeStyle::Caption, p)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(if number.is_some() { p.dim } else { p.done })
                        .child(number.map(|n| n.to_string()).unwrap_or_else(|| "+".into())),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .min_w_0()
                        .text_color(if number.is_some() { p.text } else { p.dim })
                        .child(div().font_weight(if number.is_some() { FontWeight::SEMIBOLD } else { FontWeight::NORMAL }).child(s.title.clone()))
                        .when(!s.detail.is_empty(), |d| d.child(div().typed(TypeStyle::Caption, p).text_color(p.dim).child(s.detail.clone()))),
                )
                .on_click(cx.listener(move |v, ev: &gpui::ClickEvent, _, cx| {
                    if let Some(e) = v.editing.as_mut() {
                        e.picked = Some(id.clone());
                    }
                    if ev.click_count() >= 2 {
                        v.edit_toggle(Some(id.clone()), cx);
                    }
                    cx.notify();
                }))
                .into_any_element()
        };
        let heading = |t: &'static str| div().pt_2().typed(TypeStyle::Caption, p).font_weight(FontWeight::SEMIBOLD).text_color(p.dim).child(t.to_uppercase());
        let mut list = div().flex().flex_col().gap(rems(0.125)).child(heading("Shown"));
        if shown.is_empty() {
            list = list.child(div().px_2().py_1().typed(TypeStyle::Subheadline, p).text_color(p.dim).child("None: Today shows only the date."));
        }
        for (k, s) in shown.iter().enumerate() {
            list = list.child(row(k, s, Some(k + 1)));
        }
        if !hidden.is_empty() {
            list = list.child(heading("More to add"));
            for (k, s) in hidden.iter().enumerate() {
                list = list.child(row(shown.len() + k, s, None));
            }
        }
        let mut notes = vec![];
        if e.order.overtaken() {
            notes.push(today_edit::OVERTAKEN.to_string());
        }
        notes.extend(e.problem.clone());
        let button = |id: &'static str, a: u64, words: &'static str, default: bool| {
            div()
                .id(id)
                .relative()
                .px_3()
                .py_1()
                .rounded_md()
                .cursor_pointer()
                .typed(TypeStyle::Subheadline, p)
                .font_weight(if default { FontWeight::SEMIBOLD } else { FontWeight::NORMAL })
                .bg(if default { p.accent } else { p.edge })
                .text_color(if default { p.ink } else { p.text })
                .child(track(&self.rects, a))
                .child(words)
        };
        let card = div()
            .relative()
            .w(rems(30.))
            .max_h(rems(34.))
            .p_4()
            .flex()
            .flex_col()
            .gap_2()
            .rounded_lg()
            .border_1()
            .border_color(p.edge)
            .bg(p.top)
            .shadow_lg()
            .child(track(&self.rects, A_EDIT))
            .child(div().typed(TypeStyle::Title3, p).font_weight(FontWeight::BOLD).child("Today's sections"))
            .child(div().typed(TypeStyle::Subheadline, p).text_color(p.dim).child("What Today shows, and in what order: app.today.sections, in app.toml too"))
            .child(div().id("today-edit-list").flex_1().min_h_0().overflow_y_scroll().child(list))
            .children(notes.into_iter().map(|n| div().typed(TypeStyle::Subheadline, p).text_color(p.dim).child(n)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .pt_2()
                    .child(div().flex_1().typed(TypeStyle::Caption, p).text_color(p.dim).child("↑↓ pick   ⌥↑↓ move   space hide or show"))
                    .child(button("today-edit-cancel", A_EDIT_CANCEL, "Cancel", false).on_click(cx.listener(|v, _, _, cx| v.edit_cancel(cx))))
                    .child(button("today-edit-save", A_EDIT_SAVE, "Save", true).on_click(cx.listener(|v, _, _, cx| v.edit_save(cx)))),
            );
        div()
            .id("today-edit")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .bg(tint(p.bottom, 0.5))
            .child(card)
            .into_any_element()
    }
}

fn bounds(n: &mut Node, rects: &HashMap<u64, gpui::Bounds<gpui::Pixels>>, id: u64) {
    if let Some(b) = rects.get(&id) {
        n.set_bounds(arect(*b));
    }
}

impl Screen for SettingsView {
    fn rects(&self) -> Rects {
        self.rects.clone()
    }

    fn focus(&self, window: &Window, cx: &App) -> Option<NodeId> {
        self.search.focus_handle(cx).is_focused(window).then_some(NodeId(A_SEARCH))
    }

    fn focus_handles(&self, cx: &App) -> Vec<(NodeId, gpui::FocusHandle)> {
        vec![(NodeId(A_SEARCH), self.search.focus_handle(cx))]
    }

    fn fragment(&self, cx: &App) -> Fragment {
        let rects = self.rects.borrow();
        let mut nodes: Vec<(NodeId, Node)> = vec![];
        let mut kids = vec![];
        let mut focus = None;

        let pane = self.pane.is_some();
        let mut search = Node::new(Role::SearchInput);
        search.set_label("Search settings");
        search.set_value(self.query(cx));
        search.add_action(A11yAction::Focus);
        search.add_action(A11yAction::SetValue);
        bounds(&mut search, &rects, A_SEARCH);
        // a pane has no search, pages or title of its own: only its rows
        if !pane {
            nodes.push((NodeId(A_SEARCH), search));
            kids.push(NodeId(A_SEARCH));
        }
        if self.side == Side::Search && !pane {
            focus = Some(NodeId(A_SEARCH));
        }

        if !pane && self.query(cx).is_empty() {
            let mut pages = Node::new(Role::List);
            pages.set_label("Settings pages");
            let mut ids = vec![];
            for (i, page) in self.all_pages().iter().enumerate() {
                let id = A_PAGE0 + i as u64;
                let mut n = Node::new(Role::ListItem);
                let waiting = self.data.waiting(*page);
                let title = self.page_title(*page);
                n.set_label(if waiting > 0 { format!("{title}, {waiting} waiting") } else { title });
                n.set_selected(*page == self.page);
                n.add_action(A11yAction::Click);
                bounds(&mut n, &rects, id);
                nodes.push((NodeId(id), n));
                ids.push(NodeId(id));
                if *page == self.page && self.side == Side::Pages {
                    focus = Some(NodeId(id));
                }
            }
            pages.set_children(ids);
            bounds(&mut pages, &rects, A_PAGES);
            nodes.push((NodeId(A_PAGES), pages));
            kids.push(NodeId(A_PAGES));
        } else if !pane {
            let mut results = Node::new(Role::List);
            results.set_label("Settings found");
            let mut ids = vec![];
            for (i, item) in self.hits.iter().enumerate() {
                let id = A_RESULT0 + i as u64;
                let mut n = Node::new(Role::ListItem);
                n.set_label(format!("{}, {}", item.title, item.page_title));
                n.set_selected(i == self.found);
                n.add_action(A11yAction::Click);
                bounds(&mut n, &rects, id);
                nodes.push((NodeId(id), n));
                ids.push(NodeId(id));
            }
            results.set_children(ids);
            bounds(&mut results, &rects, A_RESULTS);
            nodes.push((NodeId(A_RESULTS), results));
            kids.push(NodeId(A_RESULTS));
        }

        let mut title = Node::new(Role::Heading);
        title.set_label(self.page_title(self.page));
        bounds(&mut title, &rects, A_TITLE);
        if !pane {
            nodes.push((NodeId(A_TITLE), title));
            kids.push(NodeId(A_TITLE));
        }

        // the page's rows that were drawn this frame
        let mut body = Node::new(Role::Group);
        body.set_label(format!("{} settings", self.page_title(self.page)));
        let mut drawn: Vec<usize> = rects
            .keys()
            .filter(|k| (A_ROW0..A_BTN0).contains(*k))
            .map(|k| (*k - A_ROW0) as usize)
            .filter(|i| *i < self.rows.len())
            .collect();
        drawn.sort();
        let mut ids = vec![];
        for ix in drawn {
            let row = &self.rows[ix];
            let id = A_ROW0 + ix as u64;
            let keyed = self.stop == Some(ix) && self.side == Side::Page;
            // a row of buttons' picked one, which has the keys in its place
            let mut picked_node = None;
            let mut n = match &row.kind {
                Kind::Section(t) => {
                    let mut n = Node::new(Role::Heading);
                    n.set_label(t.clone());
                    n
                }
                Kind::Note(t) => {
                    let mut n = Node::new(Role::Label);
                    n.set_label(t.clone());
                    n
                }
                Kind::Card { title, sub, .. } => {
                    let mut n = Node::new(Role::Label);
                    n.set_label(format!("{title}, {sub}"));
                    n
                }
                Kind::Info { title, lines, badge, .. } => {
                    // one that opens something is a button (Today's sections' Edit…)
                    let opens = row.id.as_deref().is_some_and(|i| rows::opens(i) || security::opens(&self.data, i));
                    let mut n = Node::new(if opens { Role::Button } else { Role::Label });
                    if opens {
                        n.add_action(A11yAction::Click);
                    }
                    let mut words = vec![title.clone()];
                    words.extend(lines.iter().cloned());
                    if let Some((b, _)) = badge {
                        words.push(b.clone());
                    }
                    n.set_label(words.join(", "));
                    n
                }
                Kind::Toggle { title, on } => {
                    let mut n = Node::new(Role::Switch);
                    n.set_label(title.clone());
                    n.set_toggled(if *on { Toggled::True } else { Toggled::False });
                    n.add_action(A11yAction::Click);
                    n
                }
                Kind::Slider { title, value, least, caption } => {
                    let mut n = Node::new(Role::Slider);
                    n.set_label(title.clone());
                    if let Some(c) = caption {
                        n.set_description(c.clone());
                    }
                    n.set_value(rows::percent(*value));
                    n.set_numeric_value((value * 100.).round());
                    n.set_min_numeric_value((least * 100.).round());
                    n.set_max_numeric_value(100.);
                    n.set_numeric_value_step(5.);
                    n.add_action(A11yAction::Increment);
                    n.add_action(A11yAction::Decrement);
                    n.add_action(A11yAction::SetValue);
                    n
                }
                Kind::Choice { title, options, current } => {
                    let mut n = Node::new(Role::RadioGroup);
                    n.set_label(title.clone());
                    let mut opts = vec![];
                    let base = self.option_base(ix);
                    for (k, o) in options.iter().enumerate() {
                        let oid = base + k as u64;
                        let mut on = Node::new(Role::RadioButton);
                        on.set_label(o.clone());
                        on.set_toggled(if k == *current { Toggled::True } else { Toggled::False });
                        on.add_action(A11yAction::Click);
                        bounds(&mut on, &rects, oid);
                        nodes.push((NodeId(oid), on));
                        opts.push(NodeId(oid));
                    }
                    n.set_children(opts);
                    n
                }
                Kind::Themes { options, current } => {
                    let mut n = Node::new(Role::RadioGroup);
                    n.set_label("Theme");
                    let mut opts = vec![];
                    for (k, o) in options.iter().enumerate() {
                        let tid = A_THEME0 + k as u64;
                        let mut on = Node::new(Role::RadioButton);
                        on.set_label(rows::theme_name(o));
                        on.set_toggled(if k == *current { Toggled::True } else { Toggled::False });
                        on.add_action(A11yAction::Click);
                        bounds(&mut on, &rects, tid);
                        nodes.push((NodeId(tid), on));
                        opts.push(NodeId(tid));
                    }
                    n.set_children(opts);
                    n
                }
                Kind::Action { title, detail, shortcut, on } => {
                    let mut n = Node::new(Role::Button);
                    let mut words = vec![title.clone()];
                    words.extend(detail.iter().cloned());
                    if *on {
                        words.push("in force".into());
                    }
                    n.set_label(words.join(", "));
                    if let Some(k) = shortcut {
                        n.set_keyboard_shortcut(k.clone());
                    }
                    n.add_action(A11yAction::Click);
                    n
                }
                Kind::Key { action, name, keys, .. } => {
                    let mut n = Node::new(Role::Button);
                    let recording = self.recording.as_ref().is_some_and(|r| &r.action == action);
                    let keys = if keys.is_empty() { "none".to_string() } else { keys.join(" or ") };
                    let mut label = format!("{name}: {keys}");
                    if recording {
                        label += ", recording: press a key";
                    }
                    if let Some(p) = self.problems.get(action) {
                        label += &format!(", {p}");
                    }
                    n.set_label(label);
                    n.set_value(self.keys.keys(action).iter().map(Trigger::text).collect::<Vec<_>>().join(", "));
                    n.add_action(A11yAction::Click);
                    n.add_action(A11yAction::SetValue);
                    n
                }
                Kind::Field { title, value, .. } => {
                    // New Secret…'s value is a password field, said as its dots (VEL-105 step 4)
                    let mut n = Node::new(if row.id.as_deref() == Some(mcp_form::NEW_VALUE) { Role::PasswordInput } else { Role::TextInput });
                    n.set_label(title.clone());
                    n.set_value(value.clone());
                    n.add_action(A11yAction::Click);
                    n.add_action(A11yAction::SetValue);
                    n
                }
                Kind::Button { title, enabled, .. } => {
                    let mut n = Node::new(Role::Button);
                    n.set_label(title.clone());
                    if *enabled {
                        n.add_action(A11yAction::Click);
                    } else {
                        n.set_disabled();
                    }
                    n
                }
                // VEL-105: a group of its buttons, each a button of its own VoiceOver presses
                Kind::Buttons { buttons, picked } => {
                    let base = self.button_base(ix);
                    let mut inside = vec![];
                    for (j, b) in buttons.iter().enumerate() {
                        let bid = base + j as u64;
                        let mut c = Node::new(Role::Button);
                        c.set_label(b.title.clone());
                        if b.enabled {
                            c.add_action(A11yAction::Click);
                        } else {
                            c.set_disabled();
                        }
                        c.set_selected(keyed && j == *picked);
                        bounds(&mut c, &rects, bid);
                        nodes.push((NodeId(bid), c));
                        inside.push(NodeId(bid));
                        if keyed && j == *picked {
                            picked_node = Some(NodeId(bid));
                        }
                    }
                    let mut n = Node::new(Role::Group);
                    n.set_label(buttons.iter().map(|b| b.title.as_str()).collect::<Vec<_>>().join(", "));
                    n.set_children(inside);
                    n
                }
            };
            // VEL-105 step 5a: a time's From and To, steppers VoiceOver adjusts (Swift's DatePicker)
            if let Some((name, at, _)) = row.id.as_deref().filter(|_| self.page == Page::Machines).and_then(|i| awake::stepper(&self.data, i)) {
                n.set_role(Role::SpinButton);
                n.set_label(name);
                n.set_value(at);
                n.add_action(A11yAction::Increment);
                n.add_action(A11yAction::Decrement);
                n.add_action(A11yAction::SetValue);
            }
            if row.id.is_some() {
                n.set_selected(keyed);
            }
            bounds(&mut n, &rects, id);
            nodes.push((NodeId(id), n));
            ids.push(NodeId(id));
            if keyed {
                focus = Some(NodeId(id));
            }
            if picked_node.is_some() {
                focus = picked_node;
            }
        }
        body.set_children(ids);
        bounds(&mut body, &rects, A_BODY);
        nodes.push((NodeId(A_BODY), body));
        kids.push(NodeId(A_BODY));

        if let Some(days) = self.asking {
            let mut ids = vec![];
            for (id, words) in [(A_ASK_CANCEL, "Cancel"), (A_ASK_YES, rows::TRACE_ASK_YES)] {
                let mut b = Node::new(Role::Button);
                b.set_label(words);
                b.add_action(A11yAction::Click);
                bounds(&mut b, &rects, id);
                nodes.push((NodeId(id), b));
                ids.push(NodeId(id));
            }
            let mut ask = Node::new(Role::Dialog);
            ask.set_label(rows::trace_ask(days));
            ask.set_description(rows::TRACE_ASK_WHY);
            ask.set_children(ids);
            bounds(&mut ask, &rects, A_ASK);
            nodes.push((NodeId(A_ASK), ask));
            kids.push(NodeId(A_ASK));
            // the default button, as an alert's: ↩ presses it
            focus = Some(NodeId(A_ASK_YES));
        }
        self.account_fragment(&mut nodes, &mut kids, &mut focus, &rects);
        self.agents_fragment(&mut nodes, &mut kids, &mut focus, &rects);
        self.mcp_fragment(&mut nodes, &mut kids, &mut focus, &rects);
        self.security_fragment(&mut nodes, &mut kids, &mut focus, &rects);

        if let Some(e) = &self.editing {
            let current = e.current();
            let shown = e.order.shown().len();
            let mut ids = vec![];
            for (k, s) in e.order.rows().iter().enumerate() {
                let id = A_EDIT_ROW0 + k as u64;
                let mut n = Node::new(Role::ListItem);
                let place = if k < shown { format!("shown, {}", k + 1) } else { "not shown".to_string() };
                let mut words = vec![s.title.clone()];
                if !s.detail.is_empty() {
                    words.push(s.detail.clone());
                }
                words.push(place);
                n.set_label(words.join(", "));
                n.set_selected(current.as_deref() == Some(s.id.as_str()));
                n.add_action(A11yAction::Click);
                bounds(&mut n, &rects, id);
                nodes.push((NodeId(id), n));
                ids.push(NodeId(id));
                if current.as_deref() == Some(s.id.as_str()) {
                    focus = Some(NodeId(id));
                }
            }
            for (id, words) in [(A_EDIT_CANCEL, "Cancel"), (A_EDIT_SAVE, "Save")] {
                let mut b = Node::new(Role::Button);
                b.set_label(words);
                b.add_action(A11yAction::Click);
                bounds(&mut b, &rects, id);
                nodes.push((NodeId(id), b));
                ids.push(NodeId(id));
            }
            let mut edit = Node::new(Role::Dialog);
            edit.set_label("Today's sections");
            let mut said = vec!["What Today shows, and in what order".to_string()];
            if e.order.overtaken() {
                said.push(today_edit::OVERTAKEN.into());
            }
            said.extend(e.problem.clone());
            edit.set_description(said.join(". "));
            edit.set_children(ids);
            bounds(&mut edit, &rects, A_EDIT);
            nodes.push((NodeId(A_EDIT), edit));
            kids.push(NodeId(A_EDIT));
        }

        let mut hints = Node::new(Role::Label);
        hints.set_label(self.hints(cx).iter().map(|(k, w)| format!("{k} {w}")).collect::<Vec<_>>().join(", "));
        bounds(&mut hints, &rects, A_HINTS);
        nodes.push((NodeId(A_HINTS), hints));
        kids.push(NodeId(A_HINTS));

        let mut root = Node::new(Role::Group);
        root.set_label("Settings");
        root.set_children(kids);
        bounds(&mut root, &rects, A_ROOT);
        nodes.push((NodeId(A_ROOT), root));
        Fragment { root: NodeId(A_ROOT), nodes, focus }
    }

    fn act(&mut self, req: &accesskit::ActionRequest, cx: &mut Context<Self>) -> bool {
        let id = req.target_node.0;
        if !(A_ROOT..A_END).contains(&id) {
            return false;
        }
        let value = match &req.data {
            Some(ActionData::Value(v)) => Some(v.to_string()),
            _ => None,
        };
        if let Some(r) = self.account_act(id, req.action, cx) {
            return r;
        }
        if let Some(r) = self.agents_act(id, req.action, cx) {
            return r;
        }
        if let Some(r) = self.mcp_act(id, req.action, cx) {
            return r;
        }
        if let Some(r) = self.security_act(id, req.action, cx) {
            return r;
        }
        match (id, req.action) {
            (A_ASK_CANCEL, A11yAction::Click) => self.cancel_trace(cx),
            (A_ASK_YES, A11yAction::Click) => self.confirm_trace(cx),
            // while the question is up, nothing under it
            _ if self.asking.is_some() => return false,
            (A_EDIT_CANCEL, A11yAction::Click) => self.edit_cancel(cx),
            (A_EDIT_SAVE, A11yAction::Click) => self.edit_save(cx),
            // a row of the editor: hidden or shown, as a double click
            (i, A11yAction::Click) if self.editing.is_some() && (A_EDIT_ROW0..A_EDIT_ROW0 + 40).contains(&i) => {
                let id = self.editing.as_ref().and_then(|e| e.order.rows().get((i - A_EDIT_ROW0) as usize).map(|r| r.id.clone()));
                let Some(id) = id else { return false };
                self.edit_toggle(Some(id), cx);
            }
            // while the editor is up, nothing under it
            _ if self.editing.is_some() => return false,
            (A_SEARCH, A11yAction::SetValue) => self.set_query(value.as_deref().unwrap_or(""), cx),
            (A_SEARCH, A11yAction::Focus) => {
                self.side = Side::Search;
                cx.notify();
            }
            (i, A11yAction::Click) if (A_PAGE0..A_PAGE0 + self.all_pages().len() as u64).contains(&i) => {
                self.show(self.all_pages()[(i - A_PAGE0) as usize], cx)
            }
            (i, A11yAction::Click) if (A_RESULT0..A_THEME0).contains(&i) => {
                if let Some(hit) = self.hits.get((i - A_RESULT0) as usize).cloned() {
                    self.go_hit(&hit, cx);
                }
            }
            (i, A11yAction::Click) if (A_THEME0..A_OPTION0).contains(&i) => {
                let ids = rows::theme_ids();
                if let Some(t) = ids.get((i - A_THEME0) as usize) {
                    if let Some(ix) = self.rows.iter().position(|r| matches!(r.kind, Kind::Themes { .. })) {
                        self.select(ix, cx);
                    }
                    self.set_theme(&t.clone(), cx);
                }
            }
            (i, A11yAction::Click) if (A_OPTION0..A_ROW0).contains(&i) => {
                // the page's nth choice (a hundred ids each, in order), its kth option
                let (nth, k) = (((i - A_OPTION0) / 100) as usize, ((i - A_OPTION0) % 100) as usize);
                let Some(ix) = self.rows.iter().enumerate().filter(|(_, r)| matches!(r.kind, Kind::Choice { .. })).map(|(ix, _)| ix).nth(nth) else {
                    return false;
                };
                self.select(ix, cx);
                let id = self.rows[ix].id.clone();
                self.choose(id.as_deref(), k, cx);
            }
            // VEL-105: a button of a row of buttons
            (i, A11yAction::Click) if (A_BTN0..A_END).contains(&i) => {
                let Some((ix, b)) = self.button_at(i - A_BTN0) else { return false };
                if !b.enabled {
                    return false;
                }
                self.select(ix, cx);
                self.press_button(&b.id, cx);
            }
            (i, action) if i >= A_ROW0 => {
                let ix = (i - A_ROW0) as usize;
                let Some(row) = self.rows.get(ix).cloned() else { return false };
                match (row.kind, action) {
                    (Kind::Toggle { on, .. }, A11yAction::Click) => {
                        self.select(ix, cx);
                        self.toggle(row.id.as_deref(), !on, cx);
                    }
                    (Kind::Info { .. }, A11yAction::Click) if row.id.as_deref().is_some_and(rows::opens) => {
                        self.select(ix, cx);
                        self.open_today(cx);
                    }
                    (Kind::Slider { value, least, .. }, A11yAction::Increment | A11yAction::Decrement) => {
                        self.select(ix, cx);
                        let next = rows::stepped(value, if action == A11yAction::Increment { 1 } else { -1 }, least);
                        if next != value
                            && let Some(id) = &row.id
                        {
                            self.set_slider(id, next, cx);
                        }
                    }
                    // "60%", "60" or "0.6"
                    (Kind::Slider { .. }, A11yAction::SetValue) => {
                        self.select(ix, cx);
                        let v = value.unwrap_or_default();
                        let Ok(n) = v.trim().trim_end_matches('%').trim().parse::<f64>() else { return false };
                        let Some(id) = &row.id else { return false };
                        self.set_slider(id, if n > 1. || v.contains('%') { n / 100. } else { n }, cx);
                    }
                    (Kind::Key { action, .. }, A11yAction::Click) => {
                        self.select(ix, cx);
                        self.record(action, false, None, cx);
                    }
                    (Kind::Action { .. }, A11yAction::Click) => {
                        self.select(ix, cx);
                        self.activate(None, cx);
                    }
                    // VEL-105 step 5a: a time's From or To adjusted, or set as typed ("8:30")
                    (Kind::Action { .. }, A11yAction::Increment | A11yAction::Decrement | A11yAction::SetValue)
                        if self.page == Page::Machines && row.id.as_deref().is_some_and(|i| awake::stepper(&self.data, i).is_some()) =>
                    {
                        self.select(ix, cx);
                        let to = row.id.as_deref() == Some("machines.edit.to");
                        match action {
                            A11yAction::SetValue => self.awake_act(awake::Act::At { to, at: value.unwrap_or_default() }, cx),
                            A11yAction::Increment => self.awake_act(awake::Act::Step { to, by: 1 }, cx),
                            _ => self.awake_act(awake::Act::Step { to, by: -1 }, cx),
                        }
                    }
                    // "opt+cmd+9, ctrl+w>h": its keys at once ("" for none, "default" for its own)
                    (Kind::Key { action, .. }, A11yAction::SetValue) => {
                        self.select(ix, cx);
                        let v = value.unwrap_or_default();
                        let list = if v.trim() == "default" {
                            None
                        } else {
                            Some(v.split(',').map(|k| k.trim().to_string()).filter(|k| !k.is_empty()).collect())
                        };
                        self.set_keys(&action, list, cx);
                    }
                    (Kind::Button { .. }, A11yAction::Click) => {
                        self.select(ix, cx);
                        self.press_button(row.id.as_deref().unwrap_or_default(), cx);
                    }
                    (Kind::Field { .. }, A11yAction::Click) => {
                        self.select(ix, cx);
                        self.start_typing(row.id.as_deref().unwrap_or_default(), cx);
                    }
                    // a field's words at once
                    (Kind::Field { .. }, A11yAction::SetValue) => {
                        self.select(ix, cx);
                        let id = row.id.clone().unwrap_or_default();
                        // EXT-190: an extension page's field: its words written to its key at once
                        if let Some(s) = ext_pages::setting(&self.data, &id) {
                            match ext_pages::typed_value(&s, &value.unwrap_or_default()) {
                                Some(v) => self.send_config(&s.key, v, cx),
                                None => self.status = Some(format!("{} takes a number", s.title)),
                            }
                            return true;
                        }
                        // New Secret…'s value: into its masked field, never the form
                        if id == mcp_form::NEW_VALUE {
                            self.set_new_value(&value.unwrap_or_default(), cx);
                            return true;
                        }
                        if let Some(f) = self.mcp.form.as_mut() {
                            f.set(&id, &value.unwrap_or_default());
                            f.problem = None;
                        }
                        self.rebuild(false);
                        cx.notify();
                    }
                    (_, A11yAction::Click) => self.select(ix, cx),
                    _ => return false,
                }
            }
            _ => return false,
        }
        true
    }
}

/// Where the demo and tests keep their settings, so they never touch yours.
pub fn scratch_file(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("pointman-next-settings-{name}-{}", std::process::id())).join("settings.toml")
}

/// The settings file's folder exists and the file is there (for a demo's first look).
pub fn ensure(file: &Path) {
    if let Some(d) = file.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    if !file.exists() {
        let _ = std::fs::write(file, "");
    }
}

#[cfg(test)]
mod tests;

/// The quarter of an hour at or after `t`: where the date row starts, as Swift's picker does an hour from now.
fn next_quarter(t: i64) -> i64 {
    (t + 899) / 900 * 900
}
