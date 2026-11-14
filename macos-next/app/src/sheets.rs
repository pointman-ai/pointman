//! New Thread (⌘N), New Channel (⌥⌘N) and New Direct Message (⇧⌘N), keys.toml's `new.*`: the Mac app's NewThreadSheet,
//! NewChannelSheet and NewDMSheet (Sheets.swift), each a sheet over the window that writes to the board.
//!
//! - New Thread: its Title, then its text (Tab and ⇧Tab between them; Return in the title goes to the text, Return in
//!   the text breaks the line), posted in the open channel, else the first channel that isn't a DM. ⌘↩ posts once
//!   there's a title. Its files (dd-files, VEL-102): Attach Files…, a drop on the sheet, or ⌘V in its text, each a chip
//!   going up at once as the reply box's do (Swift's PendingChip), × to take one off; Post waits while one goes up,
//!   and the first post names them. Esc puts it away and keeps what's typed and its files for the next ⌘N (Swift's
//!   keepsDraft and keepsDraftFiles); posting clears it.
//! - New Channel: Name and Topic (Tab between them). Return creates it, and does nothing while the name is blank.
//! - New Direct Message: a field narrows everyone but you by name or @handle, people and agents first, then robots;
//!   ↑↓ pick and Return opens the DM with them (the one you have, else a new one).
//!
//! - Sign in (VEL-44): with `[board] url` set and no token kept for it, main.rs puts it up at launch, over the fixture.
//!   It says where a pairing link comes from; ⌘V pastes one and Return (or Sign in) trades its code for Next's own
//!   token (next-live's sign_in.rs), kept in Next's Keychain item. The board opens at the next launch: the sheet says
//!   "Signed in: quit and open Next again". A link it won't take, or core's refusal, is said under the field.
//!
//! As in Swift, each waits for core's answer, then closes and opens what it made. A refusal keeps the sheet open with
//! what you typed and core's words under it. Every key is the sheet's while it's up (⌘V and the other editing keys
//! go to its field, ⌘Q quits).
//!
//! A child module of root.rs, so it reaches the window's own fields.

use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use gpui::{AnyElement, Context, Entity, Focusable, FontWeight, Rgba, Window, div, prelude::*, rems};
use next_reply::looks;
use next_theme::tokens::{Fill, Radius, Space, TypeStyle, alpha, pt};
use next_board::{Attachment, Member, Outgoing, Source, pb};
use next_live::sign_in;
use next_theme::{Palette, palette};
use next_ui::accesskit::{Action as A11yAction, ActionData, ActionRequest, Node, NodeId, Role};
use next_ui::text_input::{Changed, PastedFiles, PastedImage, TextInput};
use next_ui::track;

use super::{Area, Root};
use crate::sidebar::Place;

/// the sheets' node ids: 68_000 to 68_999
pub const A_SHEET: u64 = 68_000;
/// its fields, in Tab's order: A_SHEET_FIELD0 + the field's place for the first two, then A_SHEET_FIELD2 on (`field_node`)
pub const A_SHEET_FIELD0: u64 = 68_001;
/// VEL-105 step 6b: the third field on (Edit how it runs has nine), past the buttons' ids: 68_010 to 68_019
pub const A_SHEET_FIELD2: u64 = 68_010;

/// Field `i`'s node: the first two at A_SHEET_FIELD0, the rest from A_SHEET_FIELD2, so none takes a button's id.
pub fn field_node(i: usize) -> u64 {
    if i < 2 { A_SHEET_FIELD0 + i as u64 } else { A_SHEET_FIELD2 + (i - 2) as u64 }
}

/// The field a node is, if it's one.
pub fn field_of(id: u64) -> Option<usize> {
    match id {
        _ if (A_SHEET_FIELD0..A_SHEET_FIELD0 + 2).contains(&id) => Some((id - A_SHEET_FIELD0) as usize),
        _ if (A_SHEET_FIELD2..A_SHEET_FIELD2 + 10).contains(&id) => Some((id - A_SHEET_FIELD2) as usize + 2),
        _ => None,
    }
}

#[cfg(test)]
mod field_ids {
    use super::*;

    /// VEL-105 step 6b: twelve fields (Edit how it runs has nine) take none of the sheet's own ids, none twice, all
    /// below the chips'; each reads back as its field, and the sheet's own ids as none.
    #[test]
    fn fields_take_none_of_the_sheets_own_ids() {
        let own = [A_SHEET, A_SHEET_WHERE, A_SHEET_NOTE, A_SHEET_ERROR, A_SHEET_CANCEL, A_SHEET_GO, A_SHEET_ROBOTS];
        let ids: Vec<u64> = (0..12).map(field_node).collect();
        assert_eq!((ids[0], ids[1], ids[2]), (A_SHEET_FIELD0, A_SHEET_FIELD0 + 1, A_SHEET_FIELD2), "the first two kept theirs");
        let mut once = ids.clone();
        once.sort();
        once.dedup();
        assert_eq!(once.len(), ids.len(), "none twice: {ids:?}");
        for (i, id) in ids.iter().enumerate() {
            assert!(!own.contains(id) && *id < A_SHEET_CHIP0, "field {i}: {id}");
            assert_eq!(field_of(*id), Some(i));
        }
        for id in own {
            assert_eq!(field_of(id), None, "{id}");
        }
    }
}
/// New Thread's "Post in #channel"
pub const A_SHEET_WHERE: u64 = 68_003;
/// New Thread's Attach Files… (Sign in's word under its field)
pub const A_SHEET_NOTE: u64 = 68_004;
/// core's refusal
pub const A_SHEET_ERROR: u64 = 68_005;
pub const A_SHEET_CANCEL: u64 = 68_006;
/// Post, Create
pub const A_SHEET_GO: u64 = 68_007;
/// New DM's Robots heading
pub const A_SHEET_ROBOTS: u64 = 68_008;
/// New Thread's files: A_SHEET_CHIP0 + the chip's place, its × A_SHEET_CHIP_CLEAR0 + the place
pub const A_SHEET_CHIP0: u64 = 68_020;
pub const A_SHEET_CHIP_CLEAR0: u64 = 68_060;
const CHIPS: usize = 40;
/// New DM's rows: A_SHEET_ROW0 + the row's place
pub const A_SHEET_ROW0: u64 = 68_100;
pub const A_SHEET_END: u64 = 69_000;
const ROWS: usize = (A_SHEET_END - A_SHEET_ROW0) as usize;

/// A sheet as macOS 26 draws a SwiftUI `.sheet`: on the system's sheet colour, with 26 pt corners and no edge.
pub(crate) fn sheet_card(p: &Palette) -> gpui::Div {
    div().relative().flex().flex_col().rounded(pt(looks::SHEET_RADIUS)).bg(looks::sheet_fill(p)).shadow_lg()
}

/// The window dimmed, as macOS dims it under a sheet, with `sheet` in its middle.
pub(crate) fn over_window(p: &Palette, sheet: impl IntoElement) -> gpui::Div {
    div().absolute().top_0().left_0().size_full().flex().justify_center().items_center().bg(looks::sheet_scrim(p)).child(sheet)
        .children(crate::terminals::Terminals::cover())
}

/// New Thread's Post in: a channel by its name with its #, a DM by its title (`Channel.title`, as the picker lists them)
fn place_name(c: &next_board::Channel) -> String {
    if next_board::is_dm(c) { next_board::title(c) } else { format!("#{}", next_board::title(c)) }
}

/// What the sheet makes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Thread,
    Channel,
    Dm,
    /// Next's sign-in to `[board] url` (VEL-44), with a pairing link
    SignIn,
    /// a thread's new title (VEL-104; thread_writes.rs), as Swift's "Rename thread" alert: the thread in `Sheet::thread`
    Rename,
    /// dd-files (VEL-102): a secret's store form (secret_form.rs), as Swift's SecretSheet: its value, drawn as dots, and
    /// who else may use it; the secret in `Sheet::secret`
    Secret,
    /// VEL-103: an extension's credential form (secret_form.rs), as SecretSheet's form mode: a label when its item has
    /// one, the value (dots) checked against its pattern, who else may use it; the form in `Sheet::secret`'s `form`
    Credential,
    /// VEL-105 step 6: words a profile keeps (profile_sheets.rs), as ProfileView's Description editor: one text, its
    /// count under it, Save; what it changes in `Sheet::words`
    Words,
    /// VEL-105 step 6b: an agent's Edit how it runs (profile_sheets.rs), as AgentSettingsEditor: its nine rows, the
    /// choices turned with ←→ or Space; whose in `Sheet::agent_form`
    Agent,
}

impl Kind {
    /// keys.toml's action for it
    pub fn of(action: &str) -> Option<Kind> {
        match action {
            "new.thread" => Some(Kind::Thread),
            "new.channel" => Some(Kind::Channel),
            "new.dm" => Some(Kind::Dm),
            _ => None,
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Kind::Thread => "New thread",
            Kind::Channel => "New channel",
            Kind::Dm => "Message someone",
            Kind::SignIn => "Sign in",
            Kind::Rename => "Rename thread",
            Kind::Secret => "Add a secret",
            Kind::Credential => "Add a credential",
            Kind::Words => "Description",
            Kind::Agent => "How it runs",
        }
    }
}

/// What the sign-in sheet says once the token is kept: the board opens at the next launch.
pub const SIGNED_IN: &str = "Signed in: quit and open Next again";

/// Signing in to `[board] url` while the sheet is [`Kind::SignIn`].
pub struct SignIn {
    /// `[board] url`
    pub board: String,
    /// this Mac's name, its Keychain and the network (a stand-in in tests)
    pub here: Arc<dyn sign_in::Here>,
    /// Sign in was asked for: waiting for core's answer
    pub busy: bool,
    /// signed in: Next's token is kept
    pub done: bool,
}

/// A click from the accessibility tree, done on the next frame: it moves the keys, so it waits for the window.
#[derive(Clone, Debug, PartialEq)]
pub enum Deferred {
    Go,
    Cancel,
    /// New Thread's Attach Files…: the file picker
    Attach,
    /// New DM: the DM with this handle
    Open(String),
    /// the keys to this field
    Field(usize),
}

/// The sheet while it's up.
pub struct Sheet {
    pub kind: Kind,
    /// New Thread: where it's posted (the open channel, else the first that isn't a DM); None: nowhere to post
    pub channel: Option<String>,
    /// its fields, in Tab's order: Title and the text; Name and Topic; who it's with
    pub fields: Vec<Entity<TextInput>>,
    /// the field with the keys
    pub at: usize,
    /// New DM: the row picked, by handle; None: the first
    pub picked: Option<String>,
    /// New Thread: Post in's list of channels is open
    pub picking: bool,
    /// core's refusal of the last try, until the next
    pub error: Option<String>,
    /// the reply box had the keys: Esc gives them back to it
    pub typing: bool,
    pub deferred: Option<Deferred>,
    /// Sign in: the board and how it's going; None for the others
    pub sign_in: Option<SignIn>,
    /// Rename: the thread it renames
    pub thread: Option<String>,
    /// New Thread: its files, each going up from when it was added
    pub files: Vec<SheetFile>,
    /// dd-files: a secret's store form: the secret it stores (secret_form.rs)
    pub secret: Option<super::secret_form::Asked>,
    /// VEL-105 step 6: a words sheet: what it changes and what was there (profile_sheets.rs)
    pub words: Option<super::profile_sheets::Wanted>,
    /// VEL-105 step 6b: Edit how it runs: whose, as it was, and its choices (profile_sheets.rs)
    pub agent_form: Option<super::profile_sheets::AgentSheet>,
    /// a timer draws the chips again while one goes up
    pub watching: bool,
}

/// One of New Thread's files: a chip.
#[derive(Clone)]
pub struct SheetFile {
    pub id: u64,
    pub file: Attachment,
    /// its upload (`Board::start_upload`, for no thread yet); None where the board takes files as it posts
    pub ticket: Option<u64>,
    /// a pasted picture, drawn on its chip
    pub preview: Option<Arc<gpui::Image>>,
}

static NEXT_FILE: AtomicU64 = AtomicU64::new(1);

thread_local! {
    /// New Thread's title and text when Esc put it away: there again at the next ⌘N (Swift's keepsDraft, for as long as
    /// the app runs); posting clears it
    static DRAFT: RefCell<(String, String)> = RefCell::default();
    /// and its files, still going up (Swift's keepsDraftFiles)
    static DRAFT_FILES: RefCell<Vec<SheetFile>> = RefCell::default();
}

fn is_robot(m: &Member) -> bool {
    m.kind.as_known() == Some(pb::member::Kind::KIND_ROBOT)
}

/// Who New DM lists for what's typed (Swift's `people`): everyone but you whose name or handle has it (an @ or not),
/// people and agents first, then robots.
pub fn people(members: &[Member], me: &str, query: &str) -> Vec<Member> {
    let q = query.trim().to_lowercase();
    let q = q.trim_matches('@');
    let hits = members
        .iter()
        .filter(|m| m.handle != me && (q.is_empty() || m.name.to_lowercase().contains(q) || m.handle.contains(q)))
        .cloned();
    let (robots, others): (Vec<Member>, Vec<Member>) = hits.partition(is_robot);
    others.into_iter().chain(robots).collect()
}

/// keys.toml's spelling of the keys a sheet's field takes for editing, with ⌘
fn editing(key: &str) -> bool {
    matches!(key, "a" | "c" | "v" | "x" | "z")
}

impl Root {
    /// ⌘N, ⌥⌘N, ⇧⌘N: the sheet over the window, the keys in its first field.
    pub(super) fn open_sheet(&mut self, kind: Kind, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let typing = self.reply.focus_handle(cx).is_focused(window) || self.sheet.as_ref().is_some_and(|s| s.typing);
        // (another sheet from the menu over New Thread: its words are kept, as Esc keeps them)
        if self.sheet.as_ref().is_some_and(|s| s.kind == Kind::Thread) {
            let v = self.sheet_values(cx);
            DRAFT.with(|d| *d.borrow_mut() = (v[0].clone(), v[1].clone()));
            let files = self.sheet.as_ref().map(|s| s.files.clone()).unwrap_or_default();
            DRAFT_FILES.with(|d| *d.borrow_mut() = files);
        }
        let field = |cx: &mut Context<Self>, placeholder: &str, lines: usize| {
            cx.new(|cx| if lines > 1 { TextInput::multiline(cx, placeholder, lines).plain() } else { TextInput::new(cx, placeholder).plain().prompt(looks::prompt) })
        };
        let fields = match kind {
            Kind::Thread => vec![field(cx, "Title", 1), field(cx, "What's it about? @mention people or agents", 8)],
            Kind::Channel => vec![field(cx, "e.g. thumbnails", 1), field(cx, "What it's for (optional)", 1)],
            Kind::Dm => vec![field(cx, "Name or @handle", 1)],
            Kind::SignIn => vec![field(cx, "pointman://pair?url=…&code=…", 1)],
            Kind::Rename => vec![field(cx, "Title", 1)],
            // dd-files: its value drawn as dots (a SecureField), then who else may use it
            Kind::Secret => vec![cx.new(|cx| TextInput::new(cx, "Value").plain().prompt(looks::prompt).masked()), field(cx, "@handles, e.g. @boardsmith", 1)],
            // VEL-103: its form's own fields replace these as it opens (secret_form.rs)
            Kind::Credential => vec![cx.new(|cx| TextInput::new(cx, "Value").plain().prompt(looks::prompt).masked()), field(cx, "@handles, e.g. @boardsmith", 1)],
            // VEL-105 step 6: Swift's TextEditor has no placeholder; what's there now is put in as it opens
            Kind::Words => vec![field(cx, "", 8)],
            // VEL-105 step 6b: Machine, Folder, App, Model, Tools, Keep its session open and the three limits, filled as
            // the sheet opens (profile_sheets.rs)
            Kind::Agent => ["", "~/Documents/project", "", "its default", "", "", "0", "0", "0"].iter().map(|ph| field(cx, ph, 1)).collect(),
        };
        let channel = match kind {
            Kind::Thread => self.sheet_channel(),
            _ => None,
        };
        let mut files = vec![];
        if kind == Kind::Thread {
            let (title, text) = DRAFT.with(|d| d.borrow().clone());
            fields[0].update(cx, |f, cx| f.set_text(&title, cx));
            fields[1].update(cx, |f, cx| f.set_text(&text, cx));
            files = DRAFT_FILES.with(|d| std::mem::take(&mut *d.borrow_mut()));
            // ⌘V in its text: a picture, or files copied in Finder, a chip each, as the reply box takes them (the
            // tests' paste is the clipboard's alone, never the machine's Finder copy)
            if !cfg!(test) {
                fields[1].update(cx, |f, _| f.set_file_paste(Some(next_ui::pasteboard::file_paths)));
            }
            cx.subscribe(&fields[1], |r: &mut Root, _, e: &PastedFiles, cx| r.sheet_attach_paths(&e.0, cx)).detach();
            cx.subscribe(&fields[1], |r: &mut Root, _, e: &PastedImage, cx| r.sheet_pasted(e, cx)).detach();
        }
        if kind == Kind::Dm {
            // what's typed picks the first again (Swift's onChange of the query)
            cx.subscribe(&fields[0], |r: &mut Root, _, _: &Changed, cx| {
                if let Some(s) = r.sheet.as_mut() {
                    s.picked = None;
                }
                cx.notify();
            })
            .detach();
        }
        window.focus(&fields[0].focus_handle(cx));
        self.refs = None;
        self.status.clear();
        let going = !files.is_empty();
        self.sheet = Some(Sheet { kind, channel, fields, at: 0, picked: None, picking: false, error: None, typing, deferred: None, sign_in: None, thread: None, files, watching: false, secret: None, words: None, agent_form: None });
        if going {
            self.sheet_watch_uploads(cx);
        }
        cx.notify();
        true
    }

    // ---- New Thread's files (dd-files, VEL-102)

    /// Files dropped on the sheet, picked, or copied in Finder and pasted: a chip each, going up at once. One it can't
    /// take (gone, a folder) says why under the fields; the others are added.
    pub fn sheet_attach_paths(&mut self, paths: &[PathBuf], cx: &mut Context<Self>) {
        if !self.sheet.as_ref().is_some_and(|s| s.kind == Kind::Thread) {
            return;
        }
        let mut wrong = vec![];
        for p in paths {
            let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| p.display().to_string());
            match next_reply::attachment(p, &name) {
                Ok(file) => self.sheet_add_file(file, None, cx),
                Err(why) => wrong.push(format!("couldn't attach {name}: {why}")),
            }
        }
        if let Some(s) = self.sheet.as_mut() {
            s.error = (!wrong.is_empty()).then(|| wrong.join("; "));
        }
        cx.notify();
    }

    /// A picture pasted in its text: a chip, named as the reply box names one.
    fn sheet_pasted(&mut self, e: &PastedImage, cx: &mut Context<Self>) {
        let ext = match e.0.format {
            gpui::ImageFormat::Jpeg => "jpg",
            gpui::ImageFormat::Webp => "webp",
            gpui::ImageFormat::Gif => "gif",
            _ => "png",
        };
        let n = self.sheet.as_ref().map_or(0, |s| s.files.len()) + 1;
        let bytes: Arc<[u8]> = Arc::from(e.0.bytes.as_slice());
        let file = Attachment { name: format!("pasted-image-{n}.{ext}"), mime: e.0.format.mime_type().into(), bytes: e.0.bytes.len(), source: Source::Bytes(bytes) };
        let preview = Arc::new(gpui::Image::from_bytes(e.0.format, e.0.bytes.clone()));
        self.sheet_add_file(file, Some(preview), cx);
    }

    fn sheet_add_file(&mut self, file: Attachment, preview: Option<Arc<gpui::Image>>, cx: &mut Context<Self>) {
        // it starts going up now, as the Mac's does, for a thread not made yet
        let ticket = self.board.borrow_mut().start_upload("", &file);
        let Some(s) = self.sheet.as_mut() else { return };
        s.files.push(SheetFile { id: NEXT_FILE.fetch_add(1, Ordering::Relaxed), file, ticket, preview });
        if ticket.is_some() {
            self.sheet_watch_uploads(cx);
        }
        cx.notify();
    }

    /// Its chip's ×: its upload stops, and it's off the thread.
    pub fn sheet_remove_file(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(s) = self.sheet.as_mut() else { return };
        for f in s.files.iter().filter(|f| f.id == id) {
            if let Some(t) = f.ticket {
                self.board.borrow_mut().cancel_upload(t);
            }
        }
        s.files.retain(|f| f.id != id);
        s.error = None;
        cx.notify();
    }

    /// Attach Files…: the file picker, any number.
    fn sheet_choose(&mut self, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(gpui::PathPromptOptions { files: true, directories: false, multiple: true, prompt: None });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = picked.await {
                let _ = this.update(cx, |r, cx| r.sheet_attach_paths(&paths, cx));
            }
        })
        .detach();
    }

    /// Whether one of its files is still going up: Post waits for it (Swift's `uploading`).
    pub fn sheet_uploading(&self) -> bool {
        let Some(s) = &self.sheet else { return false };
        let b = self.board.borrow();
        s.files.iter().any(|f| f.ticket.and_then(|t| b.upload_state(t)).is_some_and(|u| u.going()))
    }

    /// While a file goes up, its chip is drawn again every 200 ms, as the reply box's are.
    fn sheet_watch_uploads(&mut self, cx: &mut Context<Self>) {
        let Some(s) = self.sheet.as_mut().filter(|s| !s.watching) else { return };
        s.watching = true;
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(std::time::Duration::from_millis(200)).await;
                let more = this
                    .update(cx, |r, cx| {
                        let more = r.sheet_uploading();
                        cx.notify();
                        if !more && let Some(s) = r.sheet.as_mut() {
                            s.watching = false;
                        }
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

    /// The sign-in sheet for `board` (`[board] url`), the keys in its link field; the status line keeps saying it isn't
    /// signed in. main.rs puts it up at launch while Next has no token for the board.
    pub fn open_sign_in(&mut self, board: String, here: Arc<dyn sign_in::Here>, window: &mut Window, cx: &mut Context<Self>) {
        let status = std::mem::take(&mut self.status);
        self.open_sheet(Kind::SignIn, window, cx);
        self.status = status;
        if let Some(s) = self.sheet.as_mut() {
            s.sign_in = Some(SignIn { board, here, busy: false, done: false });
        }
    }

    /// The sheet's title: its kind's, and Sign in's board.
    pub fn sheet_title(&self) -> String {
        match self.sheet.as_ref().and_then(|s| s.sign_in.as_ref()) {
            Some(i) => format!("Sign in to {}", next_live::test_board::host(&i.board).unwrap_or_else(|| i.board.clone())),
            // dd-tasks: the Rename sheet names what it renames (sidebar_menu.rs)
            None => self
                .sheet
                .as_ref()
                .map(|s| match (s.kind, s.thread.as_deref()) {
                    (Kind::Rename, Some(t)) if t.starts_with("ch_") => "Rename channel".to_string(),
                    (Kind::Rename, Some(t)) if t.starts_with("group:") => "Rename group".to_string(),
                    // dd-files: who asked for it (SecretSheet's title)
                    (Kind::Secret, _) if s.secret.as_ref().is_some_and(|a| a.by.is_some()) => {
                        format!("For @{}", s.secret.as_ref().and_then(|a| a.by.clone()).unwrap_or_default())
                    }
                    // VEL-105 step 6: what it changes (profile_sheets.rs)
                    (Kind::Words, _) => self.words_title(),
                    (Kind::Agent, _) => self.agent_title(),
                    // VEL-103: the form it is (Swift's credential button: Add a Claude account)
                    (Kind::Credential, _) => match s.secret.as_ref().and_then(|a| a.form.as_ref()) {
                        Some(f) => format!("Add a {}", f.form.title),
                        None => s.kind.title().to_string(),
                    },
                    _ => s.kind.title().to_string(),
                })
                .unwrap_or_default(),
        }
    }

    /// Sign in's line under the field: waiting for core, or signed in.
    fn sign_in_note(&self) -> Option<&'static str> {
        let i = self.sheet.as_ref()?.sign_in.as_ref()?;
        if i.done {
            Some(SIGNED_IN)
        } else if i.busy {
            Some("Signing in…")
        } else {
            None
        }
    }

    /// Sign in: reads the link, then trades its code for Next's token off the main thread. A link it won't take is said
    /// at once; core's answer comes back to [`Root::signed_in`].
    fn sign_in_go(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let link = self.sheet_values(cx).into_iter().next().unwrap_or_default();
        let Some(s) = self.sheet.as_mut() else { return };
        let Some(i) = s.sign_in.as_mut() else { return };
        let link = match sign_in::parse(&link, &i.board) {
            Ok(link) => link,
            Err(why) => {
                s.error = Some(why);
                cx.notify();
                return;
            }
        };
        i.busy = true;
        s.error = None;
        let (board, here) = (i.board.clone(), i.here.clone());
        cx.spawn_in(window, async move |this, cx| {
            let done = cx.background_executor().spawn(async move { sign_in::redeem(&link, &board, &*here) }).await;
            let _ = this.update_in(cx, |r, _, cx| r.signed_in(done, cx));
        })
        .detach();
        cx.notify();
    }

    /// Core's answer to Sign in: signed in (the sheet and the status line say to open Next again), or its refusal under
    /// the field, the link kept to try again.
    pub fn signed_in(&mut self, done: Result<(), String>, cx: &mut Context<Self>) {
        if done.is_ok() {
            // a board that was signed out takes the new token and carries on (signed_out.rs); else Next opens again
            self.status = if self.signed_in_again() { super::signed_out::SIGNED_IN_AGAIN } else { SIGNED_IN }.into();
        }
        if let Some(s) = self.sheet.as_mut().filter(|s| s.kind == Kind::SignIn) {
            if let Some(i) = s.sign_in.as_mut() {
                i.busy = false;
                i.done = done.is_ok();
            }
            s.error = done.err();
        }
        cx.notify();
    }

    /// Where New Thread posts: the open channel (a DM too), else the first channel that isn't a DM (Swift's
    /// `currentChannel`).
    fn sheet_channel(&self) -> Option<String> {
        if let Place::Channel(id) = &self.place {
            return Some(id.clone());
        }
        self.board.borrow().channels().iter().find(|c| !next_board::is_dm(c)).map(|c| c.id.clone())
    }

    /// What's in the sheet's fields now.
    pub fn sheet_values(&self, cx: &gpui::App) -> Vec<String> {
        self.sheet.as_ref().map(|s| s.fields.iter().map(|f| f.read(cx).value().to_string()).collect()).unwrap_or_default()
    }

    /// New DM's rows for what's typed.
    pub fn sheet_people(&self, cx: &gpui::App) -> Vec<Member> {
        let Some(s) = self.sheet.as_ref().filter(|s| s.kind == Kind::Dm) else { return vec![] };
        let b = self.board.borrow();
        people(&b.members(), &b.me(), s.fields[0].read(cx).value())
    }

    /// New DM's row picked: the one ↑↓ went to, else the first.
    pub fn sheet_picked(&self, cx: &gpui::App) -> Option<Member> {
        let list = self.sheet_people(cx);
        let picked = self.sheet.as_ref().and_then(|s| s.picked.clone());
        picked.and_then(|h| list.iter().find(|m| m.handle == h).cloned()).or_else(|| list.first().cloned())
    }

    /// Whether Post or Create would go now (Swift's canPost, and Create's disabled while the name is blank).
    pub fn sheet_can_go(&self, cx: &gpui::App) -> bool {
        let Some(s) = &self.sheet else { return false };
        let v = self.sheet_values(cx);
        match s.kind {
            Kind::Thread => s.channel.is_some() && !v[0].trim().is_empty() && !self.sheet_uploading(),
            Kind::Channel => !v[0].trim().is_empty(),
            Kind::Dm => self.sheet_picked(cx).is_some(),
            Kind::SignIn => s.sign_in.as_ref().is_some_and(|i| !i.busy && !i.done) && !v[0].trim().is_empty(),
            Kind::Rename => !v[0].trim().is_empty(),
            Kind::Secret => !v[0].is_empty() && !s.secret.as_ref().is_some_and(|a| a.busy),
            Kind::Credential => self.credential_ready(&v),
            Kind::Words => self.words_ready(&v),
            Kind::Agent => self.agent_ready(&v),
        }
    }

    /// Puts the sheet away; the keys go back where they were (the reply box, if it had them). New Thread's words are
    /// kept for the next ⌘N.
    pub fn close_sheet(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let values = self.sheet_values(cx);
        let Some(s) = self.sheet.take() else { return };
        if s.kind == Kind::Thread {
            DRAFT.with(|d| *d.borrow_mut() = (values[0].clone(), values[1].clone()));
            DRAFT_FILES.with(|d| *d.borrow_mut() = s.files.clone());
        }
        if s.typing {
            self.reply.update(cx, |b, cx| b.focus(cx));
        } else {
            window.focus(&self.focus);
        }
        cx.notify();
    }

    /// The keys to field `at`.
    fn sheet_field(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = self.sheet.as_mut() else { return };
        let Some(f) = s.fields.get(at).cloned() else { return };
        s.at = at;
        window.focus(&f.focus_handle(cx));
        cx.notify();
    }

    /// Post, Create, or New DM's Return: sends it and waits for core's answer. Made: the sheet closes and what it made
    /// opens (a thread in its channel, a channel or a DM with its list). Refused: the sheet stays, with core's words.
    pub fn sheet_go(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.sheet_can_go(cx) {
            return;
        }
        let Some(s) = &self.sheet else { return };
        let (kind, channel, sheet_files) = (s.kind, s.channel.clone(), s.files.clone());
        if kind == Kind::SignIn {
            return self.sign_in_go(window, cx);
        }
        if kind == Kind::Rename {
            return self.rename_go(window, cx);
        }
        if kind == Kind::Secret {
            return self.secret_go(window, cx);
        }
        if kind == Kind::Credential {
            return self.credential_go(window, cx);
        }
        if kind == Kind::Words {
            return self.words_go(window, cx);
        }
        if kind == Kind::Agent {
            return self.agent_go(window, cx);
        }
        let v = self.sheet_values(cx);
        let made = match kind {
            Kind::Thread => {
                let channel = channel.unwrap_or_default();
                let files: Vec<Attachment> = sheet_files.iter().map(|f| f.file.clone()).collect();
                // their uploads, in their order: none where the board takes files as it posts
                let tickets: Vec<u64> = sheet_files.iter().map_while(|f| f.ticket).collect();
                let tickets = if tickets.len() == files.len() { tickets } else { vec![] };
                let out = Outgoing { text: v[1].trim().to_string(), files, ..Default::default() };
                let made = self.board.borrow_mut().start_thread_with(&channel, v[0].trim(), &out, &tickets);
                made.map(|t| (channel, Some(t.id)))
            }
            Kind::Channel => {
                let topic = Some(v[1].as_str()).filter(|t| !t.is_empty());
                let made = self.board.borrow_mut().create_channel(&v[0], topic);
                made.map(|c| (c.id, None))
            }
            Kind::Dm => {
                let handle = self.sheet_picked(cx).map(|m| m.handle).unwrap_or_default();
                let made = self.board.borrow_mut().open_dm(&handle);
                made.map(|c| (c.id, None))
            }
            Kind::SignIn | Kind::Rename | Kind::Secret | Kind::Credential | Kind::Words | Kind::Agent => return,
        };
        match made {
            Ok((channel, thread)) => {
                if kind == Kind::Thread {
                    DRAFT.with(|d| *d.borrow_mut() = Default::default());
                }
                self.sheet = None;
                window.focus(&self.focus);
                self.refresh_rows();
                match thread {
                    Some(t) if self.open_thread_found(&t) => self.area = Area::Thread,
                    _ => {
                        self.open_channel_by_id(&channel);
                        self.area = Area::List;
                    }
                }
            }
            Err(why) => {
                if let Some(s) = self.sheet.as_mut() {
                    s.error = Some(why);
                }
            }
        }
        cx.notify();
    }

    /// New Thread's Post in: the thread goes to channel `id`; the list closes.
    fn sheet_pick(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(s) = self.sheet.as_mut() {
            s.channel = Some(id.to_string());
            s.picking = false;
        }
        cx.notify();
    }

    /// New DM's ↑↓: the next (1) or previous (-1) person in the list, from the one picked (Swift's `move`).
    fn sheet_move(&mut self, by: i32, cx: &mut Context<Self>) {
        let list: Vec<String> = self.sheet_people(cx).into_iter().map(|m| m.handle).collect();
        let here = self.sheet_picked(cx).and_then(|m| list.iter().position(|h| *h == m.handle));
        let Some(s) = self.sheet.as_mut() else { return };
        if list.is_empty() {
            return;
        }
        let to = (here.unwrap_or(0) as i32 + by).clamp(0, list.len() as i32 - 1) as usize;
        s.picked = Some(list[to].clone());
        cx.notify();
    }

    /// A key while a sheet is up: Some(true) it's the sheet's, Some(false) it goes on to the field with the keys (what
    /// you type, the editing keys, ⌘Q), and nothing under the sheet acts on it.
    pub(super) fn sheet_key(&mut self, ks: &gpui::Keystroke, window: &mut Window, cx: &mut Context<Self>) -> Option<bool> {
        let s = self.sheet.as_ref()?;
        let (kind, at, n, picking) = (s.kind, s.at, s.fields.len(), s.picking);
        // VEL-103: a credential whose label comes first: Return there goes on to the value, as Swift's label field does
        let label_first = s.secret.as_ref().and_then(|a| a.form.as_ref()).is_some_and(|f| f.form.asks_label());
        let field = s.fields.get(at).cloned()?;
        // Return and Esc belong to the input method while it composes
        if field.read(cx).is_composing() {
            return Some(false);
        }
        let m = &ks.modifiers;
        let plain = m.number_of_modifiers() == 0;
        let shift = m.shift && m.number_of_modifiers() == 1;
        let cmd = m.platform && m.number_of_modifiers() == 1;
        // VEL-105 step 6b: How it runs' choices turn with ←→ and Space, and take nothing typed
        if kind == Kind::Agent && next_board::agent_profiles::FORM_CHOICES.contains(&at) && !m.platform {
            match ks.key.as_str() {
                "left" if plain => {
                    self.agent_cycle(at, -1, cx);
                    return Some(true);
                }
                "right" | "space" if plain => {
                    self.agent_cycle(at, 1, cx);
                    return Some(true);
                }
                "tab" | "escape" | "enter" => {}
                _ => return Some(true),
            }
        }
        match ks.key.as_str() {
            // Post in's list open: Esc closes it, as a pop-up button's menu
            "escape" if plain && picking => {
                if let Some(s) = self.sheet.as_mut() {
                    s.picking = false;
                }
                cx.notify();
            }
            "escape" if plain => self.close_sheet(window, cx),
            "tab" if plain => self.sheet_field((at + 1) % n, window, cx),
            "tab" if shift => self.sheet_field((at + n - 1) % n, window, cx),
            "enter" if cmd && matches!(kind, Kind::Thread | Kind::Words | Kind::Agent) => self.sheet_go(window, cx),
            "enter" if plain => match (kind, at) {
                (Kind::Thread, 0) => self.sheet_field(1, window, cx),
                (Kind::Credential, 0) if label_first => self.sheet_field(1, window, cx),
                // VEL-105 step 6: a words sheet's Return breaks the line too (⌘↩ saves, as Swift's Save)
                (Kind::Thread, _) | (Kind::Words, _) => {
                    let sel = field.read(cx).selection();
                    field.update(cx, |f, cx| f.replace_range(sel, "\n", cx));
                }
                _ => self.sheet_go(window, cx),
            },
            "down" if plain && kind == Kind::Dm => self.sheet_move(1, cx),
            "up" if plain && kind == Kind::Dm => self.sheet_move(-1, cx),
            k if m.platform => return Some(!(cmd && (editing(k) || k == "q")) && !(m.shift && m.platform && m.number_of_modifiers() == 2 && k == "z")),
            _ if m.control => return Some(true),
            _ => return Some(false),
        }
        Some(true)
    }

    /// Done on the next frame: a click from the tree.
    pub(super) fn sheet_deferred(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = self.sheet.as_mut().and_then(|s| s.deferred.take()) else { return };
        match d {
            Deferred::Go => self.sheet_go(window, cx),
            Deferred::Cancel => self.close_sheet(window, cx),
            Deferred::Attach => self.sheet_choose(cx),
            Deferred::Open(handle) => {
                if let Some(s) = self.sheet.as_mut() {
                    s.picked = Some(handle);
                }
                self.sheet_go(window, cx);
            }
            Deferred::Field(at) => self.sheet_field(at, window, cx),
        }
    }

    /// The sheet's go button: Post, Create, Sign in (Signing in… while it waits); None: New DM's rows go, and a
    /// sign-in that's done has nothing more to do.
    fn sheet_go_label(&self) -> Option<&'static str> {
        match self.sheet.as_ref()?.kind {
            Kind::Thread => Some("Post"),
            Kind::Channel => Some("Create"),
            Kind::Rename => Some("Save"),
            Kind::Secret if self.sheet.as_ref().and_then(|s| s.secret.as_ref()).is_some_and(|a| a.busy) => Some("Storing\u{2026}"),
            Kind::Secret => Some("Store"),
            Kind::Credential if self.sheet.as_ref().and_then(|s| s.secret.as_ref()).is_some_and(|a| a.busy) => Some("Adding\u{2026}"),
            Kind::Credential => Some("Add"),
            Kind::Words => Some("Save"),
            Kind::Agent => Some("Save"),
            Kind::Dm => None,
            Kind::SignIn => match self.sign_in_note() {
                Some(SIGNED_IN) => None,
                Some(_) => Some("Signing in…"),
                None => Some("Sign in"),
            },
        }
    }

    /// Cancel, or Close once a sign-in is done.
    fn sheet_cancel_label(&self) -> &'static str {
        if self.sign_in_note() == Some(SIGNED_IN) { "Close" } else { "Cancel" }
    }

    /// The sheet over the window, while it's up, as Sheets.swift draws New Thread, New Channel and New DM: a title3
    /// heading, the fields, then Cancel and the filled go button at the trailing edge.
    pub(super) fn sheet_element(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let s = self.sheet.as_ref()?;
        // a window that isn't key draws no focus ring (AppKit's fields): the field with the keys keeps its plain edge
        let active = window.is_window_active();
        let p = palette(cx).clone();
        let can = self.sheet_can_go(cx);
        let edge = looks::secondary(&p, 0.25);
        let caption = |text: String| div().text_size(TypeStyle::Caption.rems()).font_weight(FontWeight::MEDIUM).text_color(p.dim).child(text);
        // a rounded-border field (`.textFieldStyle(.roundedBorder)`): on the sheet's own colour, its edge the text at 5%,
        // the accent while it has the keys
        let boxed = |id: u64, f: &Entity<TextInput>, on: bool| {
            div()
                .relative()
                .px(pt(7.))
                .py(pt(4.))
                .rounded(pt(Radius::CHIP))
                .border_1()
                .border_color(if on && active { p.accent } else { looks::field_edge(&p) })
                .child(track(&self.rects, id))
                .child(f.clone())
        };
        // Cancel: a plain push button; the go button: the primary one, the highlight with the sky's colour on it
        // (Tokens.swift inkButton), its words grey while it can't go
        let button = |id: &'static str, node: u64, text: &str, primary: bool, on: bool| {
            div()
                .id(id)
                .relative()
                .px(pt(10.))
                .py(pt(3.))
                .rounded(pt(Radius::CHIP))
                .text_size(TypeStyle::Body.rems())
                .when(primary && on, |d| d.cursor_pointer().bg(p.highlight).text_color(p.top))
                // a disabled one: the text at 4% under its words in tertiary (245 on white, as Swift's Post)
                .when(primary && !on, |d| d.bg(Rgba { a: 0.04, ..p.text }).text_color(looks::tertiary(&p))) // vel63-token
                .when(!primary, |d| d.cursor_pointer().bg(looks::control_fill(&p)).text_color(p.text))
                .child(track(&self.rects, node))
                .child(text.to_string())
        };
        let mut body = div().flex().flex_col().gap(pt(if s.kind == Kind::Dm { Space::M } else { 14. })).p(pt(20.));
        body = body.child(div().text_size(TypeStyle::Title3.rems()).font_weight(FontWeight::BOLD).child(self.sheet_title()));
        match s.kind {
            Kind::Thread => {
                let channels = self.board.borrow().channels();
                let place = s.channel.as_ref().and_then(|id| channels.iter().find(|c| &c.id == id)).map(place_name);
                // Post in: Swift's Picker, a pop-up button with its label at the trailing edge of a column before it; a
                // click lists the channels under it, the one it's in ticked
                let mut popup = div()
                    .id("sheet-where")
                    .relative()
                    .min_w(pt(137.))
                    .flex()
                    .items_center()
                    .gap(pt(8.))
                    .pl(pt(12.))
                    .pr(pt(8.))
                    .py(pt(3.))
                    .rounded(pt(Radius::CHIP))
                    .bg(looks::control_fill(&p))
                    .cursor_pointer()
                    .child(track(&self.rects, A_SHEET_WHERE))
                    .child(div().flex_1().child(place.unwrap_or_else(|| "No channel".into())))
                    .child(next_reply::icons::symbol("chevron.up.chevron.down", TypeStyle::Caption.size(), p.text))
                    .on_click(cx.listener(|r, _, _, cx| {
                        if let Some(s) = r.sheet.as_mut() {
                            s.picking = !s.picking;
                        }
                        cx.notify();
                    }));
                if s.picking {
                    let picked = s.channel.clone();
                    let rows = channels.iter().enumerate().take(ROWS).map(|(pos, c)| {
                        let (id, on) = (c.id.clone(), picked.as_deref() == Some(c.id.as_str()));
                        div()
                            .id(("sheet-where-row", pos))
                            .relative()
                            .flex()
                            .items_center()
                            .gap(pt(6.))
                            .px(pt(8.))
                            .py(pt(2.))
                            .rounded(pt(5.))
                            .cursor_pointer()
                            .hover(|d| d.bg(p.accent).text_color(p.ink))
                            .child(track(&self.rects, A_SHEET_ROW0 + pos as u64))
                            .child(div().w(pt(12.)).flex_none().when(on, |d| d.child("\u{2713}")))
                            .child(place_name(c))
                            .on_click(cx.listener(move |r, _, _, cx| r.sheet_pick(&id, cx)))
                    });
                    let menu = div()
                        .id("sheet-where-menu")
                        .absolute()
                        .top(pt(26.))
                        .left_0()
                        .min_w_full()
                        .max_h(pt(300.))
                        .overflow_y_scroll()
                        .flex()
                        .flex_col()
                        .p(pt(5.))
                        .rounded(pt(8.))
                        .border_1()
                        .border_color(p.edge)
                        .bg(looks::sheet_fill(&p))
                        .shadow_md()
                        .occlude()
                        .children(rows)
                        .on_mouse_down_out(cx.listener(|r, _, _, cx| {
                            if let Some(s) = r.sheet.as_mut().filter(|s| s.picking) {
                                s.picking = false;
                                cx.notify();
                            }
                        }));
                    popup = popup.child(gpui::deferred(menu).with_priority(1));
                }
                let post_in = div()
                    .flex()
                    .items_center()
                    .gap(pt(9.))
                    .text_size(TypeStyle::Body.rems())
                    .child(div().w(pt(108.)).flex_none().flex().justify_end().child("Post in"))
                    .child(popup);
                body = body
                    .child(post_in)
                    // Sheets.swift:34 `.font(.title3)`: the app's title3 is semibold (Type.swift), prompt and words alike
                    .child(div().text_size(TypeStyle::Title3.rems()).font_weight(TypeStyle::Title3.weight())
                        .child(boxed(A_SHEET_FIELD0, &s.fields[0], s.at == 0)))
                    // the text: a text editor, 140 pt and its 6 pt padding each way, on the text background, its edge 25%
                    // grey; 12 pt further down than the stack's spacing, where Swift's empty suggestion lists sit
                    .child(
                        div().mt(pt(12.)).min_h(pt(152.)).flex().flex_col().child(
                            boxed(A_SHEET_FIELD0 + 1, &s.fields[1], s.at == 1)
                                .flex_1()
                                .bg(looks::text_field_fill(&p))
                                .border_color(if s.at == 1 && active { p.accent } else { edge }),
                        ),
                    )
                    // Attach Files… and "or drop them here", then a chip for each file (Sheets.swift:64)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(pt(Space::S))
                            .child(
                                button("sheet-attach", A_SHEET_NOTE, "", false, true)
                                    .flex()
                                    .items_center()
                                    .gap(pt(4.))
                                    .child(next_reply::icons::symbol("paperclip", TypeStyle::Body.size(), p.text))
                                    .child("Attach Files\u{2026}")
                                    .on_click(cx.listener(|r, _, _, cx| r.sheet_choose(cx))),
                            )
                            .child(caption("or drop them here".into())),
                    )
                    .when(!s.files.is_empty(), |d| {
                        let board = self.board.clone();
                        let chips = s.files.iter().take(CHIPS).enumerate().map(|(ix, f)| {
                            let id = f.id;
                            let up = f.ticket.and_then(|t| board.borrow().upload_state(t));
                            let nodes = (A_SHEET_CHIP0 + ix as u64, A_SHEET_CHIP_CLEAR0 + ix as u64);
                            let preview = f.preview.clone().map(Into::into);
                            next_reply::upload_chip::chip(("sheet-chip", ix), &f.file, preview, up.as_ref(), &p, &self.rects, nodes,
                                cx.listener(move |r, _, _, cx| r.sheet_remove_file(id, cx)))
                        });
                        d.child(div().flex().flex_row().flex_wrap().gap(pt(Space::S)).children(chips))
                    });
            }
            Kind::Channel => {
                // a form: each label at the trailing edge of its column, its field beside it
                let row = |label: &str, field: gpui::Div| {
                    div()
                        .flex()
                        .items_center()
                        .gap(pt(Space::S))
                        .child(div().w(pt(44.)).flex().flex_none().justify_end().text_size(TypeStyle::Body.rems()).child(label.to_string()))
                        .child(field.flex_1())
                };
                body = body
                    .child(row("Name", boxed(A_SHEET_FIELD0, &s.fields[0], s.at == 0)))
                    .child(row("Topic", boxed(A_SHEET_FIELD0 + 1, &s.fields[1], s.at == 1)));
            }
            Kind::Dm => {
                let list = self.sheet_people(cx);
                let picked = self.sheet_picked(cx).map(|m| m.handle);
                // a bordered list, at least 280 pt tall
                let mut rows = div()
                    .id("sheet-rows")
                    .flex()
                    .flex_col()
                    .p(pt(Space::XS))
                    .min_h(pt(280.))
                    .max_h(rems(20.))
                    .overflow_y_scroll()
                    .rounded(pt(Radius::CHIP))
                    .border_1()
                    .border_color(edge)
                    .bg(looks::text_field_fill(&p));
                let first_robot = list.iter().position(is_robot);
                for (pos, m) in list.iter().enumerate().take(ROWS) {
                    if Some(pos) == first_robot {
                        rows = rows.child(
                            div()
                                .relative()
                                .px(pt(Space::S))
                                .pt(pt(Space::S))
                                .pb(pt(2.))
                                .text_size(TypeStyle::Caption.rems())
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.dim)
                                .child(track(&self.rects, A_SHEET_ROBOTS))
                                .child("Robots"),
                        );
                    }
                    let on = picked.as_deref() == Some(m.handle.as_str());
                    let handle = m.handle.clone();
                    let detail = m.description.clone().filter(|d| !d.is_empty()).unwrap_or_else(|| format!("@{}", m.handle));
                    let agent = m.kind.as_known() == Some(pb::member::Kind::KIND_AGENT);
                    // a face, the name, who they are on up to two lines; the picked one in the highlight at Fill.chip
                    rows = rows.child(
                        div()
                            .id(("sheet-row", pos))
                            .relative()
                            .flex()
                            .items_center()
                            .gap(pt(10.))
                            .px(pt(Space::S))
                            .py(pt(4.))
                            .rounded(pt(Radius::CONTROL))
                            .cursor_pointer()
                            .when(on, |d| d.bg(alpha(p.highlight, Fill::CHIP)))
                            .child(track(&self.rects, A_SHEET_ROW0 + pos as u64))
                            .child(next_posts::post::face(&m.handle, &m.name, agent, 30., &p))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(pt(2.))
                                    .child(div().text_size(TypeStyle::Body.rems()).font_weight(FontWeight::MEDIUM).truncate().child(m.name.clone()))
                                    .child(caption(detail).line_clamp(2)),
                            )
                            .on_click(cx.listener(move |r, _, window, cx| {
                                if let Some(s) = r.sheet.as_mut() {
                                    s.picked = Some(handle.clone());
                                }
                                r.sheet_go(window, cx);
                            })),
                    );
                }
                if list.is_empty() {
                    rows = rows.child(div().p(pt(Space::M)).text_color(p.dim).child("Nobody matches"));
                }
                body = body.child(boxed(A_SHEET_FIELD0, &s.fields[0], true)).child(rows);
            }
            Kind::Rename => {
                body = body.child(boxed(A_SHEET_FIELD0, &s.fields[0], true));
            }
            // VEL-105 step 6b: How it runs' rows in three groups, each with its footer; a choice's box turns it on a
            // click (profile_sheets.rs)
            Kind::Agent => {
                use next_board::agent_profiles as ap;
                let row = |i: usize, cx: &mut Context<Self>| {
                    let choice = ap::FORM_CHOICES.contains(&i);
                    let field = div().flex_1().min_w_0().child(boxed(field_node(i), &s.fields[i], s.at == i));
                    div()
                        .flex()
                        .items_center()
                        .gap(pt(Space::M))
                        .child(div().w(pt(170.)).flex_shrink_0().child(ap::FORM_LABELS[i]))
                        .child(if choice {
                            div()
                                .id(("agent-choice", i))
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .items_center()
                                .gap(pt(6.))
                                .cursor_pointer()
                                .child(field)
                                .child(next_reply::icons::symbol("chevron.up.chevron.down", TypeStyle::Caption.size(), p.dim))
                                .on_click(cx.listener(move |r, _, _, cx| r.agent_cycle(i, 1, cx)))
                                .into_any_element()
                        } else {
                            field.into_any_element()
                        })
                };
                for i in 0..2 {
                    body = body.child(row(i, cx));
                }
                body = body.child(caption(ap::FOLDER_FOOTER.into()));
                for i in 2..6 {
                    body = body.child(row(i, cx));
                }
                body = body.child(caption(ap::SESSION_FOOTER.into()));
                body = body.child(div().font_weight(FontWeight::SEMIBOLD).child(ap::LIMITS_TITLE));
                for i in 6..9 {
                    body = body.child(row(i, cx));
                }
                body = body.child(caption(ap::LIMITS_FOOTER.into()));
                if let Some(why) = self.agent_wrong(cx) {
                    body = body.child(div().text_size(TypeStyle::Caption.rems()).text_color(p.alert).child(why));
                }
            }
            // VEL-105 step 6: the text, then what it's for with its count, in the alert colour once it's too long
            // (profile_sheets.rs)
            Kind::Words => {
                let (footer, fits) = self.words_footer(cx);
                body = body.child(boxed(A_SHEET_FIELD0, &s.fields[0], true)).child(
                    div()
                        .relative()
                        .text_size(TypeStyle::Caption.rems())
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(if fits { p.dim } else { p.alert })
                        .child(track(&self.rects, A_SHEET_NOTE))
                        .child(footer),
                );
            }
            // dd-files: the name asked for, its value (dots), the footnote, then who else may use it (secret_form.rs)
            Kind::Secret => {
                let a = s.secret.clone().unwrap_or_default();
                body = body
                    .child(div().font_family(next_theme::tokens::MONO).font_weight(FontWeight::SEMIBOLD).child(a.name.clone()))
                    .child(boxed(A_SHEET_FIELD0, &s.fields[0], s.at == 0))
                    .child(caption(super::secret_form::footnote(a.by.as_deref())))
                    .child(boxed(A_SHEET_FIELD0 + 1, &s.fields[1], s.at == 1))
                    .child(caption("Who else may use it".into()));
            }
            // VEL-103: how to get it, the label (when its item has one), the value (dots) and what's wrong with either,
            // what it's stored as, then who else may use it (secret_form.rs)
            Kind::Credential => {
                if let Some(f) = s.secret.as_ref().and_then(|a| a.form.clone()) {
                    let (label_ix, value_ix, who_ix) = super::secret_form::credential_fields(&f);
                    let v = self.sheet_values(cx);
                    let given = s.secret.as_ref().and_then(|a| a.label.clone()).unwrap_or_default();
                    let label = label_ix.and_then(|i| v.get(i)).map(|l| l.trim().to_lowercase()).unwrap_or(given);
                    let value = v.get(value_ix).cloned().unwrap_or_default();
                    let warn = |text: String| div().text_size(TypeStyle::Caption.rems()).font_weight(FontWeight::MEDIUM).text_color(p.alert).child(text);
                    if let Some(help) = f.form.help.clone() {
                        body = body.child(div().text_size(TypeStyle::Callout.rems()).child(help));
                    }
                    if let Some(li) = label_ix {
                        body = body.child(boxed(field_node(li), &s.fields[li], s.at == li));
                        if !label.is_empty() && !f.form.label_ok(&label) {
                            body = body.child(warn(f.form.label_rule().to_string()));
                        }
                    }
                    body = body.child(boxed(field_node(value_ix), &s.fields[value_ix], s.at == value_ix));
                    if let Some(why) = f.form.value_problem(&value) {
                        body = body.child(warn(why));
                    }
                    if label_ix.is_none() && !label.is_empty() && !f.form.label_ok(&label) {
                        body = body.child(warn(f.form.label_rule().to_string()));
                    }
                    body = body
                        .child(caption(super::secret_form::credential_footnote(&f, &label)))
                        .child(boxed(field_node(who_ix), &s.fields[who_ix], s.at == who_ix))
                        .child(caption("Who else may use it".into()));
                }
            }
            Kind::SignIn => {
                body = body
                    .child(div().relative().child(track(&self.rects, A_SHEET_WHERE)).child(caption(format!("{}.", sign_in::WHERE))))
                    .child(boxed(A_SHEET_FIELD0, &s.fields[0], true));
                if let Some(note) = self.sign_in_note() {
                    let done = note == SIGNED_IN;
                    body = body.child(
                        div()
                            .relative()
                            .when(!done, |d| d.text_size(TypeStyle::Caption.rems()).text_color(p.dim))
                            .child(track(&self.rects, A_SHEET_NOTE))
                            .child(if done { format!("\u{2713} {note}") } else { note.to_string() }),
                    );
                }
            }
        }
        // core's refusal: the warning triangle and its words in the alert colour, callout
        if let Some(e) = &s.error {
            body = body.child(
                div()
                    .relative()
                    .flex()
                    .items_center()
                    .gap(pt(6.))
                    .text_size(TypeStyle::Callout.rems())
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(p.alert)
                    .child(track(&self.rects, A_SHEET_ERROR))
                    .child(next_reply::icons::symbol("exclamationmark.triangle.fill", TypeStyle::Callout.size(), p.alert))
                    .child(e.clone()),
            );
        }
        let go = self.sheet_go_label();
        // Sign In's keys, said under its field: Swift's sheets say theirs in their buttons alone
        let hint = match s.kind {
            Kind::SignIn if self.sign_in_note() == Some(SIGNED_IN) => "esc close",
            Kind::SignIn => "\u{2318}V paste \u{b7} \u{21B5} sign in \u{b7} esc later",
            _ => "",
        };
        let cancel = self.sheet_cancel_label();
        let buttons = div()
            .flex()
            .items_center()
            .gap(pt(Space::S))
            .child(caption(hint.into()).flex_1())
            .child(button("sheet-cancel", A_SHEET_CANCEL, cancel, false, true).on_click(cx.listener(|r, _, window, cx| r.close_sheet(window, cx))))
            .when_some(go, |d, go| d.child(button("sheet-go", A_SHEET_GO, go, true, can).on_click(cx.listener(|r, _, window, cx| r.sheet_go(window, cx)))));
        let sheet = sheet_card(&p)
            .w(match s.kind {
                Kind::Thread => pt(560.),
                Kind::Channel => pt(420.),
                Kind::Dm => pt(460.),
                Kind::SignIn => rems(32.),
                Kind::Rename => pt(420.),
                Kind::Secret | Kind::Credential => pt(460.),
                Kind::Words => pt(460.),
                Kind::Agent => pt(560.),
            })
            .child(track(&self.rects, A_SHEET))
            // New Thread takes files dropped anywhere on it, its edge the accent while they're over it (Swift's
            // dropDestination, the text's edge Tone.new)
            .when(s.kind == Kind::Thread, |d| {
                let over = p.accent;
                d.drag_over::<gpui::ExternalPaths>(move |st, _, _, _| st.border_2().border_color(over))
                    .on_drop(cx.listener(|r, paths: &gpui::ExternalPaths, _, cx| r.sheet_attach_paths(paths.paths(), cx)))
            })
            .child(body.child(buttons));
        // modal, as Swift's sheets are: a click beside it reaches nothing under it
        Some(over_window(&p, sheet).id("sheet-backdrop").occlude().into_any_element())
    }

    /// The sheet's nodes, while it's up: a dialog, its fields (the one with the keys has the focus), core's refusal,
    /// its buttons, New DM's rows.
    pub(super) fn sheet_nodes(&self, nodes: &mut Vec<(NodeId, Node)>, cx: &gpui::App) -> Option<(NodeId, NodeId)> {
        let s = self.sheet.as_ref()?;
        let rects = self.rects.borrow();
        let mut kids = vec![];
        let mut add = |id: u64, mut n: Node, nodes: &mut Vec<(NodeId, Node)>| {
            if let Some(b) = rects.get(&id) {
                n.set_bounds(next_ui::arect(*b));
            }
            nodes.push((NodeId(id), n));
            kids.push(NodeId(id));
        };
        let names: &[&str] = match s.kind {
            Kind::Thread => &["Title", "Text"],
            Kind::Channel => &["Name", "Topic"],
            Kind::Dm => &["Name or @handle"],
            Kind::SignIn => &["Pairing link"],
            Kind::Rename => &["Title"],
            Kind::Secret => &["Value", "Who else may use it"],
            Kind::Credential if s.secret.as_ref().and_then(|a| a.form.as_ref()).is_some_and(|f| f.form.asks_label()) => &["Label", "Value", "Who else may use it"],
            Kind::Credential => &["Value", "Who else may use it"],
            Kind::Words if self.words_field() == "Notes" => &["Notes"],
            Kind::Words => &["Description"],
            Kind::Agent => &next_board::agent_profiles::FORM_LABELS,
        };
        // what each field draws: a masked one's dots, never a secret's words (dd-files)
        let values: Vec<String> = s.fields.iter().map(|f| f.read(cx).shown().to_string()).collect();
        if s.kind == Kind::Thread {
            // Post in: a pop-up button, its channel as its value; open, its channels as menu items
            let channels = self.board.borrow().channels();
            let here = s.channel.as_ref().and_then(|id| channels.iter().find(|c| &c.id == id));
            let mut n = Node::new(Role::ComboBox);
            n.set_label(match here {
                Some(c) => format!("Post in {}", next_board::title(c)),
                None => "No channel to post in".into(),
            });
            n.set_value(here.map(place_name).unwrap_or_default());
            n.add_action(A11yAction::Click);
            if s.picking {
                n.set_expanded(true);
            }
            add(A_SHEET_WHERE, n, nodes);
            if s.picking {
                for (pos, c) in channels.iter().enumerate().take(ROWS) {
                    let mut item = Node::new(Role::MenuItem);
                    item.set_label(place_name(c));
                    item.set_selected(s.channel.as_deref() == Some(c.id.as_str()));
                    item.add_action(A11yAction::Click);
                    add(A_SHEET_ROW0 + pos as u64, item, nodes);
                }
            }
        }
        if s.kind == Kind::SignIn {
            let mut n = Node::new(Role::Label);
            n.set_label(format!("{}.", sign_in::WHERE));
            add(A_SHEET_WHERE, n, nodes);
        }
        for (i, name) in names.iter().enumerate() {
            let masked = s.fields.get(i).is_some_and(|f| f.read(cx).is_masked());
            let mut n = Node::new(if (s.kind == Kind::Thread && i == 1) || s.kind == Kind::Words {
                Role::MultilineTextInput
            } else if s.kind == Kind::Agent && next_board::agent_profiles::FORM_CHOICES.contains(&i) {
                // VEL-105 step 6b: a choice, its value what it shows; ←→ or Space turn it
                Role::ComboBox
            } else if masked {
                Role::PasswordInput
            } else {
                Role::TextInput
            });
            n.set_label(*name);
            n.set_value(values.get(i).cloned().unwrap_or_default());
            n.add_action(A11yAction::SetValue);
            n.add_action(A11yAction::Focus);
            add(field_node(i), n, nodes);
        }
        if s.kind == Kind::Thread {
            let mut n = Node::new(Role::Button);
            n.set_label("Attach Files\u{2026}");
            n.set_description("or drop them here");
            n.add_action(A11yAction::Click);
            add(A_SHEET_NOTE, n, nodes);
            // each file: its name, size and how its upload's going, with its remove button inside (the reply box's)
            for (ix, f) in s.files.iter().take(CHIPS).enumerate() {
                let (id, clear) = (A_SHEET_CHIP0 + ix as u64, A_SHEET_CHIP_CLEAR0 + ix as u64);
                let mut c = Node::new(Role::Button);
                c.set_label(format!("Remove {}", f.file.name));
                c.add_action(A11yAction::Click);
                if let Some(b) = rects.get(&clear) {
                    c.set_bounds(next_ui::arect(*b));
                }
                nodes.push((NodeId(clear), c));
                let mut n = Node::new(Role::ListItem);
                let up = f.ticket.and_then(|t| self.board.borrow().upload_state(t));
                n.set_label(next_reply::upload_chip::label(&f.file.name, &next_reply::size_text(f.file.bytes), up.as_ref()));
                n.set_children(vec![NodeId(clear)]);
                add(id, n, nodes);
            }
        }
        if let Some(note) = self.sign_in_note() {
            let mut n = Node::new(Role::Label);
            n.set_label(note);
            add(A_SHEET_NOTE, n, nodes);
        }
        // VEL-105 step 6: a words sheet's footer, with its count (profile_sheets.rs)
        if s.kind == Kind::Words {
            let mut n = Node::new(Role::Label);
            n.set_label(self.words_footer(cx).0);
            add(A_SHEET_NOTE, n, nodes);
        }
        if s.kind == Kind::Dm {
            let picked = self.sheet_picked(cx).map(|m| m.handle);
            for (pos, m) in self.sheet_people(cx).into_iter().enumerate().take(ROWS) {
                let id = A_SHEET_ROW0 + pos as u64;
                if !rects.contains_key(&id) {
                    continue;
                }
                let mut row = Node::new(Role::ListItem);
                row.set_label(format!("{}, @{}{}", m.name, m.handle, if is_robot(&m) { ", robot" } else { "" }));
                row.set_selected(picked.as_deref() == Some(m.handle.as_str()));
                row.add_action(A11yAction::Click);
                add(id, row, nodes);
            }
        }
        if let Some(e) = &s.error {
            let mut n = Node::new(Role::Label);
            n.set_label(e.clone());
            add(A_SHEET_ERROR, n, nodes);
        }
        let mut cancel = Node::new(Role::Button);
        cancel.set_label(self.sheet_cancel_label());
        cancel.add_action(A11yAction::Click);
        add(A_SHEET_CANCEL, cancel, nodes);
        if let Some(label) = self.sheet_go_label() {
            let mut go = Node::new(Role::Button);
            go.set_label(label);
            if self.sheet_can_go(cx) {
                go.add_action(A11yAction::Click);
            } else {
                go.set_disabled();
            }
            add(A_SHEET_GO, go, nodes);
        }
        let mut dialog = Node::new(Role::Dialog);
        dialog.set_label(self.sheet_title());
        dialog.set_author_id("new-sheet");
        if let Some(b) = rects.get(&A_SHEET) {
            dialog.set_bounds(next_ui::arect(*b));
        }
        dialog.set_children(kids);
        nodes.push((NodeId(A_SHEET), dialog));
        Some((NodeId(A_SHEET), NodeId(field_node(s.at))))
    }

    /// An action from the tree on the sheet's nodes: true if it was one. A field's value is set at once; what moves the
    /// keys (a click, a field's focus) waits for the window.
    pub(super) fn sheet_act(&mut self, req: &ActionRequest, cx: &mut Context<Self>) -> bool {
        let id = req.target_node.0;
        let Some(s) = self.sheet.as_mut() else { return false };
        if !(A_SHEET..A_SHEET_END).contains(&id) {
            return false;
        }
        let field = field_of(id).filter(|i| *i < s.fields.len());
        match (req.action, field) {
            (A11yAction::SetValue, Some(i)) => {
                let Some(ActionData::Value(v)) = &req.data else { return false };
                let (f, v) = (s.fields[i].clone(), v.to_string());
                let len = f.read(cx).value().len();
                f.update(cx, |t, cx| t.replace_range(0..len, &v, cx));
            }
            (A11yAction::Focus, Some(i)) => s.deferred = Some(Deferred::Field(i)),
            (A11yAction::Click, _) if id == A_SHEET_CANCEL => s.deferred = Some(Deferred::Cancel),
            (A11yAction::Click, _) if id == A_SHEET_GO => s.deferred = Some(Deferred::Go),
            (A11yAction::Click, _) if id == A_SHEET_WHERE && s.kind == Kind::Thread => s.picking = !s.picking,
            (A11yAction::Click, _) if id == A_SHEET_NOTE && s.kind == Kind::Thread => s.deferred = Some(Deferred::Attach),
            (A11yAction::Click, _) if (A_SHEET_CHIP_CLEAR0..A_SHEET_CHIP_CLEAR0 + CHIPS as u64).contains(&id) && s.kind == Kind::Thread => {
                let Some(f) = s.files.get((id - A_SHEET_CHIP_CLEAR0) as usize).map(|f| f.id) else { return false };
                self.sheet_remove_file(f, cx);
                return true;
            }
            (A11yAction::Click, _) if id >= A_SHEET_ROW0 && s.kind == Kind::Thread => {
                let channels = self.board.borrow().channels();
                let Some(c) = channels.get((id - A_SHEET_ROW0) as usize) else { return false };
                let c = c.id.clone();
                self.sheet_pick(&c, cx);
            }
            (A11yAction::Click, _) if id >= A_SHEET_ROW0 => {
                let list = self.sheet_people(cx);
                let Some(m) = list.get((id - A_SHEET_ROW0) as usize) else { return false };
                let handle = m.handle.clone();
                if let Some(s) = self.sheet.as_mut() {
                    s.deferred = Some(Deferred::Open(handle));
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
    use gpui::{TestAppContext, VisualTestContext};
    use next_board::Board as _;
    use next_theme::settings::Settings;

    type Fixture = std::rc::Rc<std::cell::RefCell<next_board::FixtureBoard>>;

    /// The window over the fixture with its key monitor, as main.rs opens it, the keys in the sidebar.
    fn window(cx: &mut TestAppContext, f: impl FnOnce(&mut next_board::FixtureBoard)) -> (Entity<Root>, &mut VisualTestContext, Fixture) {
        cx.update(|cx| {
            next_theme::install(cx, "night");
            next_ui::text_input::bind_keys(cx);
        });
        let mut b = next_board::FixtureBoard::new();
        f(&mut b);
        let fixture: Fixture = std::rc::Rc::new(std::cell::RefCell::new(b));
        let board: next_board::SharedBoard = fixture.clone();
        let (root, cx) = cx.add_window_view(|window, cx| {
            next_ui::a11y::attach_untethered(window, cx, "Pointman Next");
            Root::new(board, Settings::default(), window, cx)
        });
        cx.update(|window, cx| {
            next_ui::a11y::add_screen(cx, &root);
            window.focus(&root.read(cx).focus);
            crate::monitor_keys(root.clone(), window.window_handle().window_id(), cx).detach();
        });
        draw(cx);
        (root, cx, fixture)
    }

    fn draw(cx: &mut VisualTestContext) {
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear());
        cx.run_until_parked();
    }

    fn press(cx: &mut VisualTestContext, keys: &str) {
        cx.simulate_keystrokes(keys);
        draw(cx);
    }

    fn typed(cx: &mut VisualTestContext, text: &str) {
        cx.simulate_input(text);
        draw(cx);
    }

    fn values(root: &Entity<Root>, cx: &mut VisualTestContext) -> Vec<String> {
        cx.update(|_, cx| root.read(cx).sheet_values(cx))
    }

    fn kind(root: &Entity<Root>, cx: &mut VisualTestContext) -> Option<Kind> {
        root.read_with(cx, |r, _| r.sheet.as_ref().map(|s| s.kind))
    }

    fn error(root: &Entity<Root>, cx: &mut VisualTestContext) -> Option<String> {
        root.read_with(cx, |r, _| r.sheet.as_ref().and_then(|s| s.error.clone()))
    }

    /// The tree's node `id` (its label, value), and whether it has the tree's focus.
    fn node(cx: &mut VisualTestContext, id: u64) -> Option<(String, String, bool)> {
        cx.update(|window, cx| {
            let focus = next_ui::a11y::focused(cx, window);
            next_ui::a11y::nodes(cx, window.window_handle().window_id())
                .into_iter()
                .find(|(n, _)| n.0 == id)
                .map(|(n, node)| (node.label().unwrap_or_default().to_string(), node.value().unwrap_or_default().to_string(), focus == n))
        })
    }

    fn open_thread(root: &Entity<Root>, cx: &mut VisualTestContext) -> Option<String> {
        root.read_with(cx, |r, _| r.current_thread())
    }

    #[test]
    fn new_dm_lists_everyone_but_you_people_and_agents_then_robots() {
        let b = next_board::fixture();
        let b = b.borrow();
        let handles = |q: &str| people(&b.members(), &b.me(), q).into_iter().map(|m| m.handle).collect::<Vec<_>>();
        let all = handles("");
        assert!(!all.contains(&"james".to_string()), "not you: {all:?}");
        assert_eq!(&all[all.len() - 2..], ["spacesheep", "board"], "robots last: {all:?}");
        assert_eq!(handles("@vel29"), ["vel29-reply", "vel29-posts"], "by handle, an @ or not");
        assert_eq!(handles("Briggs"), ["james-briggs"], "by name, any case");
        assert!(handles("zzz").is_empty());
    }

    #[gpui::test]
    fn new_thread_by_its_keys_posts_in_the_open_channel_and_opens_it(cx: &mut TestAppContext) {
        let (root, cx, fixture) = window(cx, |_| {});
        root.update(cx, |r, _| {
            r.open_place(Place::Channel("ch_3".into()));
            r.area = Area::List;
        });
        draw(cx);
        let before = fixture.borrow().threads("ch_3").len();
        press(cx, "cmd-n");
        assert_eq!(kind(&root, cx), Some(Kind::Thread), "⌘N");
        assert_eq!(root.read_with(cx, |r, _| r.sheet.as_ref().unwrap().channel.clone()).as_deref(), Some("ch_3"), "the open channel");
        let (label, _, focused) = node(cx, A_SHEET_FIELD0).expect("the title's node");
        assert!(label == "Title" && focused, "the keys in the title");
        assert_eq!(node(cx, A_SHEET_WHERE).map(|n| n.0).as_deref(), Some("Post in pm-pointman"));
        assert_eq!(node(cx, A_SHEET_NOTE).map(|n| n.0).as_deref(), Some("Attach Files\u{2026}"), "files can go with it");
        // ⌘↩ does nothing without a title
        press(cx, "cmd-enter");
        assert_eq!(kind(&root, cx), Some(Kind::Thread));
        typed(cx, "Launch plan");
        // Tab to the text, Return breaks its line, ⇧Tab back, Return in the title goes to the text
        press(cx, "tab");
        assert!(node(cx, A_SHEET_FIELD0 + 1).unwrap().2, "Tab: the text");
        typed(cx, "Who's on it?");
        press(cx, "enter");
        typed(cx, "Me.");
        press(cx, "shift-tab");
        assert!(node(cx, A_SHEET_FIELD0).unwrap().2, "⇧Tab: the title");
        press(cx, "enter");
        assert!(node(cx, A_SHEET_FIELD0 + 1).unwrap().2, "Return in the title: the text");
        assert_eq!(values(&root, cx), ["Launch plan", "Who's on it?\nMe."]);
        // j is typed, not the list's
        typed(cx, "j");
        assert_eq!(values(&root, cx)[1], "Who's on it?\nMe.j");
        press(cx, "backspace");
        press(cx, "cmd-enter");
        assert_eq!(kind(&root, cx), None, "posted: the sheet closes");
        let list = fixture.borrow().threads("ch_3");
        assert_eq!(list.len(), before + 1);
        let made = list[0].clone();
        assert_eq!(made.title, "Launch plan");
        assert_eq!(next_board::post_text(&fixture.borrow().posts(&made.id)[0]), "Who's on it?\nMe.");
        assert_eq!(open_thread(&root, cx).as_deref(), Some(made.id.as_str()), "and it opens");
        root.read_with(cx, |r, _| assert_eq!((r.place.clone(), r.area), (Place::Channel("ch_3".into()), Area::Thread)));
        // the draft went with it
        press(cx, "cmd-n");
        assert_eq!(values(&root, cx), ["", ""]);
    }

    /// New Thread's files (VEL-102), as Swift's sheet takes them: a chip each, named for VoiceOver with its size and
    /// its remove button; one it can't take says why; × takes one off; Esc keeps them with the words for the next ⌘N;
    /// and the thread's first post names them (the fixture's way: a 📎 line each, the bytes kept with the post).
    #[gpui::test]
    fn new_thread_takes_files_keeps_them_on_esc_and_its_first_post_names_them(cx: &mut TestAppContext) {
        let (root, cx, fixture) = window(cx, |_| {});
        root.update(cx, |r, _| {
            r.open_place(Place::Channel("ch_3".into()));
            r.area = Area::List;
        });
        draw(cx);
        let dir = std::env::temp_dir().join(format!("next-sheet-files-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b) = (dir.join("plan.txt"), dir.join("shot.png"));
        std::fs::write(&a, b"twelve bytes").unwrap();
        std::fs::write(&b, b"png").unwrap();
        press(cx, "cmd-n");
        typed(cx, "With files");
        root.update(cx, |r, cx| r.sheet_attach_paths(&[a.clone(), b.clone(), dir.clone()], cx));
        draw(cx);
        assert_eq!(root.read_with(cx, |r, _| r.sheet.as_ref().unwrap().files.len()), 2, "the two files, not the folder");
        assert!(error(&root, cx).is_some_and(|e| e.contains("it's a folder")), "the folder says why: {:?}", error(&root, cx));
        assert_eq!(node(cx, A_SHEET_CHIP0).map(|n| n.0).as_deref(), Some("plan.txt, 12 B"));
        assert_eq!(node(cx, A_SHEET_CHIP_CLEAR0 + 1).map(|n| n.0).as_deref(), Some("Remove shot.png"));
        // the second's ×, from the tree
        let req = ActionRequest { action: A11yAction::Click, target_tree: next_ui::accesskit::TreeId::ROOT, target_node: NodeId(A_SHEET_CHIP_CLEAR0 + 1), data: None };
        assert!(root.update(cx, |r, cx| r.sheet_act(&req, cx)));
        draw(cx);
        assert_eq!(root.read_with(cx, |r, _| r.sheet.as_ref().unwrap().files.iter().map(|f| f.file.name.clone()).collect::<Vec<_>>()), ["plan.txt"]);
        // Esc, then ⌘N: the words and the file are there again
        press(cx, "escape");
        assert_eq!(kind(&root, cx), None);
        press(cx, "cmd-n");
        assert_eq!(values(&root, cx)[0], "With files");
        assert_eq!(root.read_with(cx, |r, _| r.sheet.as_ref().unwrap().files.len()), 1, "kept with the draft");
        press(cx, "cmd-enter");
        assert_eq!(kind(&root, cx), None, "posted");
        let made = fixture.borrow().threads("ch_3")[0].clone();
        assert_eq!(made.title, "With files");
        let first = fixture.borrow().posts(&made.id)[0].clone();
        assert!(next_board::post_text(&first).contains("plan.txt"), "its first post names the file: {}", next_board::post_text(&first));
        assert!(fixture.borrow().uploads().iter().any(|(post, f, bytes)| *post == first.id && f.name == "plan.txt" && bytes.len() == 12), "its bytes went with it");
        press(cx, "cmd-n");
        assert_eq!(root.read_with(cx, |r, _| r.sheet.as_ref().unwrap().files.len()), 0, "posted: its files went with it");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Post in, as Swift's Picker: a pop-up button with the channel it's in; its list has every channel, the one it's
    /// in ticked; Esc shuts the list and not the sheet; a channel picked from it is where the thread goes.
    #[gpui::test]
    fn new_thread_post_in_lists_the_channels_and_posts_in_the_one_picked(cx: &mut TestAppContext) {
        let (root, cx, fixture) = window(cx, |_| {});
        let click = |root: &Entity<Root>, cx: &mut VisualTestContext, id: u64| {
            let req = ActionRequest { action: A11yAction::Click, target_tree: next_ui::accesskit::TreeId::ROOT, target_node: NodeId(id), data: None };
            let done = cx.update(|_, cx| root.update(cx, |r, cx| r.sheet_act(&req, cx)));
            draw(cx);
            done
        };
        root.update(cx, |r, _| {
            r.open_place(Place::Channel("ch_3".into()));
            r.area = Area::List;
        });
        draw(cx);
        press(cx, "cmd-n");
        let channels = fixture.borrow().channels();
        let (label, value, _) = node(cx, A_SHEET_WHERE).expect("Post in's node");
        assert_eq!((label.as_str(), value.as_str()), ("Post in pm-pointman", "#pm-pointman"));
        assert!(node(cx, A_SHEET_ROW0).is_none(), "its list shut");
        assert!(click(&root, cx, A_SHEET_WHERE), "a click opens its list");
        let listed: Vec<String> = (0..channels.len()).filter_map(|i| node(cx, A_SHEET_ROW0 + i as u64).map(|n| n.0)).collect();
        assert_eq!(listed, channels.iter().map(place_name).collect::<Vec<_>>(), "every channel");
        let here = channels.iter().position(|c| c.id == "ch_3").unwrap();
        let ticked = cx.update(|window, cx| {
            next_ui::a11y::nodes(cx, window.window_handle().window_id()).into_iter().find(|(n, _)| n.0 == A_SHEET_ROW0 + here as u64).map(|(_, n)| n.is_selected())
        });
        assert_eq!(ticked, Some(Some(true)), "the one it's in, ticked");
        press(cx, "escape");
        assert_eq!(kind(&root, cx), Some(Kind::Thread), "Esc shuts the list, not the sheet");
        assert!(node(cx, A_SHEET_ROW0).is_none());
        let other = channels.iter().position(|c| c.id != "ch_3" && !next_board::is_dm(c)).unwrap();
        let id = channels[other].id.clone();
        assert!(click(&root, cx, A_SHEET_WHERE));
        assert!(click(&root, cx, A_SHEET_ROW0 + other as u64), "a channel from the list");
        root.read_with(cx, |r, _| {
            let s = r.sheet.as_ref().unwrap();
            assert_eq!((s.channel.as_deref(), s.picking), (Some(id.as_str()), false), "picked, and the list shut");
        });
        assert_eq!(node(cx, A_SHEET_WHERE).map(|n| n.1), Some(place_name(&channels[other])));
        let before = fixture.borrow().threads(&id).len();
        typed(cx, "Somewhere else");
        press(cx, "cmd-enter");
        assert_eq!(kind(&root, cx), None, "posted");
        assert_eq!(fixture.borrow().threads(&id).len(), before + 1, "in the channel picked");
    }

    #[gpui::test]
    fn new_thread_refused_keeps_the_words_and_says_why_and_esc_keeps_them_for_next_time(cx: &mut TestAppContext) {
        let (root, cx, fixture) = window(cx, |b| b.create_refuse = Some("This device is offline.".into()));
        // not in a channel: the first that isn't a DM
        press(cx, "cmd-n");
        assert_eq!(root.read_with(cx, |r, _| r.sheet.as_ref().unwrap().channel.clone()).as_deref(), Some("ch_2"));
        typed(cx, "Plan");
        press(cx, "tab");
        typed(cx, "Words");
        press(cx, "cmd-enter");
        assert_eq!(kind(&root, cx), Some(Kind::Thread), "still up");
        assert_eq!(error(&root, cx).as_deref(), Some("This device is offline."));
        assert_eq!(node(cx, A_SHEET_ERROR).map(|n| n.0).as_deref(), Some("This device is offline."), "in the tree too");
        assert_eq!(values(&root, cx), ["Plan", "Words"], "your words kept");
        assert!(node(cx, A_SHEET_FIELD0 + 1).unwrap().2, "the keys where they were");
        // Esc puts it away, the keys back in the sidebar; ⌘N has the words again
        press(cx, "escape");
        assert_eq!(kind(&root, cx), None);
        assert!(cx.update(|window, cx| root.read(cx).focus.is_focused(window)), "the window's keys again");
        press(cx, "cmd-n");
        assert_eq!(values(&root, cx), ["Plan", "Words"], "kept for next time");
        fixture.borrow_mut().create_refuse = None;
        press(cx, "cmd-enter");
        assert_eq!(kind(&root, cx), None, "posted once core takes it");
        assert_eq!(fixture.borrow().threads("ch_2")[0].title, "Plan");
    }

    #[gpui::test]
    fn new_channel_creates_with_return_and_opens_it_and_a_taken_name_stays_with_cores_words(cx: &mut TestAppContext) {
        let (root, cx, fixture) = window(cx, |_| {});
        press(cx, "alt-cmd-n");
        assert_eq!(kind(&root, cx), Some(Kind::Channel), "⌥⌘N");
        assert!(node(cx, A_SHEET_FIELD0).unwrap().2, "the keys in Name");
        // Return does nothing while the name is blank
        press(cx, "enter");
        assert_eq!((kind(&root, cx), error(&root, cx)), (Some(Kind::Channel), None));
        typed(cx, "General");
        press(cx, "tab");
        assert!(node(cx, A_SHEET_FIELD0 + 1).unwrap().2, "Tab: Topic");
        typed(cx, "Everyone");
        let n = fixture.borrow().channels().len();
        press(cx, "enter");
        assert_eq!(error(&root, cx).as_deref(), Some("#general already exists"), "core's words");
        assert_eq!(values(&root, cx), ["General", "Everyone"], "kept");
        assert_eq!(fixture.borrow().channels().len(), n);
        // a free name
        press(cx, "shift-tab");
        press(cx, "cmd-a");
        typed(cx, "Look Dev");
        assert_eq!(values(&root, cx)[0], "Look Dev", "⌘A went to the field");
        press(cx, "enter");
        assert_eq!(kind(&root, cx), None, "made: the sheet closes");
        let made = fixture.borrow().channels().into_iter().find(|c| c.name.as_deref() == Some("look-dev")).expect("made");
        assert_eq!(made.topic.as_deref(), Some("Everyone"));
        root.read_with(cx, |r, _| {
            assert_eq!((r.place.clone(), r.area), (Place::Channel(made.id.clone()), Area::List), "and it opens");
            assert!(r.rows.iter().any(|row| row.place() == Some(&Place::Channel(made.id.clone()))), "in the sidebar");
        });
    }

    #[gpui::test]
    fn new_dm_narrows_picks_by_arrows_and_opens_the_dm(cx: &mut TestAppContext) {
        let (root, cx, fixture) = window(cx, |_| {});
        press(cx, "shift-cmd-n");
        assert_eq!(kind(&root, cx), Some(Kind::Dm), "⇧⌘N");
        let picked = |root: &Entity<Root>, cx: &mut VisualTestContext| cx.update(|_, cx| root.read(cx).sheet_picked(cx).map(|m| m.handle));
        assert_eq!(picked(&root, cx).as_deref(), Some("james-briggs"), "the first");
        press(cx, "down");
        press(cx, "down");
        assert_eq!(picked(&root, cx).as_deref(), Some("vel29-reply"));
        press(cx, "up");
        assert_eq!(picked(&root, cx).as_deref(), Some("velocity"));
        // the tree has the rows, the picked one selected
        let row = cx.update(|window, cx| {
            next_ui::a11y::nodes(cx, window.window_handle().window_id())
                .into_iter()
                .find(|(id, n)| (A_SHEET_ROW0..A_SHEET_END).contains(&id.0) && n.is_selected() == Some(true))
                .map(|(_, n)| n.label().unwrap_or_default().to_string())
        });
        assert_eq!(row.as_deref(), Some("Velocity, @velocity"));
        // typing narrows and picks the first again
        typed(cx, "@air");
        assert_eq!(picked(&root, cx).as_deref(), Some("airlane"));
        let n = fixture.borrow().channels().len();
        press(cx, "enter");
        assert_eq!(kind(&root, cx), None, "opened");
        assert_eq!(fixture.borrow().channels().len(), n, "the DM you had");
        root.read_with(cx, |r, _| assert_eq!((r.place.clone(), r.area), (Place::Channel("ch_11".into()), Area::List)));
        // someone you've no DM with: a new one
        press(cx, "shift-cmd-n");
        typed(cx, "vel23");
        press(cx, "enter");
        let dm = fixture.borrow().channels().last().cloned().unwrap();
        assert_eq!(next_board::title(&dm), "vel23");
        root.read_with(cx, |r, _| assert_eq!(r.place, Place::Channel(dm.id.clone())));
    }

    #[gpui::test]
    fn new_dm_refused_stays_with_what_you_typed_and_the_error(cx: &mut TestAppContext) {
        let (root, cx, _fixture) = window(cx, |b| b.create_refuse = Some("core: 503 down".into()));
        press(cx, "shift-cmd-n");
        typed(cx, "air");
        press(cx, "enter");
        assert_eq!(kind(&root, cx), Some(Kind::Dm));
        assert_eq!(error(&root, cx).as_deref(), Some("core: 503 down"));
        assert_eq!(values(&root, cx), ["air"]);
        // ⌘K doesn't take the keys from it into the ⌘K bar: the sheet is modal
        press(cx, "cmd-k");
        root.update_in(cx, |r, window, cx| assert!(r.sheet.is_some() && !gpui::Focusable::focus_handle(&r.search.field, cx).is_focused(window)));
        press(cx, "escape");
        assert_eq!(kind(&root, cx), None);
    }

    /// Requests a stand-in core was sent: (its line, its Authorization header, its body).
    type Sent = std::sync::Arc<std::sync::Mutex<Vec<(String, Option<String>, serde_json::Value)>>>;

    /// A stand-in core that trades the code "good-code-0001" for "tok_next" (CreateApp) and refuses any other in core's
    /// words, as core does.
    fn pairing_core() -> (String, Sent) {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let sent: Sent = Default::default();
        let log = sent.clone();
        std::thread::spawn(move || {
            for conn in listener.incoming() {
                let Ok(mut conn) = conn else { continue };
                let (mut buf, mut chunk) = (vec![], [0u8; 4096]);
                let (head, mut body) = loop {
                    let n = conn.read(&mut chunk).unwrap_or(0);
                    if n == 0 {
                        break (String::new(), vec![]);
                    }
                    buf.extend_from_slice(&chunk[..n]);
                    if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                        break (String::from_utf8_lossy(&buf[..i]).to_string(), buf[i + 4..].to_vec());
                    }
                };
                let header = |name: &str| head.lines().find_map(|l| l.split_once(':').filter(|(k, _)| k.trim().eq_ignore_ascii_case(name)).map(|(_, v)| v.trim().to_string()));
                let want: usize = header("content-length").and_then(|v| v.parse().ok()).unwrap_or(0);
                while body.len() < want {
                    let n = conn.read(&mut chunk).unwrap_or(0);
                    if n == 0 {
                        break;
                    }
                    body.extend_from_slice(&chunk[..n]);
                }
                let req: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
                log.lock().unwrap().push((head.lines().next().unwrap_or_default().to_string(), header("authorization"), req.clone()));
                let (status, out) = if req["pairingCode"] == "good-code-0001" {
                    (201, serde_json::json!({"app": {"id": "app_7"}, "token": "tok_next", "member": {"handle": "james"}}))
                } else {
                    (400, serde_json::json!({"error": {"code": "invalid", "message": "that pairing code isn't valid (used, expired, or mistyped): make a new one"}}))
                };
                let out = out.to_string();
                let _ = write!(conn, "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{out}", out.len());
            }
        });
        (url, sent)
    }

    /// A stand-in Mac for signing in: called Studio, its Keychain in memory, a stand-in core its only board.
    #[derive(Default)]
    struct Paired {
        kept: std::sync::Mutex<Vec<(String, String, String)>>,
    }

    impl sign_in::Here for Paired {
        fn name(&self) -> Option<String> {
            Some("Studio".into())
        }
        fn client(&self, url: &str, token: &str) -> sign_in::Client {
            assert!(url.starts_with("http://127.0.0.1:"), "a test would have reached {url}");
            sign_in::Client::new(url, token)
        }
        fn set_password(&self, service: &str, account: &str, value: &str) -> Result<(), String> {
            self.kept.lock().unwrap().push((service.into(), account.into(), value.into()));
            Ok(())
        }
    }

    /// Sign in: says where a link comes from, takes one by ⌘V, refuses a token link at once and a bad code in core's
    /// words, and with a good one keeps Next's token and says to open Next again; the tree has it all.
    #[gpui::test]
    fn sign_in_pastes_a_link_and_signs_in(cx: &mut TestAppContext) {
        let (url, sent) = pairing_core();
        let here = std::sync::Arc::new(Paired::default());
        let (root, cx, _) = window(cx, |_| {});
        let paste = |cx: &mut VisualTestContext, text: String| {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
            press(cx, "cmd-a");
            press(cx, "cmd-v");
        };
        let escaped: String = url.replace(':', "%3A").replace('/', "%2F");
        let status = |root: &Entity<Root>, cx: &mut VisualTestContext| root.read_with(cx, |r, _| r.status.clone());
        cx.update(|window, cx| {
            root.update(cx, |r, cx| {
                r.status = "Not signed in to 127.0.0.1".into();
                r.open_sign_in(url.clone(), here.clone(), window, cx);
            })
        });
        draw(cx);
        assert_eq!(kind(&root, cx), Some(Kind::SignIn));
        assert_eq!(node(cx, A_SHEET).map(|n| n.0).as_deref(), Some("Sign in to 127.0.0.1"), "the dialog, named for the board");
        assert_eq!(
            node(cx, A_SHEET_WHERE).map(|n| n.0).as_deref(),
            Some("In Pointman on another device: Settings › Pair a device, then copy the link."),
            "where a link comes from"
        );
        let (label, _, focused) = node(cx, A_SHEET_FIELD0).expect("the link's field");
        assert!(label == "Pairing link" && focused, "the keys in the link's field");
        assert_eq!(status(&root, cx), "Not signed in to 127.0.0.1", "the status line still says so");
        assert_eq!(node(cx, A_SHEET_GO).map(|n| n.0).as_deref(), Some("Sign in"));
        // nothing pasted: Return does nothing
        press(cx, "enter");
        assert_eq!((kind(&root, cx), error(&root, cx)), (Some(Kind::SignIn), None));

        // mb pair's link, with a token: refused at once, nothing sent
        let token_link = format!("pointman://pair?url={escaped}&token=mb_secret");
        paste(cx, token_link.clone());
        assert_eq!(values(&root, cx), std::slice::from_ref(&token_link), "⌘V pasted it");
        press(cx, "enter");
        let err = error(&root, cx).unwrap_or_default();
        assert!(err.contains("carries a token") && !err.contains("mb_secret"), "{err}");
        assert_eq!(node(cx, A_SHEET_ERROR).map(|n| n.0), Some(err), "in the tree too");
        // another board's: refused at once
        paste(cx, "pointman://pair?url=https%3A%2F%2Fother.test&code=good-code-0001".into());
        press(cx, "enter");
        assert!(error(&root, cx).is_some_and(|e| e.starts_with("That link is for other.test")), "{:?}", error(&root, cx));
        assert!(sent.lock().unwrap().is_empty(), "nothing sent for either");

        // a code core won't take: its words, the link kept
        let used = format!("pointman://pair?url={escaped}&code=used-code-0001");
        paste(cx, used.clone());
        press(cx, "enter");
        draw(cx);
        assert_eq!(error(&root, cx).as_deref(), Some("that pairing code isn't valid (used, expired, or mistyped): make a new one"));
        assert_eq!(values(&root, cx), [used], "kept to try again");
        assert!(here.kept.lock().unwrap().is_empty(), "no token kept");

        // a good one, from the tree's Sign in: Next's token kept under the board's host, and it says to open Next again
        paste(cx, format!("pointman://pair?url={escaped}&code=good-code-0001"));
        let req = ActionRequest { action: A11yAction::Click, target_tree: next_ui::accesskit::TreeId::ROOT, target_node: NodeId(A_SHEET_GO), data: None };
        assert!(cx.update(|_, cx| root.update(cx, |r, cx| r.sheet_act(&req, cx))));
        draw(cx);
        draw(cx);
        assert_eq!(error(&root, cx), None);
        assert_eq!(*here.kept.lock().unwrap(), vec![(next_live::board::TOKEN_SERVICE.to_string(), "127.0.0.1".to_string(), "tok_next".to_string())]);
        let sent = sent.lock().unwrap().clone();
        assert_eq!(sent.len(), 2, "the used code, then the good one: {sent:?}");
        let (line, auth, body) = &sent[1];
        assert_eq!(line, "POST /v1/me/apps HTTP/1.1", "CreateApp");
        assert_eq!(body, &serde_json::json!({"app": {"name": "Studio (Pointman Next)"}, "pairingCode": "good-code-0001"}));
        assert!(auth.as_deref().unwrap_or_default().trim_start_matches("Bearer").trim().is_empty(), "no token: {auth:?}");
        assert_eq!(node(cx, A_SHEET_NOTE).map(|n| n.0).as_deref(), Some(SIGNED_IN));
        assert_eq!(status(&root, cx), SIGNED_IN, "the status line too");
        assert!(node(cx, A_SHEET_GO).is_none(), "nothing more to do");
        assert_eq!(node(cx, A_SHEET_CANCEL).map(|n| n.0).as_deref(), Some("Close"));
        press(cx, "enter");
        assert_eq!(here.kept.lock().unwrap().len(), 1, "Return doesn't sign in twice");
        press(cx, "escape");
        assert_eq!(kind(&root, cx), None, "Esc puts it away");
    }

    #[gpui::test]
    fn the_trees_buttons_and_rows_work_the_sheet(cx: &mut TestAppContext) {
        let (root, cx, fixture) = window(cx, |_| {});
        let act = |root: &Entity<Root>, cx: &mut VisualTestContext, id: u64, action: A11yAction, data: Option<ActionData>| {
            let req = ActionRequest { action, target_tree: next_ui::accesskit::TreeId::ROOT, target_node: NodeId(id), data };
            cx.update(|_, cx| root.update(cx, |r, cx| r.sheet_act(&req, cx)))
        };
        press(cx, "alt-cmd-n");
        assert!(act(&root, cx, A_SHEET_FIELD0, A11yAction::SetValue, Some(ActionData::Value("ideas".into()))));
        assert_eq!(values(&root, cx)[0], "ideas");
        assert!(act(&root, cx, A_SHEET_GO, A11yAction::Click, None));
        draw(cx);
        assert_eq!(kind(&root, cx), None, "Create, from the tree");
        assert!(fixture.borrow().channels().iter().any(|c| c.name.as_deref() == Some("ideas")));
        press(cx, "shift-cmd-n");
        assert!(act(&root, cx, A_SHEET_ROW0 + 1, A11yAction::Click, None), "a row");
        draw(cx);
        root.read_with(cx, |r, _| assert!(r.sheet.is_none() && matches!(&r.place, Place::Channel(_))));
        press(cx, "cmd-n");
        assert!(act(&root, cx, A_SHEET_CANCEL, A11yAction::Click, None));
        draw(cx);
        assert_eq!(kind(&root, cx), None, "Cancel");
    }
}
