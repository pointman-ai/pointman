//! Files and media: the Mac app's files browser and file viewer (AssetDetailView.swift, AssetPager, FileBrowserView).
//!
//! One screen, two columns. On the left, a thread's files (each at the version its post attached, as ListThreadFiles
//! gives them) or the Mac's watched folder (GetFolder), as a list. On the right, the open file's page: its viewer, its
//! name and path, its versions, what the publisher said of it, its notes (timed on a video, pinned on an image) with
//! a box to add one, the posts it's on, and its details.
//!
//! Viewers: an image is drawn by GPUI (`img`), its notes' pins over it; a video plays in AVKit's player, a PDF in
//! PDFKit's view, and anything else in Quick Look's, each a Mac view hosted in the window (`native`). A file whose bytes
//! aren't on this Mac yet shows a card with its name and size.
//!
//! Keys: keys.toml's files.* (← → or h l step through the thread's files, ⇧F shows the file in Finder) while the screen
//! has the keys, never while you type a note. Node ids: 180000–189999.

pub mod fmt;
pub mod native;

use std::cell::Cell;
use std::path::PathBuf;
use std::time::Instant;

use buffa_types::google::protobuf::__buffa::oneof::value::Kind as ValueKind;
use gpui::{
    AnyElement, App, ClickEvent, Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight, IntoElement,
    KeyDownEvent, MouseButton, MouseDownEvent, ObjectFit, Pixels, Render, ScrollHandle, Size, Window, div, img,
    prelude::*, px, rems,
};
use next_actions::{Action, Keys, Outcome, Stroke};
use next_board::files::{kind_name, main, version};
use next_board::{CreateNoteRequest, File, FilePost, FileSummary, Folder, Note, Rendition, SharedBoard, post_text};
use next_theme::palette;
use next_ui::a11y::{self, Fragment, Screen};
use next_ui::accesskit::{self, Action as A11yAction, ActionData, Node, NodeId, Role};
use next_ui::{Rects, Submitted, TextInput, arect, forget, track};

// this screen's node ids (180000–189999)
const A_ROOT: u64 = 180_000;
const A_SRC_THREAD: u64 = 180_001;
const A_SRC_MAC: u64 = 180_002;
const A_UP: u64 = 180_003;
const A_STATUS: u64 = 180_004;
const A_LIST: u64 = 180_010;
const A_ROW: u64 = 180_100;
const A_PAGE: u64 = 181_000;
const A_VIEWER: u64 = 181_001;
const A_TITLE: u64 = 181_002;
const A_CAPTION: u64 = 181_003;
const A_PREV: u64 = 181_004;
const A_NEXT: u64 = 181_005;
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
const A_END: u64 = 190_000;

/// the Mac view the open file plays in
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
}

pub struct FilesView {
    board: SharedBoard,
    thread: String,
    source: Source,
    folder_path: String,
    folder: Option<Folder>,
    items: Vec<Item>,
    selected: Option<usize>,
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
}

/// The screen, on a thread's files (the first of them open).
pub fn view(board: SharedBoard, thread: &str, cx: &mut App) -> Entity<FilesView> {
    let thread = thread.to_string();
    cx.new(|cx| {
        let composer = cx.new(|cx| TextInput::new(cx, "Add a note…"));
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
        let mut v = FilesView {
            board,
            thread,
            source: Source::Thread,
            folder_path: String::new(),
            folder: None,
            items: vec![],
            selected: None,
            file: None,
            version: None,
            notes: vec![],
            posts: vec![],
            composer,
            stamp: true,
            pin_mode: false,
            pending_pin: None,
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
        };
        // a playing video's time, for the stamp: drawn again when it moves
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(std::time::Duration::from_millis(250)).await;
                let ok = this.update(cx, |v, cx| {
                    let t = if v.is_timed() { native::time(VIEWER) } else { None };
                    if t != v.playhead {
                        v.playhead = t;
                        cx.notify();
                    }
                    v.age_status(Instant::now(), cx);
                });
                if ok.is_err() {
                    break;
                }
            }
        })
        .detach();
        v.load_items();
        if !v.items.is_empty() {
            v.select(0, cx);
        }
        v
    })
}

/// Its own actions. Its keys are keys.toml's files.* (the app has them already); this is what the menus add.
pub fn actions() -> Vec<Action> {
    vec![
        Action::custom("files.copy_link", "Copy Link to the File", &[]),
        Action::custom("files.mac_folder", "Show the Mac's Folder", &[]),
    ]
}

impl FilesView {
    // ---- the list

    pub fn source(&self) -> Source {
        self.source
    }

    pub fn items(&self) -> &[Item] {
        &self.items
    }

    pub fn selected(&self) -> Option<&Item> {
        self.selected.and_then(|i| self.items.get(i))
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
        cx.notify();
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
        self.status = if self.file.is_some() { String::new() } else { format!("{id} isn't on the board any more") };
        self.page.set_offset(gpui::point(px(0.), px(0.)));
        cx.notify();
    }

    /// The thread's next or previous file (files.next, files.previous): false at either end.
    pub fn step(&mut self, by: i32, cx: &mut Context<Self>) -> bool {
        let files: Vec<usize> = (0..self.items.len()).filter(|i| !matches!(self.items[*i], Item::Dir { .. })).collect();
        let at = self.selected.and_then(|s| files.iter().position(|i| *i == s));
        let next = match at {
            Some(p) => p as i32 + by,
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
            let t = native::time(VIEWER).unwrap_or(0.);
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
            native::seek(VIEWER, t, true);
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

    // ---- keys

    /// Does an action of keys.toml's files.* (from its key, or its menu item): false when there's nothing to do.
    pub fn run(&mut self, id: &str, cx: &mut Context<Self>) -> bool {
        match id {
            "files.next" => self.step(1, cx),
            "files.previous" => self.step(-1, cx),
            "files.show_in_finder" => {
                self.show_in_finder(cx);
                true
            }
            "files.mac_folder" => {
                self.open_folder("", cx);
                true
            }
            _ => false,
        }
    }

    /// The file in Finder, when it's on this Mac too (in its watched folder).
    pub fn show_in_finder(&mut self, cx: &mut Context<Self>) {
        let Some(f) = &self.file else { return };
        let root = self.board.borrow().folder("").and_then(|r| r.root);
        let here = root.map(|r| PathBuf::from(r).join(&f.path)).filter(|p| p.exists());
        self.status = match here {
            Some(p) if native::reveal(&p) => format!("Shown in Finder: {}", p.display()),
            _ => "That file isn't on this Mac".into(),
        };
        cx.notify();
    }

    fn on_key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.composer.focus_handle(cx).is_focused(window) {
            return; // what you type goes in the note
        }
        let Some(stroke) = Stroke::from_gpui(&e.keystroke) else { return };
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

    fn row(&self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx).clone();
        let item = &self.items[ix];
        let on = self.selected == Some(ix);
        let thumb = match item {
            Item::Posted { summary, .. } => {
                summary.renditions.iter().find(|r| r.role == "image" || r.role == "poster").and_then(|r| self.media(r))
            }
            _ => None,
        };
        let badge = div()
            .w(rems(2.5))
            .h(rems(2.))
            .flex_none()
            .rounded_sm()
            .overflow_hidden()
            .bg(p.surface)
            .border_1()
            .border_color(p.edge)
            .flex()
            .items_center()
            .justify_center()
            .text_color(if item.kind() == "dir" { p.accent } else { p.dim })
            .text_xs()
            .font_weight(FontWeight::SEMIBOLD)
            .map(|d| match thumb {
                Some(t) => d.child(img(t).size_full().object_fit(ObjectFit::Cover)),
                None => d.child(fmt::badge(item.kind())),
            });
        div()
            .id(("files-row", ix))
            .relative()
            .flex()
            .gap_2()
            .items_center()
            .px_2()
            .py_1()
            .rounded_md()
            .cursor_pointer()
            .when(on, |d| d.bg(p.surface).border_1().border_color(p.edge))
            .child(track(&self.rects, A_ROW + ix as u64))
            .child(badge)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .min_w_0()
                    .child(div().truncate().child(item.name().to_string()))
                    .child(div().text_xs().text_color(p.dim).truncate().child(item.detail())),
            )
            .on_click(cx.listener(move |v, _: &ClickEvent, _, cx| v.select(ix, cx)))
            .into_any_element()
    }

    fn left(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx).clone();
        let tab = |id: u64, label: &str, on: bool, src: Source, cx: &mut Context<Self>| {
            div()
                .id(("files-src", id as usize))
                .relative()
                .flex_1()
                .px_2()
                .py_1()
                .rounded_md()
                .text_center()
                .text_sm()
                .cursor_pointer()
                .when(on, |d| d.bg(p.surface).border_1().border_color(p.edge).font_weight(FontWeight::SEMIBOLD))
                .when(!on, |d| d.text_color(p.dim))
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
        let tabs = div()
            .flex()
            .gap_1()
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
                                    .text_color(p.accent)
                                    .child(track(&self.rects, A_UP))
                                    .child("‹ Up")
                                    .on_click(cx.listener(|v, _: &ClickEvent, _, cx| {
                                        v.up(cx);
                                    })),
                            )
                        })
                        .child(div().font_weight(FontWeight::SEMIBOLD).truncate().child(here)),
                )
                .child(div().text_xs().text_color(p.dim).truncate().child(format!("As of {asof} · {root}")))
        });
        let rows: Vec<AnyElement> = (0..self.items.len()).map(|i| self.row(i, cx)).collect();
        let empty = self.items.is_empty().then(|| {
            div().p_2().text_sm().text_color(p.dim).child(match self.source {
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
            .gap_2()
            .p_2()
            .border_r_1()
            .border_color(p.edge)
            .child(tabs)
            .children(crumbs)
            .child(
                div()
                    .id("files-list")
                    .relative()
                    .flex_1()
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .child(track(&self.rects, A_LIST))
                    .children(rows)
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
        let boxed = |d: gpui::Div| {
            d.relative()
                .w_full()
                .h(rems(24.))
                .flex_none()
                .rounded_lg()
                .overflow_hidden()
                .bg(gpui::black())
                .border_1()
                .border_color(p.edge)
                .child(track(&self.rects, A_VIEWER))
        };
        let card = |why: &str| {
            let size = main_r.map(|r| fmt::bytes(r.size)).unwrap_or_default();
            boxed(div())
                .bg(p.surface)
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_1()
                .child(div().text_lg().font_weight(FontWeight::SEMIBOLD).child(fmt::badge(kind)))
                .child(div().child(f.name.clone()))
                .child(div().text_xs().text_color(p.dim).child(format!("{size} · {why}")))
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
                let fitted = size.map(|s| fmt::fit(f32::from(s.width), f32::from(s.height), iw, ih));
                let mut pins: Vec<AnyElement> = vec![];
                if let Some((fx, fy, fw, fh)) = fitted {
                    for (ix, n) in self.pin_numbers() {
                        let note = &self.notes[ix];
                        let (x, y) = (note.x.unwrap_or(0.) as f32, note.y.unwrap_or(0.) as f32);
                        pins.push(pin(
                            fx + x * fw,
                            fy + y * fh,
                            &n.to_string(),
                            if note.resolved { p.done } else { p.accent },
                            p.ink,
                        ));
                    }
                    if let Some((x, y)) = self.pending_pin {
                        pins.push(pin(fx + x as f32 * fw, fy + y as f32 * fh, "+", p.warm, p.ink));
                    }
                }
                boxed(div())
                    .id("files-image")
                    .when(self.pin_mode, |d| d.cursor_crosshair())
                    .child(img(path).size_full().object_fit(ObjectFit::Contain))
                    .children(pins)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |v, e: &MouseDownEvent, _, cx| {
                            if !v.pin_mode {
                                return;
                            }
                            let Some(b) = v.rects.borrow().get(&A_VIEWER).copied() else { return };
                            let fitted = fmt::fit(f32::from(b.size.width), f32::from(b.size.height), iw, ih);
                            let (x, y) = (f32::from(e.position.x - b.origin.x), f32::from(e.position.y - b.origin.y));
                            if let Some((u, w)) = fmt::spot(fitted, x, y) {
                                v.pin_at(u, w, cx);
                            }
                        }),
                    )
                    .into_any_element()
            }
            "video" | "timeline" => {
                boxed(div()).child(native::slot(VIEWER, native::Content::Video(path))).into_any_element()
            }
            "document" if main_r.is_some_and(|r| r.mime == "application/pdf") => boxed(div())
                .h(rems(30.))
                .bg(p.surface)
                .child(native::slot(VIEWER, native::Content::Pdf(path)))
                .into_any_element(),
            _ => boxed(div())
                .bg(p.surface)
                .child(native::slot(VIEWER, native::Content::QuickLook(path)))
                .into_any_element(),
        }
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
                        .px_2()
                        .py_0p5()
                        .rounded_md()
                        .text_xs()
                        .cursor_pointer()
                        .border_1()
                        .border_color(if on { p.accent } else { p.edge })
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
        let by = v.and_then(|v| v.by.as_option()).map(|m| format!("@{}", m.name)).unwrap_or_default();
        let at = v.and_then(|v| v.at.as_option()).map(fmt::day).unwrap_or_default();
        let pager = (self.source == Source::Thread && self.items.len() > 1).then(|| {
            let at = self.selected.map(|s| s + 1).unwrap_or(0);
            let arrow = |id: u64, label: &'static str, by: i32, cx: &mut Context<Self>| {
                div()
                    .id(("files-step", id as usize))
                    .relative()
                    .px_2()
                    .rounded_md()
                    .cursor_pointer()
                    .border_1()
                    .border_color(p.edge)
                    .child(track(&self.rects, id))
                    .child(label)
                    .on_click(cx.listener(move |v, _: &ClickEvent, _, cx| {
                        v.step(by, cx);
                    }))
            };
            div()
                .flex()
                .gap_2()
                .items_center()
                .text_sm()
                .child(arrow(A_PREV, "‹", -1, cx))
                .child(format!("{at} of {}", self.items.len()))
                .child(arrow(A_NEXT, "›", 1, cx))
        });
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap_2()
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_w_0()
                            .child(track(&self.rects, A_TITLE))
                            .child(div().text_xl().font_weight(FontWeight::BOLD).truncate().child(f.name.clone()))
                            .child(div().text_sm().text_color(p.dim).truncate().child(f.path.clone())),
                    )
                    .children(pager)
                    .child(
                        div()
                            .px_2()
                            .py_0p5()
                            .rounded_md()
                            .text_xs()
                            .bg(p.surface)
                            .border_1()
                            .border_color(p.edge)
                            .child(kind_name(f).to_string()),
                    ),
            )
            .when(!chips.is_empty(), |d| d.child(div().flex().flex_wrap().gap_1().children(chips)))
            .child(div().text_xs().text_color(p.dim).child(format!("{at}  {by}")))
            .into_any_element()
    }

    fn notes_section(&self, f: &File, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx).clone();
        let timed = self.is_timed();
        let image = self.is_image();
        let shown = self.shown_version().map(|v| v.id.clone());
        let pins: std::collections::HashMap<usize, u32> = self.pin_numbers().into_iter().collect();
        let button = |id: u64,
                      label: String,
                      on: bool,
                      cx: &mut Context<Self>,
                      f: fn(&mut FilesView, &mut Context<FilesView>)| {
            div()
                .id(("files-btn", id as usize))
                .relative()
                .px_2()
                .py_0p5()
                .rounded_md()
                .text_xs()
                .cursor_pointer()
                .border_1()
                .border_color(if on { p.accent } else { p.edge })
                .when(on, |d| d.bg(p.surface))
                .child(track(&self.rects, id))
                .child(label)
                .on_click(cx.listener(move |v, _: &ClickEvent, _, cx| f(v, cx)))
        };
        let playhead = self.playhead.unwrap_or(0.);
        let tools = div()
            .flex()
            .gap_2()
            .items_center()
            .when(timed, |d| {
                d.child(button(A_STAMP, format!("At {}", fmt::timecode(playhead)), self.stamp, cx, |v, cx| {
                    v.stamp = !v.stamp;
                    cx.notify();
                }))
            })
            .when(image, |d| {
                let label = match (self.pin_mode, self.pending_pin) {
                    (_, Some(_)) => "Pinned".to_string(),
                    (true, None) => "Click the image…".to_string(),
                    _ => "Pin".to_string(),
                };
                d.child(button(A_PIN, label, self.pin_mode, cx, |v, cx| v.toggle_pin_mode(cx)))
            })
            .child(div().flex_1())
            .child(button(A_ADD, "Add Note".into(), false, cx, |v, cx| {
                let text = v.composer.read(cx).value().to_string();
                v.add_note(&text, cx);
            }));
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
                let sync = if n.synced_at.as_option().is_some() {
                    match n.sync_info.as_option().and_then(|s| s.fields.get("marker")).and_then(|m| match &m.kind {
                        Some(ValueKind::StringValue(s)) => Some(s.as_str()),
                        _ => None,
                    }) {
                        Some("failed") => "Marker failed",
                        Some(_) => "Marker in Resolve",
                        None => "On the Mac",
                    }
                } else {
                    "Not synced yet"
                };
                let author = n.author.as_option().map(|a| a.name.clone()).unwrap_or_default();
                let when = n.created_at.as_option().map(fmt::day).unwrap_or_default();
                let tc = n.timecode.as_option().map(fmt::secs);
                let discussion = n.post.as_option().map(|p| p.id.clone());
                div()
                    .id(("files-note", i))
                    .relative()
                    .flex()
                    .gap_2()
                    .p_2()
                    .rounded_md()
                    .bg(p.surface)
                    .child(track(&self.rects, A_NOTE + i as u64))
                    .child(
                        div()
                            .id(("files-resolve", i))
                            .relative()
                            .flex_none()
                            .cursor_pointer()
                            .text_color(if n.resolved { p.done } else { p.dim })
                            .child(track(&self.rects, A_RESOLVE + i as u64))
                            .child(if n.resolved { "✓" } else { "○" })
                            .on_click(cx.listener(move |v, _: &ClickEvent, _, cx| v.toggle_note(i, cx))),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .gap_0p5()
                            .child(
                                div()
                                    .flex()
                                    .gap_2()
                                    .items_center()
                                    .text_xs()
                                    .when_some(tc, |d, t| {
                                        d.child(
                                            div()
                                                .id(("files-seek", i))
                                                .relative()
                                                .px_1()
                                                .rounded_sm()
                                                .cursor_pointer()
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
                                                .size(rems(1.1))
                                                .rounded_full()
                                                .bg(p.accent)
                                                .text_color(p.ink)
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .child(n.to_string()),
                                        )
                                    })
                                    .when_some(other, |d, o| d.child(div().text_color(p.dim).child(o)))
                                    .child(div().flex_1())
                                    .child(div().text_color(p.dim).child(sync)),
                            )
                            .child(div().when(n.resolved, |d| d.line_through().text_color(p.dim)).child(n.text.clone()))
                            .child(
                                div()
                                    .flex()
                                    .gap_2()
                                    .text_xs()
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
                                                .cursor_pointer()
                                                .text_color(p.accent)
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
            .gap_2()
            .child(track(&self.rects, A_NOTES))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .items_baseline()
                    .child(div().font_weight(FontWeight::SEMIBOLD).child("Notes"))
                    .when(open > 0, |d| d.child(div().text_xs().text_color(p.dim).child(format!("{open} open"))))
                    .when(kind_name(f) == "timeline", |d| {
                        d.child(div().flex_1())
                            .child(div().text_xs().text_color(p.dim).child("Become markers in Resolve"))
                    }),
            )
            .child(
                div()
                    .relative()
                    .p_1()
                    .px_2()
                    .rounded_md()
                    .border_1()
                    .border_color(p.edge)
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
                div()
                    .id(("files-post", i))
                    .relative()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .p_2()
                    .rounded_md()
                    .bg(p.surface)
                    .cursor_pointer()
                    .child(track(&self.rects, A_POST + i as u64))
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .text_xs()
                            .child(div().font_weight(FontWeight::SEMIBOLD).child(format!("@{author}")))
                            .child(div().text_color(p.dim).child(t.title.clone()))
                            .child(div().flex_1())
                            .child(div().text_color(p.dim).child(when)),
                    )
                    .child(div().text_sm().child(text))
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
                .gap_2()
                .child(track(&self.rects, A_POSTS))
                .child(div().font_weight(FontWeight::SEMIBOLD).child("On the board"))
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
        div()
            .relative()
            .flex()
            .flex_col()
            .gap_0p5()
            .text_sm()
            .child(track(&self.rects, A_DETAILS))
            .child(div().font_weight(FontWeight::SEMIBOLD).mb_1().child("Details"))
            .children(rows.into_iter().map(|(k, v)| {
                div()
                    .flex()
                    .gap_3()
                    .child(div().w(rems(8.)).flex_none().text_color(p.dim).child(k))
                    .child(div().child(v))
            }))
            .into_any_element()
    }

    fn page(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx).clone();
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
        div()
            .id("files-page")
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_y_scroll()
            .track_scroll(&self.page)
            .child(track(&self.rects, A_PAGE))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_4()
                    .p_4()
                    .w_full()
                    .max_w(rems(70.))
                    .child(self.viewer(&f, window, cx))
                    .child(self.header(&f, cx))
                    .when_some(caption, |d, c| {
                        d.child(
                            div()
                                .relative()
                                .p_3()
                                .rounded_md()
                                .bg(p.surface)
                                .border_1()
                                .border_color(p.edge)
                                .child(track(&self.rects, A_CAPTION))
                                .child(c),
                        )
                    })
                    .child(self.notes_section(&f, cx))
                    .children(self.posts_section(cx))
                    .child(self.details(&f, cx)),
            )
            .into_any_element()
    }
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
        .text_xs()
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
        self.viewer_box = self.rects.borrow().get(&A_VIEWER).copied();
        forget(&self.rects, A_ROOT..A_END);
        a11y::request(window, cx);
        if self.leave_composer {
            self.leave_composer = false;
            window.focus(&self.focus);
        }
        let p = palette(cx).clone();
        let left = self.left(cx);
        let page = self.page(window, cx);
        let status = (!self.status.is_empty()).then(|| {
            div()
                .relative()
                .absolute()
                .bottom(rems(0.75))
                .right(rems(0.75))
                .px_3()
                .py_1()
                .rounded_md()
                .bg(p.surface)
                .border_1()
                .border_color(p.edge)
                .text_sm()
                .child(track(&self.rects, A_STATUS))
                .child(self.status.clone())
        });
        div()
            .id("files")
            .relative()
            .size_full()
            .flex()
            .track_focus(&self.focus)
            .key_context("Files")
            .on_key_down(cx.listener(Self::on_key))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|v, _, window, cx| {
                    if !v.composer.focus_handle(cx).is_focused(window) {
                        window.focus(&v.focus);
                    }
                }),
            )
            .child(native::frame_start())
            .child(track(&self.rects, A_ROOT))
            .child(left)
            .child(page)
            .children(status)
            .child(native::frame_end())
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
        if self.focus.contains_focused(window, cx) {
            return Some(NodeId(self.selected.map_or(A_ROOT, |i| A_ROW + i as u64)));
        }
        None
    }

    fn focus_handles(&self, cx: &App) -> Vec<(NodeId, gpui::FocusHandle)> {
        vec![(NodeId(A_COMPOSER), self.composer.focus_handle(cx))]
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
        // the list
        let mut rows = vec![];
        for (i, item) in self.items.iter().enumerate() {
            let id = A_ROW + i as u64;
            let Some(b) = rects.get(&id) else { continue };
            let mut n = Node::new(Role::ListItem);
            n.set_label(format!("{}: {}", item.name(), item.detail()));
            n.set_selected(self.selected == Some(i));
            n.add_action(A11yAction::Click);
            n.set_bounds(arect(*b));
            nodes.push((NodeId(id), n));
            rows.push(NodeId(id));
        }
        if let Some(b) = rects.get(&A_LIST) {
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
            let shown = native::shown(VIEWER);
            let viewer = match kind {
                "image" => format!("Image: {} ({} pins)", f.name, self.pin_numbers().len()),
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
        if add(A_STATUS, Role::Status, self.status.clone(), false, &mut nodes) {
            kids.push(NodeId(A_STATUS));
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
        if !(A_ROOT..A_END).contains(&id) {
            return false;
        }
        match (req.action, id) {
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
            (A11yAction::Click, i) if (A_ROW..A_PAGE).contains(&i) => self.select((i - A_ROW) as usize, cx),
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
}
