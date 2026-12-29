//! The reply box (VEL-29): the Mac app's composer on GPUI.
//!
//! What it does, as the Mac's `Composer` does it:
//!   - multi-line input (`next_ui::TextInput::multiline`): Return sends, ⇧↩ and ⌥↩ break the line, the IME's marked
//!     text is kept; the keys are the `compose.send` / `compose.newline` actions (`actions()`, `bind_keys`)
//!   - `@name` and task-ref (`VEL-2…`) completion from the `Board` (`mention.rs`), ↑ ↓ Tab Return Esc
//!   - a draft kept per thread, and per side thread (`drafts.rs`), brought back when its box opens
//!   - targets: the thread itself, a post it answers (its quote above), or a post's side thread (`Target`)
//!   - files, by drop, paste or the paperclip: a chip each (name, size, ×), sent with the reply (`Board::send`)
//!   - "/" at the start: the board's commands (`Board::commands`), ↑ ↓ Return to pick, Esc closes and keeps the text
//!   - vim keys, while `compose.vim` is on in the settings (`vim.rs`): Esc to normal mode, i a o back to typing
//!   - an error (a file it can't attach, a reply that didn't go) shows above the box; the words and files stay
//!
//! `view(board, cx)` makes the box; `open(target)` points it at a thread. Its accessibility ids are 110_000..120_000,
//! and its lists' (commands and their arguments, files, the vim mode, an error, a private command's answer)
//! 190_000..200_000.

pub mod access;
pub mod drafts;
pub mod editing;
pub mod icons;
pub mod looks;
pub mod mention;
pub mod named;
pub mod vault;
pub mod vim;
// dd-files
pub mod upload_chip;

use std::collections::HashMap;
use std::path::PathBuf;

use gpui::{
    AnyElement, App, Context, Entity, ExternalPaths, FocusHandle, Focusable, FontWeight, IntoElement, Render, Subscription,
    Window, actions, div, prelude::*, px, rems,
};
use next_actions::{Action, Keys};
use next_board::{Attachment, Outgoing, Post, SharedBoard, Source, io_reason, post_text};
use next_theme::palette;
use next_ui::a11y::{self, Fragment, Screen};
use next_ui::accesskit::{self, Action as A11yAction, Node, NodeId, Role, Toggled};
use next_ui::text_input::{Changed, Escaped, MenuKey, PastedFiles, PastedImage, PastedLong};
use vim::{Key, Mode, Outcome, Vim};
use next_ui::{Rects, Submitted, TextInput, arect, forget, track};

use drafts::Drafts;
use looks::secondary;
use next_theme::tokens::{Fill, MONO, Radius, Space, TypeStyle, Typed, alpha, pt};
use mention::{Kind, Picker, Suggestion};

/// this screen's node ids (110_000..120_000)
const A_BOX: u64 = 110_000;
const A_INPUT: u64 = 110_001;
const A_SEND: u64 = 110_002;
const A_ATTACH: u64 = 110_003;
const A_QUOTE: u64 = 110_004;
const A_QUOTE_CLEAR: u64 = 110_005;
const A_ALSO: u64 = 110_006;
/// what its box says (in a thread)
const ALSO: &str = "Also show in channel";
const A_MENU: u64 = 110_010;
const A_ITEM0: u64 = 110_100;
const A_ITEMS_END: u64 = 110_500;
/// its lists' node ids (190_000..200_000)
const A_VIM: u64 = 190_001;
const A_ERROR: u64 = 190_002;
/// a private command's answer, its Copy and its close
const A_ANSWER: u64 = 190_003;
/// the most of an answer shown at once, in rems: the rest scrolls
const ANSWER_MOST: f32 = 16.;
const A_ANSWER_COPY: u64 = 190_004;
const A_ANSWER_CLOSE: u64 = 190_005;
const A_COMMANDS: u64 = 190_010;
const A_COMMAND0: u64 = 190_100;
const A_CHIPS: u64 = 190_400;
const A_CHIP0: u64 = 190_500;
const A_CHIP_CLEAR0: u64 = 190_600;
const A_END: u64 = 200_000;

fn ours(id: u64) -> bool {
    (A_BOX..120_000).contains(&id) || (190_000..A_END).contains(&id)
}

actions!(reply, [Attach, FocusReply]);

/// The / list scrolls past this height (rems): 260 points
const MOST: f32 = 16.25;
/// at most this many lines before the box scrolls
const LINES: usize = 10;

/// MB-1190: what's said under the box for a form's verb with more than its label, before the line without the rest
pub const KEY_IN_FORM: &str = "Put the key in the form, not here: ";

/// Where a reply goes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Target {
    pub thread: String,
    /// the post whose side thread this box is
    pub in_thread: Option<String>,
    /// a post it answers in the thread itself: its quote shows above the box
    pub reply_to: Option<String>,
}

impl Target {
    pub fn thread(id: &str) -> Target {
        Target { thread: id.into(), ..Default::default() }
    }

    pub fn answering(id: &str, post: &str) -> Target {
        Target { thread: id.into(), reply_to: Some(post.into()), ..Default::default() }
    }

    pub fn side(id: &str, root: &str) -> Target {
        Target { thread: id.into(), in_thread: Some(root.into()), ..Default::default() }
    }

    fn place(&self) -> String {
        drafts::place(&self.thread, self.in_thread.as_deref())
    }
}

/// what the quote above the box says
#[derive(Clone, Debug, PartialEq)]
struct Quote {
    author: String,
    excerpt: String,
}

/// A file on the reply, kept with its draft while you're elsewhere in the app (in memory, as the Mac does).
#[derive(Clone, Debug, PartialEq)]
pub struct Pending {
    pub id: u64,
    pub file: Attachment,
    /// its upload, started as it was attached (`Board::start_upload`); None where the board takes files at send
    pub ticket: Option<u64>,
}

/// The reply went (the post as the board has it).
pub struct Sent(pub Post);

/// EXT-197: where the machine last used for each extension's verb is kept, beside the settings
fn picks_path() -> std::path::PathBuf {
    next_theme::settings::kept("machine-picks.json")
}
impl gpui::EventEmitter<Sent> for ReplyBox {}

pub struct ReplyBox {
    board: SharedBoard,
    input: Entity<TextInput>,
    /// `/secrets add NAME [value]` sent: the name (and a value typed after it) for the window's store form, which seals
    /// it here (VEL-205); core never hears the command
    secret_wanted: Option<(String, Option<String>)>,
    /// EXT-197: a verb whose "/" menu entry has a form (`/browser add spacesheep`), sent: that form and the label typed
    /// after it, for the window's credential sheet, and its card (MB-1190: the post RunCommand made, in progress)
    form_wanted: Option<(next_board::ext_forms::ExtensionForm, Option<String>, Option<String>)>,
    /// EXT-197: an extension's command with a machine to choose or a value missing, sent: what the window's picker asks
    /// for; the words stay in the box until its Run sends the whole line (`send_line`)
    pick_wanted: Option<next_board::machine_pick::MachinePick>,
    drafts: Drafts,
    target: Target,
    title: String,
    quote: Option<Quote>,
    /// in a thread: the reply shows in the channel too (MB-827), until it's sent or the box points elsewhere
    also: bool,
    picker: Picker,
    shown: Vec<Suggestion>,
    files: HashMap<String, Vec<Pending>>,
    next_file: u64,
    /// a pasted image's picture, made once for its tile (a file's is read from its path)
    previews: HashMap<u64, std::sync::Arc<gpui::Image>>,
    rects: Rects,
    want_focus: bool,
    focused: bool,
    /// the vim keys, while they're on
    vim: Option<Vim>,
    /// what went wrong last: a file it couldn't attach, a reply that didn't go
    error: Option<String>,
    /// a private command's answer (/token, /member), for you only, above the box until closed
    answer: Option<Answer>,
    /// where a long answer is scrolled to (⇞ ⇟ from the box)
    answer_scroll: gpui::ScrollHandle,
    /// VEL-130: `/secrets list`'s answer, drawn as the vault's rows (vault.rs)
    vault: Option<vault::Panel>,
    /// dd-tasks: what it's called in place of "Reply to …" (a task card's "Comment on VEL-40"; named.rs)
    called: Option<String>,
    /// files going up: the chips are drawn again on a timer while any is (VEL-84)
    watching: bool,
    /// Return pressed while this place's files went up: it sends by itself once they're up
    send_when_up: Option<String>,
    _subs: Vec<Subscription>,
    /// your post being edited here, and the draft that waits meanwhile (editing.rs)
    editing: Option<editing::Editing>,
}

/// What a private command answered: run, never posted.
#[derive(Clone, Debug, PartialEq)]
pub struct Answer {
    /// its name, without the /
    pub command: String,
    /// core's reply (Markdown): it can hold a new token, so it's shown once
    pub reply: String,
}

impl Answer {
    /// what Copy takes: its first `code` (the new token or pairing link), else all of it
    pub fn copyable(&self) -> String {
        let mut parts = self.reply.split('`');
        match (parts.next(), parts.next(), parts.next()) {
            (Some(_), Some(code), Some(_)) if !code.is_empty() && !code.contains('\n') => code.to_string(),
            _ => self.reply.clone(),
        }
    }
}

/// A private command's answer as the thread draws Markdown (bold, lists, code, links), not as plain text.
fn answer_markdown(reply: &str, p: &next_theme::Palette, board: SharedBoard, thread: &str) -> AnyElement {
    let ctx = std::rc::Rc::new(next_posts::PostCtx::new(board, thread));
    next_posts::text::markdown(reply, &[], p, &ctx, "answer", 0, None)
}

/// The box, its drafts kept in the file the launch named (`drafts::keep_in`: `drafts.json` next to the settings), in
/// memory when it named none (tests).
pub fn view(board: SharedBoard, cx: &mut App) -> Entity<ReplyBox> {
    let v = view_with(board, Drafts::for_launch(), cx);
    let on = vim_setting(&std::fs::read_to_string(next_theme::settings::path()).unwrap_or_default());
    v.update(cx, |r, cx| {
        r.set_vim(on, cx);
        r.set_file_paste(next_ui::pasteboard::file_paths, cx);
    });
    v
}

/// The settings file's `compose.vim` (`[compose] vim = true`): the vim keys in the box, off unless it's true. The Mac's
/// `app.compose.vim`, as Next's file names settings without `app.`.
pub fn vim_setting(settings: &str) -> bool {
    next_theme::settings::Settings::parse(settings).vim
}

pub fn view_with(board: SharedBoard, drafts: Drafts, cx: &mut App) -> Entity<ReplyBox> {
    cx.new(|cx| ReplyBox::build(board, drafts, cx))
}

/// Esc with no list open: the keys go back to the posts above, the draft kept (MB-682).
pub struct Left;
impl gpui::EventEmitter<Left> for ReplyBox {}

/// Its own actions: the keys the box takes (the app registers them with `Keys::register`).
pub fn actions() -> Vec<Action> {
    vec![
        Action::custom("compose.send", "Send Reply", &["enter"]),
        Action::custom("compose.newline", "New Line in Reply", &["shift+enter", "opt+enter"]),
    ]
}

/// Binds the reply box's keys from `keys` (keys.toml's `thread.attach`, `thread.reply`, and `actions()`'s) in GPUI.
/// Call once, after `Keys::register(actions())`, and again when the keys change.
pub fn bind_keys(cx: &mut App, keys: &Keys) {
    use gpui::KeyBinding;
    use next_ui::text_input::{Newline, Submit};
    let strokes = |id: &str| -> Vec<String> { keys.keys(id).iter().filter_map(|t| t.single().map(|s| s.gpui())).collect() };
    let mut bindings = vec![];
    for k in strokes("compose.send") {
        bindings.push(KeyBinding::new(&k, Submit, Some("TextInput")));
    }
    for k in strokes("compose.newline") {
        bindings.push(KeyBinding::new(&k, Newline, Some("TextInput")));
    }
    for k in strokes("thread.attach") {
        bindings.push(KeyBinding::new(&k, Attach, Some("ReplyBox")));
    }
    for k in strokes("thread.reply") {
        bindings.push(KeyBinding::new(&k, FocusReply, None));
    }
    cx.bind_keys(bindings);
}

fn mime_of(name: &str) -> &'static str {
    match name.rsplit('.').next().map(str::to_lowercase).as_deref() {
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("pdf") => "application/pdf",
        Some("txt" | "md") => "text/plain",
        Some("json") => "application/json",
        _ => "application/octet-stream",
    }
}

/// a file on disk as an attachment, or why it can't be one
pub fn attachment(p: &std::path::Path, name: &str) -> Result<Attachment, String> {
    let meta = std::fs::metadata(p).map_err(|e| io_reason(&e))?;
    if meta.is_dir() {
        return Err("it's a folder".into());
    }
    if !meta.is_file() {
        return Err("it isn't a file".into());
    }
    std::fs::File::open(p).map_err(|e| io_reason(&e))?;
    Ok(Attachment { mime: mime_of(name).into(), name: name.into(), bytes: meta.len() as usize, source: Source::Path(p.to_path_buf()) })
}

/// The most characters core takes in a post's text (post_create.rs's TEXT_MAX).
pub const TEXT_MAX: usize = 40_000;

/// MB-1225: text too long for a post, as a file beside it.
pub fn text_file(n: usize, text: String) -> Attachment {
    Attachment { name: format!("pasted-text-{n}.txt"), mime: "text/plain".into(), bytes: text.len(), source: Source::Bytes(text.into_bytes().into()) }
}

/// What a post still says once its overlong text is a file: whom it mentions, so they still hear of it.
pub fn mentions_in(text: &str) -> String {
    let mut found: Vec<&str> = vec![];
    for w in text.split_whitespace().filter(|w| w.starts_with('@')) {
        let end = w[1..].find(|c: char| !(c.is_ascii_alphanumeric() || "_-".contains(c))).map_or(w.len(), |i| i + 1);
        if end > 1 && !found.contains(&&w[..end]) {
            found.push(&w[..end]);
        }
    }
    found.join(" ")
}

/// The symbol a file's kind shows on its tile (Format.swift `Kind.icon`)
pub(crate) fn kind_symbol(mime: &str) -> &'static str {
    match mime.split('/').next().unwrap_or_default() {
        "video" => "film",
        "image" => "photo",
        "audio" => "waveform",
        _ if mime == "text/html" => "doc.richtext",
        "text" => "doc.text",
        _ if mime == "application/pdf" => "doc.text",
        _ => "doc",
    }
}

pub fn size_text(bytes: usize) -> String {
    match bytes {
        b if b < 1_000 => format!("{b} B"),
        b if b < 1_000_000 => format!("{:.0} KB", b as f64 / 1e3),
        b => format!("{:.1} MB", b as f64 / 1e6),
    }
}

impl ReplyBox {
    fn build(board: SharedBoard, drafts: Drafts, cx: &mut Context<ReplyBox>) -> ReplyBox {
        let input = cx.new(|cx| TextInput::multiline(cx, "Reply", LINES).plain());
        input.update(cx, |t, _| t.set_paste_limit(TEXT_MAX));
        let subs = vec![
            cx.subscribe(&input, |v, _, _: &Changed, cx| v.typed(cx)),
            cx.subscribe(&input, |v, _, e: &MenuKey, cx| v.menu_key(*e, cx)),
            cx.subscribe(&input, |v, _, _: &Submitted, cx| v.send(cx)),
            cx.subscribe(&input, |v, _, _: &Escaped, cx| v.escaped(cx)),
            cx.subscribe(&input, |v, _, e: &PastedImage, cx| v.pasted(e, cx)),
            cx.subscribe(&input, |v, _, e: &PastedFiles, cx| v.attach_paths(&e.0, cx)),
            cx.subscribe(&input, |v, _, e: &PastedLong, cx| v.pasted_long(&e.0, cx)),
        ];
        ReplyBox {
            board,
            input,
            drafts,
            target: Target::default(),
            title: String::new(),
            quote: None,
            picker: Picker::default(),
            shown: vec![],
            files: HashMap::new(),
            secret_wanted: None,
            form_wanted: None,
            pick_wanted: None,
            next_file: 1,
            previews: HashMap::new(),
            rects: Rects::default(),
            want_focus: false,
            focused: false,
            vim: None,
            error: None,
            answer: None,
            answer_scroll: gpui::ScrollHandle::new(),
            vault: None,
            called: None,
            also: false,
            watching: false,
            send_when_up: None,
            _subs: subs,
            editing: None,
        }
    }

    pub fn target(&self) -> &Target {
        &self.target
    }

    pub fn text(&self, cx: &App) -> String {
        self.input.read(cx).value().to_string()
    }

    pub fn input(&self) -> &Entity<TextInput> {
        &self.input
    }

    pub fn suggestions(&self) -> &[Suggestion] {
        &self.shown
    }

    /// the vim keys' mode, while they're on
    pub fn vim_mode(&self) -> Option<Mode> {
        self.vim.as_ref().map(|v| v.mode())
    }

    /// Turns the vim keys on (typing, as the box always starts) or off: `compose.vim` changed.
    pub fn set_vim(&mut self, on: bool, cx: &mut Context<Self>) {
        if on != self.vim.is_some() {
            self.vim = on.then(Vim::default);
            let at = self.text(cx).len();
            self.input.update(cx, |t, cx| t.select(at..at, cx));
            self.vim_keys_to_box(cx);
            cx.notify();
        }
    }

    /// Outside insert mode the vim keys take ⌫ ⌦ and the arrows, which the box would otherwise edit with first.
    fn vim_keys_to_box(&mut self, cx: &mut Context<Self>) {
        // and while the vault's list has the keys, its ↑ ↓ (VEL-130)
        let pass = self.vim.as_ref().is_some_and(|v| v.mode() != Mode::Insert) || self.vault_keys();
        self.input.update(cx, |t, _| t.set_pass_keys(pass));
    }

    /// Keeps drafts in `drafts` from now on (a test's in memory, rather than the file next to the settings).
    pub fn set_drafts(&mut self, drafts: Drafts) {
        self.drafts = drafts;
    }

    /// Where ⌘V finds files copied in Finder (`next_ui::pasteboard::file_paths` in the app): each a chip, nothing typed.
    pub fn set_file_paste(&mut self, read: fn() -> Vec<PathBuf>, cx: &mut Context<Self>) {
        self.input.update(cx, |t, _| t.set_file_paste(Some(read)));
    }

    /// what went wrong last, shown above the box
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// a private command's answer, shown above the box
    pub fn answer(&self) -> Option<&Answer> {
        self.answer.as_ref()
    }

    pub fn close_answer(&mut self, cx: &mut Context<Self>) {
        self.answer = None;
        self.close_vault(cx);
        cx.notify();
    }

    pub fn files(&self) -> &[Pending] {
        self.files.get(&self.target.place()).map(|f| f.as_slice()).unwrap_or(&[])
    }

    /// how many files are attached and not sent, wherever this box has been
    pub fn unsent(&self) -> usize {
        self.files.values().map(Vec::len).sum()
    }

    /// the box says what it answers
    pub fn placeholder(&self) -> String {
        if let Some(e) = self.editing.as_ref() {
            return if e.answer { editing::ANSWERING } else { editing::EDITING }.into();
        }
        if let Some(c) = self.called.as_ref().filter(|_| self.quote.is_none() && self.target.in_thread.is_none()) {
            return c.clone();
        }
        match (&self.quote, &self.target.in_thread) {
            (Some(q), _) => format!("Reply to {}", q.author),
            (None, Some(_)) => "Reply in thread".into(),
            _ => format!("Write in {}", if self.title.is_empty() { "the channel" } else { &self.title }),
        }
    }

    /// Points the box at a thread, a post to answer, or a post's side thread: this place's draft and files come back,
    /// what's typed in the one it leaves was kept already.
    pub fn open(&mut self, target: Target, cx: &mut Context<Self>) {
        // another place: an edit here is left (its draft was this place's, kept already)
        self.editing = None;
        self.also = false;
        self.target = target;
        let board = self.board.borrow();
        self.title = board.channel(&self.target.thread).map(|c| next_board::title(&c)).unwrap_or_default();
        // the thread's posts are copied only when the box answers one of them (a 1,000-post thread cost 3.7 ms here)
        let posts = if self.target.reply_to.is_some() || self.target.in_thread.is_some() { board.posts(&self.target.thread) } else { vec![] };
        let post_of = |id: &Option<String>| id.as_ref().and_then(|id| posts.iter().find(|p| p.id == *id).cloned());
        let quoted = if self.target.in_thread.is_some() { None } else { post_of(&self.target.reply_to) };
        self.quote = quoted.map(|p| Quote {
            author: p.author.as_option().map(|a| a.name.clone()).unwrap_or_default(),
            excerpt: post_text(&p).chars().take(120).collect::<String>().replace('\n', " "),
        });
        if let Some(root) = post_of(&self.target.in_thread) {
            let who = root.author.as_option().map(|a| a.name.clone()).unwrap_or_default();
            self.title = format!("{who}'s post");
        }
        let s1 = gpui::frame_stats::span("reply open: picker.load");
        self.picker.load(&*board, &self.target.thread);
        drop(s1);
        drop(board);
        let draft = self.drafts.text(&self.target.place());
        let ph = self.placeholder();
        self.input.update(cx, |t, cx| {
            t.set_text(&draft, cx);
            t.set_placeholder(&ph, cx);
        });
        self.shown.clear();
        self.input.update(cx, |t, _| t.set_menu_open(false));
        self.error = None;
        if let Some(v) = self.vim.as_mut() {
            v.reset();
        }
        if let Some(v) = self.vault.as_mut() {
            v.keys = false;
        }
        self.vim_keys_to_box(cx);
        self.want_focus = true;
        cx.notify();
    }

    /// `open`, but the keys stay where they were: for a host that opens the box on every thread it shows.
    pub fn open_quiet(&mut self, target: Target, cx: &mut Context<Self>) {
        self.open(target, cx);
        self.want_focus = false;
    }

    /// ⌥⌘R: the cursor in the box
    pub fn focus(&mut self, cx: &mut Context<Self>) {
        self.want_focus = true;
        cx.notify();
    }

    /// stops answering a post: the quote goes, the words stay
    pub fn drop_quote(&mut self, cx: &mut Context<Self>) {
        self.target.reply_to = None;
        self.quote = None;
        let ph = self.placeholder();
        self.input.update(cx, |t, cx| t.set_placeholder(&ph, cx));
        cx.notify();
    }

    fn typed(&mut self, cx: &mut Context<Self>) {
        let text = self.input.read(cx).value().to_string();
        self.picker.text_changed(&text);
        // an edit's words aren't the draft (editing.rs)
        if self.editing.is_none() {
            self.keep_draft(&text);
        }
        // "/": the board's commands as they are now (a live board's list comes from core, read again when it's old)
        if text.starts_with('/') {
            self.picker.load_commands(&*self.board.borrow());
        }
        self.refresh_menu(&text, cx);
    }

    /// The box's words kept as its draft, unless they may hold a key: a form's verb with more than its label after it
    /// (MB-1190), as `/secrets add NAME value` is never kept (`holds_secret`).
    fn keep_draft(&mut self, text: &str) {
        let key = text.trim_start().starts_with('/') && {
            let b = self.board.borrow();
            next_board::ext_forms::verb_with_more(text, &b.extension_forms(), &b.commands()).is_some()
        };
        self.drafts.save(if key { "" } else { text }, &self.target.place(), drafts::now());
    }

    fn refresh_menu(&mut self, text: &str, cx: &mut Context<Self>) {
        let board = self.board.borrow();
        self.shown = self.picker.suggestions_with(text, |c, t| board.command_args(c, t));
        drop(board);
        let open = !self.shown.is_empty();
        self.input.update(cx, |t, _| t.set_menu_open(open));
        cx.notify();
    }

    fn menu_key(&mut self, key: MenuKey, cx: &mut Context<Self>) {
        let mut text = self.input.read(cx).value().to_string();
        let shown = self.shown.clone();
        let done = match key {
            MenuKey::Up => self.picker.step(-1, &mut text, &shown),
            MenuKey::Down => self.picker.step(1, &mut text, &shown),
            MenuKey::Accept => self.picker.pick(&mut text, &shown),
            MenuKey::Cancel => self.picker.cancel(&mut text, &shown),
        };
        if done {
            self.set_text(&text, cx);
        }
    }

    /// sets the text without it counting as typing (a name shown by ↑/↓ keeps the list as it was)
    fn set_text(&mut self, text: &str, cx: &mut Context<Self>) {
        self.input.update(cx, |t, cx| t.set_text(text, cx));
        if self.editing.is_none() {
            self.keep_draft(text);
        }
        self.refresh_menu(text, cx);
    }

    /// a click on a suggestion
    pub fn pick(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(s) = self.shown.get(ix).cloned() else { return };
        let mut text = self.input.read(cx).value().to_string();
        self.picker.pick_one(&s, &mut text);
        self.set_text(&text, cx);
        self.want_focus = true;
    }

    pub fn can_send(&self, cx: &App) -> bool {
        !self.text(cx).trim().is_empty() || !self.files().is_empty()
    }

    /// What `/secrets add NAME [value]` asked the window for, once, with the thread this box is in (VEL-205: the vault's
    /// notice goes to the channel it was asked in).
    pub fn take_secret_wanted(&mut self) -> Option<(String, Option<String>, String)> {
        let (name, value) = self.secret_wanted.take()?;
        Some((name, value, self.target.thread.clone()))
    }

    /// What a form's verb asked the window for (EXT-197), once: the form, its label, the thread this box is in, and its
    /// card (MB-1190), which the form passes on as it signs in or stores.
    pub fn take_form_wanted(&mut self) -> Option<(next_board::ext_forms::ExtensionForm, Option<String>, String, Option<String>)> {
        let (form, label, post) = self.form_wanted.take()?;
        Some((form, label, self.target.thread.clone(), post))
    }

    /// What an extension's command left to ask (EXT-197), once.
    pub fn take_pick_wanted(&mut self) -> Option<next_board::machine_pick::MachinePick> {
        self.pick_wanted.take()
    }

    /// The picker's Run: its whole line sent from this box, as if typed, and the machine kept for the verb next time.
    pub fn send_line(&mut self, pick: &next_board::machine_pick::MachinePick, line: &str, cx: &mut Context<Self>) {
        next_board::machine_pick::keep(&picks_path(), pick);
        self.send_text(line, cx);
    }

    /// `text` sent from here as if typed and Return pressed: a form or picker it needs opens as it would.
    pub fn send_text(&mut self, text: &str, cx: &mut Context<Self>) {
        self.input.update(cx, |t, cx| t.set_text(text, cx));
        self.send(cx);
    }

    /// MB-1190: core's card for a form's verb (`/gdrive add aurelio`), run in this box's channel and thread. None: a core
    /// from before cards, which turns the verb down as only the app's to open, so the form opens without one.
    fn form_card(&mut self, text: &str) -> Result<Option<String>, String> {
        let line = text.trim().trim_start_matches('/');
        let (command, args) = line.split_once(char::is_whitespace).map(|(c, a)| (c, a.trim())).unwrap_or((line, ""));
        let ran = self.board.borrow_mut().run_form_command(command, args, &self.target.thread, self.target.in_thread.as_deref());
        match ran {
            Ok(post) => Ok(Some(post)),
            Err(e) if older_core(&e.0) => Ok(None),
            Err(e) => Err(e.0),
        }
    }

    /// Return, or the arrow: the words and files go to the board, the box empties and its draft goes. A private command
    /// (/token, /member) is run instead and never posted: its answer shows above the box, the typed text goes.
    pub fn send(&mut self, cx: &mut Context<Self>) {
        // the vault's list has the keys: Return reveals or hides the picked row (VEL-130)
        if self.vault_keys() {
            return self.vault_toggle(cx);
        }
        // editing your post: Return saves it (editing.rs)
        if self.editing.is_some() {
            return self.save_edit(cx);
        }
        if !self.can_send(cx) || self.target.thread.is_empty() {
            return;
        }
        let text = self.text(cx).trim().to_string();
        // `/secrets add NAME [value]`: the store form, which seals it on this Mac, and never core, which turns the command
        // down ("a secret's value goes in the vault, not a post", James [80842])
        // EXT-197: a verb that opens its extension's form (`/browser add spacesheep`) opens it here, as Swift's
        // `formVerb`, and posts nothing
        let secret = secret_add(&text);
        let form = secret.is_none().then(|| {
            let b = self.board.borrow();
            next_board::ext_forms::verb_form(&text, &b.extension_forms(), &b.commands())
        });
        let form = form.flatten();
        // MB-1190: a form's verb with more than its label after it (likely the key) is never sent as a message: it stays
        // here, said back without the rest, and isn't kept as a draft
        if secret.is_none() && form.is_none() {
            let more = {
                let b = self.board.borrow();
                next_board::ext_forms::verb_with_more(&text, &b.extension_forms(), &b.commands())
            };
            if let Some(line) = more {
                self.error = Some(format!("{KEY_IN_FORM}{line}"));
                self.drafts.save("", &self.target.place(), drafts::now());
                cx.notify();
                return;
            }
        }
        // MB-1190: a form's verb leaves its card where it was typed, in progress, from Return on: core makes it first, and
        // the form moves it. Refused or offline, nothing opens and the line stays here with why.
        let form = match form {
            Some((f, label)) => match self.form_card(&text) {
                Ok(post) => Some((f, label, post)),
                Err(why) => {
                    self.error = Some(why);
                    cx.notify();
                    return;
                }
            },
            None => None,
        };
        if secret.is_some() || form.is_some() {
            self.secret_wanted = secret;
            self.form_wanted = form;
            self.error = None;
            self.drafts.save("", &self.target.place(), drafts::now());
            self.picker.text_changed("");
            self.input.update(cx, |t, cx| t.set_text("", cx));
            self.shown.clear();
            cx.notify();
            return;
        }
        // EXT-197: an extension's command with a machine to choose or a value it can't run without missing: the window's
        // picker asks (as the iPhone's MachinePick), the words staying here
        let pick = {
            let b = self.board.borrow();
            let w = next_board::machine_pick::words(&text);
            let last = (w.len() > 1).then(|| next_board::machine_pick::last_used(&picks_path(), &format!("{} {}", w[0].trim_start_matches('/'), w[1]))).flatten();
            next_board::machine_pick::MachinePick::needed(&text, &b.commands(), &b.nodes(), last.as_deref(), next_board::unix_now())
        };
        if let Some(pick) = pick {
            self.pick_wanted = Some(pick);
            cx.notify();
            return;
        }
        let private = next_board::private_command(&text, &self.board.borrow().commands());
        if let Some(name) = private {
            let args = text[1..].trim_start()[name.len()..].trim().to_string();
            // `/secrets list`: the vault's rows, read through the board's own ListSecrets, not core's JSON (VEL-130)
            // `/secrets get NAME` (no flags): that secret's row alone, to reveal and copy (MB-1155)
            let words: Vec<&str> = args.split_whitespace().collect();
            let only = (name == "secrets" && words.len() == 2 && words[0].eq_ignore_ascii_case("get") && !words[1].starts_with('-')).then(|| words[1].to_string());
            let list = only.is_some() || name == "secrets" && words.first().is_some_and(|w| w.eq_ignore_ascii_case("list"));
            let ran = if list { Ok(String::new()) } else { self.board.borrow_mut().run_command(&name, &args, Some(&self.target.thread)) };
            match ran {
                Ok(reply) => {
                    self.answer = Some(Answer { command: name, reply });
                    self.answer_scroll = gpui::ScrollHandle::new();
                    self.close_vault(cx);
                    if list {
                        self.open_vault(only, cx);
                    }
                    self.error = None;
                    if let Some(v) = self.vim.as_mut() {
                        v.reset();
                    }
                    self.vim_keys_to_box(cx);
                    self.drafts.save("", &self.target.place(), drafts::now());
                    self.picker.text_changed("");
                    self.input.update(cx, |t, cx| t.set_text("", cx));
                    self.shown.clear();
                    self.input.update(cx, |t, _| t.set_menu_open(false));
                }
                // the text stays, to fix and run again
                Err(e) => self.error = Some(e.0),
            }
            cx.notify();
            return;
        }
        // MB-1225: a draft longer than a post holds goes as a file, whoever it mentions still in the words
        if text.chars().count() > TEXT_MAX && !text.starts_with('/') {
            let words = mentions_in(&text);
            self.add_file(text_file(self.files().len() + 1, text), cx);
            self.set_text(&words, cx);
        }
        let place = self.target.place();
        self.send_when_up = None;
        let tickets = self.tickets();
        if let Some(wait) = self.upload_wait(&tickets) {
            // still going up: it sends by itself once they're up (the words and files stay till then)
            if wait.1 {
                self.send_when_up = Some(place);
            }
            self.error = Some(wait.0);
            cx.notify();
            return;
        }
        let out = Outgoing {
            text: self.text(cx).trim().to_string(),
            reply_to: self.target.reply_to.clone(),
            in_thread: self.target.in_thread.clone(),
            also_in_channel: self.offers_also() && self.also,
            files: self.files().iter().map(|p| p.file.clone()).collect(),
        };
        // an error keeps everything: the words, the files, the quote
        let sent = self.board.borrow_mut().send_uploaded(&self.target.thread, out, &tickets);
        let post = match sent {
            Ok(post) => post,
            Err(e) => {
                self.error = Some(e.0);
                cx.notify();
                return;
            }
        };
        self.error = None;
        if let Some(v) = self.vim.as_mut() {
            v.reset();
        }
        self.vim_keys_to_box(cx);
        self.files.remove(&place);
        self.drafts.save("", &place, drafts::now());
        self.picker.text_changed("");
        self.input.update(cx, |t, cx| t.set_text("", cx));
        self.shown.clear();
        self.input.update(cx, |t, _| t.set_menu_open(false));
        self.also = false;
        self.drop_quote(cx);
        cx.emit(Sent(post));
        cx.notify();
    }

    /// Files dropped on the box, or picked: a chip each. One it can't take (gone, a folder, not readable) says why above
    /// the box; the others are attached and the words stay as they are.
    pub fn attach_paths(&mut self, paths: &[PathBuf], cx: &mut Context<Self>) {
        let mut wrong = vec![];
        for p in paths {
            let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| p.display().to_string());
            match attachment(p, &name) {
                Ok(file) => self.add_file(file, cx),
                Err(why) => wrong.push(format!("couldn't attach {name}: {why}")),
            }
        }
        self.error = (!wrong.is_empty()).then(|| wrong.join("; "));
        cx.notify();
    }

    fn pasted(&mut self, e: &PastedImage, cx: &mut Context<Self>) {
        let format = e.0.format;
        let ext = match format {
            gpui::ImageFormat::Jpeg => "jpg",
            gpui::ImageFormat::Webp => "webp",
            gpui::ImageFormat::Gif => "gif",
            _ => "png",
        };
        let n = self.files().len() + 1;
        let bytes = std::sync::Arc::from(e.0.bytes.as_slice());
        let file = Attachment { name: format!("pasted-image-{n}.{ext}"), mime: format.mime_type().into(), bytes: e.0.bytes.len(), source: Source::Bytes(bytes) };
        self.add_file(file, cx);
    }

    /// Text pasted past what a post holds: a file beside your words. An edit or an answer takes no files, and a
    /// command's value (`/secrets add NAME …`) never goes up as one, so those say so.
    fn pasted_long(&mut self, text: &str, cx: &mut Context<Self>) {
        if self.editing.is_some() || self.text(cx).trim_start().starts_with('/') {
            self.error = Some("Too long to paste here: 40,000 characters at most".into());
            cx.notify();
            return;
        }
        self.error = None;
        self.add_file(text_file(self.files().len() + 1, text.into()), cx);
    }

    fn add_file(&mut self, file: Attachment, cx: &mut Context<Self>) {
        let id = self.next_file;
        self.next_file += 1;
        if let (Source::Bytes(b), Some(format)) = (&file.source, gpui::ImageFormat::from_mime_type(&file.mime)) {
            self.previews.insert(id, std::sync::Arc::new(gpui::Image::from_bytes(format, b.to_vec())));
        }
        // it starts going up now, as the Mac's does (VEL-84)
        let ticket = if self.target.thread.is_empty() { None } else { self.board.borrow_mut().start_upload(&self.target.thread, &file) };
        self.files.entry(self.target.place()).or_default().push(Pending { id, file, ticket });
        if ticket.is_some() {
            self.watch_uploads(cx);
        }
        cx.notify();
    }

    pub fn remove_file(&mut self, id: u64, cx: &mut Context<Self>) {
        self.previews.remove(&id);
        if let Some(list) = self.files.get_mut(&self.target.place()) {
            for p in list.iter().filter(|p| p.id == id) {
                if let Some(t) = p.ticket {
                    self.board.borrow_mut().cancel_upload(t);
                }
            }
            list.retain(|p| p.id != id);
        }
        self.error = None;
        cx.notify();
    }

    fn buffer(&self, cx: &App) -> vim::Buffer {
        let t = self.input.read(cx);
        vim::Buffer { text: t.value().to_string(), selection: t.selection() }
    }

    /// what the vim keys made of the text and the cursor, into the box (and its draft)
    fn apply(&mut self, b: vim::Buffer, cx: &mut Context<Self>) {
        if b.text != self.text(cx) {
            self.picker.text_changed(&b.text);
            self.set_text(&b.text, cx);
        }
        self.input.update(cx, |t, cx| t.select(b.selection, cx));
        self.vim_keys_to_box(cx);
        cx.notify();
    }

    /// A key, before the box types it: in normal and visual mode the vim keys take letters, digits and the like, and ⌫
    /// ⌦ ← → ↑ ↓, which the box passes on to them there (`vim_keys_to_box`). ⌘ and ⌃ keys, and the other keys the box
    /// binds, Esc and Return among them, go on as they did. In insert mode the box types them.
    fn vim_key(&mut self, e: &gpui::KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        // the vault's list: Tab into it, then its own keys (VEL-130, vault.rs)
        if self.vault_key(e, cx) {
            return cx.stop_propagation();
        }
        let m = &e.keystroke.modifiers;
        // an answer above the box takes ⇞ ⇟ (a page of it) and ⌥⌘C (Copy) from the box, no pointer needed (VEL-129)
        if self.answer.is_some() {
            let page = match (e.keystroke.key.as_str(), m.modified()) {
                ("pageup", false) => 1.,
                ("pagedown", false) => -1.,
                // the vault's one Copy is C on a row
                ("c", true) if m.platform && m.alt && !m.shift && !m.control && self.vault.is_none() => {
                    self.copy_answer(cx);
                    return cx.stop_propagation();
                }
                _ => 0.,
            };
            if page != 0. {
                let h = &self.answer_scroll;
                let to = h.offset().y + h.bounds().size.height * 0.85 * page;
                h.set_offset(gpui::point(h.offset().x, to.clamp(-h.max_offset().height, px(0.))));
                cx.notify();
                return cx.stop_propagation();
            }
        }
        if self.vim.is_none() || m.platform || m.control || m.function || self.input.read(cx).is_composing() {
            return;
        }
        let key = match (e.keystroke.key.as_str(), m.shift || m.alt) {
            ("backspace", false) => Key::Backspace,
            ("delete", false) => Key::Delete,
            ("left", false) => Key::Char('h'),
            ("right", false) => Key::Char('l'),
            ("up", false) => Key::Char('k'),
            ("down", false) => Key::Char('j'),
            _ => {
                let mut chars = e.keystroke.key_char.as_deref().unwrap_or("").chars();
                let (Some(c), None) = (chars.next(), chars.next()) else { return };
                Key::Char(c)
            }
        };
        let mut b = self.buffer(cx);
        let Some(vim) = self.vim.as_mut() else { return };
        match vim.press(key, &mut b) {
            Outcome::Pass => {}
            Outcome::Handled => {
                cx.stop_propagation();
                self.apply(b, cx);
            }
            Outcome::Send => {
                cx.stop_propagation();
                self.send(cx);
            }
            Outcome::Leave => {
                cx.stop_propagation();
                cx.emit(Left);
            }
        }
    }

    /// Esc with no list open: normal mode, with the vim keys on (once more, nothing pending: the keys go back to the
    /// posts); without them, the keys go back at once. The draft is kept either way.
    fn escaped(&mut self, cx: &mut Context<Self>) {
        // the vault's list had the keys: back to the box (VEL-130)
        if self.vault_keys() {
            return self.vault_take_keys(false, cx);
        }
        let mut b = self.buffer(cx);
        if let Some(vim) = self.vim.as_mut()
            && vim.press(Key::Escape, &mut b) == Outcome::Handled
        {
            self.apply(b, cx);
            return;
        }
        // editing your post: Esc leaves it as it was, the keys staying here
        if self.cancel_edit(cx) {
            return;
        }
        // the vault's rows above the box: Esc closes them first
        if self.vault.is_some() {
            return self.close_answer(cx);
        }
        cx.emit(Left);
    }

    /// ⌘U and the paperclip: the file picker
    fn choose(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(gpui::PathPromptOptions { files: true, directories: false, multiple: true, prompt: None });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = picked.await {
                let _ = this.update(cx, |v, cx| v.attach_paths(&paths, cx));
            }
        })
        .detach();
    }

    /// The paperclip and the send arrow, as the Mac's composer draws them (MessageViews.swift:979, :1049): a 26 pt
    /// target that fills faintly under the pointer (`hoverTarget`), the symbol in it.
    fn button(&self, id: u64, symbol: AnyElement, on: bool, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        let p = palette(cx);
        let hover = alpha(p.text, Fill::HOVER_TARGET);
        div()
            .id(("reply-button", id as usize))
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(pt(26.))
            .rounded(pt(Radius::CHIP))
            .when(on, |d| d.cursor_pointer().hover(move |s| s.bg(hover)))
            .child(track(&self.rects, id))
            .child(symbol)
    }

    /// The @ list (MessageViews.swift:1666) and the / list (Commands.swift:23) over the box.
    fn menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.shown.is_empty() {
            return None;
        }
        let p = palette(cx);
        let hi = self.picker.index().min(self.shown.len() - 1);
        let (menu_id, item0) = self.menu_ids();
        let commands = menu_id == A_COMMANDS;
        let people = self.shown.iter().any(|s| matches!(s.kind, Kind::Person | Kind::Agent | Kind::Robot));
        let first_robot = self.shown.iter().position(|s| s.is_robot());
        let picked = alpha(p.highlight, 0.18);
        let caption = |text: String| div().text_size(TypeStyle::Caption.rems()).font_weight(FontWeight::MEDIUM).text_color(p.dim).child(text);
        let mut list = div().flex().flex_col().when(!commands, |d| d.p(pt(4.)));
        let board = self.board.borrow();
        let members = if people { board.members() } else { vec![] };
        let picture = |h: &str| members.iter().find(|m| m.handle == h).and_then(|m| next_board::files::member_picture(&*board, m.avatar_url.as_deref()));
        for (ix, s) in self.shown.iter().enumerate() {
            // "Robots", over the first of them (MessageViews.swift:1682)
            if Some(ix) == first_robot {
                list = list.child(
                    div().px(pt(8.)).pt(pt(4.)).pb(pt(1.)).text_size(TypeStyle::Caption.rems()).font_weight(FontWeight::SEMIBOLD).text_color(p.dim).child("Robots"),
                );
            }
            if commands && ix > 0 {
                list = list.child(div().ml(pt(10.)).h(px(1.)).bg(p.edge));
            }
            let row = div()
                .id(("reply-suggestion", ix))
                .relative()
                .flex()
                .flex_none()
                .items_center()
                .cursor_pointer()
                .when(ix == hi, |d| d.bg(picked))
                .child(track(&self.rects, item0 + ix as u64))
                .on_click(cx.listener(move |v, _, _, cx| v.pick(ix, cx)));
            let row = match s.kind {
                // its usage in mono, what it does under it (Commands.swift:109)
                Kind::Command => row
                    .flex_col()
                    .items_start()
                    .gap(pt(Space::XXS))
                    .px(pt(Space::S))
                    .py(pt(Space::XS))
                    .child(div().font_family(MONO).text_size(TypeStyle::Subheadline.rems()).font_weight(FontWeight::SEMIBOLD).child(s.label()))
                    .child(caption(s.name.clone()).line_clamp(2)),
                Kind::Person | Kind::Agent | Kind::Robot => access::member_row(row, s, ix == hi, picture(&s.insert), p),
                // a task's ref and its title; a command's word and what it's for
                Kind::Task | Kind::Arg => row
                    .gap(pt(8.))
                    .px(pt(8.))
                    .min_h(pt(32.))
                    .rounded(pt(Radius::CHIP))
                    .child(
                        div()
                            .flex_none()
                            .text_size(TypeStyle::Callout.rems())
                            .font_weight(FontWeight::SEMIBOLD)
                            .when(s.kind == Kind::Arg, |d| d.font_family(MONO))
                            .child(s.label()),
                    )
                    .child(caption(s.name.clone()).min_w_0().truncate()),
            };
            list = list.child(row);
        }
        // the @ list: 40 pt a row and 8 more, the Robots heading's 22, up to six rows' worth, the keys' hint in the room
        // under the last (MessageViews.swift:1693); the / list as tall as its rows. On the theme with a faint edge.
        let robots = if first_robot.is_some() { 22. } else { 0. };
        let tall = (self.shown.len() as f32 * 40. + 8. + robots).min(6. * 40. + 8.);
        Some(
            div()
                .relative()
                .child(
                    div()
                        .id("reply-menu")
                        .relative()
                        .flex()
                        .flex_col()
                        .when(commands, |d| d.max_h(rems(MOST)))
                        .when(!commands, |d| d.h(pt(tall)))
                        .overflow_y_scroll()
                        .rounded(pt(if commands { 14. } else { 10. }))
                        .border_1()
                        .border_color(looks::quaternary(p))
                        .bg(p.top)
                        .child(track(&self.rects, menu_id))
                        .child(list),
                )
                .when(people, |d| {
                    d.child(
                        div()
                            .absolute()
                            .bottom(pt(3.))
                            .right(pt(8.))
                            .text_size(TypeStyle::Caption2.rems())
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(looks::tertiary(p))
                            .child("\u{2191}\u{2193} to choose \u{b7} Tab or Return to pick \u{b7} Esc"),
                    )
                })
                .into_any_element(),
        )
    }

    /// The files on the reply, a 52 pt tile each (PendingChip, MessageViews.swift:1773): its picture, or its kind's symbol
    /// on a faint fill, r8, with the remove button over its top-right corner.
    fn chips(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let files = self.files().to_vec();
        if files.is_empty() {
            return None;
        }
        let p = palette(cx);
        let board = self.board.clone();
        let chips = files.into_iter().enumerate().map(|(ix, f)| {
            let id = f.id;
            let up = f.ticket.and_then(|t| board.borrow().upload_state(t));
            let preview = self.previews.get(&id).cloned().map(Into::into);
            let nodes = (A_CHIP0 + ix as u64, A_CHIP_CLEAR0 + ix as u64);
            upload_chip::chip(("reply-chip", ix), &f.file, preview, up.as_ref(), &p, &self.rects, nodes, cx.listener(move |v, _, _, cx| v.remove_file(id, cx)))
        });
        Some(div().relative().flex().flex_row().gap(pt(Space::S)).child(track(&self.rects, A_CHIPS)).children(chips).into_any_element())
    }

    /// the "/" list (commands, then their arguments) has its own node ids (190_000s), the @ and task list the box's
    fn menu_ids(&self) -> (u64, u64) {
        if self.shown.first().is_some_and(|s| matches!(s.kind, Kind::Command | Kind::Arg)) {
            (A_COMMANDS, A_COMMAND0)
        } else {
            (A_MENU, A_ITEM0)
        }
    }

    /// a private command's answer: for you only, with Copy (its token or link) and ×
    fn answer_row(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let a = self.answer.clone()?;
        let p = palette(cx).clone();
        let p = &p;
        // VEL-130: `/secrets list` is the vault's rows, its keys in the header, no Copy (C on a row is its one)
        let vault = self.vault.is_some();
        let rows = if vault { self.vault_body(p, cx) } else { vec![] };
        // more than its height shows: known once it's drawn, and guessed from its lines before
        let long = self.answer_scroll.max_offset().height > px(0.) || a.reply.lines().count() > ANSWER_MOST as usize || rows.len() > 12;
        let small = |id: u64, name: &'static str, label: &'static str| {
            div().id(name).relative().flex_none().px(pt(Space::XS)).cursor_pointer().text_color(p.dim).child(track(&self.rects, id)).child(label)
        };
        Some(
            div()
                .relative()
                .flex()
                .flex_col()
                .gap(pt(Space::XS))
                .px(pt(Space::M))
                .py(pt(Space::S))
                .rounded(pt(Radius::CARD))
                .border_1()
                .border_color(p.edge)
                .bg(p.surface)
                .child(track(&self.rects, A_ANSWER))
                .child(
                    div()
                        .flex()
                        // narrow (the largest text size), its keys go under it rather than being cut (VEL-130)
                        .flex_wrap()
                        .items_center()
                        .gap(pt(Space::S))
                        .typed(TypeStyle::Caption, p)
                        .text_color(p.dim)
                        .child(div().flex_grow().child(if vault { self.vault_title() } else { format!("/{}: only you see this", a.command) }))
                        .when(vault, |d| d.child(self.vault_hint(long)))
                        .when(long && !vault, |d| d.child("\u{21DE} \u{21DF} scroll"))
                        .when(!vault, |d| d.child(small(A_ANSWER_COPY, "reply-answer-copy", "Copy \u{2325}\u{2318}C").on_click(cx.listener(|v, _, _, cx| v.copy_answer(cx)))))
                        .child(small(A_ANSWER_CLOSE, "reply-answer-close", "\u{00D7}").on_click(cx.listener(|v, _, _, cx| v.close_answer(cx)))),
                )
                .children(if vault { self.vault_status(p, cx) } else { None })
                // a long one scrolls in its own height, the box staying on screen (VEL-129); the vault's rows are its
                // children, one a row, so ↑ ↓ bring the picked one into view
                .child(
                    div()
                        .id("reply-answer-body")
                        .max_h(rems(ANSWER_MOST))
                        .overflow_y_scroll()
                        .track_scroll(&self.answer_scroll)
                        .typed(TypeStyle::Subheadline, p)
                        .when(vault, |d| d.flex().flex_col().children(rows))
                        .when(!vault, |d| d.child(answer_markdown(&a.reply, p, self.board.clone(), &self.target.thread))),
                )
                .into_any_element(),
        )
    }

    fn copy_answer(&mut self, cx: &mut Context<Self>) {
        if let Some(a) = &self.answer {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(a.copyable()));
        }
    }

    fn error_row(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let e = self.error.clone()?;
        let p = palette(cx);
        Some(div().relative().px_3().text_sm().text_color(p.alert).child(track(&self.rects, A_ERROR)).child(e).into_any_element())
    }

    /// NORMAL or INSERT, and what's typed of a command not done yet, while the vim keys are on
    fn vim_badge(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let vim = self.vim.as_ref()?;
        let p = palette(cx);
        let mode = vim.mode();
        Some(
            div()
                .relative()
                .flex()
                .flex_none()
                .gap_1()
                .pb(rems(0.4))
                .text_xs()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .child(track(&self.rects, A_VIM))
                .when(!vim.pending().is_empty(), |d| d.child(div().text_color(p.dim).child(vim.pending().to_string())))
                .child(div().text_color(if mode == Mode::Insert { p.dim } else { p.accent }).child(mode.label()))
                .into_any_element(),
        )
    }

    /// In a thread: whether the reply shows in the channel too, under the box (loupe's prototype, MB-827). Not while a post
    /// of yours is edited there: it stays where it was posted.
    fn also_row(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.offers_also().then(|| {
            let p = palette(cx);
            div()
                .id("reply-also")
                .relative()
                .flex()
                .items_center()
                .gap(pt(6.))
                .px(pt(8.))
                .typed(TypeStyle::Footnote, p)
                .text_color(p.dim)
                .cursor_pointer()
                .child(track(&self.rects, A_ALSO))
                .child(icons::symbol(if self.also { "checkmark.square.fill" } else { "square" }, 13., if self.also { p.highlight } else { p.dim }))
                .child(ALSO)
                .on_click(cx.listener(|v, _, _, cx| v.toggle_also(cx)))
                .into_any_element()
        })
    }

    fn offers_also(&self) -> bool {
        self.target.in_thread.is_some() && self.editing.is_none()
    }

    pub fn toggle_also(&mut self, cx: &mut Context<Self>) {
        if self.offers_also() {
            self.also = !self.also;
            cx.notify();
        }
    }

    fn quote_row(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let q = self.quote.clone()?;
        let p = palette(cx);
        Some(
            div()
                .relative()
                .flex()
                .items_center()
                .gap_2()
                .px_3()
                .py_1()
                .border_l_2()
                .border_color(p.highlight)
                .child(track(&self.rects, A_QUOTE))
                .child(div().font_weight(gpui::FontWeight::SEMIBOLD).child(q.author))
                .child(div().flex_1().overflow_hidden().whitespace_nowrap().text_color(p.dim).child(q.excerpt))
                .child(
                    div()
                        .id("reply-quote-clear")
                        .relative()
                        .cursor_pointer()
                        .text_color(p.dim)
                        .px_1()
                        .child(track(&self.rects, A_QUOTE_CLEAR))
                        .child("\u{00D7}")
                        .on_click(cx.listener(|v, _, _, cx| v.drop_quote(cx))),
                )
                .into_any_element(),
        )
    }
}

impl Focusable for ReplyBox {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.input.read(cx).focus_handle(cx)
    }
}

impl Render for ReplyBox {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _s = gpui::frame_stats::span("ReplyBox::render");
        forget(&self.rects, A_BOX..120_000);
        forget(&self.rects, 190_000..A_END);
        let handle = self.input.read(cx).focus_handle(cx);
        if std::mem::take(&mut self.want_focus) {
            window.focus(&handle);
        }
        self.focused = handle.is_focused(window);
        a11y::request(window, cx);
        let p = palette(cx);
        let can = self.can_send(cx);
        let hover = gpui::Rgba { a: 0.18, ..p.highlight };
        // the box itself: the clip, the field and the arrow on the theme's surface, its edge the highlight while it
        // has the keys (MessageViews.swift:1061)
        let edge = if self.focused { alpha(p.highlight, 0.5) } else { secondary(p, 0.25) };
        let send = icons::symbol("arrow.up.circle.fill", 22., if can { p.highlight } else { secondary(p, 0.5) });
        let clip = icons::weighted("paperclip", 15., FontWeight::MEDIUM, p.dim);
        let surface = p.surface;
        // on the panel's own sky, no fill of its own (VEL-202, James [80833]): the panel is rounded and its foot is the
        // sky's bottom colour, while a square fill here painted past the panel's bottom corners
        div()
            .id("reply-box")
            .key_context("ReplyBox")
            .relative()
            .flex()
            .flex_col()
            .gap(pt(Space::S))
            .px(pt(Space::L))
            .py(pt(Space::M))
            .on_action(cx.listener(|v, _: &Attach, window, cx| v.choose(window, cx)))
            .on_action(cx.listener(|v, _: &FocusReply, _, cx| v.focus(cx)))
            .capture_key_down(cx.listener(Self::vim_key))
            .drag_over::<ExternalPaths>(move |s, _, _, _| s.bg(hover))
            .on_drop(cx.listener(|v, paths: &ExternalPaths, _, cx| v.attach_paths(paths.paths(), cx)))
            .child(track(&self.rects, A_BOX))
            .children(self.menu(cx))
            .children(self.answer_row(cx))
            .children(self.quote_row(cx))
            .children(self.edit_row(cx))
            .children(self.chips(cx))
            .children(self.error_row(cx))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_end()
                    .gap(pt(Space::S))
                    .px(pt(Space::S))
                    .py(pt(Space::XS))
                    .rounded(pt(Radius::PANEL))
                    .bg(surface)
                    .border_1()
                    .border_color(edge)
                    .child(
                        self.button(A_ATTACH, clip, true, cx)
                            .on_click(cx.listener(|v, _, window, cx| v.choose(window, cx))),
                    )
                    .child(div().relative().flex_1().py(pt(Space::XS)).child(track(&self.rects, A_INPUT)).child(self.input.clone()))
                    .children(self.vim_badge(cx))
                    .child(self.button(A_SEND, send, can, cx).when(can, |d| d.on_click(cx.listener(|v, _, _, cx| v.send(cx))))),
            )
            .children(self.also_row(cx))
            .child(div().h(px(0.)))
    }
}

impl Screen for ReplyBox {
    fn rects(&self) -> Rects {
        self.rects.clone()
    }

    fn focus(&self, window: &Window, cx: &App) -> Option<NodeId> {
        self.input.focus_handle(cx).is_focused(window).then_some(NodeId(A_INPUT))
    }

    fn focus_handles(&self, cx: &App) -> Vec<(NodeId, gpui::FocusHandle)> {
        vec![(NodeId(A_INPUT), self.input.focus_handle(cx))]
    }

    fn fragment(&self, cx: &App) -> Fragment {
        let rects = self.rects.borrow();
        let mut nodes: Vec<(NodeId, Node)> = vec![];
        let mut kids: Vec<NodeId> = vec![];
        let bounds = |n: &mut Node, id: u64| {
            if let Some(b) = rects.get(&id) {
                n.set_bounds(arect(*b));
            }
        };
        let mut add = |id: u64, n: Node, kids: &mut Vec<NodeId>| {
            kids.push(NodeId(id));
            nodes.push((NodeId(id), n));
        };

        if !self.shown.is_empty() {
            let (menu_id, item0) = self.menu_ids();
            let commands = menu_id == A_COMMANDS;
            let mut items = vec![];
            for (ix, s) in self.shown.iter().enumerate() {
                let id = item0 + ix as u64;
                let mut n = Node::new(Role::ListBoxOption);
                n.set_label(if commands { format!("{}: {}", s.label(), s.name) } else { format!("{} {}", s.label(), s.name) });
                n.set_selected(ix == self.picker.index().min(self.shown.len() - 1));
                n.add_action(A11yAction::Click);
                bounds(&mut n, id);
                items.push(NodeId(id));
                add(id, n, &mut Vec::new());
            }
            let mut menu = Node::new(Role::ListBox);
            let args = self.shown.first().is_some_and(|s| s.kind == Kind::Arg);
            menu.set_label(if args { "Arguments" } else if commands { "Commands" } else { "Suggestions" });
            menu.set_children(items);
            bounds(&mut menu, menu_id);
            add(menu_id, menu, &mut kids);
        }
        if self.answer.is_some() && self.vault.is_some() {
            let mut close = Node::new(Role::Button);
            close.set_label("Close the vault");
            close.add_action(A11yAction::Click);
            bounds(&mut close, A_ANSWER_CLOSE);
            add(A_ANSWER_CLOSE, close, &mut Vec::new());
            let mut inside = self.vault_nodes(&bounds, &mut |id, n| add(id, n, &mut Vec::new()));
            inside.push(NodeId(A_ANSWER_CLOSE));
            let mut n = Node::new(Role::GenericContainer);
            n.set_label(format!("{}. {}", self.vault_title(), self.vault_hint_spoken()));
            n.set_children(inside);
            bounds(&mut n, A_ANSWER);
            add(A_ANSWER, n, &mut kids);
        } else if let Some(a) = &self.answer {
            let mut copy = Node::new(Role::Button);
            copy.set_label("Copy");
            copy.add_action(A11yAction::Click);
            bounds(&mut copy, A_ANSWER_COPY);
            add(A_ANSWER_COPY, copy, &mut Vec::new());
            let mut close = Node::new(Role::Button);
            close.set_label("Close the answer");
            close.add_action(A11yAction::Click);
            bounds(&mut close, A_ANSWER_CLOSE);
            add(A_ANSWER_CLOSE, close, &mut Vec::new());
            let mut n = Node::new(Role::GenericContainer);
            n.set_label(format!("/{} answered, for you only: {}", a.command, a.reply.replace("**", "")));
            n.set_children(vec![NodeId(A_ANSWER_COPY), NodeId(A_ANSWER_CLOSE)]);
            bounds(&mut n, A_ANSWER);
            add(A_ANSWER, n, &mut kids);
        }
        self.edit_nodes(&bounds, &mut |id, n| add(id, n, &mut kids));
        if let Some(q) = &self.quote {
            let mut n = Node::new(Role::GenericContainer);
            n.set_label(format!("Replying to {}: {}", q.author, q.excerpt));
            bounds(&mut n, A_QUOTE);
            add(A_QUOTE, n, &mut kids);
            let mut c = Node::new(Role::Button);
            c.set_label("Stop replying to this post");
            c.add_action(A11yAction::Click);
            bounds(&mut c, A_QUOTE_CLEAR);
            add(A_QUOTE_CLEAR, c, &mut kids);
        }
        if self.offers_also() {
            let mut c = Node::new(Role::CheckBox);
            c.set_label(ALSO);
            c.set_toggled(if self.also { Toggled::True } else { Toggled::False });
            c.add_action(A11yAction::Click);
            bounds(&mut c, A_ALSO);
            add(A_ALSO, c, &mut kids);
        }
        if !self.files().is_empty() {
            // a list of the files, each its name and size, with its remove button inside
            let mut chips = vec![];
            for (ix, f) in self.files().iter().enumerate() {
                let (id, clear) = (A_CHIP0 + ix as u64, A_CHIP_CLEAR0 + ix as u64);
                let mut c = Node::new(Role::Button);
                c.set_label(format!("Remove {}", f.file.name));
                c.add_action(A11yAction::Click);
                bounds(&mut c, clear);
                add(clear, c, &mut Vec::new());
                let mut n = Node::new(Role::ListItem);
                let up = f.ticket.and_then(|t| self.board.borrow().upload_state(t));
                n.set_label(upload_chip::label(&f.file.name, &size_text(f.file.bytes), up.as_ref()));
                n.set_children(vec![NodeId(clear)]);
                bounds(&mut n, id);
                add(id, n, &mut chips);
            }
            let mut list = Node::new(Role::List);
            list.set_label("Attached files");
            list.set_children(chips);
            bounds(&mut list, A_CHIPS);
            add(A_CHIPS, list, &mut kids);
        }
        if let Some(e) = &self.error {
            let mut n = Node::new(Role::Label);
            n.set_label(e.clone());
            bounds(&mut n, A_ERROR);
            add(A_ERROR, n, &mut kids);
        }
        let mut attach = Node::new(Role::Button);
        attach.set_label("Attach files");
        attach.add_action(A11yAction::Click);
        bounds(&mut attach, A_ATTACH);
        add(A_ATTACH, attach, &mut kids);

        let mut input = Node::new(Role::MultilineTextInput);
        input.set_label(self.placeholder());
        input.set_value(self.text(cx));
        input.add_action(A11yAction::SetValue);
        input.add_action(A11yAction::Focus);
        bounds(&mut input, A_INPUT);
        add(A_INPUT, input, &mut kids);

        if let Some(vim) = &self.vim {
            let mut n = Node::new(Role::Label);
            n.set_label(format!("Vim mode: {}", vim.mode().label().to_lowercase()));
            bounds(&mut n, A_VIM);
            add(A_VIM, n, &mut kids);
        }

        let mut send = Node::new(Role::Button);
        send.set_label("Send");
        if self.can_send(cx) {
            send.add_action(A11yAction::Click);
        } else {
            send.set_disabled();
        }
        bounds(&mut send, A_SEND);
        add(A_SEND, send, &mut kids);

        let mut root = Node::new(Role::Group);
        root.set_label("Reply box");
        root.set_children(kids);
        bounds(&mut root, A_BOX);
        nodes.push((NodeId(A_BOX), root));
        Fragment { root: NodeId(A_BOX), nodes, focus: self.focused.then_some(NodeId(A_INPUT)) }
    }

    fn act(&mut self, req: &accesskit::ActionRequest, cx: &mut Context<Self>) -> bool {
        let id = req.target_node.0;
        if !ours(id) {
            return false;
        }
        match (id, req.action) {
            (A_INPUT, A11yAction::SetValue) => {
                if let Some(accesskit::ActionData::Value(v)) = &req.data {
                    let v = v.to_string();
                    let len = self.input.read(cx).value().len();
                    self.input.update(cx, |t, cx| t.replace_range(0..len, &v, cx));
                }
            }
            (A_INPUT, A11yAction::Focus) => self.focus(cx),
            (A_SEND, A11yAction::Click) => self.send(cx),
            (A_QUOTE_CLEAR, A11yAction::Click) => self.drop_quote(cx),
            (A_ALSO, A11yAction::Click) => self.toggle_also(cx),
            (editing::A_EDIT_CANCEL, A11yAction::Click) => {
                self.cancel_edit(cx);
            }
            (i, A11yAction::Click) if self.vault_act(i, cx) => {}
            (A_ANSWER_COPY, A11yAction::Click) => self.copy_answer(cx),
            (A_ANSWER_CLOSE, A11yAction::Click) => self.close_answer(cx),
            (i, A11yAction::Click) if (A_ITEM0..A_ITEMS_END).contains(&i) => self.pick((i - A_ITEM0) as usize, cx),
            (i, A11yAction::Click) if (A_COMMAND0..A_CHIPS).contains(&i) => self.pick((i - A_COMMAND0) as usize, cx),
            (i, A11yAction::Click) if (A_CHIP_CLEAR0..vault::A_VAULT0).contains(&i) => {
                if let Some(f) = self.files().get((i - A_CHIP_CLEAR0) as usize).map(|f| f.id) {
                    self.remove_file(f, cx);
                }
            }
            _ => return false,
        }
        true
    }
}

pub use drafts::{older_core, secret_add};

#[cfg(test)]
mod tests {
    /// VEL-205 (James [80842]): `/secrets add NAME [value]` is the store form's, never core's: its name, and a value
    /// typed after it; anything else isn't.
    #[test]
    fn secrets_add_is_the_store_forms() {
        assert_eq!(secret_add("/secrets add GRAFANA_TOKEN"), Some(("GRAFANA_TOKEN".into(), None)));
        assert_eq!(secret_add("  /Secrets ADD  linear.work  lin_api x  "), Some(("linear.work".into(), Some("lin_api x".into()))));
        assert_eq!(secret_add("/secrets add"), None, "no name: core's usage line, as before");
        assert_eq!(secret_add("/secrets list"), None);
        assert_eq!(secret_add("/secretsadd X"), None);
        assert_eq!(secret_add("secrets add X"), None, "not a command");
        assert_eq!(secret_add("/secrets   add\tX"), Some(("X".into(), None)), "any spacing");
        assert_eq!(secret_add("/secrets add X pointman://secret/X"), None, "a store's pointer is core's, posted as it is");
        assert_eq!(secret_add("/secrets add X pointman://secret/Y"), Some(("X".into(), Some("pointman://secret/Y".into()))), "another name's: a value");
        assert_eq!(secret_add("/secrets add X pointman://secret/X extra"), Some(("X".into(), Some("pointman://secret/X extra".into()))));
    }

    use super::*;
    use gpui::{EntityInputHandler, TestAppContext, VisualTestContext, WindowHandle};
    use next_board::secrets::Phase;
    use next_board::{Board, FixtureBoard, ListLoad};
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    fn setup(cx: &mut TestAppContext) -> (WindowHandle<ReplyBox>, SharedBoard) {
        cx.update(|cx| next_theme::install(cx, "night"));
        let board: SharedBoard = Rc::new(RefCell::new(FixtureBoard::new()));
        let b = board.clone();
        let w = cx.add_window(move |_, cx| ReplyBox::build(b, Drafts::in_memory(), cx));
        (w, board)
    }

    fn type_text(w: &WindowHandle<ReplyBox>, cx: &mut TestAppContext, text: &str) {
        w.update(cx, |r, window, cx| {
            r.input.update(cx, |t, cx| t.replace_text_in_range(None, text, window, cx));
        })
        .unwrap();
    }

    fn text(w: &WindowHandle<ReplyBox>, cx: &mut TestAppContext) -> String {
        w.read_with(cx, |r, cx| r.text(cx)).unwrap()
    }

    fn open(w: &WindowHandle<ReplyBox>, cx: &mut TestAppContext, t: Target) {
        w.update(cx, |r, _, cx| r.open(t, cx)).unwrap();
    }

    fn press_send(w: &WindowHandle<ReplyBox>, cx: &mut TestAppContext) {
        w.update(cx, |r, window, cx| {
            r.input.update(cx, |t, cx| t.dispatch_submit(window, cx));
        })
        .unwrap();
    }

    #[gpui::test]
    fn a_reply_goes_to_the_board_and_the_box_empties(cx: &mut TestAppContext) {
        let (w, board) = setup(cx);
        open(&w, cx, Target::thread("ch_30001"));
        let before = board.borrow().posts("ch_30001").len();
        type_text(&w, cx, "on it");
        assert!(w.read_with(cx, |r, cx| r.can_send(cx)).unwrap());
        press_send(&w, cx);
        let posts = board.borrow().posts("ch_30001");
        assert_eq!(posts.len(), before + 1);
        assert_eq!(post_text(posts.last().unwrap()), "on it");
        assert_eq!(text(&w, cx), "");
        assert!(!w.read_with(cx, |r, cx| r.can_send(cx)).unwrap(), "nothing to send now");
        assert_eq!(w.read_with(cx, |r, _| r.drafts.text("thread-ch_30001")).unwrap(), "", "the draft goes with it");
    }

    /// MB-1190: a form's verb with a key after its label is never kept as a draft, as it's typed nor after Return's
    /// refusal, and never posted: it stays in the box, said back without the rest.
    #[gpui::test]
    fn a_key_on_a_forms_line_is_never_kept_nor_posted(cx: &mut TestAppContext) {
        let (w, board) = setup(cx);
        open(&w, cx, Target::thread("ch_30001"));
        let before = board.borrow().posts("ch_30001").len();
        let draft = |w: &WindowHandle<ReplyBox>, cx: &mut TestAppContext| w.read_with(cx, |r, _| r.drafts.text("thread-ch_30001")).unwrap();
        type_text(&w, cx, "/browser add work");
        assert_eq!(draft(&w, cx), "/browser add work", "a label alone is kept");
        type_text(&w, cx, " sk-ant-abc123");
        assert_eq!(draft(&w, cx), "", "with a key after it: not kept as it's typed");
        press_send(&w, cx);
        assert_eq!(board.borrow().posts("ch_30001").len(), before, "not posted");
        assert_eq!(text(&w, cx), "/browser add work sk-ant-abc123", "kept in the box to fix");
        assert_eq!(w.read_with(cx, |r, _| r.error.clone()).unwrap().as_deref(), Some("Put the key in the form, not here: /browser add work"));
        type_text(&w, cx, "4");
        assert_eq!(draft(&w, cx), "", "nor at the next edit");
    }

    #[gpui::test]
    fn an_empty_box_sends_nothing(cx: &mut TestAppContext) {
        let (w, board) = setup(cx);
        open(&w, cx, Target::thread("ch_30001"));
        let before = board.borrow().posts("ch_30001").len();
        type_text(&w, cx, "  \n ");
        press_send(&w, cx);
        assert_eq!(board.borrow().posts("ch_30001").len(), before);
    }

    #[gpui::test]
    fn drafts_are_kept_per_thread_and_per_side_thread(cx: &mut TestAppContext) {
        let (w, _) = setup(cx);
        open(&w, cx, Target::thread("ch_30001"));
        type_text(&w, cx, "half a thought");
        open(&w, cx, Target::thread("ch_30002"));
        assert_eq!(text(&w, cx), "", "another thread's box is its own");
        type_text(&w, cx, "other thread");
        open(&w, cx, Target::side("ch_30001", "post_50000"));
        assert_eq!(text(&w, cx), "", "and so is a side thread's");
        type_text(&w, cx, "an aside");
        open(&w, cx, Target::thread("ch_30001"));
        assert_eq!(text(&w, cx), "half a thought");
        open(&w, cx, Target::thread("ch_30002"));
        assert_eq!(text(&w, cx), "other thread");
        open(&w, cx, Target::side("ch_30001", "post_50000"));
        assert_eq!(text(&w, cx), "an aside");
    }

    #[gpui::test]
    fn answering_a_post_quotes_it_and_sends_its_id(cx: &mut TestAppContext) {
        let (w, board) = setup(cx);
        let first = board.borrow().posts("ch_30001")[0].id.clone();
        open(&w, cx, Target::answering("ch_30001", &first));
        assert_eq!(w.read_with(cx, |r, _| r.placeholder()).unwrap(), "Reply to velocity");
        assert!(w.read_with(cx, |r, _| r.quote.as_ref().unwrap().excerpt.contains("GPUI shell")).unwrap());
        type_text(&w, cx, "yes");
        press_send(&w, cx);
        let sent = board.borrow().posts("ch_30001").pop().unwrap();
        assert_eq!(sent.reply_to.as_option().map(|r| r.id.clone()), Some(first));
        assert!(sent.in_thread.as_option().is_none());
        assert!(w.read_with(cx, |r, _| r.quote.is_none() && r.target.reply_to.is_none()).unwrap(), "the next one is a plain reply");
    }

    /// "Also show in channel" (MB-827): offered in a thread only, off each time, its reply shown in the channel while it's on.
    #[gpui::test]
    fn a_threads_reply_shows_in_the_channel_too_when_its_box_says_so(cx: &mut TestAppContext) {
        let (w, board) = setup(cx);
        let first = board.borrow().posts("ch_30001")[0].id.clone();
        let offered = |cx: &mut TestAppContext| w.read_with(cx, |r, cx| r.fragment(cx).nodes.into_iter().find(|(n, _)| n.0 == A_ALSO).and_then(|(_, n)| n.toggled())).unwrap();
        open(&w, cx, Target::thread("ch_30001"));
        assert_eq!(offered(cx), None, "not in the channel itself");
        open(&w, cx, Target::side("ch_30001", &first));
        assert_eq!(offered(cx), Some(Toggled::False));
        let click = accesskit::ActionRequest { action: A11yAction::Click, target_node: NodeId(A_ALSO), target_tree: accesskit::TreeId::ROOT, data: None };
        assert!(w.update(cx, |r, _, cx| r.act(&click, cx)).unwrap());
        assert_eq!(offered(cx), Some(Toggled::True));
        type_text(&w, cx, "for everyone");
        press_send(&w, cx);
        let sent = board.borrow().side_posts("ch_30001", &first).pop().unwrap();
        assert!(sent.also_in_channel && sent.in_thread.as_option().is_some_and(|r| r.id == first));
        assert_eq!(board.borrow().posts("ch_30001").pop().map(|p| p.id), Some(sent.id), "in the channel too");
        assert_eq!(offered(cx), Some(Toggled::False), "off again for the next one");
        type_text(&w, cx, "aside");
        press_send(&w, cx);
        assert!(!board.borrow().side_posts("ch_30001", &first).pop().unwrap().also_in_channel);
    }

    #[gpui::test]
    fn a_side_thread_reply_names_its_root_and_the_quote_can_be_dropped(cx: &mut TestAppContext) {
        let (w, board) = setup(cx);
        let first = board.borrow().posts("ch_30001")[0].id.clone();
        open(&w, cx, Target::side("ch_30001", &first));
        assert_eq!(w.read_with(cx, |r, _| r.placeholder()).unwrap(), "Reply in thread");
        type_text(&w, cx, "aside");
        press_send(&w, cx);
        // a side reply is kept in its root's side thread, not in the main stream
        let sent = board.borrow().side_posts("ch_30001", &first).pop().unwrap();
        assert_eq!(sent.in_thread.as_option().map(|r| r.id.clone()), Some(first.clone()));
        // dropping a quote keeps the words
        open(&w, cx, Target::answering("ch_30001", &first));
        type_text(&w, cx, "words");
        w.update(cx, |r, _, cx| r.drop_quote(cx)).unwrap();
        assert_eq!(text(&w, cx), "words");
        assert_eq!(w.read_with(cx, |r, _| r.placeholder()).unwrap(), "Write in VEL-29 shell: window and sidebar");
    }

    #[gpui::test]
    fn at_completion_from_the_board(cx: &mut TestAppContext) {
        let (w, _) = setup(cx);
        open(&w, cx, Target::thread("ch_28818"));
        type_text(&w, cx, "ask @vel");
        let handles = w.read_with(cx, |r, _| r.suggestions().iter().map(|s| s.insert.clone()).collect::<Vec<_>>()).unwrap();
        assert_eq!(handles[0], "velocity", "who's in the thread comes first: {handles:?}");
        assert!(handles.contains(&"vel29-posts".to_string()) && !handles.contains(&"james".to_string()));
        // ↓ shows the next name in the text, Return takes it with a space and closes the list
        w.update(cx, |r, _, cx| r.menu_key(MenuKey::Down, cx)).unwrap();
        assert_ne!(text(&w, cx), "ask @vel");
        w.update(cx, |r, _, cx| r.menu_key(MenuKey::Cancel, cx)).unwrap();
        assert_eq!(text(&w, cx), "ask @vel", "Esc puts back what was typed");
        w.update(cx, |r, _, cx| r.menu_key(MenuKey::Cancel, cx)).unwrap();
        assert!(w.read_with(cx, |r, _| r.suggestions().is_empty()).unwrap(), "and hides the list");
        type_text(&w, cx, "o");
        w.update(cx, |r, _, cx| r.menu_key(MenuKey::Accept, cx)).unwrap();
        assert_eq!(text(&w, cx), "ask @velocity ");
        assert!(w.read_with(cx, |r, _| r.suggestions().is_empty()).unwrap());
    }

    #[gpui::test]
    fn a_click_on_a_suggestion_takes_it(cx: &mut TestAppContext) {
        let (w, _) = setup(cx);
        open(&w, cx, Target::thread("ch_28818"));
        type_text(&w, cx, "@spa");
        w.update(cx, |r, _, cx| r.pick(0, cx)).unwrap();
        assert_eq!(text(&w, cx), "@spacesheep ");
    }

    #[gpui::test]
    fn task_refs_complete_from_the_boards_tasks(cx: &mut TestAppContext) {
        let (w, _) = setup(cx);
        open(&w, cx, Target::thread("ch_28818"));
        type_text(&w, cx, "see vel-2");
        let shown = w.read_with(cx, |r, _| r.suggestions().to_vec()).unwrap();
        assert_eq!(shown[0].insert, "VEL-29");
        assert_eq!(shown[0].name, "Window and sidebar");
        w.update(cx, |r, _, cx| r.menu_key(MenuKey::Accept, cx)).unwrap();
        assert_eq!(text(&w, cx), "see VEL-29 ");
    }

    #[gpui::test]
    fn files_by_drop_and_paste_go_with_the_reply(cx: &mut TestAppContext) {
        let (w, board) = setup(cx);
        open(&w, cx, Target::thread("ch_30001"));
        let dir = std::env::temp_dir().join(format!("next-reply-files-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let png = dir.join("shot.png");
        std::fs::write(&png, [0u8; 2048]).unwrap();
        w.update(cx, |r, _, cx| r.attach_paths(&[png.clone(), dir.clone(), dir.join("missing.txt")], cx)).unwrap();
        let files = w.read_with(cx, |r, _| r.files().to_vec()).unwrap();
        assert_eq!(files.len(), 1, "a folder and a missing file aren't attached");
        assert_eq!((files[0].file.name.as_str(), files[0].file.mime.as_str(), files[0].file.bytes), ("shot.png", "image/png", 2048));
        w.update(cx, |r, _, cx| {
            let img = gpui::Image::from_bytes(gpui::ImageFormat::Png, vec![1, 2, 3]);
            r.pasted(&PastedImage(img), cx)
        })
        .unwrap();
        assert_eq!(w.read_with(cx, |r, _| r.files().len()).unwrap(), 2);
        // files stay with their thread's draft
        open(&w, cx, Target::thread("ch_30002"));
        assert!(w.read_with(cx, |r, _| r.files().is_empty()).unwrap());
        open(&w, cx, Target::thread("ch_30001"));
        let id = w.read_with(cx, |r, _| r.files()[0].id).unwrap();
        w.update(cx, |r, _, cx| r.remove_file(id, cx)).unwrap();
        assert_eq!(w.read_with(cx, |r, _| r.files().len()).unwrap(), 1);
        // a file alone can be sent
        assert!(w.read_with(cx, |r, cx| r.can_send(cx)).unwrap());
        press_send(&w, cx);
        let sent = board.borrow().posts("ch_30001").pop().unwrap();
        assert_eq!(post_text(&sent), "\u{1F4CE} pasted-image-2.png");
        assert!(w.read_with(cx, |r, _| r.files().is_empty()).unwrap());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// MB-1225: core takes 40,000 characters. A longer paste is a .txt beside your words, whole; one that fits is typed.
    #[gpui::test]
    fn a_paste_too_long_for_a_post_goes_as_a_text_file(cx: &mut TestAppContext) {
        let (view, board, cx) = keyed(cx);
        opened(&view, cx, Target::thread("ch_30001"));
        cx.simulate_input("@kestrel summarise ");
        let paste = |cx: &mut VisualTestContext, s: &str| {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(s.into()));
            cx.simulate_keystrokes("cmd-v");
        };
        paste(cx, "this");
        assert_eq!(view.read_with(cx, |r, cx| r.text(cx)), "@kestrel summarise this");
        let long = "é line\n".repeat(6_000);
        paste(cx, &long);
        assert_eq!(view.read_with(cx, |r, cx| r.text(cx)), "@kestrel summarise this", "your words stay as they are");
        let file = view.read_with(cx, |r, _| r.files()[0].file.clone());
        assert_eq!((file.name.as_str(), file.mime.as_str(), file.bytes), ("pasted-text-1.txt", "text/plain", long.len()));
        assert!(matches!(&file.source, Source::Bytes(b) if b[..] == *long.as_bytes()), "every character, unchanged");
        view.update(cx, |r, cx| r.send(cx));
        let sent = board.borrow().posts("ch_30001").pop().unwrap();
        // a secret's value is never put in a file
        cx.simulate_input("/secrets add KEY ");
        paste(cx, &long);
        assert!(view.read_with(cx, |r, _| r.files().is_empty() && r.error().is_some_and(|e| e.starts_with("Too long"))));
        assert!(post_text(&sent).contains("@kestrel summarise this") && post_text(&sent).contains("pasted-text-1.txt"));
    }

    /// A draft already over the limit goes as a file on Return, and whoever it mentions still hears of it.
    #[gpui::test]
    fn a_draft_too_long_for_a_post_goes_as_a_text_file(cx: &mut TestAppContext) {
        let (w, board) = setup(cx);
        open(&w, cx, Target::thread("ch_30001"));
        let fits = "x".repeat(TEXT_MAX);
        w.update(cx, |r, _, cx| r.send_text(&fits, cx)).unwrap();
        assert_eq!(post_text(&board.borrow().posts("ch_30001").pop().unwrap()), fits, "at the limit it's still words");
        w.update(cx, |r, _, cx| r.send_text(&format!("@kestrel, read this\n{fits}\n@kestrel @wren"), cx)).unwrap();
        let sent = post_text(&board.borrow().posts("ch_30001").pop().unwrap());
        assert!(sent.starts_with("@kestrel @wren") && sent.contains("pasted-text-1.txt"), "{sent:.80}");
        assert_eq!(text(&w, cx), "");
    }

    #[gpui::test]
    fn return_does_not_send_while_the_ime_is_composing(cx: &mut TestAppContext) {
        let (w, board) = setup(cx);
        open(&w, cx, Target::thread("ch_30001"));
        let before = board.borrow().posts("ch_30001").len();
        w.update(cx, |r, window, cx| {
            r.input.update(cx, |t, cx| t.replace_and_mark_text_in_range(None, "にほん", Some(3..3), window, cx));
        })
        .unwrap();
        assert!(w.read_with(cx, |r, cx| r.input.read(cx).is_composing()).unwrap());
        press_send(&w, cx); // Return picks the IME's candidate
        assert_eq!(board.borrow().posts("ch_30001").len(), before);
        w.update(cx, |r, window, cx| {
            r.input.update(cx, |t, cx| t.replace_text_in_range(None, "日本", window, cx));
        })
        .unwrap();
        assert_eq!(text(&w, cx), "日本", "the draft kept the committed text");
        press_send(&w, cx);
        assert_eq!(post_text(&board.borrow().posts("ch_30001").pop().unwrap()), "日本");
    }

    /// The box in a window with the text input's keys bound, typed into through GPUI's own key dispatch.
    fn keyed(cx: &mut TestAppContext) -> (Entity<ReplyBox>, Rc<RefCell<FixtureBoard>>, &mut VisualTestContext) {
        cx.update(|cx| {
            next_theme::install(cx, "night");
            next_ui::text_input::bind_keys(cx);
        });
        let fixture = Rc::new(RefCell::new(FixtureBoard::new()));
        let board: SharedBoard = fixture.clone();
        let (view, cx) = cx.add_window_view(move |_, cx| ReplyBox::build(board, Drafts::in_memory(), cx));
        (view, fixture, cx)
    }

    /// how many times the box gave the keys back (`Left`)
    fn lefts(view: &Entity<ReplyBox>, cx: &mut VisualTestContext) -> Rc<Cell<u32>> {
        let n = Rc::new(Cell::new(0));
        let m = n.clone();
        cx.update(|_, cx| cx.subscribe(view, move |_, _: &Left, _| m.set(m.get() + 1)).detach());
        n
    }

    fn opened(view: &Entity<ReplyBox>, cx: &mut VisualTestContext, t: Target) {
        view.update(cx, |r, cx| r.open(t, cx));
        cx.update(|window, cx| window.draw(cx).clear());
    }

    fn has_keys(view: &Entity<ReplyBox>, cx: &mut VisualTestContext) -> bool {
        cx.update(|window, cx| view.read(cx).input.focus_handle(cx).is_focused(window))
    }

    fn node(f: &Fragment, id: u64) -> Option<&Node> {
        f.nodes.iter().find(|(n, _)| n.0 == id).map(|(_, n)| n)
    }

    #[gpui::test]
    fn slash_opens_the_commands_and_the_keys_pick_one(cx: &mut TestAppContext) {
        let (view, _, cx) = keyed(cx);
        let left = lefts(&view, cx);
        opened(&view, cx, Target::thread("ch_28818"));
        cx.simulate_input("/");
        let all = cx.read_entity(&view, |r, _| r.suggestions().to_vec());
        assert_eq!(all.len(), next_board::fixture_commands().len(), "every command the board has");
        assert_eq!(all[0].label(), "/spawn");
        // its list and rows are named nodes in the box's 190_000s
        let f = cx.read_entity(&view, |r, cx| r.fragment(cx));
        assert_eq!(node(&f, A_COMMANDS).unwrap().label(), Some("Commands"));
        let first = node(&f, A_COMMAND0).unwrap();
        assert_eq!(first.role(), Role::ListBoxOption);
        assert!(first.label().unwrap().starts_with("/spawn: Start a new agent"), "{:?}", first.label());
        assert!(node(&f, A_MENU).is_none(), "not the @ list's");

        cx.simulate_input("s");
        let shown: Vec<String> = cx.read_entity(&view, |r, _| r.suggestions().iter().map(|s| s.insert.clone()).collect());
        assert_eq!(shown, ["spawn", "status", "secrets", "sign-in"]);
        cx.simulate_keystrokes("down");
        assert_eq!(cx.read_entity(&view, |r, cx| r.text(cx)), "/status", "↓ shows the next in the text");
        cx.simulate_keystrokes("enter");
        assert_eq!(cx.read_entity(&view, |r, cx| r.text(cx)), "/status ", "Return takes it, a space for its arguments");
        assert!(cx.read_entity(&view, |r, _| r.suggestions().is_empty()), "and the list closes");

        // Esc twice: the first closes the list and keeps the text and the keys, the second gives the keys back
        cx.simulate_keystrokes("cmd-a backspace");
        cx.simulate_input("/pi");
        assert_eq!(cx.read_entity(&view, |r, _| r.suggestions().len()), 1);
        cx.simulate_keystrokes("escape");
        assert!(cx.read_entity(&view, |r, _| r.suggestions().is_empty()));
        assert_eq!(cx.read_entity(&view, |r, cx| r.text(cx)), "/pi", "the first Esc keeps what was typed");
        assert!(has_keys(&view, cx) && left.get() == 0, "and the box keeps the keys");
        cx.simulate_keystrokes("escape");
        assert_eq!(left.get(), 1, "Esc with no list gives the keys back");
        assert_eq!(cx.read_entity(&view, |r, cx| r.text(cx)), "/pi", "the draft kept");
    }

    #[gpui::test]
    fn a_commands_arguments_complete_and_a_private_one_runs_without_posting(cx: &mut TestAppContext) {
        let (view, board, cx) = keyed(cx);
        let text = |cx: &mut VisualTestContext| cx.read_entity(&view, |r, cx| r.text(cx));
        let shown = |cx: &mut VisualTestContext| cx.read_entity(&view, |r, _| r.suggestions().iter().map(|s| s.insert.clone()).collect::<Vec<_>>());
        opened(&view, cx, Target::thread("ch_28818"));
        cx.simulate_input("/tok");
        cx.simulate_keystrokes("enter");
        assert_eq!(text(cx), "/token ");
        assert_eq!(shown(cx), ["list", "create", "revoke"], "then what its first argument can be");
        cx.update(|window, cx| window.draw(cx).clear());
        let f = cx.read_entity(&view, |r, cx| r.fragment(cx));
        assert_eq!(node(&f, A_COMMANDS).unwrap().label(), Some("Arguments"));
        assert!(node(&f, A_COMMAND0).unwrap().label().unwrap().starts_with("list"));
        cx.simulate_keystrokes("down enter");
        assert_eq!(text(cx), "/token create ", "↓ and Return take one, a space for the next");
        cx.simulate_input("ci r");
        assert_eq!(shown(cx), ["reader"]);
        cx.simulate_keystrokes("escape");
        assert_eq!(text(cx), "/token create ci r", "Esc closes the list and keeps what's typed");
        cx.simulate_keystrokes("backspace backspace");

        // Return runs it: nothing posted, the answer above the box for you only, the typed text gone
        let posts = board.borrow().posts("ch_28818").len();
        cx.simulate_keystrokes("enter");
        assert_eq!(board.borrow().posts("ch_28818").len(), posts, "never posted");
        assert_eq!(board.borrow().runs.last().cloned(), Some(("token".into(), "create ci".into(), Some("ch_28818".into()))));
        assert_eq!(text(cx), "", "the typed text clears");
        assert_eq!(cx.read_entity(&view, |r, _| r.drafts.text("thread-ch_28818")), "", "and its draft");
        let answer = cx.read_entity(&view, |r, _| r.answer().cloned()).expect("its answer");
        assert_eq!(answer.command, "token");
        assert!(answer.reply.contains("`pm_fixture_ci_7f3a9c`"), "{}", answer.reply);
        cx.update(|window, cx| window.draw(cx).clear());
        let f = cx.read_entity(&view, |r, cx| r.fragment(cx));
        assert!(node(&f, A_ANSWER).unwrap().label().unwrap().starts_with("/token answered, for you only: Token ci made."));
        assert_eq!(node(&f, A_ANSWER_COPY).unwrap().label(), Some("Copy"));
        view.update(cx, |r, cx| r.copy_answer(cx));
        assert_eq!(cx.read_from_clipboard().and_then(|c| c.text()), Some("pm_fixture_ci_7f3a9c".into()), "Copy takes the token");

        // one it can't run: the error shows and the text stays, to fix
        cx.simulate_input("/member bogus");
        cx.simulate_keystrokes("enter");
        assert_eq!(cx.read_entity(&view, |r, _| r.error().map(str::to_string)), Some("/member has no bogus".into()));
        assert_eq!(text(cx), "/member bogus");
        assert_eq!(board.borrow().posts("ch_28818").len(), posts);
        view.update(cx, |r, cx| r.close_answer(cx));
        assert!(cx.read_entity(&view, |r, _| r.answer().is_none()));
        // a command that isn't private posts as it always did
        cx.simulate_keystrokes("cmd-a backspace");
        cx.simulate_input("/status");
        cx.simulate_keystrokes("escape enter");
        assert_eq!(board.borrow().posts("ch_28818").len(), posts + 1);
    }

    /// VEL-129: a long answer is copied whole (no one `code` in it to take).
    #[test]
    fn copy_takes_a_long_answer_whole() {
        let reply = "Vault:\n```json\n{\"secrets\": [{\"name\": \"K\"}]}\n```".to_string();
        assert_eq!(Answer { command: "secrets".into(), reply: reply.clone() }.copyable(), reply);
    }

    /// The fixture's 40-secret vault on the board, and the box on a thread with `/secrets list` run.
    fn vault_open(cx: &mut TestAppContext, set: impl FnOnce(&mut FixtureBoard)) -> (Entity<ReplyBox>, Rc<RefCell<FixtureBoard>>, &mut VisualTestContext) {
        let (view, board, cx) = keyed(cx);
        board.borrow_mut().vault = next_board::fixture_vault(40);
        set(&mut board.borrow_mut());
        opened(&view, cx, Target::thread("ch_28818"));
        cx.simulate_input("/secrets list");
        // no list is open once the verb's typed whole: Return runs it (an Esc here would give the keys back)
        assert!(cx.read_entity(&view, |r, _| r.suggestions().is_empty()));
        cx.simulate_keystrokes("enter");
        cx.update(|window, cx| window.draw(cx).clear());
        (view, board, cx)
    }

    fn row_label(view: &Entity<ReplyBox>, cx: &mut VisualTestContext, ix: u64) -> String {
        cx.update(|window, cx| window.draw(cx).clear());
        let f = cx.read_entity(view, |r, cx| r.fragment(cx));
        node(&f, vault::A_VAULT0 + 2 * ix).and_then(|n| n.label()).unwrap_or_default().to_string()
    }

    /// VEL-130: `/secrets list` is the vault's rows, read through the board's ListSecrets (core's typed command isn't
    /// run), in the answer's panel: its title says how many and that only you see it, no Copy in its header, and 40
    /// rows scroll in its own height, ⇟ and ⇞ a page at a time from the box.
    #[gpui::test]
    fn secrets_list_is_the_vaults_rows_in_the_answers_own_height(cx: &mut TestAppContext) {
        let (view, board, cx) = vault_open(cx, |_| {});
        assert_eq!(board.borrow().runs.last().cloned(), Some(("secrets".into(), "list".into(), None)), "read again through the board");
        assert!(!board.borrow().runs.iter().any(|r| r.2.is_some() && r.0 == "secrets"), "core's typed command never run");
        let answer = cx.read_entity(&view, |r, _| r.answer().cloned()).expect("its answer");
        assert_eq!((answer.command.as_str(), answer.reply.as_str()), ("secrets", ""));
        let f = cx.read_entity(&view, |r, cx| r.fragment(cx));
        assert!(node(&f, A_ANSWER).unwrap().label().unwrap().starts_with("Vault · 40 secrets · only you see this."));
        assert!(node(&f, A_ANSWER_COPY).is_none(), "no Copy up there: C on a row is the one");
        assert_eq!(node(&f, vault::A_VAULT).unwrap().children().len(), 40, "a row a secret");
        let first = row_label(&view, cx, 0);
        assert!(first.starts_with("GRAFANA_API_KEY, usable by velocity and vel29-trace, last used ") && first.ends_with(" by velocity, hidden"), "{first}");
        assert_eq!(row_label(&view, cx, 7), "LINEAR_API_KEY, usable by you, loupe, airlane, dd-files and shipwright, never used, hidden");
        let tall = node(&f, A_ANSWER).unwrap().bounds().expect("drawn").height();
        let rem = cx.update(|window, _| f32::from(window.rem_size())) as f64;
        assert!(tall > rem * 8. && tall < rem * (ANSWER_MOST as f64 + 6.), "{tall} pt tall");
        let top = |cx: &mut VisualTestContext| cx.read_entity(&view, |r, _| f32::from(r.answer_scroll.offset().y));
        cx.simulate_keystrokes("pagedown");
        cx.update(|window, cx| window.draw(cx).clear());
        let one = top(cx);
        assert!(one < -(rem as f32) * 8., "a page down: {one}");
        cx.simulate_keystrokes("pageup pageup");
        assert_eq!(top(cx), 0., "and back to its top, no further");
        cx.simulate_keystrokes("alt-cmd-c");
        assert_eq!(cx.read_from_clipboard(), None, "⌥⌘C copies nothing here");
        assert_eq!(cx.read_entity(&view, |r, cx| r.text(cx)), "", "none of them typed");
        // another private command's answer is Markdown again
        cx.simulate_input("/token list");
        cx.simulate_keystrokes("escape enter");
        assert!(cx.read_entity(&view, |r, _| r.vault.is_none() && r.answer().is_some_and(|a| a.reply.starts_with("Tokens:"))));
    }

    /// MB-1155 (James, Bug reports [111477]): `/secrets get NAME` is that secret's row alone in the vault's panel, with
    /// the keys at once, so V reveals it and C copies it; core's typed get (the item's JSON) isn't run. A name the
    /// vault hasn't got shows no row; with a flag it's still core's typed get.
    #[gpui::test]
    fn secrets_get_is_that_secrets_row_to_reveal_and_copy(cx: &mut TestAppContext) {
        let (view, board, cx) = keyed(cx);
        board.borrow_mut().vault = next_board::fixture_vault(40);
        opened(&view, cx, Target::thread("ch_28818"));
        let run = |cx: &mut VisualTestContext, text: &str| {
            cx.simulate_input(text);
            if !cx.read_entity(&view, |r, _| r.suggestions().is_empty()) {
                cx.simulate_keystrokes("escape");
            }
            cx.simulate_keystrokes("enter");
            cx.update(|window, cx| window.draw(cx).clear());
        };
        run(cx, "/secrets get rota.work");
        assert!(!board.borrow().runs.iter().any(|r| r.2.is_some() && r.0 == "secrets"), "core's typed get never run");
        assert_eq!(cx.read_entity(&view, |r, _| r.vault_rows().into_iter().map(|r| r.name).collect::<Vec<_>>()), ["rota.work"]);
        let f = cx.read_entity(&view, |r, cx| r.fragment(cx));
        assert!(node(&f, A_ANSWER).unwrap().label().unwrap().starts_with("Vault · rota.work · only you see this"));
        assert!(cx.read_entity(&view, |r, _| r.vault_keys()), "its row has the keys at once");
        cx.simulate_keystrokes("v");
        assert!(matches!(board.borrow().secret_chip(vault::VAULT, "rota.work").phase, Phase::Shown { .. }), "V reveals it");
        cx.simulate_keystrokes("escape escape");
        run(cx, "/secrets get NOPE");
        assert!(cx.read_entity(&view, |r, _| r.vault.is_some() && r.vault_rows().is_empty()), "no such secret: no row");
        cx.simulate_keystrokes("escape escape");
        run(cx, "/secrets get rota.work --log");
        assert!(cx.read_entity(&view, |r, _| r.vault.is_none()), "with a flag: core's typed get");
    }

    /// VEL-130: every row reachable and actable without a pointer. Tab gives the list the keys, ↑ ↓ pick, V reveals
    /// the picked row's value through the chips' own reveal (and hides it as the pick moves), C copies it through the
    /// app's Copy, never drawing a hidden one; a file and a secret nothing here can open don't reveal; any other key
    /// types; Esc gives the keys back, Esc again closes the panel, its values let go, then the keys leave the box.
    #[gpui::test]
    fn the_vaults_rows_take_the_keys_and_reveal_and_copy_as_a_chip_does(cx: &mut TestAppContext) {
        let (view, board, cx) = vault_open(cx, |_| {});
        let left = lefts(&view, cx);
        // the app's Copy, as secret_keys.rs makes it: the value shown, onto the clipboard
        let copies = Rc::new(RefCell::new(Vec::<String>::new()));
        let (b, c) = (board.clone(), copies.clone());
        cx.update(|_, cx| {
            cx.subscribe(&view, move |_, e: &vault::VaultCopy, cx| {
                if let Some(v) = b.borrow().copy_secret(vault::VAULT, &e.0) {
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(v));
                }
                c.borrow_mut().push(e.0.clone());
            })
            .detach()
        });
        let picked = |cx: &mut VisualTestContext| cx.read_entity(&view, |r, _| r.vault_picked());
        let chip = |name: &str| board.borrow().secret_chip(vault::VAULT, name).phase;
        let keys = |cx: &mut VisualTestContext| cx.read_entity(&view, |r, _| r.vault_keys());
        assert!(!keys(cx), "the box keeps the keys");
        cx.simulate_keystrokes("tab");
        assert!(keys(cx) && has_keys(&view, cx), "Tab: the list has them, the box its focus");
        assert_eq!(picked(cx).as_deref(), Some("GRAFANA_API_KEY"), "the first row picked");
        cx.simulate_keystrokes("up down");
        assert_eq!(picked(cx).as_deref(), Some("rota.work"));
        cx.simulate_keystrokes("v");
        assert!(matches!(chip("rota.work"), Phase::Shown { .. }), "V reveals it, as a chip's press");
        assert!(row_label(&view, cx, 1).ends_with(", shown, hides in 30 seconds") || row_label(&view, cx, 1).ends_with(", shown, hides in 29 seconds"));
        assert!(!row_label(&view, cx, 1).contains("stand-in"), "VoiceOver never reads the value");
        let f = cx.read_entity(&view, |r, cx| r.fragment(cx));
        let tall = |ix: u64| node(&f, vault::A_VAULT0 + 2 * ix).and_then(|n| n.bounds()).map_or(0., |b| b.height());
        assert!(tall(1) > tall(2) * 1.5, "revealed: as tall as its value, never squeezed ({} against {})", tall(1), tall(2));
        cx.simulate_keystrokes("v");
        assert_eq!(chip("rota.work"), Phase::Hidden, "and hides it again");
        cx.simulate_keystrokes("enter");
        assert!(matches!(chip("rota.work"), Phase::Shown { .. }), "Return reveals too");
        cx.simulate_keystrokes("down");
        assert_eq!(chip("rota.work"), Phase::Hidden, "hidden again as the pick moves");
        assert_eq!(picked(cx).as_deref(), Some("YOUTUBE_OAUTH"));
        cx.simulate_keystrokes("v c down v c");
        assert_eq!((chip("YOUTUBE_OAUTH"), chip("NEW_TOKEN")), (Phase::Hidden, Phase::Hidden), "a file, and no version ready: no reveal");
        assert!(copies.borrow().is_empty(), "and no copy");
        cx.simulate_keystrokes("down");
        assert_eq!(picked(cx).as_deref(), Some("OPENAI_API_KEY"));
        cx.simulate_keystrokes("c");
        assert_eq!(copies.borrow().as_slice(), ["OPENAI_API_KEY"]);
        assert_eq!(cx.read_from_clipboard().and_then(|c| c.text()).as_deref(), Some("stand-in value of OPENAI_API_KEY"), "C copies a hidden one");
        assert_eq!(chip("OPENAI_API_KEY"), Phase::Hidden, "never shown");
        assert_eq!(cx.read_entity(&view, |r, _| r.vault.as_ref().and_then(|v| v.copied().map(str::to_string))).as_deref(), Some("OPENAI_API_KEY"), "the row says Copied");
        cx.simulate_keystrokes("v c");
        assert!(matches!(chip("OPENAI_API_KEY"), Phase::Shown { .. }), "C on a shown one leaves it shown");
        assert_eq!(copies.borrow().len(), 2);
        // a letter: the box has the keys back, and types it
        cx.simulate_keystrokes("h");
        assert!(!keys(cx));
        assert_eq!(cx.read_entity(&view, |r, cx| r.text(cx)), "h");
        cx.simulate_keystrokes("backspace tab escape");
        assert!(!keys(cx) && cx.read_entity(&view, |r, _| r.vault.is_some()), "Esc: back to the box, the panel open");
        cx.simulate_keystrokes("escape");
        assert!(cx.read_entity(&view, |r, _| r.answer().is_none() && r.vault.is_none()), "Esc in the box closes it");
        assert_eq!(chip("OPENAI_API_KEY"), Phase::Hidden, "its value let go");
        assert_eq!(left.get(), 0);
        cx.simulate_keystrokes("escape");
        assert_eq!(left.get(), 1, "then the keys leave the box, as ever");
    }

    /// VEL-130: VoiceOver's press on a row reveals or hides it, the picked one's Copy copies it.
    #[gpui::test]
    fn voiceover_presses_a_row_and_its_copy(cx: &mut TestAppContext) {
        let (view, board, cx) = vault_open(cx, |_| {});
        let copies = Rc::new(Cell::new(0));
        let c = copies.clone();
        cx.update(|_, cx| cx.subscribe(&view, move |_, _: &vault::VaultCopy, _| c.set(c.get() + 1)).detach());
        cx.update(|window, cx| window.draw(cx).clear());
        let press = |cx: &mut VisualTestContext, id: u64| {
            view.update(cx, |r, cx| r.act(&accesskit::ActionRequest { action: A11yAction::Click, target_node: NodeId(id), target_tree: accesskit::TreeId::ROOT, data: None }, cx))
        };
        assert!(press(cx, vault::A_VAULT0 + 2 * 4));
        assert_eq!(cx.read_entity(&view, |r, _| r.vault_picked()).as_deref(), Some("OPENAI_API_KEY"), "pressed: picked");
        assert!(matches!(board.borrow().secret_chip(vault::VAULT, "OPENAI_API_KEY").phase, Phase::Shown { .. }), "and revealed");
        cx.update(|window, cx| window.draw(cx).clear());
        let f = cx.read_entity(&view, |r, cx| r.fragment(cx));
        assert_eq!(node(&f, vault::A_VAULT0 + 2 * 4 + 1).unwrap().label(), Some("Copy OPENAI_API_KEY"));
        assert!(press(cx, vault::A_VAULT0 + 2 * 4 + 1));
        assert_eq!(copies.get(), 1);
    }

    /// VEL-130: each state says its next step: reading (nothing, then grey rows), empty, failed with Retry (R, or
    /// pressed), and offline: the last list, when it's from, and no reveal.
    #[gpui::test]
    fn the_vaults_states_each_say_their_next_step(cx: &mut TestAppContext) {
        let line = |view: &Entity<ReplyBox>, cx: &mut VisualTestContext| {
            cx.update(|window, cx| window.draw(cx).clear());
            let f = cx.read_entity(view, |r, cx| r.fragment(cx));
            (node(&f, vault::A_VAULT_LINE).and_then(|n| n.label()).map(str::to_string), node(&f, vault::A_VAULT_RETRY).is_some())
        };
        let (view, board, cx) = vault_open(cx, |b| {
            b.vault.clear();
            b.loads.insert("secrets".into(), ListLoad::Loading);
        });
        assert_eq!(line(&view, cx), (Some("Reading the vault…".into()), false), "the first read");
        board.borrow_mut().loads.insert("secrets".into(), ListLoad::Loaded);
        assert_eq!(line(&view, cx), (Some("No secrets yet. Add one with /secrets add.".into()), false));
        board.borrow_mut().loads.insert("secrets".into(), ListLoad::Failed { why: "boom".into(), offline: false });
        assert_eq!(line(&view, cx), (Some("Couldn't read the vault.".into()), true));
        let reads = |b: &Rc<RefCell<FixtureBoard>>| b.borrow().runs.iter().filter(|r| r.0 == "secrets").count();
        let before = reads(&board);
        cx.simulate_keystrokes("tab r");
        assert_eq!(reads(&board), before + 1, "R reads it again");
        view.update(cx, |r, cx| r.act(&accesskit::ActionRequest { action: A11yAction::Click, target_node: NodeId(vault::A_VAULT_RETRY), target_tree: accesskit::TreeId::ROOT, data: None }, cx));
        assert_eq!(reads(&board), before + 2, "and so does Retry");
        // offline with a list: the list, when it's from, no reveal
        board.borrow_mut().vault = next_board::fixture_secrets();
        board.borrow_mut().loads.insert("secrets".into(), ListLoad::Failed { why: "unreachable".into(), offline: true });
        assert_eq!(line(&view, cx), (Some("Offline. This list is from 1 h ago.".into()), true));
        assert!(row_label(&view, cx, 0).ends_with(", hidden, needs a connection"), "{}", row_label(&view, cx, 0));
        cx.simulate_keystrokes("v");
        assert_eq!(board.borrow().secret_chip(vault::VAULT, "GRAFANA_API_KEY").phase, Phase::Hidden, "no reveal offline");
    }

    #[gpui::test]
    fn vim_keys_edit_the_reply_in_normal_mode(cx: &mut TestAppContext) {
        let (view, board, cx) = keyed(cx);
        let left = lefts(&view, cx);
        let text = |cx: &mut VisualTestContext| cx.read_entity(&view, |r, cx| r.text(cx));
        let mode = |cx: &mut VisualTestContext| cx.read_entity(&view, |r, _| r.vim_mode());
        // off: Esc gives the keys back at once, and letters type
        opened(&view, cx, Target::thread("ch_30001"));
        cx.simulate_input("x");
        cx.simulate_keystrokes("escape");
        assert_eq!((left.get(), text(cx), mode(cx)), (1, "x".to_string(), None));

        view.update(cx, |r, cx| r.set_vim(true, cx));
        opened(&view, cx, Target::thread("ch_30002"));
        assert_eq!(mode(cx), Some(Mode::Insert), "typing, as the box always starts");
        cx.simulate_input("hello world");
        cx.simulate_keystrokes("escape");
        assert_eq!(mode(cx), Some(Mode::Normal));
        assert_eq!(cx.read_entity(&view, |r, cx| r.input.read(cx).selection()), 10..11, "a block on the last letter typed");
        let f = cx.read_entity(&view, |r, cx| r.fragment(cx));
        assert_eq!(node(&f, A_VIM).unwrap().label(), Some("Vim mode: normal"));

        cx.simulate_keystrokes("b x");
        assert_eq!(text(cx), "hello orld", "b back a word, x takes its letter");
        cx.simulate_keystrokes("0 d w");
        assert_eq!(text(cx), "orld");
        cx.simulate_keystrokes("a");
        assert_eq!(mode(cx), Some(Mode::Insert));
        cx.simulate_input("X");
        assert_eq!(text(cx), "oXrld", "a types after the cursor's letter");
        cx.simulate_keystrokes("escape o");
        cx.simulate_input("next");
        assert_eq!(text(cx), "oXrld\nnext", "o opens a line below");
        cx.simulate_keystrokes("escape k d d");
        assert_eq!(text(cx), "next", "k up a line, dd takes it");
        cx.simulate_keystrokes("l l h");
        assert_eq!(cx.read_entity(&view, |r, cx| r.input.read(cx).selection()), 1..2, "hjkl move the block");
        assert_eq!(cx.read_entity(&view, |r, _| r.drafts.text("thread-ch_30002")), "next", "the draft follows");
        assert_eq!(left.get(), 1);
        cx.simulate_keystrokes("escape");
        assert_eq!(left.get(), 2, "Esc in normal mode, nothing pending: the keys go back");
        assert_eq!(text(cx), "next");

        // Return in normal mode sends, and the box starts typing again
        let before = board.borrow().posts("ch_30002").len();
        cx.simulate_keystrokes("enter");
        assert_eq!(board.borrow().posts("ch_30002").len(), before + 1);
        assert_eq!(post_text(board.borrow().posts("ch_30002").last().unwrap()), "next");
        assert_eq!((text(cx), mode(cx)), (String::new(), Some(Mode::Insert)));
    }

    #[gpui::test]
    fn backspace_and_the_arrows_move_in_normal_mode_and_edit_while_typing(cx: &mut TestAppContext) {
        let (view, _, cx) = keyed(cx);
        let text = |cx: &mut VisualTestContext| cx.read_entity(&view, |r, cx| r.text(cx));
        let sel = |cx: &mut VisualTestContext| cx.read_entity(&view, |r, cx| r.input.read(cx).selection());
        view.update(cx, |r, cx| r.set_vim(true, cx));
        opened(&view, cx, Target::thread("ch_30003"));
        cx.simulate_input("one two");
        cx.simulate_keystrokes("backspace");
        assert_eq!(text(cx), "one tw", "typing: ⌫ deletes, as it always did");
        cx.simulate_keystrokes("escape");
        assert_eq!(sel(cx), 5..6);
        cx.simulate_keystrokes("backspace backspace");
        assert_eq!(text(cx), "one tw", "normal mode: ⌫ moves back and deletes nothing");
        assert_eq!(sel(cx), 3..4);
        cx.simulate_keystrokes("left");
        assert_eq!(sel(cx), 2..3, "← is h");
        cx.simulate_keystrokes("right right");
        assert_eq!(sel(cx), 4..5, "→ is l");
        cx.simulate_keystrokes("delete");
        assert_eq!(text(cx), "one w", "⌦ is x");
        cx.simulate_keystrokes("0 v e");
        assert_eq!((sel(cx), cx.read_entity(&view, |r, _| r.vim_mode())), (0..3, Some(Mode::Visual)), "v and a motion select");
        cx.simulate_keystrokes("d");
        assert_eq!(text(cx), " w", "d takes what's selected");
        cx.simulate_keystrokes("o");
        cx.simulate_input("xy");
        cx.simulate_keystrokes("escape up");
        assert_eq!(sel(cx), 1..2, "↑ is k");
        cx.simulate_keystrokes("down");
        assert_eq!(sel(cx), 4..5, "↓ is j");
        cx.simulate_keystrokes("a backspace");
        assert_eq!(text(cx), " w\nx", "typing again: ⌫ deletes");
    }

    /// what a Finder copy leaves for ⌘V (the pasteboard reader's stand-in: the real one is next-ui's test)
    fn finder_copied() -> Vec<PathBuf> {
        let dir = std::env::temp_dir().join(format!("next-reply-finder-{}", std::process::id()));
        vec![dir.join("report.pdf"), dir.join("gone.txt")]
    }

    #[gpui::test]
    fn files_copied_in_finder_paste_as_chips_not_their_names(cx: &mut TestAppContext) {
        let (view, _, cx) = keyed(cx);
        opened(&view, cx, Target::thread("ch_30004"));
        let pdf = finder_copied()[0].clone();
        std::fs::create_dir_all(pdf.parent().unwrap()).unwrap();
        std::fs::write(&pdf, [0u8; 1500]).unwrap();
        cx.simulate_input("see ");
        // Finder puts the names on the clipboard as text too: without the reader, ⌘V types them, as before
        cx.write_to_clipboard(gpui::ClipboardItem::new_string("report.pdf\ngone.txt".into()));
        cx.simulate_keystrokes("cmd-v");
        assert_eq!(cx.read_entity(&view, |r, cx| r.text(cx)), "see report.pdf\ngone.txt");
        view.update(cx, |r, cx| {
            r.input.update(cx, |t, cx| t.set_text("see ", cx));
            r.set_file_paste(finder_copied, cx);
        });
        cx.simulate_keystrokes("cmd-v");
        assert_eq!(cx.read_entity(&view, |r, cx| r.text(cx)), "see ", "the names aren't typed");
        let names: Vec<(String, usize)> = cx.read_entity(&view, |r, _| r.files().iter().map(|f| (f.file.name.clone(), f.file.bytes)).collect());
        assert_eq!(names, [("report.pdf".to_string(), 1500)], "the file that's there is a chip");
        assert_eq!(cx.read_entity(&view, |r, _| r.error().map(str::to_string)), Some("couldn't attach gone.txt: it's gone".into()));
        // with no files on it, ⌘V is text again
        view.update(cx, |r, cx| r.set_file_paste(Vec::new, cx));
        cx.simulate_keystrokes("cmd-v");
        assert_eq!(cx.read_entity(&view, |r, cx| r.text(cx)), "see report.pdf\ngone.txt");
        let _ = std::fs::remove_dir_all(pdf.parent().unwrap());
    }

    #[gpui::test]
    fn files_show_as_chips_and_an_error_keeps_the_reply(cx: &mut TestAppContext) {
        let (view, board, cx) = keyed(cx);
        opened(&view, cx, Target::thread("ch_30001"));
        cx.simulate_input("caption");
        let dir = std::env::temp_dir().join(format!("next-reply-chips-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let png = dir.join("shot.png");
        std::fs::write(&png, [7u8; 2048]).unwrap();
        // dropped: the file, a folder and one that's gone (what the box's on_drop hands it)
        view.update(cx, |r, cx| r.attach_paths(&[png.clone(), dir.clone(), dir.join("missing.txt")], cx));
        let folder = dir.file_name().unwrap().to_string_lossy().to_string();
        assert_eq!(
            cx.read_entity(&view, |r, _| r.error().map(str::to_string)),
            Some(format!("couldn't attach {folder}: it's a folder; couldn't attach missing.txt: it's gone"))
        );
        assert_eq!(cx.read_entity(&view, |r, _| r.files().len()), 1);
        // pasted: an image on the clipboard, ⌘V
        cx.write_to_clipboard(gpui::ClipboardItem::new_image(&gpui::Image::from_bytes(gpui::ImageFormat::Png, vec![1, 2, 3])));
        cx.simulate_keystrokes("cmd-v");
        assert_eq!(cx.read_entity(&view, |r, cx| r.text(cx)), "caption", "the words are as typed");
        let names: Vec<(String, usize)> = cx.read_entity(&view, |r, _| r.files().iter().map(|f| (f.file.name.clone(), f.file.bytes)).collect());
        assert_eq!(names, [("shot.png".to_string(), 2048), ("pasted-image-2.png".to_string(), 3)]);

        // chips: a list of named items, each with its remove button, in the box's 190_000s
        cx.update(|window, cx| window.draw(cx).clear());
        let f = cx.read_entity(&view, |r, cx| r.fragment(cx));
        let list = node(&f, A_CHIPS).unwrap();
        assert_eq!((list.role(), list.label()), (Role::List, Some("Attached files")));
        assert_eq!(list.children(), [NodeId(A_CHIP0), NodeId(A_CHIP0 + 1)]);
        let chip = node(&f, A_CHIP0).unwrap();
        assert_eq!((chip.role(), chip.label()), (Role::ListItem, Some("shot.png, 2 KB")));
        assert!(chip.bounds().is_some(), "where it's drawn");
        assert_eq!(chip.children(), [NodeId(A_CHIP_CLEAR0)]);
        assert_eq!(node(&f, A_CHIP_CLEAR0).unwrap().label(), Some("Remove shot.png"));
        assert_eq!(node(&f, A_CHIP0 + 1).unwrap().label(), Some("pasted-image-2.png, 3 B"));

        // the file goes before it's sent: the reply doesn't go, and keeps its words and files
        std::fs::remove_file(&png).unwrap();
        let before = board.borrow().posts("ch_30001").len();
        cx.simulate_keystrokes("enter");
        assert_eq!(board.borrow().posts("ch_30001").len(), before);
        assert_eq!(cx.read_entity(&view, |r, _| r.error().map(str::to_string)), Some("couldn't read shot.png: it's gone".into()));
        assert_eq!(cx.read_entity(&view, |r, cx| r.text(cx)), "caption");
        assert_eq!(cx.read_entity(&view, |r, _| r.files().len()), 2);
        let f = cx.read_entity(&view, |r, cx| r.fragment(cx));
        assert_eq!(node(&f, A_ERROR).unwrap().label(), Some("couldn't read shot.png: it's gone"));

        // × on its chip (as agent-desktop clicks it), then Return: it goes, with the pasted image's bytes
        let click = accesskit::ActionRequest { action: A11yAction::Click, target_tree: accesskit::TreeId::ROOT, target_node: NodeId(A_CHIP_CLEAR0), data: None };
        view.update(cx, |r, cx| assert!(r.act(&click, cx)));
        assert_eq!(cx.read_entity(&view, |r, _| (r.files().len(), r.error().is_none())), (1, true));
        cx.simulate_keystrokes("enter");
        let sent = board.borrow().posts("ch_30001").pop().unwrap();
        assert_eq!(post_text(&sent), "caption\n\u{1F4CE} pasted-image-2.png");
        let up: Vec<(String, String, Vec<u8>)> = board.borrow().uploads().iter().map(|(p, f, b)| (p.clone(), f.name.clone(), b.clone())).collect();
        assert_eq!(up, [(sent.id.clone(), "pasted-image-2.png".to_string(), vec![1, 2, 3])]);
        assert_eq!(cx.read_entity(&view, |r, cx| (r.text(cx), r.files().len())), (String::new(), 0));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_vim_setting_is_off_unless_true() {
        assert!(!vim_setting(""));
        assert!(!vim_setting("theme = \"day\""));
        assert!(vim_setting("[compose]\nvim = true"));
        assert!(vim_setting("compose.vim = true\nzoom = 1.25"));
        assert!(!vim_setting("[compose]\nvim = \"yes\""));
        assert!(!vim_setting("not toml ["));
    }

    #[test]
    fn the_keys_come_from_the_actions() {
        let mut keys = Keys::builtin();
        assert_eq!(keys.register(actions()), ["compose.send", "compose.newline"]);
        assert_eq!(keys.keys("compose.send")[0].text(), "enter");
        let nl: Vec<String> = keys.keys("compose.newline").iter().map(|t| t.text()).collect();
        assert_eq!(nl, ["shift+enter", "opt+enter"]);
        assert_eq!(keys.keys("thread.attach")[0].text(), "cmd+u", "keys.toml's own");
        assert_eq!(keys.keys("thread.attach")[0].first().gpui(), "cmd-u");
    }

    #[gpui::test]
    fn the_accessibility_tree_names_the_box(cx: &mut TestAppContext) {
        let (w, _) = setup(cx);
        open(&w, cx, Target::thread("ch_28818"));
        type_text(&w, cx, "hi @spa");
        let f = w.read_with(cx, |r, cx| r.fragment(cx)).unwrap();
        assert_eq!(f.root, NodeId(A_BOX));
        assert!(f.nodes.iter().all(|(id, _)| (110_000..120_000).contains(&id.0)), "inside the screen's range");
        let input = &f.nodes.iter().find(|(id, _)| id.0 == A_INPUT).unwrap().1;
        assert_eq!(input.role(), Role::MultilineTextInput);
        assert_eq!(input.value(), Some("hi @spa"));
        assert_eq!(input.label(), Some("Write in Planning"));
        assert!(f.nodes.iter().any(|(id, n)| id.0 == A_ITEM0 && n.label() == Some("@spacesheep Spacesheep")));
        let send = &f.nodes.iter().find(|(id, _)| id.0 == A_SEND).unwrap().1;
        assert_eq!(send.label(), Some("Send"));
        // a set-value from agent-desktop is typing
        let req = accesskit::ActionRequest {
            action: A11yAction::SetValue,
            target_tree: accesskit::TreeId::ROOT,
            target_node: NodeId(A_INPUT),
            data: Some(accesskit::ActionData::Value("set from outside".into())),
        };
        w.update(cx, |r, _, cx| assert!(r.act(&req, cx))).unwrap();
        assert_eq!(text(&w, cx), "set from outside");
        let click = accesskit::ActionRequest { action: A11yAction::Click, target_node: NodeId(A_SEND), data: None, ..req };
        w.update(cx, |r, _, cx| assert!(r.act(&click, cx))).unwrap();
        assert_eq!(text(&w, cx), "");
    }

    // dd-files: a chip's file goes up as it's attached (VEL-84; the fixture stages its state by the file's name)

    fn attach(view: &Entity<ReplyBox>, cx: &mut VisualTestContext, names: &[&str]) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("next-reply-uploads-{}-{}", std::process::id(), names[0]));
        std::fs::create_dir_all(&dir).unwrap();
        let paths: Vec<std::path::PathBuf> = names.iter().map(|n| dir.join(n)).collect();
        for p in &paths {
            std::fs::write(p, [1u8, 2, 3]).unwrap();
        }
        view.update(cx, |r, cx| r.attach_paths(&paths, cx));
        cx.update(|window, cx| window.draw(cx).clear());
        dir
    }

    fn chip_label(view: &Entity<ReplyBox>, cx: &mut VisualTestContext, ix: u64) -> Option<String> {
        let f = cx.read_entity(view, |r, cx| r.fragment(cx));
        node(&f, A_CHIP0 + ix).and_then(|n| n.label().map(str::to_string))
    }

    #[gpui::test]
    fn a_chip_shows_its_file_going_up_and_return_sends_once_its_up(cx: &mut TestAppContext) {
        let (view, board, cx) = keyed(cx);
        opened(&view, cx, Target::thread("ch_30001"));
        cx.simulate_input("the render");
        let dir = attach(&view, cx, &["render-uploading-42.png"]);
        assert!(cx.read_entity(&view, |r, _| r.files()[0].ticket.is_some()), "it started going up as it was attached");
        assert_eq!(chip_label(&view, cx, 0).as_deref(), Some("render-uploading-42.png, 3 B, 42 percent uploaded"));
        let before = board.borrow().posts("ch_30001").len();
        cx.simulate_keystrokes("enter");
        assert_eq!(board.borrow().posts("ch_30001").len(), before, "not while it's going up");
        assert_eq!(cx.read_entity(&view, |r, _| r.error().map(str::to_string)), Some("Sending once render-uploading-42.png is up".into()));
        assert_eq!(cx.read_entity(&view, |r, cx| r.text(cx)), "the render", "the words stay till it goes");
        // a tick while it's going does nothing more; once it's up, the next one sends it
        assert!(view.update(cx, |r, cx| r.uploads_moved(cx)));
        assert_eq!(board.borrow().posts("ch_30001").len(), before);
        board.borrow_mut().finish_uploads();
        assert!(!view.update(cx, |r, cx| r.uploads_moved(cx)), "nothing's going any more");
        let posts = board.borrow().posts("ch_30001");
        assert_eq!(posts.len(), before + 1, "it sent itself");
        assert_eq!(post_text(posts.last().unwrap()), "the render\n\u{1F4CE} render-uploading-42.png");
        assert_eq!(cx.read_entity(&view, |r, _| (r.files().len(), r.error().map(str::to_string))), (0, None));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[gpui::test]
    fn a_file_that_didnt_go_up_says_so_and_keeps_the_reply(cx: &mut TestAppContext) {
        let (view, board, cx) = keyed(cx);
        opened(&view, cx, Target::thread("ch_30001"));
        let dir = attach(&view, cx, &["notes-failed.pdf", "shot.png"]);
        assert_eq!(chip_label(&view, cx, 0).as_deref(), Some("notes-failed.pdf, 3 B, didn't upload: core: 413 files are at most 5 GB here"));
        assert_eq!(chip_label(&view, cx, 1).as_deref(), Some("shot.png, 3 B"), "one that's up reads as before");
        let before = board.borrow().posts("ch_30001").len();
        cx.simulate_keystrokes("enter");
        assert_eq!(board.borrow().posts("ch_30001").len(), before);
        assert_eq!(
            cx.read_entity(&view, |r, _| r.error().map(str::to_string)),
            Some("notes-failed.pdf didn't upload: core: 413 files are at most 5 GB here".into())
        );
        assert_eq!(cx.read_entity(&view, |r, _| r.files().len()), 2);
        // without it, the reply goes
        let id = cx.read_entity(&view, |r, _| r.files()[0].id);
        view.update(cx, |r, cx| r.remove_file(id, cx));
        cx.simulate_keystrokes("enter");
        assert_eq!(board.borrow().posts("ch_30001").len(), before + 1);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[gpui::test]
    fn a_removed_chip_stops_its_upload(cx: &mut TestAppContext) {
        let (view, board, cx) = keyed(cx);
        opened(&view, cx, Target::thread("ch_30001"));
        let dir = attach(&view, cx, &["clip-preparing.mov"]);
        assert_eq!(chip_label(&view, cx, 0).as_deref(), Some("clip-preparing.mov, 3 B, getting ready to upload"));
        let (id, ticket) = cx.read_entity(&view, |r, _| (r.files()[0].id, r.files()[0].ticket.unwrap()));
        view.update(cx, |r, cx| r.remove_file(id, cx));
        assert_eq!(board.borrow().cancelled_uploads(), [ticket]);
        assert_eq!(board.borrow().upload_state(ticket), None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[gpui::test]
    fn a_reply_waiting_for_its_files_stays_put_when_you_go_elsewhere(cx: &mut TestAppContext) {
        let (view, board, cx) = keyed(cx);
        opened(&view, cx, Target::thread("ch_30001"));
        cx.simulate_input("later");
        let dir = attach(&view, cx, &["cut-uploading-10.mov"]);
        cx.simulate_keystrokes("enter");
        // elsewhere (a thread the fixture takes posts in), with words of its own typed: the tick sends neither reply
        opened(&view, cx, Target::thread("ch_28818"));
        cx.simulate_input("a draft of its own");
        let elsewhere = board.borrow().posts("ch_28818").len();
        board.borrow_mut().finish_uploads();
        view.update(cx, |r, cx| r.uploads_moved(cx));
        assert_eq!(board.borrow().posts("ch_28818").len(), elsewhere, "the other place's draft isn't sent");
        assert_eq!(cx.read_entity(&view, |r, cx| r.text(cx)), "a draft of its own");
        let before = board.borrow().posts("ch_30001").len();
        assert!(post_text(board.borrow().posts("ch_30001").last().unwrap()) != "later\n\u{1F4CE} cut-uploading-10.mov", "not sent from elsewhere");
        opened(&view, cx, Target::thread("ch_30001"));
        assert_eq!(cx.read_entity(&view, |r, cx| (r.text(cx), r.files().len())), ("later".to_string(), 1), "its words and file wait there");
        cx.simulate_keystrokes("enter");
        assert_eq!(board.borrow().posts("ch_30001").len(), before + 1);
        let _ = std::fs::remove_dir_all(dir);
    }
}
