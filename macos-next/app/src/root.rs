//! The window: today's Mac app's three columns (sidebar | a channel's threads | the open thread), the keys, and the
//! accessibility tree of all of it. One entity draws the columns, so one frame's rects are in one place; the text
//! input is the only child entity.

use std::cell::Cell;
use std::collections::HashSet;
use std::time::Instant;

use gpui::{
    AnyElement, AnyWindowHandle, App, Bounds, Context, DragMoveEvent, Entity, FocusHandle, Focusable, IntoElement, Keystroke, ListAlignment,
    ListOffset, ListState, Render, TitlebarOptions, Window, WindowBounds, WindowId, WindowOptions, div, list, prelude::*, px, relative, rems,
    size,
};
use next_actions::{Keys, Outcome, Stroke};
use next_board::SharedBoard;
use next_theme::settings::Settings;
use next_theme::tokens::{Fill, Parts, Radius, Shell, Space, TypeStyle, Typed, alpha, label, pt};
use next_theme::{palette, zoom};
use next_ui::a11y::{self, Fragment, Screen};
use next_ui::accesskit::{Action as A11yAction, ActionRequest, Node, NodeId, Role};
use next_reply::{ReplyBox, Sent, Target};
use next_ui::{Rects, arect, forget, track};

use crate::layout::{self, DividerDrag, Layouts};
use crate::links;
use crate::menus::Run;
use crate::columns::{Column, Which};
use crate::sidebar::{self, Place, Row, Tone};
use crate::terminals::{Here, Shown, Terminals};
use crate::thread;

/// the panels right of the list (a child of this module: it reaches the window's fields)
#[path = "panels.rs"]
pub mod panels;
/// the middle column's list of threads, drawn as the Swift app's ThreadListView (a child of this module: it reaches the
/// window's fields)
#[path = "list.rs"]
pub mod list;
#[path = "list_panels.rs"]
pub mod list_panels;
#[path = "refs.rs"]
pub mod refs;
/// Jump To's matching, for the ⌘K bar's Go to (a child of this module: it reaches the window's fields)
#[path = "jump.rs"]
pub mod jump;
/// Keyboard Shortcuts (⌘/), a sheet over the window
#[path = "keymap.rs"]
pub mod keymap;
/// Keyboard hints: the bar of the keys that work now, at the window's foot (MB-1242)
#[path = "hints.rs"]
pub mod hints;
/// New Thread, New Channel, New Direct Message (⌘N ⌥⌘N ⇧⌘N), sheets over the window that write to the board
#[path = "sheets.rs"]
pub mod sheets;
#[path = "updates.rs"]
pub mod updates;
/// board writes from the window: pins and Undo, follows, Stop (VEL-46)
#[path = "writes.rs"]
pub mod writes;
// answering a decision, your own posts' Edit… and Delete, a post's menu (VEL-83)
#[path = "post_writes.rs"]
pub mod post_writes;
#[path = "post_menu.rs"]
pub mod post_menu;
#[path = "post_keys.rs"]
pub mod post_keys;
// VEL-177: the selected post's keys, the thread's and a side thread's, in one place
#[path = "post_keyed.rs"]
pub mod post_keyed;
// dd-chips (VEL-102): secrets' chips in posts: V and C on the selected post, a chip's presses
#[path = "secret_keys.rs"]
pub mod secret_keys;
#[path = "link_task.rs"]
pub mod link_task;
// dd-tasks: a thread's Rename…, Archive, Stop Auto-Sync and Stop the Agent, and a thread row's menu (VEL-104)
#[path = "thread_writes.rs"]
pub mod thread_writes;
// dd-tasks: arranging the sidebar: a channel's and a group's menu and keys (VEL-104)
#[path = "sidebar_menu.rs"]
pub mod sidebar_menu;
#[path = "workspaces.rs"]
pub mod workspaces;
/// the banner while this Mac is controlled from another device, a window of its own
#[path = "banner.rs"]
pub mod banner;
/// banners for what's for you, the Dock's badge, and the Inbox's and Needs you's rows item by item (VEL-82)
#[path = "notify.rs"]
pub mod notify;
// dd-files: pointman://asset links open their file (VEL-84)
#[path = "asset_links.rs"]
pub mod asset_links;
// dd-files: a file tile's own menu (VEL-102)
#[path = "file_menu.rs"]
pub mod file_menu;
/// dd-files: a chart post's chart in a window of its own
#[path = "chart_window.rs"]
pub mod chart_window;
/// dd-files: a secret's store form, from a secret ask's Add it
#[path = "secret_form.rs"]
pub mod secret_form;
/// EXT-197: an extension's command's machine and missing values, a sheet over the window
#[path = "machine_sheet.rs"]
pub mod machine_sheet;
/// links opened from outside the app: a browser's, a banner's (VEL-94)
#[path = "outside.rs"]
pub mod outside;
#[path = "signed_out.rs"]
pub mod signed_out;
/// a window's own light or dark (its title bar) as the theme's
#[path = "scheme.rs"]
pub mod scheme;
/// Search the board and Jump To (VEL-67, VEL-75 b): the ⌘K bar, and while it has words what it found in the list column
#[path = "search.rs"]
pub mod search;
/// dd-calls (VEL-109): into a call from the window: ⇧⌘H, ⌥⌘3, the Call button, Start a Call…'s picker, a row's call items
#[path = "calls.rs"]
pub mod calls;
// VEL-105: Needs you's approvals and waiting devices
#[path = "approval_cards.rs"]
pub mod approval_cards;
// VEL-105 step 6: the words a profile keeps, in a sheet (Description)
#[path = "profile_sheets.rs"]
pub mod profile_sheets;
use panels::Panels;

// accessibility node ids: the app shell's, all below 50,000 (screen crates have 100,000 and up)
pub const A_ROOT: u64 = 1;
/// the thread's More button over it, and its menu's items after it
pub const A_THREAD_MORE: u64 = 9480;
/// the thread's More button over it (the Mac app's stills: a 47.5 by 32 pt capsule)
const THREAD_MORE_W: f32 = 47.5;
const THREAD_MORE_H: f32 = 32.;
/// how long a link waits for the board to find what it names
const PENDING_LINK: std::time::Duration = std::time::Duration::from_secs(10);
/// VEL-142: how long a thread link waits before the status line says it's opening (one that opens sooner says nothing)
const OPENING_SHOWN: std::time::Duration = std::time::Duration::from_millis(400);
/// VEL-142: what the status line says while a thread link waits, and when its thread never comes
const OPENING: &str = "Opening\u{2026}";
const NOT_OPENED: &str = "Couldn't open the channel";
/// how long a link from outside the app waits for the board's first load (offline, or signed out: it never comes)
const UNLOADED_LINK: std::time::Duration = std::time::Duration::from_secs(60);
pub const A_SIDE: u64 = 100;
/// the sidebar's footer: Mac online or offline (opens Machines once this Mac's node is set up), and live updates off
pub const A_SIDE_MAC: u64 = 150;
pub const A_SIDE_LIVE: u64 = 151;
/// the footer's avatar: you, opening Settings on Account
pub const A_SIDE_ME: u64 = 152;
pub const A_SIDE_ROW: u64 = 200;
pub const A_THREADS: u64 = 2000;
pub const A_THREAD_ROW: u64 = 2100;
pub const A_REPLY: u64 = 9000;
/// the open thread's column with the pane beside it, the pane, and the divider between them (layout.rs)
pub const A_DETAIL: u64 = 9400;
/// the band over the thread or a screen: its width decides whether the ⌘K bar is in it (search::bar_fits)
pub const A_BAND: u64 = 9420;
/// where a screen's title in its band ends (its words' own width): the bar keeps clear of it (search::bar_room)
pub const A_BAND_TITLE: u64 = 9421;
pub const A_BESIDE: u64 = 9450;
pub const A_DIVIDER: u64 = 9500;
pub const A_POSTS: u64 = 10_000;
pub const A_POST_ROW: u64 = 10_100;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Area {
    Sidebar,
    List,
    Thread,
}

/// A row of the middle column: a thread, or (a project's) a task. A thread's is made by `Item::of` (list.rs).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Item {
    pub thread: Option<String>,
    pub title: String,
    pub sub: String,
    pub unread: i32,
    pub mentions: i32,
    /// when it last moved (its last post, else its start), in seconds since 1970; 0: not known
    pub at: i64,
    pub replies: i32,
    /// files on its first post
    pub files: i32,
    /// the folder or file it's auto-synced from
    pub sync: Option<String>,
    pub archived: bool,
    /// Threads': the thread's first post; `thread` is its channel
    pub root: Option<String>,
}

pub struct Root {
    pub board: SharedBoard,
    pub board_version: Cell<u64>,
    /// your terminal panes' settings as the terminals have them (the board's `app.panes.terminal.*`)
    terminal_config: next_board::TerminalConfig,
    /// your panels' bar and opacity and the window's vignette (the board's `app.panes.bar`, `app.panes.opacity`,
    /// `app.vignette`), as the window draws them
    pub(crate) look: next_board::LookConfig,
    settings_window: Option<AnyWindowHandle>,
    /// dd-files: the chart windows open, by their chart's block (chart_window.rs)
    chart_windows: Vec<(String, AnyWindowHandle)>,
    /// VEL-103: an extension's credential form waiting for the frame (secret_form.rs)
    secret_wanted: Option<secret_form::Asked>,
    /// VEL-181: an agent's form waiting for the frame, and its thread (form_panel.rs)
    form_wanted: Option<(next_posts::secret_ask::FormAsk, Option<String>)>,
    /// VEL-181: the forms opened and not stored yet, by their post and whether it's a Change: what's typed in each, in
    /// memory only, until it's stored, its person signs out or the app quits
    forms: std::collections::HashMap<(String, bool), gpui::Entity<panels::task_panels::form::FormView>>,
    /// VEL-181: whose `forms` are: the sign-outs the board had counted, and the person signed in as core last said. Theirs
    /// go when either moves on (`sync_forms`), their panels in the next frame (`forms_gone`)
    forms_of: (u64, String),
    forms_gone: Vec<gpui::Entity<panels::task_panels::form::FormView>>,
    /// VEL-105: the secrets this window's form is storing, by name: it takes only their answers (Settings takes its own)
    secrets_storing: Vec<String>,
    /// VEL-103: the pane a credential sheet is for (its view, the pane's id, the block's): told once it's stored
    credential_for: Option<(gpui::WeakEntity<next_panes::PanesView>, String, String)>,
    /// EXT-197: a form's Sign in yourself under way (secret_form.rs), through its pane beside the thread to its Save
    pub signing: Option<secret_form::Signing>,
    /// MB-1052: a sign-in being opened in your browser (OpenSignIn), by its hash, and whether a form's sheet asked
    sign_in_opening: Option<(String, bool)>,
    /// VEL-105 step 6: a profile's Edit description, its sheet waiting for the frame (profile_sheets.rs)
    words_wanted: Option<profile_sheets::Wanted>,
    window_id: WindowId,
    /// the trace navigator and the telemetry board, made when their sidebar row is first opened
    traces: Option<Entity<next_trace::NavigatorView>>,
    telemetry: Option<Entity<next_trace::TelemetryView>>,
    pub projects: Option<Entity<next_projects::ProjectsView>>,
    files: Option<Entity<next_files::FilesView>>,
    /// the Terminals screen and the terminal beside the open thread (terminals.rs)
    pub terminals: Terminals,
    /// how much of the column the pane beside each thread takes (layout.rs); in memory unless main loads the file
    pub layouts: Layouts,
    /// the column's width and the narrowest a side may be, as last drawn (px), for the divider's keys
    divider_room: Cell<Option<(f32, f32)>>,
    /// the thread that was open last, for Files to show
    last_thread: Option<String>,
    /// the place the window last showed its panels in, before a screen took the columns (a trace popped out of the
    /// Traces screen goes back to it)
    panels_place: Option<Place>,
    /// the thread it had open there, while a screen has the columns: its panels come back on it (VEL-185)
    panels_thread: Option<Item>,
    /// the thread the Files view is on
    files_thread: Option<String>,
    /// a view to give the keyboard to on the next draw
    focus_view: bool,
    /// next-posts' thread view for the open thread, made when the first thread is drawn
    posts_view: Option<Entity<next_posts::ThreadView>>,
    posts_thread: Option<String>,
    posts_stale: bool,
    /// a thread just opened from the list, its unread count before opening marked it read, and whether you opened it
    /// (not a channel's first thread, nor a panel coming back): the posts view's "N new" line and the post it lands on
    /// (taken when the view is pointed at it)
    opened_unread: Option<(String, i32, bool)>,
    pub keys: Keys,
    pub settings: Settings,
    pub settings_seen: Option<std::time::SystemTime>,
    pub folded: HashSet<String>,
    pub rows: Vec<Row>,
    pub cursor: usize,
    /// the sidebar's rows' scroll, and the row it last kept in view: the sidebar draws keeping the keys' row in view each
    /// time it moves (VEL-179, `reveal_side_row`)
    pub sidebar_scroll: gpui::ScrollHandle,
    side_shown: Cell<usize>,
    pub place: Place,
    pub items: Vec<Item>,
    pub item_ix: Option<usize>,
    /// The thread open beside a list it isn't in: Today keeps what you were reading, as the Mac app's sidebar never
    /// changes the thread open (Navigator.swift `sidebar` and `thread`). None while the open thread is the list's
    /// picked row (`item_ix`). It counts only while its posts are on screen: whatever closes the thread clears them.
    pub kept: Option<Item>,
    /// The ⌘K bar: Jump To and Search the board, and while it has words what they found in the list column (search.rs)
    pub search: search::Search,
    /// whether the bar is at the top of the list column this frame (several panels up in the header, no band over them)
    bar_in_list: bool,
    /// the bar is folded to its button in the sidebar's part of the toolbar: several panels are up in the header on a
    /// channel, which has neither a band nor a list column for it (VEL-193)
    bar_in_side: bool,
    /// whether the bar is folded to its button this frame: no list column, and a band too narrow for it or none at all
    bar_folded: bool,
    /// the room the bar leaves at each end of the band this frame, in px (search::bar_room)
    band_room: f32,
    /// the folded bar was pressed (VoiceOver): it takes the keys on the next draw, as ⌘K
    search_wanted: bool,
    /// whether the bar has the keys in a key window this frame: its focus ring shows (search.rs)
    bar_keys: bool,
    /// whether the bar has the keys this frame: then no column draws the keys edge, nor its picked row in the accent
    bar_has_keys: bool,
    /// a file a search result opened, for Files to open once its view is made (`view_here`)
    file_wanted: Option<String>,
    /// a file link, waiting for the frame to open its panel (it needs the window; asset_links.rs)
    asset_at: Option<asset_links::At>,
    /// the thread row under the pointer (ThreadListView.swift:415 `.onHover { hovering = $0 }`): its details show
    pub hovered_item: Option<usize>,
    /// the Inbox and Needs you panels' own state (For you or Pinned, the picked row), by their panels' keys
    pub list_panels: list_panels::ListPanels,
    pub items_list: ListState,
    pub posts: Vec<thread::Row>,
    pub post_ix: Option<usize>,
    pub post_list: ListState,
    pub area: Area,
    pub sidebar_shown: bool,
    pub zoom: f32,
    pub reply: Entity<ReplyBox>,
    side_col: Entity<Column>,
    mid_col: Entity<Column>,
    /// Today: the window's one, in a panel while one shows it (VEL-208: it was the middle column)
    pub today: Entity<next_today::TodayView>,
    /// the thread the reply box is open on
    reply_thread: Option<String>,
    pub rects: Rects,
    pub focus: FocusHandle,
    pub status: String,
    /// what the status line says when it has nothing else to (VEL-44): the board's mode, "Read-only: …" or "Writes
    /// only in ch_…: …"; None: the app's name
    pub mode: Option<String>,
    /// no workspace yet (MB-1230): Add a Workspace has the window, nothing else is drawn, read out or run
    pub welcome: bool,
    /// a link's post, selected in the posts once they're drawn (its index there)
    reveal_post: Option<usize>,
    /// a link's task: (its project's key, its id), opened in Projects once it's drawn
    reveal_task: Option<(String, String)>,
    /// a link to something the board is still finding (a post's thread, a project's tasks): tried again as the
    /// board changes, until it opens or 10 s have gone
    pending_link: Option<(String, Instant)>,
    /// links opened from outside the app, waiting for the board (outside.rs): each with when the board first had it
    outside: Vec<(String, Option<Instant>)>,
    /// when those links began waiting for the board's first load: they're given up after UNLOADED_LINK (VEL-95)
    outside_unloaded: Option<Instant>,
    applied_zoom: Cell<f32>,
    /// the panels right of the list (panels.rs)
    pub panels: Panels,
    /// a click on a panel's node from the accessibility tree, done on the next draw
    deferred: Option<u64>,
    /// when you last looked at Machines (seconds since 1970): its panel shown or gone, as the Mac app's `sawMachines`
    pub machines_seen_at: i64,
    /// your sidebar's items as the last launch read them from your settings, kept beside the panels (`Store`)
    pub sidebar_kept: Option<Vec<String>>,
    /// your keys as core last gave them on this Mac, kept beside the panels (`Store`) for the next launch to start from
    pub keys_kept: Option<std::collections::HashMap<String, Vec<String>>>,
    /// whether a Machines panel was in the window at the last look
    machines_shown: bool,
    /// this Mac's name among your machines (agent.toml's), read once at launch by main; None: no node set up here
    pub machine_here: Option<String>,
    /// the workspaces you switch between, as the settings file has them (workspaces.rs); main reads them at launch
    pub workspaces: next_live::workspaces::Workspaces,
    /// the banner's window while this Mac is controlled from another device (banner.rs), and the line it shows
    pub banner: Option<gpui::WindowHandle<banner::Banner>>,
    pub banner_line: Option<String>,
    /// a pin or unpin Undo is offered for (writes.rs)
    pub pin_undo: Option<writes::PinUndo>,
    /// the banner's Stop, turned down: why, under its words
    pub banner_problem: Option<String>,
    /// the footer as the board has it: (this Mac's node online, live updates)
    footer: (bool, bool),
    /// you, for the footer's avatar: your name on the board (else your handle) and your handle
    me: Option<(String, String)>,
    /// each DM's face (its picture on this Mac, and whether it's an agent's) by its channel, and yours under "" (sidebar::pictures)
    pictures: std::collections::HashMap<String, (Option<std::path::PathBuf>, bool)>,
    /// the page Settings was last asked for from here (your avatar asks for the Account), kept before its window opens:
    /// a unit test's window can't open Settings (no platform window for its accessibility), so the tests read this
    pub(crate) settings_asked: Option<next_settings::pages::Page>,
    /// Open a Reference… (⌥⌘L) while its picker is up (refs.rs)
    pub refs: Option<refs::Refs>,
    /// a click on one of its rows from the accessibility tree, opened on the next draw
    refs_deferred: Option<refs::Ref>,
    /// VEL-103: a web link clicked, and the thread it was clicked in: its page panel opens as the frame draws
    page_deferred: Option<(String, Option<String>)>,
    /// dd-panes-term (VEL-103): a terminal's link followed: its panel opens as the frame draws (panels.rs)
    terminal_deferred: Option<String>,
    /// VEL-145: a run row's terminal button pressed (that agent's handle): its session opens as the frame draws, and
    /// its panel waits for it (thread_writes.rs)
    session_deferred: Option<String>,
    session_waiting: Option<thread_writes::SessionWait>,
    /// a link to a post in a side thread: (its thread, the side thread's post, the post), opened as the frame draws
    pub side_wanted: Option<(String, String, Option<String>)>,
    /// a post pressed from the accessibility tree in this thread view's posts: its panel takes the keys as the frame
    /// draws (`press_in_posts`)
    pub press_wanted: Option<gpui::EntityId>,
    /// a Go to row VoiceOver pressed: it goes on the next draw, where there's a window (search.rs)
    jump_deferred: Option<jump::Item>,
    /// New Thread, New Channel or New Direct Message while its sheet is up (sheets.rs)
    pub sheet: Option<sheets::Sheet>,
    /// Keyboard Shortcuts' sheet is up (keymap.rs)
    pub keymap: bool,
    /// checking for a newer Pointman Next, and its prompt (updates.rs)
    pub updater: next_updates::Updater,
    /// when the prompt showed: a build that's out waits a moment before ↩ and Esc answer it
    pub update_shown: Option<Instant>,
    /// the last key pressed in the window: a build that's out is offered after a quiet moment
    pub last_key: Instant,
    /// the node Root last said had the keys (`Screen::focus`): the tree is sent again when they move to another
    a11y_focus: Option<NodeId>,
    /// the toolbar's New menu is open (the sidebar's +: New Thread, New Channel…, New Direct Message…)
    new_menu: bool,
    /// the thread's More menu, open under its button over the thread (ThreadMenuAbove)
    thread_menu: bool,
    /// an item of it pressed through the accessibility tree: run on the next draw, where there's a window
    thread_menu_deferred: Option<&'static str>,
    /// what was last said, as a notice at the window's top (MainWindow.swift:97), and since when: it goes after 5 s
    notice: Option<(String, Instant)>,
    /// a post's menu, open where it was right-clicked (post_menu.rs)
    post_menu: Option<post_menu::PostMenu>,
    /// an item of it pressed through the accessibility tree: run on the next draw, where there's a window
    post_menu_deferred: Option<post_menu::Deferred>,
    /// the selected post's keys' own state: r waiting for its number (post_keys.rs)
    post_keys: post_keys::PostKeys,
    /// dd-tasks (VEL-104): a thread row's menu (thread_writes.rs)
    lists: thread_writes::Lists,
    /// dd-calls (VEL-109): Start a Call…'s picker while it's up (calls.rs)
    pub call_start: Option<next_call::start::Picker>,
    /// dd-calls: what the Thread menu's call item says now; the menus are set again when ⇧⌘H would do something else
    call_menu_title: &'static str,
    /// dd-calls: a call to bring forward on the next draw (the Call button's time, clicked in the posts)
    call_open_wanted: Option<String>,
    /// dd-calls: a call left from the bar or ⇧⌘H, whose panel closes on the next frame (where there's a window)
    call_close_wanted: Option<String>,
    /// dd-calls: the calls' version as last drawn, and the thread whose live call was last asked of core
    call_seen: u64,
    /// dd-calls: while you're in a call, the bar's clock once a second
    call_tick: Option<gpui::Task<()>>,
    /// VEL-105: Needs you's approval cards' clocks, once a second while one is shown (approval_cards.rs)
    cards_tick: Option<gpui::Task<()>>,
    /// VEL-105: each card's slot for VoiceOver's nodes, (its panel's key, its row's key); and Not mine… pressed by
    /// VoiceOver, asked on the next frame (approval_cards.rs)
    card_slots: Vec<(String, String)>,
    card_deferred: Option<String>,
    /// dd-calls-start: what of the call's pill the list's toolbar has room for, from last frame's sizes (calls.rs)
    pill_fit: Option<next_call::bar::PillLook>,
    call_thread: Option<String>,
}

impl Root {
    pub fn new(board: SharedBoard, settings: Settings, window: &mut Window, cx: &mut Context<Self>) -> Root {
        let reply = next_reply::view(board.clone(), cx);
        let me = cx.weak_entity();
        let (side_col, mid_col) = (cx.new(|_| Column::new(me.clone(), Which::Side)), cx.new(|_| Column::new(me.clone(), Which::Middle)));
        let today = next_today::view(board.clone(), cx);
        let search = search::Search::new(window, cx);
        a11y::add_screen_for(cx, window.window_handle().window_id(), &today);
        cx.subscribe_in(&today, window, |r: &mut Root, _, e: &next_today::TodayEvent, window, cx| r.today_event(e, window, cx)).detach();
        Root::watch_reply(&reply, window.window_handle().window_id(), window, cx);
        reply.update(cx, |r, cx| r.set_vim(settings.vim, cx));
        let mut keys = Keys::builtin();
        keys.register(next_settings::actions());
        keys.register(next_trace::actions());
        keys.register(next_posts::actions());
        keys.register(next_projects::actions());
        keys.register(next_files::actions());
        keys.register(next_workflows::actions());
        keys.register(next_reply::actions());
        Terminals::register(&mut keys);
        // yours from core, as the Swift app's (VEL-108); none until GetConfig answers, then the board's change takes them
        keys.adopt(&board.borrow().your_keys());
        Terminals::set_settings(&settings, cx);
        // VEL-105 step 5b: where terminals opened from here open (Settings › Terminals › Open terminals in)
        board.borrow_mut().set_terminal_app(&settings.terminal_app);
        let terminal_config = board.borrow().terminal_config();
        Terminals::set_terminal_config(&terminal_config, cx);
        let zoom = settings.zoom;
        let version = board.borrow().version();
        let look = board.borrow().look_config();
        crate::backdrop::set_blur(look.blur);
        // EXT-190: the ambient extension's movie, as your setting says (its page in Settings)
        crate::backdrop::set_movie(board.borrow().config_value(crate::backdrop::MOVIE_KEY).as_ref());
        crate::backdrop::set_ambient(&board.borrow().extensions());
        crate::backdrop::set_volume(board.borrow().config_value(crate::backdrop::VOLUME_KEY).as_ref());
        let mut root = Root {
            board_version: Cell::new(version),
            terminal_config,
            look,
            side_col,
            mid_col,
            today,
            settings_window: None,
            chart_windows: vec![],
            secret_wanted: None,
            form_wanted: None,
            forms: Default::default(),
            forms_of: Default::default(),
            forms_gone: vec![],
            secrets_storing: vec![],
            credential_for: None,
            signing: None,
            sign_in_opening: None,
            words_wanted: None,
            window_id: window.window_handle().window_id(),
            traces: None,
            telemetry: None,
            projects: None,
            files: None,
            terminals: Terminals::default(),
            layouts: Layouts::default(),
            divider_room: Cell::new(None),
            last_thread: None,
            panels_place: None,
            panels_thread: None,
            files_thread: None,
            focus_view: false,
            posts_view: None,
            posts_thread: None,
            posts_stale: false,
            opened_unread: None,
            board,
            keys,
            settings_seen: Settings::mtime(),
            settings,
            folded: HashSet::new(),
            rows: vec![],
            cursor: 0,
            sidebar_scroll: gpui::ScrollHandle::new(),
            side_shown: Cell::new(0),
            place: Place::Inbox,
            items: vec![],
            item_ix: None,
            kept: None,
            search,
            file_wanted: None,
            asset_at: None,
            hovered_item: None,
            list_panels: Default::default(),
            items_list: ListState::new(0, ListAlignment::Top, px(300.)),
            posts: vec![],
            post_ix: None,
            post_list: ListState::new(0, ListAlignment::Top, px(400.)),
            area: Area::Sidebar,
            sidebar_shown: true,
            zoom,
            reply,
            reply_thread: None,
            rects: Rects::default(),
            focus: cx.focus_handle(),
            status: String::new(),
            mode: None,
            welcome: false,
            reveal_post: None,
            reveal_task: None,
            pending_link: None,
            outside: Vec::new(),
            outside_unloaded: None,
            applied_zoom: Cell::new(0.0),
            panels: Panels::new(),
            deferred: None,
            machines_seen_at: 0,
            sidebar_kept: None,
            keys_kept: None,
            machines_shown: false,
            machine_here: None,
            workspaces: Default::default(),
            banner: None,
            banner_line: None,
            pin_undo: None,
            post_menu: None,
            post_menu_deferred: None,
            post_keys: Default::default(),
            lists: Default::default(),
            banner_problem: None,
            footer: (false, true),
            me: None,
            pictures: Default::default(),
            settings_asked: None,
            refs: None,
            refs_deferred: None,
            page_deferred: None,
            terminal_deferred: None,
            session_deferred: None,
            session_waiting: None,
            side_wanted: None,
            bar_in_list: false,
            bar_in_side: false,
            bar_folded: false,
            band_room: 0.,
            search_wanted: false,
            bar_keys: false,
            bar_has_keys: false,
            press_wanted: None,
            jump_deferred: None,
            sheet: None,
            keymap: false,
            updater: next_updates::Updater::for_launch(env!("CARGO_PKG_VERSION")),
            update_shown: None,
            last_key: Instant::now(),
            a11y_focus: None,
            new_menu: false,
            thread_menu: false,
            thread_menu_deferred: None,
            notice: None,
            call_start: None,
            call_menu_title: "Start a Call…",
            call_open_wanted: None,
            call_close_wanted: None,
            call_seen: 0,
            call_tick: None,
            cards_tick: None,
            card_slots: vec![],
            card_deferred: None,
            pill_fit: None,
            call_thread: None,
        };
        root.publish_updates(cx);
        root.refresh_rows();
        root.open_first();
        zoom::apply(window, zoom);
        root.applied_zoom.set(zoom);
        root
    }

    /// A reply box's posts and its Esc reach the window: each thread panel has one.
    pub(crate) fn watch_reply(reply: &Entity<ReplyBox>, window_id: WindowId, window: &mut Window, cx: &mut Context<Self>) {
        cx.subscribe(reply, |r: &mut Root, _, e: &Sent, cx| r.sent(&e.0, cx)).detach();
        // VEL-130: a vault row's C, as a chip's Copy (secret_keys.rs)
        cx.subscribe(reply, |r: &mut Root, _, e: &next_reply::vault::VaultCopy, cx| {
            r.secret_event(next_reply::vault::VAULT, &e.0, next_posts::ctx::SecretAct::Copy, cx)
        })
        .detach();
        cx.subscribe_in(reply, window, |r: &mut Root, _, _: &next_reply::Left, window, cx| {
            // Esc with no list open: the keys go back to the posts, the draft kept
            r.area = Area::Thread;
            window.focus(&r.focus);
            cx.notify();
        })
        .detach();
        cx.observe(reply, |_, _, cx| cx.notify()).detach();
        a11y::add_screen_for(cx, window_id, reply);
    }

    // ---- the data the columns show

    pub fn refresh_rows(&mut self) {
        let machines = next_machines::badge_of(&self.board, self.machines_seen_at) as u32;
        self.rows = sidebar::rows(&*self.board.borrow(), self.sidebar_kept.as_deref(), &self.folded, machines);
        let b = self.board.borrow();
        // your settings' items once read, kept for the next launch to open on
        if b.config_load() == next_board::ListLoad::Loaded {
            let items = b.sidebar_items();
            if self.sidebar_kept.as_ref() != Some(&items) {
                self.panels.store.set_sidebar_items(&items);
                self.sidebar_kept = Some(items);
            }
        }
        self.footer = (sidebar::mac_online(&b.nodes(), self.machine_here.as_deref()), b.connection().live);
        let handle = b.me();
        self.me = b.members().into_iter().find(|m| !handle.is_empty() && m.handle == handle).map(|m| {
            let name = if m.name.is_empty() { m.handle.clone() } else { m.name.clone() };
            (name, m.handle)
        });
        self.pictures = sidebar::pictures(&*b);
        self.cursor = self.cursor.min(self.rows.len().saturating_sub(1));
        drop(b);
    }

    /// The middle column's rows for a place: its threads (a project's: its tasks).
    fn place_items(&self, place: &Place) -> Vec<Item> {
        let b = self.board.borrow();
        let me = b.me();
        let of = |t: &next_board::Thread| Item::of(t, &*b, &me);
        match place {
            Place::NeedsYou => b.needs_you().iter().map(of).collect(),
            Place::Inbox => b.inbox().iter().map(of).collect(),
            Place::Threads => b.followed().iter().map(|f| Item::followed(f, &*b, &me)).collect(),
            Place::Traces | Place::Telemetry | Place::Projects | Place::Files | Place::Terminals => vec![],
            // the channel itself, as the one thread its place has (MB-821): no list beside it
            Place::Channel(id) => b.channel(id).iter().map(of).collect(),
            Place::Project(key) => b
                .tasks(key)
                .iter()
                .map(|t| Item {
                    thread: None,
                    title: format!("{}  {}", t.r#ref, t.work.as_option().map(|w| w.title.clone()).unwrap_or_default()),
                    ..Item::default()
                })
                .collect(),
        }
    }

    /// Takes the middle column to a place: its threads (a project's: its tasks), the first one open. Threads
    /// keeps the thread that's open, as the Mac app does (picking in its sidebar leaves `nav.thread` alone, and its
    /// thread list selects the open thread only where it's one of its own): picked in the list when it's there, else
    /// kept beside it until a thread is picked from the list. So does any place opened again, or come back to from a
    /// screen (VEL-185), but a channel opens itself. With none open, the first one opens. With no panel showing the
    /// window's thread, its thread gets one (VEL-144, `show_parked`).
    pub fn open_place(&mut self, place: Place) {
        self.set_place(place, true);
        self.show_parked();
    }

    /// `open_place` with no panel made: the window's panels coming back as they were (`back_to_panels`). `first`: with no
    /// thread to keep, the place's first one opens (and is read); not where nobody asked for the place (⌘R, coming back).
    fn set_place(&mut self, place: Place, first: bool) {
        // from a screen, the thread its panels had open
        let screen = self.shows_view();
        let open = if screen { self.panels_thread.take() } else { self.open_thread_item().cloned() };
        if let Some(t) = open.as_ref().and_then(|i| i.thread.clone()) {
            self.last_thread = Some(t);
        }
        if !screen {
            self.panels_place = Some(self.place.clone());
        }
        let again = self.panels_place.as_ref() == Some(&place);
        // VEL-199: gone somewhere else, a kept panel still waiting no longer holds that place's first thread back
        if self.panels.reopen_in.as_ref() != Some(&place) {
            self.panels.reopen_in = None;
        }
        self.items = self.place_items(&place);
        self.place = place;
        self.items_list.reset(self.items.len());
        self.panels_thread = open.clone().filter(|_| self.shows_view());
        let keeps = |o: &Item| match &self.place {
            Place::Threads => true,
            // a channel opens itself; its own posts stay where they are
            Place::Channel(id) => o.thread.as_deref() == Some(id.as_str()) || (again && !first),
            _ => again,
        };
        if let Some(open) = open.filter(keeps) {
            // Threads: by the thread (its channel open isn't it open)
            let threads = self.place == Place::Threads;
            self.item_ix = self.items.iter().position(|i| if threads { i.root.is_some() && i.root == open.root } else { i.thread == open.thread });
            match self.item_ix {
                // its posts come back from under the screen: no mark unless something's new
                Some(ix) if screen && !threads => {
                    self.set_item(ix);
                    self.open_unasked();
                }
                // (a followed thread is still beside its channel, as it was left)
                at => {
                    if let Some(id) = open.thread.as_deref().filter(|_| screen) {
                        self.show_posts(id);
                    }
                    self.kept = at.is_none().then_some(open);
                }
            }
            return;
        }
        self.kept = None;
        self.item_ix = None;
        self.posts.clear();
        self.post_ix = None;
        self.post_list.reset(0);
        if let Some(ix) = self.items.iter().position(|i| first && i.thread.is_some()) {
            self.set_item(ix);
            // (a channel is what was asked for; another place's first thread isn't)
            if !matches!(self.place, Place::Channel(_)) {
                self.open_unasked();
            }
        }
    }

    /// The thread just opened wasn't opened by you (a place's first thread, a panel coming back): it marks only a post
    /// you hadn't read, not its newest (ThreadView.swift's showFocused, Navigator.swift:180).
    pub(crate) fn open_unasked(&mut self) {
        if let Some(o) = self.opened_unread.as_mut() {
            o.2 = false;
        }
    }

    /// Polled about every 500 ms: when the board's `version()` has moved, rebuilds the sidebar rows, the middle
    /// column and the open thread's posts, keeping the selection (by thread id) and not marking anything read.
    pub fn sync_board(&mut self, cx: &mut Context<Self>) {
        let _s = gpui::frame_stats::span("Root: sync_board (500 ms poll)");
        self.keep_panels(cx);
        if self.note_machines_seen() {
            cx.notify();
        }
        // VEL-181: what one person typed goes when they sign out or someone else signs in (form_panel.rs)
        self.sync_forms(cx);
        self.open_wanted_projects(cx);
        // dd-tasks: kept task panels whose task has come since (task_panels.rs)
        self.open_wanted_cards(cx);
        // this Mac's banner, every poll: a grant runs out without a word from core
        self.sync_banner(cx);
        // writes core turned down since the last poll, and Undo's time
        self.sync_writes(cx);
        // VEL-105 step 7 (dd-machines): the page a Machines sign-in's fix answered with, in the browser (Swift's openURL)
        let link = self.board.borrow_mut().take_fix_link();
        if let Some(url) = link {
            cx.open_url(&url);
        }
        // Files' requests say when the Mac will see them, as the footer has it
        if let Some(f) = self.files.clone()
            && f.read(cx).mac_online() != self.footer.0
        {
            let online = self.footer.0;
            f.update(cx, |f, _| f.set_mac_online(online));
        }
        if let Some((link, since)) = self.pending_link.clone() {
            if since.elapsed() > PENDING_LINK {
                self.pending_link = None;
                self.status = match links::parse(&link) {
                    // VEL-142: a thread that never came may only have been slow, so it isn't put down to the board
                    links::Link::Channel { channel, .. } if self.current_thread().as_deref() != Some(channel.as_str()) => {
                        NOT_OPENED.into()
                    }
                    // VEL-156: its channel is open; the post never came (core didn't say where it is)
                    links::Link::Channel { post: Some(post), .. } => format!("Couldn't find post {} in this channel", number(&post)),
                    _ => format!("Couldn't find {} on this board", links::words(&link)),
                };
                cx.notify();
            } else {
                self.say_opening(&link, since, cx);
            }
        }
        // links from outside the app: once the board's first load is in, and a thread's while the board finds it
        self.follow_outside(cx);
        let v = self.board.borrow().version();
        if v == self.board_version.get() {
            return;
        }
        if let Some((link, since)) = self.pending_link.take() {
            if !self.open_link_from(&link, false, cx) {
                self.say_opening(&link, since, cx);
                self.pending_link = Some((link, since));
            }
        }
        self.board_version.set(v);
        // the search's answer may have come in, or the board moved under it (Go to for an empty bar too)
        if self.searching() {
            self.search_read(cx);
        } else {
            self.search_browse_read();
        }
        // app.mac.updates, as Settings shows it
        self.publish_updates(cx);
        let tc = self.board.borrow().terminal_config();
        if tc != self.terminal_config {
            Terminals::set_terminal_config(&tc, cx);
            self.terminal_config = tc;
        }
        self.look = self.board.borrow().look_config();
        crate::backdrop::set_blur(self.look.blur);
        crate::backdrop::set_movie(self.board.borrow().config_value(crate::backdrop::MOVIE_KEY).as_ref());
        crate::backdrop::set_ambient(&self.board.borrow().extensions());
        crate::backdrop::set_volume(self.board.borrow().config_value(crate::backdrop::VOLUME_KEY).as_ref());
        // your keys, as core has them now (changed here, in the Swift app, or on another device)
        let mine = self.board.borrow().your_keys();
        if self.keys.adopt(&mine) {
            self.install_menus(cx);
        }
        // and kept on this Mac once core has said, for the next launch to start from (offline too)
        if self.board.borrow().config_load() == next_board::ListLoad::Loaded && self.keys_kept.as_ref() != Some(&mine) {
            self.panels.store.set_your_keys(&mine);
            self.keys_kept = Some(mine);
        }
        self.today.update(cx, |t, cx| t.reload(cx));
        // Pinned, Machines and Extensions panels read the board again
        for p in self.panels.held.values() {
            match p {
                panels::Panel::Pinned(v) => v.update(cx, |v, cx| v.reload(cx)),
                panels::Panel::Todos(v) => v.update(cx, |v, cx| v.reload(cx)),
                panels::Panel::Machines(v) => v.update(cx, |v, cx| v.reload(cx)),
                panels::Panel::Extensions(v) => v.update(cx, |v, cx| v.reload(cx)),
                panels::Panel::Settings(v) => v.update(cx, |v, cx| v.reload(cx)),
                _ => {}
            }
        }
        self.reload_list_panels(cx);
        self.sides_board_changed(cx);
        self.refresh_rows();
        let open = self.current_thread();
        let open_item = self.open_thread_item().cloned();
        // the middle column keeps your place (VEL-64): scrolled down it, the thread at its top stays there; at its top,
        // it stays at the top, where new threads come in
        let top = self.items_list.logical_scroll_top();
        let place = (top.item_ix > 0 || top.offset_in_item > px(0.))
            .then(|| self.items.get(top.item_ix).and_then(|i| i.thread.clone()).map(|t| (t, top.offset_in_item)))
            .flatten();
        self.items = self.place_items(&self.place.clone());
        self.items_list.reset(self.items.len());
        if let Some((thread, offset_in_item)) = place {
            if let Some(item_ix) = self.items.iter().position(|i| i.thread.as_ref() == Some(&thread)) {
                self.items_list.scroll_to(ListOffset { item_ix, offset_in_item });
            }
        }
        self.item_ix = open.as_ref().and_then(|id| self.items.iter().position(|i| i.thread.as_ref() == Some(id)));
        // Threads: by the thread, as a channel may have several
        if self.place == Place::Threads {
            let root = open_item.as_ref().and_then(|i| i.root.clone());
            self.item_ix = root.and_then(|r| self.items.iter().position(|i| i.root.as_ref() == Some(&r)));
        }
        // a thread Today kept beside its list is picked in it once it's there; else it stays kept
        if self.item_ix.is_some() {
            self.kept = None;
        } else if self.kept.is_none() {
            // the open thread has left the list (read, it's no longer one of Today's or the Inbox's): it stays open beside
            // it, as a place opened on it keeps it (open_place). It closed, and a side thread inside its panel with it
            // (VEL-95; in the Inbox, VEL-183)
            self.kept = open_item;
        }
        // a channel opened before core had said what it is (a link's): it's here now. Not while a kept panel waits for its
        // own thread (VEL-142's `reopen`) on the place it waited from: no thread is open then either, and that place's
        // first one would take its panel (VEL-199). Gone somewhere since, it opens as ever
        let waiting = self.panels.reopen.is_some() && self.panels.reopen_in.as_ref() == Some(&self.place);
        if open.is_none() && !waiting && matches!(self.place, Place::Channel(_)) && !self.items.is_empty() {
            self.open_item(0);
        }
        if let Some(id) = open {
            let before = self.posts.len();
            let n = self.board.borrow().post_count(&id);
            self.posts = (0..n).map(|_| thread::Row::blank()).collect();
            self.post_ix = self.post_ix.filter(|i| *i < self.posts.len());
            self.post_list.reset(self.posts.len());
            self.posts_stale = true;
            if self.posts.len() > before {
                self.post_list.scroll_to(ListOffset { item_ix: self.posts.len() - 1, offset_in_item: px(0.) });
            }
        }
        cx.notify();
    }

    /// A row of the list opened as the window's thread. With no panel showing the window's thread (its last thread panel
    /// closed beside another, or a layout with none came back), it gets one (VEL-144, `show_parked`): every way of
    /// opening a thread comes through here or `open_place`.
    pub fn open_item(&mut self, ix: usize) {
        self.set_item(ix);
        self.show_parked();
    }

    /// `open_item` with no panel made: the window's panels coming back as they were (`back_to_panels`).
    fn set_item(&mut self, ix: usize) {
        let _s = gpui::frame_stats::span("Root::open_item");
        let Some(item) = self.items.get(ix).cloned() else { return };
        self.item_ix = Some(ix);
        self.kept = None;
        let Some(id) = item.thread else { return };
        self.show_posts(&id);
        // opened again before the view took it (a channel's first thread, then the same thread by id, as kept panels
        // come back): the count from before the first open marked it read
        // a thread you follow: its channel, with the thread beside it at its newest (as the frame draws); the channel's own
        // unread posts stay so
        if let Some(root) = item.root {
            self.opened_unread = None;
            self.side_wanted = Some((id, root, None));
            return;
        }
        let unread = match &self.opened_unread {
            Some((t, u, _)) if *t == id => (*u).max(item.unread),
            _ => item.unread,
        };
        self.opened_unread = Some((id.clone(), unread, true));
        if item.unread > 0 || item.mentions > 0 {
            self.board.borrow_mut().read(&id);
            if let Some(i) = self.items.get_mut(ix) {
                i.unread = 0;
                i.mentions = 0;
            }
            self.refresh_rows();
        }
    }

    /// The window's posts are a thread's, at its newest. Root keeps the count only: the posts view reads and draws them.
    fn show_posts(&mut self, thread: &str) {
        let n = self.board.borrow().post_count(thread);
        self.posts = (0..n).map(|_| thread::Row::blank()).collect();
        self.post_ix = None;
        self.posts_stale = true;
        self.post_list.reset(self.posts.len());
        self.post_list.scroll_to(ListOffset { item_ix: self.posts.len().saturating_sub(1), offset_in_item: px(0.) });
    }

    /// The keys moved to a sidebar row: a place opens as they pass, but a channel is only pointed at (as a panel's row is):
    /// opening one reads it, and passing it isn't opening it. ↩ or l opens it.
    fn point_at_row(&mut self) {
        if matches!(self.rows.get(self.cursor), Some(Row::Item { place: Place::Channel(_), .. })) {
            return;
        }
        self.open_row_if_item();
    }

    pub fn open_row(&mut self, ix: usize) {
        match self.rows.get(ix).cloned() {
            Some(Row::Heading { id, .. }) => {
                // a group's fold is core's, on every device of yours (sidebar_menu.rs)
                if let Some(group) = id.strip_prefix("group:") {
                    self.fold_group(group);
                    return;
                }
                if !self.folded.remove(&id) {
                    self.folded.insert(id);
                }
                self.refresh_rows();
            }
            Some(Row::Item { place, .. }) => self.open_place(place),
            _ => {}
        }
    }

    /// A row picked by ↩ or a click: a panel row (Pinned, Machines) opens its panel with the keys; a channel goes in the
    /// empty panel with the focus, as What goes here? says; else as `open_row`.
    pub fn open_row_in(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        match self.rows.get(ix).and_then(Row::panel) {
            Some(which) => self.open_side_panel(which, window, cx),
            None => {
                if matches!(self.rows.get(ix).and_then(Row::place), Some(Place::Channel(_))) {
                    self.fill_picking(window, cx);
                }
                self.open_row(ix);
            }
        }
    }

    /// The Mac app's `sawMachines`: a Machines panel shown or gone marks Machines seen, so its failed runs stop
    /// counting in the sidebar's red. Kept beside the panels.
    pub(crate) fn note_machines_seen(&mut self) -> bool {
        let shown = self.panels.held.values().any(|p| matches!(p, panels::Panel::Machines(_)))
            && self.panels.tiles.leaves().iter().any(|t| matches!(t.content.key().and_then(|k| self.panels.held.get(&k)), Some(panels::Panel::Machines(_))));
        if shown == self.machines_shown {
            return false;
        }
        self.machines_shown = shown;
        self.machines_seen_at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
        self.panels.store.set_seen_at(self.machines_seen_at);
        self.refresh_rows();
        true
    }

    fn open_channel_by_id(&mut self, id: &str) {
        if let Some(ix) = self.rows.iter().position(|r| r.place() == Some(&Place::Channel(id.into()))) {
            self.cursor = ix;
        }
        self.open_place(Place::Channel(id.into()));
    }

    /// Opens a thread wherever it is: its channel, then the thread.
    fn open_thread_by_id(&mut self, thread: &str) {
        self.open_thread_found(thread);
    }

    // ---- Today

    /// To Today's panel if one is open, else one opened beside what's there, with the keys either way (VEL-208, as
    /// `go.workflows`).
    fn go_today(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(ix) = self.rows.iter().position(|r| r.panel() == Some(sidebar::SidePanel::Today)) {
            self.cursor = ix;
        }
        self.open_side_panel(sidebar::SidePanel::Today, window, cx);
    }

    /// As the window opens (VEL-208: it opened on Today's column): the first thread waiting on you, else the sidebar's
    /// first channel, else the Inbox. Kept panels then come back over it (`restore_panels`).
    fn open_first(&mut self) {
        let waiting = self.place_items(&Place::NeedsYou).into_iter().find_map(|i| i.thread);
        let first = waiting.or_else(|| self.rows.iter().find_map(|r| if let Some(Place::Channel(id)) = r.place() { Some(id.clone()) } else { None }));
        match first {
            Some(id) => self.open_channel_by_id(&id),
            None => self.open_place(Place::Inbox),
        }
    }

    /// What Today asks: a link opened (a card's thread beside Today's panel, at its post), or the keys back to the
    /// sidebar.
    fn today_event(&mut self, e: &next_today::TodayEvent, window: &mut Window, cx: &mut Context<Self>) {
        match e {
            next_today::TodayEvent::Left => {
                self.area = Area::Sidebar;
                window.focus(&self.focus);
            }
            next_today::TodayEvent::Open(link) => {
                if let Some(panel) = today_panel(link) {
                    // VEL-156: Needs you's and Asked's rings open their panels, as the Swift app's Today does (`go`:
                    // openList), whose rows open at their posts; Today stays
                    self.open_side_panel(panel, window, cx);
                } else if link.starts_with("messageboard://working") || link.starts_with("messageboard://machines") {
                    self.status = links::not_here(if link.contains("working") { "working" } else { "machine" });
                } else if self.open_link(link, cx) && matches!(links::parse(link), links::Link::Channel { .. } | links::Link::Post(_)) {
                    // VEL-208: a card's thread opens as a link does, at its post, beside Today's panel; the keys go
                    // with it
                    if let Some(tile) = self.panels.active_tile() {
                        self.panels.tiles.focus(tile);
                        self.enter_panel(false, window, cx);
                    }
                }
            }
        }
        cx.notify();
    }

    /// `open_thread_by_id`, saying whether it did: false, the board hasn't it (yet).
    fn open_thread_found(&mut self, thread: &str) -> bool {
        // (a live board asks core for one it hasn't: GetChannel)
        if self.board.borrow().channel(thread).is_none() {
            return false;
        }
        self.open_channel_by_id(thread);
        self.item_ix.is_some()
    }

    // ---- links in posts

    /// A link tapped in a post (`PostEvent::Open`): a web link opens as your "Open web links in" says; the board's own
    /// (a thread, a post, a task, a channel) open here, in Pointman Next. False: it names something the board hasn't
    /// found yet (a post's thread, a project's tasks still loading), so it waits (`pending_link`).
    pub fn open_link(&mut self, link: &str, cx: &mut Context<Self>) -> bool {
        self.open_link_from(link, true, cx)
    }

    /// A post's link, as Copy Link has it: in its channel, or in the thread it's a reply in.
    pub(crate) fn post_link(&self, channel: &str, post: &str) -> String {
        // its own channel, not the one it shows in here (VEL-207: a link copied there named another)
        let b = self.board.borrow();
        let own = b.post_own_channel(post);
        links::post(own.as_deref().unwrap_or(channel), post, b.post_in_thread(post).as_deref())
    }

    /// `tapped`: the person's (a tap, a key, a search result), which may ask core for what the board hasn't got. False:
    /// a waiting link tried again as the board moves (`pending_link`), which asks nothing more (VEL-164: one GetTask a
    /// tap, not one at every change of the board while it waits, a failed one too).
    fn open_link_from(&mut self, link: &str, tapped: bool, cx: &mut Context<Self>) -> bool {
        use links::Link;
        self.pending_link = None;
        self.status.clear();
        match links::parse(link) {
            // MB-1052: a sign-in's go link on this board opens in your browser with OpenSignIn's key, never as it is
            Link::Web(url) if next_board::agents_writes::go_hash(&url, &self.board.borrow().connection().board).is_some() => {
                self.open_sign_in_page(&url, false, cx);
            }
            Link::Web(url) => {
                let pane = self.board.borrow().links_open() == next_board::LinksOpen::Pane;
                match crate::page::panel_link(&url) {
                    // the Mac app's page beside the thread (page_links.rs), as the frame draws (it needs the window)
                    Some(page) if pane && crate::page::panes_on() => self.page_deferred = Some((page, self.link_thread())),
                    _ => {
                        cx.open_url(&url);
                        if pane && !crate::page::panes_on() {
                            self.status = "Opened in your browser: page panels are switched off".into();
                        }
                    }
                }
            }
            Link::Channel { channel, thread: root, post } => {
                if !self.show_thread(&channel, cx) {
                    // VEL-142: a channel whose threads are still coming may have it (a live board lists a channel's
                    // threads once asked): it waits as a post's thread does, up to PENDING_LINK
                    if self.threads_coming() {
                        self.pending_link = Some((link.to_string(), Instant::now()));
                        cx.notify();
                        return false;
                    }
                    // the thread a panel was kept on: in the words of one that never came (VEL-142)
                    self.status = if self.panels.reopen.as_ref().is_some_and(|(_, t)| *t == channel) {
                        NOT_OPENED.into()
                    } else {
                        format!("Couldn't find {} on this board", links::words(link))
                    };
                    return true;
                }
                // a post's thread: beside its channel, at the reply if the link names one (as the frame draws)
                if let Some(root) = root {
                    self.side_wanted = Some((channel, root, post));
                } else if let Some(post) = post
                    && !self.reveal(&channel, &post)
                {
                    return self.not_in_thread(link, &channel, &post, cx);
                }
            }
            Link::Post(post) => {
                let Some(thread) = self.board.borrow().post_channel(&post) else {
                    if self.board.borrow().post_gone(&post) {
                        self.status = gone_post(&post);
                        cx.notify();
                        return true;
                    }
                    self.pending_link = Some((link.to_string(), Instant::now()));
                    self.status = format!("Opening {}…", links::words(link));
                    return false;
                };
                if !self.show_thread(&thread, cx) {
                    self.status = format!("Couldn't find {} on this board", links::words(link));
                    return true;
                }
                if !self.reveal(&thread, &post) {
                    return self.not_in_thread(link, &thread, &post, cx);
                }
            }
            Link::Task(task) => {
                if self.task_place(&task).is_none() {
                    // VEL-164: one no list here holds (made since its project was read, or closed): core is asked
                    // for it once a tap, and the link waits for it as for a project's tasks still coming
                    if tapped {
                        self.board.borrow().want_task(&task);
                    }
                    self.pending_link = Some((link.to_string(), Instant::now()));
                    self.status = format!("Opening {task}…");
                    return false;
                }
                // dd-tasks: its card in a panel beside the thread, as the frame draws (it needs the window), as the Mac
                // app's task refs open (Navigator.open's .item, MB-737)
                self.refs_deferred = Some(refs::Ref { title: task.clone(), target: refs::Target::Task(task) });
            }
            // a machine: the Machines panel, at it, as the frame draws (it needs the window)
            Link::NotHere { kind, id } if kind == "machine" => {
                self.refs_deferred = Some(refs::Ref { title: id.clone(), target: refs::Target::Machine(id) });
            }
            // the extensions manager, at one's page if it names one, as the frame draws (VEL-189)
            Link::Extension(id) => {
                self.refs_deferred = Some(refs::Ref { title: id.clone().unwrap_or_default(), target: refs::Target::Extension(id) });
            }
            Link::File { file, version, seek } => self.open_asset(&file, version, seek, cx),
            // dd-tasks: someone's profile, in a panel beside the thread, as the frame draws (task_panels.rs)
            Link::NotHere { kind, id } if kind == "member" => {
                self.refs_deferred = Some(refs::Ref { title: id.clone(), target: refs::Target::Member(id) });
            }
            // dd-panes-term (VEL-103): a terminal, in its panel with the keys, as the frame draws (it needs the window)
            Link::NotHere { kind, id } if kind == "terminal" => self.terminal_deferred = Some(id),
            // dd-tasks (VEL-104): a run, at the post that started it once core says where (thread_writes.rs)
            Link::NotHere { kind, id } if kind == "run" => return self.open_run(&id, link, cx),
            // dd-tasks (VEL-104): a project's or an epic's board, a workflow, Settings (thread_writes.rs)
            Link::NotHere { kind, id } if thread_writes::OPENS.contains(&kind.as_str()) => self.open_kind(&kind, &id, cx),
            Link::NotHere { kind, .. } => self.status = links::not_here(&kind),
            Link::Unknown(_) => self.status = "Pointman doesn't open that kind of link".into(),
        }
        cx.notify();
        true
    }

    /// VEL-142: a thread link still waiting says so on the status line once it's waited OPENING_SHOWN, unless something
    /// else is being said (a post link's wait says its own words).
    fn say_opening(&mut self, link: &str, since: Instant, cx: &mut Context<Self>) {
        if since.elapsed() >= OPENING_SHOWN && self.status.is_empty() && matches!(links::parse(link), links::Link::Channel { .. }) {
            self.status = OPENING.into();
            cx.notify();
        }
    }

    /// VEL-142: the board may still find a thread no channel here lists: its first load isn't in, or a channel's threads
    /// are still loading.
    fn threads_coming(&self) -> bool {
        let b = self.board.borrow();
        !b.loaded() || b.channels_load() == next_board::ListLoad::Loading
    }

    /// A link's post in the open thread: selected, with the keys in the posts, once they're drawn (the posts view
    /// scrolls to it, its bar on its leading edge). False: the thread's posts as the board has them haven't it.
    fn reveal(&mut self, thread: &str, post: &str) -> bool {
        let Some(ix) = self.board.borrow().posts(thread).iter().position(|p| p.id == post) else { return false };
        self.area = Area::Thread;
        self.post_ix = Some(ix);
        self.post_list.scroll_to_reveal_item(ix);
        self.reveal_post = Some(ix);
        true
    }

    /// A link's thread on screen, the Mac app's way (PostJumps): the thread panel already showing it gets the focus,
    /// with the window's views; the open thread stays as it is; else it opens in the window's thread panel, made beside
    /// the focused one when no panel shows it (VEL-144). False: no channel here has it.
    fn show_thread(&mut self, thread: &str, cx: &mut Context<Self>) -> bool {
        let other = self.panels.tiles.leaves().iter().find_map(|t| {
            let key = t.content.key()?;
            match self.panels.held.get(&key) {
                Some(panels::Panel::Thread(Some(slot))) if slot.thread.as_deref() == Some(thread) => Some((t.id, key)),
                _ => None,
            }
        });
        if self.current_thread().as_deref() == Some(thread) {
            // VEL-144: the window's thread with no panel showing it (its last one closed) gets one
            self.show_parked();
            return true;
        }
        if let Some((tile, key)) = other {
            self.panels.tiles.focus(tile);
            self.activate(&key, cx);
            return true;
        }
        self.open_thread_found(thread)
    }

    /// A link's post that isn't in its thread's posts as the board has them (ThreadView.swift's notHere): gone, which
    /// the status says in the Mac app's words; in another thread, which opens at it; in this one but not its posts (a
    /// side thread's: not in Pointman Next yet); or not known yet (its posts, or where core says it is, still coming),
    /// so it waits as a post's thread does (false).
    fn not_in_thread(&mut self, link: &str, thread: &str, post: &str, cx: &mut Context<Self>) -> bool {
        let (loaded, at, gone) = {
            let b = self.board.borrow();
            (b.post_count(thread) > 0, b.post_channel(post), b.post_gone(post))
        };
        match at {
            _ if gone => self.status = gone_post(post),
            Some(t) if t != thread => return self.open_link(&format!("pm:post:{post}"), cx),
            // in a side thread: it opens inside its thread's panel, at the post (as the frame draws: it needs the window)
            Some(_) if loaded => match self.board.borrow().post_in_thread(post) {
                Some(root) => {
                    self.side_wanted = Some((thread.to_string(), root, Some(post.to_string())));
                    self.status.clear();
                }
                // MB-1125: further up the thread than its pages held: read back to it, the link waiting meanwhile
                None if self.board.borrow().older(thread, Some(post)) => {
                    self.pending_link = Some((link.to_string(), Instant::now()));
                    self.status = format!("Opening post {}…", number(post));
                    cx.notify();
                    return false;
                }
                None => self.status = format!("Post {} is in a channel Next can't find", number(post)),
            },
            _ => {
                self.pending_link = Some((link.to_string(), Instant::now()));
                self.status = format!("Opening post {}…", number(post));
                cx.notify();
                return false;
            }
        }
        cx.notify();
        true
    }

    /// A task by its id or ref: its project's key and its id. A ref names its project (VEL-47 is VEL's), so only
    /// that one's tasks are read.
    fn task_place(&self, task: &str) -> Option<(String, String)> {
        let b = self.board.borrow();
        let key = task.rsplit_once('-').filter(|(k, n)| !k.is_empty() && n.parse::<u32>().is_ok()).map(|(k, _)| k);
        b.projects()
            .iter()
            .filter(|p| key.is_none_or(|k| p.key.eq_ignore_ascii_case(k)))
            .find_map(|p| {
                let t = b.tasks(&p.key).into_iter().find(|t| t.id == task || t.r#ref.eq_ignore_ascii_case(task))?;
                Some((p.key.clone(), t.id))
            })
    }

    pub fn current_thread(&self) -> Option<String> {
        self.open_thread_item().and_then(|i| i.thread.clone())
    }

    /// The window's thread: the open one, or under a screen (Files…) the one its panels come back on.
    pub(crate) fn window_thread(&self) -> Option<String> {
        self.current_thread().or_else(|| self.panels_thread.as_ref().and_then(|i| i.thread.clone()))
    }

    /// The open thread's row: the list's picked one, else the one Today keeps beside its list (`kept`) while its posts
    /// are on screen.
    fn open_thread_item(&self) -> Option<&Item> {
        match self.item_ix {
            Some(i) => self.items.get(i),
            None => self.kept.as_ref().filter(|_| !self.posts.is_empty()),
        }
        .filter(|i| i.thread.is_some())
    }

    /// The pane's share of the open thread's column: where you left its divider, else half.
    pub fn pane_share(&self) -> f32 {
        self.current_thread().map_or(layout::PANE_SHARE, |t| self.layouts.pane(&t))
    }

    /// The divider moved (a drag): the open thread keeps it. Written to the file when the drag is over.
    fn move_divider(&mut self, share: f32, cx: &mut Context<Self>) {
        if let Some(t) = self.current_thread() {
            self.layouts.set_pane(&t, share);
            cx.notify();
        }
    }

    /// The divider's keys from the accessibility tree: a step of the column, kept to the minimums, written at once.
    fn step_divider(&mut self, by: f32, cx: &mut Context<Self>) {
        let share = layout::clamp(self.pane_share() + by, self.divider_room.get().map(|r| r.0), self.divider_room.get().map_or(0., |r| r.1));
        self.move_divider(share, cx);
        self.layouts.save();
    }

    /// The reply box sent a post (it's on the board): shows it at the end of the open thread.
    fn sent(&mut self, p: &next_board::Post, cx: &mut Context<Self>) {
        let channel = p.channel.as_option().map(|c| c.id.clone()).unwrap_or_default();
        // a thread's reply: its thread's views show it, the channel only when it was sent there too
        if let Some(root) = p.in_thread.as_option().map(|r| r.id.clone()) {
            self.side_sent(&channel, &root, cx);
            if !p.also_in_channel {
                return;
            }
        }
        if self.current_thread().as_deref() != Some(channel.as_str()) {
            return;
        }
        self.posts.push(thread::Row::of(p));
        let n = self.posts.len();
        self.post_list.splice(n - 1..n - 1, 1);
        self.post_list.scroll_to_reveal_item(n - 1);
        self.posts_stale = true;
        cx.notify();
    }

    // ---- settings

    /// Takes what changed in the settings file (Settings writes it, or you do by hand).
    pub fn check_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let _s = gpui::frame_stats::span("Root: check_settings (2 s poll)");
        self.keep_workspace_name();
        let seen = Settings::mtime();
        if seen == self.settings_seen {
            return;
        }
        self.settings_seen = seen;
        self.take_settings(Settings::load(), window, cx);
    }

    /// What changed in the settings: the theme, the zoom, the reply box's vim keys (the open box switches, its text
    /// kept). Your keys aren't here: they're core's (the board's `your_keys`).
    pub fn take_settings(&mut self, s: Settings, window: &mut Window, cx: &mut Context<Self>) {
        if s == self.settings {
            return;
        }
        if s.vim != self.settings.vim {
            self.reply.update(cx, |r, cx| r.set_vim(s.vim, cx));
            // the other thread panels' reply boxes too
            for p in self.panels.held.values() {
                if let panels::Panel::Thread(Some(slot)) = p {
                    slot.reply.update(cx, |r, cx| r.set_vim(s.vim, cx));
                }
            }
        }
        if s.theme != self.settings.theme {
            next_theme::install(cx, &s.theme);
            // the windows' own light or dark go with it: this one's, and the Settings window's
            scheme::follow_theme(window, cx);
            if let Some(w) = self.settings_window {
                let _ = w.update(cx, |_, window, cx| scheme::follow_theme(window, cx));
            }
        }
        if s.zoom != self.zoom {
            self.set_zoom(s.zoom, window, false);
        }
        Terminals::set_settings(&s, cx);
        if s.terminal_app != self.settings.terminal_app {
            self.board.borrow_mut().set_terminal_app(&s.terminal_app);
        }
        self.settings = s;
        cx.notify();
    }

    pub fn install_menus(&self, cx: &mut App) {
        let names: Vec<String> = {
            let b = self.board.borrow();
            let chans = b.channels();
            sidebar::channel_order(&self.rows)
                .iter()
                .filter_map(|id| chans.iter().find(|c| &c.id == id).map(next_board::title))
                .collect()
        };
        // dd-calls (VEL-109): the Thread menu's call item says what ⇧⌘H would do (calls.rs)
        crate::menus::install(cx, &self.keys, &names, self.call_toggle_title());
    }

    /// The Settings window (⌘,): one at a time; asking again brings the open one to the front. It reads and writes the
    /// settings file this window's `check_settings` watches, so a change there shows here within two seconds.
    fn open_settings(&mut self, cx: &mut Context<Self>) {
        if let Some(w) = self.settings_window {
            if w.update(cx, |_, window, _| window.activate_window()).is_ok() {
                return;
            }
            self.settings_window = None;
        }
        let board = self.board.clone();
        // SettingsView.swift:66-68: 880 wide, 720 high unless dragged; its title is the page's (`SettingsView` sets it)
        let bounds = Bounds::centered(None, size(px(880.), px(720.)), cx);
        let opened = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions { title: Some("Settings".into()), ..Default::default() }),
                ..Default::default()
            },
            move |window, cx| {
                // its title bar the theme's light or dark, not the Mac's (SettingsView's `.lookScheme()`)
                scheme::follow_theme(window, cx);
                let view = next_settings::view(board, cx);
                next_ui::a11y::attach(window, cx, "Settings");
                next_ui::a11y::add_screen(cx, &view);
                view
            },
        );
        match opened {
            Ok(w) => {
                // a second frame is what sends the accessibility tree (`a11y::request` waits for the next one)
                let _ = w.update(cx, |_, window, cx| {
                    window.activate_window();
                    cx.notify();
                });
                self.settings_window = Some(w.into());
            }
            Err(e) => self.status = format!("Settings: {e}"),
        }
    }

    /// Settings on `page` (the sidebar's avatar asks for the Account): the open window comes to the front on it, else
    /// one opens there. A sheet or question up in the open one stays (`SettingsView::open_page`).
    pub fn show_settings(&mut self, page: next_settings::pages::Page, cx: &mut Context<Self>) {
        if let Some(w) = self.settings_window.and_then(|w| w.downcast::<next_settings::SettingsView>()) {
            let shown = w.update(cx, |v, window, cx| {
                v.open_page(page, cx);
                window.activate_window();
            });
            if shown.is_ok() {
                return;
            }
            self.settings_window = None;
        }
        next_settings::open_on(page, cx);
        self.open_settings(cx);
    }

    fn set_zoom(&mut self, z: f32, window: &mut Window, save: bool) {
        self.zoom = zoom::snap(z);
        zoom::apply(window, self.zoom);
        self.applied_zoom.set(self.zoom);
        if save {
            Settings::save_field("zoom", &format!("{}", self.zoom));
            self.settings.zoom = self.zoom;
            self.settings_seen = Settings::mtime();
        }
    }

    // ---- dd-panes (VEL-103): a screen pane's Control

    /// The panes whose screen pane has the keys now, if one does (its Mac takes every key then).
    fn controlling_panes(&self, window: &Window, cx: &App) -> Option<Entity<next_panes::PanesView>> {
        match self.panels.focused_panel() {
            Some(panels::Panel::Pane(v, _)) if v.read(cx).controlling(window, cx) => Some(v.clone()),
            _ => None,
        }
    }

    /// Control the Screen: the focused panel's screen pane asks for its Mac, or gives it back. False: there's none.
    fn toggle_screen_control(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(panels::Panel::Pane(v, _)) = self.panels.focused_panel() else { return false };
        let v = v.clone();
        v.update(cx, |v, cx| v.toggle_control(window, cx))
    }

    // ---- keys

    /// A key pressed anywhere in the window, before anything else sees it. The same rules as the Swift key monitor
    /// (PanelKeys.swift): what you type goes on unasked, a sequence waits for its next key, a place's keys (sidebar.*,
    /// list.*, post.*) are taken only while that place has the keys, never while you type. True: it was ours.
    pub fn on_key(&mut self, ks: &Keystroke, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.last_key = Instant::now();
        // EXT-197: Sign in yourself's Save (⌘S), from the page beside the form too, whoever has the keys
        if self.signing.is_some() && Stroke::from_gpui(ks).is_some_and(|s| self.keys.keys("form.save_sign_in").iter().any(|t| t.single() == Some(&s))) {
            return self.save_sign_in(cx);
        }
        // and Esc puts the pane away and brings the form back as it was
        if self.signing.as_ref().is_some_and(|g| g.opened) && ks.key == "escape" && ks.modifiers.number_of_modifiers() == 0 {
            self.cancel_sign_in(window, cx);
            return true;
        }
        // dd-panes (VEL-103): a screen pane's Mac has the keys: every key is the Mac's, as Swift's PanelKeys hands them to
        // its surface first; the Control key (⌃⌘R) gives them back (Esc twice is the surface's own)
        if let Some(v) = self.controlling_panes(window, cx) {
            let back = Stroke::from_gpui(ks).is_some_and(|s| self.keys.keys("screen.control").iter().any(|t| t.single() == Some(&s)));
            v.update(cx, |v, cx| {
                if back {
                    v.toggle_control(window, cx);
                } else {
                    v.remote_key(ks, window, cx);
                }
            });
            return true;
        }
        // the updates prompt is over the window: ↩ and Esc are its (⌘ keys go on)
        if self.updater.prompting && self.update_key(ks, cx) {
            return true;
        }
        // Esc while a panel is dragged by its bar: the drag ends, nothing moved
        if ks.key == "escape" && cx.has_active_drag() && self.cancel_panel_drag(window, cx) {
            return true;
        }
        // Esc while the thread's More menu is open: it closes
        if ks.key == "escape" && ks.modifiers.number_of_modifiers() == 0 && std::mem::take(&mut self.thread_menu) {
            cx.notify();
            return true;
        }
        // Esc while a post's menu is open: it closes (post_menu.rs)
        if self.post_menu_key(ks, cx) {
            return true;
        }
        // a row's menu is open: ↑↓ ↩ → Esc are its, and what's typed is Move to's (thread_writes.rs, sidebar_menu.rs)
        if self.row_menu_key(ks, window, cx) {
            return true;
        }
        // r waiting for its number: 1 to 6 react, Esc lets go (post_keys.rs)
        if self.react_key(ks, cx) {
            return true;
        }
        // dd-calls (VEL-109): Start a Call…'s picker is up: its keys first, ⌘ keys go on (calls.rs)
        if self.call_start.is_some() && self.call_start_key(ks, cx) {
            return true;
        }
        // Esc while a layout's menu is open (a right-click on its button): the menu closes
        if ks.key == "escape" && ks.modifiers.number_of_modifiers() == 0 && self.panels.layout_menu.take().is_some() {
            cx.notify();
            return true;
        }
        // Keyboard Shortcuts' sheet is over the window: Esc and ↩ are its (⌘ keys go on)
        if self.keymap && self.keymap_key(ks, window, cx) {
            return true;
        }
        // a New sheet is over the window: every key is its or its field's
        if let Some(done) = self.sheet_key(ks, window, cx) {
            return done;
        }
        // dd-tasks (VEL-115): a sheet over the screen (Projects' settings, a picker): every key goes on to it, none is
        // the window's (no ⌥⌘1 or ↓ to the sidebar behind it)
        if self.sheet_over_screen(cx) {
            return false;
        }
        // Open a Reference…'s picker is over the window: its keys first (⌘ keys go on)
        if self.refs.is_some() && self.references_key(ks, window, cx) {
            return true;
        }
        // Save Layout's name field has the keys: what's typed, ↩ and Esc are its own (⌘ keys go on)
        if let Some(f) = &self.panels.naming
            && f.focus_handle(cx).is_focused(window)
            && !ks.modifiers.platform
        {
            return false;
        }
        // Today has the keys: its own go to it (what's typed in its fields, Space ↩ ↑↓ ←, ⌘⌫ and ⌥⌘↑↓ on a todo, its
        // history's arrows and Esc); other ⌘ keys go on to the window's
        if self.today_shown() && self.today.read(cx).has_keys(window, cx) && next_today::owns(ks, self.today.read(cx), window, cx) {
            return false;
        }
        // MB-1252: and the Todos panel's, the same
        if let Some(panels::Panel::Todos(v)) = self.panels.focused_panel()
            && v.read(cx).has_keys(window, cx)
            && next_today::owns(ks, v.read(cx), window, cx)
        {
            return false;
        }
        // VEL-103: an extension's pane has the keys on a checklist's row: ⌘⌫ and ⌥⌘↑↓ are its own (Swift's PaneChecklist),
        // not the window's (⌥⌘↑ selects a post)
        if let Some(panels::Panel::Pane(v, _)) = self.panels.focused_panel()
            && v.focus_handle(cx).contains_focused(window, cx)
            && v.read(cx).takes_key(ks)
        {
            return false;
        }
        // VEL-181: an agent's form has the keys: Tab, ⇧Tab, Return, ⌘↩ and Esc are its own (form_panel.rs)
        if let Some(done) = self.form_key(ks, window, cx) {
            return done;
        }
        // the search field, or its results in the middle column, have the keys (search.rs)
        if let Some(done) = self.search_key(ks, window, cx) {
            return done;
        }
        let Some(stroke) = Stroke::from_gpui(ks) else { return false };
        let now = Instant::now();
        // VEL-148: a text field has the keys (any of them: the thread's reply box, a side thread's, another thread panel's,
        // a form's): what's typed is its, never a one-key shortcut, whichever panel or side thread has the keys
        if typed_in_field(&stroke, self.keys.waiting("window", now), window) {
            return false;
        }
        // the focused panel's instructions (FLOW-4): Esc puts them away, ⌘↩ is Done, while that panel has the keys
        if let Some(done) = self.instructions_key(&stroke, window, cx) {
            return done;
        }
        // a side thread has the keys: what's typed is its reply box's, its posts take the posts' keys
        if let Some(done) = self.side_key(ks, &stroke, window, cx) {
            return done;
        }
        // a terminal has the keys: it keeps every key without ⌘ (ctrl+w, ctrl+c are the shell's), as keys.toml says;
        // ⌘ keys and the keys you set yourself still act
        if Terminals::focused(window, cx) {
            let waiting = self.keys.waiting("window", now);
            return match self.keys.feed(&stroke, "window", self.panels.count() > 1, true, now) {
                Outcome::Pass => false,
                Outcome::Hold => {
                    self.status = self.keys.pending.as_ref().map(|p| p.steps.iter().map(Stroke::symbol).collect::<Vec<_>>().join(" ")).unwrap_or_default();
                    cx.notify();
                    true
                }
                Outcome::Act(id) => {
                    self.status.clear();
                    let done = self.run(&id, window, cx);
                    cx.notify();
                    done || waiting
                }
            };
        }
        let typing = self.reply.focus_handle(cx).is_focused(window);
        let place = match self.area {
            Area::Sidebar => "sidebar",
            Area::List => "list",
            Area::Thread => "post",
        };
        // a trace or telemetry view has its own keys once you're past the sidebar: only the window's are ours
        if self.shows_view() && self.area != Area::Sidebar && !stroke.is_command() && !stroke.is_function() && !self.keys.waiting("window", now) {
            return false;
        }
        let in_panel = self.area == Area::Thread && !self.shows_view() && !self.keys.waiting("window", now);
        // an empty panel's picker has the keys: its own first (numbers, arrows, ↩, Esc, what's typed), then the window's
        if in_panel
            && !typing
            && self.panels.picking()
            && let Some(done) = self.picker_key(&stroke, ks, window, cx)
        {
            return done;
        }
        // a panel's screen (a project, the workflows, the traces) has its own keys: only the window's are ours
        if in_panel && self.panels.focused_view(cx).is_some() && !stroke.is_command() && !stroke.is_function() {
            return false;
        }
        // the keys that only act with several panels (keys.toml's `several`)
        // (a side thread inside the one panel counts: ⌘W closes it while it has the keys, as keys.toml says)
        let several = self.panels.count() > 1
            || (!self.shows_view() && self.panels.focused_key().is_some_and(|k| self.panels.inside.contains_key(&k)));
        // dd-tasks (VEL-104): an Inbox or Needs you panel with the keys takes the lists' keys (thread_writes.rs)
        if in_panel && !typing && let Some(done) = self.list_panel_key(&stroke, several, now, window, cx) {
            cx.notify();
            return done;
        }
        let waiting_place = self.keys.waiting(place, now) && !typing;
        let waiting_window = self.keys.waiting("window", now);
        let waiting = waiting_place || waiting_window;
        let scope = if waiting_window {
            "window"
        } else if waiting_place {
            place
        } else if (stroke.is_command() || stroke.is_function()) && (typing || !self.keys.place_starts(place, &stroke)) {
            "window"
        } else if typing {
            return false; // what you type goes on
        } else {
            place
        };
        // dd-tasks (VEL-104): ⌘↩ and ⌘⌫ on a thread list's selected row are Needs you's (keys.toml's needs.*)
        if place == "list" && !waiting && !typing && !self.shows_view() && let Some(done) = self.needs_key(&stroke, several, now, window, cx) {
            cx.notify();
            return done;
        }
        // the keys a selected post takes before keys.toml's: ↩ and Esc on a ringed item (the Mac's postKey), a decision's,
        // a secret chip's V and C (dd-chips, VEL-102), a permission card's A and N (the Mac's cardKey) (post_keyed.rs)
        if scope == "post" && !waiting && self.post_first_key(ks, window, cx) {
            cx.notify();
            return true;
        }
        match self.keys.feed(&stroke, scope, several, false, now) {
            // Return in the sidebar (the Mac app's sidebarKey): a heading folds or unfolds, else as sidebar.open (a panel
            // row's panel, a place's list)
            Outcome::Pass if scope == "sidebar" && ks.key == "enter" && ks.modifiers.number_of_modifiers() == 0 => {
                let done = if matches!(self.rows.get(self.cursor), Some(Row::Heading { .. })) {
                    self.open_row(self.cursor);
                    true
                } else {
                    self.run("sidebar.open", window, cx)
                };
                cx.notify();
                done
            }
            Outcome::Pass => false,
            Outcome::Hold => {
                self.status = self.keys.pending.as_ref().map(|p| p.steps.iter().map(Stroke::symbol).collect::<Vec<_>>().join(" ")).unwrap_or_default();
                cx.notify();
                true
            }
            Outcome::Act(id) => {
                self.status.clear();
                let done = self.run(&id, window, cx);
                cx.notify();
                done || waiting
            }
        }
    }

    /// Does an action of keys.toml's: from its key, or from its menu item. False: nothing here to do (or not built
    /// yet, which the status line says).
    pub fn run(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        // no workspace yet: only the zoom is anything to change (a menu's items and ⌘ keys come here)
        if self.welcome && !matches!(id, "view.zoom_in" | "view.zoom_out" | "view.actual_size") {
            return true;
        }
        // a side thread inside the focused panel: across its halves, ⌘W, ⇧⌘O
        if let Some(done) = self.side_run(id, window, cx) {
            return done;
        }
        // a page panel with the keys while its page hasn't them (it couldn't open, it waits, nothing has come yet): ⌘R
        // is its page's Reload, not the board's, as it is once the page has the keys (next-panes' key_goes)
        if id == "view.refresh"
            && let Some(panels::Panel::Page(v)) = self.panels.focused_panel()
            && v.focus_handle(cx).contains_focused(window, cx)
        {
            let v = v.clone();
            v.update(cx, |v, cx| {
                v.reload();
                cx.notify();
            });
            return true;
        }
        // with Files' image, PDF or video open and the screen holding the keys, the zoom keys are its own (MediaZoom.swift)
        if matches!(id, "view.zoom_in" | "view.zoom_out" | "view.actual_size")
            && self.place == Place::Files
            && let Some(f) = self.files.clone()
            && f.read(cx).focus_handle(cx).contains_focused(window, cx)
            && f.update(cx, |f, cx| f.run(id, cx))
        {
            return true;
        }
        // and a file panel's, with the keys, as Swift's focused panel's viewer has them (ZoomsWithKeys); before VEL-165
        // they zoomed the whole app over it
        if matches!(id, "view.zoom_in" | "view.zoom_out" | "view.actual_size")
            && let Some(panels::Panel::Card(panels::task_panels::Card::File(f, _))) = self.panels.focused_panel()
            && f.focus_handle(cx).contains_focused(window, cx)
        {
            let f = f.clone();
            if f.update(cx, |f, cx| f.run(id, cx)) {
                return true;
            }
        }
        // Files' Share to a Thread…, Delete from Board… and More's (Jump To's actions, a menu's): the open file's
        if next_files::page_action(id) {
            match self.files.clone().filter(|_| self.place == Place::Files) {
                // no file open: the screen's status says so
                Some(f) => {
                    f.update(cx, |f, cx| f.run(id, cx));
                    return true;
                }
                None => {
                    self.status = "Open a file in Files first".into();
                    return true;
                }
            }
        }
        let channels = sidebar::channel_order(&self.rows);
        let cur_channel = match &self.place {
            Place::Channel(c) => channels.iter().position(|x| x == c),
            _ => None,
        };
        // with a terminal focused, zoom is its text's (keys.toml), and the keys move to where they're going
        if Terminals::focused(window, cx) {
            if let Some(done) = Terminals::run_focused(id, window, cx) {
                return done;
            }
            if matches!(id, "focus.sidebar" | "list.to_sidebar" | "focus.threads" | "post.to_list" | "thread.select_post" | "go.inbox") {
                window.focus(&self.focus);
            }
        }
        // VEL-177: keys.toml's post.*, on the posts with the keys, the thread's or a side thread's (post_keyed.rs)
        if let Some(done) = self.run_post(id, window, cx) {
            return done;
        }
        match id {
            // the focused panel's instructions (FLOW-4): Done, or put away on this Mac
            "instructions.done" => self.instructions_done(self.panels.tiles.focused, cx),
            "instructions.hide" => self.instructions_hide(self.panels.tiles.focused, cx),
            "view.zoom_in" => zoom::step(1, self.zoom).map(|z| self.set_zoom(z, window, true)).is_some(),
            "view.zoom_out" => zoom::step(-1, self.zoom).map(|z| self.set_zoom(z, window, true)).is_some(),
            "view.actual_size" => {
                self.set_zoom(1.0, window, true);
                true
            }
            "settings.open" => {
                self.open_settings(cx);
                true
            }
            // New Todo (⌃⌘N) and Todo History (⇧⌘Y): to Today, then its add field or its history
            "today.add_todo" | "today.history" => {
                // MB-1252: in the Todos panel, there
                let today = match self.panels.focused_panel() {
                    Some(panels::Panel::Todos(v)) => v.clone(),
                    _ => {
                        self.go_today(window, cx);
                        self.today.clone()
                    }
                };
                today.update(cx, |t, cx| t.run(id, window, cx));
                true
            }
            "view.next_trace_view" => self.next_trace_view(window, cx),
            "view.sidebar" => {
                self.sidebar_shown = !self.sidebar_shown;
                if !self.sidebar_shown && self.area == Area::Sidebar {
                    self.area = self.beside_sidebar();
                }
                true
            }
            "view.refresh" | "view.force_reload" => {
                self.board.borrow_mut().refresh();
                self.today.update(cx, |t, cx| t.reload(cx));
                self.refresh_rows();
                let p = self.place.clone();
                self.set_place(p, false);
                self.show_parked();
                true
            }
            "go.inbox" => {
                self.cursor = 1;
                self.open_place(Place::Inbox);
                true
            }
            // ⇧⌘X: the extensions manager in a panel, the one open if there is one, whether or not the sidebar shows its row
            "go.extensions" => {
                self.open_side_panel(sidebar::SidePanel::Extensions, window, cx);
                // typing into its search (keys.toml)
                if let Some(panels::Panel::Extensions(v)) = self.panels.focused_panel() {
                    let v = v.clone();
                    v.update(cx, |v, cx| v.search(window, cx));
                }
                true
            }
            // ⇧⌘E: to the Workflows panel if one is open, else one opened beside what's there, with the keys either way
            "go.workflows" => {
                if let Some(ix) = self.rows.iter().position(|r| r.panel() == Some(sidebar::SidePanel::Workflows)) {
                    self.cursor = ix;
                }
                self.open_side_panel(sidebar::SidePanel::Workflows, window, cx);
                true
            }
            // ⇧⌘K: to the Todos panel if one is open, else one opened beside what's there, with the keys either way
            "go.todos" => {
                self.open_side_panel(sidebar::SidePanel::Todos, window, cx);
                true
            }
            "go.next_channel" | "go.previous_channel" => {
                let by: i32 = if id == "go.next_channel" { 1 } else { -1 };
                let n = channels.len() as i32;
                if n == 0 {
                    return false;
                }
                let next = match cur_channel {
                    Some(i) => (i as i32 + by).rem_euclid(n) as usize,
                    None => 0,
                };
                self.open_channel_by_id(&channels[next]);
                true
            }
            "go.next_thread" | "list.next" | "go.previous_thread" | "list.previous" => {
                let by: i32 = if id.contains("next") { 1 } else { -1 };
                self.move_item(by)
            }
            "list.first" | "list.last" => {
                let ix = if id == "list.first" { 0 } else { self.items.len().saturating_sub(1) };
                self.items.get(ix).is_some() && {
                    self.open_item(ix);
                    self.items_list.scroll_to_reveal_item(ix);
                    true
                }
            }
            "go.next_unread" | "go.previous_unread" => {
                let by: i32 = if id == "go.next_unread" { 1 } else { -1 };
                let from = self.item_ix.map_or(-1, |i| i as i32);
                let n = self.items.len() as i32;
                (1..=n).map(|k| (from + by * k).rem_euclid(n.max(1)) as usize).find(|i| self.items.get(*i).is_some_and(|t| t.unread > 0)).map(|i| {
                    self.open_item(i);
                    self.items_list.scroll_to_reveal_item(i);
                }).is_some()
            }
            "focus.sidebar" | "list.to_sidebar" => {
                self.sidebar_shown = true;
                self.area = Area::Sidebar;
                window.focus(&self.focus); // a panel's view may have them (VEL-208: Today's)
                true
            }
            "focus.threads" => {
                self.area = self.beside_sidebar();
                true
            }
            "thread.reply" | "list.reply" => {
                self.ring_off(cx);
                self.area = Area::Thread;
                self.reply.update(cx, |r, cx| r.focus(cx));
                true
            }
            // ⌥⌘S: the open thread's status lines opened from their pill, or folded back into it; with one line or
            // none, the status line says there's nothing to fold (the Mac's StatusPills, MB-629)
            "thread.status" => {
                let Some(t) = self.current_thread() else { return false };
                // VEL-145: its runs beside its lines, as the rows above the reply box are
                let set = {
                    let b = self.board.borrow();
                    next_posts::status::Set::new(b.status(&t), b.thread_runs(&t))
                };
                if !next_posts::status::toggle_pill(cx, &t, &set) {
                    self.status = next_posts::status::nothing_to_fold(&set).into();
                }
                true
            }
            "thread.jump_latest" => {
                self.post_list.scroll_to(ListOffset { item_ix: self.posts.len().saturating_sub(1), offset_in_item: px(0.) });
                // the posts as drawn: the view's own list
                if let Some(v) = self.posts_view.clone() {
                    v.update(cx, |v, cx| v.jump_to_latest(cx));
                }
                true
            }
            // Mark All Read (ThreadListView.swift:102, the list's toolbar): every thread in the list with something new;
            // false with nothing to mark
            "list.mark_all_read" => {
                let unread: Vec<String> = self.items.iter().filter(|i| i.unread > 0).filter_map(|i| i.thread.clone()).collect();
                for t in &unread {
                    self.board.borrow_mut().read(t);
                }
                if !unread.is_empty() {
                    self.refresh_rows();
                }
                !unread.is_empty()
            }
            "thread.mark_channel_read" | "list.mark_read" => {
                if let Some(t) = self.current_thread() {
                    self.board.borrow_mut().read(&t);
                    self.refresh_rows();
                    true
                } else {
                    false
                }
            }
            "sidebar.next" | "sidebar.previous" => {
                self.cursor = sidebar::step(&self.rows, self.cursor, if id == "sidebar.next" { 1 } else { -1 });
                self.point_at_row();
                true
            }
            "sidebar.first" | "sidebar.last" => {
                self.cursor = if id == "sidebar.first" { sidebar::first(&self.rows) } else { sidebar::last(&self.rows) };
                self.point_at_row();
                true
            }
            "sidebar.open" if matches!(self.rows.get(self.cursor), Some(Row::Panel { .. })) => {
                self.open_row_in(self.cursor, window, cx);
                true
            }
            "sidebar.open" => {
                self.open_row_in(self.cursor, window, cx);
                self.area = self.beside_sidebar();
                // opening a trace or telemetry row hands it the keyboard on the next draw
                self.focus_view = self.shows_view();
                true
            }
            "sidebar.fold" => {
                if matches!(self.rows.get(self.cursor), Some(Row::Heading { .. })) {
                    self.open_row(self.cursor);
                    true
                } else {
                    false
                }
            }
            "thread.edit_last" => self.run_post_write(id, window, cx),
            "thread.side_root" => self.go_side_root(window, cx),
            p if p.starts_with("panels.") => self.run_panels(p, window, cx),
            "view.full_screen" => {
                window.toggle_fullscreen();
                true
            }
            "view.terminal" => self.show_terminal(window, cx),
            // dd-panes (VEL-103): the focused screen pane asks for its Mac's pointer and keys, or gives them back
            "screen.control" => self.toggle_screen_control(window, cx),
            "task.references" => self.open_references(window, cx),
            "go.jump" => self.open_jump(window, cx),
            // the open channel's link (RefLink.channel: pointman://channel/40), as the Mac app's Copy Link
            "thread.copy_link" => match self.current_thread() {
                Some(t) => {
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(links::channel(&t, None, None)));
                    self.status = "Copied the channel's link".into();
                    true
                }
                None => false,
            },
            // ⌘F, and / in the sidebar, the list or the posts: the ⌘K bar, as ⌘K (search.rs)
            "go.search" | "sidebar.search" | "list.search" => {
                self.search_focus(window, cx);
                true
            }
            "new.thread" | "new.channel" | "new.dm" => self.open_sheet(sheets::Kind::of(id).expect("a new.* action"), window, cx),
            "app.check_updates" => self.check_updates(window, cx),
            "view.shortcuts" | "list.shortcuts" => self.open_keymap(window),
            // dd-panes-term (VEL-103): ⌃⌘A's picker over the shell, the thread's agents first; Take Back, from the
            // terminal with the keys, else the focused terminal panel's
            "terminal.let_agent" => {
                let panel = self.menu_terminal_panel(window, cx);
                self.let_agent(None, panel, window, cx)
            }
            "terminal.take_back" => {
                let panel = self.menu_terminal_panel(window, cx);
                self.take_back_terminal(panel, window, cx)
            }
            t if t.starts_with("terminal.") => {
                let (on, other) = (self.place == Place::Terminals, self.shows_view() && self.place != Place::Terminals);
                self.terminals.run(t, on, other, window, cx)
            }
            // the list's l and → (Into Its Posts) are the thread's Select Post: its newest post
            "thread.select_post" | "list.select_post" => {
                self.area = Area::Thread;
                self.post_ix = self.posts.len().checked_sub(1);
                if let Some(i) = self.post_ix {
                    self.post_list.scroll_to_reveal_item(i);
                    self.select_in_view(i, cx);
                }
                self.post_ix.is_some()
            }
            // dd-calls (VEL-109): ⇧⌘H and ⌥⌘3 (calls.rs)
            c if calls::RUNS.contains(&c) => self.run_call(c, window, cx),
            // Rename…, Archive, Stop Auto-Sync, Stop the Agent, ⌘↩ ⌘⌫ on the open thread (thread_writes.rs)
            t if thread_writes::RUNS.contains(&t) => self.run_thread_write(t, window, cx),
            t if sidebar_menu::RUNS.contains(&t) => self.run_sidebar(t, window, cx),
            other => {
                let name = self.keys.action(other).map(|a| a.name.clone()).unwrap_or_else(|| other.to_string());
                self.status = format!("{name}: not built yet");
                false
            }
        }
    }

    fn open_row_if_item(&mut self) {
        if matches!(self.rows.get(self.cursor), Some(Row::Item { .. })) {
            self.open_row(self.cursor);
        }
    }

    fn move_item(&mut self, by: i32) -> bool {
        if self.items.is_empty() {
            return false;
        }
        let n = self.items.len() as i32;
        let ix = match self.item_ix {
            Some(i) => (i as i32 + by).clamp(0, n - 1) as usize,
            None => 0,
        };
        self.open_item(ix);
        self.items_list.scroll_to_reveal_item(ix);
        true
    }

    /// dd-panes-term (VEL-103): Let an Agent into the Terminal… (⌃⌘A; `only` from a terminal panel's Let an Agent Read…
    /// or Type…): its picker over the shell, offering the open thread's agents first (terminals::hand_over_agents). The
    /// status says why not.
    pub(crate) fn let_agent(
        &mut self,
        only: Option<next_board::DriverMode>,
        panel: Option<Entity<crate::terminals::TerminalPanel>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let agents = {
            let b = self.board.borrow();
            let posts = self.current_thread().map(|t| b.posts(&t)).unwrap_or_default();
            crate::terminals::hand_over_agents(&b.members(), &posts)
        };
        let (on, other) = (self.place == Place::Terminals, self.shows_view() && self.place != Place::Terminals);
        match self.terminals.let_agent(agents, only, panel.as_ref(), on, other, window, cx) {
            Ok(()) => {
                self.status.clear();
                true
            }
            Err(why) => {
                self.status = why;
                cx.notify();
                false
            }
        }
    }

    /// Take Back the Terminal, from `panel`'s shell, else the terminal with the keys, else the one on screen.
    pub(crate) fn take_back_terminal(&mut self, panel: Option<Entity<crate::terminals::TerminalPanel>>, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let (on, other) = (self.place == Place::Terminals, self.shows_view() && self.place != Place::Terminals);
        match self.terminals.take_back(panel.as_ref(), on, other, window, cx) {
            Ok(()) => true,
            Err(why) => {
                self.status = why;
                cx.notify();
                false
            }
        }
    }

    /// The terminal panel an action from the menu bar or a key is for: the focused panel, if it's a terminal panel and
    /// no terminal has the keys (one that has them is the one meant).
    fn menu_terminal_panel(&self, window: &Window, cx: &gpui::App) -> Option<Entity<crate::terminals::TerminalPanel>> {
        if Terminals::focused(window, cx) {
            return None;
        }
        match self.panels.focused_panel() {
            Some(panels::Panel::Terminal(v, _)) => Some(v.clone()),
            _ => None,
        }
    }

    /// Show Terminal (⌃`): a terminal takes the keys (terminals.rs says which).
    fn show_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let authors = {
            let b = self.board.borrow();
            self.current_thread().map(|id| b.posts(&id).iter().filter_map(|p| p.author.as_option().map(|a| a.name.clone())).collect()).unwrap_or_default()
        };
        let here = Here {
            board: &self.board,
            window: self.window_id,
            on_screen: self.place == Place::Terminals,
            other_view: self.shows_view() && self.place != Place::Terminals,
            authors,
            in_panels: self.panel_terminals(cx).0,
        };
        if !Terminals::focused(window, cx) {
            self.panels.typing_before_terminal = self.reply.focus_handle(cx).is_focused(window);
        }
        match self.terminals.show(here, window, cx) {
            Ok(Shown::Keys) => {
                if !self.shows_view() {
                    self.area = Area::Thread;
                }
                true
            }
            Ok(Shown::InPanel(id)) => {
                // its terminal panel takes the keys
                let tile = self.panels.tiles.leaves().iter().find(|t| match t.content.key().and_then(|k| self.panels.held.get(&k)) {
                    Some(panels::Panel::Terminal(v, _)) => crate::terminals::panel_shows(v, cx).as_deref() == Some(id.as_str()),
                    _ => false,
                }).map(|t| t.id);
                if let Some(tile) = tile {
                    self.panels.tiles.focus(tile);
                    self.enter_panel(false, window, cx);
                }
                true
            }
            Err(why) => {
                self.status = why;
                false
            }
        }
    }

    // ---- drawing

    /// A row that goes somewhere (a place, or a panel): its icon in an 18 pt column, its title, and its count
    /// (MainWindow.swift's `Label` rows and SidebarChannelRow: a channel is semibold and primary while it has something
    /// new, else quiet). `lead`: its icon column in from its picked row's edge, a `Label`'s or a channel's (Shell).
    #[allow(clippy::too_many_arguments)]
    fn side_item(base: gpui::Stateful<gpui::Div>, p: &next_theme::Palette, title: &str, badge: Option<AnyElement>, icon: AnyElement, lead: f32, indent: u8, new: Option<bool>) -> AnyElement {
        let color = if new == Some(false) { p.dim } else { p.text };
        base.pl(pt(lead + Shell::GROUP_INDENT * indent as f32))
            .child(div().flex_none().w(pt(Shell::SIDEBAR_ICON)).flex().items_center().justify_center().child(icon))
            .child(div().flex_1().min_w_0().truncate().text_color(color).child(title.to_string()))
            .children(badge)
            .into_any_element()
    }

    /// A sidebar row's count: red "@N" for mentions of you, else red for what waits on you, else the accent for what's new.
    fn side_badge(p: &next_theme::Palette, n: u32, tone: Tone, mentions: u32) -> gpui::Div {
        let text = if mentions > 0 { format!("@{mentions}") } else { format!("{n}") };
        Self::count_badge(p, text, tone == Tone::NeedsYou || mentions > 0)
    }

    /// A row's mark in its 18 pt column: a project's key in its tile (ProjectBoard.swift ProjectKey), a DM's avatar
    /// (AvatarFace: their picture, else the highlight's circle with their initials in the sky's colour), else its SF
    /// Symbol, a channel's quiet (`.secondary`), the rest in the text's colour as a sidebar Label's.
    fn side_mark(p: &next_theme::Palette, icon: &str, title: &str, project: bool, face: Option<&(Option<std::path::PathBuf>, bool)>) -> AnyElement {
        let size = Shell::SIDEBAR_ICON;
        if project {
            // its hue from its key, so it's the same everywhere (ProjectKey.tint: HSB 0.55, 0.75, as HSL here)
            let hue = (icon.chars().fold(0u32, |h, c| (h.wrapping_mul(31).wrapping_add(c as u32)) & 0xFFFF) % 360) as f32 / 360.;
            let tint: gpui::Rgba = gpui::hsla(hue, 0.452, 0.544, 1.).into();
            let scale = if icon.chars().count() > 2 { 0.28 } else { 0.34 };
            return div()
                .size(pt(size))
                .flex()
                .items_center()
                .justify_center()
                .rounded(pt(size * 0.26))
                .bg(alpha(tint, Fill::CHIP))
                .text_color(tint)
                .font_family(next_theme::tokens::SANS)
                .text_size(pt(size * scale))
                .font_weight(gpui::FontWeight::BOLD)
                .whitespace_nowrap()
                .overflow_hidden()
                .child(icon.to_string())
                .into_any_element();
        }
        if icon == "@" {
            let (picture, agent) = face.cloned().unwrap_or_default();
            return next_posts::post::face_with(title, title, agent, picture, size, p).into_any_element();
        }
        let color = if icon == sidebar::CHANNEL_ICON { p.dim } else { p.text };
        next_theme::icon(icon.to_string()).size(TypeStyle::Body.size()).color(color).into_any_element()
    }

    /// The one count badge: the Extensions pane's tag, in the accent, or the alert for what's yours to see to.
    fn count_badge(p: &next_theme::Palette, text: String, alert: bool) -> gpui::Div {
        next_ui::tag(text, Some(if alert { p.alert } else { p.accent }), p)
    }

    /// A sidebar row's mark: Some(true) where the keys are while the sidebar has them, Some(false) on the open place's
    /// row otherwise. dd-tasks (VEL-115): two marks when they're apart (a panel row pointed at, a place opened by ⌘K or
    /// a link): the open place keeps its tint beside the keys' row, as its accessibility node stays Selected.
    pub(crate) fn side_picked(&self, i: usize) -> Option<bool> {
        let keys = self.keys_edge() == Some(Area::Sidebar);
        if keys && i == self.cursor {
            Some(true)
        } else {
            (self.rows.get(i)?.place() == Some(&self.place)).then_some(false)
        }
    }

    fn sidebar_row(&self, i: usize, key: bool, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx).clone();
        let row = &self.rows[i];
        // the picked row (PaneBackdrop.swift PickedRowBackground): in the accent where the keys are while the sidebar
        // has them in the key window, the highlight's tint otherwise: AppKit greys a selection in a window that isn't
        // key (Mail, Finder), as the reply box hides its caret then
        let mark = self.side_picked(i);
        let picked = mark.is_some();
        let chip = alpha(if mark == Some(true) && key { p.accent } else { p.highlight }, Fill::CHIP);
        let base = div()
            .id(("side-row", i))
            .relative()
            .flex_none()
            .flex()
            .items_center()
            .h(pt(Shell::SIDEBAR_ROW))
            .typed(TypeStyle::Callout, &p)
            .mx(pt(Shell::ROW_INSET))
            .pr(pt(Shell::ROW_TRAIL))
            .gap(pt(Shell::SIDEBAR_GAP))
            .rounded(pt(Radius::CONTROL))
            .cursor_pointer()
            .when(picked, |d| d.bg(chip))
            .child(track(&self.rects, A_SIDE_ROW + i as u64))
            // a channel's or a group's menu where it's right-clicked (sidebar_menu.rs)
            .on_mouse_down(gpui::MouseButton::Right, cx.listener(move |r, e: &gpui::MouseDownEvent, _, cx| r.open_side_menu(i, e.position, cx)))
            .on_click(cx.listener(move |r, _, window, cx| {
                r.cursor = i;
                r.area = Area::Sidebar;
                r.open_row_in(i, window, cx);
                cx.notify();
            }));
        // a channel dragged onto a group, or onto a channel in it (after that one), goes there; onto Channels or Direct
        // messages, out of its group (sidebar_menu.rs)
        let drop = self.side_drop(i);
        let over = alpha(p.accent, Fill::CHIP);
        let base = match row {
            Row::Item { place: Place::Channel(id), title, .. } => {
                let (id, title) = (id.clone(), title.clone());
                base.on_drag(sidebar_menu::ChannelDrag { id, title }, |d, _, _, cx| {
                    let d = d.clone();
                    cx.new(|_| d)
                })
            }
            _ => base,
        };
        let base = base.when_some(drop, |d, spot| {
            d.drag_over::<sidebar_menu::ChannelDrag>(move |style, _, _, _| style.bg(over))
                .on_drop(cx.listener(move |r, d: &sidebar_menu::ChannelDrag, _, cx| {
                    r.side_dropped(&d.id, &spot);
                    cx.notify();
                }))
        });
        // a heading's chevron at its end, quietest (SidebarHeadingRow): pointing down while open
        let chevron = |folded: bool| {
            next_theme::icon(if folded { "chevron.right" } else { "chevron.down" }).size(TypeStyle::Caption2.size()).weight(gpui::FontWeight::SEMIBOLD).color(p.faint)
        };
        match row {
            // Board's Direct messages: small, quietest, not a row the keys are on (SidebarSubheading)
            Row::Label(t) => div()
                .mx(pt(Shell::ROW_INSET))
                .px(pt(Shell::CHANNEL_LEAD))
                .pt(pt(6.))
                .pb(pt(Space::XS))
                .typed(TypeStyle::Caption, &p)
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(p.faint)
                .child(t.clone())
                .into_any_element(),
            // a group of yours: its folder, its name, its channels' badge while folded, then the chevron
            Row::Heading { id, title, folded, unread, mentions, .. } if id.starts_with("group:") => base
                .pl(pt(Shell::CHANNEL_LEAD))
                .gap(pt(Shell::HEADING_GAP))
                .child(div().flex_none().w(pt(Shell::SIDEBAR_ICON)).flex().items_center().justify_center().child(next_theme::icon(if *folded { "folder" } else { "folder.fill" }).color(p.dim)))
                .child(div().flex_1().min_w_0().truncate().font_weight(gpui::FontWeight::MEDIUM).child(title.clone()))
                .when(*folded && (*unread > 0 || *mentions > 0), |d| {
                    let text = if *mentions > 0 { format!("@{mentions}") } else { format!("{unread}") };
                    d.child(Self::count_badge(&p, text, *mentions > 0))
                })
                .child(chevron(*folded))
                .into_any_element(),
            // a section's (Projects, Board): a section label, small and quiet, the chevron at its end
            Row::Heading { title, folded, .. } => base
                .pl(pt(Shell::CHANNEL_LEAD))
                .gap(pt(Shell::HEADING_GAP))
                // its capitals spaced out as Swift's label style has them (0.14 em: `tracked`)
                .child(div().flex_1().min_w_0().overflow_hidden().text_color(p.dim).child(next_theme::tokens::tracked(&label(title), TypeStyle::Label, &p)))
                .child(chevron(*folded))
                .into_any_element(),
            Row::Item { place, title, badge, tone, icon, indent, new, mentions } => {
                let face = if let Place::Channel(c) = place { self.pictures.get(c) } else { None };
                let mark = Self::side_mark(&p, icon, title, matches!(place, Place::Project(_)), face);
                // a channel's or DM's row starts further left than a `Label`'s (SidebarChannelRow)
                let lead = if matches!(place, Place::Channel(_)) { Shell::CHANNEL_LEAD } else { Shell::LABEL_LEAD };
                let count = badge.map(|n| Self::side_badge(&p, n, *tone, *mentions));
                let count = match (count, place) {
                    // a channel's badge opens what's behind it (VEL-200), not the channel: the row's click stops here.
                    // Its hit area 24 pt high, with a hover.
                    (Some(b), Place::Channel(_)) => {
                        let hover = alpha(p.text, Fill::CHIP);
                        Some(div()
                            .id(("side-badge", i))
                            .flex_none()
                            .h(pt(24.))
                            .px(pt(3.))
                            .mr(pt(-3.))
                            .flex()
                            .items_center()
                            .rounded(pt(Radius::CONTROL))
                            .hover(move |s| s.bg(hover))
                            .child(b)
                            .on_click(cx.listener(move |r, _, _, cx| {
                                cx.stop_propagation();
                                r.badge_clicked(i, cx);
                            }))
                            .into_any_element())
                    }
                    (b, _) => b.map(IntoElement::into_any_element),
                };
                Self::side_item(base, &p, title, count, mark, lead, *indent, *new)
            }
            Row::Panel { title, badge, tone, icon, .. } => {
                let count = badge.map(|n| Self::side_badge(&p, n, *tone, 0).into_any_element());
                Self::side_item(base, &p, title, count, Self::side_mark(&p, icon, title, false, None), Shell::LABEL_LEAD, 0, None)
            }
        }
    }

    /// The Mac app's MacStatusFooter: whether this Mac's node is online, as a link to it in Machines once it's set up here;
    /// a sign while live updates are off (refreshing every few seconds); and your avatar, which opens Settings on Account,
    /// the nearest Next has to the Mac app's profile (MainWindow.swift:1022). 12 by 8 pt (MainWindow.swift:1002-1031); the
    /// hairline over it and the foot of the sky under it are the sidebar's (`sidebar_element`), round the board's mode too.
    fn footer_element(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx).clone();
        let (online, live) = self.footer;
        let mac = div()
            .id("side-mac")
            .flex()
            .items_center()
            .gap(pt(6.))
            .child(track(&self.rects, A_SIDE_MAC))
            // StatusDot: the theme's green, else the secondary text's grey at 60%
            .child(div().flex_none().size(pt(Parts::DOT)).rounded_full().bg(if online { p.done } else { alpha(p.dim, 0.6) }))
            .child(if online { "Mac online" } else { "Mac offline" })
            .when(self.machine_here.is_some(), |d| {
                d.cursor_pointer().on_click(cx.listener(|r, _, window, cx| {
                    r.open_side_panel(sidebar::SidePanel::Machines, window, cx);
                }))
            });
        div()
            .flex_none()
            .px(pt(Shell::FOOTER_X))
            .py(pt(Shell::FOOTER_Y))
            .flex()
            .items_center()
            .gap(pt(6.))
            .typed(TypeStyle::Caption, &p)
            .text_color(p.dim)
            .child(mac)
            .child(div().flex_1())
            // bolt.slash: live updates unavailable
            .when(!live, |d| d.child(div().child(track(&self.rects, A_SIDE_LIVE)).child(next_theme::icon("bolt.slash").size(TypeStyle::Caption.size()).color(p.dim))))
            // your avatar (Avatar(member: me, size: 18)): Settings on Account
            .when_some(self.me.as_ref(), |d, (name, _)| {
                d.child(
                    div()
                        .id("side-me")
                        .flex_none()
                        .cursor_pointer()
                        .child(track(&self.rects, A_SIDE_ME))
                        .child(Self::side_mark(&p, "@", name, false, self.pictures.get("")))
                        .on_click(cx.listener(|r, _, _, cx| r.open_account(cx))),
                )
            })
            .into_any_element()
    }

    /// Your avatar's click: Settings on its Account page, the nearest Next has to the Mac app's profile. The ask is kept
    /// first (`settings_asked`), then the window opens, but not in a unit test, whose window has no platform view for
    /// Settings' accessibility (keys-smoke's g_settings_from_your_avatar opens the real one). Every time on Account: an
    /// open window comes forward on it, else one opens there (`show_settings`).
    fn open_account(&mut self, cx: &mut Context<Self>) {
        let page = next_settings::pages::Page::Account;
        self.settings_asked = Some(page);
        if !cfg!(test) {
            self.show_settings(page, cx);
        }
    }

    /// The status line: the last thing said, else the board's mode (VEL-44's read-only), else the app's name.
    pub fn status_line(&self) -> String {
        match (&self.status, &self.mode) {
            (s, _) if !s.is_empty() => s.clone(),
            (_, Some(m)) => m.clone(),
            _ => next_ui::APP_NAME.to_string(),
        }
    }

    /// Scrolls the sidebar so its row `ix` shows, with a row of context, by the least amount, and not while it shows
    /// already (VEL-179: J past the bottom left the keys' row out of sight; Finder and Mail keep it in view). Where the
    /// rows were last drawn, as the keys move it between draws; on the next draw's layout, without context, when the
    /// rows have changed since (`scroll_to_item`).
    fn reveal_side_row(&self, ix: usize) {
        let h = &self.sidebar_scroll;
        let Some(row) = h.bounds_for_item(ix).filter(|_| h.children_count() == self.rows.len()) else {
            h.scroll_to_item(ix);
            return;
        };
        let view = h.bounds();
        let above = ix.checked_sub(1).and_then(|i| h.bounds_for_item(i)).unwrap_or(row);
        let below = h.bounds_for_item(ix + 1).unwrap_or(row);
        let offset = h.offset();
        let y = sidebar::reveal(
            (view.top().into(), view.bottom().into()),
            (row.top().into(), row.bottom().into()),
            (above.top().into(), below.bottom().into()),
            offset.y.into(),
            h.max_offset().height.into(),
        );
        if let Some(y) = y {
            h.set_offset(gpui::point(offset.x, px(y)));
        }
    }

    /// the sidebar's element (the `Column` view draws it): a card on the window's sky, in from its top, left and bottom
    /// (macOS 26's sidebar, glass over the sky, its rim lit and a soft shadow under it: the Mac app's stills), with its
    /// part of the toolbar at its top round the traffic lights, New and the sidebar's switch, the rows, the foot on the
    /// foot of the sky under a hairline, and the keys' edge inside it while it has them (KeysEdge)
    /// `key`: whether the window is the key window (`window.is_window_active()`), for the picked row's colour.
    pub fn sidebar_element(&self, key: bool, cx: &mut Context<Self>) -> AnyElement {
        forget(&self.rects, A_SIDE..A_THREADS);
        let p = palette(cx).clone();
        let side_rows: Vec<AnyElement> = (0..self.rows.len()).map(|i| self.sidebar_row(i, key, cx)).collect();
        if self.side_shown.replace(self.cursor) != self.cursor {
            self.reveal_side_row(self.cursor);
        }
        // New (+): its menu of New Thread, New Channel…, New Direct Message…; the sidebar's switch is the band's own
        let me = cx.entity().downgrade();
        let new = crate::columns::button("side-new", "plus", &p, move |_, cx| {
            me.update(cx, |r, cx| {
                r.new_menu = !r.new_menu;
                cx.notify();
            })
            .ok();
        })
        .when(self.new_menu, |d| d.bg(alpha(p.text, Fill::HOVER_TARGET)))
        // a pull-down's chevron after the +, as the Mac app's New menu has (MainWindow.swift:666)
        .w(pt(Parts::HOVER_TARGET + Space::M))
        .gap(pt(1.))
        .child(next_theme::icon("chevron.down").size(TypeStyle::Caption2.size()).weight(gpui::FontWeight::SEMIBOLD).color(p.dim))
        .into_any_element();
        // the ⌘K bar's button before it, while the bar has no band and no list column (VEL-193)
        let fold = self.bar_in_side.then(|| self.search_fold_button(true, &p, cx).into_any_element());
        let trailing = fold.into_iter().chain([new]).collect();
        let (inset, radius) = (Shell::SIDEBAR_INSET, Shell::SIDEBAR_RADIUS);
        // the card's place: in from the window's top, left and bottom, to the column's right edge
        let card = || div().absolute().top(pt(inset)).left(pt(inset)).bottom(pt(inset)).right_0().rounded(pt(radius));
        let white = gpui::Rgba { r: 1., g: 1., b: 1., a: 1. };
        let shadow = gpui::BoxShadow {
            color: gpui::hsla(0., 0., 0., Fill::SIDEBAR_SHADOW.of(&p)),
            offset: gpui::point(px(0.), px(2.)),
            blur_radius: px(16.),
            spread_radius: px(0.),
        };
        div()
            .relative()
            .size_full()
            .child(track(&self.rects, A_SIDE))
            // the card, darker toward the window's edges with your vignette as much as Swift's glass over the sky lets
            // through: some in light, none in dark
            .child(card().bg(next_theme::tokens::sidebar_card(&p)).shadow(vec![shadow]).child(next_theme::vignette::shade_glass(radius, p.dark)))
            .child(
                div()
                    .relative()
                    .size_full()
                    .pl(pt(inset))
                    .pb(pt(inset))
                    .flex()
                    .flex_col()
                    .child(crate::columns::sidebar_toolbar("side-toolbar", &p, trailing))
                    .children(self.workspace_element(cx))
                    .child(div().id("sidebar-scroll").flex_1().overflow_y_scroll().track_scroll(&self.sidebar_scroll).pb(pt(Space::S)).children(side_rows))
                    // dd-calls (VEL-109): the call you're in, over the foot (CallCard.swift's callBarFoot; calls.rs)
                    .children(self.call_bar_element(false, cx))
                    .child(
                        // the foot: a hairline over it, on the foot of the sky to the card's rounded corners
                        div()
                            .relative()
                            .flex_none()
                            .border_t_1()
                            .border_color(p.edge)
                            .rounded_b(pt(radius))
                            .bg(p.bottom)
                            .child(next_theme::vignette::shade_rounded_bottom(radius))
                            .child(self.footer_element(cx))
                            // the board's mode (VEL-44: read-only), Next's own, under the foot while there's one; what's
                            // said goes to the notice at the window's top
                            .when_some(self.mode.clone(), |d, mode| {
                                d.child(div().px(pt(Shell::FOOTER_X)).pb(pt(Shell::FOOTER_Y)).typed(TypeStyle::Caption, &p).text_color(p.dim).truncate().child(mode))
                            }),
                    ),
            )
            // the card's lit rim, over the foot too
            .child(card().border_pt(1.).border_color(alpha(white, Fill::SIDEBAR_RIM.of(&p))))
            .when(self.keys_edge() == Some(Area::Sidebar), |d| {
                d.child(
                    div()
                        .absolute()
                        .top(pt(inset + Parts::KEYS_EDGE_INSET))
                        .left(pt(inset + Parts::KEYS_EDGE_INSET))
                        .bottom(pt(inset + Parts::KEYS_EDGE_INSET))
                        .right(pt(Parts::KEYS_EDGE_INSET))
                        .rounded(pt(Radius::CARD))
                        .border_pt(Parts::KEYS_EDGE)
                        .border_color(p.chrome),
                )
            })
            .into_any_element()
    }

    /// Several panels go up into the window's header, with no band over them: each names itself on its strip, and the
    /// window has no title (PanelsView.swift:103, MainWindow.swift's `panelsReachTop`). Not in full screen, where the
    /// toolbar keeps its room.
    pub(crate) fn panels_reach_top(&self, window: &Window) -> bool {
        // (with the sidebar hidden beside a channel, which has no list, the panels are the window's left edge: the band
        // keeps its buttons clear of their strips)
        self.panels.count() > 1 && !window.is_fullscreen() && (self.sidebar_shown || self.list_shown())
    }

    /// Measures the band over the thread or a screen as it's laid out (`A_BAND`). Where the ⌘K bar goes and the room it
    /// leaves at the band's ends were chosen on the last frame's width and title (`fits`, `room`), so a band that now
    /// gives another answer (a resize, a zoom, a pane beside the thread, another screen's title) draws once more, with
    /// the bar where it belongs (search::bar_fits). It goes after the band's toolbar, so a screen's title is measured
    /// first (`A_BAND_TITLE`).
    fn band_meter(&self, fits: bool, room: f32, pill: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let rects = self.rects.clone();
        let root = cx.entity().downgrade();
        gpui::canvas(
            move |b, window, _| {
                let title = rects.borrow().get(&A_BAND_TITLE).copied();
                rects.borrow_mut().insert(A_BAND, b);
                let rem = f32::from(window.rem_size());
                let title = band_title(Some(b), title).max(if pill { band_pill_end(&rects, rem) } else { 0. });
                if search::bar_fits(f32::from(b.size.width), rem, title) != fits || (search::bar_room(rem, title) - room).abs() > 0.5 {
                    window.on_next_frame(move |_, cx| {
                        root.update(cx, |_, cx| cx.notify()).ok();
                    });
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .right_0()
        .bottom_0()
    }

    /// Whether the call you're in is in the thread's band: the sidebar is hidden, and its bar with it, and a channel has no
    /// list whose toolbar would have the pill (MB-821).
    fn band_pill(&self) -> bool {
        !self.sidebar_shown && !self.list_shown() && !self.shows_view() && self.in_call()
    }

    /// How far from the band's left edge a screen's title in it ends, in px (0: no title, the thread's band).
    fn band_title_end(&self) -> f32 {
        let r = self.rects.borrow();
        band_title(r.get(&A_BAND).copied(), r.get(&A_BAND_TITLE).copied())
    }

    /// What was last said, as the Mac app's notice (MainWindow.swift:97-112): a capsule at the top of the window, under
    /// the toolbar, in callout's medium weight, up to three lines; gone after 5 s or on a click.
    fn notice_element(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        const SHOWN: std::time::Duration = std::time::Duration::from_secs(5);
        if self.status.is_empty() {
            return None;
        }
        if self.notice.as_ref().is_none_or(|(said, _)| *said != self.status) {
            self.notice = Some((self.status.clone(), Instant::now()));
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(SHOWN).await;
                this.update(cx, |_, cx| cx.notify()).ok();
            })
            .detach();
        }
        let (said, at) = self.notice.clone()?;
        if at.elapsed() >= SHOWN {
            return None;
        }
        let p = palette(cx).clone();
        Some(
            div()
                .absolute()
                .top(pt(Shell::TOOLBAR + Space::S))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(
                    div()
                        .id("notice")
                        .occlude()
                        .max_w(pt(560.))
                        .px(pt(14.))
                        .py(pt(Space::S))
                        .rounded_full()
                        .bg(p.surface)
                        .border_1()
                        .border_color(p.edge)
                        .shadow_md()
                        .typed(TypeStyle::Callout, &p)
                        .text_color(p.text)
                        .line_clamp(3)
                        .cursor_pointer()
                        .child(said)
                        .relative().children(Terminals::cover())
                        .on_click(cx.listener(|r, _, _, cx| {
                            r.notice = r.notice.take().map(|(said, at)| (said, at - std::time::Duration::from_secs(5)));
                            cx.notify();
                        })),
                )
                .into_any_element(),
        )
    }

    /// The toolbar's New menu under the sidebar's + (MainWindow.swift:665-675): New Thread, New Channel…, New Direct
    /// Message…. A click anywhere else closes it.
    fn new_menu_element(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.new_menu || !self.sidebar_shown {
            return None;
        }
        let p = palette(cx).clone();
        let item = |id: &'static str, title: &'static str, run: &'static str, cx: &mut Context<Self>| {
            crate::menus::row(id, title, crate::menus::key(&self.keys, run), &p)
                .on_click(cx.listener(move |r, _, window, cx| {
                    r.new_menu = false;
                    r.run(run, window, cx);
                    cx.notify();
                }))
        };
        let items = vec![
            item("new-thread", "New Channel", "new.thread", cx),
            item("new-channel", "New Channel…", "new.channel", cx),
            item("new-dm", "New Direct Message…", "new.dm", cx),
        ];
        let width = 230.; // room for the keys at the rows' right (VEL-211)
        Some(
            div()
                .id("new-menu-away")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .on_mouse_down(gpui::MouseButton::Left, cx.listener(|r, _, _, cx| {
                    r.new_menu = false;
                    cx.notify();
                }))
                .child(
                    div()
                        .id("new-menu")
                        .occlude()
                        .children(crate::terminals::Terminals::cover())
                        .absolute()
                        .top(pt(Shell::TOOLBAR - Space::S))
                        .left(pt(Shell::SIDEBAR_INSET + Shell::SIDEBAR - Space::M - width))
                        .w(pt(width))
                        .p(pt(Space::XS))
                        .rounded(pt(Radius::CONTROL))
                        .border_1()
                        .border_color(p.edge)
                        .bg(p.surface)
                        .shadow_md()
                        .text_color(p.text)
                        .children(items),
                )
                .into_any_element(),
        )
    }

    /// The thread's More over it, at the toolbar's right end (ThreadView.swift's ThreadMenuAbove: `ellipsis.circle`, a
    /// pull-down's chevron, on the toolbar's glass), while a thread is open and no panels go up into the header.
    fn thread_more_button(&self, p: &next_theme::Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.current_thread()?;
        let open = self.thread_menu;
        let button = div()
            .id("thread-more")
            .w(pt(THREAD_MORE_W))
            .h(pt(THREAD_MORE_H))
            .flex()
            .items_center()
            .justify_center()
            .gap(pt(Space::XS))
            .rounded_full()
            .cursor_pointer()
            .when(open, |d| d.bg(alpha(p.text, Fill::HOVER_TARGET)))
            .hover(|d| d.bg(alpha(p.text, Fill::HOVER_TARGET)))
            .child(track(&self.rects, A_THREAD_MORE))
            .child(next_theme::icon("ellipsis.circle").size(TypeStyle::Title3.size()).color(p.text))
            .child(next_theme::icon("chevron.down").size(TypeStyle::Caption2.size()).weight(gpui::FontWeight::SEMIBOLD).color(p.dim))
            .on_click(cx.listener(|r, _, _, cx| {
                cx.stop_propagation();
                r.thread_menu = !r.thread_menu;
                cx.notify();
            }));
        // 8 pt from the window's edge, as the Mac app's (the toolbar keeps 12)
        Some(crate::columns::glass(p, vec![button.into_any_element()]).mr(pt(8. - Space::M)).into_any_element())
    }

    /// The thread's More menu under its button (ThreadMenuAbove's): Copy Link, Rename…, Archive or Unarchive Thread, and
    /// Stop Auto-Sync while it syncs. A click anywhere else, or Esc, closes it.
    fn thread_menu_element(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.thread_menu {
            return None;
        }
        let open = self.open_thread_item()?.clone();
        let p = palette(cx).clone();
        let rects = self.rects.clone();
        let item = |id: (&'static str, usize), title: &'static str, run: &'static str, alert: bool, i: usize, cx: &mut Context<Self>| {
            crate::menus::row(id, title, crate::menus::key(&self.keys, run), &p)
                .child(track(&rects, A_THREAD_MORE + 1 + i as u64))
                .when(alert, |d| d.text_color(p.alert))
                .on_click(cx.listener(move |r, _, window, cx| {
                    r.thread_menu = false;
                    r.run(run, window, cx);
                    cx.notify();
                }))
                .into_any_element()
        };
        let mut items = vec![];
        for (i, (title, run, alert)) in self.thread_menu_items(&open).into_iter().enumerate() {
            // Stop Auto-Sync under a line, as the Mac app's Divider; New Pane under one, the window's and not the thread's
            if alert || run == "panels.new" {
                items.push(div().my(pt(Space::XS)).h(px(1.)).bg(p.edge).into_any_element());
            }
            items.push(item(("thread-more-item", i), title, run, alert, i, cx));
        }
        let width = 230.; // room for the keys at the rows' right (VEL-211)
        Some(
            div()
                .id("thread-menu-away")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .on_mouse_down(gpui::MouseButton::Left, cx.listener(|r, _, _, cx| {
                    r.thread_menu = false;
                    cx.notify();
                }))
                .child(
                    div()
                        .id("thread-menu")
                        .occlude()
                        .absolute()
                        .top(pt(Shell::TOOLBAR - Space::S))
                        .right(pt(8.))
                        .w(pt(width))
                        .p(pt(Space::XS))
                        .rounded(pt(Radius::CONTROL))
                        .border_1()
                        .border_color(p.edge)
                        .bg(p.surface)
                        .shadow_md()
                        .text_color(p.text)
                        .children(items)
                        .children(Terminals::cover()),
                )
                .into_any_element(),
        )
    }

    /// The thread's More menu's items for the open thread: their words, actions, and whether it's the destructive one
    /// (thread_writes.rs: Rename… only on yours, Archive for a person).
    fn thread_menu_items(&self, open: &Item) -> Vec<(&'static str, &'static str, bool)> {
        let mut items = self.more_items(open);
        // ⌘D's, last (VEL-211; at most five, so no More of its own)
        items.push(("New Pane", "panels.new", false));
        items
    }

    /// the middle column's element (the `Column` view draws it)
    pub fn middle_element(&self, cx: &mut Context<Self>) -> AnyElement {
        forget(&self.rects, A_THREADS..A_REPLY);
        forget(&self.rects, search::A_SEARCH_IDS);
        let me = cx.entity();
        let p = palette(cx).clone();
        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .border_r_1()
            .border_color(p.edge)
            .child(track(&self.rects, A_THREADS))
            // its part of the toolbar (list.rs): Today's has its title only, as `.navigationTitle("Today")` gives it
            // (Today.swift:213) with no buttons of its own on the Mac (MainWindow.swift:140); while the ⌘K bar has
            // words, "Search" (SearchResultsView's title) over what it found, in place of the place's list (search.rs)
            .child(if self.search_shown() {
                // in the bar's tint, as the chips under it are (the Mac app's chips' `.background(.bar)` reaches up
                // under its toolbar); "Jump To" over Go to alone, while the bar's empty
                let title = if self.searching() { "Search" } else { "Jump To" };
                div()
                    .flex_none()
                    .w_full()
                    .bg(alpha(p.highlight, Fill::BAR.of(&p)))
                    .child(crate::columns::toolbar("search-toolbar", &p, Some(title.into()), None, vec![], !self.sidebar_shown))
                    .into_any_element()
            } else {
                self.list_toolbar(&p, cx)
            })
            // the ⌘K bar, while there's no band over the thread for it: at the column's top, over what it finds
            .when(self.bar_in_list, |d| {
                d.child(
                    div()
                        .flex_none()
                        .w_full()
                        .when(self.search_shown(), |d| d.bg(alpha(p.highlight, Fill::BAR.of(&p))))
                        .child(self.search_bar_element(search::BarAt::Column, &p, cx)),
                )
            })
            .when(self.search_shown(), |d| d.child(self.search_column(cx)))
            .when(!self.search_shown(), |d| {
                let empty = self.list_empty(cx);
                let stale = self.list_stale(&p, cx);
                // a refresh that failed over what's still shown, the room under the toolbar, the channel's topic over its
                // rows, then the rows, or why there are none (list.rs)
                d.children(stale)
                    .child(self.list_top())
                    .when_some(empty, |d, e| d.child(div().flex_1().min_h_0().w_full().child(e)))
                    .when(!self.items.is_empty(), |d| {
                        d.child(list(self.items_list.clone(), move |ix, _, cx| me.update(cx, |v, cx| v.item_row(ix, cx))).flex_1().w_full())
                    })
            })
            .children(self.list_keys_edge(&p))
            .into_any_element()
    }

    fn item_row(&self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let Some(t) = self.items.get(ix) else { return div().into_any_element() };
        // a thread's row as the Swift app draws it (list.rs); a project's task as before
        if t.thread.is_some() {
            return self.thread_row(ix, cx);
        }
        let p = palette(cx).clone();
        let on = Some(ix) == self.item_ix;
        div()
            .id(("item-row", ix))
            .relative()
            .flex()
            .flex_col()
            .mx_1()
            .px_3()
            .py_2()
            .rounded_md()
            .cursor_pointer()
            .when(on, |d| d.bg(p.surface))
            .when(on && self.area == Area::List, |d| d.border_1().border_color(p.accent))
            .child(track(&self.rects, A_THREAD_ROW + ix as u64))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(div().flex_1().font_weight(if t.unread > 0 { gpui::FontWeight::BOLD } else { gpui::FontWeight::MEDIUM }).child(t.title.clone()))
                    .when(t.unread > 0, |d| d.child(div().text_color(if t.mentions > 0 { p.alert } else { p.accent }).child("●"))),
            )
            .child(div().text_xs().text_color(p.dim).max_h(rems(2.4)).overflow_hidden().child(t.sub.clone()))
            .on_click(cx.listener(move |r, _, window, cx| {
                r.area = Area::List;
                r.open_item_here(ix, window, cx);
                cx.notify();
            }))
            .into_any_element()
    }
}

/// A divider's drag draws nothing of its own: the columns move instead.
struct NoPreview;

impl Render for NoPreview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        gpui::Empty
    }
}

impl Focusable for Root {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Root {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _s = gpui::frame_stats::span("Root::render");
        // EXT-190: the movie behind the window follows your setting as it changes
        // and is quiet while you're in a call here
        crate::backdrop::set_in_call(self.board.borrow().calls().is_some_and(|c| c.mine().is_some()));
        crate::backdrop::follow(window);
        if self.applied_zoom.get() != self.zoom {
            zoom::apply(window, self.zoom);
            self.applied_zoom.set(self.zoom);
        }
        // a drag on the divider is over: what it left is written once
        if self.layouts.is_dirty() && !cx.has_active_drag() {
            self.layouts.save();
        }
        let detail_width = self.rects.borrow().get(&A_DETAIL).map(|b| f32::from(b.size.width));
        // the band's width as it was last laid out, and where a screen's title in it ended (band_meter draws again when
        // they give another answer)
        let band_width = self.rects.borrow().get(&A_BAND).map(|b| f32::from(b.size.width));
        let band_pill = self.band_pill();
        let title_end = self.band_title_end().max(if band_pill { band_pill_end(&self.rects, f32::from(window.rem_size())) } else { 0. });
        let min_side = f32::from(window.rem_size()) * layout::MIN_REMS;
        self.divider_room.set(detail_width.map(|w| (w, min_side)));
        // the panels as they were last laid out, before their rects are forgotten (a hover bar's cover measures by them); the
        // window's vignette (`app.vignette`, MainWindow.swift's `.vignetteWindow`) is off in each with several on screen,
        // which floats on it as it is (TilesView.swift)
        let laid: std::collections::HashMap<_, _> = {
            let rects = self.rects.borrow();
            self.panels.tiles.leaves().iter().filter_map(|l| Some((l.id, *rects.get(&panels::panel_node(l.id, panels::P_PANEL))?))).collect()
        };
        let off = if self.panels.count() > 1 { laid.values().copied().collect() } else { vec![] };
        self.panels.laid = laid;
        self.panels.whole = self.rects.borrow().get(&panels::A_PANELS).copied();
        next_theme::vignette::set(next_theme::vignette::Vignette { strength: self.look.vignette as f32, off }, cx);
        // React's six beside its row as it was last drawn, read before its rect is forgotten below (post_menu.rs)
        self.post_menu_place(window);
        // and where Move to was first drawn (sidebar_menu.rs)
        self.move_to_place();
        // the sidebar's and the middle column's rects (100..9000, and search's) are their views' to forget: they are drawn
        // rarely
        forget(&self.rects, A_REPLY..search::A_SEARCH_IDS.start);
        forget(&self.rects, search::A_SEARCH_IDS.end..A_POST_ROW + 1_000_000);
        if let Some(node) = self.deferred.take()
            && !self.signed_out_act(node, window, cx)
            && !self.side_act(node, window, cx)
        {
            self.panel_act(node, window, cx);
        }
        if let Some((thread, root, post)) = self.side_wanted.take() {
            self.open_side(&thread, &root, post.as_deref(), panels::SidePlace::Inside, false, window, cx);
        }
        if let Some(view) = self.press_wanted.take() {
            self.press_in_posts(view, window, cx);
        }
        // side threads inside panels that show another thread now close
        self.keep_sides();
        if let Some(run) = self.thread_menu_deferred.take() {
            self.run(run, window, cx);
        }
        // VEL-105: Not mine… pressed by VoiceOver (approval_cards.rs)
        self.card_frame_deferred(window, cx);
        self.post_menu_frame(window, cx);
        self.row_menu_frame(window, cx);
        // dd-calls (VEL-109): a call to bring forward, the picker, the Thread menu's item (calls.rs)
        self.call_frame(window, cx);
        // the More button and its menu are drawn again below, or not at all
        forget(&self.rects, A_THREAD_MORE..A_THREAD_MORE + 10);
        if let Some(item) = self.jump_deferred.take() {
            self.search_go_item(&item, window, cx);
        }
        if std::mem::take(&mut self.search_wanted) {
            self.search_focus(window, cx);
        }
        self.sheet_deferred(window, cx);
        if let Some(r) = self.refs_deferred.take() {
            self.open_reference(&r, window, cx);
        }
        // VEL-103: a web link clicked, in a page panel beside its thread (page_links.rs)
        if let Some((url, thread)) = self.page_deferred.take() {
            self.open_page_beside(&url, thread, window, cx);
        }
        // dd-panes-term (VEL-103): a terminal's link, in its panel (panels.rs)
        if let Some(id) = self.terminal_deferred.take() {
            self.open_terminal_link(&id, window, cx);
        }
        // VEL-145: an agent's session, from its run row's terminal button (thread_writes.rs)
        if let Some(handle) = self.session_deferred.take() {
            self.open_session(&handle, window, cx);
        }
        self.session_frame(cx);
        // dd-files: a file link's panel
        self.open_asset_waiting(window, cx);
        let p = palette(cx).clone();
        let me = cx.entity();

        // a channel has no list (MB-821): keys sent to one (a link, ⌘K, an Esc) are its posts'
        if self.area == Area::List && !self.list_shown() && !self.shows_view() {
            self.area = Area::Thread;
        }
        let view = self.view_here(window, cx);
        let posts_view = self.posts_here(window, cx);
        let beside = if view.is_none() { self.terminals.beside(cx) } else { None };
        let (on_screen, other_view) = (self.place == Place::Terminals, self.shows_view() && self.place != Place::Terminals);
        let (_, panel_panes) = self.panel_terminals(cx);
        if self.terminals.unfocus_hidden(on_screen, other_view, &panel_panes, &self.focus, window, cx) && !self.shows_view() {
            self.area = Area::List;
        }
        // the window's tree has the screens drawn now and no others: Root's own, then the one view or the open thread
        let mut shown = vec![me.entity_id()];
        match &view {
            Some(v) => {
                shown.push(v.entity_id());
                // dd-tasks: the Projects screen's task card's comment box (task_panels.rs)
                shown.extend(self.projects_box(v.entity_id(), cx));
                // the Terminals screen's terminal is a screen of its own
                shown.extend(self.terminals.shown_ids(on_screen, other_view, cx));
            }
            None => {
                shown.extend(self.posts_view.as_ref().filter(|_| posts_view.is_some()).map(|v| v.entity_id()));
                shown.push(self.reply.entity_id());
                shown.extend(self.panel_screens(cx));
                shown.extend(self.side_screens(cx));
                shown.extend(self.terminals.shown_ids(false, false, cx));
            }
        }
        if self.welcome {
            shown.truncate(1);
        }
        a11y::show_only(cx, self.window_id, &shown);
        self.scope_thread_panels(cx);
        // the keys moved between the sidebar, the list and the posts while GPUI's focus stayed on the window's handle:
        // the tree's focused node moves with them
        let focus = Screen::focus(self, window, cx);
        if std::mem::replace(&mut self.a11y_focus, focus) != focus {
            a11y::request(window, cx);
        }
        a11y::request_if_changed(window, cx);
        // with no workspace yet the sheet is all that's drawn, and no other screen says it changed
        if self.welcome {
            a11y::request(window, cx);
        }
        let rem = f32::from(window.rem_size());
        let sig = |what: &dyn Fn(&mut std::collections::hash_map::DefaultHasher)| {
            use std::hash::Hasher;
            let mut h = std::collections::hash_map::DefaultHasher::new();
            h.write(format!("{:?}|{}", p, rem).as_bytes());
            what(&mut h);
            h.finish()
        };
        // the window's key state too: the picked row greys while it isn't (sidebar_row)
        let key = window.is_window_active();
        // the ⌘K bar with the keys: no column's keys edge, its focus ring in a key window (search.rs)
        self.bar_has_keys = self.search.field.focus_handle(cx).is_focused(window);
        self.bar_keys = self.bar_has_keys && key;
        // the ⌘K bar: in the band over the thread or a screen's toolbar, or at the list column's top while several
        // panels are up in the header with no band, or while the band is too narrow for it (and the column is drawn:
        // beside a screen or on a channel only while searching; with none, it folds to its button, at the band's end or,
        // with no band either, in the sidebar's toolbar); and whether it has words (its ✕ shows then, search.rs)
        let reach_top = self.panels_reach_top(window);
        let no_band = reach_top && view.is_none();
        let band_fits = !no_band && band_width.is_none_or(|w| search::bar_fits(w, rem, title_end));
        let list_drawn = self.list_shown();
        self.bar_in_list = list_drawn && !band_fits;
        self.bar_folded = !list_drawn && !band_fits;
        self.bar_in_side = self.bar_folded && no_band;
        let side_sig = sig(&|h| {
            use std::hash::Hasher;
            h.write(
                format!("{:?}|{}|{:?}|{:?}|{}|{:?}|{:?}|{}|{}|{}|{:?}", self.rows, self.cursor, self.keys_edge(), self.place, self.status, self.footer, self.machine_here, key, self.call_bar_sig(), self.bar_in_side, self.workspace_title()).as_bytes(),
            )
        });
        self.band_room = search::bar_room(rem, title_end);
        // Go to for an empty bar goes with the keys, and where they are is kept for Esc in the bar
        self.search_follow_keys(window, cx);
        let field_words = !self.search.field.read(cx).value().is_empty();
        // dd-calls-start (VEL-109): the call's pill in the list's toolbar, as much as last frame's sizes say fits
        self.pill_fit = calls::pill_fit(calls::pill_sizes(&self.rects), rem);
        let mid_sig = sig(&|h| {
            use std::hash::Hasher;
            h.write(
                format!("{:?}|{:?}|{:?}|{}|{}|{}|{}|{}|{}", self.items, self.item_ix, self.keys_edge(), self.place_title(), self.list_sig(), self.search_sig(), self.bar_in_list, field_words, if self.sidebar_shown { String::new() } else { format!("{}|{:?}", self.call_bar_sig(), self.pill_fit) })
                    .as_bytes(),
            )
        });
        let column = |col: &Entity<Column>, sig: u64, width: f32, cx: &mut Context<Self>| {
            let changed = Column::show(col, sig, cx);
            let view = gpui::AnyView::from(col.clone());
            let inner: AnyElement = if changed { view.into_any_element() } else { view.cached(gpui::StyleRefinement::default().size_full()).into_any_element() };
            div().relative().w(rems(width)).h_full().flex_none().child(inner)
        };
        // the sidebar's card at its ideal 220 pt (MainWindow.swift:210) and its inset, the list at 320
        let sidebar = column(&self.side_col, side_sig, (Shell::SIDEBAR_INSET + Shell::SIDEBAR) / 16., cx);
        let middle = column(&self.mid_col, mid_sig, 20., cx);
        let thread_column = div()
            .relative()
            .flex_1()
            .flex()
            .flex_col()
            .min_w_0()
            .when(beside.is_some(), |d| d.min_w(rems(20.)))
            .child(track(&self.rects, A_POSTS))
            .child({
                // the row under the pointer is its own small view over the posts: moving the pointer draws it, not the thread
                let tv = self.posts_view.clone();
                let (tv2, tv3) = (tv.clone(), tv.clone());
                div()
                    .relative()
                    .flex_1()
                    .w_full()
                    .min_h_0()
                    .when_some(posts_view, |d, v| d.child(v))
                    .when_some(tv.as_ref(), |d, v| d.child(v.read(cx).hover_view()))
                    .on_mouse_move(move |e, _, cx| {
                        crate::warm::touch_pointer();
                        if let Some(v) = &tv2 {
                            let (row, hover) = (v.read(cx).hover_row(e.position), v.read(cx).hover_view());
                            hover.update(cx, |h, cx| h.set(row, cx));
                        }
                    })
                    .on_scroll_wheel(move |_, _, cx| {
                        crate::warm::touch();
                        if let Some(v) = &tv3 {
                            v.read(cx).hover_view().update(cx, |h, cx| h.set(None, cx));
                        }
                    })
            })
            // no line over the reply box: the Mac app's sits on the foot of the sky (ThreadView.swift, skyEdgeBackground);
            // an archived thread has who archived it and Unarchive there instead (thread_writes.rs, MB-638)
            .child(match self.archived_bar(self.posts_thread.as_deref(), true, cx) {
                Some(bar) => bar,
                None => div().relative().child(self.reply.clone()).into_any_element(),
            });
        // the thread column's part of the toolbar names nothing: the window's title is the list's ("Inbox"), over the middle column, as the Mac app's three columns have it (its stills: nothing over the thread
        // but its menu); the thread names itself in its own header (ThreadView.swift)
        // the call's clock and Leave are there too while neither the sidebar nor a list is (calls.rs)
        // and the ⌘K bar's button, beside the More, while the band is too narrow for the bar (VEL-193)
        let more = self.thread_more_button(&p, cx);
        let fold = self.bar_folded.then(|| self.search_fold_element(more.is_none(), &p, cx));
        let trailing = self.call_band_element(band_pill, cx).into_iter().chain(fold).chain(more).collect();
        let band = div()
            .relative()
            .flex_none()
            .w_full()
            .child(crate::columns::toolbar("thread-toolbar", &p, None, None, trailing, !self.sidebar_shown && !self.list_shown()))
            .child(self.band_meter(band_fits, self.band_room, band_pill, cx))
            .when(!self.bar_in_list && !self.bar_folded, |d| d.child(self.search_bar_element(search::BarAt::Band, &p, cx)));
        // VEL-147: the focused file panel's keys for its Mac view, for the status line (it needs the window's focus)
        self.panels.view_hints = match self.panels.focused_panel() {
            Some(panels::Panel::Card(panels::task_panels::Card::File(v, _))) => v.read(cx).hints(window),
            // VEL-181: an agent's form's
            Some(panels::Panel::Card(panels::task_panels::Card::Form(v))) => v.read(cx).hints(window, cx),
            _ => vec![],
        };
        let panels = self.panels_element(thread_column.into_any_element(), cx);
        let panels = div()
            .relative()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .when(!reach_top, |d| d.child(band))
            .child(div().relative().flex_1().min_h_0().flex().child(panels));
        // the terminal beside the thread: on the window's right, as the SwiftUI app's panel; the divider between them
        // drags, and each thread keeps where you left it (layout.rs)
        let share = layout::clamp(self.pane_share(), detail_width, min_side);
        let detail = div()
            .id("detail")
            .relative()
            .flex_1()
            .flex()
            .flex_row()
            .min_w_0()
            .child(track(&self.rects, A_DETAIL))
            .child(panels)
            .when_some(beside, |d, t| {
                let divider = div()
                    .id("pane-divider")
                    .relative()
                    .flex_none()
                    .w(rems(layout::DIVIDER_REMS))
                    .h_full()
                    .cursor_col_resize()
                    .child(track(&self.rects, A_DIVIDER))
                    .child(div().absolute().top_0().bottom_0().left(rems(layout::DIVIDER_REMS / 2.)).w(px(1.)).bg(p.edge))
                    .on_drag(DividerDrag, |_, _, _, cx| cx.new(|_| NoPreview));
                d.on_drag_move(cx.listener(|r, e: &DragMoveEvent<DividerDrag>, window, cx| {
                    let (x, w) = (f32::from(e.event.position.x - e.bounds.origin.x), f32::from(e.bounds.size.width));
                    r.move_divider(layout::share_at(x, w, f32::from(window.rem_size()) * layout::MIN_REMS), cx);
                }))
                .child(divider)
                .child(
                    div()
                        .relative()
                        .flex_none()
                        .w(relative(share))
                        .min_w(rems(layout::MIN_REMS))
                        .flex()
                        .p(rems(0.5))
                        .child(track(&self.rects, A_BESIDE))
                        .child(t),
                )
            });

        div()
            .key_context("Root")
            .track_focus(&self.focus)
            .relative()
            .on_action(cx.listener(|r, a: &Run, window, cx| {
                r.run(&a.id, window, cx);
                cx.notify();
            }))
            .flex()
            .flex_col()
            .size_full()
            // the theme's sky behind every column, under the see-through title bar (Looks.swift SkyBackground), darker
            // toward the window's edges with your vignette
            // over a video behind the window, only your Pane opacity of it, as each panel (EXT-182)
            .bg(next_theme::tokens::sky_at(&p, crate::backdrop::sky_opacity(self.look.opacity)))
            .child(next_theme::vignette::shade())
            .text_color(p.text)
            .font_family(p.font.family())
            .text_size(rems(0.875))
            // text with no style of its own at its face's own line height, as Swift draws all text (Type.swift
            // TypeLook.natural: Geist's 1.3), not GPUI's 1.618
            .line_height(relative(next_theme::tokens::natural(&p)))
            // the columns, and the keyboard hints under them all
            .child(div().relative().flex_1().min_h_0().w_full().flex().when(self.sidebar_shown, |d| d.child(sidebar))
            // the list column: beside a screen of its own too while the ⌘K bar has words, with what it found
            .when(self.list_shown(), |d| d.child(middle))
            // a screen of its own (Traces, Files, Workflows…) under its part of the toolbar, its name there as the Mac
            // app's window title, and the ⌘K bar in the middle of it
            .when_some(view.clone(), |d, v| {
                d.child(
                    div()
                        .relative()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .relative()
                                .flex_none()
                                .w_full()
                                .child(crate::columns::toolbar_measured(
                                    "view-toolbar",
                                    &p,
                                    Some(self.place_title().into()),
                                    None,
                                    self.bar_folded.then(|| self.search_fold_element(true, &p, cx)).into_iter().collect(),
                                    !self.sidebar_shown && !self.search_shown(),
                                    Some((&self.rects, A_BAND_TITLE)),
                                ))
                                .child(self.band_meter(band_fits, self.band_room, false, cx))
                                .when(!self.bar_in_list && !self.bar_folded, |d| d.child(self.search_bar_element(search::BarAt::Band, &p, cx))),
                        )
                        .child(div().relative().flex_1().min_h_0().w_full().child(v)),
                )
            })
            .when(view.is_none(), |d| d.child(detail)))
            .children(self.hints_element(window, cx))
            .children(self.new_menu_element(cx))
            .children(self.thread_menu_element(cx))
            .children(self.signed_out_element(cx))
            .children(self.notice_element(cx))
            .children(self.references_element(cx))
            .children(self.sheet_element(window, cx))
            .children(self.keymap_element(window, cx))
            .children(self.update_element(cx))
            .children(self.toast_element(cx))
            .children(self.post_menu_element(cx))
            .children(self.link_task_element(cx))
            .children(self.row_menu_element(cx))
            // dd-calls (VEL-109): Start a Call…'s picker (calls.rs)
            .children(self.call_start_element(cx))
            // last: a terminal this frame didn't draw comes off the window
            .children(Terminals::sweep())
            // and a web page (VEL-85)
            .child(next_panes::web::sweep())
            // and a file's Mac view (a video's player): a closed panel's stops (VEL-147)
            .child(next_files::native::sweep())
    }
}

impl Root {
    /// whether the middle and right columns are one trace or telemetry view
    /// What a Workflows screen's Filter field names opens here, as a post's link does.
    pub(crate) fn watch_workflows(v: &Entity<next_workflows::WorkflowsView>, cx: &mut Context<Self>) {
        let root = cx.weak_entity();
        v.update(cx, |v, _| {
            v.on_open(move |link, cx| {
                let _ = root.update(cx, |r, cx| r.open_link(link, cx));
            })
        });
    }

    fn shows_view(&self) -> bool {
        Self::is_view(&self.place)
    }

    /// Whether the list column is there: beside the thread, or beside a screen of its own while the ⌘K bar has words.
    fn list_shown(&self) -> bool {
        self.list_column() || self.search_shown()
    }

    /// Whether the place has a list of its own: a channel hasn't (MB-821), its posts are beside the sidebar.
    fn list_column(&self) -> bool {
        !self.shows_view() && !matches!(self.place, Place::Channel(_))
    }

    /// Where the keys go from the sidebar, rightwards: the list, or with none a channel's posts.
    pub(crate) fn beside_sidebar(&self) -> Area {
        if self.list_shown() || self.shows_view() { Area::List } else { Area::Thread }
    }

    /// Whether a panel shows Today (VEL-208).
    fn today_shown(&self) -> bool {
        self.today_tile().is_some()
    }

    fn is_view(place: &Place) -> bool {
        matches!(place, Place::Traces | Place::Telemetry | Place::Projects | Place::Files | Place::Terminals)
    }

    /// dd-tasks (VEL-115): a sheet is over the screen on show (Projects' settings, a Move or Duplicate picker): the keys
    /// are its until it's put away, none the window's, as a Mac sheet's (no ⌥⌘1 to the sidebar behind it)
    pub(crate) fn sheet_over_screen(&self, cx: &App) -> bool {
        self.place == Place::Projects && self.projects.as_ref().is_some_and(|v| v.read(cx).sheet_up())
    }

    /// The trace navigator or the telemetry board for the place, made the first time it's wanted and given to the
    /// window's accessibility tree; gets the keyboard when its row has just been opened.
    fn view_here(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<gpui::AnyView> {
        let id = self.window_id;
        let (any, focus) = match self.place {
            Place::Traces => {
                if self.traces.is_none() {
                    let v = next_trace::view(self.board.clone(), cx);
                    a11y::add_screen_for(cx, id, &v);
                    Root::watch_navigator(&v, window, cx);
                    self.traces = Some(v);
                }
                let v = self.traces.clone()?;
                (v.clone().into(), v.focus_handle(cx))
            }
            Place::Telemetry => {
                if self.telemetry.is_none() {
                    let v = next_trace::telemetry_view(self.board.clone(), cx);
                    a11y::add_screen_for(cx, id, &v);
                    self.telemetry = Some(v);
                }
                let v = self.telemetry.clone()?;
                (v.clone().into(), v.focus_handle(cx))
            }
            Place::Projects => {
                if self.projects.is_none() {
                    let v = next_projects::view(self.board.clone(), cx);
                    a11y::add_screen_for(cx, id, &v);
                    // dd-tasks: what a task's comments ask (task_panels.rs)
                    Root::watch_comments(&v, cx);
                    self.projects = Some(v);
                }
                let v = self.projects.clone()?;
                if let Some((key, task)) = self.reveal_task.take() {
                    v.update(cx, |v, cx| {
                        v.open_with_list(&key, cx);
                        v.open_task(&task, cx);
                    });
                }
                (v.clone().into(), v.focus_handle(cx))
            }
            Place::Files => {
                let thread = self.last_thread.clone().unwrap_or_default();
                if self.files.is_none() {
                    #[cfg(not(test))] // a test window has no platform view
                    next_files::native::attach(window);
                    let v = next_files::view(self.board.clone(), &thread, cx);
                    cx.subscribe(&v, |r: &mut Root, _, e: &next_files::FilesEvent, cx| {
                        // a file panel's menu (VEL-166) isn't the Files screen's
                        let next_files::FilesEvent::OpenPost { thread, .. } = e else { return };
                        r.open_thread_by_id(thread);
                        cx.notify();
                    })
                    .detach();
                    a11y::add_screen_for(cx, id, &v);
                    let online = self.footer.0;
                    v.update(cx, |v, _| v.set_mac_online(online));
                    // a search result's file, asked for before this screen was made (search.rs `reveal_file`)
                    if let Some(file) = self.file_wanted.take() {
                        v.update(cx, |v, cx| v.open_file(&file, None, cx));
                    }
                    self.files = Some(v);
                    self.files_thread = Some(thread.clone());
                } else if self.files_thread.as_ref() != Some(&thread) && !thread.is_empty() {
                    if let Some(v) = &self.files {
                        v.update(cx, |v, cx| v.open_thread(&thread, cx));
                    }
                    self.files_thread = Some(thread);
                }
                let v = self.files.clone()?;
                (v.clone().into(), v.focus_handle(cx))
            }
            Place::Terminals => self.terminals.screen(&self.board, id, cx),
            _ => return None,
        };
        // dd-tasks (VEL-115): a sheet over the screen takes the keys wherever they were (the sidebar's at launch, or a
        // click on its row) and keeps them while it's up
        let sheet = self.sheet_over_screen(cx) && (self.area != Area::List || !focus.contains_focused(window, cx));
        if std::mem::take(&mut self.focus_view) || sheet {
            window.focus(&focus);
            self.area = Area::List;
        }
        Some(any)
    }

    /// next-posts' thread view for the open thread: made the first time a thread is open, given to the window's
    /// accessibility tree, and pointed at the thread again when it changes or the board has new posts. The reply box is
    /// pointed at the thread too (without taking the keys: they stay where they were).
    fn posts_here(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<gpui::AnyView> {
        let _s = gpui::frame_stats::span("Root::posts_here");
        let Some(id) = self.current_thread() else { return self.posts_view.clone().map(Into::into) };
        let stale = std::mem::take(&mut self.posts_stale);
        // the ring (h/l) is while the posts have the keys
        if self.area != Area::Thread {
            self.ring_off(cx);
        }
        // the view was pointed elsewhere in this frame (another thread, new posts, a post to land on): drawn afresh below
        let mut moved = false;
        match self.posts_view.clone() {
            None => {
                let v = cx.new(|cx| next_posts::ThreadView::new(self.board.clone(), &id, cx));
                a11y::add_screen_for(cx, self.window_id, &v);
                // a link tapped in a post opens here (the view only draws)
                let root = cx.entity().downgrade();
                let view = v.entity_id();
                v.update(cx, |v, _| {
                    v.on_event(move |e, cx| match e {
                        next_posts::ctx::PostEvent::Open(link) => {
                            let _ = root.update(cx, |r, cx| r.open_link(&link, cx));
                        }
                        // dd-files: a file tile, in its panel (asset_links.rs); its own menu (file_menu.rs)
                        next_posts::ctx::PostEvent::OpenFile { file, version } => {
                            let _ = root.update(cx, |r, cx| {
                                let thread = r.current_thread();
                                r.open_post_file(&file, version, thread, cx)
                            });
                        }
                        e @ next_posts::ctx::PostEvent::FileMenu { .. } => {
                            let _ = root.update(cx, |r, cx| r.file_menu_event(e, r.thread_of_view(view), cx));
                        }
                        // dd-files (VEL-120): a file card's Retry (file_menu.rs)
                        next_posts::ctx::PostEvent::FileRetry { post, file } => {
                            let _ = root.update(cx, |r, cx| r.retry_file(&post, &file, cx));
                        }
                        next_posts::ctx::PostEvent::OpenChart { post, block } => {
                            let _ = root.update(cx, |r, cx| r.open_chart_window(r.thread_of_view(view), &post, &block, cx));
                        }
                        // VEL-181: an agent's form (form_panel.rs)
                        next_posts::ctx::PostEvent::Form(form) => {
                            let _ = root.update(cx, |r, cx| r.want_form(form, r.thread_of_view(view), cx));
                        }
                        // MB-1190: a command's card's Cancel or Try again (secret_form.rs)
                        next_posts::ctx::PostEvent::Command { post, act } => {
                            let _ = root.update(cx, |r, cx| r.command_act(&post, act, r.thread_of_view(view), cx));
                        }
                        // MB-1056: a sign-in card's Ask for a new link (writes.rs)
                        next_posts::ctx::PostEvent::AskNewLink { post, text } => {
                            let _ = root.update(cx, |r, cx| r.ask_new_link(r.thread_of_view(view), &post, &text, cx));
                        }
                        next_posts::ctx::PostEvent::Pressed => {
                            let _ = root.update(cx, |r, cx| {
                                r.press_wanted = Some(view);
                                cx.notify();
                            });
                        }
                        // a post's replies chip: its side thread inside the panel, as the frame draws
                        next_posts::ctx::PostEvent::OpenSide(post) => {
                            let _ = root.update(cx, |r, cx| {
                                if let Some(t) = r.current_thread() {
                                    r.side_wanted = Some((t, post, None));
                                    cx.notify();
                                }
                            });
                        }
                        next_posts::ctx::PostEvent::React { post, emoji } => {
                            let _ = root.update(cx, |r, cx| r.react(&post, &emoji, cx));
                        }
                        // dd-posts: a decision's option, a post's menu (post_writes.rs)
                        next_posts::ctx::PostEvent::Answer { post, option } => {
                            let _ = root.update(cx, |r, cx| r.answer_ask(&post, option, cx));
                        }
                        next_posts::ctx::PostEvent::Decide { post, approve } => {
                            let _ = root.update(cx, |r, cx| r.decide_permission(&post, approve, cx));
                        }
                        // dd-chips (VEL-102): a secret's chip (secret_keys.rs)
                        next_posts::ctx::PostEvent::Secret { post, name, act } => {
                            let _ = root.update(cx, |r, cx| r.secret_event(&post, &name, act, cx));
                        }
                        // dd-calls (VEL-109): the title bar's Call button, a call card's Join and Open (calls.rs)
                        next_posts::ctx::PostEvent::CallButton { at } => {
                            let _ = root.update(cx, |r, cx| r.call_button(r.thread_of_view(view), at, cx));
                        }
                        next_posts::ctx::PostEvent::JoinCall { call } => {
                            let _ = root.update(cx, |r, cx| r.card_join(&call, cx));
                        }
                        next_posts::ctx::PostEvent::OpenCall { call } => {
                            let _ = root.update(cx, |r, cx| r.card_open(&call, cx));
                        }
                        // VEL-145: a run's Stop above the reply box (thread_writes.rs)
                        next_posts::ctx::PostEvent::StopRun { thread, run } => {
                            let _ = root.update(cx, |r, cx| r.stop_run(&thread, &run, cx));
                        }
                        // VEL-145: a run row's terminal button: its agent's session, in a panel beside the thread
                        next_posts::ctx::PostEvent::OpenSession { handle } => {
                            let _ = root.update(cx, |r, cx| r.want_session(&handle, cx));
                        }
                        e @ (next_posts::ctx::PostEvent::Menu { .. } | next_posts::ctx::PostEvent::More { .. } | next_posts::ctx::PostEvent::Reactors { .. } | next_posts::ctx::PostEvent::Other { .. }) => {
                            let _ = root.update(cx, |r, cx| r.post_view_event(e, view, cx));
                        }
                        _ => {}
                    })
                });
                self.posts_view = Some(v);
                moved = true;
            }
            Some(v) if stale || self.posts_thread.as_deref() != Some(&id) => {
                moved = true;
                let same = self.posts_thread.as_deref() == Some(&id);
                // mid-draw: no notify (it would draw the posts again next frame); this frame draws them, below
                v.update(cx, |v, cx| {
                    if same {
                        v.reload_in_draw(cx)
                    } else {
                        v.open_in_draw(&id, cx)
                    }
                });
            }
            Some(_) => {}
        }
        // The reply box follows the thread once this frame is out: its draft and picker aren't what a click waits to see
        // (VEL-61: 0.66 ms of the click's frame on the Air). Keys typed after the click come after it.
        if self.reply_thread.as_deref() != Some(&id) {
            let (reply, target) = (self.reply.clone(), Target::thread(&id));
            cx.defer(move |cx| {
                let _s = gpui::frame_stats::span("posts_here: reply.open_quiet");
                reply.update(cx, |r, cx| r.open_quiet(target, cx));
            });
            self.reply_thread = Some(id.clone());
        }
        // just opened from the list: the "N new" line over the first post you hadn't read, and the thread opens there,
        // landed on (that post, else, opened by you, the newest: ThreadView.swift's markOpening). A post to land on,
        // below, wins.
        if let (Some((t, unread, asked)), Some(v)) = (self.opened_unread.take(), self.posts_view.clone()) {
            if t == id {
                v.update(cx, |v, _| v.opened_in_draw(unread, asked));
                moved = true;
            }
        }
        self.posts_thread = Some(id);
        if let (Some(ix), Some(v)) = (self.reveal_post.take(), self.posts_view.clone()) {
            v.update(cx, |v, _| v.land_in_draw(ix));
            moved = true;
        }
        // the post it landed on is the keys' pick: j and k go on from it (ThreadView.swift:1046)
        if let (true, Some(v)) = (moved, &self.posts_view) {
            let v = v.read(cx);
            if v.landed().is_some() {
                self.post_ix = v.selected();
            }
        }
        // the keys' mark on the selected post (the accent's row and bar, its chips) only while the posts have the keys
        // (ThreadView.swift:168's postsFocused): not while the reply box, the list, the sidebar, another panel or a screen
        // has them. The post stays selected, for when they come back.
        let keys_here = self.keys_in_posts(window);
        if let Some(v) = self.posts_view.clone()
            && v.update(cx, |v, _| v.set_keys_here_in_draw(keys_here))
        {
            moved = true;
        }
        // the post being edited in the reply box, marked in the accent so the edit line says which (loupe, 48484)
        let editing = self.reply.read(cx).editing().filter(|e| self.current_thread().as_deref() == Some(e.thread.as_str())).map(|e| e.post.clone());
        if let Some(v) = self.posts_view.clone()
            && v.update(cx, |v, _| v.set_editing_in_draw(editing))
        {
            moved = true;
        }
        // The posts are drawn again only when they change or the window refreshes, so a keystroke in the reply box no longer
        // draws the thread (VEL-56: typing's draw 12.8 ms to 6.6 ms). POINTMAN_NEXT_CACHE=0 turns it off. Pointed elsewhere
        // just now, they're drawn afresh in this very frame (VEL-61): changed mid-draw, a cached view would otherwise show
        // what it showed before (the last thread's posts) for a frame.
        static CACHE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        let cache = *CACHE.get_or_init(|| !std::env::var("POINTMAN_NEXT_CACHE").is_ok_and(|v| v == "0"));
        if let (true, Some(v)) = (moved, &self.posts_view) {
            window.redraw_in_this_frame(v.entity_id());
        }
        self.posts_view.clone().map(|v| {
            let v = gpui::AnyView::from(v);
            if cache { v.cached(gpui::StyleRefinement::default().size_full()) } else { v }
        })
    }

    /// the latency bench's wheel: scrolls the open thread's posts
    #[cfg(feature = "bench")]
    pub fn bench_scroll(&mut self, dy: f32, cx: &mut Context<Self>) {
        crate::warm::touch(); // as the wheel handler does
        if let Some(v) = self.posts_view.clone() {
            v.update(cx, |v, cx| v.scroll_by(px(dy), cx));
        }
    }

    /// the latency bench's pointer: moves it to `y` below the list's top, as the mouse-move handler does
    #[cfg(feature = "bench")]
    pub fn bench_hover(&mut self, y: f32, cx: &mut Context<Self>) {
        crate::warm::touch_pointer(); // as the mouse-move handler does
        if let Some(v) = self.posts_view.clone() {
            let vp = v.read(cx).list_viewport();
            let row = v.read(cx).hover_row(gpui::point(vp.center().x, vp.top() + px(y)));
            v.read(cx).hover_view().update(cx, |h, cx| h.set(row, cx));
        }
    }

    /// the latency bench: opens a thread's trace in the navigator
    #[cfg(feature = "bench")]
    pub fn bench_open_trace(&mut self, thread: &str, cx: &mut Context<Self>) {
        self.open_place(Place::Traces);
        if let Some(n) = self.traces.clone() {
            n.update(cx, |n, cx| n.open(thread, true, cx));
        }
    }

    /// the latency bench's wheel over the open trace: `by` rows down (up when negative)
    #[cfg(feature = "bench")]
    pub fn bench_trace_step(&mut self, by: isize, cx: &mut Context<Self>) {
        if let Some(n) = self.traces.clone() {
            let t = n.read(cx).trace().clone();
            t.update(cx, |t, cx| t.step(by, cx));
        }
    }

    /// The Files screen, once it's been shown.
    /// The Workflows panels' views, the focused panel's first: those open, not one closed and kept for Reopen.
    pub fn workflows_views(&self) -> Vec<Entity<next_workflows::WorkflowsView>> {
        let view = |p: &panels::Panel| if let panels::Panel::Workflows(v) = p { Some(v.clone()) } else { None };
        let mut all: Vec<_> = self.panels.focused_panel().and_then(view).into_iter().collect();
        let open = self.panels.tiles.leaves().into_iter().filter_map(|t| t.content.key().and_then(|k| self.panels.held.get(&k)));
        all.extend(open.filter_map(view).filter(|v| all.first() != Some(v)).collect::<Vec<_>>());
        all
    }

    /// The focused Workflows panel's view, else another's.
    pub fn workflows_view(&self) -> Option<Entity<next_workflows::WorkflowsView>> {
        self.workflows_views().into_iter().next()
    }

    pub fn files_view(&self) -> Option<Entity<next_files::FilesView>> {
        self.files.clone()
    }

    /// ⇧F on the selected post (LocalFiles.swift's show(post:)): the first of its files that's on this Mac, in Finder;
    /// else the status says why, and nothing opens.
    fn show_post_in_finder(&mut self, post: &next_board::Post) {
        use next_board::pb::__buffa::oneof::block::Family as F;
        let files: Vec<String> = post
            .blocks
            .iter()
            .filter_map(|b| match &b.family {
                Some(F::Files(f)) => Some(f.files.iter().filter_map(|x| x.file.as_option().map(|r| r.id.clone()))),
                _ => None,
            })
            .flatten()
            .collect();
        for id in &files {
            let here = {
                let b = self.board.borrow();
                b.file(id).and_then(|f| next_files::local::find(&*b, &f))
            };
            if let Some(p) = here
                && next_files::local::reveal(&p)
            {
                return;
            }
        }
        self.status = if files.is_empty() { "That post has no file" } else { "That post's file isn't on this Mac" }.into();
    }

    /// The column whose keys edge shows (and whose picked row has the accent): where the keys are, the sidebar or the
    /// list; none while the ⌘K bar has them, so the keys show in one place only (the bar's focus ring). Esc in the bar
    /// gives them back, edge and all. A search's pick keeps the accent while the bar has them (`search_pick_lit`).
    pub fn keys_edge(&self) -> Option<Area> {
        (!self.bar_has_keys && matches!(self.area, Area::Sidebar | Area::List)).then_some(self.area)
    }

    /// The open thread's posts have the keys (ThreadView.swift's postsFocused): the window's own handle has them, in the
    /// thread's panel, and no screen is up. The reply box, a side thread, a terminal or another panel with them, or the
    /// list or the sidebar, and they don't.
    fn keys_in_posts(&self, window: &Window) -> bool {
        self.area == Area::Thread
            && !self.shows_view()
            && self.focus.is_focused(window)
            && (self.panels.count() <= 1 || self.panels.active_tile() == Some(self.panels.tiles.focused))
    }

    /// the open thread's posts view, once one is drawn (what it shows: its text map, its status lines)
    pub fn posts_view(&self) -> Option<Entity<next_posts::ThreadView>> {
        self.posts_view.clone()
    }

    fn select_in_view(&mut self, ix: usize, cx: &mut Context<Self>) {
        if let Some(v) = self.posts_view.clone() {
            v.update(cx, |v, cx| v.select(Some(ix), cx));
        }
    }

    /// The item h/l ringed on the selected post, let go: the keys have left the posts.
    pub(crate) fn ring_off(&mut self, cx: &mut Context<Self>) {
        if let Some(v) = self.posts_view.clone() {
            v.update(cx, |v, cx| v.ring_off(cx));
        }
    }

    pub fn place_title(&self) -> String {
        match &self.place {
            Place::Inbox => "Inbox".into(),
            Place::NeedsYou => "Needs you".into(),
            Place::Threads => "Threads".into(),
            Place::Traces => "Traces".into(),
            Place::Telemetry => "Telemetry".into(),
            Place::Projects => "Projects".into(),
            Place::Files => "Files".into(),
            Place::Terminals => "Terminals".into(),
            Place::Project(k) => format!("{k} tasks"),
            Place::Channel(id) => self.board.borrow().channel(id).as_ref().map(next_board::title).unwrap_or_default(),
        }
    }
}

impl Screen for Root {
    fn rects(&self) -> Rects {
        self.rects.clone()
    }

    /// While the window's own handle has the keys, where they act (`area`): the sidebar, the thread list, or the open
    /// thread's posts (the panels'). A screen that has GPUI's focus itself (the reply box, a terminal, a view) says so
    /// instead; with neither, the tree's focus is Root's own top node, the window's root view (next-ui's fallback).
    fn focus(&self, window: &Window, cx: &App) -> Option<NodeId> {
        // the ⌘K bar has the keys (search.rs)
        if self.search.field.focus_handle(cx).is_focused(window) {
            return Some(NodeId(search::A_SEARCH_FIELD));
        }
        if !self.focus.is_focused(window) {
            return None;
        }
        let columns = !self.shows_view();
        Some(match self.area {
            Area::Sidebar if self.sidebar_shown => NodeId(A_SIDE),
            Area::List if self.list_shown() => NodeId(A_THREADS),
            Area::Thread if columns => self.panels_focus(),
            _ => NodeId(A_ROOT),
        })
    }

    fn fragment(&self, cx: &App) -> Fragment {
        let rects = self.rects.borrow();
        let mut nodes = vec![];
        let bounds = |id: u64, n: &mut Node| {
            if let Some(b) = rects.get(&id) {
                n.set_bounds(arect(*b));
            }
        };
        let visible = |base: u64, len: usize| -> Vec<usize> {
            let mut v: Vec<usize> = rects.keys().filter(|k| **k >= base && **k < base + 1_000_000).map(|k| (*k - base) as usize).filter(|i| *i < len).collect();
            v.sort();
            v
        };
        // the sidebar, while it's shown (⌘B)
        let side = if self.sidebar_shown { visible(A_SIDE_ROW, self.rows.len()) } else { vec![] };
        let pointed = self.area == Area::Sidebar && matches!(self.rows.get(self.cursor), Some(Row::Panel { .. }));
        for i in &side {
            let (role, label) = match &self.rows[*i] {
                Row::Item { title, badge, .. } | Row::Panel { title, badge, .. } => (Role::ListItem, badge.map_or(title.clone(), |n| format!("{title}, {n}"))),
                Row::Heading { title, folded, .. } => (Role::Button, format!("{title}, {}", if *folded { "folded" } else { "unfolded" })),
                Row::Label(t) => (Role::Label, t.clone()),
            };
            let mut n = Node::new(role);
            n.set_label(label);
            if matches!(self.rows[*i], Row::Item { .. } | Row::Panel { .. } | Row::Heading { .. }) {
                n.add_action(A11yAction::Click);
            }
            if matches!(&self.rows[*i], Row::Item { place: Place::Channel(_), .. } | Row::Heading { .. }) {
                n.add_action(A11yAction::ShowContextMenu);
            }
            // the row the keys are on when it's a panel row (Pinned, Machines: pointed at, not opened), else the open place's
            n.set_selected(if pointed { *i == self.cursor } else { self.rows[*i].place() == Some(&self.place) });
            bounds(A_SIDE_ROW + *i as u64, &mut n);
            nodes.push((NodeId(A_SIDE_ROW + *i as u64), n));
        }
        let mut sidebar = Node::new(Role::List);
        sidebar.set_label("Sidebar");
        let mut kids: Vec<NodeId> = side.iter().map(|i| NodeId(A_SIDE_ROW + *i as u64)).collect();
        if self.sidebar_shown {
            if let Some(id) = self.workspace_node(&mut nodes) {
                kids.insert(0, id);
            }
            // the footer: Mac online or offline (a button to Machines once this Mac's node is set up), live updates off
            let (online, live) = self.footer;
            let words = if online { "Mac online" } else { "Mac offline" };
            let mut mac = match &self.machine_here {
                Some(m) => {
                    let mut n = Node::new(Role::Button);
                    n.set_label(format!("{words}: {m} in Machines"));
                    n.add_action(A11yAction::Click);
                    n
                }
                None => {
                    let mut n = Node::new(Role::Label);
                    n.set_label(words);
                    n
                }
            };
            bounds(A_SIDE_MAC, &mut mac);
            nodes.push((NodeId(A_SIDE_MAC), mac));
            kids.push(NodeId(A_SIDE_MAC));
            if !live {
                let mut n = Node::new(Role::Label);
                n.set_label("Live updates unavailable: refreshing every few seconds");
                bounds(A_SIDE_LIVE, &mut n);
                nodes.push((NodeId(A_SIDE_LIVE), n));
                kids.push(NodeId(A_SIDE_LIVE));
            }
            // your avatar, with the Mac app's help words for it, where it goes in Next
            if let Some((name, handle)) = &self.me {
                let mut n = Node::new(Role::Button);
                n.set_label(format!("Signed in as {name} (@{handle}): Settings \u{203a} Account"));
                n.add_action(A11yAction::Click);
                bounds(A_SIDE_ME, &mut n);
                nodes.push((NodeId(A_SIDE_ME), n));
                kids.push(NodeId(A_SIDE_ME));
            }
            // dd-calls (VEL-109): the call bar over the foot, while you're in a call (calls.rs)
            kids.extend(self.call_bar_nodes(false, &mut nodes));
        }
        sidebar.set_children(kids);
        bounds(A_SIDE, &mut sidebar);
        if self.sidebar_shown {
            nodes.push((NodeId(A_SIDE), sidebar));
        }
        // the ⌘K bar: in the band over the thread, a screen's toolbar or the list column's top (search.rs)
        // folded to its button (a narrow band's, or the sidebar's): a button that gives it the keys
        let mut field = Node::new(if self.bar_folded { Role::Button } else { Role::SearchInput });
        field.set_label(search::PROMPT);
        if self.bar_folded {
            field.add_action(A11yAction::Click);
        } else {
            field.set_value(self.search.field.read(cx).value().to_string());
        }
        field.set_author_id("search-field");
        bounds(search::A_SEARCH_FIELD, &mut field);
        nodes.push((NodeId(search::A_SEARCH_FIELD), field));
        // the middle column and the reply box: not there while a trace, telemetry or projects view fills the window
        // (the middle column is, beside it, while the bar has words)
        let columns = !self.shows_view();
        let list_shown = self.list_shown();
        let mut threads = Node::new(Role::List);
        // while searching, Go to, the chips over the results and an open chip's menu (they go before the results), and
        // the key line (after them)
        let mut filters: Vec<NodeId> = vec![];
        let mut after: Vec<NodeId> = vec![];
        if self.search_shown() {
            // Go to's rows: where each goes, picked while the keys are on it, or the first while ↩ in the bar goes there
            let go: Vec<NodeId> = (0..self.search.go.len())
                .map(|i| search::A_SEARCH_GO + 1 + i as u64)
                .filter(|id| list_shown && rects.contains_key(id))
                .map(|id| {
                    let i = (id - search::A_SEARCH_GO - 1) as usize;
                    let item = &self.search.go[i];
                    let mut n = Node::new(Role::ListItem);
                    n.set_label(format!("{}, {}", item.title, item.detail));
                    n.set_selected(self.search.go_at == Some(i) || (self.search.go_at.is_none() && self.search.picked.is_none() && i == 0));
                    n.add_action(A11yAction::Click);
                    bounds(id, &mut n);
                    nodes.push((NodeId(id), n));
                    NodeId(id)
                })
                .collect();
            if !go.is_empty() {
                let mut n = Node::new(Role::List);
                n.set_label("Go to");
                n.set_children(go);
                bounds(search::A_SEARCH_GO, &mut n);
                nodes.push((NodeId(search::A_SEARCH_GO), n));
                filters.push(NodeId(search::A_SEARCH_GO));
            }
            if list_shown && rects.contains_key(&search::A_SEARCH_KEYS) {
                let mut n = Node::new(Role::Label);
                n.set_label(self.search_keys_words());
                bounds(search::A_SEARCH_KEYS, &mut n);
                nodes.push((NodeId(search::A_SEARCH_KEYS), n));
                after.push(NodeId(search::A_SEARCH_KEYS));
            }
            // the search's results in the middle column (search.rs)
            let hits = self.search.rows();
            let shown = if list_shown { visible(search::A_SEARCH_ROW, hits.len().min(search::ROWS_MAX)) } else { vec![] };
            for i in &shown {
                let mut n = Node::new(Role::ListItem);
                n.set_label(hits[*i].words());
                n.set_selected(self.search.picked == Some(*i));
                n.add_action(A11yAction::Click);
                bounds(search::A_SEARCH_ROW + *i as u64, &mut n);
                nodes.push((NodeId(search::A_SEARCH_ROW + *i as u64), n));
            }
            threads.set_label(if self.searching() { format!("Search: {} results", hits.len()) } else { "Jump To".to_string() });
            threads.set_children(shown.iter().map(|i| NodeId(search::A_SEARCH_ROW + *i as u64)).collect::<Vec<_>>());
            // the filter chips over them: buttons with the Mac app's identifiers (search-chip-from); one that's on is
            // selected and says what a press does, one with a menu says whether it's open (SearchChips' accessibility)
            if list_shown && self.searching() {
                let members = self.board.borrow().members();
                for (i, chip) in search::chips(&self.search.asked).into_iter().enumerate() {
                    let id = search::A_SEARCH_CHIP + i as u64;
                    if !rects.contains_key(&id) {
                        continue;
                    }
                    let (title, _, on, _) = chip.look(&members);
                    let mut n = Node::new(Role::Button);
                    n.set_label(title);
                    n.set_author_id(chip.id().to_string());
                    n.add_action(A11yAction::Click);
                    if on {
                        n.set_selected(true);
                    }
                    if matches!(chip, search::Chip::On(_)) {
                        n.set_description("Removes this filter");
                    }
                    if let search::Chip::Menu(m) = chip {
                        n.set_expanded(self.search.chip_menu == Some(m));
                    }
                    bounds(id, &mut n);
                    nodes.push((NodeId(id), n));
                    filters.push(NodeId(id));
                }
                // the open chip's menu, and the list beside its More or Robots row
                if let Some(m) = self.search.chip_menu.filter(|_| rects.contains_key(&search::A_SEARCH_MENU)) {
                    let rows = self.search_menu_rows(m);
                    let item = |id: u64, title: &str, nodes: &mut Vec<(NodeId, Node)>| {
                        let mut n = Node::new(Role::MenuItem);
                        n.set_label(title.to_string());
                        n.add_action(A11yAction::Click);
                        bounds(id, &mut n);
                        nodes.push((NodeId(id), n));
                        NodeId(id)
                    };
                    let mut kids = vec![];
                    for (k, row) in rows.iter().enumerate() {
                        let id = search::A_SEARCH_MENU + 1 + k as u64;
                        if !rects.contains_key(&id) {
                            continue;
                        }
                        let (search::MenuRow::Set(title, _) | search::MenuRow::Sub(title, ..)) = row;
                        kids.push(item(id, title, &mut nodes));
                        if let search::MenuRow::Sub(_, which, _) = row {
                            nodes.last_mut().expect("just pushed").1.set_expanded(self.search.chip_sub == Some(*which));
                        }
                    }
                    let mut menu = Node::new(Role::Menu);
                    menu.set_label(match m {
                        search::ChipMenu::From => "From",
                        search::ChipMenu::In => "In",
                        search::ChipMenu::Date => "Date",
                    });
                    menu.set_children(kids);
                    bounds(search::A_SEARCH_MENU, &mut menu);
                    nodes.push((NodeId(search::A_SEARCH_MENU), menu));
                    filters.push(NodeId(search::A_SEARCH_MENU));
                    if let Some(list) = self.search_beside(&rows).filter(|_| rects.contains_key(&search::A_SEARCH_BESIDE)) {
                        let kids: Vec<NodeId> = (0..list.len())
                            .map(|k| search::A_SEARCH_BESIDE + 1 + k as u64)
                            .filter(|id| *id < search::A_SEARCH_END && rects.contains_key(id))
                            .map(|id| item(id, &list[(id - search::A_SEARCH_BESIDE - 1) as usize].0, &mut nodes))
                            .collect();
                        let mut beside = Node::new(Role::Menu);
                        beside.set_label(if self.search.chip_sub == Some(search::ChipSub::Robots) { "Robots" } else { "More" });
                        beside.set_children(kids);
                        bounds(search::A_SEARCH_BESIDE, &mut beside);
                        nodes.push((NodeId(search::A_SEARCH_BESIDE), beside));
                        filters.push(NodeId(search::A_SEARCH_BESIDE));
                    }
                }
            }
        } else {
            let its = if columns { visible(A_THREAD_ROW, self.items.len()) } else { vec![] };
            for i in &its {
                let t = &self.items[*i];
                let mut n = Node::new(Role::ListItem);
                n.set_label(format!("{}{}", t.title, if t.unread > 0 { format!(", {} unread", t.unread) } else { String::new() }));
                n.set_description(t.sub.clone());
                n.set_selected(self.item_ix == Some(*i));
                n.add_action(A11yAction::Click);
                if t.thread.is_some() {
                    n.add_action(A11yAction::ShowContextMenu);
                }
                bounds(A_THREAD_ROW + *i as u64, &mut n);
                nodes.push((NodeId(A_THREAD_ROW + *i as u64), n));
            }
            threads.set_label(format!("{}: {} channels", self.place_title(), self.items.len()));
            threads.set_children(its.iter().map(|i| NodeId(A_THREAD_ROW + *i as u64)).collect::<Vec<_>>());
        }
        bounds(A_THREADS, &mut threads);
        if list_shown {
            nodes.push((NodeId(A_THREADS), threads));
        }
        // the divider beside the open thread, while a pane is there: how much of the column the pane takes
        let divider = columns && rects.contains_key(&A_DIVIDER);
        if divider {
            let mut n = Node::new(Role::Splitter);
            n.set_label("Divider between the channel and the terminal");
            n.set_numeric_value((self.pane_share() as f64 * 100.).round());
            n.set_min_numeric_value(0.);
            n.set_max_numeric_value(100.);
            n.set_numeric_value_step(layout::STEP as f64 * 100.);
            n.add_action(A11yAction::Increment);
            n.add_action(A11yAction::Decrement);
            bounds(A_DIVIDER, &mut n);
            nodes.push((NodeId(A_DIVIDER), n));
        }
        // the thread's More over it, and its menu while it's open
        let more = columns && rects.contains_key(&A_THREAD_MORE);
        if more {
            let mut n = Node::new(Role::Button);
            n.set_label("More");
            n.add_action(A11yAction::Click);
            if self.thread_menu {
                n.set_expanded(true);
            }
            bounds(A_THREAD_MORE, &mut n);
            nodes.push((NodeId(A_THREAD_MORE), n));
        }
        let menu_items: Vec<NodeId> = match self.open_thread_item().filter(|_| more && self.thread_menu) {
            Some(open) => self.thread_menu_items(open)
                .into_iter()
                .enumerate()
                .map(|(i, (title, _, _))| {
                    let id = A_THREAD_MORE + 1 + i as u64;
                    let mut n = Node::new(Role::MenuItem);
                    n.set_label(title);
                    n.add_action(A11yAction::Click);
                    bounds(id, &mut n);
                    nodes.push((NodeId(id), n));
                    NodeId(id)
                })
                .collect(),
            None => vec![],
        };
        drop(rects);
        let (panels, focus) = if columns { self.panel_nodes(&mut nodes, cx) } else { (None, None) };
        let mut root = Node::new(Role::Group);
        root.set_label(next_ui::APP_NAME);
        let mut kids = vec![];
        if self.sidebar_shown {
            kids.push(NodeId(A_SIDE));
        }
        kids.push(NodeId(search::A_SEARCH_FIELD));
        // dd-calls (VEL-109): the call's pill in the toolbar, while the sidebar is hidden (calls.rs)
        if !self.sidebar_shown && (list_shown || self.band_pill()) {
            kids.extend(self.call_bar_nodes(true, &mut nodes));
        }
        if list_shown {
            kids.extend(filters);
            kids.push(NodeId(A_THREADS));
            kids.extend(after);
        }
        kids.extend(panels);
        // VEL-105: Needs you's and the Inbox's cards, each with its buttons (approval_cards.rs)
        self.card_nodes(&mut nodes, &mut kids);
        if more {
            kids.push(NodeId(A_THREAD_MORE));
        }
        if !menu_items.is_empty() {
            let mut menu = Node::new(Role::Menu);
            menu.set_label("More");
            menu.set_children(menu_items);
            nodes.push((NodeId(A_THREAD_MORE + 9), menu));
            kids.push(NodeId(A_THREAD_MORE + 9));
        }
        if columns {
            self.side_nodes(&mut nodes, &mut kids, cx);
        }
        if divider {
            kids.push(NodeId(A_DIVIDER));
        }
        // Open a Reference…'s picker, over the window: its field has the focus
        let focus = match self.references_nodes(&mut nodes) {
            Some((picker, field)) => {
                kids.push(picker);
                Some(field)
            }
            None => focus,
        };
        // a New sheet, over the window: its field with the keys has the focus
        // (with no workspace yet it's all there is)
        if self.welcome {
            nodes.clear();
            kids.clear();
        }
        let focus = match self.sheet_nodes(&mut nodes, cx) {
            Some((sheet, field)) => {
                kids.push(sheet);
                Some(field)
            }
            None => focus,
        };
        // Keyboard Shortcuts' sheet, over the window, with the focus
        let focus = match self.keymap_nodes(&mut nodes) {
            Some(sheet) => {
                kids.push(sheet);
                Some(sheet)
            }
            None => focus,
        };
        kids.extend(self.hints_node(&mut nodes));
        // Undo's toast, at the window's foot
        if let Some(toast) = self.toast_nodes(&mut nodes) {
            kids.push(toast);
        }
        // Signed out's bar, under the toolbar (signed_out.rs)
        if let Some(bar) = self.signed_out_nodes(&mut nodes) {
            kids.push(bar);
        }
        // the updates prompt, over everything, with the focus
        let focus = match self.update_nodes(&mut nodes) {
            Some(prompt) => {
                kids.push(prompt);
                Some(prompt)
            }
            None => focus,
        };
        // a post's menu, over everything, its first item with the focus (post_writes.rs)
        let focus = self.post_menu_nodes(&mut nodes, &mut kids).or(focus);
        // an archived thread's bar, and a thread row's menu the same way (thread_writes.rs)
        let focus = self.lists_nodes(&mut nodes, &mut kids).or(focus);
        // dd-calls (VEL-109): Start a Call…'s picker, over the window, the row its cursor is on with the focus (calls.rs)
        let focus = self.call_start_nodes(&mut nodes, &mut kids).or(focus);
        root.set_children(kids);
        nodes.push((NodeId(A_ROOT), root));
        Fragment { root: NodeId(A_ROOT), nodes, focus }
    }

    fn act(&mut self, req: &ActionRequest, cx: &mut Context<Self>) -> bool {
        let id = req.target_node.0;
        let handled = match (req.action, id) {
            // the pane gets wider (increment) or narrower
            (A11yAction::Increment, A_DIVIDER) => {
                self.step_divider(layout::STEP, cx);
                true
            }
            (A11yAction::Decrement, A_DIVIDER) => {
                self.step_divider(-layout::STEP, cx);
                true
            }
            // the bar folded to its button: it takes the keys on the next draw, as ⌘K
            (A11yAction::Click, search::A_SEARCH_FIELD) if self.bar_folded => {
                self.search_wanted = true;
                true
            }
            // the thread's More: its menu opens or closes; an item of it runs on the next draw
            (A11yAction::Click, A_THREAD_MORE) => {
                self.thread_menu = !self.thread_menu;
                true
            }
            // a post menu's item: run on the next draw (post_writes.rs)
            (A11yAction::Click, i) if self.is_post_menu_item(i) => self.post_menu_press(i, cx),
            // dd-calls (VEL-109): Start a Call…'s rows, Start Call and Just Me; the call bar's buttons (calls.rs)
            (A11yAction::Click, i) if self.is_call_start_node(i) => self.call_start_press(i, cx),
            (A11yAction::Click, i) if next_call::bar::press(i).is_some() => self.call_bar_press(i, cx),
            // VEL-105: an approval's or a waiting device's button (approval_cards.rs)
            (A11yAction::Click, i) if self.is_card_node(i) => self.card_node_press(i),
            // a thread row's menu: Show Menu on a row opens it; its item runs on the next draw (thread_writes.rs)
            (A11yAction::Click, i) if self.is_lists_press(i) => self.lists_press(i, cx),
            (A11yAction::ShowContextMenu, i) if (A_THREAD_ROW..A_REPLY).contains(&i) => self.show_row_menu((i - A_THREAD_ROW) as usize, cx),
            (A11yAction::ShowContextMenu, i) if (A_SIDE_ROW..A_THREADS).contains(&i) => self.show_side_menu((i - A_SIDE_ROW) as usize, cx),
            (A11yAction::Click, i) if self.thread_menu && (A_THREAD_MORE + 1..A_THREAD_MORE + 9).contains(&i) => {
                let run = self.open_thread_item().and_then(|open| self.thread_menu_items(open).get((i - A_THREAD_MORE - 1) as usize).map(|x| x.1));
                self.thread_menu = false;
                self.thread_menu_deferred = run;
                run.is_some()
            }
            // a search chip, a row of its menu or of the list beside it: as a click (search.rs)
            (A11yAction::Click, i) if self.searching() && (search::A_SEARCH_CHIP..search::A_SEARCH_END).contains(&i) => self.search_press(i, cx),
            // a Go to row goes there on the next draw; a result opens, as a click on it (search.rs)
            (A11yAction::Click, i) if self.search_shown() && (search::A_SEARCH_GO + 1..search::A_SEARCH_KEYS).contains(&i) => self.search_go_press(i),
            (A11yAction::Click, i) if self.searching() && (search::A_SEARCH_ROW..search::A_SEARCH_IDS.end).contains(&i) => {
                self.area = Area::List;
                self.search_open((i - search::A_SEARCH_ROW) as usize, cx);
                true
            }
            (A11yAction::Click, A_SIDE_ME) if self.me.is_some() => {
                self.open_account(cx);
                true
            }
            (A11yAction::Click, workspaces::A_SIDE_WORKSPACE) if self.workspaces.current.is_some() => {
                self.open_workspaces(false, cx);
                true
            }
            (A11yAction::Click, A_SIDE_MAC) if self.machine_here.is_some() => {
                // Machines opens on the next draw, where there's a window
                self.deferred = Some(A_SIDE_MAC);
                true
            }
            (A11yAction::Click, i) if (A_SIDE_ROW..A_THREADS).contains(&i) => {
                let ix = (i - A_SIDE_ROW) as usize;
                self.cursor = ix;
                self.area = Area::Sidebar;
                let picking = self.panels.count() > 1 && self.panels.picking();
                if matches!(self.rows.get(ix), Some(Row::Panel { .. })) || (picking && matches!(self.rows.get(ix).and_then(Row::place), Some(Place::Channel(_)))) {
                    // its panel opens (a channel: in the empty panel with the focus) on the next draw, where there's a window
                    self.deferred = Some(i);
                } else {
                    self.open_row(ix);
                }
                true
            }
            (A11yAction::Click, i) if (A_THREAD_ROW..A_REPLY).contains(&i) && self.panels.count() > 1 && self.panels.picking() => self.panel_click(i),
            (A11yAction::Click, i) if (A_THREAD_ROW..A_REPLY).contains(&i) => {
                self.area = Area::List;
                self.open_item((i - A_THREAD_ROW) as usize);
                true
            }
            // a layout's button: its menu (the right-click's)
            (A11yAction::ShowContextMenu, i) if (panels::A_LAYOUT0..panels::A_LAYOUT0 + 9).contains(&i) => {
                self.show_layout_menu((i - panels::A_LAYOUT0) as usize, cx)
            }
            (A11yAction::Click, i) if (panels::A_PANEL0..panels::A_PANELS_END).contains(&i) => self.panel_click(i),
            (A11yAction::Click, i) if (panels::sides::A_SIDES..panels::sides::A_SIDES_END).contains(&i) => self.side_click(i),
            (A11yAction::Click, i) if (refs::A_REFS_ROW0..refs::A_REFS_ROW0 + 30).contains(&i) => self.references_click(i),
            (_, i) if (sheets::A_SHEET..sheets::A_SHEET_END).contains(&i) => self.sheet_act(req, cx),
            (A11yAction::Click, updates::A_UPDATE_OK) => self.update_click(cx),
            (A11yAction::Click, writes::A_TOAST_UNDO) => self.undo_pin(cx),
            (A11yAction::Click, signed_out::A_SIGNED_OUT_SIGN_IN) => self.signed_out_press(),
            (A11yAction::Click, keymap::A_KEYMAP_DONE) if self.keymap => {
                self.keymap = false;
                true
            }
            _ => false,
        };
        if handled {
            cx.notify();
        }
        handled
    }
}

/// Whether a text field has the focus: any of next-ui's TextInputs, wherever it's drawn, asked of the focus itself, so a
/// field added later is one too (VEL-148).
pub(crate) fn field_has_keys(window: &Window) -> bool {
    window.context_stack().iter().any(|c| c.contains("TextInput"))
}

/// Whether `stroke` is the focused text field's to type (VEL-148): a key with no ⌘ ⌃ ⌥ and not an F key, unless it's Esc,
/// ↩ or ⇥ (each field's own, which go on as they did) or the next step of a sequence of the window's (⌃W V).
fn typed_in_field(stroke: &Stroke, window_waiting: bool, window: &Window) -> bool {
    !stroke.is_command()
        && !stroke.is_function()
        && !matches!(stroke.key.as_str(), "escape" | "enter" | "tab")
        && !window_waiting
        && field_has_keys(window)
}

/// How far in from the band's right end the call's pill in it starts, in px: the end's padding, the thread's More, a gap
/// and the pill as last laid out (0: not yet). The ⌘K bar keeps as much room at each end (search::bar_room).
fn band_pill_end(rects: &Rects, rem: f32) -> f32 {
    rects.borrow().get(&next_call::bar::A_PILL).map_or(0., |b| f32::from(b.size.width) + (Space::M + THREAD_MORE_W + Space::S) * rem / 16.)
}

/// How far from the band's left edge the title in it ends, in px: 0 with no title (the thread's band, or no layout yet).
fn band_title(band: Option<Bounds<gpui::Pixels>>, title: Option<Bounds<gpui::Pixels>>) -> f32 {
    match (band, title) {
        (Some(b), Some(t)) => f32::from(t.right() - b.left()).max(0.),
        _ => 0.,
    }
}

/// a post's number, as a link writes it (post_5401: 5401)
fn number(post: &str) -> &str {
    post.rsplit('_').next().unwrap_or(post)
}

/// What the status says for a link to a post core hasn't for you, in the Mac app's words (AppModel.place(of:))
fn gone_post(post: &str) -> String {
    format!("Post {} isn't there: it was deleted, or isn't yours to see", number(post))
}

/// The panel a Today ring opens (TodayView.follow's `go`): Needs you's ring the Needs you panel, Asked's the Inbox (its
/// Asked of you first).
fn today_panel(link: &str) -> Option<sidebar::SidePanel> {
    match link.strip_prefix("messageboard://").or(link.strip_prefix("pointman://"))? {
        "inbox" => Some(sidebar::SidePanel::NeedsYou),
        // Asked of you is the Inbox's first group (MB-849)
        "asked" => Some(sidebar::SidePanel::Inbox),
        _ => None,
    }
}

/// dd-tasks (VEL-149): every text input against every key typed without ⌘ ⌥ ⌃ (a child of this module: it reaches the
/// window's fields)
#[cfg(test)]
#[path = "typing_sweep.rs"]
mod typing_sweep;

/// VEL-156: a decision clicked from Today, or from a ring's panel, lands on its post (its side thread's too)
#[cfg(test)]
#[path = "decision_jumps.rs"]
mod decision_jumps;

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{Keystroke, TestAppContext};
    use next_board::ListLoad;

    fn ids(cx: &mut gpui::VisualTestContext, window: gpui::WindowId) -> Vec<u64> {
        cx.update(|_, cx| a11y::nodes(cx, window).iter().map(|(id, _)| id.0).collect())
    }

    /// VEL-73 and VEL-74 through the window, on a thread at its newest (as every thread opens): the pointer on the
    /// newest post, with no scroll, shows its quick reactions; 👍 there puts yours on the post and the board asks core as
    /// Swift does; 👍 again takes it off; one core turns down goes back, the status line saying why in core's words.
    /// Before, nothing hovered at the newest until a scroll, and a tapped reaction went nowhere, saying nothing.
    #[gpui::test]
    fn at_the_newest_the_pointer_shows_the_quick_reactions_and_a_tap_reacts(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "day"));
        let fixture = std::rc::Rc::new(std::cell::RefCell::new(next_board::FixtureBoard::new()));
        let board: SharedBoard = fixture.clone();
        let (root, cx) = cx.add_window_view(|window, cx| {
            next_ui::a11y::attach_untethered(window, cx, next_ui::APP_NAME);
            Root::new(board, Settings::default(), window, cx)
        });
        cx.simulate_resize(gpui::size(px(1400.), px(900.)));
        let draw = |cx: &mut gpui::VisualTestContext| {
            cx.run_until_parked();
            cx.update(|window, cx| window.draw(cx).clear());
            cx.run_until_parked();
        };
        draw(cx);
        root.update(cx, |r, _| r.open_thread_by_id("ch_28818"));
        draw(cx);
        let posts = root.read_with(cx, |r, _| r.posts_view.clone()).expect("the thread's posts");
        let (foot, newest) = posts.read_with(cx, |v, _| {
            let vp = v.list_viewport();
            (gpui::point(vp.center().x, vp.bottom() - px(12.)), v.posts().last().expect("posts").id.clone())
        });
        cx.simulate_mouse_move(foot, None, gpui::Modifiers::none());
        draw(cx);
        let row = posts.read_with(cx, |v, cx| v.hover_view().read(cx).row().map(|r| r.post.clone()));
        assert_eq!(row, Some(newest.clone()), "the newest post hovered, with no scroll");
        let mine = |b: &next_board::FixtureBoard| {
            next_board::reactions::mine(&next_board::Board::activity(b, "ch_28818"), &newest, "👍", &next_board::pb::MemberRef { name: "james".into(), ..Default::default() })
        };
        let tap = |cx: &mut gpui::VisualTestContext| {
            let at = cx.debug_bounds("hover-react-👍").expect("its quick reactions").center();
            cx.simulate_click(at, gpui::Modifiers::none());
            draw(cx);
        };
        tap(cx);
        assert!(mine(&fixture.borrow()), "yours on it");
        assert_eq!(fixture.borrow().acts().last(), Some(&format!("CreateReaction {newest} 👍")));
        tap(cx);
        assert!(!mine(&fixture.borrow()), "off again");
        assert_eq!(fixture.borrow().acts().last(), Some(&format!("DeleteReaction {newest} 👍")));
        // turned down: shown, then put back at the next poll, saying why
        fixture.borrow_mut().refuse_writes(Some("not in this thread"));
        tap(cx);
        assert!(mine(&fixture.borrow()), "shown before core's answer");
        root.update(cx, |r, cx| r.sync_board(cx));
        draw(cx);
        assert!(!mine(&fixture.borrow()), "put back");
        assert_eq!(root.read_with(cx, |r, _| r.status.clone()), "Couldn't react: not in this thread");
    }

    /// A thread row under the pointer shows its number and counts (ThreadListView.swift:418, showsDetails = hovering ||
    /// selected), from the row's own hover kept on Root. Moving from row to row draws each frame without a panic: the
    /// details were a group_hover style before, and gpui works a style out again between prepaint and paint.
    #[gpui::test]
    fn the_thread_row_under_the_pointer_shows_its_details(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "day"));
        let (root, cx) = cx.add_window_view(|window, cx| {
            next_ui::a11y::attach_untethered(window, cx, next_ui::APP_NAME);
            Root::new(next_board::fixture(), Settings::default(), window, cx)
        });
        let draw = |cx: &mut gpui::VisualTestContext| {
            cx.run_until_parked();
            cx.update(|window, cx| window.draw(cx).clear());
            cx.run_until_parked();
        };
        root.update(cx, |r, _| r.open_place(Place::Inbox));
        assert!(root.read_with(cx, |r, _| r.items.len() >= 3), "the Inbox's rows");
        draw(cx);
        let row = |cx: &mut gpui::VisualTestContext, ix: u64| root.read_with(cx, |r, _| r.rects.borrow().get(&(A_THREAD_ROW + ix)).copied()).expect("the row");
        assert_eq!(root.read_with(cx, |r, _| r.hovered_item), None);
        // the middle column is a cached view: a row's hover has to change its signature, or the details never draw
        let sig = |cx: &mut gpui::VisualTestContext| root.read_with(cx, |r, _| r.list_sig());
        let mut was = sig(cx);
        for ix in [1usize, 2, 1] {
            let at = row(cx, ix as u64).center();
            cx.simulate_mouse_move(at, None, gpui::Modifiers::none());
            draw(cx);
            assert_eq!(root.read_with(cx, |r, _| r.hovered_item), Some(ix), "row {ix} under the pointer");
            let now = sig(cx);
            assert_ne!(now, was, "row {ix}'s hover redraws the column");
            was = now;
        }
        // off the list: no row's details
        cx.simulate_mouse_move(gpui::point(gpui::px(1.), gpui::px(1.)), None, gpui::Modifiers::none());
        draw(cx);
        assert_eq!(root.read_with(cx, |r, _| r.hovered_item), None, "off the rows");
        assert_ne!(sig(cx), was, "and its going redraws it");
    }

    fn list_window(cx: &mut TestAppContext, board: SharedBoard) -> (Entity<Root>, &mut gpui::VisualTestContext) {
        cx.update(|cx| next_theme::install(cx, "day"));
        cx.add_window_view(|window, cx| {
            next_ui::a11y::attach_untethered(window, cx, next_ui::APP_NAME);
            Root::new(board, Settings::default(), window, cx)
        })
    }

    fn list_draw(cx: &mut gpui::VisualTestContext) {
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear());
        cx.run_until_parked();
    }

    /// A row's second line: its newest post as "Airlane: Notarised and live.", as one plain line.
    #[gpui::test]
    fn a_rows_second_line_says_who_said_its_last_post(cx: &mut TestAppContext) {
        let board = next_board::fixture();
        let (root, cx) = list_window(cx, board.clone());
        let line = |cx: &mut gpui::VisualTestContext, t: &str| {
            root.update(cx, |r, _| r.open_place(Place::Channel(t.into())));
            root.read_with(cx, |r, _| r.items.iter().find(|i| i.thread.as_deref() == Some(t)).map(|i| i.sub.clone())).expect("its row")
        };
        assert_eq!(line(cx, "ch_31001"), "Airlane: Notarised and live.");
        assert!(board.borrow_mut().reply("ch_31002", "**In** Settings, under Nodes.\nMore to come.").is_some());
        assert_eq!(line(cx, "ch_31002"), "You: In Settings, under Nodes.", "yours, its first line, plain");
        list_draw(cx);
    }

    /// MB-821: a channel has no list of its own. Picking it opens its posts beside the sidebar, the keys go to them, and
    /// back left to the sidebar; Today and the Inbox keep their list.
    #[gpui::test]
    fn a_channel_opens_beside_the_sidebar_with_no_list(cx: &mut TestAppContext) {
        let (root, cx) = list_window(cx, next_board::fixture());
        assert!(!root.read_with(cx, |r, _| r.list_shown()), "Today is a panel (VEL-208): no list");
        root.update(cx, |r, _| r.open_channel_by_id("ch_31002"));
        list_draw(cx);
        root.read_with(cx, |r, _| {
            assert!(!r.list_shown());
            assert_eq!(r.current_thread().as_deref(), Some("ch_31002"), "its posts are open");
            assert_eq!(r.rows[r.cursor].place(), Some(&Place::Channel("ch_31002".into())), "picked in the sidebar");
            assert_eq!(r.beside_sidebar(), Area::Thread);
        });
        root.update(cx, |r, _| r.area = Area::Sidebar);
        let run = |cx: &mut gpui::VisualTestContext, id: &str| cx.update(|window, cx| root.update(cx, |r, cx| r.run(id, window, cx)));
        run(cx, "focus.threads");
        assert_eq!(root.read_with(cx, |r, _| r.area), Area::Thread, "with no list, its posts");
        root.update(cx, |r, _| r.open_place(Place::Inbox));
        assert!(root.read_with(cx, |r, _| r.list_shown()), "the Inbox has its list");
    }

    /// Threads (MB-972): the threads you follow; picking one opens its channel with the thread beside it, and the list and
    /// its pick stay through the board changing.
    #[gpui::test]
    fn threads_lists_what_you_follow_and_opens_it_beside_its_channel(cx: &mut TestAppContext) {
        let board = next_board::fixture();
        for root in ["post_37436", "post_30065"] {
            board.borrow_mut().follow(root, true).expect("followed");
        }
        let (root, cx) = list_window(cx, board.clone());
        root.update(cx, |r, _| r.open_place(Place::Threads));
        let rows = |cx: &mut gpui::VisualTestContext| root.read_with(cx, |r, _| r.items.iter().filter_map(|i| i.root.clone()).collect::<Vec<_>>());
        let all = rows(cx);
        assert_eq!(all.len(), 2, "{all:?}");
        assert!(root.read_with(cx, |r, _| r.list_shown() && r.item_ix.is_none()), "nothing opens until it's picked");
        let ix = all.iter().position(|r| r == "post_37436").unwrap();
        root.update(cx, |r, _| r.open_item(ix));
        assert_eq!(root.read_with(cx, |r, _| r.side_wanted.clone()), Some(("ch_28818".into(), "post_37436".into(), None)));
        list_draw(cx);
        assert_eq!(root.read_with(cx, |r, _| (r.place.clone(), r.current_thread())), (Place::Threads, Some("ch_28818".into())));
        board.borrow_mut().create_channel("another", None).unwrap();
        root.update(cx, |r, cx| r.sync_board(cx));
        assert_eq!(root.read_with(cx, |r, _| r.item_ix), Some(ix), "the pick stays, by its thread");
        list_draw(cx);
        // to a screen and back (VEL-185): still picked, its channel's posts there, the thread beside it left as it was
        root.update(cx, |r, _| r.open_place(Place::Files));
        list_draw(cx);
        root.update(cx, |r, _| r.open_place(Place::Threads));
        root.read_with(cx, |r, _| {
            assert_eq!((r.item_ix, r.current_thread(), r.side_wanted.clone()), (Some(ix), Some("ch_28818".into()), None));
            assert_eq!(r.posts.len(), board.borrow().post_count("ch_28818"));
        });
    }

    /// A channel the board hasn't yet (a link's): it opens when core says what it is.
    #[gpui::test]
    fn a_channel_that_comes_later_opens_when_its_here(cx: &mut TestAppContext) {
        let fixture = std::rc::Rc::new(std::cell::RefCell::new(next_board::FixtureBoard::new()));
        fixture.borrow_mut().threads_later = vec!["ch_32002".into()];
        let board: next_board::SharedBoard = fixture.clone();
        let (root, cx) = list_window(cx, board);
        root.update(cx, |r, _| r.open_place(Place::Channel("ch_32002".into())));
        assert_eq!(root.read_with(cx, |r, _| r.current_thread()), None, "not here yet");
        fixture.borrow_mut().threads_later.clear();
        next_board::Board::create_channel(&mut *fixture.borrow_mut(), "another", None).unwrap();
        root.update(cx, |r, cx| r.sync_board(cx));
        assert_eq!(root.read_with(cx, |r, _| r.current_thread()).as_deref(), Some("ch_32002"));
    }

    /// Mark All Read (ThreadListView.swift:102): every thread in the list with something new is read; with nothing new
    /// it does nothing.
    #[gpui::test]
    fn mark_all_read_reads_every_thread_in_the_list(cx: &mut TestAppContext) {
        let (root, cx) = list_window(cx, next_board::fixture());
        let unread = |cx: &mut gpui::VisualTestContext| {
            root.update(cx, |r, _| r.open_place(Place::Inbox));
            root.read_with(cx, |r, _| r.items.iter().filter(|i| i.unread > 0).count())
        };
        assert!(unread(cx) > 0, "the fixture's Inbox has something new");
        let run = |cx: &mut gpui::VisualTestContext| cx.update(|window, cx| root.update(cx, |r, cx| r.run("list.mark_all_read", window, cx)));
        assert!(run(cx));
        assert_eq!(unread(cx), 0);
        assert!(!run(cx), "nothing left to mark");
    }

    /// Inbox and Needs you as panels (MainWindow.swift:733-743): a row per thread, saying why it's there as InboxWhy
    /// words it (a direct message, a mention of you, else new; Needs you's all waiting on you), where, who said its last
    /// post and what, with the thread's number as Swift's Text prints it. The window's panels show the board as it is:
    /// launching opens Today's first thread and reads it, so that one has left both lists.
    #[gpui::test]
    fn the_inbox_and_needs_you_panels_say_why_each_thread_is_there(cx: &mut TestAppContext) {
        use super::list_panels::{PanelRow, Which};
        // the rows as a panel makes them, from a board nothing has opened yet
        let board = next_board::fixture();
        let rows = |which: Which| -> Vec<PanelRow> {
            let b = board.borrow();
            let threads = match which {
                Which::Inbox => b.inbox(),
                Which::NeedsYou => b.needs_you(),
            };
            let mut rows: Vec<PanelRow> = threads.iter().map(|t| PanelRow::of(t, which, &*b)).collect();
            rows.sort_by(|a, b| a.thread.cmp(&b.thread));
            rows
        };
        let inbox = rows(Which::Inbox);
        let said: Vec<(&str, String, &str)> = inbox.iter().map(|r| (r.thread.as_str(), r.kind(), r.symbol())).collect();
        assert_eq!(
            said,
            vec![
                ("ch_17421", "New".to_string(), "tray.fill"),
                ("ch_28818", "Mentioned you".to_string(), "at"),
                ("ch_31001", "New".to_string(), "tray.fill"),
                ("ch_35001", "Direct message".to_string(), "bubble.left.fill"),
            ],
            "the fixture's threads with something new"
        );
        let row = |id: &str| inbox.iter().find(|r| r.thread == id).unwrap().clone();
        let release = row("ch_31001");
        assert_eq!((release.name.as_str(), release.agent, release.words.as_str()), ("Airlane", true, "Notarised and live."), "an agent's face");
        let dm = row("ch_35001");
        assert_eq!((dm.name.as_str(), dm.agent, dm.words.as_str(), dm.place.as_str()), ("James Briggs", false, "Thanks.", "DM"), "a person's face");
        assert_eq!(row("ch_28818").number(), "#28,818");
        assert_eq!(row("ch_31001").number(), "#31,001");

        let needs: Vec<(String, &str, String)> = rows(Which::NeedsYou).into_iter().map(|r| (r.thread, r.why, r.place)).collect();
        assert_eq!(needs, vec![("ch_28818".into(), "needs", String::new()), ("ch_35001".into(), "needs", "DM".into())]);

        // launched, the window opens Today (Needs you's threads) on its first, Planning, and reads it; the fixture has
        // core's items, so the panels have a row per item in place of these (notify.rs), which reading a thread
        // doesn't take off, as core's inbox keeps them
        let (root, cx) = list_window(cx, board.clone());
        assert_eq!(root.read_with(cx, |r, _| r.current_thread()).as_deref(), Some("ch_28818"), "Today's first thread open");
        let items = |rows: Vec<PanelRow>| rows.iter().all(|r| r.item.is_some()) && !rows.is_empty();
        assert!(items(root.read_with(cx, |r, _| r.panel_rows(Which::Inbox))), "the Inbox's rows are items");
        assert!(items(root.read_with(cx, |r, _| r.panel_rows(Which::NeedsYou))), "and Needs you's");
    }

    /// Each list panel keeps its own state by its panel's key (For you or Pinned, the picked row), the Pinned list made
    /// the first time it's shown, until the panel closes.
    #[gpui::test]
    fn a_list_panel_keeps_its_own_state_until_it_closes(cx: &mut TestAppContext) {
        let (root, cx) = list_window(cx, next_board::fixture());
        root.update(cx, |r, cx| {
            r.inbox_panel("panel:2", cx);
            r.needs_you_panel("panel:3", cx);
            assert!(!r.list_panels["panel:2"].pinned, "the Inbox opens on For you");
            assert!(r.list_panels["panel:2"].pins.is_none(), "no Pinned list until it's shown");
            r.list_panels.get_mut("panel:2").unwrap().pinned = true;
            r.inbox_panel("panel:2", cx);
            assert!(r.list_panels["panel:2"].pins.is_some(), "Pinned shows the Pinned list");
            r.drop_list_panel("panel:2");
            assert!(!r.list_panels.contains_key("panel:2"), "gone with its panel");
            assert!(r.list_panels.contains_key("panel:3"), "the other panel's stays");
        });
    }

    /// VEL-44: the board's mode stays on the status line whenever nothing else is said there.
    #[gpui::test]
    fn the_status_line_keeps_the_boards_mode_between_other_lines(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "day"));
        let (root, cx) = cx.add_window_view(|window, cx| Root::new(next_board::fixture(), next_theme::settings::Settings::default(), window, cx));
        assert_eq!(root.read_with(cx, |r, _| r.status_line()), "Pointman");
        root.update(cx, |r, _| r.mode = Some("Read-only: delta.pointman.network".into()));
        assert_eq!(root.read_with(cx, |r, _| r.status_line()), "Read-only: delta.pointman.network");
        root.update(cx, |r, _| r.status = "Not sent: Next is read-only (your post)".into());
        assert_eq!(root.read_with(cx, |r, _| r.status_line()), "Not sent: Next is read-only (your post)");
        root.update(cx, |r, _| r.status.clear());
        assert_eq!(root.read_with(cx, |r, _| r.status_line()), "Read-only: delta.pointman.network", "back once it's said");
    }

    /// VEL-183: opened from the Inbox's list, an unread thread is read and leaves it, and stays open, J and K
    /// stepping through its posts. It closed as the board was next looked at, its posts still drawn, with no keys.
    #[gpui::test]
    fn a_thread_read_in_the_inbox_stays_open_and_keeps_its_keys(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "day"));
        let fixture = std::rc::Rc::new(std::cell::RefCell::new(next_board::FixtureBoard::new()));
        let board: next_board::SharedBoard = fixture.clone();
        let (root, cx) = cx.add_window_view(|window, cx| Root::new(board.clone(), next_theme::settings::Settings::default(), window, cx));
        cx.update(|window, cx| window.draw(cx).clear());
        let thread = read_in_the_inbox(&root, &fixture, cx);
        let last = board.borrow().posts(&thread).len() - 1;
        assert!(last > 0, "posts to step through");
        assert!(press(&root, cx, "k"), "k: its newest, picked first or stepped from");
        assert!(press(&root, cx, "k"));
        let from = root.read_with(cx, |r, _| r.post_ix).expect("a post picked");
        assert!(from < last, "up it");
        assert!(press(&root, cx, "j"));
        assert_eq!(root.read_with(cx, |r, _| r.post_ix), Some(from + 1), "j: down its posts");
    }

    /// VEL-207 (James [80945]): a side thread opened with another channel than its first post's (a link copied where it
    /// showed, a mention, an Inbox row) names its post's own channel: its header said "in nic" over Bug megathread's post.
    #[gpui::test]
    fn a_side_thread_names_its_first_posts_own_channel(cx: &mut TestAppContext) {
        use next_board::Board as _;
        cx.update(|cx| next_theme::install(cx, "night"));
        let fixture = std::rc::Rc::new(std::cell::RefCell::new(next_board::FixtureBoard::new()));
        let (own, root_post, other) = {
            let mut b = fixture.borrow_mut();
            let own = "ch_28818".to_string();
            let post = b.posts(&own).last().expect("a post").id.clone();
            b.add_side(&own, &post, 2, "james", |i| format!("reply {i}"));
            let other = b.channels().into_iter().map(|c| c.id).find(|c| *c != own).expect("another channel");
            (own, post, other)
        };
        let board: next_board::SharedBoard = fixture.clone();
        let (root, cx) = cx.add_window_view(|window, cx| Root::new(board.clone(), next_theme::settings::Settings::default(), window, cx));
        cx.update(|window, cx| window.draw(cx).clear());
        root.update_in(cx, |r, window, cx| r.open_side(&other, &root_post, None, panels::SidePlace::Panel, false, window, cx));
        cx.update(|window, cx| window.draw(cx).clear());
        let sides: Vec<String> = root.read_with(cx, |r, _| {
            r.panels.held.values().filter_map(|p| match p { panels::Panel::Side(s) => Some(s.thread.clone()), _ => None }).chain(r.panels.inside.values().map(|s| s.thread.clone())).collect()
        });
        assert_eq!(sides, vec![own.clone()], "its post's own channel, not {}", other);
        // and the post's link names it too
        let link = root.read_with(cx, |r, _| r.post_link(&other, &root_post));
        assert!(link.starts_with("pointman://channel/28818"), "{link}");
    }

    /// And a side thread inside its panel stays with it, with the keys: J and K step through its posts.
    #[gpui::test]
    fn a_side_thread_stays_open_in_a_thread_read_in_the_inbox(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "day"));
        use next_board::Board as _;
        let fixture = std::rc::Rc::new(std::cell::RefCell::new(next_board::FixtureBoard::new()));
        let post = {
            let mut b = fixture.borrow_mut();
            // Planning, Today's first, which the window reads as it opens, isn't in the Inbox: Updates is its first
            b.leave_inbox("ch_28818");
            let post = b.posts("ch_17421").last().expect("a post").id.clone();
            b.add_side("ch_17421", &post, 2, "james", |i| format!("reply {i}"));
            post
        };
        let board: next_board::SharedBoard = fixture.clone();
        let (root, cx) = cx.add_window_view(|window, cx| Root::new(board.clone(), next_theme::settings::Settings::default(), window, cx));
        cx.update(|window, cx| window.draw(cx).clear());
        // opened, its side thread inside, before the board's next looked at: core's answer takes it out of the list then
        let thread = root.update_in(cx, |r, window, cx| {
            assert!(r.run("go.inbox", window, cx) && r.run("list.first", window, cx));
            let thread = r.current_thread().expect("the Inbox's first thread");
            assert_eq!(thread, "ch_17421");
            r.open_side(&thread, &post, None, panels::SidePlace::Inside, false, window, cx);
            thread
        });
        cx.update(|window, cx| window.draw(cx).clear());
        fixture.borrow_mut().leave_inbox(&thread);
        look_again(&root, cx);
        cx.update(|window, cx| window.draw(cx).clear());
        root.read_with(cx, |r, _| {
            assert!(r.items.iter().all(|i| i.thread.as_deref() != Some(thread.as_str())), "read, it isn't in the Inbox now");
            let inside: Vec<&str> = r.panels.inside.values().map(|s| s.root.as_str()).collect();
            assert_eq!(inside, [post.as_str()], "its side thread stays");
        });
        let picked = |cx: &mut gpui::VisualTestContext| root.read_with(cx, |r, cx| r.keyed_side().and_then(|(_, s)| s.posts.read(cx).selected()));
        assert_eq!(picked(cx), Some(2), "with the keys, on its newest");
        assert!(press(&root, cx, "k"));
        assert_eq!(picked(cx), Some(1), "k: up it");
        assert!(press(&root, cx, "j"));
        assert_eq!(picked(cx), Some(2), "j: down it");
    }

    /// VEL-185: the Inbox's first thread opened and read, with a side thread inside its panel, then `go` (⌘R, or to a
    /// screen and back): it's still open, with its side thread, and no other thread was read. The Inbox's next unread one
    /// opened in its place, read though nobody had picked it, and the side thread closed.
    fn the_inbox_keeps_its_thread(cx: &mut TestAppContext, go: impl Fn(&mut Root, &mut Window, &mut Context<Root>)) {
        cx.update(|cx| next_theme::install(cx, "day"));
        use next_board::Board as _;
        let mut posts = std::collections::HashMap::new();
        let fixture = std::rc::Rc::new(std::cell::RefCell::new(next_board::FixtureBoard::new()));
        {
            let mut b = fixture.borrow_mut();
            for t in b.inbox() {
                let post = b.posts(&t.id).last().expect("a post").id.clone();
                b.add_side(&t.id, &post, 2, "james", |i| format!("reply {i}"));
                posts.insert(t.id, post);
            }
        }
        let board: next_board::SharedBoard = fixture.clone();
        let (root, cx) = cx.add_window_view(|window, cx| Root::new(board.clone(), next_theme::settings::Settings::default(), window, cx));
        cx.update(|window, cx| window.draw(cx).clear());
        let thread = read_in_the_inbox(&root, &fixture, cx);
        let post = posts[&thread].clone();
        root.update_in(cx, |r, window, cx| r.open_side(&thread, &post, None, panels::SidePlace::Inside, false, window, cx));
        cx.update(|window, cx| window.draw(cx).clear());
        let unread = |cx: &mut gpui::VisualTestContext| cx.update(|_, _| board.borrow().inbox().iter().map(|t| (t.id.clone(), t.unread)).collect::<Vec<_>>());
        let before = unread(cx);
        assert!(!before.is_empty(), "other threads unread in the Inbox");
        // and drawn and polled each time, as the window is
        let turn = |cx: &mut gpui::VisualTestContext| {
            root.update(cx, |r, cx| r.sync_board(cx));
            cx.update(|window, cx| window.draw(cx).clear());
        };
        root.update_in(cx, |r, window, cx| go(r, window, cx));
        turn(cx);
        if root.read_with(cx, |r, _| r.shows_view()) {
            root.read_with(cx, |r, _| {
                assert_eq!(r.window_thread().as_deref(), Some(thread.as_str()), "the thread its panels come back on");
                assert!(r.keyed_side().is_none(), "a hidden side thread has no keys");
            });
            assert_eq!(unread(cx), before, "none read by going to the screen");
            root.update_in(cx, |r, window, cx| go(r, window, cx));
            turn(cx);
        }
        root.read_with(cx, |r, _| {
            assert_eq!((r.place.clone(), r.current_thread(), r.item_ix), (Place::Inbox, Some(thread.clone()), None), "still open beside the Inbox");
            assert_eq!(r.posts.len(), board.borrow().post_count(&thread), "its posts are there");
            let inside: Vec<&str> = r.panels.inside.values().map(|s| s.root.as_str()).collect();
            assert_eq!(inside, [post.as_str()], "with its side thread");
        });
        assert_eq!(unread(cx), before, "no other thread read");
    }

    #[gpui::test]
    fn reload_keeps_the_inboxs_open_thread(cx: &mut TestAppContext) {
        the_inbox_keeps_its_thread(cx, |r, window, cx| assert!(r.run("view.refresh", window, cx)));
    }

    #[gpui::test]
    fn back_from_files_by_a_panel_the_inboxs_thread_is_still_open(cx: &mut TestAppContext) {
        the_inbox_keeps_its_thread(cx, |r, window, cx| match r.shows_view() {
            false => r.open_place(Place::Files),
            true => r.open_side_panel(sidebar::SidePanel::Pinned, window, cx),
        });
    }

    #[gpui::test]
    fn back_from_files_by_its_row_the_inboxs_thread_is_still_open(cx: &mut TestAppContext) {
        the_inbox_keeps_its_thread(cx, |r, window, cx| match r.shows_view() {
            false => r.open_place(Place::Files),
            true => assert!(r.run("go.inbox", window, cx)),
        });
    }

    /// VEL-197: a row opened in the Inbox stays in its list, read, as core keeps it: j goes on from it to the next row,
    /// not back to the first. The one before the last, so there's a next row whether or not the thread the window read
    /// as it opened is still in the list.
    #[gpui::test]
    fn j_goes_on_from_a_row_read_in_the_inbox(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "day"));
        let board = next_board::fixture();
        let (root, cx) = cx.add_window_view(|window, cx| Root::new(board.clone(), next_theme::settings::Settings::default(), window, cx));
        cx.update(|window, cx| window.draw(cx).clear());
        let (ix, opened, next) = root.update_in(cx, |r, window, cx| {
            assert!(r.run("go.inbox", window, cx));
            let rows: Vec<String> = r.items.iter().filter_map(|i| i.thread.clone()).collect();
            assert!(rows.len() >= 3 && r.items.len() == rows.len(), "three threads or more in the Inbox: {rows:?}");
            let ix = rows.len() - 2;
            assert!(r.items[ix].unread > 0, "unread before it's opened");
            r.open_item(ix);
            r.area = Area::List;
            window.focus(&r.focus);
            (ix, rows[ix].clone(), rows[ix + 1].clone())
        });
        cx.update(|window, cx| window.draw(cx).clear());
        look_again(&root, cx);
        cx.update(|window, cx| window.draw(cx).clear());
        root.read_with(cx, |r, _| {
            let row = r.items.iter().position(|i| i.thread.as_deref() == Some(opened.as_str()));
            assert_eq!(row, Some(ix), "read, it's still in its row");
            assert_eq!(r.items[ix].unread, 0, "read: no dot");
            assert_eq!((r.current_thread().as_deref(), r.item_ix), (Some(opened.as_str()), Some(ix)), "open, and picked in the list");
        });
        assert!(press(&root, cx, "j"));
        root.read_with(cx, |r, _| assert_eq!(r.current_thread().as_deref(), Some(next.as_str()), "j: the next row"));
    }

    /// Reloaded with no thread open, the Inbox opens none: its first one would be read though nobody had picked it.
    #[gpui::test]
    fn reload_opens_no_thread_in_the_inbox(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "day"));
        let board = next_board::fixture();
        let (root, cx) = cx.add_window_view(|window, cx| Root::new(board.clone(), next_theme::settings::Settings::default(), window, cx));
        let before: Vec<String> = board.borrow().inbox().iter().map(|t| t.id.clone()).collect();
        assert!(!before.is_empty(), "threads unread in the Inbox");
        root.update_in(cx, |r, window, cx| {
            // the Inbox with no thread open, as when its last was read elsewhere and closed
            (r.place, r.item_ix, r.kept) = (Place::Inbox, None, None);
            assert!(r.run("view.refresh", window, cx));
            assert_eq!(r.current_thread(), None);
            assert_eq!(r.items.len(), before.len(), "its list's there");
        });
        assert_eq!(board.borrow().inbox().iter().map(|t| t.id.clone()).collect::<Vec<_>>(), before, "none read");
    }

    /// The Inbox's first thread opened from its list, and the board looked at once it's read: it has left the list and is
    /// open still.
    fn read_in_the_inbox(root: &gpui::Entity<Root>, fixture: &std::cell::RefCell<next_board::FixtureBoard>, cx: &mut gpui::VisualTestContext) -> String {
        let thread = root.update_in(cx, |r, window, cx| {
            assert!(r.run("go.inbox", window, cx) && r.run("list.first", window, cx));
            r.area = Area::Thread;
            window.focus(&r.focus);
            r.current_thread().expect("the Inbox's first thread")
        });
        cx.update(|window, cx| window.draw(cx).clear());
        fixture.borrow_mut().leave_inbox(&thread);
        look_again(&root, cx);
        cx.update(|window, cx| window.draw(cx).clear());
        root.read_with(cx, |r, _| {
            assert!(r.place == Place::Inbox && r.items.iter().all(|i| i.thread.as_deref() != Some(thread.as_str())), "read, it isn't in the Inbox now");
            assert_eq!((r.current_thread().as_deref(), r.item_ix), (Some(thread.as_str()), None), "it stays open beside it");
        });
        thread
    }

    /// The window looks at the board again after a read, as core's next answer comes in: a change elsewhere, and the
    /// board looked at.
    fn look_again(root: &gpui::Entity<Root>, cx: &mut gpui::VisualTestContext) {
        root.update(cx, |r, cx| {
            r.board.borrow_mut().create_channel("elsewhere", None).unwrap();
            r.sync_board(cx);
        });
    }

    /// A key as the Mac sends it to the window's monitor, then a frame.
    fn press(root: &gpui::Entity<Root>, cx: &mut gpui::VisualTestContext, k: &str) -> bool {
        let done = cx.update(|window, cx| root.update(cx, |r, cx| r.on_key(&gpui::Keystroke::parse(k).unwrap(), window, cx)));
        cx.update(|window, cx| window.draw(cx).clear());
        done
    }

    /// MB-821: a channel picked in the sidebar is what's open from then on; picked again (⌘R), its posts stay where they
    /// are; the board changing keeps it.
    #[gpui::test]
    fn a_channel_picked_is_whats_open(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "day"));
        let board = next_board::fixture();
        let (root, cx) = cx.add_window_view(|window, cx| Root::new(board.clone(), next_theme::settings::Settings::default(), window, cx));
        assert_eq!(root.read_with(cx, |r, _| r.current_thread()).as_deref(), Some("ch_28818"), "Today's first at launch");
        root.update(cx, |r, _| r.open_place(Place::Channel("ch_31002".into())));
        root.read_with(cx, |r, _| {
            assert_eq!(r.current_thread().as_deref(), Some("ch_31002"));
            assert!(r.kept.is_none() && !r.posts.is_empty());
        });
        board.borrow_mut().create_channel("the newest", None).unwrap();
        root.update(cx, |r, cx| r.sync_board(cx));
        assert_eq!(root.read_with(cx, |r, _| r.current_thread()).as_deref(), Some("ch_31002"), "kept through the board changing");
        let n = root.read_with(cx, |r, _| r.posts.len());
        root.update(cx, |r, _| r.open_place(Place::Channel("ch_31002".into())));
        root.read_with(cx, |r, _| {
            assert_eq!((r.current_thread().as_deref(), r.posts.len()), (Some("ch_31002"), n), "picked again, it's the same");
        });
        root.update(cx, |r, _| {
            r.open_place(Place::Projects);
            assert_eq!(r.current_thread(), None, "Projects has no channel open");
            r.open_place(Place::Channel("ch_32001".into()));
            assert_eq!(r.current_thread().as_deref(), Some("ch_32001"));
        });
    }

    /// VEL-61: a click into a thread draws its posts in the click's own frame. The posts view is cached and pointed at
    /// the thread while the frame draws; without `redraw_in_this_frame` that frame showed the last thread's posts.
    #[gpui::test]
    fn a_thread_click_shows_its_posts_in_its_own_frame(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "day"));
        let (root, cx) = cx.add_window_view(|window, cx| {
            next_ui::a11y::attach_untethered(window, cx, next_ui::APP_NAME);
            Root::new(next_board::bench_fixture(1000), next_theme::settings::Settings::default(), window, cx)
        });
        cx.simulate_resize(gpui::size(gpui::px(1280.), gpui::px(800.)));
        let draw = |cx: &mut gpui::VisualTestContext| {
            cx.run_until_parked();
            cx.update(|window, cx| window.draw(cx).clear());
            cx.run_until_parked();
        };
        draw(cx);
        let (big, small) = ("ch_28818", "ch_30001");
        // the thread the posts view is on, and the posts it built in its last draw
        let drawn = |cx: &mut gpui::VisualTestContext| {
            root.read_with(cx, |r, cx| {
                let v = r.posts_view().expect("the posts view").read(cx);
                (v.thread_id().to_string(), v.ctx().seen.borrow().values().map(|i| v.posts()[*i].id.clone()).collect::<Vec<_>>())
            })
        };
        for (to, newest) in [(small, None), (big, Some("post_b999")), (small, None), (big, Some("post_b999"))] {
            // the click: its update ends with the frame GPUI's test platform draws for it
            root.update(cx, |r, cx| {
                r.open_place(Place::Channel(to.into()));
                cx.notify();
            });
            let (thread, posts) = drawn(cx);
            let want = root.read_with(cx, |r, _| r.current_thread()).unwrap();
            assert_eq!(thread, want, "the view is on the clicked thread");
            assert!(!posts.is_empty(), "{want}: the click's frame drew its posts");
            if let Some(newest) = newest {
                assert!(posts.iter().any(|p| p == newest), "{want}: its newest post on screen: {posts:?}");
            }
            draw(cx);
        }
    }

    /// A thread opened from the list with posts you haven't read has the "N new" line, from its unread count before
    /// opening marked it read (ThreadView.swift:46); opened again, nothing is new and the line is gone.
    #[gpui::test]
    fn a_thread_opened_with_unread_posts_has_the_new_line(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "day"));
        let board = next_board::fixture();
        // the fixture's unread before anything opens: Planning 2, Updates 1
        let unread = |t: &str| board.borrow().channel(t).map(|x| x.unread);
        assert_eq!((unread("ch_28818"), unread("ch_17421")), (Some(2), Some(1)));
        let (root, cx) = cx.add_window_view(|window, cx| Root::new(board.clone(), next_theme::settings::Settings::default(), window, cx));
        cx.simulate_resize(gpui::size(gpui::px(1280.), gpui::px(800.)));
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear());
        let open = |cx: &mut gpui::VisualTestContext, t: &str| {
            root.update(cx, |r, cx| {
                r.open_place(Place::Channel(t.into()));
                cx.notify();
            });
            cx.run_until_parked();
            cx.update(|window, cx| window.draw(cx).clear());
        };
        let line = |cx: &mut gpui::VisualTestContext| {
            root.read_with(cx, |r, cx| r.posts_view().expect("the posts view").read(cx).new_line().map(|(p, n)| (p.to_string(), n)))
        };
        let over = |t: &str, post: &str| {
            let posts = board.borrow().posts(t);
            let ix = posts.iter().position(|p| p.id == post).expect("over one of its posts");
            (ix, posts.len())
        };
        // the window opens on Today's first thread, Planning, which marks it read: its line is from the count before
        assert_eq!(root.read_with(cx, |r, _| r.current_thread()).as_deref(), Some("ch_28818"));
        assert_eq!(unread("ch_28818"), Some(0), "opening marked it read");
        let (post, n) = line(cx).expect("the new line on Planning");
        assert_eq!(n, 2, "it says the unread count from before opening");
        let (ix, len) = over("ch_28818", &post);
        assert!(ix + 2 <= len && ix + 5 > len, "near the newest: post {ix} of {len}");
        // another channel with something new
        assert_eq!(unread("ch_17421"), Some(1), "nothing else is read");
        open(cx, "ch_17421");
        let (post, n) = line(cx).expect("the new line on Updates");
        assert_eq!(n, 1);
        let (ix, len) = over("ch_17421", &post);
        assert!(ix < len, "over one of Updates' posts");
        open(cx, "ch_30001");
        assert_eq!(line(cx), None, "a thread with nothing new has no line");
        open(cx, "ch_28818");
        assert_eq!(line(cx), None, "opened again: read, so no line");
    }

    /// Where a thread opens is marked as a jump's post is (ThreadView.swift:1069's markOpening): the first post you
    /// hadn't read, else, opened by you, the newest; a place's first thread, opened for you, marks only what's new. The
    /// post it lands on is the keys' pick: k goes on to the one above it, and the mark goes.
    #[gpui::test]
    fn a_thread_opens_landed_on_its_first_unread_post_else_on_its_newest(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "day"));
        let board = next_board::fixture();
        let (root, cx) = cx.add_window_view(|window, cx| Root::new(board.clone(), next_theme::settings::Settings::default(), window, cx));
        cx.simulate_resize(gpui::size(gpui::px(1280.), gpui::px(800.)));
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear());
        let open = |cx: &mut gpui::VisualTestContext, t: &str| {
            root.update(cx, |r, cx| {
                r.open_place(Place::Channel(t.into()));
                cx.notify();
            });
            cx.run_until_parked();
            cx.update(|window, cx| window.draw(cx).clear());
        };
        // what the view has landed on, the "N new" line's post, the keys' pick and the newest post's index
        let state = |cx: &mut gpui::VisualTestContext| {
            root.read_with(cx, |r, cx| {
                let v = r.posts_view().expect("the posts view").read(cx);
                let ix_of = |id: &str| v.posts().iter().position(|p| p.id == id);
                (v.landed().and_then(ix_of), v.new_line().and_then(|(p, _)| ix_of(p)), r.post_ix, v.posts().len().checked_sub(1))
            })
        };
        // the window opens on Planning, which has 2 unread: opened for you, it lands on the first of them all the same
        let (landed, new, keys, _) = state(cx);
        assert!(new.is_some() && landed == new && keys == new, "Planning lands on its first unread post: landed {landed:?}, line {new:?}, keys {keys:?}");
        let launched = state(cx);
        // picked in the sidebar, open already, with nothing new now: its line and mark stay as they were, not moved to its
        // newest
        root.update(cx, |r, cx| {
            r.open_place(Place::Channel("ch_28818".into()));
            cx.notify();
        });
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear());
        assert_eq!(root.read_with(cx, |r, _| r.current_thread()).as_deref(), Some("ch_28818"), "the channel opens on Planning");
        assert_eq!(state(cx), launched, "opened for you again, nothing new: the same line, mark and pick");
        // Updates, opened by you with 1 unread: on that post
        open(cx, "ch_17421");
        let (landed, new, keys, _) = state(cx);
        assert!(new.is_some() && landed == new && keys == new, "Updates lands on its unread post: landed {landed:?}, line {new:?}, keys {keys:?}");
        // a thread with nothing new, opened by you: on its newest post
        open(cx, "ch_30001");
        let (landed, new, keys, newest) = state(cx);
        assert_eq!((landed, new, keys), (newest, None, newest), "nothing new: it lands on the newest post");
        // k goes on from it to the post above, which the keys mark: the landed mark goes
        cx.update(|window, cx| assert!(root.update(cx, |r, cx| r.run("post.previous", window, cx))));
        cx.update(|window, cx| window.draw(cx).clear());
        let (landed, _, keys, newest) = state(cx);
        assert_eq!((landed, keys), (None, newest.map(|i| i.saturating_sub(1))), "k: the one above, picked with the keys");
    }

    /// Kept panels coming back at launch aren't an open by you: Planning, kept in its panel with 2 unread, keeps its
    /// "N new" line though its channel opened it again first, and lands on that post, not its newest. Both ways round:
    /// restored before the window's first frame, and after it, as main.rs does (open_window draws once).
    #[gpui::test]
    fn a_kept_thread_comes_back_landed_on_its_first_unread_post(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "day"));
        kept_thread_comes_back(cx, true);
        kept_thread_comes_back(cx, false);
    }

    /// You are here, wherever the keys are (VEL-75's c): with the list or the reply box having them, the post picked with
    /// the keys stays picked and keeps its bar, in grey (the highlight), with no chips and not Selected in the tree;
    /// back in the posts, the bar is the accent's again (ThreadView.swift:168's postsFocused), with its chips, Selected.
    #[gpui::test]
    fn the_mark_goes_grey_while_the_keys_are_out_of_the_posts(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "day"));
        let board = next_board::fixture();
        let (root, cx) = cx.add_window_view(|window, cx| Root::new(board.clone(), next_theme::settings::Settings::default(), window, cx));
        cx.simulate_resize(gpui::size(gpui::px(1280.), gpui::px(800.)));
        // the Inbox, for a list to give the keys to (VEL-208: the window opens on a channel, which has none)
        root.update(cx, |r, _| r.open_place(Place::Inbox));
        cx.update(|window, cx| window.focus(&root.read(cx).focus));
        cx.run_until_parked();
        let draw = |cx: &mut gpui::VisualTestContext| {
            cx.update(|window, cx| window.draw(cx).clear());
            cx.update(|window, cx| window.draw(cx).clear());
        };
        draw(cx);
        let mark = |cx: &mut gpui::VisualTestContext| {
            root.read_with(cx, |r, cx| r.posts_view().expect("the posts view").read(cx).ctx().rects.borrow().get(&next_posts::post::A_MARK).copied())
        };
        let picked = |cx: &mut gpui::VisualTestContext| root.read_with(cx, |r, cx| (r.post_ix, r.posts_view().expect("the posts view").read(cx).selected()));
        // the picked post as it's drawn: (its bar's colour, its chips showing, Selected in the tree)
        let p = cx.update(|_, cx| next_theme::palette(cx).clone());
        let drawn = |cx: &mut gpui::VisualTestContext| {
            root.read_with(cx, |r, cx| {
                use next_ui::a11y::Screen as _;
                let v = r.posts_view().expect("the posts view").read(cx);
                let it = v.selected().and_then(|ix| v.item(ix)).expect("a picked post");
                let selected = v.fragment(cx).nodes.iter().any(|(_, n)| n.role() == next_ui::accesskit::Role::ListItem && n.is_selected() == Some(true));
                (next_posts::post::mark_color(&it, &p), it.selected, selected)
            })
        };
        // into the posts on the newest, then k: picked with the keys, the accent's bar on it
        cx.update(|window, cx| assert!(root.update(cx, |r, cx| r.run("thread.select_post", window, cx))));
        cx.update(|window, cx| assert!(root.update(cx, |r, cx| r.run("post.previous", window, cx))));
        draw(cx);
        let at = picked(cx);
        assert!(at.0.is_some() && at.0 == at.1, "a post picked with the keys: {at:?}");
        assert!(mark(cx).is_some(), "the keys in the posts: a bar");
        assert_eq!(drawn(cx), (Some(p.accent), true, true), "the keys in the posts: the accent's bar, its chips, Selected");
        // the list has the keys
        root.update(cx, |r, cx| {
            r.area = Area::List;
            cx.notify();
        });
        draw(cx);
        assert_eq!((mark(cx).is_some(), picked(cx)), (true, at), "the list has the keys: the bar stays, the post still picked");
        assert_eq!(drawn(cx), (Some(p.highlight), false, false), "the list has the keys: grey, no chips, not Selected");
        // back in the posts
        root.update(cx, |r, cx| {
            r.area = Area::Thread;
            cx.notify();
        });
        draw(cx);
        assert_eq!(drawn(cx), (Some(p.accent), true, true), "back in the posts: the accent's bar, its chips, Selected again");
        // the reply box has them
        root.update(cx, |r, cx| r.reply.update(cx, |b, cx| b.focus(cx)));
        draw(cx);
        assert!(cx.update(|window, cx| root.read(cx).reply.focus_handle(cx).is_focused(window)), "the reply box has the keys");
        assert_eq!((mark(cx).is_some(), picked(cx)), (true, at), "the reply box has the keys: the bar stays, the post still picked");
        assert_eq!(drawn(cx), (Some(p.highlight), false, false), "the reply box has the keys: grey, no chips, not Selected");
    }

    fn kept_thread_comes_back(cx: &mut TestAppContext, before_first_frame: bool) {
        let board = next_board::fixture();
        let kept = serde_json::json!({
            "tree": {"leaf": {"_0": {"id": "8A7A5C33-79BA-4DDC-889A-CAE510C6608F", "content": {"kind": "thread", "thread": 28818}}}},
            "focused": "8A7A5C33-79BA-4DDC-889A-CAE510C6608F",
            "layouts": [{"id": "A48492E1-75D7-43FE-866E-8B690EA09704", "name": "Chat",
                         "tree": {"leaf": {"_0": {"id": "75171306-8E2B-4A12-A738-A962167BB3A6"}}}}],
            "current": 0
        });
        let file = std::env::temp_dir().join(format!("next-kept-open-{}-{before_first_frame}.json", std::process::id()));
        std::fs::write(&file, serde_json::to_vec(&kept).unwrap()).unwrap();
        let (root, cx) = cx.add_window_view(|window, cx| {
            let mut r = Root::new(board.clone(), next_theme::settings::Settings::default(), window, cx);
            if before_first_frame {
                r.restore_panels(crate::kept::Store::File(file.clone()), window, cx);
            }
            r
        });
        cx.simulate_resize(gpui::size(gpui::px(1280.), gpui::px(800.)));
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear());
        if !before_first_frame {
            let f = file.clone();
            cx.update(|window, cx| root.update(cx, |r, cx| r.restore_panels(crate::kept::Store::File(f), window, cx)));
            cx.run_until_parked();
            cx.update(|window, cx| window.draw(cx).clear());
        }
        let _ = std::fs::remove_file(&file);
        assert_eq!(root.read_with(cx, |r, _| r.current_thread()).as_deref(), Some("ch_28818"), "the kept thread");
        let (landed, line, keys, newest) = root.read_with(cx, |r, cx| {
            let v = r.posts_view().expect("the posts view").read(cx);
            let ix_of = |id: &str| v.posts().iter().position(|p| p.id == id);
            (v.landed().and_then(ix_of), v.new_line().map(|(p, n)| (ix_of(p), n)), r.post_ix, v.posts().len().checked_sub(1))
        });
        let w = if before_first_frame { "restored before the first frame" } else { "restored after it" };
        let (at, n) = line.unwrap_or_else(|| panic!("{w}: the kept thread keeps its N new line"));
        assert_eq!(n, 2, "{w}: the count from before its channel's open marked it read");
        assert!(at.is_some() && at != newest && landed == at && keys == at, "{w}: landed on its first unread post: landed {landed:?}, line {at:?}, keys {keys:?}, newest {newest:?}");
    }

    #[gpui::test]
    fn files_share_and_delete_run_from_their_actions_and_a_refusal_reaches_the_files_screen(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "day"));
        let fixture = std::rc::Rc::new(std::cell::RefCell::new(next_board::FixtureBoard::new()));
        let board: next_board::SharedBoard = fixture.clone();
        let (root, cx) = cx.add_window_view(|window, cx| {
            next_ui::a11y::attach_untethered(window, cx, next_ui::APP_NAME);
            Root::new(board, next_theme::settings::Settings::default(), window, cx)
        });
        cx.simulate_resize(gpui::size(gpui::px(1400.), gpui::px(900.)));
        let draw = |cx: &mut gpui::VisualTestContext| {
            cx.run_until_parked();
            cx.update(|window, cx| window.draw(cx).clear());
            cx.run_until_parked();
        };
        // not on Files: says where they work
        cx.update(|window, cx| assert!(root.update(cx, |r, cx| r.run("files.delete", window, cx))));
        assert_eq!(root.read_with(cx, |r, _| r.status.clone()), "Open a file in Files first");
        root.update(cx, |r, _| {
            r.open_place(Place::Files);
            r.last_thread = Some("ch_30002".into());
        });
        draw(cx);
        let files = root.read_with(cx, |r, _| r.files.clone()).expect("the files screen");
        cx.update(|window, cx| assert!(root.update(cx, |r, cx| r.run("files.share", window, cx))));
        assert!(files.read_with(cx, |f, _| f.sharing().is_some()), "the sheet");
        files.update(cx, |f, cx| f.cancel_share(cx));
        // a deletion core turns down: the next poll puts it back on the screen, saying why
        fixture.borrow_mut().refuse_writes(Some("only its uploader or an admin can delete it"));
        cx.update(|window, cx| assert!(root.update(cx, |r, cx| r.run("files.delete", window, cx))));
        assert_eq!(files.read_with(cx, |f, _| f.asking_delete().map(str::to_string)), Some("render.jpg".into()));
        files.update(cx, |f, cx| f.confirm_delete(cx));
        assert!(files.read_with(cx, |f, _| f.file().unwrap().id != "file_9001"), "gone at once");
        root.update(cx, |r, cx| r.sync_board(cx));
        draw(cx);
        let line = "Couldn't delete it: only its uploader or an admin can delete it";
        files.read_with(cx, |f, _| {
            assert_eq!(f.status(), line);
            assert_eq!(f.file().unwrap().id, "file_9002", "the page stays where it is");
            assert_eq!(f.items().len(), 5, "file_9001 back in the list");
        });
        assert_eq!(root.read_with(cx, |r, _| r.status.clone()), line);
    }

    #[gpui::test]
    fn the_zoom_keys_zoom_the_open_image_while_files_has_the_keys_else_the_app(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "day"));
        let (root, cx) = cx.add_window_view(|window, cx| {
            next_ui::a11y::attach_untethered(window, cx, next_ui::APP_NAME);
            Root::new(next_board::fixture(), next_theme::settings::Settings::default(), window, cx)
        });
        cx.simulate_resize(gpui::size(gpui::px(1400.), gpui::px(900.)));
        let draw = |cx: &mut gpui::VisualTestContext| {
            cx.run_until_parked();
            cx.update(|window, cx| window.draw(cx).clear());
            cx.run_until_parked();
        };
        // ch_30002's files: an image first
        root.update(cx, |r, _| {
            r.open_place(Place::Files);
            // the thread whose files the screen shows (open_place keeps the one open before)
            r.last_thread = Some("ch_30002".into());
        });
        draw(cx);
        let files = root.read_with(cx, |r, _| r.files.clone()).expect("the files screen");
        let app_zoom = root.read_with(cx, |r, _| r.zoom);
        cx.update(|window, cx| window.focus(&files.focus_handle(cx)));
        draw(cx);
        cx.update(|window, cx| assert!(root.update(cx, |r, cx| r.run("view.zoom_in", window, cx))));
        draw(cx);
        assert_eq!(files.read_with(cx, |f, _| f.zoom().scale), 1.5, "the image, by half again");
        assert_eq!(root.read_with(cx, |r, _| r.zoom), app_zoom, "not the app");
        cx.update(|window, cx| assert!(root.update(cx, |r, cx| r.run("view.actual_size", window, cx))));
        assert_eq!(files.read_with(cx, |f, _| f.zoom().scale), 1., "back to fit");
        // the keys elsewhere: the app's zoom
        cx.update(|window, cx| window.focus(&root.read(cx).focus));
        cx.update(|window, cx| assert!(root.update(cx, |r, cx| r.run("view.zoom_in", window, cx))));
        assert!(root.read_with(cx, |r, _| r.zoom) > app_zoom, "the app zooms");
        assert_eq!(files.read_with(cx, |f, _| f.zoom().scale), 1.);
    }

    /// VEL-234: a file panel says its file's name over it with no bar, or one on hover, which covers it; an always-on bar
    /// says it already.
    #[gpui::test]
    fn a_file_panel_names_its_file_when_no_bar_does(cx: &mut TestAppContext) {
        use next_board::PaneBar;
        let board = next_board::fixture_with(|f| f.look_config.bar = PaneBar::Hidden);
        let (root, vcx) = planning(board.clone(), cx);
        let tile = vcx.update(|window, cx| root.update(cx, |r, cx| r.open_file_panel("file_9001", None, None, Some("ch_30002"), window, cx)));
        let tile = tile.expect("a panel");
        for (bar, named) in [("hidden", true), ("hover", true), ("always", false)] {
            board.borrow_mut().set_config(vec![(next_board::PANES_BAR_KEY.into(), serde_json::json!(bar))]).unwrap();
            root.update(vcx, |r, cx| r.sync_board(cx));
            vcx.run_until_parked();
            vcx.update(|window, cx| window.draw(cx).clear());
            let rect = |part: u64| root.read_with(vcx, |r, _| r.rects.borrow().get(&panels::panel_node(tile, part)).copied());
            let (panel, name) = (rect(panels::P_PANEL).expect("the panel"), rect(panels::P_FILE_NAME));
            assert_eq!(name.is_some(), named, "{bar}");
            if let Some(name) = name {
                assert_eq!((name.top(), name.size.width), (panel.top(), panel.size.width), "{bar}: across its top");
            }
        }
    }

    /// VEL-235: the mouse on a file panel's image, its name over it: + and Fit zoom it, a drag pans it.
    #[gpui::test]
    fn a_file_panels_image_takes_the_mouse(cx: &mut TestAppContext) {
        use next_ui::a11y::Screen as _;
        use panels::task_panels::Card;
        let board = next_board::fixture_with(|f| f.look_config.bar = next_board::PaneBar::Hidden);
        let (root, vcx) = planning(board, cx);
        let tile = vcx.update(|window, cx| root.update(cx, |r, cx| r.open_file_panel("file_9001", None, None, Some("ch_30002"), window, cx)));
        let tile = tile.expect("a panel");
        let draw = |vcx: &mut gpui::VisualTestContext| {
            vcx.run_until_parked();
            vcx.update(|window, cx| window.draw(cx).clear());
        };
        draw(vcx);
        draw(vcx);
        let v = root
            .read_with(vcx, |r, _| match r.panels.key_of(tile).and_then(|k| r.panels.held.get(&k)) {
                Some(panels::Panel::Card(Card::File(v, _))) => Some(v.clone()),
                _ => None,
            })
            .expect("a file panel");
        let click = |vcx: &mut gpui::VisualTestContext, id: u64| {
            let at = v.read_with(vcx, |v, _| v.rects().borrow().get(&id).copied()).expect("drawn").center();
            vcx.simulate_click(at, gpui::Modifiers::none());
            draw(vcx);
        };
        click(vcx, next_files::file_only::A_ZOOM_IN);
        click(vcx, next_files::file_only::A_ZOOM_IN);
        assert_eq!(v.read_with(vcx, |v, _| v.zoom().scale), 2.25, "+ zooms in");
        let from = v.read_with(vcx, |v, _| v.image_bounds()).expect("its image").center();
        let to = from + gpui::point(gpui::px(20.), gpui::px(0.));
        vcx.simulate_mouse_down(from, gpui::MouseButton::Left, gpui::Modifiers::none());
        draw(vcx);
        vcx.simulate_mouse_move(to, gpui::MouseButton::Left, gpui::Modifiers::none());
        vcx.simulate_mouse_up(to, gpui::MouseButton::Left, gpui::Modifiers::none());
        assert_eq!(v.read_with(vcx, |v, _| v.zoom().offset.0), 20., "a drag pans it");
        draw(vcx);
        click(vcx, next_files::file_only::A_ZOOM_FIT);
        assert_eq!(v.read_with(vcx, |v, _| v.zoom().scale), 1., "Fit");
    }

    /// VEL-165: with a file panel holding the keys, ⌘+ ⌘− ⌘0 zoom its image, not the whole app.
    #[gpui::test]
    fn the_zoom_keys_zoom_a_file_panels_image_while_it_has_the_keys(cx: &mut TestAppContext) {
        use panels::task_panels::Card;
        let (root, vcx) = planning(next_board::fixture(), cx);
        let tile = vcx.update(|window, cx| root.update(cx, |r, cx| r.open_file_panel("file_9001", None, None, Some("ch_30002"), window, cx)));
        let tile = tile.expect("a panel");
        vcx.run_until_parked();
        vcx.update(|window, cx| window.draw(cx).clear());
        vcx.run_until_parked();
        let v = root
            .read_with(vcx, |r, _| match r.panels.key_of(tile).and_then(|k| r.panels.held.get(&k)) {
                Some(panels::Panel::Card(Card::File(v, _))) => Some(v.clone()),
                _ => None,
            })
            .expect("a file panel");
        let app_zoom = root.read_with(vcx, |r, _| r.zoom);
        vcx.update(|window, cx| window.focus(&v.focus_handle(cx)));
        vcx.update(|window, cx| window.draw(cx).clear());
        vcx.update(|window, cx| assert!(root.update(cx, |r, cx| r.run("view.zoom_in", window, cx))));
        assert_eq!(v.read_with(vcx, |v, _| v.zoom().scale), 1.5, "the panel's image, by half again");
        assert_eq!(root.read_with(vcx, |r, _| r.zoom), app_zoom, "not the app");
        vcx.update(|window, cx| assert!(root.update(cx, |r, cx| r.run("view.actual_size", window, cx))));
        assert_eq!(v.read_with(vcx, |v, _| v.zoom().scale), 1., "back to fit");
        assert_eq!(root.read_with(vcx, |r, _| r.zoom), app_zoom);
        // the keys elsewhere: the app's zoom
        vcx.update(|window, cx| window.focus(&root.read(cx).focus));
        vcx.update(|window, cx| assert!(root.update(cx, |r, cx| r.run("view.zoom_in", window, cx))));
        assert!(root.read_with(vcx, |r, _| r.zoom) > app_zoom, "the app zooms");
        assert_eq!(v.read_with(vcx, |v, _| v.zoom().scale), 1.);
    }

    /// VEL-166: a right-click on a file panel's image, or `.` with the panel holding the keys, opens the thread's own
    /// file menu (file_menu.rs): the same items in the same order; Esc closes it and the panel keeps the keys.
    #[gpui::test]
    fn a_file_panels_right_click_or_dot_opens_the_threads_file_menu(cx: &mut TestAppContext) {
        use panels::task_panels::Card;
        let (root, vcx) = planning(next_board::fixture(), cx);
        let tile = vcx.update(|window, cx| root.update(cx, |r, cx| r.open_file_panel("file_9001", None, None, Some("ch_30002"), window, cx)));
        let tile = tile.expect("a panel");
        vcx.run_until_parked();
        vcx.update(|window, cx| window.draw(cx).clear());
        vcx.run_until_parked();
        let v = root
            .read_with(vcx, |r, _| match r.panels.key_of(tile).and_then(|k| r.panels.held.get(&k)) {
                Some(panels::Panel::Card(Card::File(v, _))) => Some(v.clone()),
                _ => None,
            })
            .expect("a file panel");
        let titles = |vcx: &mut gpui::VisualTestContext| {
            root.read_with(vcx, |r, _| r.post_menu.as_ref().map(|m| m.items.iter().map(|i| i.title.clone()).collect::<Vec<_>>()))
        };
        let threads: Vec<String> = file_menu::titles().into_iter().map(String::from).collect();
        // a right-click on its image
        let image = v.read_with(vcx, |v, _| v.image_bounds()).expect("its image drawn");
        vcx.simulate_mouse_down(image.center(), gpui::MouseButton::Right, gpui::Modifiers::none());
        vcx.simulate_mouse_up(image.center(), gpui::MouseButton::Right, gpui::Modifiers::none());
        vcx.run_until_parked();
        assert_eq!(titles(vcx), Some(threads.clone()), "the thread's file menu, in its order");
        assert_eq!(root.read_with(vcx, |r, _| r.post_menu.as_ref().map(|m| m.at)), Some(image.center()), "at the pointer");
        // Esc closes it
        vcx.update(|window, cx| assert!(root.update(cx, |r, cx| r.on_key(&Keystroke::parse("escape").unwrap(), window, cx))));
        assert_eq!(titles(vcx), None);
        // the panel with the keys: `.` is the panel's, not the window's, and opens the same menu
        root.update(vcx, |r, _| r.area = Area::Thread);
        vcx.update(|window, cx| window.focus(&v.focus_handle(cx)));
        vcx.update(|window, cx| window.draw(cx).clear());
        vcx.update(|window, cx| assert!(!root.update(cx, |r, cx| r.on_key(&Keystroke::parse(".").unwrap(), window, cx)), "the window lets it go on"));
        vcx.simulate_keystrokes(".");
        vcx.run_until_parked();
        assert_eq!(titles(vcx), Some(threads), "`.`: the same menu");
        // Esc: closed, and the panel still has the keys
        vcx.update(|window, cx| assert!(root.update(cx, |r, cx| r.on_key(&Keystroke::parse("escape").unwrap(), window, cx))));
        assert_eq!(titles(vcx), None);
        vcx.update(|window, cx| assert!(v.focus_handle(cx).contains_focused(window, cx), "the panel keeps the keys"));
    }

    #[gpui::test]
    fn a_view_that_is_not_shown_has_no_nodes_in_the_tree(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "day"));
        let board = next_board::fixture();
        let channel = "ch_28818".to_string();
        let (root, cx) = cx.add_window_view(|window, cx| {
            next_ui::a11y::attach_untethered(window, cx, next_ui::APP_NAME);
            Root::new(board, Settings::default(), window, cx)
        });
        cx.update(|_, cx| a11y::add_screen(cx, &root));
        let window = cx.update(|window, _| window.window_handle().window_id());
        let in_posts = |id: &u64| (100_000..110_000).contains(id) || (1_000_000..2_000_000).contains(id);

        // the thread's posts: its rows are in the tree (and the rows it hasn't drawn, from 1,000,000)
        root.update(cx, |r, _| {
            r.open_place(Place::Channel(channel.clone()));
            let ix = r.items.iter().position(|i| i.thread.as_deref() == Some("ch_28818")).expect("the thread");
            r.open_item(ix);
        });
        cx.update(|window, cx| window.draw(cx).clear());
        let open = ids(cx, window);
        assert!(open.iter().any(in_posts), "the thread's posts are in the tree");
        assert!(open.iter().any(|id| (1_000_000..2_000_000).contains(id)), "some post rows are undrawn ones");
        assert!(!open.contains(&A_THREADS), "a channel has no list (MB-821)");
        assert!(open.iter().any(|id| (110_000..120_000).contains(id)), "the reply box is in the tree");

        // the Inbox has its list, and the posts of the one open beside it
        root.update(cx, |r, _| r.open_place(Place::Inbox));
        cx.update(|window, cx| window.draw(cx).clear());
        let inbox = ids(cx, window);
        assert!(inbox.contains(&A_THREADS), "the Inbox's list is in the tree");
        assert!(inbox.iter().any(in_posts), "and its first one's posts");

        // Projects fills the window: no post-row ids, nothing of the posts, no thread list or reply box
        root.update(cx, |r, _| r.open_place(Place::Projects));
        cx.update(|window, cx| window.draw(cx).clear());
        let projects = ids(cx, window);
        assert!(!projects.iter().any(in_posts), "no post-row ids with Projects open: {:?}", projects.iter().filter(|i| in_posts(i)).count());
        assert!(!projects.contains(&A_THREADS), "no thread list");
        assert!(!projects.iter().any(|id| (110_000..120_000).contains(id)), "no reply box with Projects open");
        assert!(projects.iter().any(|id| (120_000..130_000).contains(id)), "Projects' own nodes are there");

        // back to a channel: the thread's nodes return
        root.update(cx, |r, _| r.open_place(Place::Channel(channel.clone())));
        cx.update(|window, cx| window.draw(cx).clear());
        assert!(ids(cx, window).iter().any(in_posts));
    }

    fn key(root: &Entity<Root>, cx: &mut gpui::VisualTestContext, k: &str) -> bool {
        let ks = Keystroke::parse(k).unwrap();
        cx.update(|window, cx| root.update(cx, |r, cx| r.on_key(&ks, window, cx)))
    }

    /// dd-tasks (VEL-115): Project settings over the board takes the keys from the sidebar, where they are at launch
    /// (Projects opened as a link opens it, not from the sidebar), and keeps them while it's up: ⌥⌘1, ↓ and j aren't the
    /// window's then, and the sidebar draws no keys edge. Put away, ⌥⌘1 goes to the sidebar again. Before, the sheet
    /// never had the keys: ↓ moved the sidebar's cursor behind it, and ⌥⌘1 put the keys there.
    #[gpui::test]
    fn a_sheet_over_projects_keeps_the_keys_from_the_sidebar(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "day"));
        let (root, cx) = cx.add_window_view(|window, cx| {
            next_ui::a11y::attach_untethered(window, cx, next_ui::APP_NAME);
            Root::new(next_board::fixture(), Settings::default(), window, cx)
        });
        cx.simulate_resize(gpui::size(px(1280.), px(800.)));
        let draw = |cx: &mut gpui::VisualTestContext| {
            cx.run_until_parked();
            cx.update(|window, cx| window.draw(cx).clear());
            cx.run_until_parked();
        };
        draw(cx);
        // ⌥⌘1 is the window's with nothing over it
        root.update(cx, |r, _| r.area = Area::List);
        assert!(key(&root, cx, "alt-cmd-1"), "Go to the Sidebar");
        assert_eq!(root.read_with(cx, |r, _| r.area), Area::Sidebar);
        // Projects, VEL's board and its settings, with the keys still in the sidebar
        root.update(cx, |r, _| r.open_place(Place::Projects));
        draw(cx);
        let v = root.read_with(cx, |r, _| r.projects.clone()).expect("the Projects screen");
        v.update(cx, |v, cx| v.open_with_list("VEL", cx));
        assert!(v.update(cx, |v, cx| v.open_settings(cx)), "VEL's settings");
        draw(cx);
        let cursor = root.read_with(cx, |r, _| r.cursor);
        root.read_with(cx, |r, _| {
            assert_eq!(r.area, Area::List, "the sheet took the keys");
            assert_ne!(r.keys_edge(), Some(Area::Sidebar), "no keys edge on the sidebar");
        });
        assert!(cx.update(|window, cx| v.focus_handle(cx).contains_focused(window, cx)), "the screen has GPUI's focus");
        for k in ["alt-cmd-1", "down", "j"] {
            assert!(!key(&root, cx, k), "{k}: the sheet's, not the window's");
            draw(cx);
            assert_eq!(root.read_with(cx, |r, _| (r.area, r.cursor)), (Area::List, cursor), "{k}: the sidebar didn't get the keys");
        }
        assert!(v.read_with(cx, |v, _| v.sheet_up()), "still up");
        // Esc puts it away, in the sheet's own keys
        cx.simulate_keystrokes("escape");
        draw(cx);
        assert!(!v.read_with(cx, |v, _| v.sheet_up()), "put away");
        assert!(key(&root, cx, "alt-cmd-1"), "⌥⌘1 is the window's again");
        assert_eq!(root.read_with(cx, |r, _| r.area), Area::Sidebar);
    }

    /// VEL-179: the sidebar keeps the keys' row in view as they move, as Finder does. In a window too short for its rows,
    /// at the default text size and the largest (200%): J from the top to the end scrolls it down with each row shown, K back
    /// to the top scrolls it up to the very top, End and Home show their rows, a channel opened from elsewhere (⌘K, a
    /// link) shows its row, and a move to a row in view doesn't scroll. Before, J past the bottom left the row out of
    /// sight with the list where it was.
    #[gpui::test]
    fn the_sidebar_keeps_the_keys_row_in_view_as_they_move(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "day"));
        let (root, cx) = cx.add_window_view(|window, cx| {
            next_ui::a11y::attach_untethered(window, cx, next_ui::APP_NAME);
            Root::new(next_board::fixture(), Settings::default(), window, cx)
        });
        cx.simulate_resize(gpui::size(px(1280.), px(420.)));
        let draw = |cx: &mut gpui::VisualTestContext| {
            cx.run_until_parked();
            cx.update(|window, cx| window.draw(cx).clear());
            cx.run_until_parked();
        };
        let run = |cx: &mut gpui::VisualTestContext, id: &str| cx.update(|window, cx| root.update(cx, |r, cx| r.run(id, window, cx)));
        // the keys' row, whole in the sidebar's view as drawn, and how far the sidebar is scrolled
        let shown = |cx: &mut gpui::VisualTestContext| {
            root.read_with(cx, |r, _| {
                let h = &r.sidebar_scroll;
                let row = h.bounds_for_item(r.cursor).expect("the row is drawn");
                let (view, y) = (h.bounds(), h.offset().y);
                let whole = row.top() + y >= view.top() - px(0.5) && row.bottom() + y <= view.bottom() + px(0.5);
                (r.cursor, whole, y)
            })
        };
        for zoom in [None, Some(2.)] {
            if let Some(z) = zoom {
                cx.update(|window, cx| root.update(cx, |r, _| r.set_zoom(z, window, false)));
            }
            root.update(cx, |r, _| r.area = Area::Sidebar);
            run(cx, "sidebar.first");
            draw(cx);
            assert_eq!(shown(cx).2, px(0.), "{zoom:?}: at the top");
            assert!(root.read_with(cx, |r, _| r.sidebar_scroll.max_offset().height > px(64.)), "{zoom:?}: the rows are taller than the window");
            run(cx, "sidebar.next");
            draw(cx);
            assert_eq!(shown(cx), (1, true, px(0.)), "{zoom:?}: a row in view doesn't scroll");
            let mut down = false;
            loop {
                let was = shown(cx);
                run(cx, "sidebar.next");
                draw(cx);
                let now = shown(cx);
                assert!(now.1, "{zoom:?}: J to row {} left it out of sight (scrolled {:?})", now.0, now.2);
                assert!(now.2 <= was.2, "{zoom:?}: J never scrolls up");
                down |= now.2 < px(0.);
                if now.0 == was.0 {
                    break;
                }
            }
            assert!(down, "{zoom:?}: J past the bottom scrolled down");
            loop {
                let was = shown(cx);
                run(cx, "sidebar.previous");
                draw(cx);
                let now = shown(cx);
                assert!(now.1, "{zoom:?}: K to row {} left it out of sight (scrolled {:?})", now.0, now.2);
                assert!(now.2 >= was.2, "{zoom:?}: K never scrolls down");
                if now.0 == was.0 {
                    break;
                }
            }
            assert_eq!(shown(cx).2, px(0.), "{zoom:?}: K to the first row is the very top again");
            run(cx, "sidebar.last");
            draw(cx);
            assert!(shown(cx).1 && shown(cx).2 < px(0.), "{zoom:?}: End shows the last row");
            run(cx, "sidebar.first");
            draw(cx);
            assert_eq!(shown(cx), (0, true, px(0.)), "{zoom:?}: Home shows the first");
            // a channel at the sidebar's foot opened from elsewhere (⌘K, a link): its row comes into view
            let id = root.read_with(cx, |r, _| {
                r.rows.iter().rev().find_map(|x| match x.place() {
                    Some(Place::Channel(id)) => Some(id.clone()),
                    _ => None,
                })
            });
            root.update(cx, |r, _| r.open_channel_by_id(&id.expect("a channel row")));
            draw(cx);
            assert!(shown(cx).1 && shown(cx).2 < px(0.), "{zoom:?}: an opened channel's row shows");
            run(cx, "sidebar.first");
            draw(cx);
        }
    }

    /// dd-tasks (VEL-115): the keys' row and the open place's are two marks. A place opened from elsewhere (a link, ⌘K)
    /// keeps its tint while the sidebar's keys stay on another row, as its accessibility node stays Selected; with the
    /// keys on its row, that's the one mark. Before, the open place lost its mark whenever the keys were elsewhere.
    #[gpui::test]
    fn the_open_place_keeps_its_mark_beside_the_sidebar_keys_row(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "day"));
        let (root, cx) = cx.add_window_view(|window, cx| {
            next_ui::a11y::attach_untethered(window, cx, next_ui::APP_NAME);
            Root::new(next_board::fixture(), Settings::default(), window, cx)
        });
        cx.simulate_resize(gpui::size(px(1280.), px(800.)));
        let row_of = |r: &Root, place: Place| r.rows.iter().position(|x| x.place() == Some(&place)).expect("its row");
        let marked = |r: &Root| (0..r.rows.len()).filter(|i| r.side_picked(*i).is_some()).count();
        root.update(cx, |r, _| {
            r.area = Area::Sidebar;
            r.cursor = row_of(r, Place::Traces);
            r.open_place(Place::Projects);
        });
        cx.update(|window, cx| window.draw(cx).clear());
        root.read_with(cx, |r, _| {
            assert_eq!(r.keys_edge(), Some(Area::Sidebar), "the sidebar has the keys");
            assert_eq!(r.side_picked(row_of(r, Place::Traces)), Some(true), "the keys' row");
            assert_eq!(r.side_picked(row_of(r, Place::Projects)), Some(false), "the open place keeps its tint");
            assert_eq!(marked(r), 2, "no other row");
        });
        root.update(cx, |r, _| r.cursor = row_of(r, Place::Projects));
        root.read_with(cx, |r, _| {
            assert_eq!(r.side_picked(row_of(r, Place::Projects)), Some(true), "the keys on the open place's row");
            assert_eq!(marked(r), 1, "one mark");
        });
        // the keys in the list: the open place's tint only
        root.update(cx, |r, _| r.area = Area::List);
        root.read_with(cx, |r, _| {
            assert_eq!(r.side_picked(row_of(r, Place::Projects)), Some(false));
            assert_eq!(marked(r), 1);
        });
    }

    /// dd-tasks (VEL-115): one outline, where the keys are. Moved by their own commands from the sidebar to the list,
    /// into the open thread's posts and into the ⌘K bar, exactly one of the sidebar's keys edge, the list's, the
    /// focused panel's mark and the bar's focus ring shows each time, as each is drawn (`keys_edge`, `list_keys_edge`,
    /// `marked_panel`, the field's focus); Esc in the bar gives the panel its mark back.
    #[gpui::test]
    fn the_keys_show_one_outline_where_they_are(cx: &mut TestAppContext) {
        cx.update(|cx| {
            next_theme::install(cx, "day");
            next_ui::text_input::bind_keys(cx);
        });
        let board = next_board::fixture();
        let channel = "ch_28818".to_string();
        let (root, cx) = cx.add_window_view(|window, cx| {
            next_ui::a11y::attach_untethered(window, cx, next_ui::APP_NAME);
            Root::new(board, Settings::default(), window, cx)
        });
        cx.simulate_resize(gpui::size(px(1280.), px(800.)));
        root.update_in(cx, |r, window, _| window.focus(&r.focus));
        // what shows an outline, drawn afresh first (the bar's keys are read as the window draws)
        let outlines = |cx: &mut gpui::VisualTestContext| -> Vec<&'static str> {
            cx.run_until_parked();
            cx.update(|window, cx| window.draw(cx).clear());
            cx.run_until_parked();
            root.read_with(cx, |r, _| {
                [
                    (r.keys_edge() == Some(Area::Sidebar), "sidebar"),
                    (r.keys_edge() == Some(Area::List), "list"),
                    (r.marked_panel().is_some(), "panel"),
                    (r.bar_has_keys, "bar"),
                ]
                .into_iter()
                .filter_map(|(on, part)| on.then_some(part))
                .collect()
            })
        };
        let run = |cx: &mut gpui::VisualTestContext, id: &str| root.update_in(cx, |r, window, cx| assert!(r.run(id, window, cx), "{id}"));
        // a channel has no list: from the sidebar the keys go to its posts; the Inbox has one
        root.update(cx, |r, _| r.open_place(Place::Channel(channel)));
        run(cx, "focus.sidebar");
        assert_eq!(outlines(cx), ["sidebar"], "the keys in the sidebar");
        run(cx, "focus.threads");
        assert_eq!(outlines(cx), ["panel"], "the keys in the channel's posts");
        root.update(cx, |r, _| r.open_place(Place::Inbox));
        run(cx, "focus.sidebar");
        assert_eq!(outlines(cx), ["sidebar"], "the keys in the sidebar");
        run(cx, "focus.threads");
        assert_eq!(outlines(cx), ["list"], "the keys in the list");
        run(cx, "list.select_post");
        assert_eq!(outlines(cx), ["panel"], "the keys in the thread's posts");
        run(cx, "go.search");
        assert_eq!(outlines(cx), ["bar"], "the keys in the ⌘K bar: its ring alone");
        root.update_in(cx, |r, window, cx| r.search_escape(window, cx));
        assert_eq!(outlines(cx), ["panel"], "Esc: back in the posts, with the panel's mark");
        run(cx, "focus.sidebar");
        assert_eq!(outlines(cx), ["sidebar"], "and the sidebar again");
    }

    /// The divider between the thread and the terminal beside it: dragged, each side keeps 20 rems; each thread keeps
    /// where you left it, in the layouts file once the drag is over, and has it again when it opens.
    #[cfg(target_os = "macos")]
    #[gpui::test]
    fn the_divider_drags_within_the_minimums_and_each_thread_keeps_its_own(cx: &mut TestAppContext) {
        use gpui::{Modifiers, MouseButton, point};
        cx.update(|cx| next_theme::install(cx, "day"));
        let file = std::env::temp_dir().join(format!("next-layouts-root-{}.json", std::process::id()));
        let _ = std::fs::remove_file(&file);
        let f = file.clone();
        let (root, cx) = cx.add_window_view(move |window, cx| {
            next_ui::a11y::attach_untethered(window, cx, next_ui::APP_NAME);
            let mut r = Root::new(next_board::fixture(), Settings::default(), window, cx);
            r.layouts = Layouts::load_from(&f);
            r
        });
        cx.simulate_resize(size(px(1600.), px(900.)));
        cx.update(|_, cx| a11y::add_screen(cx, &root));
        let window = cx.update(|window, _| window.window_handle().window_id());
        let open = |root: &Entity<Root>, cx: &mut gpui::VisualTestContext, thread: &str| {
            root.update(cx, |r, _| {
                r.open_place(Place::Channel(thread.into()));
                r.area = Area::Thread;
            });
            cx.update(|window, cx| window.draw(cx).clear());
            cx.update(|window, cx| window.draw(cx).clear());
        };
        open(&root, cx, "ch_28818");
        assert!(root.read_with(cx, |r, _| r.rects.borrow().get(&A_DIVIDER).is_none()), "no divider with nothing beside the thread");
        assert!(key(&root, cx, "ctrl-`"), "Show Terminal");
        cx.update(|window, cx| window.draw(cx).clear());
        cx.update(|window, cx| window.draw(cx).clear());
        let rect = |cx: &mut gpui::VisualTestContext, id: u64| root.read_with(cx, |r, _| r.rects.borrow().get(&id).copied()).unwrap_or_else(|| panic!("{id} drawn"));
        let w = |b: Bounds<gpui::Pixels>| f32::from(b.size.width);
        let detail = rect(cx, A_DETAIL);
        let min = cx.update(|window, _| f32::from(window.rem_size())) * layout::MIN_REMS;
        assert!(w(detail) > 2. * min + 100., "room to drag: {} px", w(detail));
        assert!((w(rect(cx, A_BESIDE)) - w(detail) / 2.).abs() < 2., "half each to start");

        let drag = |cx: &mut gpui::VisualTestContext, to: f32| {
            let d = rect(cx, A_DIVIDER).center();
            let none = Modifiers::default();
            cx.simulate_mouse_down(d, MouseButton::Left, none);
            cx.simulate_mouse_move(point(d.x - px(8.), d.y), Some(MouseButton::Left), none);
            cx.simulate_mouse_move(point(px(to), d.y), Some(MouseButton::Left), none);
            cx.simulate_mouse_up(point(px(to), d.y), MouseButton::Left, none);
            cx.update(|window, cx| window.draw(cx).clear());
            cx.update(|window, cx| window.draw(cx).clear());
        };
        // far left: the thread keeps its 20 rems
        drag(cx, f32::from(detail.left()) + 5.);
        let share = root.read_with(cx, |r, _| r.pane_share());
        assert!((share - (w(detail) - min) / w(detail)).abs() < 1e-4, "share {share}");
        assert!((w(rect(cx, A_POSTS)) - min).abs() < 2., "the thread at its narrowest: {} px", w(rect(cx, A_POSTS)));
        // far right: the terminal keeps its 20 rems
        drag(cx, f32::from(detail.right()) - 5.);
        assert!((w(rect(cx, A_BESIDE)) - min).abs() < 2., "the terminal at its narrowest: {} px", w(rect(cx, A_BESIDE)));
        // somewhere between: it's what this thread keeps, written once the drag is over
        drag(cx, f32::from(detail.left()) + w(detail) * 0.6);
        let planning = root.read_with(cx, |r, _| r.pane_share());
        assert!((planning - 0.4).abs() < 0.01, "share {planning}");
        assert!(!root.read_with(cx, |r, _| r.layouts.is_dirty()), "saved when the drag ended");
        assert!((Layouts::load_from(&file).pane("ch_28818") - planning).abs() < 0.001, "in the file");

        // another thread: half, as nothing was left there; back: where it was
        open(&root, cx, "ch_17421");
        assert_eq!(root.read_with(cx, |r, _| r.pane_share()), layout::PANE_SHARE);
        assert!((w(rect(cx, A_BESIDE)) - w(detail) / 2.).abs() < 2., "the terminal stays beside it, half the column");
        open(&root, cx, "ch_28818");
        assert!((w(rect(cx, A_BESIDE)) - planning * w(detail)).abs() < 2., "Planning's divider where it was left");

        // the divider is in the tree: a splitter with the terminal's share, and a step from its keys
        let node = cx.update(|_, cx| a11y::nodes(cx, window).into_iter().find(|(id, _)| id.0 == A_DIVIDER)).expect("the divider's node");
        assert_eq!(node.1.role(), Role::Splitter);
        assert_eq!(node.1.numeric_value(), Some(40.));
        let req = ActionRequest { action: A11yAction::Decrement, target_tree: next_ui::accesskit::TreeId::ROOT, target_node: NodeId(A_DIVIDER), data: None };
        cx.update(|_, cx| root.update(cx, |r, cx| r.act(&req, cx)));
        assert!((root.read_with(cx, |r, _| r.pane_share()) - (planning - layout::STEP)).abs() < 1e-4);
        assert!((Layouts::load_from(&file).pane("ch_28818") - (planning - layout::STEP)).abs() < 0.001, "a step is written at once");
        let _ = std::fs::remove_file(&file);
    }

    #[cfg(target_os = "macos")]
    #[gpui::test]
    fn the_terminals_screen_fills_the_window_and_is_in_the_tree_only_while_open(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "day"));
        let (root, cx) = cx.add_window_view(|window, cx| {
            next_ui::a11y::attach_untethered(window, cx, next_ui::APP_NAME);
            Root::new(next_board::fixture(), Settings::default(), window, cx)
        });
        cx.update(|_, cx| a11y::add_screen(cx, &root));
        let window = cx.update(|window, _| window.window_handle().window_id());
        let has = |ids: &[u64], r: std::ops::Range<u64>| ids.iter().any(|id| r.contains(id));
        let (pane, screen) = (140_000..141_000, 141_000..142_000);

        // the sidebar's row
        let row = root.read_with(cx, |r, _| r.rows.iter().position(|x| x.place() == Some(&Place::Terminals))).expect("a Terminals row");
        root.update(cx, |r, _| {
            r.cursor = row;
            r.area = Area::Sidebar;
        });
        assert!(key(&root, cx, "l"), "l (sidebar.open) on the row opens it");
        cx.update(|window, cx| window.draw(cx).clear());
        let open = ids(cx, window);
        assert!(has(&open, screen.clone()), "the Terminals screen's nodes");
        assert!(has(&open, pane.clone()), "its terminal's nodes");
        assert!(!open.contains(&A_THREADS) && !has(&open, 110_000..120_000), "no thread list, no reply box");
        let names: Vec<String> = cx.update(|_, cx| a11y::nodes(cx, window)).into_iter().filter(|(id, _)| id.0 == 140_002).filter_map(|(_, n)| n.label().map(str::to_string)).collect();
        assert_eq!(names, ["Terminal: ~/vel29 on mac-m4"], "the terminal is a node with a name");
        // the list has the keys: ↓ picks the agent's session, ↩ gives it the keyboard
        cx.simulate_keystrokes("down");
        cx.update(|window, cx| window.draw(cx).clear());
        let picked = root.read_with(cx, |r, cx| r.terminals.shown_ids(true, false, cx));
        assert_eq!(picked.len(), 1);
        cx.simulate_keystrokes("enter");
        cx.update(|window, cx| window.draw(cx).clear());
        assert!(cx.update(|window, cx| Terminals::focused(window, cx)), "↩ gives the terminal the keys");
        assert_eq!(cx.update(|window, cx| a11y::focused(cx, window)).0, 140_002, "the tree's focus is the terminal");

        // another full-window screen: none of the terminal's nodes
        root.update(cx, |r, _| r.open_place(Place::Files));
        cx.update(|window, cx| window.draw(cx).clear());
        let files = ids(cx, window);
        assert!(!has(&files, pane) && !has(&files, screen), "no terminal nodes with Files open");
        assert!(!cx.update(|window, cx| Terminals::focused(window, cx)), "a terminal that isn't drawn doesn't keep the keys");
    }

    #[cfg(target_os = "macos")]
    #[gpui::test]
    fn the_terminal_beside_a_thread_takes_the_keys_and_gives_them_back(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "day"));
        let board = next_board::fixture();
        let channel = "ch_28818".to_string();
        let (root, cx) = cx.add_window_view(|window, cx| {
            next_ui::a11y::attach_untethered(window, cx, next_ui::APP_NAME);
            Root::new(board, Settings::default(), window, cx)
        });
        cx.update(|_, cx| a11y::add_screen(cx, &root));
        let window = cx.update(|window, _| window.window_handle().window_id());
        root.update(cx, |r, _| {
            r.open_place(Place::Channel(channel.clone()));
            let ix = r.items.iter().position(|i| i.thread.as_deref() == Some("ch_28818")).expect("the thread");
            r.open_item(ix);
            r.area = Area::List;
        });
        cx.update(|window, cx| window.draw(cx).clear());
        assert!(!ids(cx, window).iter().any(|id| (140_000..141_000).contains(id)), "no terminal until it's asked for");

        // Show Terminal (⌃`): velocity posts in the thread, so their session opens beside it, with the keys
        assert!(key(&root, cx, "ctrl-`"));
        cx.update(|window, cx| window.draw(cx).clear());
        let pane = root.read_with(cx, |r, _| r.terminals.beside_pane()).expect("a terminal beside the thread");
        pane.read_with(cx, |p, _| {
            assert_eq!(p.id(), "term_11");
            assert!(p.streamed(), "its bytes are the board's stream");
            let canned: usize = next_board::terminal_stream::CANNED_SESSION.iter().map(|c| c.len()).sum();
            assert_eq!(p.bytes_in(), canned, "the canned session, all of it");
            assert!(String::from_utf8_lossy(&p.received()).contains("vel29-composer"));
        });
        assert!(cx.update(|window, cx| Terminals::focused(window, cx)), "the terminal has the keyboard");
        let open = ids(cx, window);
        assert!(open.iter().any(|id| (140_000..141_000).contains(id)), "the terminal is in the tree");
        assert!(open.iter().any(|id| (100_000..110_000).contains(id)), "beside the thread's posts");

        // a terminal keeps every key without ⌘: none of them are the window's
        for k in ["j", "g", "ctrl-w", "ctrl-c", "escape", "ctrl-`", "shift-g"] {
            assert!(!key(&root, cx, k), "{k} goes to the terminal");
        }
        assert!(root.read_with(cx, |r, _| r.sidebar_shown));
        // ⌘ keys are still the window's
        assert!(key(&root, cx, "cmd-b"), "⌘B is the window's");
        assert!(!root.read_with(cx, |r, _| r.sidebar_shown), "⌘B hid the sidebar");
        assert!(key(&root, cx, "cmd-b"));
        // ⌘= with the terminal focused zooms its text, not the window
        let zoom = root.read_with(cx, |r, _| r.zoom);
        key(&root, cx, "cmd-=");
        assert_eq!(root.read_with(cx, |r, _| r.zoom), zoom, "the window's zoom stays");
        assert_eq!(pane.read_with(cx, |p, _| p.stats.last_action.clone()).as_deref(), Some("terminal.font_bigger"));

        // the keys go back: Focus the Sidebar takes them, and the sidebar's own keys work again
        cx.update(|window, cx| root.update(cx, |r, cx| r.run("focus.sidebar", window, cx)));
        cx.update(|window, cx| window.draw(cx).clear());
        assert!(!cx.update(|window, cx| Terminals::focused(window, cx)), "the terminal gave the keys back");
        let before = root.read_with(cx, |r, _| r.cursor);
        assert!(key(&root, cx, "j"), "j is the sidebar's again");
        assert_ne!(root.read_with(cx, |r, _| r.cursor), before);
        assert!(root.read_with(cx, |r, _| r.terminals.beside_pane()).is_some(), "the terminal stays open beside the thread");
    }

    /// dd-panes-term (VEL-103): ⌃⌘A on an agent's session beside the thread: only a live shell this Mac opened can let
    /// an agent in, so the status says so and nothing comes up; Take Back with nobody in says that.
    #[cfg(target_os = "macos")]
    #[gpui::test]
    fn let_an_agent_in_is_for_a_shell_this_mac_opened_and_says_why_not(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "day"));
        let board = next_board::fixture();
        let channel = "ch_28818".to_string();
        let (root, cx) = cx.add_window_view(|window, cx| Root::new(board, Settings::default(), window, cx));
        root.update(cx, |r, _| {
            r.open_place(Place::Channel(channel.clone()));
            let ix = r.items.iter().position(|i| i.thread.as_deref() == Some("ch_28818")).expect("the thread");
            r.open_item(ix);
            r.area = Area::List;
        });
        cx.update(|window, cx| window.draw(cx).clear());
        assert!(key(&root, cx, "ctrl-`"));
        cx.update(|window, cx| window.draw(cx).clear());
        let pane = root.read_with(cx, |r, _| r.terminals.beside_pane()).expect("velocity's session beside the thread");
        assert!(!cx.update(|window, cx| root.update(cx, |r, cx| r.run("terminal.let_agent", window, cx))));
        assert_eq!(root.read_with(cx, |r, _| r.status.clone()), "Only a live shell this Mac opened can let an agent in");
        assert!(pane.read_with(cx, |p, _| p.letting().is_none()), "no picker");
        assert!(!cx.update(|window, cx| root.update(cx, |r, cx| r.run("terminal.take_back", window, cx))));
        assert_eq!(root.read_with(cx, |r, _| r.status.clone()), "No agent is in the terminal to take it back from");
    }

    /// dd-panes-term (VEL-103): a terminal's link (`pointman://terminal/term_12`) opens its panel beside the focused one,
    /// with the keys (the fixture holds every terminal's key); followed again from elsewhere, that panel takes them and no
    /// second opens; one the board doesn't list says so.
    #[cfg(target_os = "macos")]
    #[gpui::test]
    fn a_terminals_link_opens_its_panel(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "day"));
        let board = next_board::fixture();
        let channel = "ch_28818".to_string();
        let (root, cx) = cx.add_window_view(|window, cx| Root::new(board, Settings::default(), window, cx));
        let draw = |cx: &mut gpui::VisualTestContext| {
            cx.run_until_parked();
            cx.update(|window, cx| window.draw(cx).clear());
            cx.run_until_parked();
            cx.update(|window, cx| window.draw(cx).clear());
        };
        root.update(cx, |r, _| {
            r.open_place(Place::Channel(channel.clone()));
            let ix = r.items.iter().position(|i| i.thread.as_deref() == Some("ch_28818")).expect("the thread");
            r.open_item(ix);
        });
        draw(cx);
        let shows = |root: &Entity<Root>, cx: &mut gpui::VisualTestContext| {
            root.read_with(cx, |r, cx| {
                r.panels
                    .tiles
                    .leaves()
                    .iter()
                    .filter_map(|t| match t.content.key().and_then(|k| r.panels.held.get(&k)) {
                        Some(panels::Panel::Terminal(v, _)) => Some((t.id, crate::terminals::panel_shows(v, cx))),
                        _ => None,
                    })
                    .collect::<Vec<_>>()
            })
        };
        assert!(shows(&root, cx).is_empty());
        root.update(cx, |r, cx| {
            r.open_link("pointman://terminal/term_12", cx);
        });
        draw(cx);
        let got = shows(&root, cx);
        assert_eq!(got.len(), 1, "{got:?}");
        assert_eq!(got[0].1.as_deref(), Some("term_12"), "its panel shows it");
        assert_eq!(root.read_with(cx, |r, _| r.panels.tiles.focused), got[0].0, "with the keys");

        // followed again from the thread's panel: the same panel takes the keys, no second one
        let thread_tile = root.read_with(cx, |r, _| r.panels.tiles.leaves().iter().map(|t| t.id).find(|t| *t != got[0].0)).expect("the thread's");
        root.update(cx, |r, cx| {
            r.panels.tiles.focus(thread_tile);
            r.open_link("pointman://terminal/term_12", cx);
        });
        draw(cx);
        assert_eq!(shows(&root, cx), got, "no second panel");
        assert_eq!(root.read_with(cx, |r, _| r.panels.tiles.focused), got[0].0);

        // a terminal the board doesn't list
        root.update(cx, |r, cx| {
            r.open_link("pointman://terminal/term_404", cx);
        });
        draw(cx);
        assert_eq!(root.read_with(cx, |r, _| r.status.clone()), "Couldn't find that terminal on this board");
    }

    #[gpui::test]
    fn the_vim_setting_switches_the_open_reply_box(cx: &mut TestAppContext) {
        cx.update(|cx| {
            next_theme::install(cx, "day");
            next_ui::text_input::bind_keys(cx);
        });
        let (root, cx) = cx.add_window_view(|window, cx| {
            next_ui::a11y::attach_untethered(window, cx, next_ui::APP_NAME);
            Root::new(next_board::fixture(), Settings::default(), window, cx)
        });
        let mode = |cx: &mut gpui::VisualTestContext| cx.read_entity(&root, |r, cx| r.reply.read(cx).vim_mode());
        let text = |cx: &mut gpui::VisualTestContext| cx.read_entity(&root, |r, cx| r.reply.read(cx).text(cx));
        root.update(cx, |r, cx| {
            r.reply.update(cx, |b, cx| {
                b.set_drafts(next_reply::drafts::Drafts::in_memory()); // not your drafts file
                b.open(Target::thread("ch_28818"), cx)
            })
        });
        cx.update(|window, cx| window.draw(cx).clear());
        assert_eq!(mode(cx), None, "off, as the settings start");
        cx.simulate_input("hi");
        cx.simulate_keystrokes("escape");
        assert_eq!(text(cx), "hi");

        // turned on (Settings › General › Vim keys writes the file; check_settings reads it into take_settings)
        let on = Settings { vim: true, ..Settings::default() };
        root.update_in(cx, |r, window, cx| r.take_settings(on.clone(), window, cx));
        assert_eq!(mode(cx), Some(next_reply::vim::Mode::Insert), "the open box has the vim keys, typing");
        root.update(cx, |r, cx| r.reply.update(cx, |b, cx| b.focus(cx)));
        cx.update(|window, cx| window.draw(cx).clear());
        cx.simulate_keystrokes("escape");
        assert_eq!(mode(cx), Some(next_reply::vim::Mode::Normal), "Esc: normal mode, the box keeps the keys");
        cx.simulate_keystrokes("x");
        assert_eq!(text(cx), "h", "x in normal mode");

        // and off: letters type again, the text kept
        root.update_in(cx, |r, window, cx| r.take_settings(Settings::default(), window, cx));
        assert_eq!(mode(cx), None);
        cx.simulate_input("o");
        assert_eq!(text(cx), "ho");
    }

    /// VEL-108: your keys are core's (`app.keys.<id>`), as the Swift app's: in force at launch, and again when they
    /// change there (another device, the Swift app's Settings), with the menus' keys; this Mac's file has no say.
    #[gpui::test]
    fn your_keys_come_from_core_and_follow_a_change_there(cx: &mut TestAppContext) {
        let board = next_board::fixture_with(|f| {
            f.your_keys.insert("app.keys.go.inbox".into(), vec!["opt+cmd+9".into()]);
        });
        let (root, vcx) = planning(board.clone(), cx);
        let inbox = |vcx: &mut gpui::VisualTestContext| root.read_with(vcx, |r, _| (r.keys.label("go.inbox"), r.keys.menu_key("go.inbox").map(|k| k.gpui())));
        assert_eq!(inbox(vcx), ("⌥⌘9".to_string(), Some("alt-cmd-9".to_string())), "from core at launch");
        // core's config.updated, read again: the board has the new one
        board.borrow_mut().set_config(vec![("app.keys.go.inbox".into(), serde_json::json!(["ctrl+cmd+i"]))]).unwrap();
        root.update(vcx, |r, cx| r.sync_board(cx));
        assert_eq!(inbox(vcx), ("⌃⌘I".to_string(), Some("ctrl-cmd-i".to_string())), "followed, no restart");
        // back to its own keys there
        board.borrow_mut().set_config(vec![("app.keys.go.inbox".into(), serde_json::Value::Null)]).unwrap();
        root.update(vcx, |r, cx| r.sync_board(cx));
        let own = root.read_with(vcx, |r, _| r.keys.action("go.inbox").unwrap().defaults.iter().map(|t| t.symbol()).collect::<Vec<_>>().join(" or "));
        assert_eq!(inbox(vcx).0, own);
    }

    /// The node the window's tree says has the keys, and its role. It must be in the tree and not the window's own
    /// node: for a window, macOS's adapter answers AXFocusedUIElement with nothing, and agent-desktop's headless `press`
    /// then refuses to send keys ("no verified focused element").
    fn ax_focus(cx: &mut gpui::VisualTestContext) -> (u64, Role) {
        cx.update(|window, cx| window.draw(cx).clear());
        cx.update(|window, cx| {
            let id = a11y::focused(cx, window);
            let nodes = a11y::nodes(cx, window.window_handle().window_id());
            let role = nodes.iter().find(|(n, _)| *n == id).map(|(_, n)| n.role());
            let role = role.unwrap_or_else(|| panic!("the focused node {} is in the tree", id.0));
            assert_ne!(role, Role::Window, "the focused node is below the window");
            (id.0, role)
        })
    }

    #[gpui::test]
    fn the_tree_has_a_focused_node_wherever_the_keys_are(cx: &mut TestAppContext) {
        cx.update(|cx| {
            next_theme::install(cx, "day");
            next_ui::text_input::bind_keys(cx);
        });
        let board = next_board::fixture();
        let (root, cx) = cx.add_window_view(|window, cx| {
            next_ui::a11y::attach_untethered(window, cx, next_ui::APP_NAME);
            Root::new(board, Settings::default(), window, cx)
        });
        cx.update(|_, cx| a11y::add_screen(cx, &root));
        root.update(cx, |r, cx| r.reply.update(cx, |b, _| b.set_drafts(next_reply::drafts::Drafts::in_memory())));

        // the window open, before main.rs gives it the keys: nothing has GPUI's focus, so the window's root view
        assert_eq!(ax_focus(cx), (A_ROOT, Role::Group), "no focus: the root view");

        // after launch: main.rs focuses the window's handle, and the keys are in the sidebar
        root.update_in(cx, |r, window, _| window.focus(&r.focus));
        assert_eq!(ax_focus(cx), (A_SIDE, Role::List), "after launch: the sidebar");

        // the keys move to Today's panel and back (VEL-208): its first todo, then the sidebar
        root.update_in(cx, |r, window, cx| r.open_side_panel(sidebar::SidePanel::Today, window, cx));
        assert_eq!(ax_focus(cx), (next_today::A_ROW0, Role::CheckBox), "Today's first todo");
        root.update_in(cx, |r, window, cx| r.run("focus.sidebar", window, cx));
        assert_eq!(ax_focus(cx), (A_SIDE, Role::List), "the sidebar again");
        // Today's panel closed: the thread alone, at the window's own ids (with two panels, each has its own scope)
        root.update_in(cx, |r, window, cx| {
            let tile = r.today_tile();
            r.close_panel(tile, window, cx);
        });

        // the Inbox's list (a channel has none: MB-821), then the reply box typing: its field
        root.update(cx, |r, _| {
            r.open_place(Place::Inbox);
            r.area = Area::List;
        });
        assert_eq!(ax_focus(cx), (A_THREADS, Role::List), "the Inbox open, the keys in the list");
        root.update_in(cx, |r, window, cx| r.run("list.reply", window, cx));
        let (field, role) = ax_focus(cx);
        assert!((110_000..120_000).contains(&field), "the reply box's field, not {field} ({role:?})");

        // Esc out of the reply box: the keys go back to the posts, GPUI's focus to the window's handle
        cx.simulate_keystrokes("escape");
        assert_eq!(root.read_with(cx, |r, _| r.area), Area::Thread);
        assert!(cx.update(|window, cx| root.read(cx).focus.is_focused(window)), "the window's handle has the keys");
        assert_eq!(ax_focus(cx), (next_posts::post::A_ROOT, Role::List), "after Esc: the thread's posts");

        // and the sidebar alone has them again
        root.update_in(cx, |r, window, cx| r.run("focus.sidebar", window, cx));
        assert_eq!(ax_focus(cx), (A_SIDE, Role::List), "the sidebar after the thread");
    }

    /// Keyboard Shortcuts: ⌘/ from anywhere and ? in the thread list open the sheet (a dialog in the tree, with the focus);
    /// Esc closes it; ⌘K's "Keyboard Shortcuts" row opens it too.
    #[gpui::test]
    fn the_key_map_opens_by_its_keys_and_from_jump_to(cx: &mut TestAppContext) {
        cx.update(|cx| {
            next_theme::install(cx, "night");
            next_ui::text_input::bind_keys(cx);
        });
        let (root, cx) = cx.add_window_view(|window, cx| {
            next_ui::a11y::attach_untethered(window, cx, next_ui::APP_NAME);
            Root::new(next_board::fixture(), Settings::default(), window, cx)
        });
        cx.update(|window, cx| {
            a11y::add_screen(cx, &root);
            window.focus(&root.read(cx).focus);
        });
        let sheet_focused = |cx: &mut gpui::VisualTestContext| ax_focus(cx).0 == keymap::A_KEYMAP;
        assert!(key(&root, cx, "cmd-/"), "⌘/");
        assert!(root.read_with(cx, |r, _| r.keymap));
        assert!(sheet_focused(cx), "the sheet has the focus");
        assert!(key(&root, cx, "escape"));
        assert!(!root.read_with(cx, |r, _| r.keymap), "Esc closes it");
        // ? in the thread list
        root.update(cx, |r, _| {
            r.open_place(Place::Inbox);
            r.area = Area::List;
        });
        assert!(key(&root, cx, "shift-/"), "? (⇧/)");
        assert!(root.read_with(cx, |r, _| r.keymap), "? in the list");
        assert!(key(&root, cx, "escape"));
        // from the ⌘K bar's Go to: "short" ↩
        assert!(key(&root, cx, "cmd-k"));
        cx.simulate_input("short");
        cx.run_until_parked();
        assert_eq!(root.read_with(cx, |r, _| r.search.go.first().map(|i| i.title.clone())).as_deref(), Some("Keyboard Shortcuts"));
        assert!(key(&root, cx, "enter"));
        root.read_with(cx, |r, _| assert!(r.keymap && !r.searching(), "the bar emptied, the key map up"));
    }

    fn updates_root(cx: &mut TestAppContext) -> (Entity<Root>, &mut gpui::VisualTestContext) {
        cx.update(|cx| {
            next_theme::install(cx, "night");
            next_ui::text_input::bind_keys(cx);
        });
        let (root, cx) = cx.add_window_view(|window, cx| {
            next_ui::a11y::attach_untethered(window, cx, next_ui::APP_NAME);
            let mut r = Root::new(next_board::fixture(), Settings::default(), window, cx);
            // a release build: the fixture's list has a newer one of Next's (and a newer one of the Mac app's)
            r.updater = next_updates::Updater::new(next_updates::Channel::Next, Some("202611061200".into()), "0.0.0", next_updates::Feed::Fixture);
            r.publish_updates(cx);
            r
        });
        cx.update(|window, cx| {
            a11y::add_screen(cx, &root);
            window.focus(&root.read(cx).focus);
        });
        (root, cx)
    }

    fn arm(root: &Entity<Root>, cx: &mut gpui::VisualTestContext) {
        root.update(cx, |r, _| r.update_shown = Some(Instant::now() - next_updates::ARM_AFTER));
    }

    /// Check for Updates… (⌃⌘U): the prompt at once, over another sheet, Hide while it checks, then how it ended (Next's
    /// own build, not the Mac app's newer one); the prompt has the focus; ↩ waits a moment for a build that's out, then
    /// closes it; Settings › General › Updates says so.
    #[gpui::test]
    fn check_for_updates_shows_the_prompt_at_once_and_how_it_ended(cx: &mut TestAppContext) {
        let (root, cx) = updates_root(cx);
        let status = |cx: &mut gpui::VisualTestContext| cx.update(|_, cx| cx.global::<next_settings::rows::Updates>().status.clone());
        assert_eq!(status(cx), "Not checked yet");
        assert!(key(&root, cx, "cmd-/"), "the key map's sheet up first");
        assert!(key(&root, cx, "ctrl-cmd-u"), "⌃⌘U");
        root.read_with(cx, |r, _| {
            assert!(r.updater.prompting && !r.keymap, "the prompt at once, the other sheet gone");
            assert!(r.updater.busy());
            assert_eq!(r.updater.button(), next_updates::Button::Hide);
        });
        cx.run_until_parked();
        root.read_with(cx, |r, _| {
            assert_eq!(r.updater.title(), "Pointman 202611071030 is out", "Next's newest: not the Mac app's 202611071500");
            assert!(r.updater.prompting, "asked: it shows how it ended");
        });
        assert_eq!(status(cx), "202611071030 is out");
        assert_eq!(ax_focus(cx), (updates::A_UPDATE, Role::Dialog), "the prompt has the focus");
        let ok = cx.update(|window, cx| a11y::nodes(cx, window.window_handle().window_id())).into_iter().find(|(n, _)| n.0 == updates::A_UPDATE_OK);
        assert!(ok.as_ref().is_some_and(|(_, n)| n.label() == Some("OK") && n.is_disabled()), "OK, not armed yet");
        root.update(cx, |r, _| r.update_shown = Some(Instant::now()));
        assert!(key(&root, cx, "enter"), "the prompt's key");
        assert!(root.read_with(cx, |r, _| r.updater.prompting), "↩ just after it shows does nothing");
        assert!(key(&root, cx, "j"), "a plain key stops at the prompt");
        assert!(!root.update(cx, |r, cx| r.update_key(&Keystroke::parse("cmd-k").unwrap(), cx)), "⌘ keys go on to the window");
        arm(&root, cx);
        assert!(key(&root, cx, "enter"));
        root.read_with(cx, |r, _| {
            assert!(!r.updater.prompting, "↩ is OK: closed");
            assert_eq!(r.updater.seen.as_deref(), Some("202611071030"), "not offered again by itself");
        });
        assert_ne!(ax_focus(cx).0, updates::A_UPDATE);
    }

    /// A build that's out, found by the check by itself, waits for a quiet moment: not just after a key, not while a
    /// reply is half typed, not under another sheet; then the prompt shows, Esc waits a moment and then closes it,
    /// and the next check by itself doesn't offer it again.
    #[gpui::test]
    fn updates_a_build_thats_out_waits_for_a_quiet_moment(cx: &mut TestAppContext) {
        let (root, cx) = updates_root(cx);
        let quiet = |root: &Entity<Root>, cx: &mut gpui::VisualTestContext| root.update(cx, |r, _| r.last_key = Instant::now() - next_updates::QUIET_FOR);
        let check = |root: &Entity<Root>, cx: &mut gpui::VisualTestContext| {
            root.update_in(cx, |r, window, cx| {
                let feed = r.updater.begin_by_itself(jiff::Timestamp::now()).expect("it checks");
                r.updates_read(feed.read(), window, cx);
            })
        };
        let offered = |root: &Entity<Root>, cx: &mut gpui::VisualTestContext| root.update_in(cx, |r, window, cx| r.offer_if_quiet(window, cx) && r.updater.prompting);
        check(&root, cx);
        assert!(!root.read_with(cx, |r, _| r.updater.prompting), "a key a moment ago (the window's opening): it waits");
        // a reply half typed
        root.update(cx, |r, cx| {
            r.reply.update(cx, |b, cx| {
                b.set_drafts(next_reply::drafts::Drafts::in_memory()); // not your drafts file
                b.open(Target::thread("ch_28818"), cx)
            })
        });
        cx.update(|window, cx| window.draw(cx).clear());
        cx.simulate_input("hi");
        assert_eq!(cx.read_entity(&root, |r, cx| r.reply.read(cx).text(cx)), "hi");
        quiet(&root, cx);
        assert!(!offered(&root, cx), "a reply half typed: it waits");
        root.update_in(cx, |r, window, cx| {
            r.reply.update(cx, |b, cx| b.input().update(cx, |i, cx| i.set_text("", cx)));
            window.focus(&r.focus);
        });
        // another sheet up
        assert!(key(&root, cx, "cmd-/"));
        quiet(&root, cx);
        assert!(!offered(&root, cx), "under the key map: it waits");
        assert!(key(&root, cx, "escape"));
        quiet(&root, cx);
        assert!(offered(&root, cx), "quiet, nothing typed, no sheet: the prompt");
        assert!(key(&root, cx, "escape"));
        assert!(root.read_with(cx, |r, _| r.updater.prompting), "Esc just after it shows does nothing");
        arm(&root, cx);
        assert!(key(&root, cx, "escape"));
        assert!(!root.read_with(cx, |r, _| r.updater.prompting), "then Esc closes it");
        // four hours on, the same build: not again
        check(&root, cx);
        quiet(&root, cx);
        assert!(!offered(&root, cx));
    }

    /// VEL-208: Today is a panel beside what's open, not the middle column. Its sidebar row and ⌃⌘N open it with its
    /// keys, the one there is (a second ask focuses it); a Waiting on you card opens its thread beside it and Today stays;
    /// Needs you's ring opens the Needs you panel; ← on a todo gives the keys back to the sidebar; Today is in the tree
    /// only while a panel shows it.
    #[gpui::test]
    fn today_is_a_panel_and_its_cards_open_beside_it(cx: &mut TestAppContext) {
        cx.update(|cx| {
            next_theme::install(cx, "night");
            next_ui::text_input::bind_keys(cx);
        });
        let (root, cx) = cx.add_window_view(|window, cx| {
            next_ui::a11y::attach_untethered(window, cx, next_ui::APP_NAME);
            Root::new(next_board::fixture(), Settings::default(), window, cx)
        });
        cx.update(|window, cx| {
            a11y::add_screen(cx, &root);
            window.focus(&root.read(cx).focus);
        });
        let in_tree = |cx: &mut gpui::VisualTestContext| {
            cx.update(|window, cx| window.draw(cx).clear());
            cx.update(|window, cx| a11y::nodes(cx, window.window_handle().window_id()).iter().any(|(n, _)| n.0 == next_today::A_ROOT))
        };
        let todays = |cx: &mut gpui::VisualTestContext| root.read_with(cx, |r, _| r.panels.held.values().filter(|p| matches!(p, panels::Panel::Today(_))).count());
        assert!(!root.read_with(cx, |r, _| r.list_shown()), "no middle column");
        assert!(!in_tree(cx), "no panel shows Today yet");
        assert!(root.read_with(cx, |r, _| r.rows.iter().any(|x| x.panel() == Some(sidebar::SidePanel::Today))), "its sidebar row opens a panel");
        root.update_in(cx, |r, window, cx| r.open_side_panel(sidebar::SidePanel::Today, window, cx));
        assert!(in_tree(cx), "Today is drawn, in the tree");
        assert!(root.read_with(cx, |r, _| matches!(r.panels.focused_panel(), Some(panels::Panel::Today(_)))), "its panel is focused");
        assert!(cx.update(|window, cx| root.read(cx).today.read(cx).has_keys(window, cx)), "Today has the keys");
        root.update_in(cx, |r, window, cx| r.open_side_panel(sidebar::SidePanel::Today, window, cx));
        assert_eq!(todays(cx), 1, "one Today");
        // a card: its thread beside Today, which stays
        let cards: Vec<String> = root.read_with(cx, |r, _| r.board.borrow().needs_you().into_iter().map(|t| t.id).collect());
        assert!(cards.len() >= 2, "Waiting on you's threads: {cards:?}");
        let second = cards[1].clone();
        let link = format!("messageboard://channel/{}", second.trim_start_matches("ch_"));
        root.update_in(cx, |r, window, cx| r.today_event(&next_today::TodayEvent::Open(link), window, cx));
        assert_eq!(root.read_with(cx, |r, _| r.current_thread()).as_deref(), Some(second.as_str()), "the card's thread beside it");
        assert_eq!(todays(cx), 1, "Today stays");
        // the keys back into Today: ← on its first todo gives them to the sidebar
        root.update_in(cx, |r, window, cx| r.open_side_panel(sidebar::SidePanel::Today, window, cx));
        cx.update(|window, cx| window.draw(cx).clear());
        assert!(cx.update(|window, cx| root.read(cx).today.read(cx).has_keys(window, cx)), "Today has the keys");
        cx.simulate_keystrokes("left");
        cx.update(|window, cx| window.draw(cx).clear());
        assert_eq!(root.read_with(cx, |r, _| r.area), Area::Sidebar);
        assert!(cx.update(|window, cx| root.read(cx).focus.is_focused(window)), "the window's handle has them");
        // Needs you's ring: the Needs you panel, Today staying (VEL-156: decision_jumps.rs has the rest)
        root.update_in(cx, |r, window, cx| r.today_event(&next_today::TodayEvent::Open("messageboard://inbox".into()), window, cx));
        assert!(root.read_with(cx, |r, _| matches!(r.panels.focused_panel(), Some(panels::Panel::NeedsYou))), "its panel, focused");
        assert_eq!(todays(cx), 1, "Today stays");
        // New Todo from there: Today's panel again, typing
        root.update_in(cx, |r, window, cx| r.run("today.add_todo", window, cx));
        cx.update(|window, cx| window.draw(cx).clear());
        assert!(root.read_with(cx, |r, _| matches!(r.panels.focused_panel(), Some(panels::Panel::Today(_)))));
        assert!(cx.update(|window, cx| root.read(cx).today.read(cx).typing(window, cx)));
        assert_eq!(todays(cx), 1, "still one");
        // closed: out of the tree
        let tile = root.read_with(cx, |r, _| r.today_tile());
        root.update_in(cx, |r, window, cx| r.close_panel(tile, window, cx));
        assert!(!in_tree(cx), "Today isn't shown: not in the tree");
    }

    #[gpui::test]
    fn files_fills_the_window_and_only_it_is_in_the_tree(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "day"));
        let (root, cx) = cx.add_window_view(|window, cx| {
            next_ui::a11y::attach_untethered(window, cx, next_ui::APP_NAME);
            Root::new(next_board::fixture(), Settings::default(), window, cx)
        });
        cx.update(|_, cx| a11y::add_screen(cx, &root));
        let window = cx.update(|window, _| window.window_handle().window_id());
        let has = |ids: &[u64], r: std::ops::Range<u64>| ids.iter().any(|id| r.contains(id));
        root.update(cx, |r, _| r.open_place(Place::Files));
        cx.update(|window, cx| window.draw(cx).clear());
        let open = ids(cx, window);
        assert!(has(&open, 180_000..190_000), "Files' own nodes are there");
        assert!(!open.contains(&A_THREADS), "no thread list");
        assert!(!has(&open, 110_000..120_000), "no reply box");
    }

    /// VEL-191: the sidebar's Workflows row and ⇧⌘E open a Workflows panel beside the thread, with the keys; again, the
    /// same panel. Before, Workflows took the whole window.
    #[gpui::test]
    fn workflows_opens_in_a_panel_beside_the_thread(cx: &mut TestAppContext) {
        for from_sidebar in [true, false] {
            let (root, cx) = planning(next_board::fixture(), cx);
            let (thread, place) = root.read_with(cx, |r, _| (r.current_thread(), r.place.clone()));
            assert!(thread.is_some());
            for _ in 0..2 {
                root.update_in(cx, |r, window, cx| {
                    if from_sidebar {
                        let row = r.rows.iter().find(|x| x.title() == "Workflows").expect("its row");
                        let panel = row.panel().expect("it opens a panel");
                        r.open_side_panel(panel, window, cx);
                    } else {
                        assert!(r.run("go.workflows", window, cx));
                    }
                });
                cx.update(|window, cx| window.draw(cx).clear());
                root.read_with(cx, |r, _| {
                    assert!(matches!(r.panels.focused_panel(), Some(panels::Panel::Workflows(_))), "its panel has the keys");
                    assert_eq!(r.workflows_views().len(), 1, "one of them");
                    assert_eq!((r.place.clone(), r.area), (place.clone(), Area::Thread), "the window stays where it was");
                    assert_eq!(r.current_thread(), thread, "the thread beside it");
                });
            }
        }
    }

    // ---- links in posts (VEL-47 round 7)

    /// A window on `board` with the Planning thread open and drawn, its posts view made.
    fn planning(board: SharedBoard, cx: &mut TestAppContext) -> (Entity<Root>, &mut gpui::VisualTestContext) {
        cx.update(|cx| next_theme::install(cx, "day"));
        let channel = "ch_28818".to_string();
        let (root, cx) = cx.add_window_view(|window, cx| {
            next_ui::a11y::attach_untethered(window, cx, next_ui::APP_NAME);
            Root::new(board, Settings::default(), window, cx)
        });
        root.update(cx, |r, _| {
            r.open_place(Place::Channel(channel));
            let ix = r.items.iter().position(|i| i.thread.as_deref() == Some("ch_28818")).expect("the thread");
            r.open_item(ix);
            r.area = Area::List;
        });
        cx.update(|window, cx| window.draw(cx).clear());
        (root, cx)
    }

    /// A link tapped in the open thread's posts: what next-posts raises for a click on it (`PostCtx::emit`), through
    /// the handler Root gave the view.
    fn tap(root: &Entity<Root>, cx: &mut gpui::VisualTestContext, link: &str) {
        let v = root.read_with(cx, |r, _| r.posts_view.clone()).expect("the posts view");
        let ctx = v.read_with(cx, |v, _| v.ctx().clone());
        cx.update(|_, cx| ctx.emit(next_posts::PostEvent::Open(link.into()), cx));
        cx.update(|window, cx| window.draw(cx).clear());
    }

    fn status(root: &Entity<Root>, cx: &mut gpui::VisualTestContext) -> String {
        root.read_with(cx, |r, _| r.status.clone())
    }

    #[gpui::test]
    fn a_web_link_in_a_post_opens_in_your_browser_as_open_web_links_in_says(cx: &mut TestAppContext) {
        let url = "https://github.com/pointman-ai/pointman/commit/b4f3a42a";
        // "Your browser": opened there, nothing more said
        let (root, vcx) = planning(next_board::fixture_with(|f| f.links_open = next_board::LinksOpen::Browser), cx);
        assert_eq!(vcx.opened_url(), None);
        tap(&root, vcx, url);
        assert_eq!(vcx.opened_url().as_deref(), Some(url), "in the Mac's browser");
        assert_eq!(status(&root, vcx), "");
        assert_eq!(root.read_with(vcx, |r, _| r.current_thread()).as_deref(), Some("ch_28818"), "the thread stays open");
    }

    #[gpui::test]
    fn a_web_link_with_open_in_a_pane_and_page_panels_off_opens_in_the_browser_and_says_why(cx: &mut TestAppContext) {
        // app.toml's default, "A pane beside the thread", with page panels switched off (page.rs's PAGE_PANES): the
        // browser, and the status says so
        crate::page::force_panes(Some(false));
        let url = "https://spacesheep.dev/s/abc";
        let (root, vcx) = planning(next_board::fixture(), cx);
        tap(&root, vcx, url);
        assert_eq!(vcx.opened_url().as_deref(), Some(url));
        assert_eq!(status(&root, vcx), "Opened in your browser: page panels are switched off");
    }

    /// VEL-103: with page panels on, a web link tapped in a post opens in a page panel beside its thread, which takes
    /// the focus (page_links.rs has the rest)
    #[gpui::test]
    fn a_web_link_tapped_in_a_post_opens_a_page_panel_beside_its_thread(cx: &mut TestAppContext) {
        crate::page::force_panes(Some(true));
        let url = "https://spacesheep.dev/s/abc";
        let (root, vcx) = planning(next_board::fixture(), cx);
        tap(&root, vcx, url);
        vcx.run_until_parked();
        vcx.update(|window, cx| window.draw(cx).clear());
        assert_eq!(vcx.opened_url(), None, "not the browser");
        let page = root.read_with(vcx, |r, cx| match r.panels.focused_panel() {
            Some(panels::Panel::Page(v)) => Some((v.read(cx).url().to_string(), v.read(cx).thread().map(str::to_string))),
            _ => None,
        });
        assert_eq!(page, Some((url.to_string(), Some("ch_28818".to_string()))), "the focused panel is the page, from the open thread");
        assert_eq!(root.read_with(vcx, |r, _| r.current_thread()).as_deref(), Some("ch_28818"), "the thread stays open");
        assert_eq!(status(&root, vcx), "");
    }

    /// ⌘R while a page panel has the keys and its page hasn't (it couldn't open): its page's Reload, not the board's.
    #[gpui::test]
    fn cmd_r_with_a_page_panels_keys_reloads_its_page(cx: &mut TestAppContext) {
        crate::page::force_panes(Some(true));
        let (root, vcx) = planning(next_board::fixture(), cx);
        tap(&root, vcx, "https://example.com/");
        vcx.run_until_parked();
        vcx.update(|window, cx| window.draw(cx).clear());
        let page = root
            .read_with(vcx, |r, _| match r.panels.focused_panel() {
                Some(panels::Panel::Page(v)) => Some(v.clone()),
                _ => None,
            })
            .expect("the page panel");
        page.update(vcx, |p, _| p.fail_for_test(next_panes::web::NOT_FOUND));
        vcx.update(|window, cx| window.focus(&page.focus_handle(cx)));
        let done = vcx.update(|window, cx| root.update(cx, |r, cx| r.on_key(&Keystroke::parse("cmd-r").unwrap(), window, cx)));
        assert!(done, "⌘R is taken");
        assert_eq!(page.read_with(vcx, |p, _| p.failed()), None, "its page asked for again");
    }

    #[gpui::test]
    fn a_page_panel_sits_inside_its_panels_edge_as_drawn(cx: &mut TestAppContext) {
        crate::page::force_panes(Some(true));
        let (root, vcx) = planning(next_board::fixture(), cx);
        tap(&root, vcx, "https://example.com/");
        vcx.run_until_parked();
        let (page, tile, other) = root
            .read_with(vcx, |r, _| {
                let page = match r.panels.focused_panel() {
                    Some(panels::Panel::Page(v)) => Some(v.clone()),
                    _ => None,
                };
                let other = r.panels.tiles.leaves().iter().map(|t| t.id).find(|id| *id != r.panels.tiles.focused);
                page.map(|p| (p, r.panels.tiles.focused, other))
            })
            .expect("the page panel");
        let other = other.expect("the thread's panel beside it");
        // each frame, the edge the panels drew round it: the keys' while it has them, else the hairline
        let mut seen = vec![];
        for focused in [tile, other, tile] {
            root.update(vcx, |r, _| r.panels.tiles.focus(focused));
            vcx.update(|window, cx| window.draw(cx).clear());
            let marked = root.read_with(vcx, |r, _| r.marked_panel() == Some(tile));
            let edge = page.read_with(vcx, |p, _| p.edge());
            assert_eq!(edge, if marked { Parts::KEYS_EDGE } else { 1. }, "focused {focused}, marked {marked}");
            seen.push(marked);
        }
        assert_eq!(seen, [true, false, true], "the keys' edge came and went with the focus");
    }

    #[gpui::test]
    fn a_channel_link_in_a_post_opens_that_channel_in_next(cx: &mut TestAppContext) {
        let (root, vcx) = planning(next_board::fixture(), cx);
        // core's reference (pm:channel:…)
        tap(&root, vcx, "pm:channel:ch_17421");
        assert_eq!(root.read_with(vcx, |r, _| r.current_thread()).as_deref(), Some("ch_17421"));
        assert_eq!(vcx.opened_url(), None, "nothing went to the browser");
        let shown = root.read_with(vcx, |r, _| r.posts_view.clone()).unwrap().read_with(vcx, |v, _| v.posts().first().map(|p| p.channel.id.clone()));
        assert_eq!(shown.as_deref(), Some("ch_17421"), "its posts are drawn");
        // the board's own URL, as written in a post
        tap(&root, vcx, "pointman://channel/28818");
        assert_eq!(root.read_with(vcx, |r, _| r.current_thread()).as_deref(), Some("ch_28818"));
        // one this board hasn't: the thread stays, the status says
        tap(&root, vcx, "pointman://channel/99999");
        assert_eq!(root.read_with(vcx, |r, _| r.current_thread()).as_deref(), Some("ch_28818"));
        assert_eq!(status(&root, vcx), "Couldn't find channel 99999 on this board");
        assert_eq!(vcx.opened_url(), None);
    }

    #[gpui::test]
    fn a_post_link_opens_its_thread_with_the_post_selected(cx: &mut TestAppContext) {
        let board = next_board::fixture();
        let other = board.borrow().posts("ch_17421");
        assert!(other.len() >= 2, "a thread with posts to pick from");
        let (post, ix) = (other[0].id.clone(), 0usize);
        let (root, vcx) = planning(board.clone(), cx);
        // a post named alone (pm:post:…): its thread first, then the post, selected, with the keys in the posts
        tap(&root, vcx, &format!("pm:post:{post}"));
        assert_eq!(root.read_with(vcx, |r, _| r.current_thread()).as_deref(), Some("ch_17421"));
        assert_eq!(root.read_with(vcx, |r, _| (r.post_ix, r.area)), (Some(ix), Area::Thread));
        let view = root.read_with(vcx, |r, _| r.posts_view.clone()).unwrap();
        assert_eq!(view.read_with(vcx, |v, _| v.selected()), Some(ix), "selected in the posts view");
        // …/thread/N?post=M: the thread and the post in it
        let planning_posts = board.borrow().posts("ch_28818");
        let (target, at) = (planning_posts[1].id.clone(), 1usize);
        let n = |id: &str| id.rsplit('_').next().unwrap().to_string();
        tap(&root, vcx, &format!("pointman://channel/28818?post={}", n(&target)));
        assert_eq!(root.read_with(vcx, |r, _| r.current_thread()).as_deref(), Some("ch_28818"));
        assert_eq!(view.read_with(vcx, |v, _| v.selected()), Some(at));
        // a post in the thread that's open: no reopening, just the post
        let last = planning_posts.len() - 1;
        tap(&root, vcx, &format!("pm:post:{}", planning_posts[last].id));
        assert_eq!(view.read_with(vcx, |v, _| v.selected()), Some(last));
        // a post the board can't place: it waits (a live board asks core), and says so after 10 s
        tap(&root, vcx, "pm:post:post_1");
        assert_eq!(status(&root, vcx), "Opening post 1…");
        assert!(root.read_with(vcx, |r, _| r.pending_link.is_some()));
        root.update(vcx, |r, cx| {
            r.pending_link.as_mut().unwrap().1 -= PENDING_LINK + std::time::Duration::from_millis(1);
            r.sync_board(cx);
        });
        assert_eq!(status(&root, vcx), "Couldn't find post 1 on this board");
        assert!(root.read_with(vcx, |r, _| r.pending_link.is_none()));
        assert_eq!(root.read_with(vcx, |r, _| r.current_thread()).as_deref(), Some("ch_28818"));
    }

    /// The task a panel shows: its id, and the card's page title (the task's ref).
    fn card_shown(root: &Entity<Root>, cx: &mut gpui::VisualTestContext) -> Vec<(String, String)> {
        root.read_with(cx, |r, cx| {
            r.panels
                .tiles
                .leaves()
                .iter()
                .filter_map(|t| match t.content.key().and_then(|k| r.panels.held.get(&k)) {
                    Some(panels::Panel::Card(panels::task_panels::Card::Item(v, id))) => Some((id.clone(), v.read(cx).page_title())),
                    _ => None,
                })
                .collect()
        })
    }

    /// As the Mac app's task refs (Navigator.open's .item, MB-737): its card opens in a panel beside the thread, by its
    /// id or its ref, and a link to a task a panel shows already brings that panel forward rather than opening another.
    #[gpui::test]
    fn a_task_link_opens_its_card_in_a_panel_beside_the_thread(cx: &mut TestAppContext) {
        let (root, vcx) = planning(next_board::fixture(), cx);
        // by its id (core's reference)
        tap(&root, vcx, "pm:task:task_1829");
        assert_eq!(card_shown(&root, vcx), [("task_1829".to_string(), "VEL-29".to_string())]);
        assert_eq!(root.read_with(vcx, |r, _| r.current_thread()).as_deref(), Some("ch_28818"), "the thread stays beside it");
        assert_eq!(root.read_with(vcx, |r, _| r.panels.count()), 2);
        assert_eq!(vcx.opened_url(), None);
        // by its ref, as pointman://item/… writes it: a second card
        tap(&root, vcx, "pointman://item/VEL-32");
        assert_eq!(card_shown(&root, vcx).len(), 2);
        assert_eq!(card_shown(&root, vcx)[1].1, "VEL-32");
        // one shown already: its panel comes forward, no third
        tap(&root, vcx, "pointman://item/VEL-29");
        assert_eq!(card_shown(&root, vcx).len(), 2);
        let focused = root.read_with(vcx, |r, _| match r.panels.focused_panel() {
            Some(panels::Panel::Card(panels::task_panels::Card::Item(_, id))) => Some(id.clone()),
            _ => None,
        });
        assert_eq!(focused.as_deref(), Some("task_1829"), "VEL-29's panel has the keys");
        // one no project has: it waits for the tasks to load, then says so
        tap(&root, vcx, "pm:task:task_9");
        assert_eq!(status(&root, vcx), "Opening task_9…");
        assert_eq!(card_shown(&root, vcx).len(), 2, "nothing opened for it");
    }

    /// A task panel's comment box is in the window's tree as its own text field ("Comment on VEL-29"), beside the
    /// thread's reply box, so VoiceOver and the desktop tools can type in it.
    #[gpui::test]
    fn a_task_panels_comment_box_is_in_the_tree(cx: &mut TestAppContext) {
        let (root, vcx) = planning(next_board::fixture(), cx);
        tap(&root, vcx, "pm:task:task_1829");
        vcx.update(|window, cx| window.draw(cx).clear());
        let inputs = vcx.update(|window, cx| {
            window.draw(cx).clear();
            a11y::nodes(cx, window.window_handle().window_id())
                .into_iter()
                .filter(|(_, n)| n.role() == Role::MultilineTextInput)
                .map(|(id, n)| (id.0, n.label().unwrap_or_default().to_string()))
                .collect::<Vec<_>>()
        });
        let labels: Vec<&str> = inputs.iter().map(|(_, l)| l.as_str()).collect();
        assert!(labels.contains(&"Comment on VEL-29"), "{inputs:?}");
        assert!(labels.contains(&"Write in Planning"), "the thread's box too: {inputs:?}");
        let ids: std::collections::HashSet<u64> = inputs.iter().map(|(id, _)| *id).collect();
        assert_eq!(ids.len(), inputs.len(), "each at its own id: {inputs:?}");
    }

    /// A post's author (⌥⌘L's row, by their id) and a member link (by handle) open their profile in a panel beside
    /// the thread, once each: asked again, that panel comes forward. Kept as Swift keeps it, {kind: profile, handle}.
    #[gpui::test]
    fn someones_profile_opens_beside_the_thread(cx: &mut TestAppContext) {
        use panels::task_panels::Card;
        let (root, vcx) = planning(next_board::fixture(), cx);
        let profiles = |root: &Entity<Root>, vcx: &mut gpui::VisualTestContext| {
            root.read_with(vcx, |r, cx| {
                r.panels
                    .tiles
                    .leaves()
                    .iter()
                    .filter_map(|t| match t.content.key().and_then(|k| r.panels.held.get(&k)) {
                        Some(panels::Panel::Card(c @ Card::Profile(v))) => Some((v.read(cx).handle.clone(), c.title(cx), c.content(cx))),
                        _ => None,
                    })
                    .collect::<Vec<_>>()
            })
        };
        let r = refs::Ref { title: "Velocity".into(), target: refs::Target::Member("mem_20805".into()) };
        assert_eq!(r.why_not(), None);
        vcx.update(|window, cx| root.update(cx, |root, cx| root.open_reference(&r, window, cx)));
        vcx.update(|window, cx| window.draw(cx).clear());
        let shown = profiles(&root, vcx);
        assert_eq!(shown.len(), 1);
        assert_eq!((shown[0].0.as_str(), shown[0].1.as_str()), ("velocity", "Velocity"));
        assert_eq!(serde_json::Value::Object(shown[0].2.clone()), serde_json::json!({"kind": "profile", "handle": "velocity"}));
        assert_eq!(root.read_with(vcx, |r, _| r.current_thread()).as_deref(), Some("ch_28818"), "the thread stays beside it");
        // in the window's tree: who it is, and their posts, each a row a click opens
        let tree = vcx.update(|window, cx| {
            window.draw(cx).clear();
            a11y::nodes(cx, window.window_handle().window_id())
        });
        let label = |id: u64| tree.iter().find(|(n, _)| n.0 == id).and_then(|(_, n)| n.label().map(str::to_string));
        assert_eq!(label(panels::task_panels::profile::A_PROFILE).as_deref(), Some("Profile: Velocity"));
        assert!(label(panels::task_panels::profile::A_NAME).is_some_and(|l| l.starts_with("Velocity, @velocity")), "{:?}", label(panels::task_panels::profile::A_NAME));
        assert!(label(panels::task_panels::profile::A_POST0).is_some(), "a post's row");
        tap(&root, vcx, "pm:member:velocity");
        assert_eq!(profiles(&root, vcx).len(), 1, "the same panel, forward");
        tap(&root, vcx, "pm:member:james");
        assert_eq!(profiles(&root, vcx).iter().map(|p| p.0.as_str()).collect::<Vec<_>>(), ["velocity", "james"]);
        // kept, it comes back as a profile
        let back = vcx.update(|window, cx| {
            root.update(cx, |r, cx| matches!(r.kept_or_card(serde_json::json!({"kind": "profile", "handle": "airlane"}).as_object().cloned(), window, cx), Some(panels::Panel::Card(Card::Profile(_)))))
        });
        assert!(back);
    }

    /// ⌥⌘L's row for a post's task opens its card beside the thread too (it said "not in Pointman Next yet").
    #[gpui::test]
    fn a_tasks_reference_opens_its_card(cx: &mut TestAppContext) {
        let (root, vcx) = planning(next_board::fixture(), cx);
        let r = refs::Ref { title: "VEL-33".into(), target: refs::Target::Task("VEL-33".into()) };
        assert_eq!(r.why_not(), None);
        vcx.update(|window, cx| root.update(cx, |root, cx| root.open_reference(&r, window, cx)));
        vcx.update(|window, cx| window.draw(cx).clear());
        assert_eq!(card_shown(&root, vcx).iter().map(|(_, t)| t.as_str()).collect::<Vec<_>>(), ["VEL-33"]);
        assert_eq!(status(&root, vcx), "");
        // one not on this board says so, and opens nothing
        let r = refs::Ref { title: "ZZ-1".into(), target: refs::Target::Task("ZZ-1".into()) };
        vcx.update(|window, cx| root.update(cx, |root, cx| root.open_reference(&r, window, cx)));
        assert_eq!(status(&root, vcx), "Couldn't find ZZ-1 on this board");
        assert_eq!(card_shown(&root, vcx).len(), 1);
    }

    /// VEL-164: SKILL-336, made after Next read its project's tasks, said "Couldn't find" from a post's link and from a
    /// search result. A task no list here holds: core is asked for it (once), the link waits, and its card opens beside
    /// the thread when it comes, from a post's link and from a search result alike.
    #[gpui::test]
    fn a_task_made_since_its_project_was_read_opens_from_a_link_and_from_search(cx: &mut TestAppContext) {
        let fx = std::rc::Rc::new(std::cell::RefCell::new(next_board::FixtureBoard::new()));
        // made after VEL's list was read, as SKILL-336 was: a live board doesn't hold it until core is asked
        fx.borrow_mut().tasks_later = vec!["VEL-33".into()];
        let board: SharedBoard = fx.clone();
        let (root, vcx) = planning(board.clone(), cx);
        assert!(board.borrow().tasks("VEL").iter().all(|t| t.r#ref != "VEL-33"), "not in VEL's list");
        // a post's link
        tap(&root, vcx, "pointman://item/VEL-33");
        root.update(vcx, |r, cx| r.sync_board(cx));
        vcx.update(|window, cx| window.draw(cx).clear());
        assert_eq!(*fx.borrow().tasks_asked.borrow(), ["VEL-33"], "core asked for it, once");
        assert_eq!(card_shown(&root, vcx).iter().map(|(_, t)| t.as_str()).collect::<Vec<_>>(), ["VEL-33"]);
        assert_eq!(status(&root, vcx), "");
        assert!(root.read_with(vcx, |r, _| r.pending_link.is_none()), "nothing left waiting");
        // a search result for another (core's search finds tasks Next doesn't hold): the same
        root.update(vcx, |r, cx| {
            r.search.field.update(cx, |f, cx| f.set_text("VEL-34", cx));
            r.search_typed(cx);
        });
        vcx.executor().advance_clock(search::PAUSE * 2);
        vcx.run_until_parked();
        let ix = root.read_with(vcx, |r, _| {
            r.search.rows().iter().position(|h| matches!(h, search::Hit::Task { task_ref, .. } if task_ref == "VEL-34")).expect("VEL-34 found")
        });
        fx.borrow_mut().tasks_later.push("VEL-34".into());
        assert!(board.borrow().tasks("VEL").iter().all(|t| t.r#ref != "VEL-34"), "not in VEL's list");
        root.update(vcx, |r, cx| r.search_open(ix, cx));
        root.update(vcx, |r, cx| r.sync_board(cx));
        vcx.update(|window, cx| window.draw(cx).clear());
        assert_eq!(*fx.borrow().tasks_asked.borrow(), ["VEL-33", "VEL-34"]);
        assert!(card_shown(&root, vcx).iter().any(|(_, t)| t == "VEL-34"), "{:?}", card_shown(&root, vcx));
        assert_eq!(status(&root, vcx), "");
    }

    /// VEL-164: a task's GetTask that fails (offline, a timeout) is asked once a tap, not again at every change of the
    /// board while the link waits; the link says it couldn't find it after the wait, and the next tap asks again and
    /// opens it. Before, the waiting link asked again at every change, its own failed answer included, for 10 s.
    #[gpui::test]
    fn a_failed_ask_for_a_task_is_once_a_tap_and_the_next_tap_asks_again(cx: &mut TestAppContext) {
        let fx = std::rc::Rc::new(std::cell::RefCell::new(next_board::FixtureBoard::new()));
        fx.borrow_mut().tasks_later = vec!["VEL-33".into()];
        fx.borrow_mut().tasks_failing = 1;
        let board: SharedBoard = fx.clone();
        let (root, vcx) = planning(board.clone(), cx);
        tap(&root, vcx, "pointman://item/VEL-33");
        assert_eq!(status(&root, vcx), "Opening VEL-33…");
        // the failed answer moves the board, and the link is tried again: nothing more is asked
        for _ in 0..3 {
            root.update(vcx, |r, cx| r.sync_board(cx));
        }
        assert_eq!(*fx.borrow().tasks_asked.borrow(), ["VEL-33"], "asked once for the tap");
        assert!(card_shown(&root, vcx).is_empty());
        root.update(vcx, |r, cx| {
            r.pending_link.as_mut().unwrap().1 -= PENDING_LINK + std::time::Duration::from_millis(1);
            r.sync_board(cx);
        });
        assert_eq!(status(&root, vcx), "Couldn't find VEL-33 on this board");
        // tapped again: asked again, and core answers this time
        tap(&root, vcx, "pointman://item/VEL-33");
        root.update(vcx, |r, cx| r.sync_board(cx));
        vcx.update(|window, cx| window.draw(cx).clear());
        assert_eq!(*fx.borrow().tasks_asked.borrow(), ["VEL-33", "VEL-33"]);
        assert_eq!(card_shown(&root, vcx).iter().map(|(_, t)| t.as_str()).collect::<Vec<_>>(), ["VEL-33"]);
        assert_eq!(status(&root, vcx), "");
    }

    /// A file in a panel beside the thread (an asset link, an agent's pane): its Files screen on that file, kept as
    /// Swift keeps it; asked again, the same panel comes forward at the new version.
    #[gpui::test]
    fn a_file_opens_in_a_panel_beside_the_thread_and_is_kept_as_swift_keeps_it(cx: &mut TestAppContext) {
        use panels::task_panels::Card;
        let (root, vcx) = planning(next_board::fixture(), cx);
        let tile = vcx.update(|window, cx| {
            root.update(cx, |r, cx| r.open_file_panel("file_2610", None, Some(4.0), Some("ch_28818"), window, cx))
        });
        vcx.update(|window, cx| window.draw(cx).clear());
        let tile = tile.expect("a panel");
        let shown = |vcx: &mut gpui::VisualTestContext| {
            root.read_with(vcx, |r, cx| match r.panels.key_of(tile).and_then(|k| r.panels.held.get(&k)) {
                Some(panels::Panel::Card(c @ Card::File(v, _))) => Some((v.read(cx).file().map(|f| f.id.clone()), c.content(cx))),
                _ => None,
            })
        };
        let (file, kept) = shown(vcx).expect("a file panel");
        assert_eq!(file.as_deref(), Some("file_2610"));
        assert_eq!(serde_json::Value::Object(kept), serde_json::json!({"kind": "file", "asset": 2610, "seek": 4.0, "thread": 28818}));
        assert_eq!(root.read_with(vcx, |r, _| r.panels.count()), 2);
        // again, at a version: the same panel, forward
        let again = vcx.update(|window, cx| root.update(cx, |r, cx| r.open_file_panel("file_2610", Some("ver_3".into()), None, None, window, cx)));
        assert_eq!(again, Some(tile));
        assert_eq!(root.read_with(vcx, |r, _| r.panels.count()), 2);
        assert_eq!(root.read_with(vcx, |r, _| r.panels.tiles.focused), tile);
        let (_, kept) = shown(vcx).unwrap();
        assert_eq!(kept.get("version"), Some(&serde_json::json!(3)));
        // a kept task panel and a kept file panel come back as cards; another kind stays as it came
        let back = |c: serde_json::Value, vcx: &mut gpui::VisualTestContext| {
            vcx.update(|window, cx| {
                root.update(cx, |r, cx| match r.kept_or_card(c.as_object().cloned(), window, cx) {
                    Some(panels::Panel::Card(c)) => c.content(cx).get("kind").and_then(|k| k.as_str()).unwrap_or_default().to_string(),
                    Some(panels::Panel::Kept(_)) => "kept".into(),
                    _ => "other".into(),
                })
            })
        };
        assert_eq!(back(serde_json::json!({"kind": "item", "item": "task_1829"}), vcx), "item");
        assert_eq!(back(serde_json::json!({"kind": "file", "asset": 3711}), vcx), "file");
        assert_eq!(back(serde_json::json!({"kind": "page", "url": "https://example.com"}), vcx), "kept");
        assert_eq!(back(serde_json::json!({"kind": "item", "item": "ZZ-1"}), vcx), "kept", "a task not here yet stays as it came");
        // ...until its task is on the board: then its card opens there
        let key = root.update(vcx, |r, _| {
            let key = "panel:kept-card".to_string();
            r.panels.held.insert(key.clone(), panels::Panel::Kept(serde_json::json!({"kind": "item", "item": "VEL-41"}).as_object().cloned().unwrap()));
            key
        });
        root.update(vcx, |r, cx| r.open_wanted_cards(cx));
        let now = root.read_with(vcx, |r, _| matches!(r.panels.held.get(&key), Some(panels::Panel::Card(Card::Item(_, id))) if id == "task_1841"));
        assert!(now, "VEL-41's card");
    }

    #[gpui::test]
    fn a_link_to_what_next_has_no_screen_for_says_so_and_opens_nothing(cx: &mut TestAppContext) {
        let (root, vcx) = planning(next_board::fixture(), cx);
        // (a member's link opens their profile now: someones_profile_opens_beside_the_thread)
        // (a project's, an epic's, a workflow's, a run's and Settings' open now: thread_writes.rs)
        // (a terminal's opens its panel now: a_terminals_link_opens_its_panel)
        tap(&root, vcx, "pm:job:job_42");
        assert_eq!(status(&root, vcx), "Pointman can't open a job link yet");
        tap(&root, vcx, "file:///etc/passwd");
        assert_eq!(status(&root, vcx), "Pointman doesn't open that kind of link");
        assert_eq!(vcx.opened_url(), None, "nothing went to the browser");
        assert_eq!(root.read_with(vcx, |r, _| r.current_thread()).as_deref(), Some("ch_28818"));
    }

    /// Typed into a focused terminal, j goes on to the terminal through the window's real key path (the key monitor,
    /// then the window): Root's own j (the list's next thread) doesn't happen. With the keys back, the same j is Root's.
    #[cfg(target_os = "macos")]
    #[gpui::test]
    fn j_in_a_focused_terminal_is_the_terminals_not_roots(cx: &mut TestAppContext) {
        let (root, vcx) = planning(next_board::fixture(), cx);
        let window = vcx.update(|window, _| window.window_handle().window_id());
        let _monitor = vcx.update(|_, cx| crate::monitor_keys(root.clone(), window, cx));
        assert!(key(&root, vcx, "ctrl-`"), "Show Terminal");
        vcx.update(|window, cx| window.draw(cx).clear());
        assert!(vcx.update(|window, cx| Terminals::focused(window, cx)), "the terminal has the keys");
        let before = root.read_with(vcx, |r, _| (r.item_ix, r.cursor, r.post_ix, r.area, r.current_thread()));
        vcx.simulate_keystrokes("j j shift-g");
        vcx.update(|window, cx| window.draw(cx).clear());
        assert_eq!(root.read_with(vcx, |r, _| (r.item_ix, r.cursor, r.post_ix, r.area, r.current_thread())), before, "j wasn't Root's");
        assert_eq!(status(&root, vcx), "", "nothing waiting for a next key");
        assert!(vcx.update(|window, cx| Terminals::focused(window, cx)), "the terminal still has the keys");
        // with the keys back in a list (the Inbox's), j is Root's again: the next one
        root.update(vcx, |r, _| r.open_place(Place::Inbox));
        vcx.update(|window, cx| root.update(cx, |r, cx| r.run("focus.threads", window, cx)));
        vcx.update(|window, cx| window.draw(cx).clear());
        assert!(!vcx.update(|window, cx| Terminals::focused(window, cx)));
        let first = root.read_with(vcx, |r, _| (r.area, r.item_ix));
        assert_eq!(first, (Area::List, Some(0)));
        vcx.simulate_keystrokes("j");
        assert_eq!(root.read_with(vcx, |r, _| r.item_ix), Some(1), "j moved the list");
    }
}
