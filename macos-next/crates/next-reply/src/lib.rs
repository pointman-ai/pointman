//! The reply box (VEL-29): the Mac app's composer on GPUI.
//!
//! What it does, as the Mac's `Composer` does it:
//!   - multi-line input (`next_ui::TextInput::multiline`): Return sends, ⇧↩ and ⌥↩ break the line, the IME's marked
//!     text is kept; the keys are the `compose.send` / `compose.newline` actions (`actions()`, `bind_keys`)
//!   - `@name` and task-ref (`VEL-2…`) completion from the `Board` (`mention.rs`), ↑ ↓ Tab Return Esc
//!   - a draft kept per thread, and per side thread (`drafts.rs`), brought back when its box opens
//!   - targets: the thread itself, a post it answers (its quote above), or a post's side thread (`Target`)
//!   - files, by drop, paste or the paperclip; the upload is stubbed (the fixture keeps the names)
//!
//! `view(board, cx)` makes the box; `open(target)` points it at a thread. Its accessibility ids are 110_000..120_000.

pub mod drafts;
pub mod mention;

use std::collections::HashMap;
use std::path::PathBuf;

use gpui::{
    AnyElement, App, Context, Entity, ExternalPaths, FocusHandle, Focusable, IntoElement, Render, Subscription, Window,
    actions, div, prelude::*, px, rems,
};
use next_actions::{Action, Keys};
use next_board::{Attachment, Outgoing, Post, SharedBoard, post_text};
use next_theme::palette;
use next_ui::a11y::{self, Fragment, Screen};
use next_ui::accesskit::{self, Action as A11yAction, Node, NodeId, Role};
use next_ui::text_input::{Changed, Escaped, MenuKey, PastedImage};
use next_ui::{Rects, Submitted, TextInput, arect, forget, track};

use drafts::Drafts;
use mention::{Picker, Suggestion};

/// this screen's node ids (110_000..120_000)
const A_BOX: u64 = 110_000;
const A_INPUT: u64 = 110_001;
const A_SEND: u64 = 110_002;
const A_ATTACH: u64 = 110_003;
const A_QUOTE: u64 = 110_004;
const A_QUOTE_CLEAR: u64 = 110_005;
const A_MENU: u64 = 110_010;
const A_ITEM0: u64 = 110_100;
const A_CHIP0: u64 = 110_500;
const A_CHIP_CLEAR0: u64 = 110_600;

actions!(reply, [Attach, FocusReply]);

/// The menu's rows are this tall (rems), and the list scrolls past this height: the Mac's 50 and 260 points
const ROW: f32 = 2.;
const MOST: f32 = 16.25;
/// at most this many lines before the box scrolls
const LINES: usize = 10;

/// Where a reply goes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Target {
    pub thread: String,
    /// the post whose side thread this box is
    pub side_of: Option<String>,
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
        Target { thread: id.into(), side_of: Some(root.into()), ..Default::default() }
    }

    fn place(&self) -> String {
        drafts::place(&self.thread, self.side_of.as_deref())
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
}

/// The reply went (the post as the board has it).
pub struct Sent(pub Post);
impl gpui::EventEmitter<Sent> for ReplyBox {}

pub struct ReplyBox {
    board: SharedBoard,
    input: Entity<TextInput>,
    drafts: Drafts,
    target: Target,
    title: String,
    quote: Option<Quote>,
    picker: Picker,
    shown: Vec<Suggestion>,
    files: HashMap<String, Vec<Pending>>,
    next_file: u64,
    rects: Rects,
    want_focus: bool,
    focused: bool,
    _subs: Vec<Subscription>,
}

/// The box, its drafts kept in a file next to the settings.
pub fn view(board: SharedBoard, cx: &mut App) -> Entity<ReplyBox> {
    view_with(board, Drafts::load(Drafts::default_path()), cx)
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

fn size_text(bytes: usize) -> String {
    match bytes {
        b if b < 1_000 => format!("{b} B"),
        b if b < 1_000_000 => format!("{:.0} KB", b as f64 / 1e3),
        b => format!("{:.1} MB", b as f64 / 1e6),
    }
}

impl ReplyBox {
    fn build(board: SharedBoard, drafts: Drafts, cx: &mut Context<ReplyBox>) -> ReplyBox {
        let input = cx.new(|cx| TextInput::multiline(cx, "Reply", LINES));
        let subs = vec![
            cx.subscribe(&input, |v, _, _: &Changed, cx| v.typed(cx)),
            cx.subscribe(&input, |v, _, e: &MenuKey, cx| v.menu_key(*e, cx)),
            cx.subscribe(&input, |v, _, _: &Submitted, cx| v.send(cx)),
            cx.subscribe(&input, |_, _, _: &Escaped, cx| cx.emit(Left)),
            cx.subscribe(&input, |v, _, e: &PastedImage, cx| v.pasted(e, cx)),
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
            next_file: 1,
            rects: Rects::default(),
            want_focus: false,
            focused: false,
            _subs: subs,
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

    pub fn files(&self) -> &[Pending] {
        self.files.get(&self.target.place()).map(|f| f.as_slice()).unwrap_or(&[])
    }

    /// the box says what it answers
    pub fn placeholder(&self) -> String {
        match (&self.quote, &self.target.side_of) {
            (Some(q), _) => format!("Reply to {}", q.author),
            (None, Some(_)) => "Comment on the post".into(),
            _ => format!("Reply to {}", if self.title.is_empty() { "the thread" } else { &self.title }),
        }
    }

    /// Points the box at a thread, a post to answer, or a post's side thread: this place's draft and files come back,
    /// what's typed in the one it leaves was kept already.
    pub fn open(&mut self, target: Target, cx: &mut Context<Self>) {
        self.target = target;
        let board = self.board.borrow();
        self.title = board
            .channels()
            .iter()
            .flat_map(|c| board.threads(&c.id))
            .find(|t| t.id == self.target.thread)
            .map(|t| t.title)
            .unwrap_or_default();
        let posts = board.posts(&self.target.thread);
        let post_of = |id: &Option<String>| id.as_ref().and_then(|id| posts.iter().find(|p| p.id == *id).cloned());
        let quoted = if self.target.side_of.is_some() { None } else { post_of(&self.target.reply_to) };
        self.quote = quoted.map(|p| Quote {
            author: p.author.as_option().map(|a| a.name.clone()).unwrap_or_default(),
            excerpt: post_text(&p).chars().take(120).collect::<String>().replace('\n', " "),
        });
        if let Some(root) = post_of(&self.target.side_of) {
            let who = root.author.as_option().map(|a| a.name.clone()).unwrap_or_default();
            self.title = format!("{who}'s post");
        }
        self.picker.load(&*board, &self.target.thread);
        drop(board);
        let draft = self.drafts.text(&self.target.place());
        let ph = self.placeholder();
        self.input.update(cx, |t, cx| {
            t.set_text(&draft, cx);
            t.set_placeholder(&ph, cx);
        });
        self.shown.clear();
        self.input.update(cx, |t, _| t.set_menu_open(false));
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
        self.drafts.save(&text, &self.target.place(), drafts::now());
        self.refresh_menu(&text, cx);
    }

    fn refresh_menu(&mut self, text: &str, cx: &mut Context<Self>) {
        self.shown = self.picker.suggestions(text);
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
        self.drafts.save(text, &self.target.place(), drafts::now());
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

    /// Return, or the arrow: the words and files go to the board, the box empties and its draft goes.
    pub fn send(&mut self, cx: &mut Context<Self>) {
        if !self.can_send(cx) || self.target.thread.is_empty() {
            return;
        }
        let place = self.target.place();
        let out = Outgoing {
            text: self.text(cx).trim().to_string(),
            reply_to: self.target.reply_to.clone(),
            side_of: self.target.side_of.clone(),
            files: self.files().iter().map(|p| p.file.clone()).collect(),
        };
        let Some(post) = self.board.borrow_mut().send(&self.target.thread, out) else { return };
        self.files.remove(&place);
        self.drafts.save("", &place, drafts::now());
        self.picker.text_changed("");
        self.input.update(cx, |t, cx| t.set_text("", cx));
        self.shown.clear();
        self.input.update(cx, |t, _| t.set_menu_open(false));
        self.drop_quote(cx);
        cx.emit(Sent(post));
        cx.notify();
    }

    /// files dropped on the box, or picked
    pub fn attach_paths(&mut self, paths: &[PathBuf], cx: &mut Context<Self>) {
        for p in paths {
            let Ok(meta) = std::fs::metadata(p) else { continue };
            if !meta.is_file() {
                continue;
            }
            let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            let file = Attachment { mime: mime_of(&name).into(), name, bytes: meta.len() as usize };
            self.add_file(file, cx);
        }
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
        let file = Attachment { name: format!("pasted-image-{n}.{ext}"), mime: format.mime_type().into(), bytes: e.0.bytes.len() };
        self.add_file(file, cx);
    }

    fn add_file(&mut self, file: Attachment, cx: &mut Context<Self>) {
        let id = self.next_file;
        self.next_file += 1;
        self.files.entry(self.target.place()).or_default().push(Pending { id, file });
        cx.notify();
    }

    pub fn remove_file(&mut self, id: u64, cx: &mut Context<Self>) {
        if let Some(list) = self.files.get_mut(&self.target.place()) {
            list.retain(|p| p.id != id);
        }
        cx.notify();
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

    fn button(&self, id: u64, label: &'static str, on: bool, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        let p = palette(cx);
        div()
            .id(("reply-button", id as usize))
            .relative()
            .flex()
            .items_center()
            .justify_center()
            .size(rems(2.))
            .rounded_full()
            .text_size(rems(1.1))
            .text_color(if on { p.ink } else { p.dim })
            .when(on, |d| d.bg(p.highlight).cursor_pointer())
            .child(track(&self.rects, id))
            .child(label)
    }

    fn menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.shown.is_empty() {
            return None;
        }
        let p = palette(cx);
        let hi = self.picker.index().min(self.shown.len() - 1);
        let rows = self.shown.iter().enumerate().map(|(ix, s)| {
            div()
                .id(("reply-suggestion", ix))
                .relative()
                .flex()
                .items_center()
                .gap_2()
                .px_3()
                .h(rems(ROW))
                .flex_none()
                .cursor_pointer()
                .when(ix == hi, |d| d.bg(p.surface))
                .child(track(&self.rects, A_ITEM0 + ix as u64))
                .child(div().font_weight(gpui::FontWeight::SEMIBOLD).child(s.label()))
                .child(div().text_color(p.dim).child(s.name.clone()))
                .when(s.is_robot(), |d| d.child(div().text_color(p.dim).text_xs().child("robot: wakes no one")))
                .on_click(cx.listener(move |v, _, _, cx| v.pick(ix, cx)))
        });
        Some(
            div()
                .id("reply-menu")
                .relative()
                .flex()
                .flex_col()
                .h(rems(mention::list_height(self.shown.len(), ROW, MOST)))
                .overflow_y_scroll()
                .rounded_md()
                .border_1()
                .border_color(p.edge)
                .bg(p.top)
                .child(track(&self.rects, A_MENU))
                .children(rows)
                .into_any_element(),
        )
    }

    fn chips(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let files = self.files().to_vec();
        if files.is_empty() {
            return None;
        }
        let p = palette(cx);
        let chips = files.into_iter().enumerate().map(|(ix, f)| {
            let id = f.id;
            div()
                .relative()
                .flex()
                .items_center()
                .gap_2()
                .px_2()
                .py_1()
                .rounded_md()
                .bg(p.surface)
                .border_1()
                .border_color(p.edge)
                .child(track(&self.rects, A_CHIP0 + ix as u64))
                .child(div().child(format!("\u{1F4CE} {}", f.file.name)))
                .child(div().text_color(p.dim).text_xs().child(size_text(f.file.bytes)))
                .child(
                    div()
                        .id(("reply-chip-remove", ix))
                        .relative()
                        .cursor_pointer()
                        .text_color(p.dim)
                        .px_1()
                        .child(track(&self.rects, A_CHIP_CLEAR0 + ix as u64))
                        .child("\u{00D7}")
                        .on_click(cx.listener(move |v, _, _, cx| v.remove_file(id, cx))),
                )
        });
        Some(div().flex().flex_row().flex_wrap().gap_2().children(chips).into_any_element())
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
        forget(&self.rects, A_BOX..120_000);
        let handle = self.input.read(cx).focus_handle(cx);
        if std::mem::take(&mut self.want_focus) {
            window.focus(&handle);
        }
        self.focused = handle.is_focused(window);
        a11y::request(window, cx);
        let p = palette(cx);
        let can = self.can_send(cx);
        let hover = gpui::Rgba { a: 0.18, ..p.highlight };
        div()
            .id("reply-box")
            .key_context("ReplyBox")
            .relative()
            .flex()
            .flex_col()
            .gap_1()
            .px_4()
            .py(rems(0.6))
            .on_action(cx.listener(|v, _: &Attach, window, cx| v.choose(window, cx)))
            .on_action(cx.listener(|v, _: &FocusReply, _, cx| v.focus(cx)))
            .drag_over::<ExternalPaths>(move |s, _, _, _| s.bg(hover))
            .on_drop(cx.listener(|v, paths: &ExternalPaths, _, cx| v.attach_paths(paths.paths(), cx)))
            .child(track(&self.rects, A_BOX))
            .children(self.menu(cx))
            .children(self.quote_row(cx))
            .children(self.chips(cx))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_end()
                    .gap_2()
                    .child(
                        self.button(A_ATTACH, "\u{1F4CE}", true, cx)
                            .bg(gpui::transparent_black())
                            .on_click(cx.listener(|v, _, window, cx| v.choose(window, cx))),
                    )
                    .child(div().relative().flex_1().child(track(&self.rects, A_INPUT)).child(self.input.clone()))
                    .child(self.button(A_SEND, "\u{2191}", can, cx).when(can, |d| d.on_click(cx.listener(|v, _, _, cx| v.send(cx))))),
            )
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
            let mut items = vec![];
            for (ix, s) in self.shown.iter().enumerate() {
                let id = A_ITEM0 + ix as u64;
                let mut n = Node::new(Role::ListBoxOption);
                n.set_label(format!("{} {}", s.label(), s.name));
                n.set_selected(ix == self.picker.index().min(self.shown.len() - 1));
                n.add_action(A11yAction::Click);
                bounds(&mut n, id);
                items.push(NodeId(id));
                add(id, n, &mut Vec::new());
            }
            let mut menu = Node::new(Role::ListBox);
            menu.set_label("Suggestions");
            menu.set_children(items);
            bounds(&mut menu, A_MENU);
            add(A_MENU, menu, &mut kids);
        }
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
        for (ix, f) in self.files().iter().enumerate() {
            let mut n = Node::new(Role::GenericContainer);
            n.set_label(format!("Attached: {} ({})", f.file.name, size_text(f.file.bytes)));
            bounds(&mut n, A_CHIP0 + ix as u64);
            add(A_CHIP0 + ix as u64, n, &mut kids);
            let mut c = Node::new(Role::Button);
            c.set_label(format!("Remove {}", f.file.name));
            c.add_action(A11yAction::Click);
            bounds(&mut c, A_CHIP_CLEAR0 + ix as u64);
            add(A_CHIP_CLEAR0 + ix as u64, c, &mut kids);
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
        if !(A_BOX..120_000).contains(&id) {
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
            (i, A11yAction::Click) if (A_ITEM0..A_CHIP0).contains(&i) => self.pick((i - A_ITEM0) as usize, cx),
            (i, A11yAction::Click) if i >= A_CHIP_CLEAR0 => {
                if let Some(f) = self.files().get((i - A_CHIP_CLEAR0) as usize).map(|f| f.id) {
                    self.remove_file(f, cx);
                }
            }
            _ => return false,
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{EntityInputHandler, TestAppContext, WindowHandle};
    use next_board::{Board, FixtureBoard};
    use std::cell::RefCell;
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
        open(&w, cx, Target::thread("thr_30001"));
        let before = board.borrow().posts("thr_30001").len();
        type_text(&w, cx, "on it");
        assert!(w.read_with(cx, |r, cx| r.can_send(cx)).unwrap());
        press_send(&w, cx);
        let posts = board.borrow().posts("thr_30001");
        assert_eq!(posts.len(), before + 1);
        assert_eq!(post_text(posts.last().unwrap()), "on it");
        assert_eq!(text(&w, cx), "");
        assert!(!w.read_with(cx, |r, cx| r.can_send(cx)).unwrap(), "nothing to send now");
        assert_eq!(w.read_with(cx, |r, _| r.drafts.text("thread-thr_30001")).unwrap(), "", "the draft goes with it");
    }

    #[gpui::test]
    fn an_empty_box_sends_nothing(cx: &mut TestAppContext) {
        let (w, board) = setup(cx);
        open(&w, cx, Target::thread("thr_30001"));
        let before = board.borrow().posts("thr_30001").len();
        type_text(&w, cx, "  \n ");
        press_send(&w, cx);
        assert_eq!(board.borrow().posts("thr_30001").len(), before);
    }

    #[gpui::test]
    fn drafts_are_kept_per_thread_and_per_side_thread(cx: &mut TestAppContext) {
        let (w, _) = setup(cx);
        open(&w, cx, Target::thread("thr_30001"));
        type_text(&w, cx, "half a thought");
        open(&w, cx, Target::thread("thr_30002"));
        assert_eq!(text(&w, cx), "", "another thread's box is its own");
        type_text(&w, cx, "other thread");
        open(&w, cx, Target::side("thr_30001", "post_50000"));
        assert_eq!(text(&w, cx), "", "and so is a side thread's");
        type_text(&w, cx, "an aside");
        open(&w, cx, Target::thread("thr_30001"));
        assert_eq!(text(&w, cx), "half a thought");
        open(&w, cx, Target::thread("thr_30002"));
        assert_eq!(text(&w, cx), "other thread");
        open(&w, cx, Target::side("thr_30001", "post_50000"));
        assert_eq!(text(&w, cx), "an aside");
    }

    #[gpui::test]
    fn answering_a_post_quotes_it_and_sends_its_id(cx: &mut TestAppContext) {
        let (w, board) = setup(cx);
        let first = board.borrow().posts("thr_30001")[0].id.clone();
        open(&w, cx, Target::answering("thr_30001", &first));
        assert_eq!(w.read_with(cx, |r, _| r.placeholder()).unwrap(), "Reply to velocity");
        assert!(w.read_with(cx, |r, _| r.quote.as_ref().unwrap().excerpt.contains("GPUI shell")).unwrap());
        type_text(&w, cx, "yes");
        press_send(&w, cx);
        let sent = board.borrow().posts("thr_30001").pop().unwrap();
        assert_eq!(sent.reply_to.as_option().map(|r| r.id.clone()), Some(first));
        assert!(sent.side_of.as_option().is_none());
        assert!(w.read_with(cx, |r, _| r.quote.is_none() && r.target.reply_to.is_none()).unwrap(), "the next one is a plain reply");
    }

    #[gpui::test]
    fn a_side_thread_reply_names_its_root_and_the_quote_can_be_dropped(cx: &mut TestAppContext) {
        let (w, board) = setup(cx);
        let first = board.borrow().posts("thr_30001")[0].id.clone();
        open(&w, cx, Target::side("thr_30001", &first));
        assert_eq!(w.read_with(cx, |r, _| r.placeholder()).unwrap(), "Comment on the post");
        type_text(&w, cx, "aside");
        press_send(&w, cx);
        let sent = board.borrow().posts("thr_30001").pop().unwrap();
        assert_eq!(sent.side_of.as_option().map(|r| r.id.clone()), Some(first.clone()));
        // dropping a quote keeps the words
        open(&w, cx, Target::answering("thr_30001", &first));
        type_text(&w, cx, "words");
        w.update(cx, |r, _, cx| r.drop_quote(cx)).unwrap();
        assert_eq!(text(&w, cx), "words");
        assert_eq!(w.read_with(cx, |r, _| r.placeholder()).unwrap(), "Reply to VEL-29 shell: window and sidebar");
    }

    #[gpui::test]
    fn at_completion_from_the_board(cx: &mut TestAppContext) {
        let (w, _) = setup(cx);
        open(&w, cx, Target::thread("thr_28818"));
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
        open(&w, cx, Target::thread("thr_28818"));
        type_text(&w, cx, "@spa");
        w.update(cx, |r, _, cx| r.pick(0, cx)).unwrap();
        assert_eq!(text(&w, cx), "@spacesheep ");
    }

    #[gpui::test]
    fn task_refs_complete_from_the_boards_tasks(cx: &mut TestAppContext) {
        let (w, _) = setup(cx);
        open(&w, cx, Target::thread("thr_28818"));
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
        open(&w, cx, Target::thread("thr_30001"));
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
        open(&w, cx, Target::thread("thr_30002"));
        assert!(w.read_with(cx, |r, _| r.files().is_empty()).unwrap());
        open(&w, cx, Target::thread("thr_30001"));
        let id = w.read_with(cx, |r, _| r.files()[0].id).unwrap();
        w.update(cx, |r, _, cx| r.remove_file(id, cx)).unwrap();
        assert_eq!(w.read_with(cx, |r, _| r.files().len()).unwrap(), 1);
        // a file alone can be sent
        assert!(w.read_with(cx, |r, cx| r.can_send(cx)).unwrap());
        press_send(&w, cx);
        let sent = board.borrow().posts("thr_30001").pop().unwrap();
        assert_eq!(post_text(&sent), "\u{1F4CE} pasted-image-2.png");
        assert!(w.read_with(cx, |r, _| r.files().is_empty()).unwrap());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[gpui::test]
    fn return_does_not_send_while_the_ime_is_composing(cx: &mut TestAppContext) {
        let (w, board) = setup(cx);
        open(&w, cx, Target::thread("thr_30001"));
        let before = board.borrow().posts("thr_30001").len();
        w.update(cx, |r, window, cx| {
            r.input.update(cx, |t, cx| t.replace_and_mark_text_in_range(None, "にほん", Some(3..3), window, cx));
        })
        .unwrap();
        assert!(w.read_with(cx, |r, cx| r.input.read(cx).is_composing()).unwrap());
        press_send(&w, cx); // Return picks the IME's candidate
        assert_eq!(board.borrow().posts("thr_30001").len(), before);
        w.update(cx, |r, window, cx| {
            r.input.update(cx, |t, cx| t.replace_text_in_range(None, "日本", window, cx));
        })
        .unwrap();
        assert_eq!(text(&w, cx), "日本", "the draft kept the committed text");
        press_send(&w, cx);
        assert_eq!(post_text(&board.borrow().posts("thr_30001").pop().unwrap()), "日本");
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
        open(&w, cx, Target::thread("thr_28818"));
        type_text(&w, cx, "hi @spa");
        let f = w.read_with(cx, |r, cx| r.fragment(cx)).unwrap();
        assert_eq!(f.root, NodeId(A_BOX));
        assert!(f.nodes.iter().all(|(id, _)| (110_000..120_000).contains(&id.0)), "inside the screen's range");
        let input = &f.nodes.iter().find(|(id, _)| id.0 == A_INPUT).unwrap().1;
        assert_eq!(input.role(), Role::MultilineTextInput);
        assert_eq!(input.value(), Some("hi @spa"));
        assert_eq!(input.label(), Some("Reply to Planning"));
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
}
