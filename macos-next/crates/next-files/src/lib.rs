//! Files and media: the Mac app's files browser and file viewer (AssetDetailView.swift, AssetPager, FileBrowserView).
//!
//! One screen, two columns. On the left, a thread's files (each at the version its post attached, as ListThreadFiles
//! gives them) or the Mac's watched folder (GetFolder), as a list. On the right, the open file's page: its viewer, its
//! name and path, its versions, what the publisher said of it, its notes (timed on a video, pinned on an image) with
//! a box to add one, the posts it's on, and its details.
//!
//! The list builds only the rows on screen (`uniform_list`); an image's row shows a thumbnail made small off the main
//! thread and kept by file and version (`thumbs`), its bytes asked of the board only once its row is shown.
//!
//! Viewers: an image is drawn by GPUI (`img`), its notes' pins over it; a video plays in AVKit's player, a PDF in
//! PDFKit's view, and anything else in Quick Look's, each a Mac view hosted in the window (`native`). A file whose bytes
//! aren't on this Mac yet shows a card with its name and size.
//!
//! An image zooms where it is (MediaZoom.swift, `zoom`): a scroll or a pinch over it zooms at the pointer, a drag pans
//! once zoomed in, and View › Actual Size, Zoom In and Zoom Out are its while the screen has the keys (`run`); a PDF
//! zooms in its own view (`native`). An image, a 3D model,
//! a video or a timeline with versions compares one with another (`compare`): the two pictures, a divider you drag.
//!
//! Share to a Thread… posts the open file in a thread with a few words, and Delete from Board… deletes it after asking
//! (`share`): each written to the board, shown at once, and put back with core's words if core turns it down.
//!
//! More (`more`) has the rest of the Mac's More menu: Save As… (the Mac's save panel, then the file's bytes copied
//! there), Open in Browser, Copy Link (at the playhead's moment too), Copy Path, and Republish from the Mac or Render a
//! Fresh Preview, which ask the Mac for work (`Board::create_request`).
//!
//! Keys: keys.toml's files.* (← → or h l step through the thread's files, ⇧F shows the file in Finder) while the screen
//! has the keys, never while you type a note. Node ids: 180000–189999.

pub mod compare;
pub mod file_only;
pub mod fmt;
pub mod local;
pub mod more;
pub mod native;
pub mod share;
pub mod thumbs;
pub mod zoom;
// dd-files
pub mod asset_link;

use std::cell::Cell;
use std::collections::HashSet;
use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Instant;

use buffa_types::google::protobuf::__buffa::oneof::value::Kind as ValueKind;
use gpui::{
    AnyElement, App, Bounds, ClickEvent, ClipboardItem, Context, DispatchPhase, Entity, EventEmitter, FocusHandle, Focusable,
    FontWeight, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ObjectFit,
    Pixels, Point, Render, ScrollDelta, ScrollHandle, ScrollStrategy, ScrollWheelEvent, Size, TouchPhase,
    UniformListScrollHandle, Window, canvas, div, img, prelude::*, px, rems, uniform_list,
};
use next_actions::{Action, Keys, Outcome, Stroke};
use next_board::files::{kind_name, main, version};
use next_board::{CreateNoteRequest, File, FilePost, FileSummary, Folder, Note, Rendition, SharedBoard, post_text};
use next_theme::tokens::{Fill, Radius, Space, TypeStyle, Typed, alpha, pt};
use next_theme::{icon, palette};
use next_ui::a11y::{self, Fragment, Screen};
use next_ui::accesskit::{self, Action as A11yAction, ActionData, Node, NodeId, Role};
use next_ui::{Rects, Submitted, TextInput, arect, forget, track};


pub use more::More;

// this screen's node ids (180000–189999), and its list's rows (`A_ROW`)
const A_ROOT: u64 = 180_000;
const A_SRC_THREAD: u64 = 180_001;
const A_SRC_MAC: u64 = 180_002;
const A_UP: u64 = 180_003;
const A_STATUS: u64 = 180_004;
/// VEL-121: the toast's Retry, while a file asked for (a link's) hasn't come
const A_RETRY: u64 = 180_005;
pub const A_LIST: u64 = 180_010;
/// Every row of the list, drawn or not, at A_ROW + its index: 2_000_000..3_000_000, room for a million rows, past
/// Posts' posts not drawn (1_000_000 + their index). 180_100..181_000 had room for 900.
pub const A_ROW: u64 = 2_000_000;
pub const ROWS: usize = 1_000_000;
const A_PAGE: u64 = 181_000;
const A_VIEWER: u64 = 181_001;
const A_TITLE: u64 = 181_002;
const A_CAPTION: u64 = 181_003;
const A_PREV: u64 = 181_004;
const A_NEXT: u64 = 181_005;
const A_COMPARE: u64 = 181_006;
const A_FINDER: u64 = 181_007;
pub const A_SHARE: u64 = 181_008;
pub const A_DELETE: u64 = 181_009;
const A_VERSION: u64 = 181_010;
const A_COMPOSER: u64 = 181_100;
const A_STAMP: u64 = 181_101;
const A_PIN: u64 = 181_102;
const A_ADD: u64 = 181_103;
const A_NOTES: u64 = 181_150;
const A_NOTE: u64 = 181_200;
const A_RESOLVE: u64 = 181_400;
const A_SEEK: u64 = 181_600;
const A_POSTS: u64 = 181_790;
const A_POST: u64 = 181_800;
const A_DETAILS: u64 = 181_900;
const A_COMPARING: u64 = 182_000;
const A_PICTURES: u64 = 182_001;
const A_DIVIDER: u64 = 182_002;
const A_AFTER: u64 = 182_003;
const A_HINT: u64 = 182_004;
const A_BEFORE: u64 = 182_005;
const A_DONE: u64 = 182_006;
/// Delete from Board…'s question, its Cancel and its Delete All Versions
pub const A_ASK: u64 = 182_100;
pub const A_ASK_CANCEL: u64 = 182_101;
pub const A_ASK_YES: u64 = 182_102;
/// Share to a Thread…'s sheet: its channel, its words, a new thread's title, Cancel, Post, New thread, what's wrong,
/// its keys, the list of threads and each of them
pub const A_SHEET: u64 = 182_200;
pub const A_SHEET_CHANNEL: u64 = 182_201;
pub const A_SHEET_WORDS: u64 = 182_202;
pub const A_SHEET_TITLE: u64 = 182_203;
pub const A_SHEET_CANCEL: u64 = 182_204;
pub const A_SHEET_POST: u64 = 182_205;
pub const A_SHEET_NEW: u64 = 182_206;
pub const A_SHEET_PROBLEM: u64 = 182_207;
pub const A_SHEET_KEYS: u64 = 182_208;
pub const A_SHEET_THREADS: u64 = 182_210;
pub const A_SHEET_THREAD0: u64 = 182_220;
/// More: its button, its menu, and each of its rows (`more::More::node`)
pub const A_MORE: u64 = 182_300;
pub const A_MORE_MENU: u64 = 182_301;
pub const A_SAVE_AS: u64 = 182_310;
pub const A_OPEN_IN_BROWSER: u64 = 182_311;
pub const A_COPY_LINK: u64 = 182_312;
pub const A_COPY_LINK_AT: u64 = 182_313;
pub const A_COPY_PATH: u64 = 182_314;
pub const A_RENDER: u64 = 182_315;
pub const A_REPUBLISH: u64 = 182_316;
const A_END: u64 = 190_000;

/// the Mac view the open file plays in: each screen's is this and its number (two panels' videos are two players)
pub const VIEWER: &str = "files-viewer";

/// Where the list on the left comes from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Source {
    Thread,
    Mac,
}

/// A row of the list: one of the thread's files, a folder, or a file in the Mac's folder.
#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    /// a thread's file at the version its post attached
    Posted {
        summary: Box<FileSummary>,
        post: String,
    },
    Dir {
        name: String,
        path: String,
        count: i32,
        size: i64,
    },
    /// in the watched folder; `file` once it's on the board
    Local {
        name: String,
        path: String,
        kind: String,
        size: i64,
        file: Option<String>,
    },
}

impl Item {
    pub fn name(&self) -> &str {
        match self {
            Item::Posted { summary, .. } => &summary.name,
            Item::Dir { name, .. } | Item::Local { name, .. } => name,
        }
    }

    fn kind(&self) -> &str {
        match self {
            Item::Posted { summary, .. } => &summary.kind,
            Item::Dir { .. } => "dir",
            Item::Local { kind, .. } => kind,
        }
    }

    fn detail(&self) -> String {
        match self {
            Item::Posted { summary, .. } => {
                let size = summary.main.as_option().map(|m| fmt::bytes(m.size)).unwrap_or_default();
                format!("{} · v{} · {size}", summary.kind, summary.number.unwrap_or(1))
            }
            Item::Dir { count, size, .. } => format!("{count} files · {}", fmt::bytes(*size)),
            Item::Local { size, file, .. } => {
                format!("{}{}", fmt::bytes(*size), if file.is_some() { " · on the board" } else { "" })
            }
        }
    }
}

/// What the screen asks of the app.
#[derive(Clone, Debug, PartialEq)]
pub enum FilesEvent {
    /// open a post where it is (a post the file is on, a note's discussion)
    OpenPost { thread: String, post: String },
    /// VEL-166: a file panel's file menu, at `at` in the window: the thread's own (the app's file_menu.rs), for the
    /// version shown
    Menu { file: String, version: Option<String>, at: Point<Pixels> },
}

/// An image's fitted size, its box's size, and the box in the window.
type Geometry = ((f32, f32), (f32, f32), Bounds<Pixels>);

/// Two versions compared (CompareView): the version shown left of the divider, the other right of it.
#[derive(Clone, Debug, PartialEq)]
pub struct Compare {
    pub before: Rendition,
    pub after: Rendition,
    pub before_label: String,
    pub after_label: String,
    /// where the divider is, 0 to 1 across
    pub split: f32,
    /// a press on the pictures is dragging the divider
    dragging: bool,
}

pub struct FilesView {
    board: SharedBoard,
    thread: String,
    source: Source,
    folder_path: String,
    folder: Option<Folder>,
    items: Vec<Item>,
    /// the open row: its file is on the right (a folder's row is never open: it opens in the list)
    selected: Option<usize>,
    /// the row VoiceOver's cursor is on, with keyboard focus following it (an accessibility Focus): selected as in
    /// Finder and the Mac app, but not opened, so a file's bytes aren't fetched as the cursor passes. ↩ or a click opens
    /// it. None: the selection is the open row.
    pointed: Option<usize>,
    /// the list's scroll: only the rows on screen are built
    list: UniformListScrollHandle,
    /// the rows built last frame (the list measures its first row too: those drawn are those with a place, `rects`)
    shown: Range<usize>,
    /// image rows' thumbnails, made for the rows on screen
    thumbs: thumbs::Thumbs,
    /// the open file, at the version shown, its notes and the posts it's on
    file: Option<File>,
    version: Option<String>,
    notes: Vec<Note>,
    posts: Vec<FilePost>,
    composer: Entity<TextInput>,
    /// a note on a video gets the playhead's time
    stamp: bool,
    /// a click on the image pins the next note there
    pin_mode: bool,
    pending_pin: Option<(f64, f64)>,
    /// where the open file is on this Mac, when it is (`local`): its page offers Show in Finder
    here: Option<PathBuf>,
    status: String,
    keys: Keys,
    page: ScrollHandle,
    rects: Rects,
    focus: FocusHandle,
    /// where the viewer was last frame (read before this frame forgets it): pins are placed from it
    viewer_box: Option<gpui::Bounds<Pixels>>,
    /// the size pins were last placed at: a new one draws again
    viewer_size: Cell<Option<Size<Pixels>>>,
    /// the player's time last drawn: the stamp's label follows it
    playhead: Option<f64>,
    /// the status line as last seen, and since when: it goes after a few seconds
    status_seen: (String, Option<Instant>),
    /// Esc in the note: give the keys back to the screen at the next render
    leave_composer: bool,
    /// how far into the image you've looked, and the scroll gesture's use
    zoom: zoom::ImageZoom,
    latch: zoom::ScrollLatch,
    /// a drag that pans the zoomed image: where the pointer was last
    panning: Option<Point<Pixels>>,
    /// two versions side by side, in place of the page
    comparing: Option<Compare>,
    /// where the pictures were last frame, and the size they were last drawn at
    pictures_box: Option<Bounds<Pixels>>,
    pictures_size: Cell<Option<Size<Pixels>>>,
    /// when the screen was made: a scroll's time is from it
    born: Instant,
    /// Delete from Board…'s question, up for this file: (its id, its name)
    asking_delete: Option<(String, String)>,
    /// Share to a Thread…'s sheet while it's up, its words and a new thread's title, and why Post didn't go
    sharing: Option<share::ShareSheet>,
    words: Entity<TextInput>,
    title: Entity<TextInput>,
    sheet_problem: Option<String>,
    /// one of the sheet's fields takes the keys at the next render: true its words, false the title
    focus_field: Option<bool>,
    /// More's menu is open under its button
    more_open: bool,
    /// What the app asked the first file opened to show (`show_at_launch`), for a still taken without keys or a pointer:
    /// (zoomed in to twice fit, the More menu open). Used once, then gone.
    launch_show: Option<(bool, bool)>,
    /// dd-tasks: one file alone, as a file panel shows it (file_only.rs): no list beside it
    file_only: bool,
    /// dd-tasks: the pins hidden by the file panel's eye (file_only.rs)
    pins_hidden: bool,
    /// this Mac's node is online (the app's footer says so): a request says when the Mac will see it
    mac_online: bool,
    /// set: Save As… asks this where to save (a test's answer) in place of the Mac's save panel
    save_answer: Option<SaveAnswer>,
    /// Save As… waiting for the file's bytes to be on this Mac
    saving: Option<Saving>,
    /// the board's version as the list and the open file were last read at (`follow_board`)
    board_seen: u64,
    /// a file asked for that the board hadn't got yet (a live board reads it behind): it, its version, since when
    opening: Option<(String, Option<String>, Instant)>,
    /// a link's moment in the open video, gone to once its player's there (asset_link.rs)
    seek_wanted: Option<asset_link::Seek>,
    /// its Mac view's slot (`VIEWER` and this screen's number), and the focus it takes when clicked: the view has
    /// AppKit's keys (a video's Space, arrows, J/K/L) only while that focus is GPUI's (VEL-147)
    viewer: String,
    player_focus: FocusHandle,
    /// waits for clicks on its Mac view (which GPUI never sees), once it's drawn in a window
    clicks: Option<gpui::Task<()>>,
    /// VEL-166: its Mac view's right-clicks (a click there never reaches GPUI), each its file's menu in a panel
    menu_asks: Option<gpui::Task<()>>,
    /// VEL-165: where the pointer was at the last move this view saw: only a view drawn sees them, so a pinch somewhere
    /// else isn't for it (a file panel hidden behind another keeps its last box)
    pointer: Option<Point<Pixels>>,
    /// its Mac view's slot was drawn the last frame: Return gives it the keys, and the panel's hints say so
    viewed: Cell<bool>,
}

/// Where Save As… saves a file, given its name: a test's answer to the save panel (None: cancelled).
pub type SaveAnswer = Rc<dyn Fn(&str) -> Option<PathBuf>>;

/// Save As… waiting for a file's bytes to be on this Mac.
struct Saving {
    /// the version's file
    rendition: Rendition,
    /// where it goes (the save panel's answer)
    to: PathBuf,
    /// its bytes here so far as last read (`media_progress`; None: no fetch under way), and when that last changed
    came: Option<u64>,
    moved: Instant,
}

/// How long Save As… waits without a byte of the file coming before it says they didn't: a big file's take as long
/// as they take while they keep coming.
const SAVE_WAIT: std::time::Duration = std::time::Duration::from_secs(60);

/// The status line while a file asked for comes.
const OPENING: &str = "Opening…";

/// How long a file asked for may take to come before the screen says it isn't on the board.
const OPEN_WAIT: std::time::Duration = std::time::Duration::from_secs(2);

/// What the toast says of a file asked for that hasn't come, after its id (with Retry beside it: VEL-121).
const NOT_COME: &str = " isn't on the board any more";

/// The same row of the list, read again: the same file on the same post, or the same file of the Mac's.
fn same_row(a: &Item, b: &Item) -> bool {
    match (a, b) {
        (Item::Posted { summary: a, post: p }, Item::Posted { summary: b, post: q }) => a.id == b.id && p == q,
        (Item::Local { path: a, .. }, Item::Local { path: b, .. }) => a == b,
        _ => false,
    }
}

/// A row's thumbnail, if it has one (one of the thread's images, or a video's poster): its key, and the rendition
/// whose bytes it's made from.
fn thumb_of(item: &Item) -> Option<(thumbs::Key, Rendition)> {
    let Item::Posted { summary, .. } = item else { return None };
    let r = summary.renditions.iter().find(|r| r.role == "image" || r.role == "poster")?;
    let version = summary.version.as_option().map(|v| v.id.clone()).unwrap_or_else(|| r.sha256.clone());
    Some((thumbs::Key { file: summary.id.clone(), version }, r.clone()))
}

/// The actions the app forwards to the screen from Jump To and the menus: its page's (Share…, Delete…, More's).
/// What the next Files view's first file shows, when the app asks (POINTMAN_NEXT_OPEN=files-zoomed-more).
struct ShowAtLaunch(bool, bool);
impl gpui::Global for ShowAtLaunch {}

/// The next Files view opens its first file zoomed to twice fit (`zoomed`) and its More menu open (`more`).
pub fn show_at_launch(zoomed: bool, more: bool, cx: &mut App) {
    cx.set_global(ShowAtLaunch(zoomed, more));
}

/// What the app asked for, taken (once): None when it asked for nothing.
fn launch_show(cx: &mut App) -> Option<(bool, bool)> {
    if !cx.has_global::<ShowAtLaunch>() {
        return None;
    }
    let ShowAtLaunch(zoomed, more) = cx.remove_global::<ShowAtLaunch>();
    (zoomed || more).then_some((zoomed, more))
}

pub fn page_action(id: &str) -> bool {
    matches!(id, "files.share" | "files.delete") || More::of_action(id).is_some()
}

/// The screen, on a thread's files (the first of them open).
pub fn view(board: SharedBoard, thread: &str, cx: &mut App) -> Entity<FilesView> {
    let thread = thread.to_string();
    cx.new(|cx| {
        let composer = cx.new(|cx| TextInput::new(cx, "Add a note… (@ an agent to ask it)").plain());
        let words = cx.new(|cx| TextInput::new(cx, "e.g. @scene can you fix the halo here?"));
        let title = cx.new(|cx| TextInput::new(cx, "Title"));
        cx.subscribe(&composer, |v: &mut FilesView, _, e: &Submitted, cx| {
            v.add_note(&e.0, cx);
        })
        .detach();
        // Esc in the note keeps what's typed and gives the keys back to the screen
        cx.subscribe(&composer, |v: &mut FilesView, _, _: &next_ui::text_input::Escaped, cx| {
            v.leave_composer = true;
            cx.notify();
        })
        .detach();
        // Add Note lights once there's a note to add
        cx.subscribe(&composer, |_: &mut FilesView, _, _: &next_ui::text_input::Changed, cx| cx.notify()).detach();
        let mut v = FilesView {
            board,
            thread,
            source: Source::Thread,
            folder_path: String::new(),
            folder: None,
            items: vec![],
            selected: None,
            pointed: None,
            list: UniformListScrollHandle::new(),
            shown: 0..0,
            thumbs: thumbs::Thumbs::default(),
            file: None,
            version: None,
            notes: vec![],
            posts: vec![],
            composer,
            stamp: true,
            pin_mode: false,
            pending_pin: None,
            here: None,
            status: String::new(),
            keys: Keys::builtin(),
            page: ScrollHandle::new(),
            rects: Rects::default(),
            focus: cx.focus_handle(),
            viewer_box: None,
            viewer_size: Cell::new(None),
            playhead: None,
            status_seen: (String::new(), None),
            leave_composer: false,
            zoom: zoom::ImageZoom::default(),
            latch: zoom::ScrollLatch::default(),
            panning: None,
            comparing: None,
            pictures_box: None,
            pictures_size: Cell::new(None),
            born: Instant::now(),
            asking_delete: None,
            sharing: None,
            words,
            title,
            sheet_problem: None,
            focus_field: None,
            more_open: false,
            launch_show: launch_show(cx),
            file_only: false,
            pins_hidden: false,
            mac_online: false,
            save_answer: None,
            saving: None,
            board_seen: 0,
            opening: None,
            seek_wanted: None,
            viewer: format!("{VIEWER}-{}", cx.entity_id()),
            player_focus: cx.focus_handle(),
            clicks: None,
            menu_asks: None,
            pointer: None,
            viewed: Cell::new(false),
        };
        // gone (its panel closed): its player stops and comes off the window now, not at the next frame
        cx.on_release(|v: &mut FilesView, _| native::forget(&v.viewer)).detach();
        // a playing video's time, for the stamp: drawn again when it moves
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(std::time::Duration::from_millis(250)).await;
                let ok = this.update(cx, |v, cx| {
                    let t = if v.is_timed() { native::time(&v.viewer) } else { None };
                    if t != v.playhead {
                        v.playhead = t;
                        cx.notify();
                    }
                    v.age_status(Instant::now(), cx);
                    v.follow_board(cx);
                    v.finish_save(cx);
                    v.seek_when_shown(cx);
                });
                if ok.is_err() {
                    break;
                }
            }
        })
        .detach();
        // a pinch over the image zooms it at the pointer (GPUI has no event for it: native reads them); every view has
        // every pinch (VEL-165: a file panel's too), and zooms if it's over its own image
        cx.spawn(async move |this, cx| {
            let feed = native::PinchFeed::new();
            loop {
                let pinches = feed.next().await;
                let ok = this.update(cx, |v, cx| {
                    for p in pinches {
                        v.pinched(p.by, p.at, cx);
                    }
                });
                if ok.is_err() {
                    break;
                }
            }
        })
        .detach();
        v.load_items();
        v.board_seen = v.board.borrow().version();
        if !v.items.is_empty() {
            v.select(0, cx);
        }
        v
    })
}

/// Its own actions. Its keys are keys.toml's files.* (the app has them already); this is what the menus add.
pub fn actions() -> Vec<Action> {
    let mut all = vec![
        Action::custom("files.mac_folder", "Show the Mac's Folder", &[]),
        Action::custom("files.share", "Share to a Thread…", &[]),
        Action::custom("files.delete", "Delete from Board…", &[]),
    ];
    all.extend(More::ALL.iter().map(|m| Action::custom(m.action(), m.title(), &[])));
    all
}

impl FilesView {
    // ---- the list

    pub fn source(&self) -> Source {
        self.source
    }

    pub fn items(&self) -> &[Item] {
        &self.items
    }

    /// The Mac's folder shown, from the watched folder ("" for it).
    pub fn folder_path(&self) -> &str {
        &self.folder_path
    }

    /// The open row's item.
    pub fn selected(&self) -> Option<&Item> {
        self.selected.and_then(|i| self.items.get(i))
    }

    /// The row selected in the list: the one VoiceOver's cursor points at (not opened), else the open one.
    pub fn selection(&self) -> Option<usize> {
        self.pointed.or(self.selected)
    }

    pub fn file(&self) -> Option<&File> {
        self.file.as_ref()
    }

    pub fn notes(&self) -> &[Note] {
        &self.notes
    }

    pub fn posts(&self) -> &[FilePost] {
        &self.posts
    }

    pub fn status(&self) -> &str {
        &self.status
    }

    /// The status line goes once it's been up 4 seconds.
    fn age_status(&mut self, now: Instant, cx: &mut Context<Self>) {
        if self.status != self.status_seen.0 {
            self.status_seen = (self.status.clone(), Some(now));
        } else if !self.status.is_empty()
            // VEL-121: a file asked for that hasn't come stays said, its Retry with it, until it comes or another opens
            && !self.open_lost()
            && self.status_seen.1.is_some_and(|at| now.duration_since(at).as_secs_f32() > 4.)
        {
            self.status.clear();
            self.status_seen = (String::new(), None);
            cx.notify();
        }
    }

    /// Says something in the status line (the app's answer to an event, say).
    pub fn say(&mut self, text: &str, cx: &mut Context<Self>) {
        self.status = text.to_string();
        cx.notify();
    }

    /// The version shown: the one chosen, else the latest.
    pub fn shown_version(&self) -> Option<&next_board::FileVersion> {
        version(self.file.as_ref()?, self.version.as_deref())
    }

    fn load_items(&mut self) {
        let board = self.board.borrow();
        self.items = match self.source {
            Source::Thread => {
                let r = board.thread_files(&self.thread);
                let linked = r.linked.as_option().map(|l| l.files.clone()).unwrap_or_default();
                r.thread_files
                    .iter()
                    .filter_map(|tf| {
                        let id = &tf.file.as_option()?.id;
                        let ver = tf.version.as_option().map(|v| v.id.clone());
                        let s = linked
                            .iter()
                            .find(|s| {
                                &s.id == id && (ver.is_none() || s.version.as_option().map(|v| v.id.clone()) == ver)
                            })
                            .or_else(|| linked.iter().find(|s| &s.id == id))?;
                        Some(Item::Posted {
                            summary: Box::new(s.clone()),
                            post: tf.post.as_option().map(|p| p.id.clone()).unwrap_or_default(),
                        })
                    })
                    .collect()
            }
            Source::Mac => {
                self.folder = board.folder(&self.folder_path);
                self.folder
                    .iter()
                    .flat_map(|f| f.entries.iter())
                    .map(|e| {
                        if e.dir {
                            Item::Dir {
                                name: e.name.clone(),
                                path: e.path.clone(),
                                count: e.count.unwrap_or(0),
                                size: e.size,
                            }
                        } else {
                            Item::Local {
                                name: e.name.clone(),
                                path: e.path.clone(),
                                kind: e.kind.clone().unwrap_or_else(|| "other".into()),
                                size: e.size,
                                file: e.file.as_option().map(|f| f.id.clone()),
                            }
                        }
                    })
                    .collect()
            }
        };
    }

    /// Shows a thread's files, or the Mac's folder.
    pub fn set_source(&mut self, source: Source, cx: &mut Context<Self>) {
        if self.source == source {
            return;
        }
        self.source = source;
        self.selected = None;
        self.pointed = None;
        self.load_items();
        cx.notify();
    }

    /// Shows another thread's files, the first open.
    pub fn open_thread(&mut self, thread: &str, cx: &mut Context<Self>) {
        self.thread = thread.to_string();
        self.source = Source::Mac; // so set_source loads it
        self.set_source(Source::Thread, cx);
        if !self.items.is_empty() {
            self.select(0, cx);
        }
    }

    /// Opens a folder of the Mac's ("" its watched folder).
    pub fn open_folder(&mut self, path: &str, cx: &mut Context<Self>) {
        self.source = Source::Mac;
        self.folder_path = path.trim_matches('/').to_string();
        self.selected = None;
        self.pointed = None;
        self.load_items();
        cx.notify();
    }

    /// The folder above, in the Mac's tree.
    pub fn up(&mut self, cx: &mut Context<Self>) -> bool {
        if self.source != Source::Mac || self.folder_path.is_empty() {
            return false;
        }
        let up = self.folder_path.rsplit_once('/').map(|(a, _)| a.to_string()).unwrap_or_default();
        self.open_folder(&up, cx);
        true
    }

    /// A click on a row: a file opens on the right, a folder opens in the list.
    pub fn select(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(item) = self.items.get(ix).cloned() else { return };
        self.pointed = None;
        match item {
            Item::Dir { path, .. } => {
                self.open_folder(&path, cx);
                return;
            }
            Item::Posted { summary, .. } => {
                self.selected = Some(ix);
                self.open_file(&summary.id, summary.version.as_option().map(|v| v.id.clone()), cx);
            }
            Item::Local { file: Some(id), .. } => {
                self.selected = Some(ix);
                self.open_file(&id, None, cx);
            }
            Item::Local { name, .. } => {
                self.selected = Some(ix);
                self.status = format!("{name} isn't on the board: share it from the Mac to see it here");
            }
        }
        self.reveal(ix);
        cx.notify();
    }

    /// Scrolls the list just enough to show a row: one above comes in at the top, one below at the bottom.
    fn reveal(&self, ix: usize) {
        let above = {
            let st = self.list.0.borrow();
            // its size is the list's, and its contents' all the rows'
            let row = st.last_item_size.map(|s| s.contents.height / self.items.len().max(1) as f32);
            row.is_some_and(|h| h * (ix as f32) < -st.base_handle.offset().y)
        };
        self.list.scroll_to_item(ix, if above { ScrollStrategy::Top } else { ScrollStrategy::Bottom });
    }

    /// VoiceOver's cursor on a row, with keyboard focus following it (its Focus): the row is selected and scrolled in,
    /// as Finder's and the Mac app's are, but nothing opens: not a file (its bytes would be fetched for each row the
    /// cursor passes), nor a folder. ↩ or a click opens it (`open_pointed`, `select`).
    fn point(&mut self, ix: usize, cx: &mut Context<Self>) {
        if ix >= self.items.len() {
            return;
        }
        self.pointed = (self.selected != Some(ix)).then_some(ix);
        self.reveal(ix);
        cx.notify();
    }

    /// ↩ on the row VoiceOver's cursor selected: it opens, as a click does. False when no row is pointed at.
    fn open_pointed(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(ix) = self.pointed else { return false };
        self.select(ix, cx);
        true
    }

    /// Opens a file on the right, at a version (the latest when None).
    pub fn open_file(&mut self, id: &str, version: Option<String>, cx: &mut Context<Self>) {
        let board = self.board.borrow();
        self.file = board.file(id);
        self.notes = board.notes(id);
        self.posts = board.file_posts(id);
        drop(board);
        self.version = version;
        self.pin_mode = false;
        self.pending_pin = None;
        self.more_open = false;
        self.zoom = zoom::ImageZoom::default();
        self.panning = None;
        self.comparing = None;
        self.here = self.file.as_ref().and_then(|f| local::find(&*self.board.borrow(), f));
        // not here yet: a live board reads it behind, and `follow_board` opens it when it's come
        self.opening = self.file.is_none().then(|| (id.to_string(), self.version.clone(), Instant::now()));
        self.status = if self.file.is_some() { String::new() } else { OPENING.into() };
        self.page.set_offset(gpui::point(px(0.), px(0.)));
        if self.file.is_some()
            && let Some((zoomed, more)) = self.launch_show.take()
        {
            if zoomed {
                self.zoom = zoom::ImageZoom { scale: 2., offset: (0., 0.) };
            }
            self.more_open = more;
        }
        cx.notify();
    }

    /// The thread's next or previous file (files.next, files.previous): false at either end.
    pub fn step(&mut self, by: i32, cx: &mut Context<Self>) -> bool {
        let files: Vec<usize> = (0..self.items.len()).filter(|i| !matches!(self.items[*i], Item::Dir { .. })).collect();
        // from the selected row (VoiceOver's, when it points at one: a folder's too), else from either end
        let next = match self.selection() {
            Some(s) => match files.iter().position(|i| *i == s) {
                Some(p) => p as i32 + by,
                // a folder's row: the first file past it, either way
                None if by > 0 => files.iter().position(|i| *i > s).map_or(files.len() as i32, |p| p as i32),
                None => files.iter().rposition(|i| *i < s).map_or(-1, |p| p as i32),
            },
            None if by > 0 => 0,
            None => files.len() as i32 - 1,
        };
        if next < 0 || next as usize >= files.len() {
            return false;
        }
        self.select(files[next as usize], cx);
        true
    }

    pub fn choose_version(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.file.as_ref().is_some_and(|f| f.versions.iter().any(|v| v.id == id)) {
            self.version = Some(id.to_string());
            self.pending_pin = None;
            self.zoom = zoom::ImageZoom::default();
            self.panning = None;
            cx.notify();
        }
    }

    // ---- notes

    fn is_timed(&self) -> bool {
        self.file.as_ref().is_some_and(|f| matches!(kind_name(f), "video" | "audio" | "timeline"))
    }

    fn is_image(&self) -> bool {
        self.file.as_ref().is_some_and(|f| kind_name(f) == "image")
    }

    /// Adds a note to the open file's version shown: at the playhead (a video, with the stamp on), at the pinned spot
    /// (an image). Mentions in it become a post, as the board does it.
    pub fn add_note(&mut self, text: &str, cx: &mut Context<Self>) -> bool {
        let Some(f) = self.file.as_ref() else { return false };
        if text.trim().is_empty() {
            return false;
        }
        let mut req = CreateNoteRequest { text: text.trim().to_string(), ..Default::default() };
        req.file = next_board::pb::FileRef { id: f.id.clone(), ..Default::default() }.into();
        if let Some(v) = self.shown_version() {
            req.version = next_board::pb::FileVersionRef { id: v.id.clone(), ..Default::default() }.into();
        }
        if self.is_timed() && self.stamp {
            let t = native::time(&self.viewer).unwrap_or(0.);
            req.timecode = buffa_types::google::protobuf::Duration {
                seconds: t.trunc() as i64,
                nanos: ((t.fract()) * 1e9) as i32,
                ..Default::default()
            }
            .into();
        }
        if let Some((x, y)) = self.pending_pin {
            req.x = Some(x);
            req.y = Some(y);
        }
        let id = f.id.clone();
        let added = self.board.borrow_mut().add_note(req);
        if added.is_none() {
            self.status = "Couldn't add the note".into();
            return false;
        }
        self.notes = self.board.borrow().notes(&id);
        self.file = self.board.borrow().file(&id);
        self.pending_pin = None;
        self.pin_mode = false;
        self.composer.update(cx, |t, cx| t.set_text("", cx));
        self.status = "Note added".into();
        cx.notify();
        true
    }

    pub fn toggle_note(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(n) = self.notes.get(ix) else { return };
        let (id, resolved) = (n.id.clone(), !n.resolved);
        if self.board.borrow_mut().resolve_note(&id, resolved).is_some()
            && let Some(f) = self.file.as_ref().map(|f| f.id.clone())
        {
            self.notes = self.board.borrow().notes(&f);
            self.file = self.board.borrow().file(&f);
        }
        cx.notify();
    }

    /// Plays a video from a note's moment.
    pub fn seek_note(&mut self, ix: usize, cx: &mut Context<Self>) {
        if let Some(t) = self.notes.get(ix).and_then(|n| n.timecode.as_option()).map(fmt::secs) {
            native::seek(&self.viewer, t, true);
            self.status = format!("Playing from {}", fmt::timecode(t));
            cx.notify();
        }
    }

    /// The numbers of the pins on the version shown, by note: 1, 2… in the notes' order.
    pub fn pin_numbers(&self) -> Vec<(usize, u32)> {
        let Some(v) = self.shown_version() else { return vec![] };
        let mut n = 0;
        self.notes
            .iter()
            .enumerate()
            .filter(|(_, note)| {
                note.x.is_some() && note.y.is_some() && note.version.as_option().is_some_and(|r| r.id == v.id)
            })
            .map(|(i, _)| {
                n += 1;
                (i, n)
            })
            .collect()
    }

    pub fn toggle_pin_mode(&mut self, cx: &mut Context<Self>) {
        self.pin_mode = !self.pin_mode;
        if !self.pin_mode {
            self.pending_pin = None;
        }
        cx.notify();
    }

    /// Pins the next note at a spot on the image, 0 to 1 across and down.
    pub fn pin_at(&mut self, x: f64, y: f64, cx: &mut Context<Self>) {
        self.pending_pin = Some((x.clamp(0., 1.), y.clamp(0., 1.)));
        cx.notify();
    }

    // ---- comparing versions

    /// The version the shown one compares with, when it has versions to compare and both have a picture: what the
    /// "Compare with vN" button names (AssetDetailView's, shown on the same terms).
    pub fn compare_target(&self) -> Option<&next_board::FileVersion> {
        let f = self.file.as_ref()?;
        let v = self.shown_version()?;
        if f.versions.len() < 2 {
            return None;
        }
        let other = compare::target(kind_name(f), &f.versions, v)?;
        (compare::picture(v).is_some() && compare::picture(other).is_some()).then_some(other)
    }

    /// Compares the version shown with its target, the divider in the middle.
    pub fn compare(&mut self, cx: &mut Context<Self>) -> bool {
        let (Some(v), Some(other)) = (self.shown_version(), self.compare_target()) else { return false };
        let (Some(after), Some(before)) = (compare::picture(v), compare::picture(other)) else { return false };
        self.comparing = Some(Compare {
            before: before.clone(),
            after: after.clone(),
            before_label: format!("v{}", other.number),
            after_label: format!("v{}", v.number),
            split: 0.5,
            dragging: false,
        });
        self.panning = None;
        cx.notify();
        true
    }

    pub fn comparing(&self) -> Option<&Compare> {
        self.comparing.as_ref()
    }

    /// Done: back to the file's page.
    pub fn end_compare(&mut self, cx: &mut Context<Self>) {
        if self.comparing.take().is_some() {
            cx.notify();
        }
    }

    /// The divider to `split` (0 to 1 across).
    pub fn set_split(&mut self, split: f32, cx: &mut Context<Self>) {
        if let Some(c) = self.comparing.as_mut() {
            c.split = split.clamp(0., 1.);
            cx.notify();
        }
    }

    /// The divider to the pointer at `x` in the window, while a press on the pictures drags it.
    fn drag_split(&mut self, x: Pixels, cx: &mut Context<Self>) {
        let Some(b) = self.rects.borrow().get(&A_PICTURES).copied() else { return };
        if let Some(s) = compare::split(f32::from(x - b.origin.x), f32::from(b.size.width)) {
            self.set_split(s, cx);
        }
    }

    // ---- zoom

    pub fn zoom(&self) -> zoom::ImageZoom {
        self.zoom
    }

    /// The open image's fitted size and its box's, and the box in the window, as last drawn: None for anything else,
    /// or before it's drawn.
    fn image_geometry(&self) -> Option<Geometry> {
        if !self.is_image() || self.comparing.is_some() {
            return None;
        }
        let b = self.rects.borrow().get(&A_VIEWER).copied()?;
        let r = self.shown_version().and_then(main).filter(|r| self.media(r).is_some())?;
        let (bw, bh) = (f32::from(b.size.width), f32::from(b.size.height));
        let (_, _, fw, fh) = fmt::fit(bw, bh, r.width.unwrap_or(0) as f32, r.height.unwrap_or(0) as f32);
        Some(((fw, fh), (bw, bh), b))
    }

    fn set_zoom(&mut self, z: zoom::ImageZoom, cx: &mut Context<Self>) {
        if z != self.zoom {
            self.zoom = z;
            cx.notify();
        }
    }

    /// Actual Size, Zoom In, Zoom Out (0, 1, -1) on the open image or PDF, about its middle: false with neither
    /// shown, so the app zooms instead.
    pub fn zoom_key(&mut self, by: i32, cx: &mut Context<Self>) -> bool {
        if let Some((fit, bx, _)) = self.image_geometry() {
            self.set_zoom(self.zoom.stepped(by, fit, bx), cx);
            return true;
        }
        // a PDF or a video zooms in its own view (native::zoom_key)
        let native = match self.file.as_ref().map(kind_name) {
            Some("video" | "timeline") => true,
            Some("document") => self.shown_version().and_then(main).is_some_and(|r| r.mime == "application/pdf"),
            _ => false,
        };
        native && self.comparing.is_none() && native::zoom_key(&self.viewer, by)
    }

    /// The open image's box in the window, as last drawn: None for anything else.
    pub fn image_bounds(&self) -> Option<Bounds<Pixels>> {
        self.image_geometry().map(|(_, _, b)| b)
    }

    /// The image's spot under a point in the window (0…1 across and down), as it's zoomed now: None off the image.
    pub fn spot_at(&self, at: Point<Pixels>) -> Option<(f32, f32)> {
        let (fit, bx, b) = self.image_geometry()?;
        self.zoom.clamped(fit, bx).spot((f32::from(at.x - b.origin.x), f32::from(at.y - b.origin.y)), fit, bx)
    }

    /// How far the page is scrolled down (0 at its top, less below).
    pub fn page_offset(&self) -> Pixels {
        self.page.offset().y
    }

    /// A double-click on the image (MediaViews.swift's doubleClicked): zoomed in, back to fit; at fit, 100% (or twice
    /// fit) about the point. `backing`: the window's pixels a point.
    fn double_clicked(&mut self, at: Point<Pixels>, backing: f32, cx: &mut Context<Self>) {
        self.panning = None;
        let Some((fit, bx, b)) = self.image_geometry() else { return };
        if self.zoom.zoomed_in() {
            self.set_zoom(zoom::ImageZoom::default(), cx);
            return;
        }
        let width = self.shown_version().and_then(main).and_then(|r| r.width).map(|w| w as f32 / backing.max(1.));
        let one = width.map(|w| w / fit.0.max(1.)).filter(|s| *s > 1.05).unwrap_or(2.);
        let p = (f32::from(at.x - b.origin.x) - bx.0 / 2., f32::from(at.y - b.origin.y) - bx.1 / 2.);
        self.set_zoom(self.zoom.zoomed(one, p, fit, bx), cx);
    }

    /// The point is over what shows of the image: the page cuts off what it has scrolled away. A file panel has no
    /// page (VEL-165: with none, nothing was ever over its image, and a scroll or a pinch never zoomed it): its image is
    /// all there.
    fn over_image(&self, at: Point<Pixels>, b: Bounds<Pixels>) -> bool {
        b.contains(&at) && (self.file_only || self.rects.borrow().get(&A_PAGE).is_some_and(|page| page.contains(&at)))
    }

    /// A pinch at a point in the window: over the image it zooms it there (true), by `1 + by`.
    pub fn pinched(&mut self, by: f32, at: Point<Pixels>, cx: &mut Context<Self>) -> bool {
        let Some((fit, bx, b)) = self.image_geometry() else { return false };
        // the pointer last seen elsewhere: this view isn't drawn where the pinch is (a panel behind another)
        let elsewhere = self.pointer.is_some_and(|p| f32::from(p.x - at.x).abs() > 2. || f32::from(p.y - at.y).abs() > 2.);
        if elsewhere || !self.over_image(at, b) {
            return false;
        }
        let p = (f32::from(at.x - b.origin.x) - bx.0 / 2., f32::from(at.y - b.origin.y) - bx.1 / 2.);
        self.set_zoom(self.zoom.zoomed(self.zoom.scale * (1. + by), p, fit, bx), cx);
        true
    }

    /// A scroll anywhere on the screen, before the page has it: over the image it zooms at the pointer or pans, as its
    /// gesture's first move decides (zoom::ScrollLatch). True: taken, the page doesn't scroll. In a file panel two
    /// fingers pan and a wheel or ⌘ zooms (zoom::ScrollUse::in_panel), and a scroll over its image is never anything
    /// else's: at fit, two fingers do nothing at all.
    fn scrolled(&mut self, e: &ScrollWheelEvent, cx: &mut Context<Self>) -> bool {
        let Some((fit, bx, b)) = self.image_geometry() else { return false };
        let over = self.over_image(e.position, b);
        let (dx, dy, precise) = match e.delta {
            ScrollDelta::Pixels(d) => (f32::from(d.x), f32::from(d.y), true),
            ScrollDelta::Lines(d) => (d.x * 12., d.y * 12., false), // a wheel's click: 12 points
        };
        let phase = match e.touch_phase {
            TouchPhase::Started => zoom::Phase::Started,
            TouchPhase::Moved => zoom::Phase::Moved,
            TouchPhase::Ended => zoom::Phase::Ended,
        };
        let (zoomed_in, page_scrolled) = (self.zoom.zoomed_in(), f32::from(self.page.offset().y) < -2.);
        let (option, command, panel) = (e.modifiers.alt, e.modifiers.platform, self.file_only);
        let at = self.born.elapsed().as_secs_f64();
        let taken = self.latch.take(phase, precise, dx != 0. || dy != 0., over, at, || {
            if panel {
                zoom::ScrollUse::in_panel(dx, dy, option, command, precise, zoomed_in)
            } else {
                zoom::ScrollUse::over_media(dx, dy, option, command, zoomed_in, page_scrolled)
            }
        });
        let p = (f32::from(e.position.x - b.origin.x) - bx.0 / 2., f32::from(e.position.y - b.origin.y) - bx.1 / 2.);
        match taken.used {
            zoom::ScrollUse::Pass => return panel && over,
            // a zoom doesn't coast
            zoom::ScrollUse::Zoom if !taken.momentum => {
                self.set_zoom(self.zoom.zoomed(self.zoom.scale * zoom::scrolled(dy), p, fit, bx), cx)
            }
            zoom::ScrollUse::Zoom => {}
            zoom::ScrollUse::Pan => self.set_zoom(self.zoom.panned((dx, dy), fit, bx), cx),
        }
        true
    }

    /// An arrow on a zoomed-in image pans it, as a drag does (zoom::arrow_pan; ⌥ further): true, taken. At fit, or with
    /// no image, the arrows are the screen's as ever (← → the thread's files).
    fn arrow_key(&mut self, key: &str, option: bool, cx: &mut Context<Self>) -> bool {
        if self.pin_mode || !self.zoom.zoomed_in() {
            return false;
        }
        let Some((fit, bx, _)) = self.image_geometry() else { return false };
        let Some(by) = zoom::arrow_pan(key, option, bx) else { return false };
        self.set_zoom(self.zoom.panned(by, fit, bx), cx);
        true
    }

    /// VEL-166: the file's menu asked for in a file panel (a right-click on its image or its Mac view, the post menu's
    /// key, VoiceOver's Show Menu): the app opens the thread's file menu for the version shown, at `at`, else at the
    /// viewer's middle. False: not a panel, a question's up, or no file.
    pub fn ask_menu(&mut self, at: Option<Point<Pixels>>, cx: &mut Context<Self>) -> bool {
        if !self.file_only || self.modal() {
            return false;
        }
        let Some(file) = self.file.as_ref().map(|f| f.id.clone()) else { return false };
        let at = at.or_else(|| self.rects.borrow().get(&A_VIEWER).map(|b| b.center())).unwrap_or_default();
        let version = self.shown_version().map(|v| v.id.clone());
        cx.emit(FilesEvent::Menu { file, version, at });
        true
    }

    /// The post menu's key (keys.toml's post.menu, `.`): in a thread it opens a ringed file's menu, so in a file panel
    /// it opens its file's.
    fn is_menu_key(&self, stroke: &Stroke) -> bool {
        self.keys.keys("post.menu").iter().any(|t| t.steps.len() == 1 && t.steps[0] == *stroke)
    }

    /// A press on the image, zoomed in and not placing a pin: a drag from it pans.
    fn press_image(&mut self, at: Point<Pixels>) {
        if !self.pin_mode && self.zoom.zoomed_in() {
            self.panning = Some(at);
        }
    }

    /// The pointer moved, a button held or not: a drag that pans moves the image, one on the divider moves it.
    fn dragged(&mut self, e: &MouseMoveEvent, cx: &mut Context<Self>) {
        if e.pressed_button != Some(MouseButton::Left) {
            self.released();
            return;
        }
        if self.comparing.as_ref().is_some_and(|c| c.dragging) {
            self.drag_split(e.position.x, cx);
        }
        let Some(from) = self.panning else { return };
        if let Some((fit, bx, _)) = self.image_geometry() {
            let by = (f32::from(e.position.x - from.x), f32::from(e.position.y - from.y));
            self.set_zoom(self.zoom.panned(by, fit, bx), cx);
        }
        self.panning = Some(e.position);
    }

    fn released(&mut self) {
        self.panning = None;
        if let Some(c) = self.comparing.as_mut() {
            c.dragging = false;
        }
    }

    // ---- share and delete (share.rs)

    /// Delete from Board… (files.delete): its question, for the open file. False: no file open.
    pub fn ask_delete(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(f) = &self.file else {
            self.status = "Open a file to delete it".into();
            cx.notify();
            return false;
        };
        self.asking_delete = Some((f.id.clone(), f.name.clone()));
        self.sharing = None;
        self.more_open = false;
        self.leave_composer = true; // the question has the keys
        cx.notify();
        true
    }

    /// The file whose question is up, by name.
    pub fn asking_delete(&self) -> Option<&str> {
        self.asking_delete.as_ref().map(|(_, n)| n.as_str())
    }

    /// The question's Cancel (Esc): nothing sent.
    pub fn cancel_delete(&mut self, cx: &mut Context<Self>) {
        self.asking_delete = None;
        cx.notify();
    }

    /// The question's Delete All Versions (↩): gone at once from the list and the page, the next file open in its place;
    /// core after (`Board::delete_file`).
    pub fn confirm_delete(&mut self, cx: &mut Context<Self>) {
        let Some((id, name)) = self.asking_delete.take() else { return };
        let done = self.board.borrow_mut().delete_file(&id);
        match done {
            Ok(()) => {
                self.reload(cx);
                self.status = format!("Deleted {name} from the board");
            }
            Err(why) => self.status = format!("{}: {why}", next_board::DELETE_REFUSED),
        }
        cx.notify();
    }

    /// Share to a Thread… (files.share): the sheet, for the open file at the version shown, on the channel of the
    /// thread you came from. False: no file open.
    pub fn open_share(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(f) = &self.file else {
            self.status = "Open a file to share it".into();
            cx.notify();
            return false;
        };
        // the thread you came from's channel, as the posts the file is on say it; else the newest of theirs
        let channel_of = |fp: &FilePost| fp.thread.as_option().and_then(|t| t.channel.as_option()).map(|c| c.id.clone());
        let here = self
            .posts
            .iter()
            .find(|fp| fp.thread.as_option().is_some_and(|t| t.id == self.thread))
            .and_then(channel_of)
            .or_else(|| self.posts.first().and_then(channel_of));
        let version = self.shown_version().map(|v| v.id.clone());
        let sheet = share::ShareSheet::new(&*self.board.borrow(), &f.id, version.as_deref(), &f.name, here.as_deref());
        let name = f.name.clone();
        self.words.update(cx, |t, cx| t.set_text("", cx));
        self.title.update(cx, |t, cx| t.set_text(&name, cx));
        self.sharing = Some(sheet);
        self.asking_delete = None;
        self.more_open = false;
        self.sheet_problem = None;
        self.focus_field = Some(true);
        cx.notify();
        true
    }

    pub fn sharing(&self) -> Option<&share::ShareSheet> {
        self.sharing.as_ref()
    }

    /// The sheet's Cancel (Esc): nothing sent, the keys back to the screen.
    pub fn cancel_share(&mut self, cx: &mut Context<Self>) {
        self.sharing = None;
        self.sheet_problem = None;
        self.leave_composer = true;
        cx.notify();
    }

    /// ↑↓ in the sheet (in its words, not a new thread's title): the thread picked.
    pub fn share_step(&mut self, by: i32, cx: &mut Context<Self>) {
        if let Some(s) = self.sharing.as_mut()
            && s.step_pick(by)
        {
            self.sheet_problem = None;
            // off a new thread its title goes: the words have the keys
            if s.pick == 1 && by > 0 {
                self.focus_field = Some(true);
            }
            cx.notify();
        }
    }

    /// ⌥↑↓ in the sheet: the channel.
    pub fn share_channel(&mut self, by: i32, cx: &mut Context<Self>) {
        let board = self.board.clone();
        if let Some(s) = self.sharing.as_mut()
            && s.step_channel(by, &*board.borrow())
        {
            self.sheet_problem = None;
            cx.notify();
        }
    }

    /// The sheet's Post (↩): to the board (`Board::share_file`), shown in its thread at once; the sheet goes and the
    /// status says where. What's missing, or the board's refusal, stays on the sheet.
    pub fn post_share(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(s) = self.sharing.clone() else { return false };
        let title = self.title.read(cx).value().to_string();
        let to = match s.target(&title) {
            Ok(to) => to,
            Err(why) => {
                self.sheet_problem = Some(why.into());
                if s.pick == 0 {
                    self.focus_field = Some(false);
                }
                cx.notify();
                return false;
            }
        };
        let words = self.words.read(cx).value().to_string();
        let done = self.board.borrow_mut().share_file(&s.file, s.version.as_deref(), to, &words);
        if let Err(why) = done {
            self.sheet_problem = Some(format!("{}: {why}", next_board::SHARE_REFUSED));
            cx.notify();
            return false;
        }
        self.sharing = None;
        self.sheet_problem = None;
        self.leave_composer = true;
        self.reload(cx);
        self.status = format!("Shared to {}", s.place(&title));
        cx.notify();
        true
    }

    /// A share or a deletion core turned down, put back already (the app takes it from the board and hands it here):
    /// says why, and reads the list and the file again.
    pub fn refused(&mut self, line: String, cx: &mut Context<Self>) {
        self.reload(cx);
        self.status = line;
        cx.notify();
    }

    /// The list read again after a write: the same row stays selected and open where it's still there, else the one
    /// now in its place. The row VoiceOver points at stays pointed at where it's still there.
    fn reload(&mut self, cx: &mut Context<Self>) {
        let was = self.selected().cloned();
        let at = self.selected;
        let pointed = self.pointed.and_then(|i| self.items.get(i)).cloned();
        let version = self.version.clone();
        self.load_items();
        self.pointed = None;
        let same = was.as_ref().and_then(|w| self.items.iter().position(|i| same_row(i, w)));
        match (same, at) {
            (Some(i), _) => {
                self.selected = Some(i);
                match self.items[i].clone() {
                    Item::Posted { summary, .. } => self.open_file(&summary.id, version, cx),
                    Item::Local { file: Some(id), .. } => self.open_file(&id, version, cx),
                    _ => self.close_file(),
                }
            }
            (None, Some(at)) if !self.items.is_empty() => self.select(at.min(self.items.len() - 1), cx),
            _ => {
                self.selected = None;
                self.close_file();
            }
        }
        if self.pointed.is_none() {
            self.pointed = pointed.and_then(|w| self.items.iter().position(|i| same_row(i, &w))).filter(|i| self.selected != Some(*i));
        }
        // the posts it's on (a share adds one)
        if let Some(f) = &self.file {
            self.posts = self.board.borrow().file_posts(&f.id);
        }
    }

    /// What the board says now, when it's moved on since it was last read (a live board's answers come after it's
    /// asked, and others' changes with its events): the list again, the same row selected (the thread's first when
    /// nothing is open yet, as when the screen opens); a file asked for opened once it's come; the open file's
    /// versions, notes and posts as they are now, the page staying where it is. A file asked for that hasn't come
    /// after a moment isn't on the board.
    fn follow_board(&mut self, cx: &mut Context<Self>) {
        let now = self.board.borrow().version();
        if now != self.board_seen {
            self.board_seen = now;
            self.board_moved(cx);
        }
        if let Some((_, _, since)) = &self.opening
            && since.elapsed() >= OPEN_WAIT
            && self.status == OPENING
        {
            // in words people use, not the file's id (loupe, VEL-121)
            self.status = format!("This file{NOT_COME}");
            cx.notify();
        }
    }

    /// VEL-121: a file asked for (a link's, a tile's) that hasn't come, its toast saying so with Retry beside it: a link
    /// to a file that's gone, or one a board that isn't answering hasn't sent yet.
    pub fn open_lost(&self) -> bool {
        self.opening.is_some() && self.status.ends_with(NOT_COME)
    }

    /// The toast's Retry: the board reads the file again, and the screen waits for it again ("Opening…").
    pub fn retry_open(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.open_lost() {
            return false;
        }
        let Some((id, _, since)) = self.opening.as_mut() else { return false };
        self.board.borrow().file_again(id);
        *since = Instant::now();
        self.status = OPENING.into();
        cx.notify();
        true
    }

    fn board_moved(&mut self, cx: &mut Context<Self>) {
        let was = self.selected().cloned();
        let pointed = self.pointed.and_then(|i| self.items.get(i)).cloned();
        let before = self.items.clone();
        self.load_items();
        if self.items != before {
            self.selected = was.as_ref().and_then(|w| self.items.iter().position(|i| same_row(i, w)));
            self.pointed = pointed.and_then(|w| self.items.iter().position(|i| same_row(i, &w)));
            cx.notify();
        } else if self.thumbs.waiting {
            // rows shown whose bytes weren't here yet: drawn again, to ask again
            cx.notify();
        }
        if let Some((id, version, _)) = self.opening.clone() {
            if self.board.borrow().file(&id).is_some() {
                self.open_file(&id, version, cx);
            }
            return;
        }
        if self.file.is_none() {
            if self.selected.is_none() && self.source == Source::Thread && !self.items.is_empty() {
                self.select(0, cx);
            }
            return;
        }
        let Some(id) = self.file.as_ref().map(|f| f.id.clone()) else { return };
        let board = self.board.borrow();
        // gone from the board while it's open: it stays shown as it was
        let Some(file) = board.file(&id) else { return };
        let (notes, posts) = (board.notes(&id), board.file_posts(&id));
        drop(board);
        if self.file.as_ref() != Some(&file) || self.notes != notes || self.posts != posts {
            self.file = Some(file);
            self.notes = notes;
            self.posts = posts;
            cx.notify();
        }
    }

    fn close_file(&mut self) {
        self.opening = None;
        self.file = None;
        self.version = None;
        self.notes.clear();
        self.posts.clear();
        self.here = None;
        self.comparing = None;
    }

    // ---- keys

    /// Does an action of keys.toml's files.* (from its key, or its menu item), or View › Actual Size, Zoom In or Zoom
    /// Out on the open image: false when there's nothing to do (with no image, the app zooms).
    pub fn run(&mut self, id: &str, cx: &mut Context<Self>) -> bool {
        match id {
            "view.actual_size" => self.zoom_key(0, cx),
            "view.zoom_in" => self.zoom_key(1, cx),
            "view.zoom_out" => self.zoom_key(-1, cx),
            "files.next" => self.step(1, cx),
            "files.previous" => self.step(-1, cx),
            // dd-tasks: the pins' eye (file_only.rs)
            "files.toggle_pins" => {
                self.toggle_pins(cx);
                true
            }
            "files.show_in_finder" => {
                self.show_in_finder(cx);
                true
            }
            "files.mac_folder" => {
                self.open_folder("", cx);
                true
            }
            "files.share" => self.open_share(cx),
            "files.delete" => self.ask_delete(cx),
            _ => match More::of_action(id) {
                Some(m) => self.more(m, cx),
                None => false,
            },
        }
    }

    /// The file in Finder, when it's on this Mac too: in its watched folder, with one of its sizes (`local`).
    pub fn show_in_finder(&mut self, cx: &mut Context<Self>) {
        let Some(f) = &self.file else { return };
        // looked at again first: it may have gone
        self.here = local::find(&*self.board.borrow(), f);
        self.status = match &self.here {
            Some(p) if local::reveal(p) => format!("Shown in Finder: {}", p.display()),
            _ => "That file isn't on this Mac".into(),
        };
        cx.notify();
    }

    /// Where the open file is on this Mac, as last looked at (its page's Show in Finder shows while it is).
    pub fn here(&self) -> Option<&std::path::Path> {
        self.here.as_deref()
    }

    // ---- More (more.rs)

    /// More's button: its menu opens under it, or closes.
    pub fn toggle_more(&mut self, cx: &mut Context<Self>) {
        self.more_open = !self.more_open && self.file.is_some();
        cx.notify();
    }

    pub fn more_open(&self) -> bool {
        self.more_open
    }

    /// The menu's rows for the open file, each with its words, under the Mac menu's conditions: Save As… and Open in
    /// Browser with a version that has a file to give, Copy Link at the playhead past half a second into a video or
    /// audio file, Render a Fresh Preview on a Resolve timeline, else Republish from the Mac on a file the Mac published.
    pub fn more_items(&self) -> Vec<(More, String)> {
        if self.file.is_none() {
            return vec![];
        }
        let mut rows = vec![];
        if self.shown_version().and_then(main).is_some() {
            rows.push((More::SaveAs, "Save As…".to_string()));
            rows.push((More::OpenInBrowser, "Open in Browser".to_string()));
        }
        rows.push((More::CopyLink, "Copy Link".to_string()));
        if let Some(t) = self.moment() {
            rows.push((More::CopyLinkAt, format!("Copy Link at {}", fmt::timecode(t))));
        }
        rows.push((More::CopyPath, "Copy Path".to_string()));
        match self.mac_item() {
            Some(More::Render) => rows.push((More::Render, "Render a Fresh Preview".to_string())),
            Some(More::Republish) => rows.push((More::Republish, "Republish from the Mac".to_string())),
            _ => {}
        }
        rows
    }

    /// The playhead's moment, on a video or audio file past half a second (Copy Link at …).
    fn moment(&self) -> Option<f64> {
        self.playhead.filter(|t| self.is_timed() && t.is_finite() && *t > 0.5)
    }

    /// What the Mac can be asked to do with the open file: render a timeline again, else publish it again.
    fn mac_item(&self) -> Option<More> {
        let f = self.file.as_ref()?;
        if kind_name(f) == "timeline" && self.shown_version().and_then(more::timeline_name).is_some() {
            Some(More::Render)
        } else if more::republishable(&f.path) {
            Some(More::Republish)
        } else {
            None
        }
    }

    /// One of More's rows (or its action, from Jump To or a menu): the menu closes and it's done. False: no file open,
    /// or the open file hasn't that row (the status says why).
    pub fn more(&mut self, item: More, cx: &mut Context<Self>) -> bool {
        self.more_open = false;
        cx.notify();
        if self.file.is_none() {
            self.status = "Open a file first".into();
            return false;
        }
        match item {
            More::CopyLink => self.copy_link(None, cx),
            More::CopyLinkAt => match self.moment() {
                Some(t) => self.copy_link(Some(t), cx),
                None => {
                    self.status = "Play the video or audio past its start to copy a link to a moment".into();
                    false
                }
            },
            More::CopyPath => self.copy_path(cx),
            More::SaveAs => self.save_as(cx),
            More::OpenInBrowser => self.open_in_browser(cx),
            More::Render | More::Republish => self.ask_mac(item, cx),
        }
    }

    /// Copy Link: the file's link at the version shown (and the moment, when given) on the clipboard (Swift's
    /// `copyLink`).
    fn copy_link(&mut self, time: Option<f64>, cx: &mut Context<Self>) -> bool {
        let Some(f) = &self.file else { return false };
        let link = more::link(&f.id, self.shown_version().map(|v| v.id.as_str()), time);
        cx.write_to_clipboard(ClipboardItem::new_string(link));
        self.status = match time {
            Some(t) => format!("Link at {} copied", fmt::timecode(t)),
            None => "Link copied: paste it in a post".into(),
        };
        true
    }

    /// Copy Path: where the file is on the machine it came from.
    fn copy_path(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(f) = &self.file else { return false };
        cx.write_to_clipboard(ClipboardItem::new_string(f.path.clone()));
        self.status = "Path copied".into();
        true
    }

    /// Open in Browser: the version's page, else its file, on the board's address (`Board::web_url`).
    fn open_in_browser(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(v) = self.shown_version() else { return false };
        let to = v.page_url.clone().filter(|u| !u.is_empty()).or_else(|| main(v).map(|r| r.url.clone()));
        let url = to.and_then(|u| self.board.borrow().web_url(&u));
        match url {
            Some(u) => {
                cx.open_url(&u);
                true
            }
            None => {
                self.status = "Couldn't open it: the board's address isn't known".into();
                false
            }
        }
    }

    /// Save As…'s place is asked of `answer` from now on, in place of the Mac's save panel (a test's seam: no panel
    /// opens).
    pub fn answer_save_panel(&mut self, answer: impl Fn(&str) -> Option<PathBuf> + 'static) {
        self.save_answer = Some(Rc::new(answer));
    }

    /// Save As…: the Mac's save panel, named for the version's file; then its bytes copied there ("Downloading…",
    /// "Saved …"), once they're on this Mac (Swift's `saveAs`).
    fn save_as(&mut self, cx: &mut Context<Self>) -> bool {
        let (Some(f), Some(r)) = (&self.file, self.shown_version().and_then(main).cloned()) else {
            self.status = "There's no file in this version to save".into();
            return false;
        };
        let name = if r.name.is_empty() { f.name.clone() } else { r.name.clone() };
        if let Some(answer) = self.save_answer.clone() {
            if let Some(to) = answer(&name) {
                self.save_to(r, to, cx);
            }
            return true;
        }
        let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/"));
        let dir = Some(home.join("Downloads")).filter(|d| d.is_dir()).unwrap_or(home);
        let asked = cx.prompt_for_new_path(&dir, Some(&name));
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(to))) = asked.await {
                this.update(cx, |v, cx| v.save_to(r, to, cx)).ok();
            }
        })
        .detach();
        true
    }

    /// The place chosen: the copy starts once the bytes are here (at once, with the fixture's).
    fn save_to(&mut self, r: Rendition, to: PathBuf, cx: &mut Context<Self>) {
        self.status = "Downloading…".into();
        let came = self.board.borrow().media_progress(&r);
        self.saving = Some(Saving { rendition: r, to, came, moved: Instant::now() });
        self.finish_save(cx);
        cx.notify();
    }

    /// Save As… waiting (the view's timer asks four times a second, the board's version or not): its bytes copied to
    /// the place chosen once they're on this Mac (off the main thread), what was there replaced, as the save panel
    /// asked; a fetch that failed says why at once (`media_problem`), and a minute without a byte coming
    /// (`media_progress` not moving), says so.
    fn finish_save(&mut self, cx: &mut Context<Self>) {
        self.finish_save_at(Instant::now(), cx)
    }

    /// `finish_save` as at `now` (a test's clock).
    fn finish_save_at(&mut self, now: Instant, cx: &mut Context<Self>) {
        let Some(saving) = &self.saving else { return };
        // a person waits on it: not held behind the list's fetches
        let from = self.board.borrow().media_now(&saving.rendition);
        let Some(from) = from else {
            let (problem, came) = {
                let board = self.board.borrow();
                (board.media_problem(&saving.rendition), board.media_progress(&saving.rendition))
            };
            let Some(saving) = self.saving.as_mut() else { return };
            if let Some(problem) = problem {
                self.saving = None;
                self.status = format!("Couldn't save it: {problem}");
                cx.notify();
            } else if came != saving.came {
                saving.came = came;
                saving.moved = now;
            } else if now.saturating_duration_since(saving.moved) >= SAVE_WAIT {
                self.saving = None;
                self.status = "Couldn't save it: its bytes didn't come to this Mac".into();
                cx.notify();
            }
            return;
        };
        let Some(Saving { to, .. }) = self.saving.take() else { return };
        let copy = cx.background_spawn(async move {
            let _ = std::fs::remove_file(&to);
            std::fs::copy(&from, &to).map(|_| to)
        });
        cx.spawn(async move |this, cx| {
            let done = copy.await;
            this.update(cx, |v, cx| {
                v.status = match done {
                    Ok(to) => format!("Saved {}", to.file_name().map(|n| n.to_string_lossy()).unwrap_or_default()),
                    Err(e) => format!("Couldn't save it: {e}"),
                };
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// The app's footer's "Mac online", for what a request says.
    pub fn set_mac_online(&mut self, online: bool) {
        self.mac_online = online;
    }

    pub fn mac_online(&self) -> bool {
        self.mac_online
    }

    /// The player's time, as the screen last read it (a test has no player: it says).
    pub fn set_playhead(&mut self, t: Option<f64>, cx: &mut Context<Self>) {
        self.playhead = t;
        cx.notify();
    }

    /// Render a Fresh Preview (`resolve_render {timeline}`) or Republish from the Mac (`publish {path}`): the Mac asked
    /// (`Board::create_request`), as Swift's `request`; a refusal comes back as "Couldn't ask the Mac: …".
    fn ask_mac(&mut self, item: More, cx: &mut Context<Self>) -> bool {
        let Some(f) = &self.file else { return false };
        let ask = match (item, self.mac_item()) {
            (More::Render, Some(More::Render)) => {
                let name = self.shown_version().and_then(more::timeline_name).unwrap_or_default();
                ("resolve_render", serde_json::json!({"timeline": name}), "Render queued on the Mac")
            }
            (More::Republish, Some(More::Republish)) => {
                ("publish", serde_json::json!({"path": f.path}), "Asked the Mac to republish")
            }
            (More::Render, _) => {
                self.status = "Only a Resolve timeline renders a fresh preview".into();
                return false;
            }
            _ => {
                self.status = format!("{} isn't one the Mac publishes again", f.name);
                return false;
            }
        };
        let (kind, params, words) = ask;
        let done = self.board.borrow_mut().create_request(kind, params);
        self.status = match done {
            Ok(()) => more::said(words, self.mac_online),
            Err(why) => format!("{}: {why}", next_board::REQUEST_REFUSED),
        };
        cx.notify();
        true
    }

    /// ⇥ in the sheet: between the words and a new thread's title.
    fn share_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let new = self.sharing.as_ref().is_some_and(|s| s.pick == 0);
        let in_words = self.words.focus_handle(cx).is_focused(window);
        self.focus_field = Some(!(new && in_words));
        cx.notify();
    }

    /// ↩ and Esc in one of the sheet's fields: the sheet's (Post, Cancel), before the field has them (its ↩ would
    /// clear it, or do nothing with no words; its Esc would only leave it). Anywhere else they go on.
    fn sheet_field_key(&mut self, enter: bool, window: &mut Window, cx: &mut Context<Self>) {
        let fields = [&self.words, &self.title];
        if self.sharing.is_none() || !fields.iter().any(|f| f.focus_handle(cx).is_focused(window)) {
            return;
        }
        if fields.iter().any(|f| f.read(cx).is_composing()) {
            return; // ↩ and Esc are the IME's
        }
        if enter {
            self.post_share(cx);
        } else {
            self.cancel_share(cx);
        }
        cx.stop_propagation();
    }

    fn on_key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let (key, mods) = (e.keystroke.key.as_str(), e.keystroke.modifiers.number_of_modifiers());
        // Delete's question is modal, as the Mac's dialog: ↩ deletes, Esc cancels, other keys do nothing
        if self.asking_delete.is_some() {
            match key {
                "enter" if mods == 0 => self.confirm_delete(cx),
                "escape" if mods == 0 => self.cancel_delete(cx),
                _ => {}
            }
            cx.stop_propagation();
            return;
        }
        // so is the share sheet: ↑↓ the thread, ⌥↑↓ the channel, ⇥ the fields, ↩ Post, Esc Cancel; what's typed goes in
        // the field that has the keys (its ↩ and Esc come by `sheet_field_key`)
        if self.sharing.is_some() {
            let alt = e.keystroke.modifiers.alt && mods == 1;
            let by = if key == "up" { -1 } else { 1 };
            match key {
                // a new thread's title is a form field: ↑↓ move its caret, as any Mac text field's, and never the thread
                // picked (that would take the title away, and what's typed in it)
                "up" | "down" if mods == 0 && self.title.focus_handle(cx).is_focused(window) => self.title.update(cx, |t, cx| {
                    let at = if by < 0 { 0 } else { t.value().len() };
                    t.select(at..at, cx);
                }),
                "up" | "down" if mods == 0 => self.share_step(by, cx),
                "up" | "down" if alt => self.share_channel(by, cx),
                "enter" if mods == 0 => {
                    self.post_share(cx);
                }
                "escape" if mods == 0 => self.cancel_share(cx),
                "tab" if mods == 0 || (e.keystroke.modifiers.shift && mods == 1) => self.share_tab(window, cx),
                _ => return,
            }
            cx.stop_propagation();
            return;
        }
        if self.composer.focus_handle(cx).is_focused(window) {
            return; // what you type goes in the note
        }
        // More's menu open: Esc closes it, as a menu's
        if self.more_open && key == "escape" && mods == 0 {
            self.toggle_more(cx);
            cx.stop_propagation();
            return;
        }
        // comparing: ↩ (Done) or Esc goes back to the page
        if self.comparing.is_some()
            && e.keystroke.modifiers.number_of_modifiers() == 0
            && matches!(e.keystroke.key.as_str(), "enter" | "escape")
        {
            self.end_compare(cx);
            cx.stop_propagation();
            return;
        }
        // ↩ on the row VoiceOver's cursor selected opens it, as a click does
        if key == "enter" && mods == 0 && self.open_pointed(cx) {
            cx.stop_propagation();
            return;
        }
        if mods == 0 && self.view_key(key, window, cx) {
            cx.stop_propagation();
            return;
        }
        // VEL-165: zoomed in, the arrows pan the image (⌥ further), before they're the thread's files
        let option = e.keystroke.modifiers.alt;
        if (mods == 0 || (option && mods == 1)) && self.arrow_key(key, option, cx) {
            cx.stop_propagation();
            return;
        }
        let Some(stroke) = Stroke::from_gpui(&e.keystroke) else { return };
        // VEL-166: in a file panel, `.` is its file's menu, as on a file ringed in a thread
        if self.is_menu_key(&stroke) && self.ask_menu(None, cx) {
            cx.stop_propagation();
            return;
        }
        if let Outcome::Act(id) = self.keys.feed(&stroke, "files", false, false, Instant::now())
            && self.run(&id, cx)
        {
            cx.stop_propagation();
        }
    }

    // ---- drawing

    fn media(&self, r: &Rendition) -> Option<PathBuf> {
        self.board.borrow().media(r)
    }

    /// The rows on screen, as the list asks for them (`uniform_list`).
    fn rows(&mut self, range: Range<usize>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        self.shown = range.clone();
        range.map(|ix| self.row(ix, cx)).collect()
    }

    /// The rows drawn this frame (those with a place) ask for their thumbnails: those not kept or on their way ask
    /// the board for their bytes, small (`media_sized`: the server's copy where it makes one), and are made off the
    /// main thread.
    fn want_thumbs(&mut self, cx: &mut Context<Self>) {
        let shown: Vec<(thumbs::Key, Rendition)> = {
            let rects = self.rects.borrow();
            self.shown
                .clone()
                .filter(|ix| rects.contains_key(&(A_ROW + *ix as u64)))
                .filter_map(|ix| thumb_of(self.items.get(ix)?))
                .collect()
        };
        self.thumbs.want(shown.iter().map(|(k, _)| k.clone()).collect::<HashSet<_>>());
        let mut waiting = false;
        for (key, r) in shown {
            if self.thumbs.has(&key) {
                continue;
            }
            match self.board.borrow().media_sized(&r, thumbs::ASK) {
                Some(path) => self.thumbs.queue(key, path),
                None => waiting = true,
            }
        }
        self.thumbs.waiting = waiting;
        self.make_thumbs(cx);
    }

    /// Starts the thumbnails waiting, as many as there are free workers; each, once made, is kept and its row drawn
    /// again, and the next starts.
    fn make_thumbs(&mut self, cx: &mut Context<Self>) {
        while let Some((key, path)) = self.thumbs.start() {
            let made = cx.background_executor().spawn(async move { thumbs::make(&path) });
            cx.spawn(async move |this, cx| {
                let image = made.await;
                this.update(cx, |v, cx| {
                    let shown = v.thumbs.is_wanted(&key);
                    for gone in v.thumbs.done(key, image) {
                        cx.drop_image(gone, None);
                    }
                    v.make_thumbs(cx);
                    if shown {
                        cx.notify();
                    }
                })
                .ok();
            })
            .detach();
        }
    }

    fn row(&self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx).clone();
        let item = &self.items[ix];
        let on = self.selection() == Some(ix);
        let thumb = thumb_of(item).and_then(|(k, _)| self.thumbs.get(&k));
        // a picture's thumbnail, rounded as a control's (Radius.control: thumbnails); else its kind's symbol in its
        // colour, a folder's in the tint (MacView.swift:481-487, Format.swift Kind)
        let kind = item.kind();
        let tone = if kind == "dir" { p.chrome } else { fmt::kind_color(kind, p.dark) };
        let badge = div()
            .w(rems(2.5))
            .h(rems(2.))
            .flex_none()
            .rounded(pt(Radius::CHIP))
            .overflow_hidden()
            .flex()
            .items_center()
            .justify_center()
            .map(|d| match thumb {
                Some(t) => d.bg(p.surface).child(img(t).size_full().object_fit(ObjectFit::Cover)),
                None => d.child(icon(fmt::symbol(kind)).size(TypeStyle::Title3.size()).color(tone)),
            });
        // every row the same height (the list measures one): the selected one's border is everyone's, unseen
        // the picked row: the accent's tint, radius 8, as a list's picked row (Tokens.swift Fill.chip, Radius.control)
        let row = div()
            .id(("files-row", ix))
            .relative()
            .flex()
            .gap(pt(Space::S))
            .items_center()
            .px(pt(Space::S))
            .py(pt(Space::XS))
            .rounded(pt(Radius::CONTROL))
            .cursor_pointer()
            .when(on, |d| d.bg(alpha(p.accent, Fill::CHIP)))
            .when(!on, |d| d.hover(|d| d.bg(alpha(p.text, Fill::HOVER))))
            .child(track(&self.rects, A_ROW + ix as u64))
            .child(badge)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .min_w_0()
                    .child(div().truncate().child(item.name().to_string()))
                    .child(div().typed(TypeStyle::Caption, &p).text_color(p.dim).truncate().child(item.detail())),
            )
            .on_click(cx.listener(move |v, _: &ClickEvent, _, cx| v.select(ix, cx)));
        // rows touch, as a list's do: the row is the whole item, so what's drawn whole and what the list scrolls to agree
        row.into_any_element()
    }

    fn left(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx).clone();
        let tab = |id: u64, label: &str, on: bool, src: Source, cx: &mut Context<Self>| {
            div()
                .id(("files-src", id as usize))
                .relative()
                .flex_1()
                .px(pt(Space::S))
                .py(pt(3.))
                .rounded(pt(Radius::CHIP))
                .text_center()
                .typed(TypeStyle::Callout, &p)
                .cursor_pointer()
                .when(on, |d| d.bg(p.surface).font_weight(FontWeight::SEMIBOLD))
                .when(!on, |d| d.font_weight(FontWeight::NORMAL).text_color(p.dim))
                .child(track(&self.rects, id))
                .child(label.to_string())
                .on_click(cx.listener(move |v, _: &ClickEvent, _, cx| {
                    if src == Source::Mac && v.source == Source::Mac {
                        v.open_folder("", cx);
                    } else {
                        v.set_source(src, cx);
                    }
                }))
        };
        let thread_n = if self.source == Source::Thread {
            format!("In this thread ({})", self.items.len())
        } else {
            "In this thread".into()
        };
        // a segmented control: the picked segment raised on the quaternary's track
        let tabs = div()
            .flex()
            .gap(pt(2.))
            .p(pt(2.))
            .rounded(pt(Radius::CONTROL))
            .bg(alpha(p.quaternary, 0.6))
            .child(tab(A_SRC_THREAD, &thread_n, self.source == Source::Thread, Source::Thread, cx))
            .child(tab(A_SRC_MAC, "On the Mac", self.source == Source::Mac, Source::Mac, cx));
        let crumbs = (self.source == Source::Mac).then(|| {
            let root = self.folder.as_ref().and_then(|f| f.root.clone()).unwrap_or_default();
            let here = if self.folder_path.is_empty() {
                root.rsplit('/').next().unwrap_or("").to_string()
            } else {
                self.folder_path.clone()
            };
            let asof = self.folder.as_ref().and_then(|f| f.updated_at.as_option()).map(fmt::day).unwrap_or_default();
            div()
                .flex()
                .flex_col()
                .gap_0p5()
                .px_1()
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .items_center()
                        .when(!self.folder_path.is_empty(), |d| {
                            d.child(
                                div()
                                    .id("files-up")
                                    .relative()
                                    .px_1()
                                    .rounded_sm()
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .gap(pt(2.))
                                    .text_color(p.chrome)
                                    .child(track(&self.rects, A_UP))
                                    .child(icon("chevron.left").size(TypeStyle::Callout.size()).weight(FontWeight::MEDIUM).color(p.chrome))
                                    .child("Up")
                                    .on_click(cx.listener(|v, _: &ClickEvent, _, cx| {
                                        v.up(cx);
                                    })),
                            )
                        })
                        .child(div().font_weight(FontWeight::SEMIBOLD).truncate().child(here)),
                )
                .child(div().typed(TypeStyle::Caption, &p).text_color(p.dim).truncate().child(format!("As of {asof} · {root}")))
        });
        let list = uniform_list("files-list", self.items.len(), cx.processor(|v, range, _, cx| v.rows(range, cx)))
            .track_scroll(self.list.clone())
            .flex_1();
        // after the list has placed its rows: those drawn ask for their thumbnails
        let asker = {
            let view = cx.entity().downgrade();
            canvas(
                move |_, _, cx| {
                    view.update(cx, |v, cx| v.want_thumbs(cx)).ok();
                },
                |_, _, _, _| {},
            )
            .absolute()
            .size_0()
        };
        let empty = self.items.is_empty().then(|| {
            div().p(pt(Space::S)).typed(TypeStyle::Callout, &p).font_weight(FontWeight::NORMAL).text_color(p.dim).child(match self.source {
                Source::Thread => "No files in this thread",
                Source::Mac => "Nothing here, or the Mac hasn't sent its list",
            })
        });
        div()
            .w(rems(17.))
            .flex_none()
            .h_full()
            .flex()
            .flex_col()
            .gap(pt(Space::S))
            .p(pt(Space::S))
            .border_r_1()
            .border_color(p.edge)
            .child(tabs)
            .children(crumbs)
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .child(track(&self.rects, A_LIST))
                    .child(list)
                    .child(asker)
                    .children(empty),
            )
            .into_any_element()
    }

    fn viewer(&self, f: &File, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx).clone();
        let Some(v) = version(f, self.version.as_deref()) else {
            return div().child("No versions").into_any_element();
        };
        let kind = kind_name(f);
        let main_r = main(v);
        let path = main_r.and_then(|r| self.media(r));
        // radius 12 and no edge, as AssetDetailView.swift:117-148 draws it. Its height stays Next's 24 rem, so the page's
        // own buttons (Compare, More, Delete) stay on screen above the fold: Swift's preview fills the pane (max(360, its
        // height less 40)) and puts them below it
        let boxed = |d: gpui::Div| {
            d.relative()
                .w_full()
                // dd-tasks: a file alone fills its panel, as Swift's file panel does (file_only.rs)
                .map(|d| if self.file_only { d.flex_1().min_h(rems(12.)) } else { d.h(rems(24.)).flex_none() })
                .rounded(pt(Radius::CARD))
                .overflow_hidden()
                .bg(gpui::black())
                .child(track(&self.rects, A_VIEWER))
        };
        // FileCard (InlineVideo.swift:179-197): the kind's symbol in the secondary, its name in subheadline semibold,
        // what it is under it in caption, on the quaternary at half, radius 12
        let card = |why: &str| {
            let size = main_r.map(|r| fmt::bytes(r.size)).unwrap_or_default();
            boxed(div())
                .bg(alpha(p.quaternary, 0.5))
                .flex()
                .items_center()
                .justify_center()
                .gap(pt(Space::M))
                .child(div().flex().justify_center().w(pt(40.)).child(icon(fmt::symbol(kind)).size(TypeStyle::Title.size()).color(p.dim)))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(pt(2.))
                        .child(div().typed(TypeStyle::Subheadline, &p).font_weight(FontWeight::SEMIBOLD).child(f.name.clone()))
                        .child(div().typed(TypeStyle::Caption, &p).text_color(p.dim).child(format!("{} · {size} · {why}", fmt::label(kind)))),
                )
                .into_any_element()
        };
        let Some(path) = path else {
            return card("not on this Mac yet");
        };
        match kind {
            "image" => {
                let (iw, ih) =
                    main_r.map(|r| (r.width.unwrap_or(0) as f32, r.height.unwrap_or(0) as f32)).unwrap_or((0., 0.));
                let size = self.viewer_box.map(|b| b.size);
                if size.is_none() || size != self.viewer_size.get() {
                    // pins sit where the picture is drawn, known once laid out: draw again with it
                    self.viewer_size.set(size);
                    cx.on_next_frame(window, |_, _, cx| cx.notify());
                }
                // the image fitted to its box, then zoomed (zoom::ImageZoom): the pins stay on their spots
                let geometry = size.map(|s| {
                    let bx = (f32::from(s.width), f32::from(s.height));
                    let (_, _, fw, fh) = fmt::fit(bx.0, bx.1, iw, ih);
                    ((fw, fh), bx)
                });
                let z = geometry.map(|(fit, bx)| self.zoom.clamped(fit, bx)).unwrap_or_default();
                let mut pins: Vec<AnyElement> = vec![];
                if let Some((fit, bx)) = geometry {
                    // dd-tasks: the file panel's eye hides them (file_only.rs)
                    for (ix, n) in self.pin_numbers().into_iter().filter(|_| !self.pins_hidden) {
                        let note = &self.notes[ix];
                        let (x, y) = z.place((note.x.unwrap_or(0.) as f32, note.y.unwrap_or(0.) as f32), fit, bx);
                        pins.push(pin(x, y, &n.to_string(), if note.resolved { p.done } else { p.accent }, p.ink));
                    }
                    if let Some((x, y)) = self.pending_pin {
                        let (x, y) = z.place((x as f32, y as f32), fit, bx);
                        pins.push(pin(x, y, "+", p.accent, p.ink));
                    }
                }
                let picture = img(path).size_full().object_fit(ObjectFit::Contain);
                let picture = match geometry {
                    Some((fit, bx)) => {
                        let (x, y, w, h) = z.rect(fit, bx);
                        div().absolute().left(px(x)).top(px(y)).w(px(w)).h(px(h)).child(picture).into_any_element()
                    }
                    None => picture.into_any_element(),
                };
                // the picture on Color(white: 0.08) (MediaViews.swift:297), and in pin mode the hint over its top
                let hint = self.pin_mode.then(|| {
                    div().absolute().top(pt(Space::S)).left_0().right_0().flex().justify_center().child(
                        div()
                            .px(pt(10.))
                            .py(pt(5.))
                            .rounded_full()
                            .bg(p.surface)
                            .typed(TypeStyle::Caption, &p)
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Click the image to place a pin"),
                    )
                });
                boxed(div())
                    .bg(gpui::Rgba { r: 0.08, g: 0.08, b: 0.08, a: 1. })
                    .id("files-image")
                    .map(|d| match (self.pin_mode, self.panning.is_some(), z.zoomed_in()) {
                        (true, _, _) => d.cursor_crosshair(),
                        (_, true, _) => d.cursor_grabbing(),
                        (_, _, true) => d.cursor_grab(),
                        _ => d,
                    })
                    .child(picture)
                    .children(pins)
                    .children(hint)
                    // VEL-166: in a file panel, a right-click is the file's menu
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|v, e: &MouseDownEvent, _, cx| {
                            if v.ask_menu(Some(e.position), cx) {
                                cx.stop_propagation();
                            }
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |v, e: &MouseDownEvent, window, cx| {
                            if !v.pin_mode && e.click_count == 2 {
                                v.double_clicked(e.position, window.scale_factor(), cx);
                                return;
                            }
                            if !v.pin_mode {
                                v.press_image(e.position);
                                cx.notify();
                                return;
                            }
                            let Some((fit, bx, b)) = v.image_geometry() else { return };
                            let at = (f32::from(e.position.x - b.origin.x), f32::from(e.position.y - b.origin.y));
                            if let Some((u, w)) = v.zoom.clamped(fit, bx).spot(at, fit, bx) {
                                v.pin_at(u as f64, w as f64, cx);
                            }
                        }),
                    )
                    .into_any_element()
            }
            "video" | "timeline" => {
                // the page scrolled part-way past the video: a scroll over it goes on scrolling the page
                native::set_page_scrolled(f32::from(self.page.offset().y) < -2.);
                boxed(div()).child(self.slot(native::Content::Video(path))).into_any_element()
            }
            "document" if main_r.is_some_and(|r| r.mime == "application/pdf") => boxed(div())
                .h(rems(30.))
                .bg(p.surface)
                .child(self.slot(native::Content::Pdf(path)))
                .into_any_element(),
            _ => boxed(div())
                .bg(p.surface)
                .child(self.slot(native::Content::QuickLook(path)))
                .into_any_element(),
        }
    }

    /// The Mac view the file plays in; none while a question or the sheet is up, as the Mac's view would sit over it
    /// (the window's sweep takes it off, and stops a video). Clicked, it takes the focus: its keys are the view's then.
    fn slot(&self, content: native::Content) -> AnyElement {
        if self.modal() {
            div().size_full().into_any_element()
        } else {
            self.viewed.set(true);
            div()
                .id("files-viewer")
                .relative()
                .size_full()
                .track_focus(&self.player_focus)
                .child(native::slot(&self.viewer, content))
                .into_any_element()
        }
    }

    /// VEL-147: its Mac view by the keyboard, as a click on it does. With the screen focused, Space plays or pauses a
    /// video and Return gives the view the keys (a video's arrows and J/K/L, a PDF's); Esc, which the view hands on
    /// (native.rs), gives them back to the screen.
    fn view_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.viewed.get() {
            return false;
        }
        let into = self.player_focus.is_focused(window);
        let done = match key {
            "escape" if into => {
                native::set_keys(&self.viewer, false);
                window.focus(&self.focus);
                true
            }
            "enter" if !into => {
                window.focus(&self.player_focus);
                true
            }
            "space" if !into => native::play_pause(&self.viewer),
            _ => false,
        };
        if done {
            cx.notify();
        }
        done
    }

    /// The keys its Mac view adds to the panel's hints (the line under the panels): Space and Return while the screen
    /// has the focus, Esc in Return's place once the view has the keys; none while a note's being written or with no
    /// view on screen. Each says what it does: "Return  player keys", and the way back, "Esc  back".
    pub fn hints(&self, window: &Window) -> Vec<(&'static str, &'static str)> {
        if !self.viewed.get() {
            return vec![];
        }
        let video = self.file.as_ref().is_some_and(|f| matches!(kind_name(f), "video" | "timeline"));
        if self.player_focus.is_focused(window) {
            return if video { vec![("Space", "play or pause"), ("Esc", "back")] } else { vec![("Esc", "back")] };
        }
        if !self.focus.is_focused(window) {
            return vec![];
        }
        if video {
            vec![("Space", "play or pause"), ("Return", "player keys")]
        } else {
            vec![("Return", "file keys")]
        }
    }

    /// Its Mac view's slot (for tests and the trace).
    pub fn viewer_id(&self) -> &str {
        &self.viewer
    }

    /// Whether its Mac view has GPUI's focus (it was clicked): its keys are the view's.
    pub fn player_focused(&self, window: &Window) -> bool {
        self.player_focus.is_focused(window)
    }

    /// Delete's question or the share sheet is up: the screen's other keys and clicks wait.
    pub fn modal(&self) -> bool {
        self.asking_delete.is_some() || self.sharing.is_some()
    }

    /// The thread's position and arrows over the page (AssetDetailView.swift:716-732): a capsule centred at its top, 8 down,
    /// that stays while the page scrolls under it.
    fn pager(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = palette(cx).clone();
        (self.source == Source::Thread && self.items.len() > 1).then(|| {
            let at = self.selected.map(|s| s + 1).unwrap_or(0);
            let arrow = |id: u64, symbol: &'static str, by: i32, cx: &mut Context<Self>| {
                div()
                    .id(("files-step", id as usize))
                    .relative()
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .child(track(&self.rects, id))
                    .child(icon(symbol).size(TypeStyle::Callout.size()).weight(FontWeight::MEDIUM))
                    .on_click(cx.listener(move |v, _: &ClickEvent, _, cx| {
                        v.step(by, cx);
                    }))
            };
            // borderless chevrons round "2 of 5" in callout medium, its digits mono, in a capsule of the material with
            // the quaternary's edge, 12 across and 5 up and down
            div()
                .flex()
                .flex_none()
                .gap(pt(Space::S))
                .items_center()
                .px(pt(Space::M))
                .py(pt(5.))
                .rounded_full()
                .bg(p.surface)
                .border_1()
                .border_color(p.quaternary)
                .child(arrow(A_PREV, "chevron.left", -1, cx))
                .child(div().mono(TypeStyle::Callout).child(format!("{at} of {}", self.items.len())))
                .child(arrow(A_NEXT, "chevron.right", 1, cx))
        })
        .map(|d| div().flex().justify_center().pt(pt(Space::S)).child(d).into_any_element())
    }

    fn header(&self, f: &File, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx).clone();
        let v = version(f, self.version.as_deref());
        let chips: Vec<AnyElement> = if f.versions.len() > 1 {
            f.versions
                .iter()
                .enumerate()
                .map(|(i, ver)| {
                    let on = v.is_some_and(|v| v.id == ver.id);
                    let id = ver.id.clone();
                    let when = ver.at.as_option().map(fmt::day).unwrap_or_default();
                    div()
                        .id(("files-version", i))
                        .relative()
                        .px(pt(Space::S))
                        .py(pt(2.))
                        .rounded(pt(Radius::CHIP))
                        .typed(TypeStyle::Callout, &p)
                        .font_weight(FontWeight::NORMAL)
                        .cursor_pointer()
                        .bg(if on { alpha(p.accent, Fill::CHIP) } else { p.quaternary })
                        .when(on, |d| d.font_weight(FontWeight::SEMIBOLD))
                        .child(track(&self.rects, A_VERSION + i as u64))
                        .child(format!("v{} · {when}", ver.number))
                        .on_click(cx.listener(move |v, _: &ClickEvent, _, cx| v.choose_version(&id, cx)))
                        .into_any_element()
                })
                .collect()
        } else {
            vec![]
        };
        // beside the versions, as the Mac app's version row has it
        let compare = self.compare_target().map(|other| {
            // a bordered button with square.split.2x1 (AssetDetailView.swift:206-211)
            div()
                .id("files-compare")
                .relative()
                .flex()
                .items_center()
                .gap(pt(Space::XS))
                .px(pt(Space::S))
                .py(pt(2.))
                .rounded(pt(Radius::CHIP))
                .typed(TypeStyle::Callout, &p)
                .font_weight(FontWeight::NORMAL)
                .cursor_pointer()
                .bg(p.quaternary)
                .child(track(&self.rects, A_COMPARE))
                .child(icon("square.split.2x1").size(TypeStyle::Callout.size()))
                .child(format!("Compare with v{}", other.number))
                .on_click(cx.listener(|v, _: &ClickEvent, _, cx| {
                    v.compare(cx);
                }))
        });
        let by = v.and_then(|v| v.by.as_option()).map(|m| format!("@{}", m.name)).unwrap_or_default();
        let at = v.and_then(|v| v.at.as_option()).map(fmt::day).unwrap_or_default();
        // the Mac's More menu's Share and Delete from Board…, as buttons (files.share, files.delete)
        // borderless, as the Mac's toolbar has its More (AssetDetailView.swift:423-425)
        let act = |id: &'static str, a: u64, label: &'static str, ink: gpui::Rgba| {
            div()
                .id(id)
                .relative()
                .flex()
                .flex_none()
                .items_center()
                .gap(pt(Space::XS))
                .px(pt(6.))
                .py(pt(2.))
                .rounded(pt(Radius::CHIP))
                .typed(TypeStyle::Callout, &p)
                .font_weight(FontWeight::NORMAL)
                .cursor_pointer()
                .text_color(ink)
                .hover(|d| d.bg(alpha(p.text, Fill::HOVER_TARGET)))
                .child(track(&self.rects, a))
                .child(label)
        };
        let share = act("files-share", A_SHARE, "Share…", p.text).on_click(cx.listener(|v, _: &ClickEvent, _, cx| {
            v.open_share(cx);
        }));
        let delete = act("files-delete", A_DELETE, "Delete…", p.alert).on_click(cx.listener(|v, _: &ClickEvent, _, cx| {
            v.ask_delete(cx);
        }));
        // the rest of the Mac's More menu (more.rs): its rows under the button while it's open, in the page's flow
        // the rest of the Mac's More menu, a menu under its button, its groups between dividers (AssetDetailView.swift:
        // 386-426)
        let menu = self.more_open.then(|| {
            let mut rows: Vec<AnyElement> = vec![];
            for (n, (item, label)) in self.more_items().into_iter().enumerate() {
                if n > 0 && matches!(item, More::CopyLink | More::Render | More::Republish) {
                    rows.push(div().my(pt(Space::XS)).mx(pt(Space::S)).h(px(1.)).bg(p.edge).into_any_element());
                }
                rows.push(
                    div()
                        .id(item.action())
                        .relative()
                        .px(pt(Space::S))
                        .py(pt(3.))
                        .rounded(pt(Radius::CHIP))
                        .cursor_pointer()
                        .hover(|d| d.bg(alpha(p.accent, Fill::CHIP)))
                        .child(track(&self.rects, item.node()))
                        .child(label)
                        .on_click(cx.listener(move |v, _: &ClickEvent, _, cx| {
                            v.more(item, cx);
                        }))
                        .into_any_element(),
                );
            }
            div().absolute().right_0().top(gpui::relative(1.)).child(
                gpui::deferred(
                    gpui::anchored().anchor(gpui::Corner::TopRight).child(
                        div()
                            .id("files-more-menu")
                            .occlude()
                            .relative()
                            // its own Mac view under it comes off while it's up (VEL-147)
                            .child(native::cover())
                            .relative()
                            .flex()
                            .flex_col()
                            .mt(pt(Space::XS))
                            .min_w(pt(200.))
                            .p(pt(Space::XS))
                            .rounded(pt(Radius::CONTROL))
                            .bg(p.top)
                            .border_1()
                            .border_color(p.edge)
                            .shadow_lg()
                            .text_color(p.text)
                            .typed(TypeStyle::Callout, &p)
                            .font_weight(FontWeight::NORMAL)
                            .child(track(&self.rects, A_MORE_MENU))
                            .children(rows),
                    ),
                )
                .with_priority(1),
            )
        });
        let more = act("files-more", A_MORE, "More", p.text)
            .child(icon("ellipsis.circle").size(TypeStyle::Body.size()))
            .when(self.more_open, |d| d.bg(alpha(p.text, Fill::HOVER_TARGET)))
            .children(menu)
            .on_click(cx.listener(|v, _: &ClickEvent, _, cx| v.toggle_more(cx)));
        div()
            .flex()
            .flex_col()
            .gap(pt(10.))
            .child(
                div()
                    .flex()
                    // dd-tasks: in a narrow panel the buttons go under the name rather than squeeze it
                    .flex_wrap()
                    .items_start()
                    .gap(pt(Space::S))
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_w(pt(file_only::NAME_LEAST))
                            .flex()
                            .flex_col()
                            .gap(pt(3.))
                            .child(track(&self.rects, A_TITLE))
                            // AssetDetailView.swift:184-193: title2 bold, its path in callout under it, both whole
                            // dd-tasks: on one line, cut with … where the buttons leave it too little (a file panel), never a
                            // word broken across lines
                            .child(div().typed(TypeStyle::Title2, &p).font_weight(FontWeight::BOLD).truncate().child(f.name.clone()))
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap(pt(Space::S))
                                    .min_w_0()
                                    .child(div().typed(TypeStyle::Callout, &p).font_weight(FontWeight::NORMAL).text_color(p.dim).child(f.path.clone()))
                                    // on this Mac too (`local`): files.show_in_finder, ⇧F
                                    .when(self.here.is_some(), |d| {
                                        d.child(
                                            // a small borderless button in the tint, with the folder symbol
                                            div()
                                                .id("files-finder")
                                                .relative()
                                                .flex()
                                                .flex_none()
                                                .items_center()
                                                .gap(pt(3.))
                                                .typed(TypeStyle::Caption, &p)
                                                .text_color(p.chrome)
                                                .cursor_pointer()
                                                .child(track(&self.rects, A_FINDER))
                                                .child(icon("folder").size(11.).color(p.chrome))
                                                .child("Show in Finder")
                                                .on_click(cx.listener(|v, _: &ClickEvent, _, cx| v.show_in_finder(cx))),
                                        )
                                    }),
                            ),
                    )
                    .child(share)
                    .child(delete)
                    .child(more)
                    // KindBadge (Format.swift:991-999): its symbol and word in caption2 semibold on a capsule
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap(pt(3.))
                            .px(pt(7.))
                            .py(pt(3.))
                            .rounded_full()
                            .bg(p.surface)
                            .typed(TypeStyle::Caption2, &p)
                            .child(icon(fmt::symbol(kind_name(f))).size(TypeStyle::Caption2.size()).weight(FontWeight::SEMIBOLD))
                            .child(fmt::label(kind_name(f))),
                    ),
            )
            .when(!chips.is_empty(), |d| {
                d.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(pt(Space::XS))
                        .children(chips)
                        .child(div().w(pt(6.)))
                        .children(compare),
                )
            })
            // AssetDetailView.swift:215-221: when (clock) and who (person), caption, in the secondary
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(pt(Space::M))
                    .typed(TypeStyle::Caption, &p)
                    .text_color(p.dim)
                    .when(!at.is_empty(), |d| {
                        d.child(div().flex().items_center().gap(pt(3.)).child(icon("clock").size(TypeStyle::Caption.size()).color(p.dim)).child(at))
                    })
                    .when(!by.is_empty(), |d| {
                        d.child(div().flex().items_center().gap(pt(3.)).child(icon("person").size(TypeStyle::Caption.size()).color(p.dim)).child(by))
                    }),
            )
            .into_any_element()
    }

    fn notes_section(&self, f: &File, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx).clone();
        let timed = self.is_timed();
        let image = self.is_image();
        let shown = self.shown_version().map(|v| v.id.clone());
        let pins: std::collections::HashMap<usize, u32> = self.pin_numbers().into_iter().collect();
        // a small toggle button (`.toggleStyle(.button).controlSize(.small)`): its symbol and words, lit while on
        let button = |id: u64,
                      symbol: &'static str,
                      label: String,
                      mono: bool,
                      on: bool,
                      cx: &mut Context<Self>,
                      f: fn(&mut FilesView, &mut Context<FilesView>)| {
            div()
                .id(("files-btn", id as usize))
                .relative()
                .flex()
                .items_center()
                .gap(pt(3.))
                .px(pt(Space::S))
                .py(pt(2.))
                .rounded(pt(Radius::CHIP))
                .map(|d| if mono { d.mono(TypeStyle::Caption) } else { d.typed(TypeStyle::Caption, &p) })
                .cursor_pointer()
                .bg(if on { alpha(p.accent, Fill::CHIP) } else { p.quaternary })
                .child(track(&self.rects, id))
                .child(icon(symbol).size(TypeStyle::Caption.size()))
                .child(label)
                .on_click(cx.listener(move |v, _: &ClickEvent, _, cx| f(v, cx)))
        };
        let playhead = self.playhead.unwrap_or(0.);
        let tools = div()
            .flex()
            .gap_2()
            .items_center()
            .when(timed, |d| {
                d.child(button(A_STAMP, "clock", fmt::timecode(playhead), true, self.stamp, cx, |v, cx| {
                    v.stamp = !v.stamp;
                    cx.notify();
                }))
            })
            .when(image, |d| {
                let (symbol, label) = if self.pending_pin.is_some() { ("mappin.circle.fill", "Pinned") } else { ("mappin", "Pin") };
                d.child(button(A_PIN, symbol, label.to_string(), false, self.pin_mode, cx, |v, cx| v.toggle_pin_mode(cx)))
            })
            .child(div().flex_1())
            .child({
                // the ink button (Tokens.swift InkButton): the highlight with the sky's colour on it; the system's grey
                // and the secondary while there's nothing to add
                let ready = !self.composer.read(cx).value().trim().is_empty();
                div()
                    .id(("files-btn", A_ADD as usize))
                    .relative()
                    .px(pt(Space::S))
                    .py(pt(2.))
                    .rounded(pt(Radius::CHIP))
                    .typed(TypeStyle::Caption, &p)
                    .font_weight(FontWeight::SEMIBOLD)
                    .bg(if ready { p.highlight } else { p.quaternary })
                    .text_color(if ready { p.top } else { p.dim })
                    .when(ready, |d| d.cursor_pointer())
                    .child(track(&self.rects, A_ADD))
                    .child("Add Note")
                    .on_click(cx.listener(|v, _: &ClickEvent, _, cx| {
                        let text = v.composer.read(cx).value().to_string();
                        v.add_note(&text, cx);
                    }))
            });
        let rows: Vec<AnyElement> = self
            .notes
            .iter()
            .enumerate()
            .map(|(i, n)| {
                let other = n
                    .version
                    .as_option()
                    .filter(|r| Some(&r.id) != shown.as_ref())
                    .and_then(|r| f.versions.iter().find(|v| v.id == r.id).map(|v| format!("v{}", v.number)));
                // SyncBadge (AssetDetailView.swift:633-648): each state its symbol and colour, in caption
                let purple = next_theme::theme::color("system.purple", p.dark).unwrap_or(p.accent);
                let (sync, sync_symbol, sync_color) = if n.synced_at.as_option().is_some() {
                    match n.sync_info.as_option().and_then(|s| s.fields.get("marker")).and_then(|m| match &m.kind {
                        Some(ValueKind::StringValue(s)) => Some(s.as_str()),
                        _ => None,
                    }) {
                        Some("failed") => ("Marker failed", "exclamationmark.triangle", p.warm),
                        Some(_) => ("Marker in Resolve", "bookmark.fill", purple),
                        None => ("On the Mac", "checkmark.circle", p.dim),
                    }
                } else {
                    ("Not synced yet", "clock", p.faint)
                };
                let author = n.author.as_option().map(|a| a.name.clone()).unwrap_or_default();
                let when = n.created_at.as_option().map(fmt::day).unwrap_or_default();
                let tc = n.timecode.as_option().map(fmt::secs);
                let discussion = n.post.as_option().map(|p| p.id.clone());
                // NoteRow (AssetDetailView.swift:562-622): 10 round it on the quaternary at 0.35, radius 8
                div()
                    .id(("files-note", i))
                    .relative()
                    .flex()
                    .items_start()
                    .gap(pt(10.))
                    .p(pt(10.))
                    .rounded(pt(Radius::CONTROL))
                    .bg(alpha(p.quaternary, 0.35))
                    .child(track(&self.rects, A_NOTE + i as u64))
                    .child(
                        div()
                            .id(("files-resolve", i))
                            .relative()
                            .flex_none()
                            .cursor_pointer()
                            .child(track(&self.rects, A_RESOLVE + i as u64))
                            .child(
                                icon(if n.resolved { "checkmark.circle.fill" } else { "circle" })
                                    .size(TypeStyle::Title3.size())
                                    .color(if n.resolved { p.done } else { p.dim }),
                            )
                            .on_click(cx.listener(move |v, _: &ClickEvent, _, cx| v.toggle_note(i, cx))),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .gap(pt(Space::XS))
                            .child(
                                div()
                                    .flex()
                                    .gap(pt(6.))
                                    .items_center()
                                    .typed(TypeStyle::Caption, &p)
                                    .when_some(tc, |d, t| {
                                        // mono caption semibold in the accent, on a capsule of the tint at 0.15
                                        d.child(
                                            div()
                                                .id(("files-seek", i))
                                                .relative()
                                                .px(pt(6.))
                                                .py(pt(2.))
                                                .rounded_full()
                                                .bg(alpha(p.chrome, Fill::CHIP))
                                                .cursor_pointer()
                                                .mono(TypeStyle::Caption)
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(p.accent)
                                                .child(track(&self.rects, A_SEEK + i as u64))
                                                .child(fmt::timecode(t))
                                                .on_click(
                                                    cx.listener(move |v, _: &ClickEvent, _, cx| v.seek_note(i, cx)),
                                                ),
                                        )
                                    })
                                    .when_some(pins.get(&i), |d, n| {
                                        d.child(
                                            div()
                                                .size(pt(18.))
                                                .rounded_full()
                                                .bg(p.accent)
                                                .text_color(p.ink)
                                                .typed(TypeStyle::Caption2, &p)
                                                .font_weight(FontWeight::BOLD)
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .child(n.to_string()),
                                        )
                                    })
                                    .when_some(other, |d, o| d.child(div().typed(TypeStyle::Caption2, &p).font_weight(FontWeight::NORMAL).text_color(p.dim).child(o)))
                                    .child(div().flex_1())
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(pt(3.))
                                            .text_color(sync_color)
                                            .child(icon(sync_symbol).size(TypeStyle::Caption.size()).color(sync_color))
                                            .child(sync),
                                    ),
                            )
                            .child(div().when(n.resolved, |d| d.line_through().text_color(p.dim)).child(n.text.clone()))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(pt(Space::S))
                                    .typed(TypeStyle::Caption, &p)
                                    .text_color(p.dim)
                                    .child(format!("{author} · {when}"))
                                    .when_some(discussion, |d, post| {
                                        let thread = self
                                            .posts
                                            .iter()
                                            .find(|fp| fp.post.as_option().is_some_and(|x| x.id == post))
                                            .and_then(|fp| fp.thread.as_option().map(|t| t.id.clone()))
                                            .unwrap_or_default();
                                        d.child(
                                            div()
                                                .id(("files-discussion", i))
                                                .flex()
                                                .items_center()
                                                .gap(pt(3.))
                                                .cursor_pointer()
                                                .text_color(p.accent)
                                                .child(icon("bubble.left.and.bubble.right").size(TypeStyle::Caption.size()).color(p.accent))
                                                .child("Discussion")
                                                .on_click(cx.listener(move |_, _: &ClickEvent, _, cx| {
                                                    cx.emit(FilesEvent::OpenPost {
                                                        thread: thread.clone(),
                                                        post: post.clone(),
                                                    });
                                                })),
                                        )
                                    }),
                            ),
                    )
                    .into_any_element()
            })
            .collect();
        let open = self.notes.iter().filter(|n| !n.resolved).count();
        div()
            .relative()
            .flex()
            .flex_col()
            .gap(pt(10.))
            .child(track(&self.rects, A_NOTES))
            .child(
                div()
                    .flex()
                    .gap(pt(Space::S))
                    .items_baseline()
                    .child(div().typed(TypeStyle::Headline, &p).child("Notes"))
                    .when(open > 0, |d| d.child(div().typed(TypeStyle::Caption, &p).text_color(p.dim).child(format!("{open} open"))))
                    .when(kind_name(f) == "timeline", |d| {
                        d.child(div().flex_1())
                            .child(div().typed(TypeStyle::Caption, &p).text_color(p.dim).child("Become markers in Resolve"))
                    }),
            )
            // the note's field (AssetDetailView.swift:263-276): 8 round it, the text's background, radius 8, the
            // secondary's edge at 0.25
            .child(
                div()
                    .relative()
                    .p(pt(Space::S))
                    .rounded(pt(Radius::CONTROL))
                    .bg(p.top)
                    .border_1()
                    .border_color(alpha(p.dim, 0.25))
                    .child(track(&self.rects, A_COMPOSER))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|v, _: &MouseDownEvent, window, cx| window.focus(&v.composer.focus_handle(cx))),
                    )
                    .child(self.composer.clone()),
            )
            .child(tools)
            .children(rows)
            .into_any_element()
    }

    fn posts_section(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.posts.is_empty() {
            return None;
        }
        let p = palette(cx).clone();
        let rows: Vec<AnyElement> = self
            .posts
            .iter()
            .enumerate()
            .map(|(i, fp)| {
                let post = fp.post.as_option().cloned().unwrap_or_default();
                let t = fp.thread.as_option().cloned().unwrap_or_default();
                let author = post.author.as_option().map(|a| a.name.clone()).unwrap_or_default();
                let when = post.created_at.as_option().map(fmt::day).unwrap_or_default();
                let text: String = post_text(&post).chars().take(140).collect();
                let (thread, pid) = (t.id.clone(), post.id.clone());
                // AssetDetailView.swift:314-333: who, where and when over the words, a chevron at its end, on the
                // quaternary at 0.35, radius 8
                div()
                    .id(("files-post", i))
                    .relative()
                    .flex()
                    .items_start()
                    .gap(pt(10.))
                    .p(pt(10.))
                    .rounded(pt(Radius::CONTROL))
                    .bg(alpha(p.quaternary, 0.35))
                    .cursor_pointer()
                    .child(track(&self.rects, A_POST + i as u64))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .gap(pt(3.))
                            .child(
                                div()
                                    .flex()
                                    .items_baseline()
                                    .gap(pt(6.))
                                    .child(div().font_weight(FontWeight::SEMIBOLD).child(author))
                                    .child(div().typed(TypeStyle::Caption, &p).text_color(p.dim).truncate().child(t.title.clone()))
                                    .child(div().flex_1())
                                    .child(div().mono(TypeStyle::Caption).text_color(p.dim).child(when)),
                            )
                            .child(div().line_clamp(3).child(text)),
                    )
                    .child(icon("chevron.right").size(TypeStyle::Caption.size()).color(p.faint))
                    .on_click(cx.listener(move |_, _: &ClickEvent, _, cx| {
                        cx.emit(FilesEvent::OpenPost { thread: thread.clone(), post: pid.clone() });
                    }))
                    .into_any_element()
            })
            .collect();
        Some(
            div()
                .relative()
                .flex()
                .flex_col()
                .gap(pt(Space::S))
                .child(track(&self.rects, A_POSTS))
                .child(div().typed(TypeStyle::Headline, &p).child("On the board"))
                .children(rows)
                .into_any_element(),
        )
    }

    fn details(&self, f: &File, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx).clone();
        let v = version(f, self.version.as_deref());
        let mut rows: Vec<(String, String)> = vec![
            ("Project".into(), f.project.clone()),
            ("Versions".into(), f.versions.len().max(f.version_count as usize).to_string()),
        ];
        if let Some(v) = v {
            rows.push(("Published".into(), v.at.as_option().map(fmt::day).unwrap_or_default()));
            if let Some(meta) = v.meta.as_option() {
                let mut keys: Vec<&String> = meta.fields.keys().collect();
                keys.sort();
                for k in keys {
                    if let Some(s) = scalar(k, &meta.fields[k]) {
                        rows.push((k.clone(), s));
                    }
                }
            }
            for r in &v.renditions {
                rows.push((format!("File: {}", r.role), format!("{} · {}", r.name, fmt::bytes(r.size))));
            }
        }
        // AssetDetailView.swift:341-357: "Details", then a grid in callout, 16 across and 4 down, names in the secondary
        div()
            .relative()
            .flex()
            .flex_col()
            .gap(pt(Space::XS))
            .typed(TypeStyle::Callout, &p)
            .font_weight(FontWeight::NORMAL)
            .child(track(&self.rects, A_DETAILS))
            .child(div().typed(TypeStyle::Headline, &p).pb(pt(2.)).child("Details"))
            .children(rows.into_iter().map(|(k, v)| {
                div()
                    .flex()
                    .gap(pt(Space::L))
                    .child(div().w(rems(8.)).flex_none().text_color(p.dim).child(k))
                    .child(div().child(v))
            }))
            .into_any_element()
    }

    /// Two versions compared, in place of the page (CompareView): the shown version left of a divider you drag, the
    /// other right of it, their labels under them, "Drag to compare" and Done between.
    fn compare_view(&self, c: &Compare, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx).clone();
        let size = self.pictures_box.map(|b| b.size);
        if size.is_none() || size != self.pictures_size.get() {
            // the shown version's picture is cut at the divider, known once laid out: draw again with it
            self.pictures_size.set(size);
            cx.on_next_frame(window, |_, _, cx| cx.notify());
        }
        let (w, h) = size.map(|s| (f32::from(s.width), f32::from(s.height))).unwrap_or((0., 0.));
        let x = w * c.split;
        let picture = |r: &Rendition| match self.media(r) {
            Some(path) => img(path).size_full().object_fit(ObjectFit::Contain).into_any_element(),
            None => div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_color(p.dim)
                .child(format!("{} · not on this Mac yet", r.name))
                .into_any_element(),
        };
        let pictures = div()
            .id("files-compare-pictures")
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_hidden()
            .bg(gpui::black())
            .cursor_ew_resize()
            .child(track(&self.rects, A_PICTURES))
            .child(div().absolute().inset_0().child(picture(&c.before)))
            .child(
                div()
                    .absolute()
                    .left_0()
                    .top_0()
                    .h_full()
                    .w(px(x))
                    .overflow_hidden()
                    .child(div().absolute().left_0().top_0().h_full().w(px(w)).child(picture(&c.after))),
            )
            .child(div().absolute().top_0().h_full().left(px(x - 1.)).w(px(2.)).bg(gpui::white()))
            .child(
                div()
                    .absolute()
                    .left(px(x - 15.))
                    .top(px(h / 2. - 15.))
                    .size(px(30.))
                    .rounded_full()
                    .bg(gpui::white())
                    .text_color(gpui::black())
                    .typed(TypeStyle::Caption, &p)
                    .font_weight(FontWeight::BOLD)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(track(&self.rects, A_DIVIDER))
                    .child("↔"),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|v, e: &MouseDownEvent, _, cx| {
                    if let Some(c) = v.comparing.as_mut() {
                        c.dragging = true;
                    }
                    v.drag_split(e.position.x, cx);
                }),
            );
        let label = |id: u64, text: String, bold: bool| {
            div()
                .relative()
                .when(bold, |d| d.font_weight(FontWeight::SEMIBOLD))
                .when(!bold, |d| d.text_color(p.dim))
                .child(track(&self.rects, id))
                .child(text)
        };
        let bar = div()
            .flex()
            .items_center()
            .p_3()
            .gap_3()
            .child(label(A_AFTER, c.after_label.clone(), true))
            .child(div().flex_1())
            .child(label(A_HINT, "Drag to compare".into(), false))
            .child(div().flex_1())
            .child(label(A_BEFORE, c.before_label.clone(), true))
            .child(
                div()
                    .id("files-compare-done")
                    .relative()
                    .ml_3()
                    .px_3()
                    .py_0p5()
                    .rounded_md()
                    .cursor_pointer()
                    .bg(p.accent)
                    .text_color(p.ink)
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(track(&self.rects, A_DONE))
                    .child("Done")
                    .on_click(cx.listener(|v, _: &ClickEvent, _, cx| v.end_compare(cx))),
            );
        div()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .child(track(&self.rects, A_COMPARING))
            .child(pictures)
            .child(bar)
            .into_any_element()
    }

    fn page(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx).clone();
        if let Some(c) = &self.comparing {
            return self.compare_view(c, window, cx);
        }
        let Some(f) = self.file.clone() else {
            return div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_color(p.dim)
                .child(if self.items.is_empty() { "No file" } else { "Choose a file" })
                .into_any_element();
        };
        let caption = self.shown_version().and_then(|v| v.caption.clone()).filter(|c| !c.is_empty());
        let pager = self.pager(cx);
        // AssetDetailView.swift:64-87: 16 between its parts, 20 round them, at most 1100 wide and centred
        let scroll = div()
            .id("files-page")
            .relative()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col()
            .items_center()
            .overflow_y_scroll()
            .track_scroll(&self.page)
            .child(track(&self.rects, A_PAGE))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(pt(Space::L))
                    .p(pt(20.))
                    .w_full()
                    .max_w(pt(1100.))
                    .child(self.viewer(&f, window, cx))
                    .child(self.header(&f, cx))
                    .when_some(caption, |d, c| {
                        d.child(
                            div()
                                .relative()
                                .p(pt(Space::M))
                                .rounded(pt(Radius::CONTROL))
                                .bg(alpha(p.chrome, 0.08))
                                .child(track(&self.rects, A_CAPTION))
                                .child(c),
                        )
                    })
                    .child(self.notes_section(&f, cx))
                    .children(self.posts_section(cx))
                    .child(self.details(&f, cx)),
            );
        div().flex_1().min_w_0().h_full().flex().flex_col().children(pager).child(scroll).into_any_element()
    }
}

impl FilesView {
    /// A button of a question or the sheet: the default one (↩) filled.
    fn modal_button(&self, id: &'static str, a: u64, words: &'static str, fill: Option<(gpui::Rgba, gpui::Rgba)>, p: &next_theme::Palette) -> gpui::Stateful<gpui::Div> {
        div()
            .id(id)
            .relative()
            .px_3()
            .py_1()
            .rounded_md()
            .cursor_pointer()
            .typed(TypeStyle::Subheadline, p)
            .font_weight(if fill.is_some() { FontWeight::SEMIBOLD } else { FontWeight::NORMAL })
            .bg(fill.map_or(p.edge, |f| f.0))
            .text_color(fill.map_or(p.text, |f| f.1))
            .child(track(&self.rects, a))
            .child(words)
    }

    /// Over the screen, dimming it: a click beside the card reaches nothing under it.
    fn modal_el(id: &'static str, card: gpui::Div, p: &next_theme::Palette) -> AnyElement {
        div()
            .id(id)
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .bg(gpui::Rgba { a: 0.5, ..p.bottom })
            .child(card)
            .into_any_element()
    }

    fn card(&self, p: &next_theme::Palette, a: u64, width: f32) -> gpui::Div {
        div()
            .relative()
            .w(rems(width))
            .p_4()
            .flex()
            .flex_col()
            .gap_2()
            .rounded_lg()
            .border_1()
            .border_color(p.edge)
            .bg(p.top)
            .shadow_lg()
            .child(track(&self.rects, a))
    }

    /// Delete from Board…'s question (the Mac's confirmationDialog): what's deleted, what isn't, Cancel and Delete All
    /// Versions (↩).
    fn ask_el(&self, name: &str, p: &next_theme::Palette, cx: &mut Context<Self>) -> AnyElement {
        let card = self
            .card(p, A_ASK, 24.)
            .child(div().font_weight(FontWeight::BOLD).child(share::DELETE_ASK))
            .child(div().typed(TypeStyle::Subheadline, p).truncate().child(name.to_string()))
            .child(div().typed(TypeStyle::Subheadline, p).text_color(p.dim).child(share::DELETE_WHY))
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .pt_2()
                    .child(
                        self.modal_button("files-ask-cancel", A_ASK_CANCEL, "Cancel", None, p)
                            .on_click(cx.listener(|v, _: &ClickEvent, _, cx| v.cancel_delete(cx))),
                    )
                    .child(
                        self.modal_button("files-ask-yes", A_ASK_YES, share::DELETE_YES, Some((p.alert, p.alert_ink)), p)
                            .on_click(cx.listener(|v, _: &ClickEvent, _, cx| v.confirm_delete(cx))),
                    ),
            );
        Self::modal_el("files-ask", card, p)
    }

    /// Share to a Thread…'s sheet (ShareToThreadSheet): the words, the channel, New thread (its title) or one of the
    /// channel's threads, what's wrong, its keys, Cancel and Post (↩).
    fn sheet_el(&self, s: &share::ShareSheet, p: &next_theme::Palette, cx: &mut Context<Self>) -> AnyElement {
        let field = |a: u64, input: &Entity<TextInput>| {
            let input = input.clone();
            div()
                .relative()
                .p_1()
                .px_2()
                .rounded_md()
                .border_1()
                .border_color(p.edge)
                .bg(p.surface)
                .child(track(&self.rects, a))
                .on_mouse_down(MouseButton::Left, {
                    let input = input.clone();
                    move |_: &MouseDownEvent, window: &mut Window, cx: &mut App| window.focus(&input.focus_handle(cx))
                })
                .child(input)
        };
        let label = |t: &'static str| div().pt_1().typed(TypeStyle::Caption, p).text_color(p.dim).child(t);
        let arrow = |id: &'static str, glyph: &'static str, by: i32, cx: &mut Context<Self>| {
            div()
                .id(id)
                .px_2()
                .rounded_md()
                .cursor_pointer()
                .border_1()
                .border_color(p.edge)
                .child(glyph)
                .on_click(cx.listener(move |v, _: &ClickEvent, _, cx| v.share_channel(by, cx)))
        };
        let channel = div()
            .relative()
            .flex()
            .items_center()
            .gap_2()
            .child(track(&self.rects, A_SHEET_CHANNEL))
            .child(arrow("files-sheet-ch-prev", "‹", -1, cx))
            .child(div().flex_1().truncate().font_weight(FontWeight::SEMIBOLD).child(s.channel_name().to_string()))
            .child(arrow("files-sheet-ch-next", "›", 1, cx));
        let row = |id: (&'static str, usize), a: u64, title: String, on: bool, pick: usize, cx: &mut Context<Self>| {
            div()
                .id(id)
                .relative()
                .flex()
                .items_center()
                .gap_2()
                .px_2()
                .py_0p5()
                .rounded_md()
                .cursor_pointer()
                .when(on, |d| d.bg(p.surface).border_1().border_color(p.accent))
                .child(track(&self.rects, a))
                .child(div().flex_1().truncate().child(title))
                .when(on, |d| d.child(div().text_color(p.accent).child("✓")))
                .on_click(cx.listener(move |v, _: &ClickEvent, _, cx| {
                    if let Some(s) = v.sharing.as_mut() {
                        s.pick = pick;
                        v.sheet_problem = None;
                        v.focus_field = Some(pick != 0);
                        cx.notify();
                    }
                }))
        };
        let mut threads = div().relative().flex().flex_col().gap_0p5().child(track(&self.rects, A_SHEET_THREADS));
        threads = threads.child(row(("files-sheet-new", 0), A_SHEET_NEW, "New thread".into(), s.pick == 0, 0, cx));
        if s.pick == 0 {
            threads = threads.child(field(A_SHEET_TITLE, &self.title));
        }
        for (i, (_, t)) in s.threads.iter().enumerate() {
            threads = threads.child(row(("files-sheet-thread", i), A_SHEET_THREAD0 + i as u64, t.clone(), s.pick == i + 1, i + 1, cx));
        }
        if s.threads.is_empty() {
            threads = threads.child(div().px_2().typed(TypeStyle::Subheadline, p).text_color(p.dim).child("No threads in this channel yet"));
        }
        let card = self
            .card(p, A_SHEET, 28.)
            .child(div().font_weight(FontWeight::BOLD).truncate().child(format!("Share {}", s.name)))
            .child(label("Say something (optional)"))
            .child(field(A_SHEET_WORDS, &self.words))
            .child(label("Channel"))
            .child(channel)
            .child(label("Thread"))
            .child(threads)
            .children(self.sheet_problem.clone().map(|why| {
                div().relative().typed(TypeStyle::Subheadline, p).text_color(p.alert).child(track(&self.rects, A_SHEET_PROBLEM)).child(why)
            }))
            .child(
                div()
                    .relative()
                    .typed(TypeStyle::Caption, p)
                    .text_color(p.dim)
                    .child(track(&self.rects, A_SHEET_KEYS))
                    .child(SHEET_KEYS),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .pt_2()
                    .child(
                        self.modal_button("files-sheet-cancel", A_SHEET_CANCEL, "Cancel", None, p)
                            .on_click(cx.listener(|v, _: &ClickEvent, _, cx| v.cancel_share(cx))),
                    )
                    .child(self.modal_button("files-sheet-post", A_SHEET_POST, "Post", Some((p.accent, p.ink)), p).on_click(
                        cx.listener(|v, _: &ClickEvent, _, cx| {
                            v.post_share(cx);
                        }),
                    )),
            );
        Self::modal_el("files-sheet", card, p)
    }
}

/// The sheet's keys, as its foot says them.
pub const SHEET_KEYS: &str = "↑↓ thread · ⌥↑↓ channel · ⇥ title · ↩ post · Esc cancel";

/// The scrolls and drags on the screen, before anything in it has them (MediaEvents.swift's monitor): a scroll over the
/// image is its zoom's before it's the page's, and a drag that pans the image or moves the divider follows the pointer
/// wherever it goes until the button's up.
fn catcher(view: gpui::WeakEntity<FilesView>) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |_, _, window, _| {
            let v = view.clone();
            window.on_mouse_event(move |e: &ScrollWheelEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture && v.update(cx, |v, cx| v.scrolled(e, cx)).unwrap_or(false) {
                    cx.stop_propagation();
                }
            });
            let v = view.clone();
            window.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture {
                    let _ = v.update(cx, |v, cx| {
                        v.pointer = Some(e.position);
                        if v.panning.is_some() || v.comparing.as_ref().is_some_and(|c| c.dragging) {
                            v.dragged(e, cx);
                        }
                    });
                }
            });
            let v = view.clone();
            window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture {
                    let _ = v.update(cx, |v, cx| {
                        if v.panning.is_some() {
                            cx.notify(); // the cursor goes back to a hand
                        }
                        v.released();
                    });
                }
            });
        },
    )
    .absolute()
    .size_full()
}

/// A numbered pin, centred on (`x`, `y`) in the viewer.
fn pin(x: f32, y: f32, label: &str, bg: gpui::Rgba, ink: gpui::Rgba) -> AnyElement {
    let r = 11.;
    div()
        .absolute()
        .left(px(x - r))
        .top(px(y - r))
        .size(px(r * 2.))
        .rounded_full()
        .bg(bg)
        .border_2()
        .border_color(gpui::white())
        .text_color(ink)
        .text_size(TypeStyle::Caption.rems())
        .font_weight(FontWeight::BOLD)
        .flex()
        .items_center()
        .justify_center()
        .child(label.to_string())
        .into_any_element()
}

/// A meta value the details show: a string, number or bool (bytes, durations and bitrates said as people say them).
fn scalar(key: &str, v: &buffa_types::google::protobuf::Value) -> Option<String> {
    use ValueKind as K;
    let n = match &v.kind {
        Some(K::NumberValue(n)) => *n,
        Some(K::StringValue(s)) => return Some(s.clone()),
        Some(K::BoolValue(b)) => return Some(if *b { "yes" } else { "no" }.into()),
        _ => return None,
    };
    Some(match key {
        "bytes" => fmt::bytes(n as i64),
        "duration" => fmt::timecode(n),
        "bitrate" => format!("{:.1} Mbps", n / 1e6),
        _ if n.fract() == 0. => format!("{}", n as i64),
        _ => format!("{n}"),
    })
}

impl EventEmitter<FilesEvent> for FilesView {}

impl Focusable for FilesView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for FilesView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // VEL-147: its Mac view has AppKit's keys only while it has GPUI's focus; a click on it (GPUI never sees one)
        // gives it the focus
        native::set_keys(&self.viewer, self.player_focus.is_focused(window));
        if self.clicks.is_none() {
            let id = self.viewer.clone();
            self.clicks = Some(cx.spawn_in(window, async move |this, cx| {
                loop {
                    native::clicked(&id).await;
                    let focused = this.update_in(cx, |v, window, cx| {
                        window.focus(&v.player_focus);
                        cx.notify();
                    });
                    if focused.is_err() {
                        break;
                    }
                }
            }));
        }
        if self.menu_asks.is_none() {
            let id = self.viewer.clone();
            self.menu_asks = Some(cx.spawn_in(window, async move |this, cx| {
                loop {
                    let at = native::menu_asked(&id).await;
                    if this.update(cx, |v, cx| v.ask_menu(Some(at), cx)).is_err() {
                        break;
                    }
                }
            }));
        }
        self.viewer_box = self.rects.borrow().get(&A_VIEWER).copied();
        self.pictures_box = self.rects.borrow().get(&A_PICTURES).copied();
        forget(&self.rects, A_ROOT..A_END);
        forget(&self.rects, A_ROW..A_ROW + ROWS as u64);
        a11y::request(window, cx);
        if self.leave_composer {
            self.leave_composer = false;
            window.focus(&self.focus);
        }
        if let Some(words) = self.focus_field.take() {
            let field = if words || self.sharing.as_ref().is_some_and(|s| s.pick != 0) { &self.words } else { &self.title };
            window.focus(&field.focus_handle(cx));
        }
        let p = palette(cx).clone();
        let left = (!self.file_only).then(|| self.left(cx));
        // dd-tasks: a file alone is its viewer only (file_only.rs)
        let viewed = self.viewed.replace(false);
        let page = if self.file_only { self.file_only_page(window, cx) } else { self.page(window, cx) };
        if self.viewed.get() != viewed {
            // the panel's hints, drawn before this screen, say so in the next frame
            cx.on_next_frame(window, |_, _, cx| cx.notify());
        }
        if !self.viewed.get() && self.player_focus.is_focused(window) {
            // its view's gone (another file, a question): the keys come back to the screen
            native::set_keys(&self.viewer, false);
            window.focus(&self.focus);
        }
        // the toast (AssetDetailView.swift:106-111): a capsule of the material at the bottom's middle, 20 up, callout
        // medium, 14 across and 8 up and down
        let status = (!self.status.is_empty()).then(|| {
            div().absolute().bottom(pt(20.)).left_0().right_0().flex().justify_center().child(
                div()
                    .relative()
                    .px(pt(14.))
                    .py(pt(Space::S))
                    .rounded_full()
                    .bg(p.surface)
                    .border_1()
                    .border_color(p.quaternary)
                    .shadow_md()
                    .typed(TypeStyle::Callout, &p)
                    .child(track(&self.rects, A_STATUS))
                    .child(self.status.clone())
                    // VEL-121: a file asked for that hasn't come, Retry beside the words (secret chips' Retry)
                    .when(self.open_lost(), |d| {
                        d.flex().items_center().gap(pt(10.)).child(
                            div()
                                .id("files-retry")
                                .relative()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.accent)
                                .cursor_pointer()
                                .child(track(&self.rects, A_RETRY))
                                .child("Retry")
                                .on_click(cx.listener(|v, _, _, cx| {
                                    v.retry_open(cx);
                                })),
                        )
                    }),
            )
        });
        div()
            .id("files")
            .relative()
            .size_full()
            .flex()
            .track_focus(&self.focus)
            .key_context("Files")
            .on_key_down(cx.listener(Self::on_key))
            .capture_action(cx.listener(|v, _: &next_ui::text_input::Submit, window, cx| v.sheet_field_key(true, window, cx)))
            .capture_action(cx.listener(|v, _: &next_ui::text_input::Escape, window, cx| v.sheet_field_key(false, window, cx)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|v, _, window, cx| {
                    if ![&v.composer, &v.words, &v.title].iter().any(|t| t.focus_handle(cx).is_focused(window)) {
                        window.focus(&v.focus);
                    }
                }),
            )
            .child(catcher(cx.entity().downgrade()))
            .child(track(&self.rects, A_ROOT))
            .children(left)
            .child(page)
            .children(status)
            .children(self.asking_delete.as_ref().map(|(_, name)| self.ask_el(name, &p, cx)))
            .children(self.sharing.as_ref().map(|s| self.sheet_el(s, &p, cx)))
    }
}

impl Screen for FilesView {
    fn rects(&self) -> Rects {
        self.rects.clone()
    }

    fn focus(&self, window: &Window, cx: &App) -> Option<NodeId> {
        if self.composer.focus_handle(cx).is_focused(window) {
            return Some(NodeId(A_COMPOSER));
        }
        for (id, field) in [(A_SHEET_WORDS, &self.words), (A_SHEET_TITLE, &self.title)] {
            if self.sharing.is_some() && field.focus_handle(cx).is_focused(window) {
                return Some(NodeId(id));
            }
        }
        // the question's default button, as an alert's: ↩ presses it
        if self.asking_delete.is_some() && self.focus.contains_focused(window, cx) {
            return Some(NodeId(A_ASK_YES));
        }
        if self.focus.contains_focused(window, cx) {
            return Some(NodeId(self.selection().map_or(A_ROOT, |i| A_ROW + i as u64)));
        }
        None
    }

    fn focus_handles(&self, cx: &App) -> Vec<(NodeId, gpui::FocusHandle)> {
        vec![
            (NodeId(A_COMPOSER), self.composer.focus_handle(cx)),
            (NodeId(A_SHEET_WORDS), self.words.focus_handle(cx)),
            (NodeId(A_SHEET_TITLE), self.title.focus_handle(cx)),
        ]
    }

    fn fragment(&self, cx: &App) -> Fragment {
        let rects = self.rects.borrow();
        let mut nodes: Vec<(NodeId, Node)> = vec![];
        let add = |id: u64, role: Role, label: String, click: bool, nodes: &mut Vec<(NodeId, Node)>| -> bool {
            let Some(b) = rects.get(&id) else { return false };
            let mut n = Node::new(role);
            n.set_label(label);
            n.set_bounds(arect(*b));
            if click {
                n.add_action(A11yAction::Click);
            }
            nodes.push((NodeId(id), n));
            true
        };
        let mut kids: Vec<NodeId> = vec![];
        let thread_label = if self.source == Source::Thread { "In this thread (selected)" } else { "In this thread" };
        let mac_label = if self.source == Source::Mac { "On the Mac (selected)" } else { "On the Mac" };
        for (id, label) in [(A_SRC_THREAD, thread_label), (A_SRC_MAC, mac_label)] {
            if add(id, Role::Button, label.into(), true, &mut nodes) {
                kids.push(NodeId(id));
            }
        }
        if add(A_UP, Role::Button, "Up".into(), true, &mut nodes) {
            kids.push(NodeId(A_UP));
        }
        // the list: every row, drawn or not, so VoiceOver counts them all and can move to any. A row not drawn is
        // where the list would draw it (the rows are as far apart as those drawn, and as tall), and ScrollIntoView,
        // Click and Focus bring it in. The selected row is the one VoiceOver's cursor is on (Focus selects it, opening
        // nothing), else the open one.
        if let Some(b) = rects.get(&A_LIST) {
            let count = self.items.len().min(ROWS);
            let selection = self.selection();
            let drawn: Vec<(usize, accesskit::Rect)> =
                self.shown.clone().filter_map(|i| Some((i, arect(*rects.get(&(A_ROW + i as u64))?)))).collect();
            let pitch = match (drawn.first(), drawn.last()) {
                (Some((i, a)), Some((j, b))) if j > i => (b.y0 - a.y0) / (j - i) as f64,
                (Some((_, a)), _) => a.y1 - a.y0,
                _ => 0.,
            };
            let drawn = drawn.first().copied();
            let mut rows = Vec::with_capacity(count);
            for (i, item) in self.items.iter().take(count).enumerate() {
                let id = A_ROW + i as u64;
                let mut n = Node::new(Role::ListItem);
                n.set_label(format!("{}: {}", item.name(), item.detail()));
                n.set_selected(selection == Some(i));
                n.set_position_in_set(i + 1);
                n.set_size_of_set(count);
                n.add_action(A11yAction::Click);
                n.add_action(A11yAction::ScrollIntoView);
                n.add_action(A11yAction::Focus);
                match (rects.get(&id), drawn) {
                    (Some(b), _) => n.set_bounds(arect(*b)),
                    (None, Some((at, r))) => {
                        let dy = (i as f64 - at as f64) * pitch;
                        n.set_bounds(accesskit::Rect { y0: r.y0 + dy, y1: r.y1 + dy, ..r });
                    }
                    (None, None) => {}
                }
                nodes.push((NodeId(id), n));
                rows.push(NodeId(id));
            }
            let mut list = Node::new(Role::List);
            list.set_label(match self.source {
                Source::Thread => format!("Files in the thread ({})", self.items.len()),
                Source::Mac => {
                    format!("The Mac's folder: {}", if self.folder_path.is_empty() { "/" } else { &self.folder_path })
                }
            });
            list.set_children(rows);
            list.set_bounds(arect(*b));
            nodes.push((NodeId(A_LIST), list));
            kids.push(NodeId(A_LIST));
        }
        // the page
        if let Some(f) = &self.file {
            let mut page = vec![];
            let kind = kind_name(f);
            let shown = native::shown(&self.viewer);
            let zoomed = if self.zoom.zoomed_in() {
                format!(", zoomed to {}%", (self.zoom.scale * 100.).round() as i32)
            } else {
                String::new()
            };
            let viewer = match kind {
                "image" => format!("Image: {} ({} pins){zoomed}", f.name, self.pin_numbers().len()),
                "video" | "timeline" => format!("Video: {}{}", f.name, if shown { ", playing in AVKit" } else { "" }),
                _ if shown => format!("{}: {}, in a Mac view", kind, f.name),
                _ => format!("{}: {}, not on this Mac yet", kind, f.name),
            };
            let role = if kind == "image" { Role::Image } else { Role::Group };
            for (id, role, label, click) in [
                (A_VIEWER, role, viewer, kind == "image"),
                (A_TITLE, Role::Heading, format!("{} · {}", f.name, f.path), false),
                (A_PREV, Role::Button, "Previous file".into(), true),
                (A_NEXT, Role::Button, "Next file".into(), true),
                (
                    A_CAPTION,
                    Role::Paragraph,
                    self.shown_version().and_then(|v| v.caption.clone()).unwrap_or_default(),
                    false,
                ),
            ] {
                if add(id, role, label, click, &mut nodes) {
                    page.push(NodeId(id));
                }
            }
            // VEL-166: in a file panel, VoiceOver's Show Menu on the viewer is its file's menu
            if self.file_only
                && let Some((_, n)) = nodes.iter_mut().find(|(id, _)| id.0 == A_VIEWER)
            {
                n.add_action(A11yAction::ShowContextMenu);
            }
            if self.here.is_some() && add(A_FINDER, Role::Button, "Show in Finder".into(), true, &mut nodes) {
                page.push(NodeId(A_FINDER));
            }
            for (id, label) in [(A_SHARE, "Share to a Thread…"), (A_DELETE, "Delete from Board…")] {
                if add(id, Role::Button, label.into(), true, &mut nodes) {
                    page.push(NodeId(id));
                }
            }
            // More, and its menu's rows while it's open
            if let Some(b) = rects.get(&A_MORE) {
                let mut n = Node::new(Role::Button);
                n.set_label("More");
                n.set_expanded(self.more_open);
                n.add_action(A11yAction::Click);
                n.set_bounds(arect(*b));
                nodes.push((NodeId(A_MORE), n));
                page.push(NodeId(A_MORE));
            }
            if self.more_open
                && let Some(b) = rects.get(&A_MORE_MENU)
            {
                let mut rows = vec![];
                for (item, label) in self.more_items() {
                    if add(item.node(), Role::MenuItem, label, true, &mut nodes) {
                        rows.push(NodeId(item.node()));
                    }
                }
                let mut n = Node::new(Role::Menu);
                n.set_label("More");
                n.set_children(rows);
                n.set_bounds(arect(*b));
                nodes.push((NodeId(A_MORE_MENU), n));
                page.push(NodeId(A_MORE_MENU));
            }
            if let Some(other) = self.compare_target()
                && add(A_COMPARE, Role::Button, format!("Compare with v{}", other.number), true, &mut nodes)
            {
                page.push(NodeId(A_COMPARE));
            }
            let shown_v = self.shown_version().map(|v| v.id.clone());
            for (i, v) in f.versions.iter().enumerate() {
                let id = A_VERSION + i as u64;
                let Some(b) = rects.get(&id) else { continue };
                let mut n = Node::new(Role::Button);
                n.set_label(format!("Version {}", v.number));
                n.set_selected(shown_v.as_deref() == Some(v.id.as_str()));
                n.add_action(A11yAction::Click);
                n.set_bounds(arect(*b));
                nodes.push((NodeId(id), n));
                page.push(NodeId(id));
            }
            if let Some(b) = rects.get(&A_COMPOSER) {
                let mut n = Node::new(Role::TextInput);
                n.set_label("Add a note");
                n.set_value(self.composer.read(cx).value().to_string());
                n.add_action(A11yAction::SetValue);
                n.add_action(A11yAction::Focus);
                n.set_bounds(arect(*b));
                nodes.push((NodeId(A_COMPOSER), n));
                page.push(NodeId(A_COMPOSER));
            }
            let stamp = format!("Stamp the note with the playhead's time ({})", if self.stamp { "on" } else { "off" });
            let pin = match (self.pin_mode, self.pending_pin) {
                (_, Some((x, y))) => format!("Pinned at {:.2}, {:.2}", x, y),
                (true, None) => "Pin: click the image".into(),
                _ => "Pin the note to a spot on the image".into(),
            };
            for (id, label) in [(A_STAMP, stamp), (A_PIN, pin), (A_ADD, "Add Note".into())] {
                if add(id, Role::Button, label, true, &mut nodes) {
                    page.push(NodeId(id));
                }
            }
            let pins: std::collections::HashMap<usize, u32> = self.pin_numbers().into_iter().collect();
            let mut notes = vec![];
            for (i, n) in self.notes.iter().enumerate() {
                let id = A_NOTE + i as u64;
                let Some(b) = rects.get(&id) else { continue };
                let tc =
                    n.timecode.as_option().map(|d| format!("at {} ", fmt::timecode(fmt::secs(d)))).unwrap_or_default();
                let pin = pins.get(&i).map(|k| format!("pin {k} ")).unwrap_or_default();
                let mut node = Node::new(Role::ListItem);
                node.set_label(format!(
                    "{}{}{}{} — {}",
                    if n.resolved { "Resolved: " } else { "" },
                    tc,
                    pin,
                    n.text,
                    n.author.as_option().map(|a| a.name.clone()).unwrap_or_default()
                ));
                node.set_bounds(arect(*b));
                let mut sub = vec![];
                for (sid, label) in [
                    (A_RESOLVE + i as u64, if n.resolved { "Reopen" } else { "Resolve" }.to_string()),
                    (A_SEEK + i as u64, format!("Play from {}", tc.trim().trim_start_matches("at "))),
                ] {
                    if add(sid, Role::Button, label, true, &mut nodes) {
                        sub.push(NodeId(sid));
                    }
                }
                node.set_children(sub);
                nodes.push((NodeId(id), node));
                notes.push(NodeId(id));
            }
            if let Some(b) = rects.get(&A_NOTES) {
                let mut n = Node::new(Role::List);
                n.set_label(format!("Notes ({} open)", self.notes.iter().filter(|n| !n.resolved).count()));
                n.set_children(notes);
                n.set_bounds(arect(*b));
                nodes.push((NodeId(A_NOTES), n));
                page.push(NodeId(A_NOTES));
            }
            let mut posts = vec![];
            for (i, fp) in self.posts.iter().enumerate() {
                let post = fp.post.as_option();
                let label = format!(
                    "@{} in {}: {}",
                    post.and_then(|p| p.author.as_option()).map(|a| a.name.clone()).unwrap_or_default(),
                    fp.thread.as_option().map(|t| t.title.clone()).unwrap_or_default(),
                    post.map(post_text).unwrap_or_default()
                );
                if add(A_POST + i as u64, Role::Link, label, true, &mut nodes) {
                    posts.push(NodeId(A_POST + i as u64));
                }
            }
            if let Some(b) = rects.get(&A_POSTS) {
                let mut n = Node::new(Role::List);
                n.set_label("On the board");
                n.set_children(posts);
                n.set_bounds(arect(*b));
                nodes.push((NodeId(A_POSTS), n));
                page.push(NodeId(A_POSTS));
            }
            if add(A_DETAILS, Role::Group, "Details".into(), false, &mut nodes) {
                page.push(NodeId(A_DETAILS));
            }
            if let Some(b) = rects.get(&A_PAGE) {
                let mut n = Node::new(Role::Group);
                n.set_label(format!("File: {}", f.name));
                n.set_children(page);
                n.set_bounds(arect(*b));
                nodes.push((NodeId(A_PAGE), n));
                kids.push(NodeId(A_PAGE));
            }
        }
        // two versions compared
        if let Some(c) = &self.comparing
            && let Some(b) = rects.get(&A_COMPARING)
        {
            let mut parts = vec![];
            for (id, role, label, click) in [
                (
                    A_PICTURES,
                    Role::Image,
                    format!("{} left of the divider, {} right of it", c.after_label, c.before_label),
                    false,
                ),
                (A_AFTER, Role::Label, c.after_label.clone(), false),
                (A_HINT, Role::Label, "Drag to compare".into(), false),
                (A_BEFORE, Role::Label, c.before_label.clone(), false),
                (A_DONE, Role::Button, "Done".into(), true),
            ] {
                if add(id, role, label, click, &mut nodes) {
                    parts.push(NodeId(id));
                }
            }
            if let Some(d) = rects.get(&A_DIVIDER) {
                let mut n = Node::new(Role::Slider);
                n.set_label(format!("Divider: {} left, {} right", c.after_label, c.before_label));
                n.set_numeric_value((c.split as f64 * 100.).round());
                n.set_min_numeric_value(0.);
                n.set_max_numeric_value(100.);
                n.set_numeric_value_step(10.);
                for a in [A11yAction::Increment, A11yAction::Decrement, A11yAction::SetValue] {
                    n.add_action(a);
                }
                n.set_bounds(arect(*d));
                nodes.push((NodeId(A_DIVIDER), n));
                parts.insert(1, NodeId(A_DIVIDER));
            }
            let mut n = Node::new(Role::Group);
            n.set_label(format!("Comparing {} with {}", c.after_label, c.before_label));
            n.set_children(parts);
            n.set_bounds(arect(*b));
            nodes.push((NodeId(A_COMPARING), n));
            kids.push(NodeId(A_COMPARING));
        }
        // Delete's question: a dialog, its default button the one ↩ presses
        if let Some((_, name)) = &self.asking_delete
            && let Some(b) = rects.get(&A_ASK)
        {
            let mut buttons = vec![];
            for (id, label) in [(A_ASK_CANCEL, "Cancel"), (A_ASK_YES, share::DELETE_YES)] {
                if add(id, Role::Button, label.into(), true, &mut nodes) {
                    buttons.push(NodeId(id));
                }
            }
            let mut n = Node::new(Role::Dialog);
            n.set_label(share::DELETE_ASK);
            n.set_description(format!("{name}. {}", share::DELETE_WHY));
            n.set_children(buttons);
            n.set_bounds(arect(*b));
            nodes.push((NodeId(A_ASK), n));
            kids.push(NodeId(A_ASK));
        }
        // the share sheet: its fields, the channel, the threads to pick from, what's wrong, its keys, Cancel and Post
        if let Some(s) = &self.sharing
            && let Some(b) = rects.get(&A_SHEET)
        {
            let mut parts = vec![];
            let field = |id: u64, label: &str, input: &Entity<TextInput>, nodes: &mut Vec<(NodeId, Node)>| {
                let b = rects.get(&id)?;
                let mut n = Node::new(Role::TextInput);
                n.set_label(label);
                n.set_value(input.read(cx).value().to_string());
                n.add_action(A11yAction::SetValue);
                n.add_action(A11yAction::Focus);
                n.set_bounds(arect(*b));
                nodes.push((NodeId(id), n));
                Some(NodeId(id))
            };
            parts.extend(field(A_SHEET_WORDS, "Say something (optional)", &self.words, &mut nodes));
            if let Some(b) = rects.get(&A_SHEET_CHANNEL) {
                let mut n = Node::new(Role::Button);
                n.set_label(format!("Channel: {}", s.channel_name()));
                for a in [A11yAction::Click, A11yAction::Increment, A11yAction::Decrement] {
                    n.add_action(a);
                }
                n.set_bounds(arect(*b));
                nodes.push((NodeId(A_SHEET_CHANNEL), n));
                parts.push(NodeId(A_SHEET_CHANNEL));
            }
            let mut picks = vec![];
            let radio = |id: u64, label: String, on: bool, nodes: &mut Vec<(NodeId, Node)>| {
                let b = rects.get(&id)?;
                let mut n = Node::new(Role::RadioButton);
                n.set_label(label);
                n.set_selected(on);
                n.add_action(A11yAction::Click);
                n.set_bounds(arect(*b));
                nodes.push((NodeId(id), n));
                Some(NodeId(id))
            };
            picks.extend(radio(A_SHEET_NEW, "New thread".into(), s.pick == 0, &mut nodes));
            if s.pick == 0 {
                picks.extend(field(A_SHEET_TITLE, "Title", &self.title, &mut nodes));
            }
            for (i, (_, t)) in s.threads.iter().enumerate() {
                picks.extend(radio(A_SHEET_THREAD0 + i as u64, t.clone(), s.pick == i + 1, &mut nodes));
            }
            if let Some(b) = rects.get(&A_SHEET_THREADS) {
                let mut n = Node::new(Role::RadioGroup);
                n.set_label(format!("Thread in {}", s.channel_name()));
                n.set_children(picks);
                n.set_bounds(arect(*b));
                nodes.push((NodeId(A_SHEET_THREADS), n));
                parts.push(NodeId(A_SHEET_THREADS));
            }
            for (id, role, label, click) in [
                (A_SHEET_PROBLEM, Role::Status, self.sheet_problem.clone().unwrap_or_default(), false),
                (A_SHEET_KEYS, Role::Label, SHEET_KEYS.to_string(), false),
                (A_SHEET_CANCEL, Role::Button, "Cancel".to_string(), true),
                (A_SHEET_POST, Role::Button, "Post".to_string(), true),
            ] {
                if add(id, role, label, click, &mut nodes) {
                    parts.push(NodeId(id));
                }
            }
            let mut n = Node::new(Role::Dialog);
            n.set_label(format!("Share {}", s.name));
            n.set_children(parts);
            n.set_bounds(arect(*b));
            nodes.push((NodeId(A_SHEET), n));
            kids.push(NodeId(A_SHEET));
        }
        // dd-tasks: a file panel's zoom and pins buttons (file_only.rs)
        kids.extend(self.file_only_nodes(&rects, &mut nodes));
        if add(A_STATUS, Role::Status, self.status.clone(), false, &mut nodes) {
            kids.push(NodeId(A_STATUS));
        }
        if self.open_lost() && add(A_RETRY, Role::Button, "Retry".into(), true, &mut nodes) {
            kids.push(NodeId(A_RETRY));
        }
        let mut root = Node::new(Role::Group);
        root.set_label("Files");
        root.set_children(kids);
        if let Some(b) = rects.get(&A_ROOT) {
            root.set_bounds(arect(*b));
        }
        nodes.push((NodeId(A_ROOT), root));
        Fragment { root: NodeId(A_ROOT), nodes, focus: None }
    }

    fn act(&mut self, req: &accesskit::ActionRequest, cx: &mut Context<Self>) -> bool {
        let id = req.target_node.0;
        let row = (A_ROW..A_ROW + ROWS as u64).contains(&id).then(|| (id - A_ROW) as usize);
        if row.is_none() && !(A_ROOT..A_END).contains(&id) {
            return false;
        }
        // dd-tasks: a file panel's zoom and pins buttons (file_only.rs)
        if let Some(done) = self.file_only_act(req, cx) {
            return done;
        }
        if (req.action, id) == (A11yAction::Click, A_RETRY) {
            return self.retry_open(cx);
        }
        // a question or the sheet is up: only theirs, as only their keys work
        if self.asking_delete.is_some() {
            match (req.action, id) {
                (A11yAction::Click, A_ASK_CANCEL) => self.cancel_delete(cx),
                (A11yAction::Click, A_ASK_YES) => self.confirm_delete(cx),
                _ => return false,
            }
            return true;
        }
        if let Some(s) = &self.sharing {
            let n = s.channels.len();
            let at = s.channel;
            match (req.action, id) {
                (A11yAction::Click, A_SHEET_CANCEL) => self.cancel_share(cx),
                (A11yAction::Click, A_SHEET_POST) => {
                    self.post_share(cx);
                }
                // a click goes on to the next channel, after the last the first
                (A11yAction::Click, A_SHEET_CHANNEL) if n > 0 => self.share_channel(if at + 1 < n { 1 } else { -(at as i32) }, cx),
                (A11yAction::Increment, A_SHEET_CHANNEL) => self.share_channel(1, cx),
                (A11yAction::Decrement, A_SHEET_CHANNEL) => self.share_channel(-1, cx),
                (A11yAction::Click, i) if i == A_SHEET_NEW || (A_SHEET_THREAD0..A_SHEET_THREAD0 + share::MOST_THREADS as u64).contains(&i) => {
                    let pick = if i == A_SHEET_NEW { 0 } else { (i - A_SHEET_THREAD0) as usize + 1 };
                    if let Some(s) = self.sharing.as_mut()
                        && pick <= s.threads.len()
                    {
                        s.pick = pick;
                        self.sheet_problem = None;
                    }
                }
                (A11yAction::SetValue, A_SHEET_WORDS | A_SHEET_TITLE) => {
                    let Some(ActionData::Value(v)) = &req.data else { return false };
                    let field = if id == A_SHEET_WORDS { &self.words } else { &self.title };
                    field.update(cx, |t, cx| t.set_text(v, cx));
                }
                _ => return false,
            }
            cx.notify();
            return true;
        }
        // a row, drawn or not: ScrollIntoView scrolls the list to it; Click opens it (a file on the right, a folder in
        // the list); Focus (VoiceOver's cursor, keyboard focus following it) selects it and opens nothing, as Finder
        // does. Each scrolls it in.
        if let Some(ix) = row {
            if ix >= self.items.len() {
                return false;
            }
            match req.action {
                A11yAction::ScrollIntoView => {
                    self.reveal(ix);
                    cx.notify();
                }
                A11yAction::Click => self.select(ix, cx),
                A11yAction::Focus => self.point(ix, cx),
                _ => return false,
            }
            return true;
        }
        match (req.action, id) {
            (A11yAction::Click, A_SHARE) => {
                self.open_share(cx);
            }
            (A11yAction::Click, A_MORE) => self.toggle_more(cx),
            (A11yAction::Click, i) if self.more_open && More::of_node(i).is_some() => {
                if let Some(item) = More::of_node(i) {
                    self.more(item, cx);
                }
            }
            (A11yAction::Click, A_DELETE) => {
                self.ask_delete(cx);
            }
            (A11yAction::Click, A_SRC_THREAD) => self.set_source(Source::Thread, cx),
            (A11yAction::Click, A_SRC_MAC) => self.set_source(Source::Mac, cx),
            (A11yAction::Click, A_UP) => {
                self.up(cx);
            }
            (A11yAction::Click, A_PREV) => {
                self.step(-1, cx);
            }
            (A11yAction::Click, A_NEXT) => {
                self.step(1, cx);
            }
            (A11yAction::Click, A_STAMP) => {
                self.stamp = !self.stamp;
            }
            (A11yAction::Click, A_PIN) => self.toggle_pin_mode(cx),
            (A11yAction::Click, A_ADD) => {
                let text = self.composer.read(cx).value().to_string();
                self.add_note(&text, cx);
            }
            (A11yAction::Click, A_COMPARE) => {
                self.compare(cx);
            }
            (A11yAction::Click, A_FINDER) => self.show_in_finder(cx),
            (A11yAction::Click, A_DONE) => self.end_compare(cx),
            (A11yAction::Increment | A11yAction::Decrement, A_DIVIDER) => {
                let by = if req.action == A11yAction::Increment { 0.1 } else { -0.1 };
                let split = self.comparing.as_ref().map_or(0.5, |c| c.split) + by;
                self.set_split(split, cx);
            }
            (A11yAction::SetValue, A_DIVIDER) => {
                if let Some(ActionData::NumericValue(n)) = &req.data {
                    self.set_split(*n as f32 / 100., cx);
                }
            }
            (A11yAction::ShowContextMenu, A_VIEWER) => return self.ask_menu(None, cx),
            (A11yAction::Click, A_VIEWER) => {
                // a click on the image from outside: a pin at its middle, in pin mode
                if self.pin_mode {
                    self.pin_at(0.5, 0.5, cx);
                }
            }
            (A11yAction::SetValue, A_COMPOSER) => {
                if let Some(ActionData::Value(v)) = &req.data {
                    self.composer.update(cx, |t, cx| t.set_text(v, cx));
                }
            }
            (A11yAction::Click, i) if (A_VERSION..A_COMPOSER).contains(&i) => {
                if let Some(v) =
                    self.file.as_ref().and_then(|f| f.versions.get((i - A_VERSION) as usize)).map(|v| v.id.clone())
                {
                    self.choose_version(&v, cx);
                }
            }
            (A11yAction::Click, i) if (A_RESOLVE..A_SEEK).contains(&i) => {
                self.toggle_note((i - A_RESOLVE) as usize, cx)
            }
            (A11yAction::Click, i) if (A_SEEK..A_POSTS).contains(&i) => self.seek_note((i - A_SEEK) as usize, cx),
            (A11yAction::Click, i) if (A_POST..A_DETAILS).contains(&i) => {
                if let Some(fp) = self.posts.get((i - A_POST) as usize) {
                    let thread = fp.thread.as_option().map(|t| t.id.clone()).unwrap_or_default();
                    let post = fp.post.as_option().map(|p| p.id.clone()).unwrap_or_default();
                    cx.emit(FilesEvent::OpenPost { thread, post });
                }
            }
            _ => return false,
        }
        cx.notify();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::TestAppContext;

    fn open(cx: &mut TestAppContext) -> Entity<FilesView> {
        cx.update(|cx| {
            next_theme::install(cx, "night");
            next_ui::text_input::bind_keys(cx);
        });
        let board = next_board::fixture();
        cx.update(|cx| view(board, "thr_30002", cx))
    }

    #[gpui::test]
    fn a_threads_files_open_the_first(cx: &mut TestAppContext) {
        let v = open(cx);
        v.read_with(cx, |v, _| {
            assert_eq!(v.items().len(), 5);
            assert_eq!(v.items()[0].name(), "render.jpg");
            assert_eq!(v.file().unwrap().id, "file_9001");
            assert_eq!(v.shown_version().unwrap().number, 2, "the version its post attached");
            assert_eq!(v.notes().len(), 3);
            assert_eq!(v.pin_numbers(), [(2, 1)], "v2's one pin; v1's two aren't on it");
            assert_eq!(v.posts().len(), 3, "two in the spike thread, one in Every block");
        });
        v.update(cx, |v, cx| v.choose_version("ver_9101", cx));
        v.read_with(cx, |v, _| assert_eq!(v.pin_numbers(), [(0, 1), (1, 2)]));
    }

    #[gpui::test]
    fn stepping_through_the_files(cx: &mut TestAppContext) {
        let v = open(cx);
        v.update(cx, |v, cx| {
            assert!(!v.step(-1, cx), "at the first");
            assert!(v.run("files.next", cx));
            assert_eq!(v.file().unwrap().name, "demo-cut.mp4");
            assert!(v.run("files.next", cx));
            assert!(v.run("files.next", cx));
            assert!(v.run("files.next", cx));
            assert_eq!(v.file().unwrap().name, "render.jpg");
            assert!(!v.run("files.next", cx), "at the last");
            assert!(v.run("files.previous", cx));
            assert_eq!(v.file().unwrap().name, "timings.csv");
        });
    }

    #[gpui::test]
    fn a_note_pinned_on_the_image(cx: &mut TestAppContext) {
        let v = open(cx);
        v.update(cx, |v, cx| {
            let open = v.file().unwrap().open_notes;
            v.toggle_pin_mode(cx);
            v.pin_at(0.25, 0.75, cx);
            assert!(v.add_note("Brighter here", cx));
            let n = v.notes().iter().find(|n| n.text == "Brighter here").unwrap();
            assert_eq!((n.x, n.y), (Some(0.25), Some(0.75)));
            assert_eq!(n.version.as_option().unwrap().id, "ver_9102");
            assert!(n.timecode.as_option().is_none(), "an image's note has no time");
            assert_eq!(v.file().unwrap().open_notes, open + 1);
            assert_eq!(v.pin_numbers().len(), 2);
            assert!(!v.add_note("   ", cx));
            // resolve it
            let ix = v.notes().iter().position(|n| n.text == "Brighter here").unwrap();
            v.toggle_note(ix, cx);
            assert_eq!(v.file().unwrap().open_notes, open);
        });
    }

    #[gpui::test]
    fn a_note_on_the_video_is_timed(cx: &mut TestAppContext) {
        let v = open(cx);
        v.update(cx, |v, cx| {
            v.step(1, cx);
            assert!(v.add_note("Here", cx));
            let n = v.notes().iter().find(|n| n.text == "Here").unwrap();
            assert_eq!(n.timecode.as_option().map(fmt::secs), Some(0.), "the playhead (no player in a test: 0)");
            v.stamp = false;
            assert!(v.add_note("Overall", cx));
            assert!(v.notes().iter().find(|n| n.text == "Overall").unwrap().timecode.as_option().is_none());
        });
    }

    #[gpui::test]
    fn the_macs_folder(cx: &mut TestAppContext) {
        let v = open(cx);
        v.update(cx, |v, cx| {
            v.set_source(Source::Mac, cx);
            assert_eq!(v.items().iter().map(|i| i.name()).collect::<Vec<_>>(), ["renders", "docs", "todo.md"]);
            v.select(0, cx);
            assert_eq!(v.items().len(), 3, "into renders");
            v.select(1, cx);
            assert_eq!(v.file().unwrap().name, "demo-cut.mp4", "a published file opens");
            v.select(2, cx);
            assert!(v.status().contains("isn't on the board"));
            assert!(v.up(cx));
            assert!(!v.up(cx), "at the top");
            v.set_source(Source::Thread, cx);
            assert_eq!(v.items().len(), 5);
        });
    }

    #[gpui::test]
    fn show_in_finder_when_it_isnt_here(cx: &mut TestAppContext) {
        let v = open(cx);
        v.update(cx, |v, cx| {
            assert!(v.run("files.show_in_finder", cx));
            assert_eq!(v.status(), "That file isn't on this Mac", "the fixture's watched folder isn't on this Mac");
        });
    }

    #[test]
    fn its_actions_are_named() {
        assert!(actions().iter().all(|a| a.id.starts_with("files.")));
    }

    struct Host(Entity<FilesView>);
    impl Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size_full().child(self.0.clone())
        }
    }

    #[gpui::test]
    fn esc_in_the_note_keeps_the_note_and_leaves_the_input(cx: &mut TestAppContext) {
        cx.update(|cx| {
            next_theme::install(cx, "night");
            next_ui::text_input::bind_keys(cx);
        });
        let (host, cx) = cx.add_window_view(|_, cx| Host(view(next_board::fixture(), "thr_30002", cx)));
        let v = host.read_with(cx, |h, _| h.0.clone());
        cx.update(|window, cx| window.focus(&v.read(cx).composer.focus_handle(cx)));
        cx.simulate_input("Brighter");
        // while typing, the screen's keys don't fire
        cx.simulate_keystrokes("l");
        v.read_with(cx, |v, _| assert_eq!(v.file().unwrap().id, "file_9001"));
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        v.read_with(cx, |v, cx| {
            assert_eq!(v.composer.read(cx).value(), "Brighterl", "the note is kept");
            assert_eq!(v.notes().len(), 3, "nothing was sent");
            assert_eq!(v.file().unwrap().id, "file_9001");
        });
        cx.update(|window, cx| {
            assert!(!v.read(cx).composer.focus_handle(cx).is_focused(window), "focus left the input");
            assert!(v.read(cx).focus.contains_focused(window, cx), "the screen has the keys");
        });
    }

    /// VEL-147: each screen's Mac view has its own slot (two panels' videos are two players), and it has AppKit's keys
    /// only while it has GPUI's focus (it was clicked): the note or the screen itself taking the focus gives them back,
    /// so nothing typed elsewhere reaches its player. (The view itself, and AppKit's first responder, are the Mac app's:
    /// the stills hook checks them in a real window.)
    #[cfg(target_os = "macos")]
    #[gpui::test]
    fn the_mac_view_has_the_keys_only_with_the_focus(cx: &mut TestAppContext) {
        cx.update(|cx| {
            next_theme::install(cx, "night");
            next_ui::text_input::bind_keys(cx);
        });
        let (host, cx) = cx.add_window_view(|_, cx| Host(view(next_board::fixture(), "thr_30002", cx)));
        let v = host.read_with(cx, |h, _| h.0.clone());
        let other = cx.update(|_, cx| view(next_board::fixture(), "thr_30002", cx));
        let (a, b) = cx.update(|_, cx| (v.read(cx).viewer_id().to_string(), other.read(cx).viewer_id().to_string()));
        assert_ne!(a, b, "two screens, two players");
        assert!(a.starts_with(VIEWER) && b.starts_with(VIEWER));
        // the video (an image has no Mac view)
        v.update(cx, |v, cx| assert!(v.run("files.next", cx)));
        cx.run_until_parked();
        assert_eq!(native::keys_slot(), None, "nothing clicked: GPUI's view has the keys");
        cx.update(|window, cx| window.focus(&v.read(cx).player_focus));
        cx.run_until_parked();
        cx.update(|window, cx| assert!(v.read(cx).player_focused(window)));
        assert_eq!(native::keys_slot().as_deref(), Some(a.as_str()), "clicked: its view has the keys");
        cx.update(|window, cx| window.focus(&v.read(cx).composer.focus_handle(cx)));
        cx.run_until_parked();
        assert_eq!(native::keys_slot(), None, "the note has the focus: typing there never reaches the player");
        cx.update(|window, cx| window.focus(&v.read(cx).player_focus));
        cx.run_until_parked();
        assert_eq!(native::keys_slot().as_deref(), Some(a.as_str()));
        cx.update(|window, cx| window.focus(&v.read(cx).focus));
        cx.run_until_parked();
        assert_eq!(native::keys_slot(), None, "the screen itself has the focus: ← → h l are its own (next, previous file)");
    }

    /// VEL-147: the keyboard gets into the Mac view too (Next is keyboard first): with the screen focused, Return gives
    /// the view the keys and Esc gives them back, and the panel's hints say Space, Return and Esc as they apply. A note
    /// being written keeps its Return; an image, with no view, has none of them.
    #[cfg(target_os = "macos")]
    #[gpui::test]
    fn return_gives_the_mac_view_the_keys_and_esc_takes_them_back(cx: &mut TestAppContext) {
        cx.update(|cx| {
            next_theme::install(cx, "night");
            next_ui::text_input::bind_keys(cx);
        });
        let (host, cx) = cx.add_window_view(|_, cx| Host(view(next_board::fixture(), "thr_30002", cx)));
        let v = host.read_with(cx, |h, _| h.0.clone());
        let id = v.read_with(cx, |v, _| v.viewer_id().to_string());
        let hints = |v: &Entity<FilesView>, cx: &mut gpui::VisualTestContext| cx.update(|window, cx| v.read(cx).hints(window));
        v.update(cx, |v, cx| assert!(v.run("files.next", cx)));
        cx.update(|window, cx| window.focus(&v.read(cx).focus));
        cx.run_until_parked();
        assert_eq!(v.read_with(cx, |v, _| v.file().unwrap().name.clone()), "demo-cut.mp4");
        assert_eq!(hints(&v, cx), [("Space", "play or pause"), ("Return", "player keys")]);
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        cx.update(|window, cx| assert!(v.read(cx).player_focused(window), "Return: the player has the keys"));
        assert_eq!(native::keys_slot().as_deref(), Some(id.as_str()));
        assert_eq!(hints(&v, cx), [("Space", "play or pause"), ("Esc", "back")]);
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        cx.update(|window, cx| {
            assert!(!v.read(cx).player_focused(window));
            assert!(v.read(cx).focus.is_focused(window), "Esc: the screen has them again");
        });
        assert_eq!(native::keys_slot(), None);
        // Space plays or pauses (no player in a test): the keys stay with the screen
        cx.simulate_keystrokes("space");
        cx.run_until_parked();
        cx.update(|window, cx| assert!(v.read(cx).focus.is_focused(window)));
        // writing a note: its Return is its own, and the hints say nothing of the player
        cx.update(|window, cx| window.focus(&v.read(cx).composer.focus_handle(cx)));
        cx.run_until_parked();
        assert!(hints(&v, cx).is_empty());
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        cx.update(|window, cx| assert!(!v.read(cx).player_focused(window)));
        // the player has the keys and the file changes to an image: they come back to the screen
        cx.update(|window, cx| window.focus(&v.read(cx).player_focus));
        cx.run_until_parked();
        v.update(cx, |v, cx| assert!(v.run("files.previous", cx)));
        cx.run_until_parked();
        assert_eq!(v.read_with(cx, |v, _| v.file().unwrap().name.clone()), "render.jpg");
        cx.update(|window, cx| assert!(v.read(cx).focus.is_focused(window), "no view: the screen has the keys"));
        assert_eq!(native::keys_slot(), None);
        assert!(hints(&v, cx).is_empty(), "an image: no view, no keys for one");
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        cx.update(|window, cx| assert!(!v.read(cx).player_focused(window)));
    }

    /// The screen in a window 1000×600 (the page scrolls), drawn, and its view.
    fn shown(cx: &mut TestAppContext) -> (Entity<FilesView>, &mut gpui::VisualTestContext) {
        cx.update(|cx| {
            next_theme::install(cx, "night");
            next_ui::text_input::bind_keys(cx);
        });
        let (host, cx) = cx.add_window_view(|_, cx| Host(view(next_board::fixture(), "thr_30002", cx)));
        cx.simulate_resize(gpui::size(px(1000.), px(600.)));
        cx.run_until_parked();
        let v = host.read_with(cx, |h, _| h.0.clone());
        (v, cx)
    }

    fn rect(v: &Entity<FilesView>, cx: &mut gpui::VisualTestContext, id: u64) -> Option<Bounds<Pixels>> {
        v.read_with(cx, |v, _| v.rects.borrow().get(&id).copied())
    }

    fn scroll(cx: &mut gpui::VisualTestContext, at: Point<Pixels>, dy: f32, phase: TouchPhase, cmd: bool) {
        cx.simulate_event(ScrollWheelEvent {
            position: at,
            delta: ScrollDelta::Pixels(gpui::point(px(0.), px(dy))),
            modifiers: gpui::Modifiers { platform: cmd, ..Default::default() },
            touch_phase: phase,
        });
    }

    /// A file panel (one file alone, file_panels' file_view: alone before it's ever drawn) in a window 600×700, with
    /// render.jpg open and drawn, and its view.
    fn panel(cx: &mut TestAppContext) -> (Entity<FilesView>, &mut gpui::VisualTestContext) {
        cx.update(|cx| {
            next_theme::install(cx, "night");
            next_ui::text_input::bind_keys(cx);
        });
        let (host, cx) = cx.add_window_view(|_, cx| {
            let v = view(next_board::fixture(), "thr_30002", cx);
            v.update(cx, |v, cx| {
                v.file_only(true, cx);
                v.open_file("file_9001", None, cx);
            });
            Host(v)
        });
        cx.simulate_resize(gpui::size(px(600.), px(700.)));
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear());
        cx.run_until_parked();
        let v = host.read_with(cx, |h, _| h.0.clone());
        (v, cx)
    }

    /// A scroll of (`dx`, `dy`): a trackpad's (`precise`, in a gesture's `phase`) or a wheel's clicks (lines).
    fn scroll_by(cx: &mut gpui::VisualTestContext, at: Point<Pixels>, d: (f32, f32), precise: bool, phase: TouchPhase) {
        cx.simulate_event(ScrollWheelEvent {
            position: at,
            delta: if precise {
                ScrollDelta::Pixels(gpui::point(px(d.0), px(d.1)))
            } else {
                ScrollDelta::Lines(gpui::point(d.0, d.1))
            },
            modifiers: gpui::Modifiers::default(),
            touch_phase: phase,
        });
    }

    /// A trackpad's two-finger gesture moving (`dx`, `dy`) once, start to end.
    fn two_fingers(cx: &mut gpui::VisualTestContext, at: Point<Pixels>, d: (f32, f32)) {
        scroll_by(cx, at, (0., 0.), true, TouchPhase::Started);
        scroll_by(cx, at, d, true, TouchPhase::Moved);
        scroll_by(cx, at, (0., 0.), true, TouchPhase::Ended);
    }

    fn same_spot(a: (f32, f32), b: (f32, f32)) -> bool {
        (a.0 - b.0).abs() < 1e-3 && (a.1 - b.1).abs() < 1e-3
    }

    /// The image's spot under a point in the window.
    fn spot_at(v: &Entity<FilesView>, cx: &mut gpui::VisualTestContext, at: Point<Pixels>) -> (f32, f32) {
        v.read_with(cx, |v, _| {
            let (fit, bx, b) = v.image_geometry().expect("an image drawn");
            let p = (f32::from(at.x - b.origin.x), f32::from(at.y - b.origin.y));
            v.zoom.clamped(fit, bx).spot(p, fit, bx).expect("on the image")
        })
    }

    #[gpui::test]
    fn the_app_can_ask_the_next_view_for_its_first_file_zoomed_with_more_open_once(cx: &mut TestAppContext) {
        cx.update(|cx| show_at_launch(true, true, cx));
        let (v, cx) = shown(cx);
        v.read_with(cx, |v, _| {
            assert!(v.file().is_some(), "a file open");
            assert_eq!(v.zoom.scale, 2., "twice fit");
            assert!(v.more_open(), "More open");
        });
        assert!(cx.update(|_, cx| launch_show(cx)).is_none(), "used once");
    }


    #[gpui::test]
    fn a_scroll_over_the_image_zooms_at_the_pointer_and_elsewhere_scrolls_the_page(cx: &mut TestAppContext) {
        let (v, cx) = shown(cx);
        let b = rect(&v, cx, A_VIEWER).expect("the viewer drawn");
        let at = b.origin + gpui::point(b.size.width * 0.7, b.size.height * 0.4);
        let before = spot_at(&v, cx, at);
        // fingers down the trackpad over the image: in, at the pointer, and the page stays
        scroll(cx, at, 0., TouchPhase::Started, false);
        scroll(cx, at, 30., TouchPhase::Moved, false);
        scroll(cx, at, 20., TouchPhase::Moved, false);
        scroll(cx, at, 0., TouchPhase::Ended, false);
        let (scale, page) = v.read_with(cx, |v, _| (v.zoom.scale, v.page.offset().y));
        assert!((scale - zoom::scrolled(50.)).abs() < 1e-4, "{scale}");
        assert_eq!(page, px(0.), "the page didn't scroll");
        let after = spot_at(&v, cx, at);
        assert!((after.0 - before.0).abs() < 1e-3 && (after.1 - before.1).abs() < 1e-3, "{before:?} → {after:?}");
        // its momentum doesn't coast on into more zoom
        scroll(cx, at, 40., TouchPhase::Moved, false);
        assert_eq!(v.read_with(cx, |v, _| v.zoom.scale), scale);
        // back to fit, then a scroll out at fit is the page's: it scrolls down to the notes
        v.update(cx, |v, cx| assert!(v.run("view.actual_size", cx)));
        scroll(cx, at, 0., TouchPhase::Started, false);
        scroll(cx, at, -60., TouchPhase::Moved, false);
        scroll(cx, at, 0., TouchPhase::Ended, false);
        let (scale, page) = v.read_with(cx, |v, _| (v.zoom.scale, v.page.offset().y));
        assert_eq!(scale, 1.);
        assert!(page < px(0.), "the page scrolled: {page:?}");
        // the page scrolled: a scroll in over the image goes on scrolling it; ⌘ zooms all the same
        cx.run_until_parked();
        let b = rect(&v, cx, A_VIEWER).unwrap();
        let at = b.origin + gpui::point(b.size.width * 0.5, b.size.height * 0.8);
        scroll(cx, at, 0., TouchPhase::Started, false);
        scroll(cx, at, 10., TouchPhase::Moved, false);
        scroll(cx, at, 0., TouchPhase::Ended, false);
        assert_eq!(v.read_with(cx, |v, _| v.zoom.scale), 1., "the page's");
        let page = v.read_with(cx, |v, _| v.page.offset().y);
        cx.run_until_parked();
        let b = rect(&v, cx, A_VIEWER).unwrap();
        let at = b.origin + gpui::point(b.size.width * 0.5, b.size.height * 0.8);
        scroll(cx, at, 0., TouchPhase::Started, true);
        scroll(cx, at, 20., TouchPhase::Moved, true);
        assert!(v.read_with(cx, |v, _| v.zoom.scale) > 1., "⌘-scroll zooms");
        assert_eq!(v.read_with(cx, |v, _| v.page.offset().y), page, "and the page stays");
        // a gesture that starts off the image (over its title) stays the page's when it reaches the image
        scroll(cx, at, 0., TouchPhase::Ended, true);
        v.update(cx, |v, cx| v.run("view.actual_size", cx));
        cx.run_until_parked();
        let off = rect(&v, cx, A_TITLE).expect("the title, under the image").center();
        scroll(cx, off, 0., TouchPhase::Started, false);
        scroll(cx, off, 15., TouchPhase::Moved, false);
        let b = rect(&v, cx, A_VIEWER).unwrap();
        scroll(cx, b.center(), 15., TouchPhase::Moved, false);
        assert_eq!(v.read_with(cx, |v, _| v.zoom.scale), 1., "still the page's");
    }

    #[gpui::test]
    fn a_double_click_on_the_image_goes_between_fit_and_twice_fit_at_the_pointer(cx: &mut TestAppContext) {
        let (v, cx) = shown(cx);
        let b = rect(&v, cx, A_VIEWER).unwrap();
        let at = b.origin + gpui::point(b.size.width * 0.5, b.size.height * 0.3);
        let before = spot_at(&v, cx, at);
        let double = |cx: &mut gpui::VisualTestContext| {
            for n in 1..=2 {
                let m = gpui::Modifiers::none();
                cx.simulate_event(MouseDownEvent { button: MouseButton::Left, position: at, modifiers: m, click_count: n, first_mouse: false });
                cx.simulate_event(MouseUpEvent { button: MouseButton::Left, position: at, modifiers: m, click_count: n });
            }
            cx.run_until_parked();
        };
        // at fit: in, to 100% (the fixture's 960 pixels, two a point, are under its fit: twice fit), at the pointer
        double(cx);
        assert_eq!(v.read_with(cx, |v, _| v.zoom.scale), 2.);
        let after = spot_at(&v, cx, at);
        assert!((after.0 - before.0).abs() < 1e-3 && (after.1 - before.1).abs() < 1e-3, "{before:?} → {after:?}");
        // zoomed in: back to fit
        double(cx);
        assert_eq!(v.read_with(cx, |v, _| v.zoom), zoom::ImageZoom::default());
    }

    #[gpui::test]
    fn a_pinch_over_the_image_zooms_at_the_pointer(cx: &mut TestAppContext) {
        let (v, cx) = shown(cx);
        let b = rect(&v, cx, A_VIEWER).unwrap();
        let at = b.origin + gpui::point(b.size.width * 0.3, b.size.height * 0.6);
        let before = spot_at(&v, cx, at);
        assert!(v.update(cx, |v, cx| v.pinched(0.5, at, cx)));
        assert_eq!(v.read_with(cx, |v, _| v.zoom.scale), 1.5);
        let after = spot_at(&v, cx, at);
        assert!((after.0 - before.0).abs() < 1e-3 && (after.1 - before.1).abs() < 1e-3, "{before:?} → {after:?}");
        // and out, never under fit
        assert!(v.update(cx, |v, cx| v.pinched(-0.9, at, cx)));
        assert_eq!(v.read_with(cx, |v, _| v.zoom), zoom::ImageZoom::default());
        // off the image: not its
        let title = rect(&v, cx, A_TITLE).unwrap().center();
        assert!(!v.update(cx, |v, cx| v.pinched(0.5, title, cx)));
        assert_eq!(v.read_with(cx, |v, _| v.zoom.scale), 1.);
    }

    #[gpui::test]
    fn a_drag_pans_the_zoomed_image_and_the_keys_zoom_it(cx: &mut TestAppContext) {
        let (v, cx) = shown(cx);
        let b = rect(&v, cx, A_VIEWER).unwrap();
        // at fit a drag does nothing
        cx.simulate_mouse_down(b.center(), MouseButton::Left, gpui::Modifiers::none());
        cx.simulate_mouse_move(b.center() + gpui::point(px(40.), px(0.)), MouseButton::Left, gpui::Modifiers::none());
        cx.simulate_mouse_up(b.center(), MouseButton::Left, gpui::Modifiers::none());
        assert_eq!(v.read_with(cx, |v, _| v.zoom), zoom::ImageZoom::default());
        // ⌘+ twice: 2.25 times, about the middle
        v.update(cx, |v, cx| {
            assert!(v.run("view.zoom_in", cx));
            assert!(v.run("view.zoom_in", cx));
            assert_eq!(v.zoom.scale, 2.25);
            assert_eq!(v.zoom.offset, (0., 0.));
        });
        cx.run_until_parked();
        // a drag moves it with the pointer, past the image's edge too, until the button's up
        let start = b.center();
        cx.simulate_mouse_down(start, MouseButton::Left, gpui::Modifiers::none());
        cx.simulate_mouse_move(start + gpui::point(px(30.), px(-20.)), MouseButton::Left, gpui::Modifiers::none());
        assert_eq!(v.read_with(cx, |v, _| v.zoom.offset), (30., -20.));
        cx.simulate_mouse_move(start + gpui::point(px(5000.), px(-20.)), MouseButton::Left, gpui::Modifiers::none());
        let (fit, bx) = v.read_with(cx, |v, _| {
            let (fit, bx, _) = v.image_geometry().unwrap();
            (fit, bx)
        });
        let room = (fit.0 * 2.25 - bx.0) / 2.;
        assert_eq!(v.read_with(cx, |v, _| v.zoom.offset.0), room, "never off the box");
        cx.simulate_mouse_up(start, MouseButton::Left, gpui::Modifiers::none());
        cx.simulate_mouse_move(start, None, gpui::Modifiers::none());
        assert_eq!(v.read_with(cx, |v, _| v.zoom.offset.0), room, "the drag ended with the button");
        // ⌘− by half again, ⌘0 back to fit
        v.update(cx, |v, cx| {
            assert!(v.run("view.zoom_out", cx));
            assert_eq!(v.zoom.scale, 1.5);
            assert!(v.run("view.actual_size", cx));
            assert_eq!(v.zoom, zoom::ImageZoom::default());
            // another version starts at fit
            v.run("view.zoom_in", cx);
            v.choose_version("ver_9101", cx);
            assert_eq!(v.zoom, zoom::ImageZoom::default());
            // with no image open the keys are the app's
            v.step(1, cx);
            assert!(!v.run("view.zoom_in", cx), "a video: the app zooms");
            v.step(1, cx);
            assert_eq!(v.file().unwrap().name, "plan.pdf");
            assert!(!v.run("view.zoom_in", cx), "a PDF with no Mac view to zoom (a test has none): the app's");
        });
    }

    /// VEL-165: in a file panel (no page round its image) a wheel or a pinch over the image zooms it at the pointer,
    /// zoomed in two fingers pan it and ⌘ zooms, and at fit two fingers do nothing at all: no zoom, no other file.
    #[gpui::test]
    fn in_a_panel_a_wheel_or_a_pinch_zooms_at_the_pointer_and_two_fingers_pan(cx: &mut TestAppContext) {
        let (v, cx) = panel(cx);
        assert_eq!(rect(&v, cx, A_PAGE), None, "a panel has no page");
        let b = rect(&v, cx, A_VIEWER).expect("the viewer drawn");
        let at = b.origin + gpui::point(b.size.width * 0.3, b.size.height * 0.5);
        // a wheel's click in, at the pointer (the first scroll: a wheel's after a gesture's end would be its own turn
        // only after a pause, zoom::PAUSE)
        let before = spot_at(&v, cx, at);
        scroll_by(cx, at, (0., 1.), false, TouchPhase::Moved);
        assert!((v.read_with(cx, |v, _| v.zoom.scale) - zoom::scrolled(12.)).abs() < 1e-4, "a wheel's click zooms in");
        assert!(same_spot(spot_at(&v, cx, at), before), "at the pointer");
        // a pinch, at the pointer
        assert!(v.update(cx, |v, cx| v.pinched(0.5, at, cx)), "a pinch over a panel's image is its");
        assert!((v.read_with(cx, |v, _| v.zoom.scale) - zoom::scrolled(12.) * 1.5).abs() < 1e-4);
        assert!(same_spot(spot_at(&v, cx, at), before), "still at the pointer");
        // back at fit, two fingers any way: nothing at all
        v.update(cx, |v, cx| assert!(v.run("view.actual_size", cx)));
        cx.run_until_parked();
        two_fingers(cx, at, (0., 30.));
        two_fingers(cx, at, (0., -30.));
        two_fingers(cx, at, (-40., 0.));
        cx.run_until_parked();
        v.read_with(cx, |v, _| {
            assert_eq!(v.zoom, zoom::ImageZoom::default(), "at fit two fingers do nothing");
            assert_eq!(v.file().map(|f| f.id.as_str()), Some("file_9001"), "and go to no other file");
        });
        // four times fit, about the middle: two fingers pan, down and sideways, and don't zoom
        v.update(cx, |v, cx| v.set_zoom(zoom::ImageZoom { scale: 4., offset: (0., 0.) }, cx));
        cx.run_until_parked();
        two_fingers(cx, at, (0., 25.));
        assert_eq!(v.read_with(cx, |v, _| v.zoom), zoom::ImageZoom { scale: 4., offset: (0., 25.) }, "two fingers pan");
        two_fingers(cx, at, (-30., 0.));
        assert_eq!(v.read_with(cx, |v, _| v.zoom), zoom::ImageZoom { scale: 4., offset: (-30., 25.) }, "sideways too");
        // ⌘ with two fingers zooms, at the pointer
        let before = spot_at(&v, cx, at);
        scroll(cx, at, 0., TouchPhase::Started, true);
        scroll(cx, at, 20., TouchPhase::Moved, true);
        scroll(cx, at, 0., TouchPhase::Ended, true);
        assert!(v.read_with(cx, |v, _| v.zoom.scale) > 4., "⌘ zooms");
        assert!(same_spot(spot_at(&v, cx, at), before), "at the pointer");
    }

    /// VEL-165: in a file panel the zoom keys and the − Fit + buttons zoom its image, a drag pans it once zoomed in, and
    /// so do the arrows (⌥ further), the keyboard's drag; at fit → is the next file, as ever. (At four times fit the
    /// fixture's 960×540 picture has room every way for these moves: nothing here is clamped.)
    #[gpui::test]
    fn in_a_panel_a_drag_or_the_arrows_pan_the_zoomed_image(cx: &mut TestAppContext) {
        let (v, cx) = panel(cx);
        cx.update(|window, cx| window.focus(&v.read(cx).focus));
        v.update(cx, |v, cx| {
            assert!(v.run("view.zoom_in", cx), "⌘+ is the image's");
            assert_eq!(v.zoom.scale, 1.5);
            assert!(v.run("view.actual_size", cx));
            assert_eq!(v.zoom, zoom::ImageZoom::default(), "⌘0: fit");
            v.set_zoom(zoom::ImageZoom { scale: 4., offset: (0., 0.) }, cx);
        });
        cx.run_until_parked();
        let b = rect(&v, cx, A_VIEWER).unwrap();
        // a drag
        let start = b.center();
        cx.simulate_mouse_down(start, MouseButton::Left, gpui::Modifiers::none());
        cx.simulate_mouse_move(start + gpui::point(px(30.), px(-20.)), MouseButton::Left, gpui::Modifiers::none());
        cx.simulate_mouse_up(start + gpui::point(px(30.), px(-20.)), MouseButton::Left, gpui::Modifiers::none());
        assert_eq!(v.read_with(cx, |v, _| v.zoom.offset), (30., -20.), "a drag pans");
        // the arrows: a tenth of the box a press, ⌥ half
        let bx = v.read_with(cx, |v, _| v.image_geometry().map(|(_, bx, _)| bx)).expect("an image");
        cx.update(|window, cx| window.focus(&v.read(cx).focus));
        cx.simulate_keystrokes("right");
        let o = v.read_with(cx, |v, _| v.zoom.offset);
        assert!((o.0 - (30. - bx.0 * 0.1)).abs() < 1e-3 && (o.1 + 20.).abs() < 1e-3, "→ looks right: {o:?}");
        cx.simulate_keystrokes("alt-left");
        let o2 = v.read_with(cx, |v, _| v.zoom.offset);
        assert!((o2.0 - (o.0 + bx.0 * 0.5)).abs() < 1e-3 && (o2.1 - o.1).abs() < 1e-3, "⌥← half the box: {o2:?}");
        assert_eq!(v.read_with(cx, |v, _| v.file().map(|f| f.id.clone())).as_deref(), Some("file_9001"), "the same file");
        // back to fit: → is the next file
        v.update(cx, |v, cx| assert!(v.run("view.actual_size", cx)));
        cx.simulate_keystrokes("right");
        cx.run_until_parked();
        assert_ne!(v.read_with(cx, |v, _| v.file().map(|f| f.id.clone())).as_deref(), Some("file_9001"), "at fit → is the next file");
    }

    /// VEL-165: a pinch where this view didn't last see the pointer isn't its, as a file panel hidden behind another
    /// sees no moves; where it did, or before any move, it is.
    #[gpui::test]
    fn a_pinch_away_from_the_pointer_this_view_last_saw_is_not_its(cx: &mut TestAppContext) {
        let (v, cx) = panel(cx);
        let b = rect(&v, cx, A_VIEWER).unwrap();
        let at = b.origin + gpui::point(b.size.width * 0.4, b.size.height * 0.5);
        // the pointer last seen in the panel's corner (a tab the panel was hidden from): a pinch on the image isn't its
        cx.simulate_mouse_move(b.origin + gpui::point(px(4.), px(4.)), None, gpui::Modifiers::none());
        assert!(!v.update(cx, |v, cx| v.pinched(0.5, at, cx)), "not where this view saw the pointer");
        assert_eq!(v.read_with(cx, |v, _| v.zoom), zoom::ImageZoom::default());
        // the pointer on the image: it is
        cx.simulate_mouse_move(at, None, gpui::Modifiers::none());
        assert!(v.update(cx, |v, cx| v.pinched(0.5, at, cx)));
        assert_eq!(v.read_with(cx, |v, _| v.zoom.scale), 1.5);
    }

    /// The view's events, as it emits them.
    fn events(v: &Entity<FilesView>, cx: &mut gpui::VisualTestContext) -> Rc<std::cell::RefCell<Vec<FilesEvent>>> {
        let got = Rc::new(std::cell::RefCell::new(vec![]));
        let keep = got.clone();
        cx.update(|_, cx| cx.subscribe(v, move |_, e: &FilesEvent, _| keep.borrow_mut().push(e.clone())).detach());
        got
    }

    /// VEL-166: in a file panel, a right-click on the image, `.` (the post menu's key, a ringed file's menu in a thread)
    /// and VoiceOver's Show Menu on the viewer each ask the app for the file's menu, for the version shown; on the Files
    /// screen they don't (its More menu is its own).
    #[gpui::test]
    fn in_a_panel_a_right_click_dot_or_show_menu_asks_for_the_files_menu(cx: &mut TestAppContext) {
        let (v, cx) = panel(cx);
        let got = events(&v, cx);
        let b = rect(&v, cx, A_VIEWER).unwrap();
        let version = v.read_with(cx, |v, _| v.shown_version().map(|x| x.id.clone()));
        let menu = |at: Point<Pixels>| FilesEvent::Menu { file: "file_9001".into(), version: version.clone(), at };
        // a right-click on the image: at the pointer
        let at = b.origin + gpui::point(b.size.width * 0.6, b.size.height * 0.5);
        cx.simulate_mouse_down(at, MouseButton::Right, gpui::Modifiers::none());
        cx.simulate_mouse_up(at, MouseButton::Right, gpui::Modifiers::none());
        cx.run_until_parked();
        assert_eq!(*got.borrow(), [menu(at)], "a right-click");
        // `.` with the panel focused: at the viewer's middle
        cx.update(|window, cx| window.focus(&v.read(cx).focus));
        cx.simulate_keystrokes(".");
        cx.run_until_parked();
        assert_eq!(got.borrow().last(), Some(&menu(b.center())), "the post menu's key");
        // VoiceOver's Show Menu on the viewer, which says it has one
        let viewer = v.read_with(cx, |v, cx| v.fragment(cx).nodes.into_iter().find(|(n, _)| *n == NodeId(A_VIEWER)).map(|(_, n)| n));
        assert!(viewer.expect("the viewer's node").supports_action(A11yAction::ShowContextMenu));
        let show = accesskit::ActionRequest {
            action: A11yAction::ShowContextMenu,
            target_tree: accesskit::TreeId::ROOT,
            target_node: NodeId(A_VIEWER),
            data: None,
        };
        assert!(v.update(cx, |v, cx| v.act(&show, cx)));
        assert_eq!(got.borrow().len(), 3, "Show Menu");
        // the Files screen: none of them
        v.update(cx, |v, cx| v.file_only(false, cx));
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear());
        let b = rect(&v, cx, A_VIEWER).unwrap();
        cx.simulate_mouse_down(b.center(), MouseButton::Right, gpui::Modifiers::none());
        cx.simulate_mouse_up(b.center(), MouseButton::Right, gpui::Modifiers::none());
        assert!(!v.update(cx, |v, cx| v.ask_menu(None, cx)));
        cx.run_until_parked();
        assert_eq!(got.borrow().len(), 3, "the Files screen asks for none");
    }

    #[gpui::test]
    fn compare_shows_when_swifts_would_and_its_divider_drags_and_clamps(cx: &mut TestAppContext) {
        let (v, cx) = shown(cx);
        let target = |v: &Entity<FilesView>, cx: &mut gpui::VisualTestContext| {
            v.read_with(cx, |v, _| v.compare_target().map(|t| t.number))
        };
        assert_eq!(target(&v, cx), Some(1), "v2 compares with v1");
        assert!(rect(&v, cx, A_COMPARE).is_some(), "its button is drawn");
        v.update(cx, |v, cx| v.choose_version("ver_9101", cx));
        cx.run_until_parked();
        assert_eq!(target(&v, cx), Some(2), "v1 with the newer, v2");
        // one version (the video), or a kind that doesn't compare (the PDF, the CSV): no button
        for _ in 0..3 {
            v.update(cx, |v, cx| {
                v.step(1, cx);
            });
            cx.run_until_parked();
            assert_eq!(target(&v, cx), None);
            assert!(rect(&v, cx, A_COMPARE).is_none());
        }
        // back on the image (v2, as its post attached): the button opens the comparison
        v.update(cx, |v, cx| {
            v.select(0, cx);
        });
        cx.run_until_parked();
        let button = rect(&v, cx, A_COMPARE).unwrap();
        cx.simulate_click(button.center(), gpui::Modifiers::none());
        cx.run_until_parked();
        let c = v.read_with(cx, |v, _| v.comparing().cloned()).expect("comparing");
        assert_eq!((c.after_label.as_str(), c.before_label.as_str(), c.split), ("v2", "v1", 0.5));
        assert_eq!((c.after.name.as_str(), c.before.name.as_str()), ("render-v2.jpg", "render-v1.jpg"));
        for id in [A_PICTURES, A_DIVIDER, A_AFTER, A_HINT, A_BEFORE, A_DONE] {
            assert!(rect(&v, cx, id).is_some(), "{id} drawn");
        }
        assert!(rect(&v, cx, A_VIEWER).is_none(), "in place of the page");
        // a press puts the divider there, a drag moves it, clamped to the pictures, until the button's up
        let pics = rect(&v, cx, A_PICTURES).unwrap();
        let at = |x: f32| gpui::point(pics.origin.x + pics.size.width * x, pics.center().y);
        let split = |v: &Entity<FilesView>, cx: &mut gpui::VisualTestContext| {
            v.read_with(cx, |v, _| v.comparing().unwrap().split)
        };
        cx.simulate_mouse_down(at(0.25), MouseButton::Left, gpui::Modifiers::none());
        assert!((split(&v, cx) - 0.25).abs() < 1e-4);
        cx.simulate_mouse_move(at(0.8), MouseButton::Left, gpui::Modifiers::none());
        assert!((split(&v, cx) - 0.8).abs() < 1e-4);
        cx.simulate_mouse_move(at(1.5), MouseButton::Left, gpui::Modifiers::none());
        assert_eq!(split(&v, cx), 1., "clamped at the right");
        cx.simulate_mouse_move(gpui::point(px(-500.), pics.center().y), MouseButton::Left, gpui::Modifiers::none());
        assert_eq!(split(&v, cx), 0., "and at the left");
        cx.simulate_mouse_up(at(0.), MouseButton::Left, gpui::Modifiers::none());
        cx.simulate_mouse_move(at(0.6), None, gpui::Modifiers::none());
        assert_eq!(split(&v, cx), 0., "the drag ended with the button");
        // the divider is drawn where it is
        cx.run_until_parked();
        let d = rect(&v, cx, A_DIVIDER).unwrap();
        assert_eq!(d.center().x, pics.origin.x, "at the left edge");
        // a scroll over it doesn't zoom the image beneath
        scroll(cx, pics.center(), 30., TouchPhase::Started, false);
        scroll(cx, pics.center(), 30., TouchPhase::Moved, false);
        assert_eq!(v.read_with(cx, |v, _| v.zoom), zoom::ImageZoom::default());
        // Esc (or ↩, or Done) goes back to the page
        cx.update(|window, cx| window.focus(&v.read(cx).focus));
        cx.simulate_keystrokes("escape");
        assert!(v.read_with(cx, |v, _| v.comparing().is_none()));
        cx.run_until_parked();
        assert!(rect(&v, cx, A_VIEWER).is_some(), "the page again");
        v.update(cx, |v, cx| assert!(v.compare(cx)));
        cx.run_until_parked();
        let done = rect(&v, cx, A_DONE).unwrap();
        cx.simulate_click(done.center(), gpui::Modifiers::none());
        assert!(v.read_with(cx, |v, _| v.comparing().is_none()), "Done");
    }

    #[gpui::test]
    fn the_trees_focus_is_the_input_that_has_it(cx: &mut TestAppContext) {
        cx.update(|cx| {
            next_theme::install(cx, "night");
            next_ui::text_input::bind_keys(cx);
        });
        let (host, cx) = cx.add_window_view(|_, cx| Host(view(next_board::fixture(), "thr_30002", cx)));
        let v = host.read_with(cx, |h, _| h.0.clone());
        cx.update(|window, cx| {
            next_ui::a11y::attach_untethered(window, cx, "test");
            next_ui::a11y::add_screen(cx, &v);
            window.focus(&v.read(cx).composer.focus_handle(cx));
            window.draw(cx).clear();
            assert_eq!(next_ui::a11y::focused(cx, window), NodeId(A_COMPOSER));
            window.focus(&v.read(cx).focus);
            window.draw(cx).clear();
            assert_eq!(next_ui::a11y::focused(cx, window), NodeId(A_ROW), "the selected row");
        });
    }

    /// The screen on thr_30002's files in a window 1000×600, drawn, with the fixture as itself (its writes and refusals).
    use next_board::Board;

    fn on_fixture(cx: &mut TestAppContext) -> (Entity<FilesView>, std::rc::Rc<std::cell::RefCell<next_board::FixtureBoard>>, &mut gpui::VisualTestContext) {
        cx.update(|cx| {
            next_theme::install(cx, "night");
            next_ui::text_input::bind_keys(cx);
        });
        let fixture = std::rc::Rc::new(std::cell::RefCell::new(next_board::FixtureBoard::new()));
        let board: SharedBoard = fixture.clone();
        let (host, cx) = cx.add_window_view(|_, cx| Host(view(board, "thr_30002", cx)));
        cx.simulate_resize(gpui::size(px(1000.), px(600.)));
        cx.run_until_parked();
        let v = host.read_with(cx, |h, _| h.0.clone());
        cx.update(|window, cx| window.focus(&v.read(cx).focus));
        cx.run_until_parked();
        (v, fixture, cx)
    }

    fn file_ids(v: &Entity<FilesView>, cx: &mut gpui::VisualTestContext) -> Vec<String> {
        v.read_with(cx, |v, _| {
            v.items()
                .iter()
                .filter_map(|i| match i {
                    Item::Posted { summary, .. } => Some(summary.id.clone()),
                    _ => None,
                })
                .collect()
        })
    }

    fn node(v: &Entity<FilesView>, cx: &mut gpui::VisualTestContext, id: u64) -> Option<Node> {
        v.read_with(cx, |v, cx| v.fragment(cx).nodes.into_iter().find(|(n, _)| *n == NodeId(id)).map(|(_, n)| n))
    }

    #[gpui::test]
    fn delete_asks_first_and_then_the_file_goes_and_the_next_opens(cx: &mut TestAppContext) {
        let (v, board, cx) = on_fixture(cx);
        assert_eq!(file_ids(&v, cx), ["file_9001", "file_9002", "file_9003", "file_9004", "file_9001"]);
        // Esc: nothing sent
        assert!(v.update(cx, |v, cx| v.run("files.delete", cx)));
        cx.run_until_parked();
        assert_eq!(v.read_with(cx, |v, _| v.asking_delete().map(str::to_string)), Some("render.jpg".into()));
        let ask = node(&v, cx, A_ASK).expect("the question's node");
        assert_eq!((ask.role(), ask.label()), (Role::Dialog, Some(share::DELETE_ASK)));
        assert!(ask.description().unwrap().ends_with(share::DELETE_WHY), "{:?}", ask.description());
        assert_eq!(node(&v, cx, A_ASK_YES).and_then(|n| n.label().map(str::to_string)).as_deref(), Some(share::DELETE_YES));
        cx.simulate_keystrokes("l"); // the screen's keys wait while it's up
        assert_eq!(v.read_with(cx, |v, _| v.file().unwrap().id.clone()), "file_9001");
        cx.simulate_keystrokes("escape");
        assert!(v.read_with(cx, |v, _| v.asking_delete().is_none()));
        assert!(board.borrow().acts().is_empty(), "Cancel sends nothing");
        // ↩: Delete All Versions
        v.update(cx, |v, cx| v.run("files.delete", cx));
        cx.run_until_parked();
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        assert_eq!(board.borrow().acts(), ["DeleteFile file_9001"]);
        assert_eq!(file_ids(&v, cx), ["file_9002", "file_9003", "file_9004"], "gone from the list at once");
        v.read_with(cx, |v, _| {
            assert!(v.asking_delete().is_none());
            assert_eq!(v.file().unwrap().id, "file_9002", "the next open in its place");
            assert_eq!(v.status(), "Deleted render.jpg from the board");
        });
        // the page's button asks too
        let delete = rect(&v, cx, A_DELETE).expect("Delete… on the page");
        cx.simulate_click(delete.center(), gpui::Modifiers::none());
        assert_eq!(v.read_with(cx, |v, _| v.asking_delete().map(str::to_string)), Some("demo-cut.mp4".into()));
    }

    #[gpui::test]
    fn a_deletion_core_turns_down_comes_back_saying_why(cx: &mut TestAppContext) {
        let (v, board, cx) = on_fixture(cx);
        board.borrow_mut().refuse_writes(Some("only its uploader or an admin can delete it"));
        v.update(cx, |v, cx| {
            v.ask_delete(cx);
            v.confirm_delete(cx);
        });
        assert!(!file_ids(&v, cx).contains(&"file_9001".to_string()), "gone at once");
        // the app's poll: core's refusal, handed to the screen
        let lines = board.borrow_mut().take_refused();
        assert_eq!(lines, ["Couldn't delete it: only its uploader or an admin can delete it"]);
        v.update(cx, |v, cx| v.refused(lines[0].clone(), cx));
        assert_eq!(file_ids(&v, cx), ["file_9001", "file_9002", "file_9003", "file_9004", "file_9001"], "back");
        assert_eq!(v.read_with(cx, |v, _| v.status().to_string()), lines[0]);
    }

    #[gpui::test]
    fn the_share_sheet_by_keys_posts_the_words_and_the_file_in_the_thread_picked(cx: &mut TestAppContext) {
        let (v, board, cx) = on_fixture(cx);
        let threads = board.borrow().threads("ch_2");
        let channel = next_board::title(&board.borrow().channels().into_iter().find(|c| c.id == "ch_2").unwrap());
        assert!(v.update(cx, |v, cx| v.run("files.share", cx)));
        cx.run_until_parked();
        v.read_with(cx, |v, _| {
            let s = v.sharing().expect("the sheet");
            assert_eq!((s.channel_id(), s.pick, s.version.as_deref()), (Some("ch_2"), 0, Some("ver_9102")), "your channel, a new thread, the version shown");
        });
        cx.update(|window, cx| assert!(v.read(cx).words.focus_handle(cx).is_focused(window), "the words have the keys"));
        assert_eq!(node(&v, cx, A_SHEET).and_then(|n| n.label().map(str::to_string)).as_deref(), Some("Share render.jpg"));
        assert_eq!(node(&v, cx, A_SHEET_TITLE).and_then(|n| n.value().map(str::to_string)).as_deref(), Some("render.jpg"), "a new thread's title, the file's name");
        cx.simulate_input("Look at the halo");
        // ↓ ↓ ↑: the channel's first thread; its title field goes
        cx.simulate_keystrokes("down down up");
        assert_eq!(v.read_with(cx, |v, _| v.sharing().unwrap().pick), 1);
        assert!(node(&v, cx, A_SHEET_TITLE).is_none());
        assert_eq!(node(&v, cx, A_SHEET_THREAD0).map(|n| n.is_selected()), Some(Some(true)));
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        let to = &threads[0];
        assert_eq!(board.borrow().acts(), [format!("CreatePost {} file_9001", to.id)]);
        let posted = board.borrow().posts(&to.id).last().cloned().unwrap();
        assert!(next_board::post_text(&posted).starts_with("Look at the halo"), "{}", next_board::post_text(&posted));
        v.read_with(cx, |v, _| {
            assert!(v.sharing().is_none(), "the sheet goes");
            assert_eq!(v.status(), format!("Shared to {} in #{channel}", to.title));
        });
    }

    /// VEL-153: a new thread's Title is a form field: ↓ ↑ move its caret, and the Title keeps the keys, its words and the
    /// thread picked (New thread), so the next letter goes in it; ⇥ back to the words, ↓ there picks a thread as before.
    #[gpui::test]
    fn the_share_sheets_title_keeps_its_arrows_and_its_words(cx: &mut TestAppContext) {
        let (v, _board, cx) = on_fixture(cx);
        v.update(cx, |v, cx| v.open_share(cx));
        cx.run_until_parked();
        cx.simulate_keystrokes("tab");
        cx.run_until_parked();
        let title = |v: &Entity<FilesView>, cx: &mut gpui::VisualTestContext| {
            cx.update(|window, cx| {
                let t = v.read(cx).title.read(cx);
                (v.read(cx).title.focus_handle(cx).is_focused(window), t.value().to_string(), t.cursor())
            })
        };
        assert!(title(&v, cx).0, "⇥: the title");
        v.update(cx, |v, cx| v.title.update(cx, |t, cx| t.select(0..0, cx)));
        cx.simulate_keystrokes("down");
        assert_eq!(title(&v, cx), (true, "render.jpg".to_string(), 10), "↓: the caret to the end, the title keeping the keys");
        assert_eq!(v.read_with(cx, |v, _| v.sharing().unwrap().pick), 0, "still New thread");
        assert!(node(&v, cx, A_SHEET_TITLE).is_some(), "its title still there");
        cx.simulate_input("s");
        assert_eq!(title(&v, cx), (true, "render.jpgs".to_string(), 11), "the next letter goes in the title");
        cx.simulate_keystrokes("up");
        assert_eq!(title(&v, cx), (true, "render.jpgs".to_string(), 0), "↑: the caret to the start");
        assert_eq!(v.read_with(cx, |v, _| v.sharing().unwrap().pick), 0);
        // ⇥: back to the words, where ↓ picks the channel's first thread
        cx.simulate_keystrokes("tab");
        cx.run_until_parked();
        cx.update(|window, cx| assert!(v.read(cx).words.focus_handle(cx).is_focused(window), "⇥: the words"));
        cx.simulate_keystrokes("down");
        assert_eq!(v.read_with(cx, |v, _| v.sharing().unwrap().pick), 1, "↓ in the words: a thread");
        cx.update(|window, cx| assert!(v.read(cx).words.focus_handle(cx).is_focused(window), "the words keep the keys"));
    }

    #[gpui::test]
    fn the_share_sheets_new_thread_needs_a_title_and_esc_sends_nothing(cx: &mut TestAppContext) {
        let (v, board, cx) = on_fixture(cx);
        v.update(cx, |v, cx| v.open_share(cx));
        cx.run_until_parked();
        // Esc in the words: the sheet goes, nothing sent
        cx.simulate_keystrokes("escape");
        assert!(v.read_with(cx, |v, _| v.sharing().is_none()));
        assert!(board.borrow().acts().is_empty());
        // ⇥ to the title, emptied: Post says what's missing
        v.update(cx, |v, cx| v.open_share(cx));
        cx.run_until_parked();
        cx.simulate_keystrokes("tab");
        cx.run_until_parked();
        cx.update(|window, cx| assert!(v.read(cx).title.focus_handle(cx).is_focused(window), "⇥: the title"));
        v.update(cx, |v, cx| v.title.update(cx, |t, cx| t.set_text("", cx)));
        cx.simulate_keystrokes("enter");
        assert_eq!(v.read_with(cx, |v, _| v.sheet_problem.clone()).as_deref(), Some("Give the new thread a title"));
        assert!(board.borrow().acts().is_empty());
        cx.simulate_input("Renders");
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        assert_eq!(board.borrow().acts(), ["CreateThread ch_2 file_9001"]);
        assert_eq!(board.borrow().threads("ch_2")[0].title, "Renders", "first in its channel");
        // ⌥↓: another channel, its own threads
        v.update(cx, |v, cx| v.open_share(cx));
        cx.run_until_parked();
        let before = v.read_with(cx, |v, _| v.sharing().unwrap().channel);
        cx.simulate_keystrokes("alt-down");
        assert_eq!(v.read_with(cx, |v, _| v.sharing().unwrap().channel), before + 1);
    }

    // ---- More (more.rs)

    /// A file of a test's own: a Resolve timeline (named in Resolve when `name`), or one at `path`, on the fixture.
    fn own_file(board: &std::rc::Rc<std::cell::RefCell<next_board::FixtureBoard>>, id: &str, kind: &str, path: &str, version: serde_json::Value) {
        let mut f = serde_json::json!({"id": id, "name": path.rsplit('/').next().unwrap(), "path": path, "versionCount": 1,
            "versions": [version]});
        f[kind] = serde_json::json!({});
        board.borrow_mut().add_file(serde_json::from_value(f).expect("a file the API's types read"));
    }

    fn clipboard(cx: &mut gpui::VisualTestContext) -> Option<String> {
        cx.read_from_clipboard().and_then(|c| c.text())
    }

    fn rows(v: &Entity<FilesView>, cx: &mut gpui::VisualTestContext) -> Vec<String> {
        v.read_with(cx, |v, _| v.more_items().into_iter().map(|(_, l)| l).collect())
    }

    /// A click on a node, as VoiceOver's press.
    fn press(v: &Entity<FilesView>, cx: &mut gpui::VisualTestContext, id: u64) -> bool {
        let req = accesskit::ActionRequest {
            action: A11yAction::Click,
            target_tree: accesskit::TreeId::ROOT,
            target_node: NodeId(id),
            data: None,
        };
        let done = v.update(cx, |v, cx| v.act(&req, cx));
        cx.run_until_parked();
        done
    }

    #[gpui::test]
    fn more_opens_its_menu_and_copy_link_puts_the_files_link_at_the_version_shown_on_the_clipboard(cx: &mut TestAppContext) {
        let (v, _board, cx) = on_fixture(cx);
        assert!(node(&v, cx, A_MORE_MENU).is_none(), "closed at first");
        let more = rect(&v, cx, A_MORE).expect("More on the page");
        cx.simulate_click(more.center(), gpui::Modifiers::none());
        cx.run_until_parked();
        assert!(v.read_with(cx, |v, _| v.more_open()));
        let menu = node(&v, cx, A_MORE_MENU).expect("its menu");
        assert_eq!(menu.role(), Role::Menu);
        assert_eq!(node(&v, cx, A_MORE).and_then(|n| n.is_expanded()), Some(true));
        assert_eq!(rows(&v, cx), ["Save As…", "Open in Browser", "Copy Link", "Copy Path", "Republish from the Mac"], "an image the Mac published");
        let copy = node(&v, cx, A_COPY_LINK).expect("Copy Link's row");
        assert_eq!((copy.role(), copy.label()), (Role::MenuItem, Some("Copy Link")));
        assert!(menu.children().contains(&NodeId(A_COPY_LINK)));
        // its row, clicked: the link at the version shown, and the menu closes
        let row = rect(&v, cx, A_COPY_LINK).expect("the row on screen");
        cx.simulate_click(row.center(), gpui::Modifiers::none());
        cx.run_until_parked();
        assert_eq!(clipboard(cx).as_deref(), Some("pointman://asset/9001?v=9102"));
        v.read_with(cx, |v, _| {
            assert_eq!(v.status(), "Link copied: paste it in a post");
            assert!(!v.more_open(), "the menu closes");
        });
        assert!(node(&v, cx, A_MORE_MENU).is_none() && node(&v, cx, A_COPY_LINK).is_none());
        // the action (Jump To, a menu) at another version: that one's
        v.update(cx, |v, cx| v.choose_version("ver_9101", cx));
        assert!(v.update(cx, |v, cx| v.run("files.copy_link", cx)));
        assert_eq!(clipboard(cx).as_deref(), Some("pointman://asset/9001?v=9101"));
        // Esc closes the menu, nothing done
        assert!(press(&v, cx, A_MORE));
        cx.simulate_keystrokes("escape");
        assert!(!v.read_with(cx, |v, _| v.more_open()));
        assert_eq!(v.read_with(cx, |v, _| v.file().unwrap().id.clone()), "file_9001", "Esc only closed it");
    }

    #[gpui::test]
    fn copy_link_at_the_playhead_on_a_video_past_half_a_second(cx: &mut TestAppContext) {
        let (v, _board, cx) = on_fixture(cx);
        // an image: no moment, whatever the player says
        v.update(cx, |v, cx| v.set_playhead(Some(12.), cx));
        assert!(!rows(&v, cx).iter().any(|r| r.starts_with("Copy Link at")));
        assert!(!v.update(cx, |v, cx| v.run("files.copy_link_at", cx)));
        v.update(cx, |v, cx| {
            v.run("files.next", cx);
            assert_eq!(v.file().unwrap().name, "demo-cut.mp4");
            v.set_playhead(Some(0.4), cx);
        });
        assert!(!rows(&v, cx).iter().any(|r| r.starts_with("Copy Link at")), "at its start: none");
        v.update(cx, |v, cx| v.set_playhead(Some(83.44), cx));
        assert_eq!(rows(&v, cx)[3], "Copy Link at 1:23.4", "after Copy Link");
        assert!(press(&v, cx, A_MORE));
        assert_eq!(node(&v, cx, A_COPY_LINK_AT).and_then(|n| n.label().map(str::to_string)).as_deref(), Some("Copy Link at 1:23.4"));
        assert!(press(&v, cx, A_COPY_LINK_AT));
        assert_eq!(clipboard(cx).as_deref(), Some("pointman://asset/9002?v=9201&t=83.4"));
        assert_eq!(v.read_with(cx, |v, _| v.status().to_string()), "Link at 1:23.4 copied");
    }

    #[gpui::test]
    fn copy_path_copies_where_the_file_came_from(cx: &mut TestAppContext) {
        let (v, board, cx) = on_fixture(cx);
        assert!(press(&v, cx, A_MORE));
        assert!(press(&v, cx, A_COPY_PATH));
        assert_eq!(clipboard(cx).as_deref(), Some("renders/render.jpg"));
        assert_eq!(v.read_with(cx, |v, _| v.status().to_string()), "Path copied");
        assert!(board.borrow().acts().is_empty(), "nothing asked of core");
        // a row only works while its menu's open, as a menu's
        assert!(!press(&v, cx, A_COPY_PATH));
    }

    #[gpui::test]
    fn save_as_asks_where_named_for_the_file_then_copies_its_bytes_there(cx: &mut TestAppContext) {
        let (v, _board, cx) = on_fixture(cx);
        let dir = std::env::temp_dir().join(format!("next-files-save-as-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let to = dir.join("halo.jpg");
        std::fs::write(&to, b"what was there").unwrap();
        let asked: Rc<std::cell::RefCell<Vec<String>>> = Rc::default();
        let (a, t) = (asked.clone(), to.clone());
        v.update(cx, |v, _| v.answer_save_panel(move |name| {
            a.borrow_mut().push(name.to_string());
            Some(t.clone())
        }));
        assert!(press(&v, cx, A_MORE));
        let media = v.read_with(cx, |v, _| v.media(main(v.shown_version().unwrap()).unwrap()).unwrap());
        let req = accesskit::ActionRequest { action: A11yAction::Click, target_tree: accesskit::TreeId::ROOT, target_node: NodeId(A_SAVE_AS), data: None };
        assert!(v.update(cx, |v, cx| v.act(&req, cx)));
        assert_eq!(asked.borrow().as_slice(), ["render-v2.jpg"], "the panel named for the version's file");
        assert_eq!(v.read_with(cx, |v, _| v.status().to_string()), "Downloading…", "before the copy's done");
        cx.run_until_parked();
        assert_eq!(v.read_with(cx, |v, _| v.status().to_string()), "Saved halo.jpg");
        assert_eq!(std::fs::read(&to).unwrap(), std::fs::read(&media).unwrap(), "its bytes, in place of what was there");
        // cancelled: nothing
        v.update(cx, |v, cx| {
            v.answer_save_panel(|_| None);
            v.say("", cx);
            assert!(v.run("files.save_as", cx));
            assert_eq!(v.status(), "");
        });
        // no answer of a test's: GPUI's save panel (the test platform's, so none opens), answered there
        v.update(cx, |v, _| v.save_answer = None);
        let other = dir.join("cut.jpg");
        assert!(v.update(cx, |v, cx| v.run("files.save_as", cx)));
        assert!(cx.did_prompt_for_new_path(), "the save panel asked");
        let o = other.clone();
        cx.simulate_new_path_selection(move |_| Some(o));
        cx.run_until_parked();
        assert_eq!(v.read_with(cx, |v, _| v.status().to_string()), "Saved cut.jpg");
        assert_eq!(std::fs::read(&other).unwrap(), std::fs::read(&media).unwrap());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[gpui::test]
    fn save_as_isnt_held_behind_the_lists_fetches(cx: &mut TestAppContext) {
        let (v, board, cx) = on_fixture(cx);
        let dir = std::env::temp_dir().join(format!("next-files-save-now-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let to = dir.join("halo.jpg");
        let _ = std::fs::remove_file(&to);
        let t = to.clone();
        v.update(cx, |v, _| v.answer_save_panel(move |_| Some(t.clone())));
        // the list's thumbnails have every fetch there may be at once: its file, asked as they ask, waits for one
        let r = v.read_with(cx, |v, _| main(v.shown_version().unwrap()).unwrap().clone());
        board.borrow_mut().media_held.insert(r.sha256.clone());
        assert_eq!(board.borrow().media(&r), None);
        // Save As asks as a person waiting: it's saved
        assert!(v.update(cx, |v, cx| v.run("files.save_as", cx)));
        cx.run_until_parked();
        assert_eq!(v.read_with(cx, |v, _| v.status().to_string()), "Saved halo.jpg");
        assert_eq!(std::fs::read(&to).unwrap(), std::fs::read(board.borrow().media_now(&r).unwrap()).unwrap());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[gpui::test]
    fn save_as_says_at_once_why_the_bytes_didnt_come(cx: &mut TestAppContext) {
        let (v, board, cx) = on_fixture(cx);
        let dir = std::env::temp_dir().join(format!("next-files-save-problem-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let to = dir.join("halo.jpg");
        let _ = std::fs::remove_file(&to);
        let t = to.clone();
        v.update(cx, |v, _| v.answer_save_panel(move |_| Some(t.clone())));
        // the board's fetch of this version's file failed: a live board's words for a 404
        let sha = v.read_with(cx, |v, _| main(v.shown_version().unwrap()).unwrap().sha256.clone());
        board.borrow_mut().media_problems.insert(sha, "download failed".into());
        assert!(v.update(cx, |v, cx| v.run("files.save_as", cx)));
        assert_eq!(v.read_with(cx, |v, _| v.status().to_string()), "Couldn't save it: download failed", "at once, not after a minute");
        cx.run_until_parked();
        assert!(!to.exists(), "nothing saved");
        assert!(v.read_with(cx, |v, _| v.saving.is_none()), "no longer waiting");
        // fetched after all: the next Save As saves
        board.borrow_mut().media_problems.clear();
        v.update(cx, |v, cx| v.say("", cx));
        assert!(v.update(cx, |v, cx| v.run("files.save_as", cx)));
        cx.run_until_parked();
        assert_eq!(v.read_with(cx, |v, _| v.status().to_string()), "Saved halo.jpg");
        assert!(to.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[gpui::test]
    fn save_as_waits_while_a_big_files_bytes_keep_coming_and_gives_up_a_minute_after_they_stop(cx: &mut TestAppContext) {
        use std::time::Duration;
        let (v, board, cx) = on_fixture(cx);
        let dir = std::env::temp_dir().join(format!("next-files-save-big-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let to = dir.join("big.jpg");
        let _ = std::fs::remove_file(&to);
        let t = to.clone();
        v.update(cx, |v, _| v.answer_save_panel(move |_| Some(t.clone())));
        let status = |cx: &mut gpui::VisualTestContext| v.read_with(cx, |v, _| v.status().to_string());
        let waiting = |cx: &mut gpui::VisualTestContext| v.read_with(cx, |v, _| v.saving.is_some());
        let sha = v.read_with(cx, |v, _| main(v.shown_version().unwrap()).unwrap().sha256.clone());
        // a big file on its way to this Mac: a megabyte here so far
        board.borrow_mut().media_coming.insert(sha.clone(), 1 << 20);
        assert!(v.update(cx, |v, cx| v.run("files.save_as", cx)));
        let began = Instant::now();
        assert_eq!(status(cx), "Downloading…");
        // a megabyte every 50 s: past a minute in all, and four, it still waits
        let mut at = began;
        for mb in 2..=6u64 {
            at += Duration::from_secs(50);
            board.borrow_mut().media_coming.insert(sha.clone(), mb << 20);
            v.update(cx, |v, cx| v.finish_save_at(at, cx));
            assert_eq!(status(cx), "Downloading…", "{} s in, its bytes still coming", (at - began).as_secs());
            assert!(waiting(cx));
        }
        assert!(at - began > SAVE_WAIT * 4);
        // they stop: it waits on, short of a minute since the last
        v.update(cx, |v, cx| v.finish_save_at(at + SAVE_WAIT - Duration::from_secs(1), cx));
        assert_eq!(status(cx), "Downloading…");
        assert!(waiting(cx));
        // a minute without a byte: it says so, and stops waiting
        v.update(cx, |v, cx| v.finish_save_at(at + SAVE_WAIT, cx));
        assert_eq!(status(cx), "Couldn't save it: its bytes didn't come to this Mac");
        assert!(!waiting(cx));
        cx.run_until_parked();
        assert!(!to.exists(), "nothing saved");
        // again, and this time the last of them come, more than a minute in: saved
        board.borrow_mut().media_coming.insert(sha.clone(), 0);
        v.update(cx, |v, cx| v.say("", cx));
        assert!(v.update(cx, |v, cx| v.run("files.save_as", cx)));
        let began = Instant::now();
        v.update(cx, |v, cx| v.finish_save_at(began + SAVE_WAIT - Duration::from_secs(1), cx));
        assert!(waiting(cx), "none yet, short of a minute");
        board.borrow_mut().media_coming.insert(sha.clone(), 5 << 20);
        v.update(cx, |v, cx| v.finish_save_at(began + SAVE_WAIT + Duration::from_secs(40), cx));
        assert_eq!(status(cx), "Downloading…", "a minute and more in all, moving");
        board.borrow_mut().media_coming.remove(&sha);
        v.update(cx, |v, cx| v.finish_save_at(began + SAVE_WAIT * 2, cx));
        cx.run_until_parked();
        assert_eq!(status(cx), "Saved big.jpg");
        assert!(to.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The fixture, its files given only once `ready`, as a live board's come after they're asked, its version moving
    /// on then.
    struct Later {
        fixture: next_board::FixtureBoard,
        ready: bool,
        version: u64,
    }

    impl next_board::Board for Later {
        fn me(&self) -> String { self.fixture.me() }
        fn counts(&self) -> next_board::Counts { self.fixture.counts() }
        fn projects(&self) -> Vec<next_board::Project> { self.fixture.projects() }
        fn channels(&self) -> Vec<next_board::Channel> { self.fixture.channels() }
        fn groups(&self) -> Vec<next_board::Group> { self.fixture.groups() }
        fn threads(&self, c: &str) -> Vec<next_board::Thread> { self.fixture.threads(c) }
        fn inbox(&self) -> Vec<next_board::Thread> { self.fixture.inbox() }
        fn needs_you(&self) -> Vec<next_board::Thread> { self.fixture.needs_you() }
        fn tasks(&self, p: &str) -> Vec<next_board::Task> { self.fixture.tasks(p) }
        fn panes(&self) -> Vec<next_board::Pane> { self.fixture.panes() }
        fn posts(&self, t: &str) -> Vec<next_board::Post> { self.fixture.posts(t) }
        fn reply(&mut self, t: &str, text: &str) -> Option<next_board::Post> { self.fixture.reply(t, text) }
        fn read(&mut self, t: &str) { self.fixture.read(t) }
        fn version(&self) -> u64 { self.version }
        fn thread_files(&self, t: &str) -> next_board::ListThreadFilesResponse {
            if self.ready { self.fixture.thread_files(t) } else { Default::default() }
        }
        fn file(&self, id: &str) -> Option<next_board::File> { self.ready.then(|| self.fixture.file(id)).flatten() }
        fn notes(&self, f: &str) -> Vec<next_board::Note> { if self.ready { self.fixture.notes(f) } else { vec![] } }
        fn file_posts(&self, f: &str) -> Vec<next_board::FilePost> { if self.ready { self.fixture.file_posts(f) } else { vec![] } }
        fn media(&self, r: &Rendition) -> Option<PathBuf> { self.fixture.media(r) }
    }

    fn on_later(cx: &mut TestAppContext) -> (Entity<FilesView>, std::rc::Rc<std::cell::RefCell<Later>>, &mut gpui::VisualTestContext) {
        cx.update(|cx| {
            next_theme::install(cx, "night");
            next_ui::text_input::bind_keys(cx);
        });
        let later = std::rc::Rc::new(std::cell::RefCell::new(Later { fixture: next_board::FixtureBoard::new(), ready: false, version: 1 }));
        let board: SharedBoard = later.clone();
        let (host, cx) = cx.add_window_view(|_, cx| Host(view(board, "thr_30002", cx)));
        cx.simulate_resize(gpui::size(px(1000.), px(600.)));
        cx.run_until_parked();
        let v = host.read_with(cx, |h, _| h.0.clone());
        (v, later, cx)
    }

    /// VEL-121: a link's file that hasn't come says so, with Retry beside it; Retry waits again ("Opening…"), and the file
    /// opens once the board has it. A file that's here has no Retry.
    #[gpui::test]
    fn a_file_asked_for_that_hasnt_come_says_so_with_retry_and_opens_once_it_comes(cx: &mut TestAppContext) {
        let (v, later, cx) = on_later(cx);
        v.update(cx, |v, cx| v.open_file_at("file_9002", Some("ver_9201".into()), Some(83.4), cx));
        cx.run_until_parked();
        assert_eq!(v.read_with(cx, |v, _| v.status().to_string()), OPENING);
        assert!(!press(&v, cx, A_RETRY), "no Retry while it's on its way");
        v.update(cx, |v, cx| {
            v.opening.as_mut().unwrap().2 -= OPEN_WAIT;
            v.follow_board(cx);
        });
        cx.run_until_parked();
        assert_eq!(v.read_with(cx, |v, _| v.status().to_string()), "This file isn't on the board any more");
        // it stays said, Retry with it, past the 4 s a toast stands
        v.update(cx, |v, cx| {
            v.age_status(Instant::now(), cx);
            v.age_status(Instant::now() + std::time::Duration::from_secs(10), cx);
        });
        assert_eq!(v.read_with(cx, |v, _| v.status().to_string()), "This file isn't on the board any more", "not aged away");
        let retry = node(&v, cx, A_RETRY).and_then(|n| n.label().map(str::to_string));
        assert_eq!(retry.as_deref(), Some("Retry"), "Retry beside the words, a node of its own");
        assert!(press(&v, cx, A_RETRY));
        assert_eq!(v.read_with(cx, |v, _| v.status().to_string()), OPENING, "waiting again");
        later.borrow_mut().ready = true;
        later.borrow_mut().version += 1;
        v.update(cx, |v, cx| v.follow_board(cx));
        cx.run_until_parked();
        assert_eq!(v.read_with(cx, |v, _| v.file().map(|f| f.id.clone())), Some("file_9002".into()), "opened once it came");
        assert_eq!(v.read_with(cx, |v, _| (v.status().to_string(), v.open_lost())), (String::new(), false));
        assert!(!press(&v, cx, A_RETRY));
    }

    #[gpui::test]
    fn a_boards_files_that_come_later_show_when_they_come_and_save_as_reaches_them(cx: &mut TestAppContext) {
        let (v, later, cx) = on_later(cx);
        assert!(v.read_with(cx, |v, _| v.items().is_empty() && v.file().is_none()), "nothing yet");
        // the board moves on without them: still nothing, nothing opened
        later.borrow_mut().version += 1;
        v.update(cx, |v, cx| v.follow_board(cx));
        assert!(v.read_with(cx, |v, _| v.items().is_empty() && v.file().is_none()));
        // they come: the list, its first open, as when the screen opens on a board that has them
        later.borrow_mut().ready = true;
        later.borrow_mut().version += 1;
        v.update(cx, |v, cx| v.follow_board(cx));
        cx.run_until_parked();
        let first = file_ids(&v, cx);
        assert!(!first.is_empty());
        assert_eq!(v.read_with(cx, |v, _| (v.selected, v.file().map(|f| f.id.clone()))), (Some(0), Some(first[0].clone())));
        assert!(!v.read_with(cx, |v, _| v.notes().is_empty()), "with its notes");
        // Save As… reaches it now
        let dir = std::env::temp_dir().join(format!("next-files-later-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let to = dir.join("saved");
        let t = to.clone();
        v.update(cx, |v, _| v.answer_save_panel(move |_| Some(t.clone())));
        assert!(v.update(cx, |v, cx| v.run("files.save_as", cx)));
        cx.run_until_parked();
        assert!(v.read_with(cx, |v, _| v.status().starts_with("Saved")), "{}", v.read_with(cx, |v, _| v.status().to_string()));
        assert!(to.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[gpui::test]
    fn a_file_asked_for_opens_when_it_comes_and_the_open_one_follows_the_board(cx: &mut TestAppContext) {
        let (v, later, cx) = on_later(cx);
        // a link to a file the board hasn't read yet
        v.update(cx, |v, cx| v.open_file("file_9001", None, cx));
        assert_eq!(v.read_with(cx, |v, _| v.status().to_string()), "Opening…", "not \"isn't on the board\" while it comes");
        assert!(v.read_with(cx, |v, _| v.file().is_none()));
        later.borrow_mut().ready = true;
        later.borrow_mut().version += 1;
        v.update(cx, |v, cx| v.follow_board(cx));
        assert_eq!(v.read_with(cx, |v, _| v.file().map(|f| f.id.clone())), Some("file_9001".into()), "opened once it came");
        assert_eq!(v.read_with(cx, |v, _| v.status().to_string()), "");
        // a note added elsewhere: the open file's notes as the board has them, the page where it was
        let notes = v.read_with(cx, |v, _| v.notes().len());
        let req = next_board::CreateNoteRequest { text: "from the phone".into(), file: next_board::pb::FileRef { id: "file_9001".into(), ..Default::default() }.into(), ..Default::default() };
        later.borrow_mut().fixture.add_note(req);
        v.update(cx, |v, _| v.page.set_offset(gpui::point(px(0.), px(-40.))));
        later.borrow_mut().version += 1;
        v.update(cx, |v, cx| v.follow_board(cx));
        assert_eq!(v.read_with(cx, |v, _| v.notes().len()), notes + 1);
        assert_eq!(v.read_with(cx, |v, _| v.page.offset().y), px(-40.), "the page stays where it is");
        // one the board never gives: after a moment, it isn't there
        v.update(cx, |v, cx| v.open_file("file_none", None, cx));
        assert_eq!(v.read_with(cx, |v, _| v.status().to_string()), "Opening…");
        v.update(cx, |v, cx| {
            v.opening.as_mut().unwrap().2 -= OPEN_WAIT;
            v.follow_board(cx);
        });
        assert_eq!(v.read_with(cx, |v, _| v.status().to_string()), "This file isn't on the board any more");
    }

    #[gpui::test]
    fn open_in_browser_opens_the_versions_page_else_its_file_on_the_boards_address(cx: &mut TestAppContext) {
        let (v, board, cx) = on_fixture(cx);
        let url = v.read_with(cx, |v, _| main(v.shown_version().unwrap()).unwrap().url.clone());
        assert!(url.starts_with("/media/"), "core's path: {url}");
        assert!(press(&v, cx, A_MORE));
        assert!(press(&v, cx, A_OPEN_IN_BROWSER));
        assert_eq!(cx.opened_url(), Some(format!("https://pointman.ai{url}")));
        // a page: its page, not its file
        own_file(&board, "file_9600", "page", "site/index.html", serde_json::json!({"id": "ver_9601", "number": 1,
            "pageUrl": "/pages/9601/index.html",
            "renditions": [{"role": "page", "name": "index.html", "url": "/media/abc/index.html", "sha256": "abc"}]}));
        v.update(cx, |v, cx| v.open_file("file_9600", None, cx));
        assert!(v.update(cx, |v, cx| v.run("files.open_in_browser", cx)));
        assert_eq!(cx.opened_url().as_deref(), Some("https://pointman.ai/pages/9601/index.html"));
    }

    #[gpui::test]
    fn republish_asks_the_mac_and_says_when_it_will_see_it(cx: &mut TestAppContext) {
        let (v, board, cx) = on_fixture(cx);
        assert!(press(&v, cx, A_MORE));
        assert!(node(&v, cx, A_RENDER).is_none(), "not a timeline");
        assert!(press(&v, cx, A_REPUBLISH));
        assert_eq!(board.borrow().acts(), [r#"CreateJob publish {"path":"renders/render.jpg"}"#]);
        assert_eq!(v.read_with(cx, |v, _| v.status().to_string()), "Asked the Mac to republish (when it's back online)");
        v.update(cx, |v, cx| {
            v.set_mac_online(true);
            assert!(v.run("files.republish", cx));
            assert_eq!(v.status(), "Asked the Mac to republish");
        });
        // core turns it down: the app's poll hands its line here
        board.borrow_mut().refuse_writes(Some("no machine can publish"));
        v.update(cx, |v, cx| v.run("files.republish", cx));
        let lines = board.borrow_mut().take_refused();
        assert_eq!(lines, ["Couldn't ask the Mac: no machine can publish"]);
        v.update(cx, |v, cx| v.refused(lines[0].clone(), cx));
        assert_eq!(v.read_with(cx, |v, _| v.status().to_string()), lines[0]);
        // one the board made: no Republish, and its action says why
        own_file(&board, "file_9700", "image", "board/upload.png", serde_json::json!({"id": "ver_9701", "number": 1,
            "renditions": [{"role": "image", "name": "upload.png", "url": "/media/u/upload.png", "sha256": "u"}]}));
        v.update(cx, |v, cx| v.open_file("file_9700", None, cx));
        assert!(!rows(&v, cx).iter().any(|r| r == "Republish from the Mac"));
        assert!(!v.update(cx, |v, cx| v.run("files.republish", cx)));
        assert_eq!(v.read_with(cx, |v, _| v.status().to_string()), "upload.png isn't one the Mac publishes again");
        assert_eq!(board.borrow().acts().len(), 3, "nothing more asked");
    }

    #[gpui::test]
    fn render_a_fresh_preview_on_a_resolve_timeline(cx: &mut TestAppContext) {
        let (v, board, cx) = on_fixture(cx);
        own_file(&board, "file_9800", "timeline", "resolve/Edit 3.mov", serde_json::json!({"id": "ver_9801", "number": 1,
            "timeline": {"name": "Edit 3", "fps": 25},
            "renditions": [{"role": "video", "name": "Edit 3.mov", "url": "/media/e3/Edit 3.mov", "sha256": "e3"}]}));
        v.update(cx, |v, cx| {
            v.open_file("file_9800", None, cx);
            v.set_mac_online(true);
        });
        assert_eq!(rows(&v, cx), ["Save As…", "Open in Browser", "Copy Link", "Copy Path", "Render a Fresh Preview"]);
        assert!(press(&v, cx, A_MORE));
        assert!(press(&v, cx, A_RENDER));
        assert_eq!(board.borrow().acts(), [r#"CreateJob resolve_render {"timeline":"Edit 3"}"#]);
        assert_eq!(v.read_with(cx, |v, _| v.status().to_string()), "Render queued on the Mac");
        // a timeline without Resolve's details, from Resolve: neither (as the Mac's menu)
        own_file(&board, "file_9900", "timeline", "resolve/Old.mov", serde_json::json!({"id": "ver_9901", "number": 1,
            "renditions": [{"role": "video", "name": "Old.mov", "url": "/media/o/Old.mov", "sha256": "o"}]}));
        v.update(cx, |v, cx| v.open_file("file_9900", None, cx));
        assert_eq!(rows(&v, cx), ["Save As…", "Open in Browser", "Copy Link", "Copy Path"]);
        assert!(!v.update(cx, |v, cx| v.run("files.render", cx)));
        assert_eq!(v.read_with(cx, |v, _| v.status().to_string()), "Only a Resolve timeline renders a fresh preview");
        assert_eq!(board.borrow().acts().len(), 1);
    }

    #[test]
    fn the_app_forwards_the_pages_actions_and_jump_to_has_each() {
        let ids: Vec<String> = actions().into_iter().map(|a| a.id.to_string()).collect();
        for m in More::ALL {
            assert!(page_action(m.action()), "{}", m.action());
            assert!(ids.iter().any(|i| i == m.action()), "{} in Jump To", m.action());
        }
        assert!(page_action("files.share") && page_action("files.delete"));
        assert!(!page_action("files.next") && !page_action("files.mac_folder"), "those are the screen's keys");
    }

    /// `n` images of a test's own (made in a temp dir, each its own colour), on a post in a thread of their own, the
    /// screen on them in a window 1000×600, drawn; with the log of the bytes it asked the board for (each rendition's
    /// sha256 and the size asked: None for the original), each row's picture's sha256, and the dir (to remove).
    fn images<'a>(
        cx: &'a mut TestAppContext,
        n: usize,
        name: &str,
    ) -> (Entity<FilesView>, &'a mut gpui::VisualTestContext, next_board::files::AskedLog, Vec<String>, PathBuf) {
        let dir = std::env::temp_dir().join(format!("next-files-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let paths: Vec<PathBuf> = (0..n)
            .map(|i| {
                let path = dir.join(format!("image-{i:03}.png"));
                let colour = image::Rgba([(i * 37 % 256) as u8, (i * 11 % 256) as u8, 255 - (i % 256) as u8, 255]);
                image::RgbaImage::from_pixel(160, 120, colour).save(&path).unwrap();
                path
            })
            .collect();
        let mut log = None;
        let board = next_board::fixture_with(|b| {
            b.post_images("thr_thumbs", &paths);
            log = Some(b.log_media());
        });
        cx.update(|cx| {
            next_theme::install(cx, "night");
            next_ui::text_input::bind_keys(cx);
        });
        // the window at its size from its first frame: every row ever drawn is one on screen
        let bounds = Bounds::new(gpui::point(px(0.), px(0.)), gpui::size(px(1000.), px(600.)));
        let options = gpui::WindowOptions { window_bounds: Some(gpui::WindowBounds::Windowed(bounds)), ..Default::default() };
        let window = cx
            .update(|cx| cx.open_window(options, |_, cx| cx.new(|cx| Host(view(board, "thr_thumbs", cx)))))
            .unwrap();
        let host = window.root(cx).unwrap();
        let cx = gpui::VisualTestContext::from_window(window.into(), cx).into_mut();
        cx.run_until_parked();
        let v = host.read_with(cx, |h, _| h.0.clone());
        cx.update(|window, cx| window.focus(&v.read(cx).focus));
        let shas = v.read_with(cx, |v, _| v.items().iter().map(|i| thumb_of(i).expect("an image").1.sha256).collect());
        (v, cx, log.unwrap(), shas, dir)
    }

    /// The rows drawn last frame.
    fn rows_drawn(v: &Entity<FilesView>, cx: &mut gpui::VisualTestContext) -> Vec<usize> {
        v.read_with(cx, |v, _| {
            let rects = v.rects.borrow();
            (0..v.items.len()).filter(|i| rects.contains_key(&(A_ROW + *i as u64))).collect()
        })
    }

    #[gpui::test]
    fn only_the_rows_on_screen_ask_for_bytes_and_the_thumbnails_kept_stay_bounded(cx: &mut TestAppContext) {
        let (v, cx, log, shas, dir) = images(cx, 200, "thumbs");
        assert_eq!(shas.len(), 200);
        let list = rect(&v, cx, A_LIST).expect("the list drawn");
        let mut seen: HashSet<usize> = HashSet::new();
        let mut most = (0, 0);
        for step in 0.. {
            assert!(step < 100, "the list scrolls to its end");
            cx.run_until_parked();
            let rows = rows_drawn(&v, cx);
            assert!(!rows.is_empty() && rows.len() < 20, "only the rows on screen are built: {rows:?}");
            seen.extend(&rows);
            // the board's asked only for the bytes of rows that have been on screen
            let shown: HashSet<&String> = seen.iter().map(|i| &shas[*i]).collect();
            let asked = log.lock().unwrap().clone();
            let unshown: Vec<usize> =
                asked.iter().filter(|(s, _)| !shown.contains(s)).filter_map(|(s, _)| shas.iter().position(|x| x == s)).collect();
            assert!(unshown.is_empty(), "step {step}: bytes asked of rows never shown: {unshown:?}");
            // small: a thumbnail's bytes at 160 pixels (the server's smallest copy), never the original; the original's
            // asked only for the file open in the viewer, the first
            let whole: Vec<usize> =
                asked.iter().filter(|(_, px)| px.is_none()).filter_map(|(s, _)| shas.iter().position(|x| x == s)).collect();
            assert!(whole.iter().all(|i| *i == 0), "step {step}: originals asked for rows' thumbnails: {whole:?}");
            let sizes: HashSet<Option<u32>> = asked.iter().map(|(_, px)| *px).filter(Option::is_some).collect();
            assert_eq!(sizes, HashSet::from([Some(160)]), "step {step}: thumbnails' bytes asked at 160 pixels");
            v.read_with(cx, |v, _| {
                for &i in &rows {
                    let (key, _) = thumb_of(&v.items[i]).unwrap();
                    let t = v.thumbs.get(&key).unwrap_or_else(|| panic!("row {i} shown has its thumbnail"));
                    let size = t.size(0);
                    assert_eq!((size.width.0, size.height.0), (80, 64), "twice the badge, no more");
                }
                assert!(v.thumbs.len() <= thumbs::KEEP, "kept: {} of {}", v.thumbs.len(), v.thumbs.made());
                assert!(v.thumbs.bytes() <= thumbs::KEEP_BYTES, "decoded: {} bytes", v.thumbs.bytes());
                most = (most.0.max(v.thumbs.len()), most.1.max(v.thumbs.bytes()));
            });
            if rows.contains(&199) {
                break;
            }
            scroll(cx, list.center(), -250., TouchPhase::Moved, false);
        }
        assert_eq!(seen.len(), 200, "every row was shown on the way");
        let asked = log.lock().unwrap().clone();
        let (made, kept, bytes) = v.read_with(cx, |v, _| (v.thumbs.made(), v.thumbs.len(), v.thumbs.bytes()));
        assert_eq!(made, 200, "each made once: those still on screen are kept from frame to frame");
        assert_eq!((kept, bytes), (thumbs::KEEP, thumbs::KEEP_BYTES), "200 made, the least recently used let go");
        assert_eq!(most, (thumbs::KEEP, thumbs::KEEP_BYTES));
        // each row's bytes asked once, small (the open file's viewer asks for its own original, the first row's, as it
        // draws)
        for (i, sha) in shas.iter().enumerate() {
            assert_eq!(asked.iter().filter(|(s, px)| s == sha && px.is_some()).count(), 1, "row {i}'s thumbnail's bytes asked once");
        }
        assert!(asked.iter().any(|(s, px)| *s == shas[0] && px.is_none()), "the viewer's original, through media");
        // back to the top: the first rows were let go, and are made again from bytes asked again
        v.update(cx, |v, cx| v.select(0, cx));
        cx.run_until_parked();
        assert!(rows_drawn(&v, cx).contains(&0));
        let (made, kept) = v.read_with(cx, |v, _| (v.thumbs.made(), v.thumbs.len()));
        assert!(made > 200 && kept == thumbs::KEEP, "made {made}, kept {kept}");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[gpui::test]
    fn stepping_through_a_long_list_keeps_the_selected_row_on_screen(cx: &mut TestAppContext) {
        let (v, cx, _, _, dir) = images(cx, 60, "steps");
        assert!(!rows_drawn(&v, cx).contains(&40), "row 40 is below the window");
        for _ in 0..40 {
            cx.simulate_keystrokes("l");
        }
        cx.run_until_parked();
        let rows = rows_drawn(&v, cx);
        assert_eq!(v.read_with(cx, |v, _| v.selected), Some(40));
        assert_eq!(rows.last(), Some(&40), "l past the bottom: the row comes in at the bottom: {rows:?}");
        let list = rect(&v, cx, A_LIST).unwrap();
        let row = rect(&v, cx, A_ROW + 40).unwrap();
        assert!(row.bottom() <= list.bottom() + px(0.5), "all of it: {row:?} in {list:?}");
        for _ in 0..30 {
            cx.simulate_keystrokes("h");
        }
        cx.run_until_parked();
        let rows = rows_drawn(&v, cx);
        assert_eq!(v.read_with(cx, |v, _| v.selected), Some(10));
        assert_eq!(rows.first(), Some(&10), "h past the top: it comes in at the top: {rows:?}");
        // a click on a row drawn opens it, and scrolls nothing
        let at = rect(&v, cx, A_ROW + 12).unwrap().center();
        cx.simulate_click(at, gpui::Modifiers::none());
        assert_eq!(v.read_with(cx, |v, _| v.selected), Some(12));
        assert_eq!(rows_drawn(&v, cx).first(), Some(&10));
        std::fs::remove_dir_all(&dir).ok();
    }

    /// The list's node and its rows' (id and node), in the list's order, as the tree has them.
    fn list_rows(v: &Entity<FilesView>, cx: &mut gpui::VisualTestContext) -> (Node, Vec<(u64, Node)>) {
        v.read_with(cx, |v, cx| {
            let f = v.fragment(cx);
            let find = |id: NodeId| f.nodes.iter().find(|(n, _)| *n == id).map(|(_, n)| n.clone());
            let list = find(NodeId(A_LIST)).expect("the list");
            let rows = list.children().iter().map(|c| (c.0, find(*c).expect("each child is in the tree"))).collect();
            (list, rows)
        })
    }

    /// An action from outside (VoiceOver, agent-desktop) on a node, and the frame after it.
    fn ax(v: &Entity<FilesView>, cx: &mut gpui::VisualTestContext, id: u64, action: A11yAction) -> bool {
        let req = accesskit::ActionRequest { action, target_tree: accesskit::TreeId::ROOT, target_node: NodeId(id), data: None };
        let done = v.update(cx, |v, cx| v.act(&req, cx));
        cx.run_until_parked();
        done
    }

    /// The rows wholly inside the list.
    fn rows_whole(v: &Entity<FilesView>, cx: &mut gpui::VisualTestContext) -> Vec<usize> {
        let list = rect(v, cx, A_LIST).expect("the list drawn");
        rows_drawn(v, cx)
            .into_iter()
            .filter(|i| rect(v, cx, A_ROW + *i as u64).is_some_and(|r| r.top() >= list.top() - px(0.5) && r.bottom() <= list.bottom() + px(0.5)))
            .collect()
    }

    #[gpui::test]
    fn voiceover_has_every_row_and_one_not_drawn_scrolls_in(cx: &mut TestAppContext) {
        let (v, cx, _, _, dir) = images(cx, 200, "voiceover");
        let drawn = rows_drawn(&v, cx);
        assert!(!drawn.is_empty() && drawn.len() < 20, "{drawn:?}");
        let last = *drawn.last().unwrap();
        // every row, each with its place in the 200
        let (list, rows) = list_rows(&v, cx);
        assert_eq!((list.role(), list.label()), (Role::List, Some("Files in the thread (200)")));
        assert_eq!(rows.len(), 200, "the rows not drawn too");
        for (i, (id, n)) in rows.iter().enumerate() {
            assert_eq!(*id, A_ROW + i as u64);
            assert_eq!(n.role(), Role::ListItem);
            assert!(n.label().is_some_and(|l| l.starts_with(&format!("image-{i:03}.png: "))), "{:?}", n.label());
            assert_eq!((n.position_in_set(), n.size_of_set()), (Some(i + 1), Some(200)), "row {i}");
            for a in [A11yAction::ScrollIntoView, A11yAction::Click, A11yAction::Focus] {
                assert!(n.supports_action(a), "row {i}: {a:?}");
            }
            assert_eq!(n.is_selected(), Some(i == 0), "the first is open");
        }
        // one not drawn is where the list would draw it: under the last drawn as it is under the one before, as tall
        let at = |i: usize| rows[i].1.bounds().unwrap_or_else(|| panic!("row {i} has bounds"));
        let (a, b, c) = (at(last - 1), at(last), at(last + 1));
        let pitch = b.y0 - a.y0;
        assert!(pitch >= b.height(), "{a:?} then {b:?}");
        assert!((c.y0 - b.y0 - pitch).abs() < 0.5 && (c.height() - b.height()).abs() < 0.5, "{b:?} then {c:?}");
        assert!((at(199).y0 - (b.y0 + (199 - last) as f64 * pitch)).abs() < 0.5);
        let list_box = rect(&v, cx, A_LIST).unwrap();
        assert!(at(199).y0 > f64::from(f32::from(list_box.bottom())), "below the list");
        let label_199 = rows[199].1.label().map(String::from);

        // ScrollIntoView on the last: the list scrolls to it, and what's open stays open
        assert!(ax(&v, cx, A_ROW + 199, A11yAction::ScrollIntoView));
        assert_eq!(rows_whole(&v, cx).last(), Some(&199), "row 199 on screen, all of it");
        assert_eq!(v.read_with(cx, |v, _| v.selected), Some(0));
        // the same node, at the same id, now with where it's drawn
        let (_, rows) = list_rows(&v, cx);
        assert_eq!(rows.len(), 200);
        assert_eq!((rows[199].0, rows[199].1.label().map(String::from)), (A_ROW + 199, label_199));
        assert_eq!(rows[199].1.bounds(), rect(&v, cx, A_ROW + 199).map(arect));

        // Focus on one not drawn (above now): it's selected, and comes in at the top; the first stays open
        assert!(!rows_drawn(&v, cx).contains(&5));
        assert!(ax(&v, cx, A_ROW + 5, A11yAction::Focus));
        assert_eq!(v.read_with(cx, |v, _| (v.selection(), v.selected)), (Some(5), Some(0)));
        assert_eq!(rows_whole(&v, cx).first(), Some(&5));
        assert_eq!(cx.update(|window, cx| v.read(cx).focus(window, cx)), Some(NodeId(A_ROW + 5)), "the tree's focus");
        // Click on one not drawn (below): open, in at the bottom
        assert!(!rows_drawn(&v, cx).contains(&150));
        assert!(ax(&v, cx, A_ROW + 150, A11yAction::Click));
        assert_eq!(v.read_with(cx, |v, _| (v.selection(), v.selected)), (Some(150), Some(150)));
        assert_eq!(rows_whole(&v, cx).last(), Some(&150));
        // past the end of the list: nothing
        assert!(!ax(&v, cx, A_ROW + 200, A11yAction::ScrollIntoView));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[gpui::test]
    fn l_and_right_past_the_last_row_on_screen_scroll_the_list(cx: &mut TestAppContext) {
        let (v, cx, _, _, dir) = images(cx, 200, "past-last");
        let whole = rows_whole(&v, cx);
        let last = *whole.last().unwrap();
        assert_eq!(whole.first(), Some(&0));
        // to the last row wholly on screen: nothing scrolls
        for _ in 0..last {
            cx.simulate_keystrokes("l");
        }
        cx.run_until_parked();
        assert_eq!(v.read_with(cx, |v, _| v.selected), Some(last));
        assert_eq!(rows_whole(&v, cx), whole, "nothing scrolled yet");
        // one past it, with l, then with →: each comes in at the bottom
        for (key, at) in [("l", last + 1), ("right", last + 2)] {
            cx.simulate_keystrokes(key);
            cx.run_until_parked();
            assert_eq!(v.read_with(cx, |v, _| v.selected), Some(at), "{key}");
            let now = rows_whole(&v, cx);
            assert_eq!(now.last(), Some(&at), "{key}: the list scrolled: {now:?}");
            assert!(now.first() > whole.first(), "{key}: {now:?}");
            assert!(list_rows(&v, cx).1[at].1.is_selected() == Some(true));
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    /// The rows the tree says are selected, by index.
    fn ax_selected(v: &Entity<FilesView>, cx: &mut gpui::VisualTestContext) -> Vec<usize> {
        list_rows(v, cx).1.iter().enumerate().filter(|(_, (_, n))| n.is_selected() == Some(true)).map(|(i, _)| i).collect()
    }

    /// VoiceOver's cursor, keyboard focus following it (its Focus on each row it passes), selects a file's row as Finder
    /// does and opens nothing: the open file stays on the right. ↩ opens it, as a click does; l goes on from it; a
    /// click elsewhere opens that one
    #[gpui::test]
    fn voiceovers_cursor_selects_a_files_row_and_opens_it_only_on_return(cx: &mut TestAppContext) {
        let (v, _, cx) = on_fixture(cx);
        let ids = file_ids(&v, cx);
        assert!(ids.len() >= 4, "{ids:?}");
        let open = |v: &Entity<FilesView>, cx: &mut gpui::VisualTestContext| v.read_with(cx, |v, _| v.file().map(|f| f.id.clone()));
        assert_eq!((open(&v, cx), ax_selected(&v, cx)), (Some(ids[0].clone()), vec![0]), "the first open, as the screen opens");
        // the cursor passes 1, then 2: each selected in turn, the tree's focus with it; the first stays open
        for i in [1, 2] {
            assert!(ax(&v, cx, A_ROW + i as u64, A11yAction::Focus));
            assert_eq!(ax_selected(&v, cx), vec![i], "only the row under the cursor is selected");
            assert_eq!(open(&v, cx), Some(ids[0].clone()), "nothing opened at {i}");
            assert_eq!(cx.update(|window, cx| v.read(cx).focus(window, cx)), Some(NodeId(A_ROW + i as u64)));
        }
        // ↩ opens the one selected
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        assert_eq!((open(&v, cx), ax_selected(&v, cx)), (Some(ids[2].clone()), vec![2]), "↩ opens it");
        // back on the open one: nothing changes, ↩ is the window's again
        assert!(ax(&v, cx, A_ROW + 1, A11yAction::Focus));
        assert!(ax(&v, cx, A_ROW + 2, A11yAction::Focus));
        assert_eq!((v.read_with(cx, |v, _| v.pointed), ax_selected(&v, cx)), (None, vec![2]));
        // l from the row under the cursor: the next one opens
        assert!(ax(&v, cx, A_ROW, A11yAction::Focus));
        cx.simulate_keystrokes("l");
        cx.run_until_parked();
        assert_eq!((open(&v, cx), ax_selected(&v, cx)), (Some(ids[1].clone()), vec![1]), "l goes on from the cursor's row");
        // a click on another opens it, and the cursor's selection goes with it
        assert!(ax(&v, cx, A_ROW + 2, A11yAction::Focus));
        assert!(ax(&v, cx, A_ROW + 3, A11yAction::Click));
        assert_eq!((open(&v, cx), ax_selected(&v, cx)), (Some(ids[3].clone()), vec![3]));
    }

    /// A folder's row, under VoiceOver's cursor, is selected and stays shut: ↩ (or a click) opens it in the list
    #[gpui::test]
    fn voiceovers_cursor_on_a_folders_row_selects_it_and_opens_it_only_on_return(cx: &mut TestAppContext) {
        let (v, _, cx) = on_fixture(cx);
        v.update(cx, |v, cx| v.set_source(Source::Mac, cx));
        cx.run_until_parked();
        let (_, rows) = list_rows(&v, cx);
        let names: Vec<_> = rows.iter().map(|(_, n)| n.label().unwrap_or_default().split(':').next().unwrap().to_string()).collect();
        assert_eq!(names, ["renders", "docs", "todo.md"]);
        assert!(rows.iter().all(|(_, n)| n.supports_action(A11yAction::Focus) && n.supports_action(A11yAction::Click)));
        assert!(ax(&v, cx, A_ROW + 1, A11yAction::Focus));
        assert_eq!((v.read_with(cx, |v, _| (v.items().len(), v.folder_path.clone())), ax_selected(&v, cx)), ((3, String::new()), vec![1]), "selected, still shut");
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        assert_eq!(v.read_with(cx, |v, _| v.folder_path.clone()), "docs", "↩ opens it");
        assert!(v.update(cx, |v, cx| v.up(cx)));
        cx.run_until_parked();
        assert!(ax(&v, cx, A_ROW, A11yAction::Click));
        assert_eq!(v.read_with(cx, |v, _| v.folder_path.clone()), "renders", "a click opens it");
    }

    /// Before and after (not run with the rest: `cargo test -p next-files --release -- --ignored timing`): 200 photos
    /// of 1280×720 in a window 1000×600. How long until the first screen's pictures are drawn (decoding included: a
    /// test's background work runs on its thread), a frame after that, and a scroll through the whole list.
    #[gpui::test]
    #[ignore]
    fn timing_200_photos(cx: &mut TestAppContext) {
        use std::time::Instant;
        let dir = std::env::temp_dir().join(format!("next-files-timing-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let photo = image::RgbImage::from_fn(1280, 720, |x, y| {
            image::Rgb([(x ^ y) as u8, (x.wrapping_mul(y) >> 3) as u8, ((x + 3 * y) % 251) as u8])
        });
        let first = dir.join("photo-000.jpg");
        photo.save(&first).unwrap();
        let paths: Vec<PathBuf> = (0..200)
            .map(|i| {
                let p = dir.join(format!("photo-{i:03}.jpg"));
                if i > 0 {
                    std::fs::copy(&first, &p).unwrap();
                }
                p
            })
            .collect();
        let board = next_board::fixture_with(|b| {
            b.post_images("thr_timing", &paths);
        });
        cx.update(|cx| {
            next_theme::install(cx, "night");
            next_ui::text_input::bind_keys(cx);
        });
        let bounds = Bounds::new(gpui::point(px(0.), px(0.)), gpui::size(px(1000.), px(600.)));
        let options = gpui::WindowOptions { window_bounds: Some(gpui::WindowBounds::Windowed(bounds)), ..Default::default() };
        let t = Instant::now();
        let window = cx
            .update(|cx| cx.open_window(options, |_, cx| cx.new(|cx| Host(view(board, "thr_timing", cx)))))
            .unwrap();
        let host = window.root(cx).unwrap();
        let cx = gpui::VisualTestContext::from_window(window.into(), cx).into_mut();
        cx.run_until_parked();
        let open = t.elapsed();
        let v = host.read_with(cx, |h, _| h.0.clone());
        let rows = v.read_with(cx, |v, _| {
            let rects = v.rects.borrow();
            (0..v.items.len()).filter(|i| rects.contains_key(&(A_ROW + *i as u64))).count()
        });
        let t = Instant::now();
        for _ in 0..20 {
            v.update(cx, |_, cx| cx.notify());
            cx.run_until_parked();
        }
        let frame = t.elapsed() / 20;
        let list = v.read_with(cx, |v, _| v.rects.borrow().get(&A_LIST).copied()).unwrap();
        let t = Instant::now();
        for _ in 0..60 {
            scroll(cx, list.center(), -250., TouchPhase::Moved, false);
            cx.run_until_parked();
        }
        let scrolled = t.elapsed();
        eprintln!(
            "TIMING rows drawn {rows} of 200 · open to first screen drawn {open:.2?} · a frame {frame:.2?} · 60 scroll steps {scrolled:.2?}"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    mod wire {
    //! The thumbnails' timing on a live board (ignored).
    use std::sync::Arc;
    use std::time::Duration;

    use super::*;

    /// The fixture's files on a live board's bytes: the list and its files are the fixture's, their bytes LiveBoard's,
    /// fetched from a stand-in core. `sized`: thumbnails' asks go to `media_sized`, as now; else to `media` (the
    /// original), as before it.
    struct Wire {
        fixture: next_board::FixtureBoard,
        live: next_live::LiveBoard,
        sized: bool,
    }

    impl next_board::Board for Wire {
        fn me(&self) -> String { self.fixture.me() }
        fn counts(&self) -> next_board::Counts { self.fixture.counts() }
        fn projects(&self) -> Vec<next_board::Project> { self.fixture.projects() }
        fn channels(&self) -> Vec<next_board::Channel> { self.fixture.channels() }
        fn groups(&self) -> Vec<next_board::Group> { self.fixture.groups() }
        fn threads(&self, c: &str) -> Vec<next_board::Thread> { self.fixture.threads(c) }
        fn inbox(&self) -> Vec<next_board::Thread> { self.fixture.inbox() }
        fn needs_you(&self) -> Vec<next_board::Thread> { self.fixture.needs_you() }
        fn tasks(&self, p: &str) -> Vec<next_board::Task> { self.fixture.tasks(p) }
        fn panes(&self) -> Vec<next_board::Pane> { self.fixture.panes() }
        fn posts(&self, t: &str) -> Vec<next_board::Post> { self.fixture.posts(t) }
        fn reply(&mut self, t: &str, text: &str) -> Option<next_board::Post> { self.fixture.reply(t, text) }
        fn read(&mut self, t: &str) { self.fixture.read(t) }
        fn version(&self) -> u64 { self.fixture.version() + self.live.version() }
        fn thread_files(&self, t: &str) -> next_board::ListThreadFilesResponse { self.fixture.thread_files(t) }
        fn file(&self, id: &str) -> Option<next_board::File> { self.fixture.file(id) }
        fn notes(&self, f: &str) -> Vec<next_board::Note> { self.fixture.notes(f) }
        fn file_posts(&self, f: &str) -> Vec<next_board::FilePost> { self.fixture.file_posts(f) }
        fn media(&self, r: &Rendition) -> Option<PathBuf> { self.live.media(r) }
        fn media_now(&self, r: &Rendition) -> Option<PathBuf> { self.live.media_now(r) }
        fn media_sized(&self, r: &Rendition, px: u32) -> Option<PathBuf> {
            if self.sized { self.live.media_sized(r, px) } else { self.live.media(r) }
        }
        fn media_problem(&self, r: &Rendition) -> Option<String> { self.live.media_problem(r) }
        fn media_progress(&self, r: &Rendition) -> Option<u64> { self.live.media_progress(r) }
    }

    /// A board's media over a link: `/media/…` answers `original`, and with `w` asked, `copy`, each after `latency`,
    /// its bytes then sent 16 KB at a time over one link of `bits_per_s` the answers share (0: as fast as loopback
    /// goes); anything else, `{}`. Each answer on a thread of its own, as a server's. The link keeps its own clock: each
    /// piece has the next slot on it, and waits for its slot's end (`until`). Its address, and the bytes of media sent so
    /// far and their answers.
    fn media_on_a_link(
        original: Arc<Vec<u8>>,
        copy: Arc<Vec<u8>>,
        latency: Duration,
        bits_per_s: u64,
    ) -> (String, Arc<std::sync::atomic::AtomicU64>, Arc<std::sync::atomic::AtomicU64>) {
        use std::io::{Read, Write};
        use std::sync::atomic::{AtomicU64, Ordering};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let (sent, answers) = (Arc::new(AtomicU64::new(0)), Arc::new(AtomicU64::new(0)));
        // when the link is free next
        let link = Arc::new(std::sync::Mutex::new(std::time::Instant::now()));
        let (s, a) = (sent.clone(), answers.clone());
        std::thread::spawn(move || {
            for conn in listener.incoming() {
                let Ok(mut conn) = conn else { continue };
                let (original, copy, sent, answers, link) = (original.clone(), copy.clone(), s.clone(), a.clone(), link.clone());
                std::thread::spawn(move || {
                    let (mut head, mut chunk) = (vec![], [0u8; 4096]);
                    while !head.windows(4).any(|w| w == b"\r\n\r\n") {
                        match conn.read(&mut chunk) {
                            Ok(0) | Err(_) => return,
                            Ok(n) => head.extend_from_slice(&chunk[..n]),
                        }
                    }
                    let head = String::from_utf8_lossy(&head).to_string();
                    let path = head.split(' ').nth(1).unwrap_or("").to_string();
                    if !path.starts_with("/media/") {
                        let _ = conn.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}");
                        return;
                    }
                    let body = if path.split(['?', '&']).any(|p| p.starts_with("w=")) { copy } else { original };
                    until(std::time::Instant::now() + latency);
                    let head = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: image/jpeg\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    if conn.write_all(head.as_bytes()).is_err() {
                        return;
                    }
                    for piece in body.chunks(16 * 1024) {
                        if bits_per_s > 0 {
                            let ends = {
                                let mut free = link.lock().unwrap();
                                let now = std::time::Instant::now();
                                // idle a while: the link starts now; else its slot follows the last, late sleeps or not
                                let start = if *free + Duration::from_millis(50) < now { now } else { *free };
                                *free = start + Duration::from_secs_f64(piece.len() as f64 * 8. / bits_per_s as f64);
                                *free
                            };
                            until(ends);
                        }
                        if conn.write_all(piece).is_err() {
                            return;
                        }
                        sent.fetch_add(piece.len() as u64, Ordering::Relaxed);
                    }
                    answers.fetch_add(1, Ordering::Relaxed);
                });
            }
        });
        (url, sent, answers)
    }

    /// Waits until `then`, on time: a busy Mac's sleeps run late (40 ms took 180 on this one), timers put together to
    /// save power, so a stand-in's link waits by looking at the clock.
    fn until(then: std::time::Instant) {
        while std::time::Instant::now() < then {
            std::thread::yield_now();
        }
    }

    /// One look at the first screen: a live board on a link (`media_on_a_link`), the screen opened on 200 photos, until
    /// every row on screen has its thumbnail; then until every fetch it started has landed. How long until the
    /// thumbnails, and the bytes of media sent and their answers by the end.
    fn first_screen(
        cx: &mut TestAppContext,
        photo: &(Arc<Vec<u8>>, Arc<Vec<u8>>, PathBuf),
        sized: bool,
        (latency, bits_per_s): (Duration, u64),
        run: usize,
    ) -> (Duration, u64, u64) {
        use std::sync::atomic::Ordering;
        use std::time::Instant;
        let (original, copy, path) = photo;
        let (url, sent, answers) = media_on_a_link(original.clone(), copy.clone(), latency, bits_per_s);
        let dir = std::env::temp_dir().join(format!("next-files-wire-{}-{run}-{sized}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let live = next_live::LiveBoard::open(&url, "tok").with_media_dir(dir.join("offline")).with_image_dir(dir.join("images"));
        let mut fixture = next_board::FixtureBoard::new();
        fixture.post_images("thr_wire", &vec![path.clone(); 200]);
        let board: SharedBoard = std::rc::Rc::new(std::cell::RefCell::new(Wire { fixture, live, sized }));
        let bounds = Bounds::new(gpui::point(px(0.), px(0.)), gpui::size(px(1000.), px(600.)));
        let options = gpui::WindowOptions { window_bounds: Some(gpui::WindowBounds::Windowed(bounds)), ..Default::default() };
        let t = Instant::now();
        let window = cx.update(|cx| cx.open_window(options, |_, cx| cx.new(|cx| Host(view(board.clone(), "thr_wire", cx))))).unwrap();
        let host = window.root(cx).unwrap();
        let cx = gpui::VisualTestContext::from_window(window.into(), cx).into_mut();
        let v = host.read_with(cx, |h, _| h.0.clone());
        let thumbs_drawn = loop {
            cx.run_until_parked();
            v.update(cx, |v, cx| v.follow_board(cx));
            cx.run_until_parked();
            let done = v.read_with(cx, |v, _| {
                let rects = v.rects.borrow();
                let rows: Vec<usize> = (0..v.items.len()).filter(|i| rects.contains_key(&(A_ROW + *i as u64))).collect();
                !rows.is_empty() && rows.iter().all(|i| thumb_of(&v.items[*i]).is_some_and(|(k, _)| v.thumbs.get(&k).is_some()))
            });
            if done {
                break t.elapsed();
            }
            assert!(t.elapsed() < Duration::from_secs(120), "the first screen's thumbnails");
            until(Instant::now() + Duration::from_millis(1));
        };
        // every fetch it started landed (the open file's picture, for its viewer, too)
        let rs: Vec<Rendition> = v.read_with(cx, |v, _| v.items.iter().filter_map(|i| thumb_of(i).map(|(_, r)| r)).collect());
        while rs.iter().any(|r| board.borrow().media_progress(r).is_some()) {
            std::thread::sleep(Duration::from_millis(5));
        }
        let _ = std::fs::remove_dir_all(&dir);
        (thumbs_drawn, sent.load(Ordering::Relaxed), answers.load(Ordering::Relaxed))
    }

    /// Before and after (not run with the rest: `cargo test -p next-files --release -- --ignored timing_thumbnails`):
    /// 200 phone photos (12 MP JPEGs, as thumbs.rs's timing makes them) on a live board whose stand-in core makes a
    /// 160-pixel copy for `?w=` (a JPEG at 80%: the server's is a WebP at 80%, a little smaller). The thumbnails asked
    /// through `media` (the original: before) and `media_sized` (now), each way 7 times, in turns: the median time from
    /// opening the screen to its thumbnails drawn, and the bytes sent for it (its rows' thumbnails and the open file's
    /// picture, which its viewer fetches either way). Over loopback, and over a far board's link (40 ms to answer, 50
    /// Mbit/s shared).
    #[gpui::test]
    #[ignore]
    fn timing_thumbnails_from_a_live_board(cx: &mut TestAppContext) {
        cx.update(|cx| {
            next_theme::install(cx, "night");
            next_ui::text_input::bind_keys(cx);
        });
        let dir = std::env::temp_dir().join(format!("next-files-wire-photo-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let picture = image::RgbImage::from_fn(4032, 3024, |x, y| {
            let grain =
                ((x.wrapping_mul(374_761_393) ^ y.wrapping_mul(668_265_263)).wrapping_mul(1_274_126_177) >> 28) as i32 - 8;
            let (u, v) = (x as f32 / 4032., y as f32 / 3024.);
            let wave = ((u * 23.).sin() * (v * 17.).cos() * 40.) as i32;
            let c = |base: f32| (base as i32 + wave + grain).clamp(0, 255) as u8;
            image::Rgb([c(60. + 150. * u), c(90. + 100. * v), c(160. - 90. * u * v)])
        });
        let jpeg = |p: &image::RgbImage, q: u8| {
            let mut out = vec![];
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, q).encode_image(p).unwrap();
            out
        };
        let original = jpeg(&picture, 90);
        let small = image::imageops::resize(&picture, 160, 120, image::imageops::FilterType::Lanczos3);
        let copy = jpeg(&small, 80);
        let path = dir.join("photo.jpg");
        std::fs::write(&path, &original).unwrap();
        let photo = (Arc::new(original), Arc::new(copy), path);
        eprintln!("TIMING a photo {} KB, its 160-pixel copy {} KB", photo.0.len() / 1024, photo.1.len() / 1024);
        let median = |mut v: Vec<(Duration, u64, u64)>| {
            v.sort_by_key(|x| x.0);
            let t = v[v.len() / 2].0;
            v.sort_by_key(|x| x.1);
            (t, v[v.len() / 2].1, v[v.len() / 2].2)
        };
        for (name, link) in [("loopback", (Duration::ZERO, 0)), ("40 ms, 50 Mbit/s", (Duration::from_millis(40), 50_000_000))] {
            let (mut before, mut now) = (vec![], vec![]);
            for run in 0..7 {
                before.push(first_screen(cx, &photo, false, link, run));
                now.push(first_screen(cx, &photo, true, link, run));
            }
            for (way, runs) in [("before (media)", before), ("now (media_sized 160)", now)] {
                let (t, bytes, answers) = median(runs);
                eprintln!(
                    "TIMING {name} · {way}: first screen's thumbnails {t:.2?} · {:.2} MB in {answers} answers",
                    bytes as f64 / 1e6
                );
            }
        }
        std::fs::remove_dir_all(&dir).ok();
    }
    }
}
