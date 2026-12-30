//! New Channel with a first post (⌘N), New Channel (⌥⌘N), New Direct Message (⇧⌘N), keys.toml's `new.*`, and Browse
//! channels (the sidebar's row): each a sheet over the window (MB-821).
//!
//! - ⌘N: its Name, then its first post's text (Tab and ⇧Tab between them; Return in the name goes to the text, Return in
//!   the text breaks the line). ⌘↩ makes it once there's a name. Its files (dd-files, VEL-102): Attach Files…, a drop on
//!   the sheet, or ⌘V in its text, each a chip going up at once as the reply box's do, × to take one off; Create waits
//!   while one goes up, and the first post names them. Esc puts it away and keeps what's typed and its files for the next
//!   ⌘N; making it clears it.
//! - New Channel: Name and Topic (Tab between them). Return creates it, and does nothing while the name is blank.
//! - New Direct Message: a field narrows everyone but you by name or @handle, people and agents first, then robots;
//!   ↑↓ pick and Return opens the DM with them (the one you have, else a new one).
//! - Browse channels: a field narrows the workspace's channels you're not in by name and topic (core's BrowseChannels),
//!   newest first; ↑↓ pick and Return joins it and opens it.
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
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use gpui::{AnyElement, Context, Entity, Focusable, FontWeight, Rgba, Window, div, prelude::*, rems};
use next_reply::looks;
use next_theme::tokens::{Fill, Radius, Space, TypeStyle, alpha, pt};
use next_board::{Attachment, Channel, Member, Outgoing, Source, pb};
use next_live::sign_in;
use next_theme::{Palette, palette};
use next_ui::accesskit::{Action as A11yAction, ActionData, ActionRequest, Node, NodeId, Role};
use next_ui::text_input::{Changed, PastedFiles, PastedImage, PastedLong, TextInput};
use next_ui::track;

use super::{Area, Root};
use crate::sidebar::Place;

/// the sheets' node ids: 68_000 to 68_999
pub const A_SHEET: u64 = 68_000;
/// its fields, in Tab's order: A_SHEET_FIELD0 + the field's place for the first two, then A_SHEET_FIELD2 on (`field_node`)
pub const A_SHEET_FIELD0: u64 = 68_001;
/// VEL-105 step 6b: the third field on (Edit how it runs has nine), past the buttons' ids: 68_010 to 68_019
pub const A_SHEET_FIELD2: u64 = 68_010;

/// EXT-197: the 13th field on (an open form's 24 values have 50), past New DM's rows
pub const A_SHEET_FIELD12: u64 = 68_940;

/// Field `i`'s node: the first two at A_SHEET_FIELD0, the rest from A_SHEET_FIELD2, so none takes a button's id.
pub fn field_node(i: usize) -> u64 {
    match i {
        0..2 => A_SHEET_FIELD0 + i as u64,
        2..12 => A_SHEET_FIELD2 + (i - 2) as u64,
        _ => A_SHEET_FIELD12 + (i - 12) as u64,
    }
}

/// The field a node is, if it's one.
pub fn field_of(id: u64) -> Option<usize> {
    match id {
        _ if (A_SHEET_FIELD0..A_SHEET_FIELD0 + 2).contains(&id) => Some((id - A_SHEET_FIELD0) as usize),
        _ if (A_SHEET_FIELD2..A_SHEET_FIELD2 + 10).contains(&id) => Some((id - A_SHEET_FIELD2) as usize + 2),
        _ if (A_SHEET_FIELD12..A_SHEET_END).contains(&id) => Some((id - A_SHEET_FIELD12) as usize + 12),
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
        let own = [A_SHEET, A_SHEET_WHERE, A_SHEET_NOTE, A_SHEET_ERROR, A_SHEET_CANCEL, A_SHEET_GO, A_SHEET_ROBOTS, A_SHEET_MATCH];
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
/// MB-1190: a command's form's hint after one Esc with something typed
pub const DISCARD_HINT: &str = "Esc again to discard what you typed";
/// Post, Create
pub const A_SHEET_GO: u64 = 68_007;
/// New DM's Robots heading
pub const A_SHEET_ROBOTS: u64 = 68_008;
/// Sign in's 4 digits to type on the Mac, while a claim waits (MB-1012)
pub const A_SHEET_MATCH: u64 = 68_009;
/// New Thread's files: A_SHEET_CHIP0 + the chip's place, its × A_SHEET_CHIP_CLEAR0 + the place
pub const A_SHEET_CHIP0: u64 = 68_020;
pub const A_SHEET_CHIP_CLEAR0: u64 = 68_060;
const CHIPS: usize = 40;
/// New DM's rows: A_SHEET_ROW0 + the row's place
pub const A_SHEET_ROW0: u64 = 68_100;
pub const A_SHEET_END: u64 = 69_000;
const ROWS: usize = (A_SHEET_FIELD12 - A_SHEET_ROW0) as usize;

/// A sheet as macOS 26 draws a SwiftUI `.sheet`: on the system's sheet colour, with 26 pt corners and no edge.
pub(crate) fn sheet_card(p: &Palette) -> gpui::Div {
    div().relative().flex().flex_col().rounded(pt(looks::SHEET_RADIUS)).bg(looks::sheet_fill(p)).shadow_lg()
}

/// The window dimmed, as macOS dims it under a sheet, with `sheet` in its middle.
pub(crate) fn over_window(p: &Palette, sheet: impl IntoElement) -> gpui::Div {
    div().absolute().top_0().left_0().size_full().flex().justify_center().items_center().bg(looks::sheet_scrim(p)).child(sheet)
        .children(crate::terminals::Terminals::cover())
}

/// What the sheet makes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Thread,
    Channel,
    Dm,
    /// the channels you're not in, to join (MB-821)
    Browse,
    /// Next's sign-in to `[board] url` (VEL-44), with a pairing link
    SignIn,
    /// a thread's new title (VEL-104; thread_writes.rs), as Swift's "Rename thread" alert: the thread in `Sheet::thread`
    Rename,
    /// VEL-103: an extension's credential form (secret_form.rs), as SecretSheet's form mode: a label when its item has
    /// one, the value (dots) checked against its pattern, who else may use it; the form in `Sheet::secret`'s `form`
    Credential,
    /// VEL-105 step 6: words a profile keeps (profile_sheets.rs), as ProfileView's Description editor: one text, its
    /// count under it, Save; what it changes in `Sheet::words`
    Words,
    /// VEL-105 step 6b: an agent's Edit how it runs (profile_sheets.rs), as AgentSettingsEditor: its nine rows, the
    /// choices turned with ←→ or Space; whose in `Sheet::agent_form`
    Agent,
    /// EXT-197: an extension's command's machine and missing values (machine_sheet.rs); what it asks in `Sheet::pick`
    Machine,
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
            Kind::Thread => "New channel",
            Kind::Channel => "New channel",
            Kind::Dm => "Message someone",
            Kind::Browse => "Browse channels",
            Kind::SignIn => "Sign in",
            Kind::Rename => "Rename channel",
            Kind::Credential => "Add a credential",
            Kind::Words => "Description",
            Kind::Agent => "How it runs",
            Kind::Machine => "Which machine?",
        }
    }
}

/// What the sign-in sheet says once the token is kept: the board opens at the next launch.
pub const SIGNED_IN: &str = "Signed in: quit and open Next again";
/// ... and while a claim on a board on your Wi-Fi waits for the Mac's Allow (MB-1012)
pub const WAITING: &str = "Waiting for your Mac\u{2026}";

/// Signing in to `[board] url` while the sheet is [`Kind::SignIn`].
pub struct SignIn {
    /// `[board] url`; adding a workspace, its link's once Sign in reads it
    pub board: String,
    /// Add a Workspace… (MB-1226): a link for any board, then in the switcher's list (workspaces.rs)
    pub adding: bool,
    /// this Mac's name, its Keychain and the network (a stand-in in tests)
    pub here: Arc<dyn sign_in::Here>,
    /// Sign in was asked for: waiting for core's answer
    pub busy: bool,
    /// signed in: Next's token is kept
    pub done: bool,
    /// a board on your Wi-Fi: the 4 digits to type on the Mac while its claim waits (MB-1012)
    pub allow: Option<String>,
    /// set when the sheet goes: the claim stops waiting
    pub stop: Arc<AtomicBool>,
    /// the link whose new key was asked about (sign_in::NEW_KEY): Sign in again with it trusts that key
    pub new_key: Option<String>,
}

impl Drop for SignIn {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// A click from the accessibility tree, done on the next frame: it moves the keys, so it waits for the window.
#[derive(Clone, Debug, PartialEq)]
pub enum Deferred {
    Go,
    Cancel,
    /// New Thread's Attach Files…: the file picker
    Attach,
    /// New DM: the DM with this handle; Browse: this channel
    Open(String),
    /// the keys to this field
    Field(usize),
    /// EXT-197: the other side of an open form (Sign in yourself | Enter values)
    SignIn,
}

/// The sheet while it's up.
pub struct Sheet {
    pub kind: Kind,
    /// its fields, in Tab's order: Title and the text; Name and Topic; who it's with
    pub fields: Vec<Entity<TextInput>>,
    /// the field with the keys
    pub at: usize,
    /// New DM: the row picked, by handle; Browse: by channel; None: the first
    pub picked: Option<String>,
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
    /// VEL-103: a credential form: what it stores (secret_form.rs)
    pub secret: Option<super::secret_form::Asked>,
    /// VEL-105 step 6: a words sheet: what it changes and what was there (profile_sheets.rs)
    pub words: Option<super::profile_sheets::Wanted>,
    /// VEL-105 step 6b: Edit how it runs: whose, as it was, and its choices (profile_sheets.rs)
    pub agent_form: Option<super::profile_sheets::AgentSheet>,
    /// EXT-197: the picker's command (machine_sheet.rs)
    pub pick: Option<super::machine_sheet::Picking>,
    /// EXT-197: stepped aside while you sign in in the pane beside the thread (secret_form.rs): not drawn, no keys
    pub aside: bool,
    /// and back once it's saved: what's in the vault
    pub saved: Option<String>,
    /// a timer draws the chips again while one goes up
    pub watching: bool,
    /// MB-1190: a command's form: what its fields held as it opened, and what they held at the first Esc, as hashes
    /// (never the values): Esc with something typed asks for a second Esc before it's discarded
    pub opened_with: Option<u64>,
    pub discard_at: Option<u64>,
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

/// New Thread's as Esc put it away: whether it has words, and how many files.
pub(super) fn put_away() -> (bool, usize) {
    (DRAFT.with(|d| *d.borrow() != Default::default()), DRAFT_FILES.with(|f| f.borrow().len()))
}

fn is_robot(m: &Member) -> bool {
    m.kind.as_known() == Some(pb::member::Kind::KIND_ROBOT)
}

/// Browse's second line for a channel: what it's for, else its topic, else when it was last posted in.
pub fn browse_line(c: &Channel, now: i64) -> String {
    next_board::sidebar_groups::second_line(c).unwrap_or_else(|| match c.last_post_at.as_option() {
        Some(t) => format!("Last post {}", super::list::ago(t.seconds, now)),
        None => "No posts yet".into(),
    })
}

/// Why Browse has no rows: still looking, core's words when it couldn't, or nothing left to join.
pub fn browse_empty(load: &next_board::ListLoad, query: &str) -> String {
    match load {
        next_board::ListLoad::Loading => "Loading\u{2026}".into(),
        next_board::ListLoad::Failed { why, .. } => format!("Can't load: {why}"),
        next_board::ListLoad::Loaded if query.trim().is_empty() => "You're in every channel".into(),
        next_board::ListLoad::Loaded => "No channel matches".into(),
    }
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
            Kind::Thread => vec![field(cx, "Name", 1), field(cx, "What's it about? @mention people or agents", 8)],
            Kind::Channel => vec![field(cx, "e.g. thumbnails", 1), field(cx, "What it's for (optional)", 1)],
            Kind::Dm => vec![field(cx, "Name or @handle", 1)],
            Kind::Browse => vec![field(cx, "Name or topic", 1)],
            Kind::SignIn => vec![field(cx, "pointman://pair?url=…&code=…", 1)],
            Kind::Rename => vec![field(cx, "Name", 1)],
            // VEL-103: never shown: a credential's form puts its own fields in place of this as it opens (secret_form.rs)
            Kind::Credential => vec![field(cx, "", 1)],
            // VEL-105 step 6: Swift's TextEditor has no placeholder; what's there now is put in as it opens
            Kind::Words => vec![field(cx, "", 8)],
            // VEL-105 step 6b: Machine, Folder, App, Model, Tools, Keep its session open and the three limits, filled as
            // the sheet opens (profile_sheets.rs)
            Kind::Agent => ["", "~/Documents/project", "", "its default", "", "", "0", "0", "0"].iter().map(|ph| field(cx, ph, 1)).collect(),
            // EXT-197: the words, then a field for each value it needs, put in as it opens (machine_sheet.rs)
            Kind::Machine => vec![field(cx, "", 1)],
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
            // MB-1225: text too long for a post, a file beside the words
            fields[1].update(cx, |f, _| f.set_paste_limit(next_reply::TEXT_MAX));
            cx.subscribe(&fields[1], |r: &mut Root, _, e: &PastedLong, cx| {
                let n = r.sheet.as_ref().map_or(0, |s| s.files.len()) + 1;
                r.sheet_add_file(next_reply::text_file(n, e.0.clone()), None, cx);
            })
            .detach();
        }
        if kind == Kind::Browse {
            self.board.borrow_mut().browse("");
        }
        if matches!(kind, Kind::Dm | Kind::Browse) {
            // what's typed picks the first again (Swift's onChange of the query), and asks core for Browse's
            cx.subscribe(&fields[0], |r: &mut Root, f, _: &Changed, cx| {
                let Some(s) = r.sheet.as_mut() else { return };
                s.picked = None;
                if s.kind == Kind::Browse {
                    let words = f.read(cx).value().to_string();
                    r.board.borrow_mut().browse(&words);
                }
                cx.notify();
            })
            .detach();
        }
        window.focus(&fields[0].focus_handle(cx));
        self.refs = None;
        self.status.clear();
        let going = !files.is_empty();
        self.sheet = Some(Sheet { kind, fields, at: 0, picked: None, error: None, typing, deferred: None, sign_in: None, thread: None, files, watching: false, secret: None, words: None, agent_form: None, pick: None, aside: false, saved: None, opened_with: None, discard_at: None });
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
            s.sign_in = Some(SignIn { board, adding: false, here, busy: false, done: false, allow: None, stop: Arc::default(), new_key: None });
        }
    }

    /// Add a Workspace…: the sign-in sheet for any board's link.
    pub fn open_add_workspace(&mut self, here: Arc<dyn sign_in::Here>, window: &mut Window, cx: &mut Context<Self>) {
        self.open_sign_in(String::new(), here, window, cx);
        if let Some(i) = self.sheet.as_mut().and_then(|s| s.sign_in.as_mut()) {
            i.adding = true;
        }
    }

    /// A Mac with no workspace yet (MB-1230): Add a Workspace, alone in the window until one is added.
    pub fn open_first_workspace(&mut self, here: Arc<dyn sign_in::Here>, window: &mut Window, cx: &mut Context<Self>) {
        self.open_add_workspace(here, window, cx);
        self.welcome = true;
    }

    /// Where the sign-in sheet's link comes from: its board's, or any's.
    fn sign_in_where(&self) -> &'static str {
        match self.sheet.as_ref().and_then(|s| s.sign_in.as_ref()) {
            Some(i) if i.adding => sign_in::WHERE_ANY,
            i => sign_in::where_for(i.map_or("", |i| i.board.as_str())),
        }
    }

    /// The sheet's title: its kind's, and Sign in's board.
    pub fn sheet_title(&self) -> String {
        match self.sheet.as_ref().and_then(|s| s.sign_in.as_ref()) {
            Some(i) if i.adding => "Add a workspace".into(),
            Some(i) => format!("Sign in to {}", next_live::test_board::host(&i.board).unwrap_or_else(|| i.board.clone())),
            // dd-tasks: the Rename sheet names what it renames (sidebar_menu.rs)
            None => self
                .sheet
                .as_ref()
                .map(|s| match (s.kind, s.thread.as_deref()) {
                    (Kind::Rename, Some(t)) if t.starts_with("ch_") => "Rename channel".to_string(),
                    (Kind::Rename, Some(t)) if t.starts_with("group:") => "Rename group".to_string(),
                    (Kind::Rename, Some(t)) if t.starts_with("new-group:") => "New group".to_string(),
                    // VEL-105 step 6: what it changes (profile_sheets.rs)
                    (Kind::Words, _) => self.words_title(),
                    (Kind::Agent, _) => self.agent_title(),
                    (Kind::Machine, _) => s.pick.as_ref().map(|p| format!("/{} {}", p.pick.ext, p.pick.verb)).unwrap_or_default(),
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
        } else if i.allow.is_some() {
            Some(WAITING)
        } else if i.busy {
            Some("Signing in…")
        } else {
            None
        }
    }

    /// Sign in: reads the link, then trades its code for Next's token off the main thread. A link it won't take is said
    /// at once; core's answer comes back to [`Root::signed_in`]. A board on your Wi-Fi's link (a pin in it) is claimed
    /// instead: the sheet shows the 4 digits to type on the Mac, and its Allow comes back the same way.
    fn sign_in_go(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.sheet_values(cx).into_iter().next().unwrap_or_default();
        let Some(s) = self.sheet.as_mut() else { return };
        let Some(i) = s.sign_in.as_mut() else { return };
        let new_key = i.new_key.as_deref() == Some(text.trim());
        let read = if i.adding { sign_in::parse_any(&text) } else { sign_in::parse(&text, &i.board) };
        let link = match read {
            Ok(link) => {
                if i.adding {
                    i.board = link.url.clone();
                }
                link
            }
            Err(why) => {
                s.error = Some(why);
                cx.notify();
                return;
            }
        };
        i.busy = true;
        s.error = None;
        let (board, here, stop) = (i.board.clone(), i.here.clone(), i.stop.clone());
        cx.spawn_in(window, async move |this, cx| {
            let bg = cx.background_executor().clone();
            let done = if link.pin.is_none() {
                bg.spawn(async move { sign_in::redeem(&link, &board, &*here) }).await
            } else {
                let (l, b, h) = (link.clone(), board.clone(), here.clone());
                match bg.spawn(async move { sign_in::claim(&l, &b, &*h, new_key) }).await {
                    Err(why) => Err(why),
                    Ok(claim) => {
                        let digits = claim.r#match.clone();
                        let _ = this.update_in(cx, |r, _, cx| r.sign_in_allow(digits, cx));
                        bg.spawn(async move {
                            let stopped = || stop.load(Ordering::Relaxed);
                            sign_in::wait(&link, &board, &*here, || sign_in::poll(&claim), sign_in::ASK_EVERY, &stopped)
                        })
                        .await
                    }
                }
            };
            let _ = this.update_in(cx, |r, window, cx| r.signed_in(done, window, cx));
        })
        .detach();
        cx.notify();
    }

    /// A claim is waiting for the Mac: the sheet shows the digits to type there.
    pub(crate) fn sign_in_allow(&mut self, digits: String, cx: &mut Context<Self>) {
        if let Some(i) = self.sheet.as_mut().and_then(|s| s.sign_in.as_mut()) {
            (i.allow, i.busy) = (Some(digits), true);
        }
        cx.notify();
    }

    /// Core's answer to Sign in: signed in (the sheet and the status line say to open Next again), or its refusal under
    /// the field, the link kept to try again.
    pub fn signed_in(&mut self, done: Result<(), String>, window: &mut Window, cx: &mut Context<Self>) {
        let adding = self.sheet.as_ref().and_then(|s| s.sign_in.as_ref()).filter(|i| i.adding).map(|i| i.board.clone());
        let done = match (adding, done) {
            (Some(url), Ok(())) => match self.workspace_added(&url, window, cx) {
                Ok(()) => return,
                Err(why) => Err(why),
            },
            (_, done) => done,
        };
        // a new key for a board paired already: asked, and Sign in with the same link trusts it
        let asked = matches!(&done, Err(e) if e == sign_in::NEW_KEY).then(|| self.sheet_values(cx).into_iter().next().unwrap_or_default().trim().to_string());
        if done.is_ok() {
            // a board that was signed out takes the new token and carries on (signed_out.rs); else Next opens again
            self.status = if self.signed_in_again() { super::signed_out::SIGNED_IN_AGAIN } else { SIGNED_IN }.into();
        }
        if let Some(s) = self.sheet.as_mut().filter(|s| s.kind == Kind::SignIn) {
            if let Some(i) = s.sign_in.as_mut() {
                i.busy = false;
                i.done = done.is_ok();
                i.allow = None;
                i.new_key = asked;
            }
            s.error = done.err();
        }
        cx.notify();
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

    /// Browse's rows for what's typed, as core found them; None while it looks.
    pub fn sheet_channels(&self, cx: &gpui::App) -> Option<Vec<Channel>> {
        let s = self.sheet.as_ref().filter(|s| s.kind == Kind::Browse)?;
        self.board.borrow().browsed(s.fields[0].read(cx).value())
    }

    /// Browse's row picked: the one ↑↓ went to, else the first.
    pub fn sheet_picked_channel(&self, cx: &gpui::App) -> Option<Channel> {
        let list = self.sheet_channels(cx)?;
        let picked = self.sheet.as_ref().and_then(|s| s.picked.clone());
        picked.and_then(|id| list.iter().find(|c| c.id == id).cloned()).or_else(|| list.first().cloned())
    }

    /// Whether Create would go now (Swift's canPost, and Create's disabled while the name is blank).
    pub fn sheet_can_go(&self, cx: &gpui::App) -> bool {
        let Some(s) = &self.sheet else { return false };
        let v = self.sheet_values(cx);
        match s.kind {
            Kind::Thread => !v[0].trim().is_empty() && !self.sheet_uploading(),
            Kind::Channel => !v[0].trim().is_empty(),
            Kind::Dm => self.sheet_picked(cx).is_some(),
            Kind::Browse => self.sheet_picked_channel(cx).is_some(),
            Kind::SignIn => s.sign_in.as_ref().is_some_and(|i| !i.busy && !i.done) && !v[0].trim().is_empty(),
            Kind::Rename => !v[0].trim().is_empty(),
            // a credential in the vault: Done
            Kind::Credential => s.saved.is_some() || self.credential_ready(&v),
            Kind::Words => self.words_ready(&v),
            Kind::Agent => self.agent_ready(&v),
            Kind::Machine => self.pick_ready(&v),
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

    /// MB-1190: the sheet's fields as one hash, to tell whether anything's been typed since (never kept as values)
    pub(crate) fn sheet_hash(&self, cx: &gpui::App) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.sheet_values(cx).hash(&mut h);
        h.finish()
    }

    /// MB-1190: a command's form with something typed, already Esc'd once with just that typed: the next Esc discards it.
    pub(crate) fn discard_armed(&self, cx: &gpui::App) -> bool {
        self.sheet.as_ref().and_then(|s| s.discard_at).is_some_and(|at| at == self.sheet_hash(cx))
    }

    /// Esc, Cancel or Close: the sheet goes, and a command's form given up (MB-1190) cancels its card. A form that's
    /// done (Done), or one that goes because the app went to the background, leaves its card as it is. A command's form
    /// with something typed stays at the first Esc, its hint saying a second discards it; typing puts it back.
    pub fn dismiss_sheet(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // the first workspace's stays: there's nothing behind it. A claim waiting for the Mac stops, and says so
        if self.welcome {
            if let Some(i) = self.sheet.as_mut().and_then(|s| s.sign_in.as_mut()).filter(|i| i.allow.is_some()) {
                std::mem::take(&mut i.stop).store(true, Ordering::Relaxed);
            }
            return;
        }
        let card = self.sheet.as_ref().filter(|s| s.kind == Kind::Credential && s.saved.is_none()).and_then(|s| s.secret.as_ref()?.post.clone());
        if card.is_some() && !self.discard_armed(cx) {
            let now = self.sheet_hash(cx);
            if let Some(s) = self.sheet.as_mut().filter(|s| s.opened_with.is_some_and(|o| o != now)) {
                s.discard_at = Some(now);
                return cx.notify();
            }
        }
        if let Some(post) = card {
            // a sign-in under way goes with it, so a late answer doesn't bring the form back
            self.signing = None;
            if let Err(why) = self.board.borrow_mut().cancel_command(&post) {
                self.status = why;
            }
        }
        self.close_sheet(window, cx);
    }

    /// The keys to field `at`.
    pub(super) fn sheet_field(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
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
        let (kind, sheet_files) = (s.kind, s.files.clone());
        if kind == Kind::SignIn {
            return self.sign_in_go(window, cx);
        }
        if kind == Kind::Rename {
            return self.rename_go(window, cx);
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
        if kind == Kind::Machine {
            return self.pick_go(window, cx);
        }
        let v = self.sheet_values(cx);
        let made = match kind {
            Kind::Thread => {
                let files: Vec<Attachment> = sheet_files.iter().map(|f| f.file.clone()).collect();
                // their uploads, in their order: none where the board takes files as it posts
                let tickets: Vec<u64> = sheet_files.iter().map_while(|f| f.ticket).collect();
                let tickets = if tickets.len() == files.len() { tickets } else { vec![] };
                let out = Outgoing { text: v[1].trim().to_string(), files, ..Default::default() };
                self.board.borrow_mut().create_channel_with(v[0].trim(), None, &out, &tickets).map(|c| c.id)
            }
            Kind::Channel => {
                let topic = Some(v[1].as_str()).filter(|t| !t.is_empty());
                self.board.borrow_mut().create_channel(v[0].trim(), topic).map(|c| c.id)
            }
            Kind::Dm => {
                let handle = self.sheet_picked(cx).map(|m| m.handle).unwrap_or_default();
                self.board.borrow_mut().open_dm(&handle).map(|c| c.id)
            }
            Kind::Browse => {
                let Some(c) = self.sheet_picked_channel(cx) else { return };
                self.board.borrow_mut().join_channel(&c.id).map(|()| c.id)
            }
            Kind::SignIn | Kind::Rename | Kind::Credential | Kind::Words | Kind::Agent | Kind::Machine => return,
        };
        match made {
            Ok(channel) => {
                if kind == Kind::Thread {
                    DRAFT.with(|d| *d.borrow_mut() = Default::default());
                }
                self.sheet = None;
                window.focus(&self.focus);
                self.refresh_rows();
                self.open_channel_by_id(&channel);
                self.area = Area::Thread;
            }
            Err(why) => {
                if let Some(s) = self.sheet.as_mut() {
                    s.error = Some(why);
                }
            }
        }
        cx.notify();
    }

    /// New DM's ↑↓: the next (1) or previous (-1) person in the list, from the one picked (Swift's `move`).
    fn sheet_move(&mut self, by: i32, cx: &mut Context<Self>) {
        let list: Vec<String> = match self.sheet_channels(cx) {
            Some(channels) => channels.into_iter().take(ROWS).map(|c| c.id).collect(),
            None => self.sheet_people(cx).into_iter().map(|m| m.handle).collect(),
        };
        let here = self
            .sheet_picked_channel(cx)
            .map(|c| c.id)
            .or_else(|| self.sheet_picked(cx).map(|m| m.handle))
            .and_then(|k| list.iter().position(|h| *h == k));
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
        // VEL-231: who else may use it's list and chips take their keys first
        let credential = self.sheet.as_ref().is_some_and(|s| !s.aside && s.kind == Kind::Credential);
        if credential && ks.modifiers.number_of_modifiers() == 0 && self.access_key(&ks.key, cx) {
            return Some(true);
        }
        let s = self.sheet.as_ref().filter(|s| !s.aside)?;
        let (kind, at, n) = (s.kind, s.at, s.fields.len());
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
        // EXT-197: an open form's values (keys.toml's form.*): add one, show or hide it, remove it; a required row's
        // name takes nothing typed, and Return in a row's name goes on to its value
        let page = s.secret.as_ref().and_then(|a| a.page()).filter(|_| s.saved.is_none());
        // MB-1052: a form that signs in by itself: Return is Sign in, wherever the keys are
        let browser = s.secret.as_ref().is_some_and(super::secret_form::Asked::browser) && s.saved.is_none();
        // MB-1052: a credential that's in the vault has only Done: Return is Done from any field
        let saved = kind == Kind::Credential && s.saved.is_some();
        let row = s.secret.as_ref().and_then(|a| a.row_of(at).map(|(r, value)| (value, a.rows.as_ref().is_some_and(|rs| rs.rows[r].fixed))));
        // EXT-197: ⌘1 Sign in yourself, ⌘2 Enter values; Tab and Return go through the fields shown, in their order
        let shown = s.secret.as_ref().map(|a| a.shown()).filter(|v| !v.is_empty());
        // VEL-231: ⌘R while who's here couldn't be checked: read them again and add (Return does too)
        if kind == Kind::Credential && cmd && ks.key == "r" && s.secret.as_ref().is_some_and(|a| a.who.unchecked()) {
            self.credential_go(window, cx);
            return Some(true);
        }
        if kind == Kind::Credential && s.secret.as_ref().is_some_and(|a| a.page().is_some()) && cmd && matches!(ks.key.as_str(), "1" | "2") {
            self.credential_side(ks.key == "1", window, cx);
            return Some(true);
        }
        if let Some(order) = shown.as_ref().filter(|_| kind == Kind::Credential) {
            let here = order.iter().position(|i| *i == at).unwrap_or(0);
            let to = match ks.key.as_str() {
                "tab" if plain => Some(order[(here + 1) % order.len()]),
                "tab" if shift => Some(order[(here + order.len() - 1) % order.len()]),
                // Return in the label goes on to what's after it
                "enter" if plain && label_first && at == 0 && !saved => order.get(1).copied(),
                _ => None,
            };
            if let Some(to) = to {
                self.sheet_field(to, window, cx);
                return Some(true);
            }
        }
        // (Enter values' side only: Sign in yourself's has no values)
        if kind == Kind::Credential && s.secret.as_ref().is_some_and(|a| a.rows.is_some() && !(a.yourself && a.page().is_some())) {
            let pressed = next_actions::Stroke::from_gpui(ks);
            let is = |id: &str| pressed.as_ref().is_some_and(|p| self.keys.keys(id).iter().any(|t| t.single() == Some(p)));
            let action = ["form.add_value", "form.show_value", "form.remove_value"].into_iter().find(|id| is(id));
            match action {
                Some("form.add_value") => self.add_value(window, cx),
                Some("form.show_value") => self.toggle_value(cx),
                Some(_) => self.remove_value(window, cx),
                None => {}
            }
            if action.is_some() {
                return Some(true);
            }
            if row == Some((false, true)) && !m.platform && !matches!(ks.key.as_str(), "tab" | "escape" | "enter") {
                return Some(true);
            }
        }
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
            "escape" if plain => self.dismiss_sheet(window, cx),
            "tab" if plain => self.sheet_field((at + 1) % n, window, cx),
            "tab" if shift => self.sheet_field((at + n - 1) % n, window, cx),
            "enter" if cmd && matches!(kind, Kind::Thread | Kind::Words | Kind::Agent | Kind::Machine) => self.sheet_go(window, cx),
            "enter" if plain => match (kind, at) {
                (Kind::Thread, 0) => self.sheet_field(1, window, cx),
                (Kind::Credential, _) if saved => self.sheet_go(window, cx),
                (Kind::Credential, _) if browser => self.sign_in_browser(cx),
                (Kind::Credential, 0) if label_first => self.sheet_field(1, window, cx),
                (Kind::Credential, _) if matches!(row, Some((false, _))) => self.sheet_field(at + 1, window, cx),
                (Kind::Credential, _) if page == Some(at) => self.sign_in_yourself(cx),
                // VEL-105 step 6: a words sheet's Return breaks the line too (⌘↩ saves, as Swift's Save); EXT-197: and a
                // picker's field of several lines (⌘↩ runs)
                (Kind::Thread, _) | (Kind::Words, _) | (Kind::Machine, _) if kind != Kind::Machine || self.pick_lines(at) => {
                    let sel = field.read(cx).selection();
                    field.update(cx, |f, cx| f.replace_range(sel, "\n", cx));
                }
                _ => self.sheet_go(window, cx),
            },
            "down" if plain && matches!(kind, Kind::Dm | Kind::Browse) => self.sheet_move(1, cx),
            "up" if plain && matches!(kind, Kind::Dm | Kind::Browse) => self.sheet_move(-1, cx),
            "down" if plain && kind == Kind::Machine && !self.pick_lines(at) => self.pick_step(1, cx),
            "up" if plain && kind == Kind::Machine && !self.pick_lines(at) => self.pick_step(-1, cx),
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
            Deferred::Cancel => self.dismiss_sheet(window, cx),
            Deferred::Attach => self.sheet_choose(cx),
            Deferred::Open(handle) => {
                if let Some(s) = self.sheet.as_mut() {
                    s.picked = Some(handle);
                }
                self.sheet_go(window, cx);
            }
            Deferred::Field(at) => self.sheet_field(at, window, cx),
            Deferred::SignIn => {
                let yourself = self.sheet.as_ref().and_then(|s| s.secret.as_ref()).is_some_and(|a| !a.yourself);
                self.credential_side(yourself, window, cx);
            }
        }
    }

    /// The sheet's go button: Post, Create, Sign in (Signing in… while it waits); None: New DM's rows go, and a
    /// sign-in that's done has nothing more to do.
    pub(crate) fn sheet_go_label(&self) -> Option<&'static str> {
        match self.sheet.as_ref()?.kind {
            Kind::Thread => Some("Create"),
            Kind::Channel => Some("Create"),
            Kind::Rename => Some("Save"),
            Kind::Credential if self.sheet.as_ref().and_then(|s| s.secret.as_ref()).is_some_and(|a| a.busy) => Some("Adding\u{2026}"),
            // EXT-197: their keys on them, as the picker's
            Kind::Credential if self.sheet.as_ref().is_some_and(|s| s.saved.is_some()) => Some("Done  \u{21a9}"),
            Kind::Credential if self.sheet.as_ref().and_then(|s| s.secret.as_ref()).is_some_and(|a| a.yourself && a.page().is_some()) => {
                Some(if self.signing.is_some() { "Signing in\u{2026}" } else { "Sign in  \u{21a9}" })
            }
            Kind::Credential if self.sheet.as_ref().and_then(|s| s.secret.as_ref()).is_some_and(super::secret_form::Asked::browser) => Some(
                if self.signing.is_some() {
                    "Signing in\u{2026}"
                } else if self.sheet.as_ref().is_some_and(|s| s.error.is_some()) {
                    "Sign in again  \u{21a9}"
                } else {
                    "Sign in  \u{21a9}"
                },
            ),
            Kind::Credential => Some("Add  \u{21a9}"),
            Kind::Words => Some("Save"),
            Kind::Agent => Some("Save"),
            // EXT-197: its key on it, as macOS's default button
            Kind::Machine if self.sheet.as_ref().is_some_and(|s| self.pick_lines(s.at)) => Some("Run  \u{2318}\u{21a9}"),
            Kind::Machine => Some("Run  \u{21a9}"),
            Kind::Dm | Kind::Browse => None,
            Kind::SignIn => match self.sign_in_note() {
                Some(SIGNED_IN) => None,
                Some(_) => Some("Signing in…"),
                None if self.sheet.as_ref().and_then(|s| s.sign_in.as_ref()).is_some_and(|i| i.new_key.is_some()) => Some("Trust the new key"),
                None => Some("Sign in"),
            },
        }
    }

    /// Cancel, or Close once a sign-in is done; None: a credential that's in the vault has only Done (MB-1052).
    pub(crate) fn sheet_cancel_label(&self) -> Option<&'static str> {
        let s = self.sheet.as_ref()?;
        if s.kind == Kind::Credential && s.saved.is_some() {
            return None;
        }
        if self.welcome && s.sign_in.as_ref().is_none_or(|i| i.allow.is_none()) {
            return None;
        }
        if matches!(s.kind, Kind::Machine | Kind::Credential) {
            return Some("Cancel  esc");
        }
        Some(if self.sign_in_note() == Some(SIGNED_IN) { "Close" } else { "Cancel" })
    }

    /// The sheet over the window, while it's up, as Sheets.swift draws New Thread, New Channel and New DM: a title3
    /// heading, the fields, then Cancel and the filled go button at the trailing edge.
    pub(super) fn sheet_element(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let s = self.sheet.as_ref().filter(|s| !s.aside)?;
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
        let mut body = div().flex().flex_col().gap(pt(if matches!(s.kind, Kind::Dm | Kind::Browse) { Space::M } else { 14. })).p(pt(20.));
        body = body.child(div().text_size(TypeStyle::Title3.rems()).font_weight(FontWeight::BOLD).child(self.sheet_title()));
        match s.kind {
            Kind::Thread => {
                body = body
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
            Kind::Browse => {
                let list = self.sheet_channels(cx);
                let picked = self.sheet_picked_channel(cx).map(|c| c.id);
                let load = self.board.borrow().browse_load(s.fields[0].read(cx).value());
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
                let now = next_board::unix_now();
                for (pos, c) in list.iter().flatten().enumerate().take(ROWS) {
                    let on = picked.as_deref() == Some(c.id.as_str());
                    let id = c.id.clone();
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
                            .child(next_theme::icon(crate::sidebar::CHANNEL_ICON).size(TypeStyle::Body.size()).color(p.dim))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(pt(2.))
                                    .child(div().text_size(TypeStyle::Body.rems()).font_weight(FontWeight::MEDIUM).truncate().child(next_board::title(c)))
                                    .child(caption(browse_line(c, now)).line_clamp(1)),
                            )
                            .child(caption("Join".into()))
                            .on_click(cx.listener(move |r, _, window, cx| {
                                if let Some(s) = r.sheet.as_mut() {
                                    s.picked = Some(id.clone());
                                }
                                r.sheet_go(window, cx);
                            })),
                    );
                }
                if list.as_ref().is_none_or(|l| l.is_empty()) {
                    rows = rows.child(div().p(pt(Space::M)).text_color(p.dim).child(browse_empty(&load, s.fields[0].read(cx).value())));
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
            // VEL-103: how to get it, the label (when its item has one), the value (dots) and what's wrong with either,
            // what it's stored as, then who else may use it (secret_form.rs)
            Kind::Credential => {
                if let Some((f, a)) = s.secret.as_ref().and_then(|a| Some((a.form.clone()?, a))) {
                    let Some((label_ix, value_ix, who_ix)) = a.fields() else { return None };
                    let v = self.sheet_values(cx);
                    let label = a.label(&v);
                    let value = v.get(value_ix).cloned().unwrap_or_default();
                    let warn = |text: String| div().text_size(TypeStyle::Caption.rems()).font_weight(FontWeight::MEDIUM).text_color(p.alert).child(text);
                    // EXT-197: an open form that signs in (browser's) opens on Sign in yourself, Enter values one key away;
                    // every field under its label, one line of help a side, the sealing in one line at the foot
                    let page = a.page();
                    if let Some(help) = f.form.help.clone().filter(|_| page.is_none()) {
                        body = body.child(div().text_size(TypeStyle::Callout.rems()).child(help));
                    }
                    if let Some(li) = label_ix {
                        body = body.child(caption("Label".into())).child(boxed(field_node(li), &s.fields[li], s.at == li));
                        if !label.is_empty() && !f.form.label_ok(&label) {
                            body = body.child(warn(f.form.label_rule().to_string()));
                        }
                    }
                    if page.is_some() {
                        let side = |id: &'static str, words: &'static str, on: bool, yourself: bool| {
                            div()
                                .id(id)
                                .flex_1()
                                .flex()
                                .justify_center()
                                .gap(pt(Space::XS))
                                .py(pt(3.))
                                .rounded(pt(Radius::CHIP))
                                .cursor_pointer()
                                .text_size(TypeStyle::Callout.rems())
                                .when(on, |d| d.bg(looks::control_fill(&p)).font_weight(FontWeight::SEMIBOLD))
                                .child(words)
                                .child(div().text_color(p.dim).child(if yourself { "\u{2318}1" } else { "\u{2318}2" }))
                                .on_click(cx.listener(move |r, _, window, cx| r.credential_side(yourself, window, cx)))
                        };
                        body = body.child(
                            div()
                                .relative()
                                .flex()
                                .p(pt(2.))
                                .rounded(pt(Radius::CHIP))
                                .border_1()
                                .border_color(looks::field_edge(&p))
                                .child(track(&self.rects, A_SHEET_NOTE))
                                .child(side("sheet-side-yourself", "Sign in yourself", a.yourself, true))
                                .child(side("sheet-side-values", "Enter values", !a.yourself, false)),
                        );
                    }
                    match page.filter(|_| a.yourself) {
                        // Sign in yourself (EXT-156): the page it starts at, and where it's got to
                        Some(pi) => {
                            let now = self.signing.as_ref().and_then(|_| self.board.borrow().form_sign_in()).and_then(Result::ok);
                            let typed = v.get(pi).cloned().unwrap_or_default();
                            body = body.child(caption("Sign-in page".into())).child(boxed(field_node(pi), &s.fields[pi], s.at == pi));
                            if !typed.trim().is_empty() && next_board::agents_writes::start_page(&typed).is_none() {
                                body = body.child(warn("The sign-in page is an https:// link.".into()));
                            }
                            body = body.child(caption(super::secret_form::sign_in_line(&f, now.as_ref())));
                        }
                        None => {
                        // EXT-197: an open form's rows (MB-926): each value's name and the value, shown or hidden, and
                        // what's wrong with it; then Add a value
                        match a.typed(&v) {
                            Some(rows) => {
                                let more = rows.rows.len() > 1;
                                for (r, row) in rows.rows.iter().enumerate() {
                                    let (n, at) = (value_ix + 2 * r, value_ix + 2 * r + 1);
                                    let chip = |id: &'static str, words: &'static str| {
                                        div().id((id, r)).flex_none().px(pt(6.)).py(pt(3.)).rounded(pt(Radius::CHIP)).cursor_pointer()
                                            .bg(looks::control_fill(&p)).text_size(TypeStyle::Caption.rems()).child(words)
                                    };
                                    let line = div()
                                        .flex()
                                        .items_center()
                                        .gap(pt(Space::S))
                                        .child(div().w(pt(140.)).flex_none().child(boxed(field_node(n), &s.fields[n], s.at == n)))
                                        .child(div().flex_1().min_w_0().child(boxed(field_node(at), &s.fields[at], s.at == at)))
                                        .child(chip("open-show", if row.plain { "Shown" } else { "Hidden" }).on_click(cx.listener(move |r, _, _, cx| {
                                            if let Some(s) = r.sheet.as_mut() {
                                                s.at = at;
                                            }
                                            r.toggle_value(cx);
                                        })))
                                        .when(!row.fixed && more, |d| {
                                            d.child(chip("open-remove", "\u{2715}").on_click(cx.listener(move |r, _, window, cx| {
                                                if let Some(s) = r.sheet.as_mut() {
                                                    s.at = at;
                                                }
                                                r.remove_value(window, cx);
                                            })))
                                        });
                                    body = body.child(line);
                                    if let Some(why) = rows.problem(r) {
                                        body = body.child(warn(why));
                                    }
                                }
                                if rows.can_add() {
                                    body = body.child(
                                        div()
                                            .id("open-add")
                                            .flex()
                                            .gap(pt(Space::S))
                                            .cursor_pointer()
                                            .text_size(TypeStyle::Callout.rems())
                                            .text_color(p.accent)
                                            .child("+ Add a value")
                                            .child(div().text_color(p.dim).child("\u{2325}\u{2318}A"))
                                            .on_click(cx.listener(|r, _, window, cx| r.add_value(window, cx))),
                                    );
                                }
                                body = body.child(caption("Shown values agents may see; hidden ones they use but never see. \u{21e7}\u{2318}. shows or hides one.".into()));
                            }
                            // MB-1052: one that signs in by itself (gdrive's): Sign in, and where it's got to, in place of a value
                            None if a.browser() && s.saved.is_some() => {}
                            None if a.browser() => {
                                let now = self.signing.as_ref().and_then(|_| self.board.borrow().form_sign_in()).and_then(Result::ok);
                                body = body.child(caption(super::secret_form::browser_line(&f, &self.ext_name(&f.ext), now.as_ref())));
                            }
                            None => {
                                body = body.child(boxed(field_node(value_ix), &s.fields[value_ix], s.at == value_ix));
                                if let Some(why) = f.form.value_problem(&value) {
                                    body = body.child(warn(why));
                                }
                            }
                        }
                        }
                    }
                    if label_ix.is_none() && !label.is_empty() && !f.form.label_ok(&label) {
                        body = body.child(warn(f.form.label_rule().to_string()));
                    }
                    if !a.browser() {
                        // VEL-231: the picks as chips over the field, what's wrong under it, the @ list under that
                        let typed = v.get(who_ix).cloned().unwrap_or_default();
                        let shown = if s.at == who_ix { a.who.shown(&typed) } else { vec![] };
                        body = body.child(caption("Who else may use it".into()));
                        if !a.who.picks.is_empty() {
                            body = body.child(next_reply::access::chips(&a.who.picks, &p, |ix| Box::new(cx.listener(move |r, _, _, cx| r.remove_access(ix, cx)))));
                        }
                        body = body.child(boxed(field_node(who_ix), &s.fields[who_ix], s.at == who_ix));
                        if a.who.unchecked() {
                            body = body.child(next_reply::access::unchecked_line(&p, Box::new(cx.listener(|r, _, window, cx| r.credential_go(window, cx)))));
                        } else if let Some(why) = a.who.problem.clone() {
                            body = body.child(warn(why));
                        }
                        if !shown.is_empty() {
                            let board = self.board.borrow();
                            let list = next_reply::access::list(&*board, &shown, a.who.index(&shown), &p, |ix| Box::new(cx.listener(move |r, _, _, cx| r.pick_access(ix, cx))));
                            body = body.child(list);
                        }
                        body = body.child(caption(match page {
                            Some(_) => "Sealed in the vault; nobody sees it, you included.".into(),
                            None => super::secret_form::credential_footnote(&f, &label),
                        }));
                    }
                }
            }
            // EXT-197: each value it needs under its name, the other words, then the machines when one needs choosing
            // (machine_sheet.rs)
            Kind::Machine => {
                if let Some(pk) = s.pick.as_ref().map(|p| &p.pick) {
                    let labels = pk.fields.iter().map(|f| f.label.clone()).chain(Some("Other words".to_string()));
                    for (i, label) in labels.enumerate().take(s.fields.len()) {
                        body = body.child(caption(label)).child(boxed(field_node(i), &s.fields[i], s.at == i));
                    }
                    if !pk.machines.is_empty() {
                        let mut rows = div().flex().flex_col().gap(pt(2.));
                        for (pos, m) in pk.machines.iter().enumerate().take(ROWS) {
                            let (on, up, name) = (pk.machine.as_deref() == Some(m.name.as_str()), m.why.is_none(), m.name.clone());
                            rows = rows.child(
                                div()
                                    .id(("sheet-row", pos))
                                    .relative()
                                    .flex()
                                    .items_center()
                                    .gap(pt(Space::S))
                                    .px(pt(10.))
                                    .py(pt(6.))
                                    .rounded(pt(Radius::CONTROL))
                                    .when(on, |d| d.bg(alpha(p.highlight, Fill::CHIP)))
                                    .when(up, |d| d.cursor_pointer())
                                    .when(!up, |d| d.opacity(0.5))
                                    .child(track(&self.rects, A_SHEET_ROW0 + pos as u64))
                                    // a grey dot for one that's offline, as offline is everywhere else
                                    .child(div().flex_none().size(pt(8.)).rounded_full().bg(if up { p.done } else { p.dim }))
                                    .child(div().flex_1().min_w_0().truncate().text_size(TypeStyle::Body.rems()).child(m.name.clone()))
                                    .when_some(m.why.clone(), |d, why| d.child(caption(why)))
                                    .when(on, |d| d.child(next_reply::icons::symbol("checkmark", TypeStyle::Body.size(), p.highlight)))
                                    .on_click(cx.listener(move |r, _, _, cx| r.pick_machine(&name, cx))),
                            );
                        }
                        body = body.child(caption("Which machine? \u{2191}\u{2193} to choose".into())).child(rows);
                    }
                }
            }
            Kind::SignIn => {
                body = body
                    .child(div().relative().child(track(&self.rects, A_SHEET_WHERE)).child(caption(format!("{}.", self.sign_in_where()))))
                    .child(boxed(A_SHEET_FIELD0, &s.fields[0], true));
                if let Some(digits) = s.sign_in.as_ref().and_then(|i| i.allow.as_ref()) {
                    body = body.child(caption(sign_in::ALLOW.into())).child(
                        div()
                            .relative()
                            .text_size(rems(2.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.text)
                            .child(track(&self.rects, A_SHEET_MATCH))
                            .child(digits.chars().map(String::from).collect::<Vec<_>>().join(" ")),
                    );
                }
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
        // EXT-197: back from signing in: what's in the vault
        if let Some(saved) = &s.saved {
            body = body.child(div().text_size(TypeStyle::Callout.rems()).font_weight(FontWeight::MEDIUM).text_color(p.done).child(format!("\u{2713} {saved}")));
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
                    // a long refusal wraps inside the sheet
                    .child(div().flex_1().min_w_0().child(e.clone())),
            );
        }
        let go = self.sheet_go_label();
        // Sign In's keys, said under its field: Swift's sheets say theirs in their buttons alone
        let hint = match s.kind {
            Kind::SignIn if self.sign_in_note() == Some(SIGNED_IN) => "esc close",
            // a new key asked about: Return trusts it, as the button says
            Kind::SignIn if s.sign_in.as_ref().is_some_and(|i| i.new_key.is_some()) => "\u{2318}V paste \u{b7} \u{21B5} trust \u{b7} esc later",
            Kind::SignIn if self.welcome => "\u{2318}V paste \u{b7} \u{21B5} sign in",
            Kind::SignIn => "\u{2318}V paste \u{b7} \u{21B5} sign in \u{b7} esc later",
            // MB-1190: a command's form Esc'd once with something typed
            Kind::Credential if self.discard_armed(cx) => DISCARD_HINT,
            _ => "",
        };
        let cancel = self.sheet_cancel_label();
        let buttons = div()
            .flex()
            .items_center()
            .gap(pt(Space::S))
            .child(caption(hint.into()).flex_1())
            .when_some(cancel, |d, cancel| d.child(button("sheet-cancel", A_SHEET_CANCEL, cancel, false, true).on_click(cx.listener(|r, _, window, cx| r.dismiss_sheet(window, cx)))))
            .when_some(go, |d, go| d.child(button("sheet-go", A_SHEET_GO, go, true, can).on_click(cx.listener(|r, _, window, cx| r.sheet_go(window, cx)))));
        let sheet = sheet_card(&p)
            .w(match s.kind {
                Kind::Thread => pt(560.),
                Kind::Channel => pt(420.),
                Kind::Dm | Kind::Browse => pt(460.),
                Kind::SignIn => rems(32.),
                Kind::Rename => pt(420.),
                Kind::Credential => pt(460.),
                Kind::Words => pt(460.),
                Kind::Agent => pt(560.),
                Kind::Machine => pt(460.),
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
        Some(over_window(&p, sheet).when(self.welcome, |d| d.bg(p.top)).id("sheet-backdrop").occlude().into_any_element())
    }

    /// The sheet's nodes, while it's up: a dialog, its fields (the one with the keys has the focus), core's refusal,
    /// its buttons, New DM's rows.
    pub(super) fn sheet_nodes(&self, nodes: &mut Vec<(NodeId, Node)>, cx: &gpui::App) -> Option<(NodeId, NodeId)> {
        let s = self.sheet.as_ref().filter(|s| !s.aside)?;
        let rects = self.rects.borrow();
        let mut kids = vec![];
        let mut add = |id: u64, mut n: Node, nodes: &mut Vec<(NodeId, Node)>| {
            if let Some(b) = rects.get(&id) {
                n.set_bounds(next_ui::arect(*b));
            }
            nodes.push((NodeId(id), n));
            kids.push(NodeId(id));
        };
        // EXT-197: an open form's fields: its label, each value's name and value, then who else may use it
        // (a value is said by its name, read from its name's field: never its words)
        let open: Option<Vec<String>> = s.secret.as_ref().and_then(|a| Some((a, a.rows.as_ref()?, a.fields()?))).map(|(a, rows, (label, first, _))| {
            let named = |i: usize, r: &next_board::ext_forms::OpenRow| {
                let typed = next_board::ext_forms::OpenRows::normalised(s.fields.get(first + 2 * i).map(|f| f.read(cx).value().trim().to_string()).unwrap_or_default().as_str());
                r.title.clone().unwrap_or(if r.fixed { r.name.clone() } else if typed.is_empty() { "Value".into() } else { typed })
            };
            let rows = rows.rows.iter().enumerate().flat_map(|(i, r)| [format!("Name of value {}", i + 1), named(i, r)]);
            let page = a.page().map(|_| "Sign-in page".to_string());
            label.map(|_| "Label".to_string()).into_iter().chain(rows).chain(["Who else may use it".to_string()]).chain(page).collect()
        });
        let names: &[&str] = match s.kind {
            Kind::Thread => &["Name", "Text"],
            Kind::Channel => &["Name", "Topic"],
            Kind::Dm => &["Name or @handle"],
            Kind::Browse => &["Name or topic"],
            Kind::SignIn => &["Pairing link"],
            Kind::Rename => &["Name"],
            Kind::Credential if s.secret.as_ref().and_then(|a| a.form.as_ref()).is_some_and(|f| f.form.asks_label()) => &["Label", "Value", "Who else may use it"],
            Kind::Credential => &["Value", "Who else may use it"],
            Kind::Words if self.words_field() == "Notes" => &["Notes"],
            Kind::Words => &["Description"],
            Kind::Agent => &next_board::agent_profiles::FORM_LABELS,
            Kind::Machine => &[],
        };
        // EXT-197: the picker's fields: the words, then each value it needs by its name
        let open = open.or_else(|| {
            let pk = s.pick.as_ref()?;
            Some(pk.pick.fields.iter().map(|f| f.label.clone()).chain(Some("Other words".to_string())).take(s.fields.len()).collect())
        });
        // what each field draws: a masked one's dots, never a secret's words (dd-files)
        let values: Vec<String> = s.fields.iter().map(|f| f.read(cx).shown().to_string()).collect();
        if s.kind == Kind::SignIn {
            let mut n = Node::new(Role::Label);
            n.set_label(format!("{}.", self.sign_in_where()));
            add(A_SHEET_WHERE, n, nodes);
        }
        let names: Vec<String> = open.unwrap_or_else(|| names.iter().map(|n| n.to_string()).collect());
        // (an open form's other side isn't drawn, nor said)
        let shown = s.secret.as_ref().map(|a| a.shown()).filter(|v| !v.is_empty());
        for (i, name) in names.iter().enumerate() {
            if shown.as_ref().is_some_and(|v| !v.contains(&i)) {
                continue;
            }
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
            n.set_label(name.as_str());
            n.set_value(values.get(i).cloned().unwrap_or_default());
            n.add_action(A11yAction::SetValue);
            n.add_action(A11yAction::Focus);
            add(field_node(i), n, nodes);
        }
        // EXT-197: Sign in yourself | Enter values, a click on it the other side
        if let Some(a) = s.secret.as_ref().filter(|a| a.page().is_some()) {
            let mut n = Node::new(Role::Button);
            n.set_label(if a.yourself { "Enter values" } else { "Sign in yourself" });
            n.set_description(if a.yourself { "Sign in yourself is shown" } else { "Enter values is shown" });
            n.add_action(A11yAction::Click);
            add(A_SHEET_NOTE, n, nodes);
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
        if let Some(digits) = s.sign_in.as_ref().and_then(|i| i.allow.as_ref()) {
            let mut n = Node::new(Role::Label);
            n.set_label(format!("{} {digits}", sign_in::ALLOW));
            add(A_SHEET_MATCH, n, nodes);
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
        if let Some(pk) = s.pick.as_ref().map(|p| &p.pick) {
            for (pos, m) in pk.machines.iter().enumerate().take(ROWS) {
                let id = A_SHEET_ROW0 + pos as u64;
                if !rects.contains_key(&id) {
                    continue;
                }
                let mut row = Node::new(Role::ListItem);
                row.set_label(match &m.why {
                    Some(why) => format!("{}, {why}", m.name),
                    None => m.name.clone(),
                });
                row.set_selected(pk.machine.as_deref() == Some(m.name.as_str()));
                if m.why.is_none() {
                    row.add_action(A11yAction::Click);
                }
                add(id, row, nodes);
            }
        }
        if s.kind == Kind::Browse {
            let picked = self.sheet_picked_channel(cx).map(|c| c.id);
            let now = next_board::unix_now();
            for (pos, c) in self.sheet_channels(cx).into_iter().flatten().enumerate().take(ROWS) {
                let id = A_SHEET_ROW0 + pos as u64;
                if !rects.contains_key(&id) {
                    continue;
                }
                let mut row = Node::new(Role::ListItem);
                row.set_label(format!("{}, {}, join", next_board::title(&c), browse_line(&c, now)));
                row.set_selected(picked.as_deref() == Some(c.id.as_str()));
                row.add_action(A11yAction::Click);
                add(id, row, nodes);
            }
        }
        if let Some(e) = &s.error {
            let mut n = Node::new(Role::Label);
            n.set_label(e.clone());
            add(A_SHEET_ERROR, n, nodes);
        }
        if let Some(label) = self.sheet_cancel_label() {
            let mut cancel = Node::new(Role::Button);
            cancel.set_label(label);
            cancel.add_action(A11yAction::Click);
            add(A_SHEET_CANCEL, cancel, nodes);
        }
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
            (A11yAction::Click, _) if id == A_SHEET_NOTE && s.kind == Kind::Thread => s.deferred = Some(Deferred::Attach),
            (A11yAction::Click, _) if id == A_SHEET_NOTE && s.kind == Kind::Credential => s.deferred = Some(Deferred::SignIn),
            (A11yAction::Click, _) if (A_SHEET_CHIP_CLEAR0..A_SHEET_CHIP_CLEAR0 + CHIPS as u64).contains(&id) && s.kind == Kind::Thread => {
                let Some(f) = s.files.get((id - A_SHEET_CHIP_CLEAR0) as usize).map(|f| f.id) else { return false };
                self.sheet_remove_file(f, cx);
                return true;
            }
            (A11yAction::Click, _) if (A_SHEET_ROW0..A_SHEET_FIELD12).contains(&id) && s.kind == Kind::Machine => {
                let Some(m) = s.pick.as_ref().and_then(|p| p.pick.machines.get((id - A_SHEET_ROW0) as usize)).map(|m| m.name.clone()) else { return false };
                self.pick_machine(&m, cx);
                return true;
            }
            (A11yAction::Click, _) if id >= A_SHEET_ROW0 && s.kind == Kind::Browse => {
                let Some(c) = self.sheet_channels(cx).and_then(|l| l.get((id - A_SHEET_ROW0) as usize).map(|c| c.id.clone())) else { return false };
                if let Some(s) = self.sheet.as_mut() {
                    s.deferred = Some(Deferred::Open(c));
                }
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
            next_ui::a11y::attach_untethered(window, cx, next_ui::APP_NAME);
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

    /// ⌘N: a channel with its first post, by its keys; it opens, the keys in its posts.
    #[gpui::test]
    fn new_channel_with_a_post_by_its_keys_makes_it_and_opens_it(cx: &mut TestAppContext) {
        let (root, cx, fixture) = window(cx, |_| {});
        let before = fixture.borrow().channels().len();
        press(cx, "cmd-n");
        assert_eq!(kind(&root, cx), Some(Kind::Thread), "⌘N");
        assert_eq!(root.read_with(cx, |r, _| r.sheet_title()), "New channel");
        let (label, _, focused) = node(cx, A_SHEET_FIELD0).expect("the name's node");
        assert!(label == "Name" && focused, "the keys in the name");
        assert_eq!(node(cx, A_SHEET_NOTE).map(|n| n.0).as_deref(), Some("Attach Files\u{2026}"), "files can go with it");
        // ⌘↩ does nothing without a name
        press(cx, "cmd-enter");
        assert_eq!(kind(&root, cx), Some(Kind::Thread));
        typed(cx, "Launch plan");
        // Tab to the text, Return breaks its line, ⇧Tab back, Return in the name goes to the text
        press(cx, "tab");
        assert!(node(cx, A_SHEET_FIELD0 + 1).unwrap().2, "Tab: the text");
        typed(cx, "Who's on it?");
        press(cx, "enter");
        typed(cx, "Me.");
        press(cx, "shift-tab");
        assert!(node(cx, A_SHEET_FIELD0).unwrap().2, "⇧Tab: the name");
        press(cx, "enter");
        assert!(node(cx, A_SHEET_FIELD0 + 1).unwrap().2, "Return in the name: the text");
        assert_eq!(values(&root, cx), ["Launch plan", "Who's on it?\nMe."]);
        // j is typed, not the list's
        typed(cx, "j");
        assert_eq!(values(&root, cx)[1], "Who's on it?\nMe.j");
        press(cx, "backspace");
        press(cx, "cmd-enter");
        assert_eq!(kind(&root, cx), None, "made: the sheet closes");
        assert_eq!(fixture.borrow().channels().len(), before + 1);
        let made = channel_named(&fixture, "Launch plan");
        assert_eq!(next_board::post_text(&fixture.borrow().posts(&made)[0]), "Who's on it?\nMe.");
        assert_eq!(open_thread(&root, cx).as_deref(), Some(made.as_str()), "and it opens");
        root.read_with(cx, |r, _| assert_eq!((r.place.clone(), r.area), (Place::Channel(made.clone()), Area::Thread)));
        // the draft went with it
        press(cx, "cmd-n");
        assert_eq!(values(&root, cx), ["", ""]);
    }

    fn channel_named(f: &Fixture, name: &str) -> String {
        f.borrow().channels().into_iter().find(|c| c.name.as_deref() == Some(name)).map(|c| c.id).expect("the channel")
    }

    /// A new channel's files (VEL-102), as Swift's sheet takes them: a chip each, named for VoiceOver with its size and
    /// its remove button; one it can't take says why; × takes one off; Esc keeps them with the words for the next ⌘N;
    /// and the thread's first post names them (the fixture's way: a 📎 line each, the bytes kept with the post).
    #[gpui::test]
    fn a_new_channel_takes_files_keeps_them_on_esc_and_its_first_post_names_them(cx: &mut TestAppContext) {
        let (root, cx, fixture) = window(cx, |_| {});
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
        let made = channel_named(&fixture, "With files");
        let first = fixture.borrow().posts(&made)[0].clone();
        assert!(next_board::post_text(&first).contains("plan.txt"), "its first post names the file: {}", next_board::post_text(&first));
        assert!(fixture.borrow().uploads().iter().any(|(post, f, bytes)| *post == first.id && f.name == "plan.txt" && bytes.len() == 12), "its bytes went with it");
        press(cx, "cmd-n");
        assert_eq!(root.read_with(cx, |r, _| r.sheet.as_ref().unwrap().files.len()), 0, "posted: its files went with it");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Browse channels: the ones you're not in, narrowed by name and topic; ↓ picks, Return joins it and opens it.
    #[gpui::test]
    fn browse_lists_what_youre_not_in_and_return_joins_it(cx: &mut TestAppContext) {
        let (root, cx, fixture) = window(cx, |b| {
            b.leave_channel("ch_34001").unwrap();
            b.leave_channel("ch_34002").unwrap();
        });
        let open = |cx: &mut VisualTestContext| {
            cx.update(|window, cx| root.update(cx, |r, cx| r.open_side_panel(crate::sidebar::SidePanel::Browse, window, cx)));
            draw(cx);
        };
        open(cx);
        assert_eq!(kind(&root, cx), Some(Kind::Browse));
        let listed = |cx: &mut VisualTestContext| cx.update(|_, cx| root.read(cx).sheet_channels(cx).unwrap_or_default().iter().map(next_board::title).collect::<Vec<_>>());
        let mut all = listed(cx);
        all.sort();
        assert_eq!(all, ["Release 16", "Release 17"]);
        assert!(node(cx, A_SHEET_ROW0).is_some_and(|n| n.0.ends_with(", join")), "its rows are in the tree");
        press(cx, "down");
        let second = listed(cx)[1].clone();
        assert_eq!(cx.update(|_, cx| root.read(cx).sheet_picked_channel(cx).map(|c| next_board::title(&c))), Some(second));
        typed(cx, "release 17");
        assert_eq!(listed(cx), ["Release 17"], "narrowed, and the first is picked again");
        press(cx, "enter");
        assert_eq!(kind(&root, cx), None);
        assert!(fixture.borrow().channels().iter().any(|c| c.id == "ch_34001"), "in it");
        root.read_with(cx, |r, _| assert_eq!((r.place.clone(), r.area), (Place::Channel("ch_34001".into()), Area::Thread), "and it's open"));
        open(cx);
        typed(cx, "nothing like it");
        assert!(listed(cx).is_empty());
        press(cx, "enter");
        assert_eq!(kind(&root, cx), Some(Kind::Browse), "nothing to join: it stays");
    }

    #[gpui::test]
    fn a_new_channel_refused_keeps_the_words_and_says_why_and_esc_keeps_them_for_next_time(cx: &mut TestAppContext) {
        let (root, cx, fixture) = window(cx, |b| b.create_refuse = Some("This device is offline.".into()));
        press(cx, "cmd-n");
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
        assert_eq!(kind(&root, cx), None, "made once core takes it");
        channel_named(&fixture, "Plan");
    }

    #[gpui::test]
    fn new_channel_creates_with_return_and_opens_it(cx: &mut TestAppContext) {
        let (root, cx, fixture) = window(cx, |_| {});
        press(cx, "alt-cmd-n");
        assert_eq!(kind(&root, cx), Some(Kind::Channel), "⌥⌘N");
        assert!(node(cx, A_SHEET_FIELD0).unwrap().2, "the keys in Name");
        // Return does nothing while the name is blank
        press(cx, "enter");
        assert_eq!((kind(&root, cx), error(&root, cx)), (Some(Kind::Channel), None));
        typed(cx, "Look Dev");
        press(cx, "tab");
        assert!(node(cx, A_SHEET_FIELD0 + 1).unwrap().2, "Tab: Topic");
        typed(cx, "Everyone");
        press(cx, "enter");
        assert_eq!(kind(&root, cx), None, "made: the sheet closes");
        let made = channel_named(&fixture, "Look Dev");
        assert_eq!(fixture.borrow().channel(&made).and_then(|c| c.topic).as_deref(), Some("Everyone"));
        root.read_with(cx, |r, _| {
            assert_eq!((r.place.clone(), r.area), (Place::Channel(made.clone()), Area::Thread), "and it opens");
            assert!(r.rows.iter().any(|row| row.place() == Some(&Place::Channel(made.clone()))), "in the sidebar");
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
        root.read_with(cx, |r, _| assert_eq!((r.place.clone(), r.area), (Place::Channel("ch_36001".into()), Area::Thread)));
        // someone you've no DM with: a new one
        press(cx, "shift-cmd-n");
        typed(cx, "vel23");
        press(cx, "enter");
        let dm = fixture.borrow().channels().into_iter().find(|c| next_board::title(c) == "vel23").expect("the new DM");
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
        assert_eq!(body, &serde_json::json!({"app": {"name": "Studio (Pointman)"}, "pairingCode": "good-code-0001"}));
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
