//! What every post view draws with: the board's answers for the thread, the accessibility rects, the text map a
//! selection can use, the state a click changes, and the one place events go.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use gpui::{App, Bounds, Pixels};
use next_board::{Linked, Post, PostActivity, SharedBoard};
use next_ui::Rects;

/// What a click or a key on a post asks of the screen around it. The app answers them (open a thread, send a
/// reaction…); `post_view` only draws.
#[derive(Clone, Debug, PartialEq)]
pub enum PostEvent {
    /// a link: a web address, or `pm:<kind>:<id>` for a task, member, thread… (see `md::link_refs`)
    Open(String),
    /// an emoji tapped under a post (adds yours, or takes it off)
    React { post: String, emoji: String },
    /// the "N replies" line
    OpenSide(String),
    /// an option of a decision or a question; from 1
    Answer { post: String, option: i32 },
    /// a permission card's Approve (true) or Not now
    Decide { post: String, approve: bool },
    /// the quote above a reply: go to the post it answers
    GoTo(String),
    /// a file tile: open it, at the version the post attached (none: its newest), as Swift's tile opens
    /// (Attachment.route's `.asset`)
    OpenFile { file: String, version: Option<String> },
    /// a post pressed from the accessibility tree (VoiceOver's press): it's picked, and the keys come to these posts, as
    /// a click on its panel brings them (a row tapped in ThreadView.swift focuses its posts)
    Pressed,
    /// dd-posts (VEL-83): a post right-clicked, where (window points): its menu (Swift's PostMenu)
    Menu { post: String, at: gpui::Point<gpui::Pixels> },
    /// dd-posts (VEL-101): the ⋯ on a hovered post's corner, where: its menu without Needs You (Swift's `full: false`)
    More { post: String, at: gpui::Point<gpui::Pixels> },
    /// dd-posts (VEL-101): a reaction right-clicked, where, and who put it there (their handles): each one's profile
    /// to open (ReactionsRow's menu)
    Reactors { post: String, at: gpui::Point<gpui::Pixels>, who: Vec<String> },
    /// dd-posts (VEL-101): a decision's Other…: your own words as its answer (DecisionCard.swift)
    Other { post: String },
    /// dd-files (VEL-102): a file tile right-clicked (or VoiceOver's Show Menu on it), where: its own menu, as Swift's
    /// attachment menu (MessageViews.swift:639); `page`: a page (an HTML artifact)
    FileMenu { post: String, file: String, version: Option<String>, page: bool, at: gpui::Point<gpui::Pixels> },
    /// dd-files (VEL-120): a file card's Retry, after the download its menu item waited for failed: that item again
    FileRetry { post: String, file: String },
    /// dd-files (VEL-102): a chart post's open-in-window button: its chart (`block`) in a window of its own (Swift's
    /// ChartWindow)
    OpenChart { post: String, block: String },
    /// VEL-181: an agent's form (secret_ask.rs): its card's Continue, or Change once it's filled in
    Form(crate::secret_ask::FormAsk),
    /// dd-chips (VEL-102): a secret's chip in a post (secret.rs): a click on it reveals it, its Copy copies the value
    /// shown, its eye hides it again
    Secret { post: String, name: String, act: SecretAct },
    /// dd-calls (VEL-109): the thread title bar's Call button (call_card.rs), and where its picker goes (window points,
    /// under the button): the app does what CallButton.tap does (pick who to bring in, join, or open the call)
    CallButton { at: gpui::Point<gpui::Pixels> },
    /// dd-calls (VEL-109): a call card's Join (JoinCall), and its Open or a "Shown in the call" line (the call's panel,
    /// where you're in it; else its card's post)
    JoinCall { call: String },
    OpenCall { call: String },
    /// MB-1056: a sign-in card's Ask for a new link: `text` replied in `post`'s thread, @mentioning the agent that asked
    AskNewLink { post: String, text: String },
    /// MB-1190: a command's card's Cancel or Try again (command_card.rs)
    Command { post: String, act: CommandAct },
    /// VEL-145: a run's Stop above the reply box (status.rs): StopRun on that run, in that thread
    StopRun { thread: String, run: String },
    /// VEL-145: a run row's terminal button (status.rs): that agent's session, in a terminal panel
    OpenSession { handle: String },
}

/// MB-1190: what a command's card's button asks: CancelCommand on it, or its form again for the same card.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CommandAct {
    Cancel,
    TryAgain { ext: String, form: String, label: Option<String>, machine: String },
}

/// dd-chips (VEL-102): what a press on a secret's chip asks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SecretAct {
    Reveal,
    Copy,
    Hide,
}

/// A run of words on screen, for text selection across blocks (vel29-risks' check 2): which post and block, the
/// plain words and where they ended up (window points). A selection hit-tests `ctx.text_regions()` and reads the
/// characters it covers from `text`; this crate doesn't select.
#[derive(Clone, Debug)]
pub struct TextRegion {
    pub post: String,
    pub block: usize,
    pub text: String,
    pub bounds: Bounds<Pixels>,
}

pub type TextMap = Rc<RefCell<Vec<TextRegion>>>;

/// where a post's events go: the app answers them (`ThreadView::on_event`)
pub type Emit = Rc<dyn Fn(PostEvent, &mut App)>;

/// What a click changes without asking the board: the tab in front, a list shown in full, a table's rows.
#[derive(Default)]
pub struct UiState {
    pub tabs: HashMap<String, String>,
    pub expanded: HashSet<String>,
    /// how much of each spawn card's line fits its width, as it last measured itself (blocks.rs `SpawnLine::fit`)
    pub spawn_fit: HashMap<String, u8>,
    /// MB-1153: each unfolded roster's page of 10, by its first post's id (roster.rs)
    pub roster_page: HashMap<String, usize>,
    /// VEL-232: the code blocks whose lines wrap in their box, by their id (Wrap pressed); the rest scroll sideways
    pub wrapped: HashSet<String>,
    /// VEL-232: each code box's sideways scroll, by its id: kept, so its offset lasts from frame to frame and its
    /// fades know whether there's more to either side
    pub scrolls: HashMap<String, gpui::ScrollHandle>,
}

/// What a file tile's accessibility node is, as it was last drawn (tiles.rs), so VoiceOver's press opens what's there.
#[derive(Clone, Debug, PartialEq)]
pub enum FileNode {
    /// "File: <name>": opens it at the version its post attached
    File { file: String, version: Option<String>, name: String },
    /// a grid's "+n": "<n> more files", shows them all (its `UiState.expanded` key)
    More { key: String, more: usize },
}

impl FileNode {
    /// What VoiceOver says of it (Swift's PostKeys: "File: <title>", "<n> more files").
    pub fn label(&self) -> String {
        match self {
            FileNode::File { name, .. } => format!("File: {name}"),
            FileNode::More { more, .. } => format!("{more} more files"),
        }
    }
}

pub struct PostCtx {
    pub board: SharedBoard,
    /// who you are, as posts say it (your own @mentions are marked)
    pub me: String,
    pub thread: String,
    /// the thread's linked members, files, tasks and posts: read at open, then again as its posts come (`relink`), so a
    /// face whose page landed after the open shows (VEL-226)
    pub(crate) linked: RefCell<Linked>,
    pub rects: Rects,
    pub text_map: TextMap,
    /// post node base id -> its index, for the posts drawn this frame (the accessibility tree reads it)
    pub seen: Rc<RefCell<HashMap<u64, usize>>>,
    pub state: RefCell<UiState>,
    /// the item h/l have ringed (ring.rs): its post's id and its own
    pub ring: RefCell<Option<(String, String)>>,
    /// each file tile's node (a post's base + OFF_FILE + its place among the post's files) and what it is
    pub file_nodes: RefCell<HashMap<u64, FileNode>>,
    /// dd-chips (VEL-102): each secret chip's node as it was drawn (secret.rs's `node`): its post and the secret's name
    pub chip_nodes: RefCell<HashMap<u64, (String, String)>>,
    /// VEL-232: each code block's Wrap node as it was drawn (its Copy's is the next): the block's id, its words and
    /// its post's first node (blocks.rs's `code_node`)
    pub code_nodes: RefCell<HashMap<u64, crate::blocks::CodeNode>>,
    /// dd-files (VEL-120): what the posts' file cards say for a while, by (post, file), as the app last set it
    /// (tiles.rs's `FileStates`), read as each post is drawn
    pub file_states: RefCell<HashMap<(String, String), crate::tiles::FileState>>,
    /// dd-files (VEL-120): the failed card whose Retry has the accessibility node this frame (the first drawn)
    pub retry_node: RefCell<Option<(String, String)>>,
    images: RefCell<HashMap<String, Option<Arc<gpui::Image>>>>,
    pub on_event: Emit,
    /// asks the list to measure post `index` again (its height changed: a tab, "Show all")
    pub refresh: Rc<dyn Fn(usize, &mut App)>,
    /// dd-posts (VEL-101, select.rs): the runs of words as last painted, the words selected, and how to draw again
    pub runs: RefCell<Vec<crate::select::Run>>,
    pub selection: RefCell<Option<crate::select::Selection>>,
    /// a table's picked cells, and each table's cells as last painted, by its key
    pub pick: RefCell<Option<crate::select::Pick>>,
    pub tables: RefCell<HashMap<String, crate::select::TableMap>>,
    pub redraw: Rc<dyn Fn(&mut App)>,
}

impl PostCtx {
    pub fn new(board: SharedBoard, thread: &str) -> PostCtx {
        let (me, linked) = {
            let b = board.borrow();
            (b.me(), b.linked(thread))
        };
        PostCtx {
            board,
            me,
            thread: thread.to_string(),
            linked: RefCell::new(linked),
            rects: Rects::default(),
            text_map: TextMap::default(),
            seen: Rc::default(),
            state: RefCell::default(),
            ring: RefCell::default(),
            file_nodes: RefCell::default(),
            chip_nodes: RefCell::default(),
            code_nodes: RefCell::default(),
            file_states: RefCell::default(),
            retry_node: RefCell::default(),
            images: RefCell::default(),
            on_event: Rc::new(|_, _| {}),
            refresh: Rc::new(|_, _| {}),
            runs: RefCell::default(),
            selection: RefCell::default(),
            pick: RefCell::default(),
            tables: RefCell::default(),
            redraw: Rc::new(|_| {}),
        }
    }

    /// the words on screen right now, with where they are
    pub fn text_regions(&self) -> Vec<TextRegion> {
        self.text_map.borrow().clone()
    }

    pub fn emit(&self, e: PostEvent, cx: &mut App) {
        (self.on_event)(e, cx)
    }

    /// An image the board has, ready to draw; None while it's still coming (asked again at the next draw).
    pub fn image(&self, file: &str) -> Option<Arc<gpui::Image>> {
        if let Some(Some(i)) = self.images.borrow().get(file) {
            return Some(i.clone());
        }
        let bytes = self.board.borrow().image(file)?;
        let format = image_format(&bytes)?;
        let image = Arc::new(gpui::Image::from_bytes(format, bytes));
        self.images.borrow_mut().insert(file.to_string(), Some(image.clone()));
        Some(image)
    }

    /// the thread's linked summaries, as last read
    pub fn linked(&self) -> std::cell::Ref<'_, Linked> {
        self.linked.borrow()
    }

    /// the linked summaries read again (`ThreadView::read`, as its posts come); the rest (pictures, selection, seen) stays
    pub fn relink(&self, linked: Linked) {
        *self.linked.borrow_mut() = linked;
    }

    pub fn member_handle(&self, id: &str, name: &str) -> String {
        self.linked().members.iter().find(|m| m.id == id).map(|m| m.handle.clone()).unwrap_or_else(|| name.to_string())
    }

    /// a member's name as a post's header says it ("James Briggs"), else `fallback` (MessageViews.swift's
    /// `author.name`)
    pub fn member_name(&self, id: &str, fallback: &str) -> String {
        self.linked().members.iter().find(|m| m.id == id && !m.name.is_empty()).map(|m| m.name.clone()).unwrap_or_else(|| fallback.to_string())
    }

    pub fn member_is_agent(&self, id: &str) -> bool {
        self.member_is(id, next_board::pb::member::Kind::KIND_AGENT)
    }

    pub fn member_is_robot(&self, id: &str) -> bool {
        self.member_is(id, next_board::pb::member::Kind::KIND_ROBOT)
    }

    fn member_is(&self, id: &str, kind: next_board::pb::member::Kind) -> bool {
        self.linked().members.iter().any(|m| m.id == id && m.kind.as_known() == Some(kind))
    }

    /// a file's name: the thread's linked summary of it, else the file as the board has it
    pub fn file_name(&self, id: &str) -> Option<String> {
        self.linked().files.iter().find(|f| f.id == id).map(|f| f.name.clone()).or_else(|| self.board.borrow().file(id).map(|f| f.name))
    }

    pub fn file_kind(&self, id: &str) -> Option<String> {
        self.linked().files.iter().find(|f| f.id == id).map(|f| f.kind.clone())
    }

    /// the task a ref names, with its title and state
    pub fn task(&self, name_or_id: &str) -> Option<next_board::pb::TaskSummary> {
        self.linked().tasks.iter().find(|t| t.id == name_or_id || t.r#ref == name_or_id).cloned()
    }
}

pub fn image_format(b: &[u8]) -> Option<gpui::ImageFormat> {
    use gpui::ImageFormat as F;
    if b.starts_with(b"\x89PNG") {
        Some(F::Png)
    } else if b.starts_with(&[0xFF, 0xD8]) {
        Some(F::Jpeg)
    } else if b.starts_with(b"GIF8") {
        Some(F::Gif)
    } else if b.len() > 12 && &b[..4] == b"RIFF" && &b[8..12] == b"WEBP" {
        Some(F::Webp)
    } else {
        None
    }
}

/// A post with everything drawn around it: what `post_view` takes.
pub struct PostItem {
    /// one an agent is still writing (Board::drafts): dimmed, with no menu, hover or node of its own
    pub draft: bool,
    pub post: Post,
    /// MB-1153: the first post of a run of spawns draws them all as one roster (roster.rs)
    pub roster: Option<crate::roster::Roster>,
    /// a later post of a run: its row is in the first post's roster, so it draws nothing
    pub in_roster: bool,
    pub activity: Option<PostActivity>,
    /// its place in the thread (the list row; the node ids come from it)
    pub index: usize,
    /// the name and face: false under a post by the same person a moment before
    pub show_header: bool,
    /// the post it answers, as "name: its first words"
    pub quote: Option<(String, String)>,
    /// in the channel, a reply shown there too: the thread it's in, by its first post, and that post's first words (empty
    /// when the board hasn't it): "Replied in a thread: …" (MB-827)
    pub thread_of: Option<(String, String)>,
    /// picked with the keyboard, the keys in the posts: its tasks' and links' chips show (at rest a post has none,
    /// MessageViews.swift:244)
    pub selected: bool,
    /// a jump landed on it and the keys haven't picked a post since: no chips yet
    pub landed: bool,
    /// you are here: the thread's place, picked with the keys or landed on by a jump, wherever the keys are now. Its
    /// bar is down its leading edge (post.rs's mark).
    pub marked: bool,
    /// the posts have the keys: the mark's bar in the accent, else the highlight (grey)
    pub keys: bool,
    /// a jump just landed on it, the keys in the posts: how strong its flash (the accent) is now, from 1 fading to
    /// nothing over `post::FLASH_FOR`. None after, with the keys elsewhere (its grey bar is enough), for anything else
    /// that marks a post, and with Reduce Motion on.
    pub flash: Option<f32>,
    /// its words are in the reply box to change: marked in the accent, wherever the keys are (dd-posts)
    pub editing: bool,
    /// the first post of its day: "Today", "Yesterday", "Monday 3 November" in a divider over it
    pub new_day: Option<String>,
    /// the first post you hadn't read when the thread opened: the thread's unread count then, for the "N new" line
    /// over it (ReadPlace.swift's NewPostsDivider)
    pub new_posts: Option<usize>,
    /// in a thread's view: no "N replies ›" line under it (it's that thread); on its root, how many replies
    /// follow, for the "N replies" rule under it (SideThread.swift:333)
    pub in_side: bool,
    pub side_replies: Option<usize>,
    pub ctx: Rc<PostCtx>,
}
