//! The post views of Pointman Next (VEL-29, wave 2): every block a post can hold as the Mac app draws it, and the
//! thread view that lists them.
//!
//!   - `post_view(&PostItem, cx)`: one post as a row (post.rs); its blocks are in blocks.rs, its words in text.rs
//!     (markdown with @mentions, task refs and links), the working rows under the last post in status.rs.
//!   - `view(board, cx)` / `ThreadView`: the thread in a GPUI `list`, oldest first, opening at the newest. A long
//!     post's words fold after a few lines, with Show more (fold.rs); two or more status lines fold into one pill
//!     (status.rs), opened and folded by a click or ⌥⌘S (`toggle_status`).
//!   - `PostCtx::text_regions()`: the hook for text selection across blocks (vel29-risks' check 2): every run of
//!     words on screen, with its post, block, plain text and bounds. This crate doesn't select.
//!   - `PostEvent`s: what a click asks (open a link, react, open the side thread, answer an ask…); the app
//!     answers them through `ThreadView::on_event`.
//!   - h and l on the selected post ring its items one at a time, ↩ opens the ringed one, Esc lets it go (ring.rs,
//!     `ring_step`, `ring_open`, `ring_off`).
//!   - an accessibility tree, node ids 100_000-109_999 (post.rs's `A_*`).
//! Sizes are rems; colours come from `next_theme::palette(cx)`; data comes only from `Board`.

pub mod blocks;
// dd-calls (VEL-109): the title bar's Call button, and a post's call card
pub mod call_card;
/// dd-files: a chart post and its open-in-window button
pub mod chart_post;
pub mod ctx;
pub mod decide_keys;
pub mod fmt;
pub mod fold;
pub mod grid;
pub mod hover;
pub mod md;
pub mod picture;
pub mod post;
/// VEL-145: who's in the thread now, as faces under its header's where-line (Presence.swift's PresenceRow)
pub mod presence;
pub mod ring;
pub mod roster;
// dd-chips (VEL-102): secrets' chips in a post's words
pub mod secret;
/// dd-files: an agent's ask for a secret, its card and Add it
pub mod secret_ask;
pub mod select;
// MB-1056: a post's sign-ins, the Checklist card
pub mod command_card;
pub mod sign_in_card;
pub mod status;
pub mod table;
pub mod text;
pub mod tiles;

use std::rc::Rc;

use gpui::{
    App, Context, Entity, FocusHandle, Focusable, IntoElement, ListAlignment, ListState, Render, Window, div, list,
    prelude::*, px,
};
use next_actions::Action;
use next_board::at_work::Presence;
use next_board::{Post, PostActivity, SharedBoard, Thread};
use next_theme::palette;
use next_theme::tokens::{TypeStyle, Typed, alpha, pt};
use next_ui::a11y::{self, Fragment, Screen};
use next_ui::accesskit::{self, Action as A11yAction, Node, NodeId, Role};
use next_ui::{Rects, arect, forget};

pub use ctx::{PostCtx, PostEvent, PostItem, TextRegion};
pub use post::post_view;

use blocks::{FILE_NODES, OFF_APPROVE, OFF_CHART, OFF_DECLINE, OFF_FILE, OFF_OPTION, OFF_REACT, OFF_SIDE};
use post::{A_FOLD0, A_OFF0, A_PILL, A_POST0, A_ROOT, A_STATUS0, FOLDS, PER_POST, fold_node};

/// A post by the same person within this many seconds of the one before it has no name or face of its own.
const GROUP_SECONDS: i64 = 5 * 60;

type Handler = Rc<std::cell::RefCell<Rc<dyn Fn(PostEvent, &mut App)>>>;

/// How near the oldest post held the list's top is when older ones are asked for (MB-1125)
const NEAR_TOP: usize = 20;

/// How long `select_post` waits for a post that isn't here yet (a side thread's reply while its posts load): a
/// link's wait for the board (UNLOADED_LINK in the app) is the same minute.
pub const WANTED_FOR: std::time::Duration = std::time::Duration::from_secs(60);

pub struct ThreadView {
    board: SharedBoard,
    thread: Option<Thread>,
    posts: std::sync::Arc<Vec<Post>>,
    activity: Vec<PostActivity>,
    /// posts being written there (Board::drafts), drawn as rows after the posts, dimmed: not posts, so nothing else here
    /// knows them (not the keys, the marks, the counts nor the tree)
    drafts: Vec<Post>,
    /// drafts whose posts just came, with those: one opened with Show more stays open (`carry_folds`)
    became: Vec<(String, String)>,
    /// what's at work in it, above the reply box: its status lines and its runs as one set (status.rs, VEL-145)
    status: status::Set,
    /// VEL-145: who's in it, as core last said (presence.rs); a face goes by itself at its `until`
    present: Vec<Presence>,
    /// VEL-145: a redraw when the next face's `until` passes, and when a run row's clock moves (`watch_at_work`)
    at_work_tick: Option<gpui::Task<()>>,
    ctx: Rc<PostCtx>,
    selected: Option<usize>,
    /// the post a jump landed on, and when (ThreadView.swift's `landed`): marked, without its chips, till the keys pick a
    /// post or it's scrolled out of sight (JumpToLatest.swift's LandedMark)
    landed: Option<(String, std::time::Instant)>,
    list: ListState,
    focus: FocusHandle,
    handler: Handler,
    hover: Entity<hover::RowHover>,
    /// a side thread's view: the post whose side thread it shows (Board::side_posts), else the thread's main stream
    in_thread: Option<String>,
    /// the thread's posts still coming (Board::posts_loading): none yet, or older pages (VEL-64)
    loading: bool,
    /// the header's where-line: its channel's name and how many files its posts hold (ThreadView.swift:612)
    files: usize,
    /// the first post you hadn't read as the thread opened, and the thread's unread count then: the "N new" line goes
    /// over it until another thread opens (ThreadView.swift's firstUnread and newCount)
    new_mark: Option<(String, usize)>,
    /// opened and not landed yet, its posts still coming: the thread's unread count as it opened, and whether you opened
    /// it (`opened_in_draw`)
    opening: Option<(i32, bool)>,
    /// a post to select once the board has it (`select_post`), and since when: a link to a side thread's reply opened
    /// before the side thread's posts came (VEL-95). Forgotten after `WANTED_FOR`.
    wanted: Option<(String, std::time::Instant)>,
    /// the posts have the keys (ThreadView.swift's postsFocused): the mark is the accent's, and the selected post draws
    /// its chips, only then. The app says for a thread's main stream (`set_keys_here_in_draw`); a side thread's view
    /// knows from its own focus (`render`).
    keys_here: bool,
    /// the post whose words are in the reply box to change (dd-posts, VEL-83): marked in the accent (`set_editing_in_draw`)
    editing: Option<String>,
    /// the post a jump just landed on, and when: it flashes (`post::flash_at`) while the keys are in the posts. A
    /// jump's only, not where a thread opens, and none with Reduce Motion on.
    flash: Option<(String, std::time::Instant)>,
    /// whether the Mac asks for less motion (Accessibility, Display, Reduce motion): read as a jump lands
    reduce_motion: fn() -> bool,
    /// whether it draws its own header: not in a panel, whose bar carries the title, the where-line, Archived and the
    /// loading word instead (VEL-75's panel headers, a: one bar)
    header: bool,
    /// which of its header's top corners are the panel's (left, right), so they're rounded as its are (VEL-202): both
    /// alone, the left one with a side thread beside it
    header_corners: (bool, bool),
    /// dd-chips (VEL-102): the posts with secrets, and how their chips were last drawn (secret.rs)
    chips: secret::Watch,
    /// dd-calls (VEL-109): the Call button's clock, once a second (call_card.rs)
    calls: call_card::Watch,
}

/// The Mac's Reduce Motion (Accessibility, Display): on, a jump lands without its flash.
pub fn reduce_motion() -> bool {
    #[cfg(target_os = "macos")]
    {
        objc2_app_kit::NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion()
    }
    #[cfg(not(target_os = "macos"))]
    {
        false
    }
}

/// ThreadArchive.swift:188's ArchivedMark: "Archived" in a capsule, after a thread's where-line, in its header and in a
/// panel's bar alike (VEL-75)
pub fn archived_mark(p: &next_theme::Palette) -> gpui::Div {
    div()
        .flex_none()
        .px(pt(7.))
        .py(pt(2.))
        .rounded_full()
        .bg(alpha(p.dim, 0.12))
        .typed(TypeStyle::Caption, p)
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .child("Archived")
}

/// The screen: a channel's posts (your first channel's, until the app says which; the
/// `POINTMAN_NEXT_THREAD` variable picks another for the demo).
pub fn view(board: SharedBoard, cx: &mut App) -> Entity<ThreadView> {
    let thread = std::env::var("POINTMAN_NEXT_THREAD").ok().unwrap_or_else(|| {
        let b = board.borrow();
        b.channels().first().map(|c| c.id.clone()).unwrap_or_default()
    });
    cx.new(|cx| ThreadView::new(board, &thread, cx))
}

/// Its own actions: ids are `<group>.<name>`.
pub fn actions() -> Vec<Action> {
    vec![Action::custom("posts.jump_to_latest", "Jump to the Newest Post", &[])]
}

impl ThreadView {
    pub fn new(board: SharedBoard, thread: &str, cx: &mut Context<Self>) -> ThreadView {
        let weak = cx.entity().downgrade();
        let list = ListState::new(0, ListAlignment::Bottom, px(600.));
        let mut ctx = PostCtx::new(board.clone(), thread);
        // a tab or "Show all" changes a post's height: measure that row again
        let (l2, w2) = (list.clone(), weak.clone());
        // a selection changed: drawn again (select.rs)
        let w5 = weak.clone();
        ctx.redraw = Rc::new(move |cx| {
            if let Some(v) = w5.upgrade() {
                v.update(cx, |_, cx| cx.notify());
            }
        });
        ctx.refresh = Rc::new(move |ix, cx| {
            l2.splice(ix..ix + 1, 1);
            if let Some(v) = w2.upgrade() {
                v.update(cx, |_, cx| cx.notify());
            }
        });
        let handler: Handler = Rc::new(std::cell::RefCell::new(Rc::new(|_, _| {})));
        let h2 = handler.clone();
        let (l3, w3) = (list.clone(), weak);
        ctx.on_event = Rc::new(move |e, cx| {
            if let PostEvent::GoTo(post) = &e {
                if let Some(v) = w3.upgrade() {
                    v.update(cx, |v, cx| {
                        if let Some(ix) = v.posts.iter().position(|p| p.id == *post) {
                            v.reveal_row(ix);
                            reveal(&l3, ix);
                            // a quote's post: landed on, as the Mac's onQuote goes there (ThreadView.swift:1038), with
                            // a jump's flash
                            v.selected = Some(ix);
                            v.landed = Some((post.clone(), std::time::Instant::now()));
                            v.flash_on(ix);
                            cx.notify();
                        }
                    });
                }
            }
            let f = h2.borrow().clone();
            f(e, cx)
        });
        // Show more and the status pill are kept while the app runs, for every view: one opened elsewhere draws here too
        cx.observe_global::<fold::OpenPosts>(|_, cx| cx.notify()).detach();
        cx.observe_global::<status::StatusPills>(|_, cx| cx.notify()).detach();
        // dd-files (VEL-120): what file cards say a while after their menus acted, for every view of their posts
        cx.observe_global::<tiles::FileStates>(|_, cx| cx.notify()).detach();
        let hover = cx.new(|_| hover::RowHover::default());
        let emit = ctx.on_event.clone();
        hover.update(cx, |h, _| h.set_emit(emit));
        let mut v = ThreadView {
            board,
            thread: None,
            posts: Default::default(),
            activity: vec![],
            drafts: vec![],
            became: vec![],
            status: Default::default(),
            present: vec![],
            at_work_tick: None,
            ctx: Rc::new(ctx),
            selected: None,
            landed: None,
            list,
            focus: cx.focus_handle(),
            handler,
            hover,
            in_thread: None,
            loading: false,
            files: 0,
            new_mark: None,
            opening: None,
            wanted: None,
            keys_here: true,
            editing: None,
            flash: None,
            reduce_motion,
            header: true,
            header_corners: (true, true),
            chips: Default::default(),
            calls: Default::default(),
        };
        v.load(thread);
        v
    }

    /// A post's side thread: the post first, then its replies (Board::side_posts).
    pub fn new_side(board: SharedBoard, thread: &str, root: &str, cx: &mut Context<Self>) -> ThreadView {
        let mut v = ThreadView::new(board, thread, cx);
        v.in_thread = Some(root.to_string());
        v.load(thread);
        v
    }

    /// the post whose side thread this view shows, if it's a side thread's
    pub fn in_thread(&self) -> Option<&str> {
        self.in_thread.as_deref()
    }

    /// the channel's name (a DM's people), once the board has it
    pub fn thread_title(&self) -> Option<String> {
        self.thread.as_ref().map(next_board::title)
    }

    /// its topic: what it's for, in a line
    pub fn topic(&self) -> Option<&str> {
        self.thread.as_ref().and_then(|t| t.topic.as_deref()).filter(|t| !t.is_empty())
    }

    /// the thread it's on
    pub fn thread_id(&self) -> &str {
        &self.ctx.thread
    }

    /// The view that highlights the row under the pointer: the window hosts it over the posts (see `hover`).
    pub fn hover_view(&self) -> Entity<hover::RowHover> {
        self.hover.clone()
    }

    /// where the list is, in window coordinates
    pub fn list_viewport(&self) -> gpui::Bounds<gpui::Pixels> {
        self.list.viewport_bounds()
    }

    /// dd-files (VEL-120): the file (a tile or a card) of row `ix` at a window position, as it was last drawn.
    fn hover_tile(&self, ix: usize, pos: gpui::Point<gpui::Pixels>) -> Option<hover::HoverTile> {
        let base = self.ctx.seen.borrow().iter().find(|(_, i)| **i == ix).map(|(b, _)| *b)?;
        let rects = self.ctx.rects.borrow();
        let nodes = self.ctx.file_nodes.borrow();
        (0..FILE_NODES).find_map(|n| {
            let id = base + OFF_FILE + n;
            let bounds = rects.get(&id).copied().filter(|b| b.contains(&pos))?;
            let ctx::FileNode::File { file, version, .. } = nodes.get(&id)? else { return None };
            let page = self.ctx.shown(file, version.as_deref()).kind == "page";
            Some(hover::HoverTile { bounds, file: file.clone(), version: version.clone(), page })
        })
    }

    /// dd-files (VEL-120): `.` (post.menu), as a right-click opens them: a ringed file's own menu, at its ⋯; else the
    /// selected post's menu, over it. False with no post selected.
    pub fn menu_key(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(ix) = self.selected.filter(|i| *i < self.posts.len()) else { return false };
        let post = self.posts[ix].id.clone();
        let event = match self.ringed().map(|i| i.opens) {
            Some(PostEvent::OpenFile { file, version }) => {
                let rects = self.ctx.rects.borrow();
                let at = rects
                    .get(&tiles::A_TILE_MORE)
                    .map(|b| b.bottom_left())
                    .or_else(|| rects.get(&ring::A_RING).map(|b| b.origin + gpui::point(gpui::px(24.), gpui::px(24.))))
                    .unwrap_or_default();
                let page = self.ctx.shown(&file, version.as_deref()).kind == "page";
                PostEvent::FileMenu { post, file, version, page, at }
            }
            _ => {
                let at = self.ctx.rects.borrow().get(&post::base_of(ix)).map(|b| b.origin + gpui::point(gpui::px(56.), gpui::px(24.))).unwrap_or_default();
                PostEvent::Menu { post, at }
            }
        };
        let on = self.ctx.on_event.clone();
        cx.defer(move |cx| on(event, cx));
        true
    }

    /// The row at a window position, if it is in the list.
    pub fn hover_row(&self, pos: gpui::Point<gpui::Pixels>) -> Option<hover::HoverRow> {
        if !self.list.viewport_bounds().contains(&pos) {
            return None;
        }
        let start = self.list.logical_scroll_top().item_ix;
        // VEL-73: following the newest (as a thread opens), the list's top reads as its end, so its rows are looked
        // for up from the newest; scrolled, down from the top
        let up = start >= self.posts.len();
        let rows: Box<dyn Iterator<Item = usize>> = if up { Box::new((0..self.posts.len()).rev()) } else { Box::new(start..self.posts.len()) };
        for ix in rows {
            let b = self.list.bounds_for_item(ix)?;
            if b.contains(&pos) {
                let time = self.item(ix).filter(|i| !i.show_header).map(|_| {
                    let at = self.posts[ix].created_at.as_option().map(|t| t.seconds).unwrap_or(0);
                    fmt::clock(at)
                });
                return Some(hover::HoverRow { ix, bounds: b, time, post: self.posts[ix].id.clone(), tile: self.hover_tile(ix, pos) });
            }
            // past the pointer: a row below it going down, above it going up
            if if up { b.bottom() <= pos.y } else { b.top() > pos.y } {
                break;
            }
        }
        None
    }

    /// Where `PostEvent`s go: the app opens links, sends reactions and answers asks.
    pub fn on_event(&mut self, f: impl Fn(PostEvent, &mut App) + 'static) {
        *self.handler.borrow_mut() = Rc::new(f);
    }

    /// shows another thread
    pub fn open(&mut self, thread: &str, cx: &mut Context<Self>) {
        self.open_in_draw(thread, cx);
        cx.notify();
    }

    /// `open`, from inside a frame's draw that draws this view afresh after it (the app's `Window::redraw_in_this_frame`):
    /// no notify, which made mid-draw would draw it once more in the next frame
    pub fn open_in_draw(&mut self, thread: &str, cx: &mut Context<Self>) {
        // dd-chips (VEL-102): leaving a thread hides its secrets' values (SecretChip's onDisappear)
        if thread != self.ctx.thread {
            self.hide_chips();
        }
        let s1 = gpui::frame_stats::span("open: fresh_ctx");
        self.ctx = Rc::new(self.fresh_ctx(thread));
        drop(s1);
        self.new_mark = None;
        self.load(thread);
        self.status_changed(cx);
    }

    /// the thread's status lines as loaded: an open pill whose lines changed folds
    fn status_changed(&self, cx: &mut Context<Self>) {
        status::status_changed(cx, &self.ctx.thread, &self.status);
    }

    /// ⌥⌘S (thread.status): opens the status lines' pill, or folds it again. Err with what to say when there's nothing
    /// to fold (one line, already in full, or none).
    pub fn toggle_status(&mut self, cx: &mut Context<Self>) -> Result<(), &'static str> {
        if status::toggle_pill(cx, &self.ctx.thread, &self.status) {
            Ok(())
        } else {
            Err(status::nothing_to_fold(&self.status))
        }
    }

    fn fresh_ctx(&self, thread: &str) -> PostCtx {
        let mut c = PostCtx::new(self.board.clone(), thread);
        c.on_event = self.ctx.on_event.clone();
        c.refresh = self.ctx.refresh.clone();
        c
    }

    /// The thread's posts read afresh, the list starting at its newest (a thread opened).
    fn load(&mut self, thread: &str) {
        self.read(thread);
        self.list.reset(self.rows());
        self.selected = None;
        self.landed = None;
        self.opening = None;
        self.wanted = None;
        self.flash = None;
    }

    /// The thread's posts read again, keeping your place (VEL-64): following the newest, the list goes on following it;
    /// scrolled up, the post at the top stays where it was, whatever came in below or above it, and the selected post
    /// stays selected. When nothing in this thread changed (most of the board's changes are elsewhere's), the list
    /// isn't touched at all. Every reload once put the list back at its newest, pulling you down as you scrolled up.
    fn reread(&mut self, thread: &str) {
        let (before, before_activity) = (self.posts.clone(), std::mem::take(&mut self.activity));
        let before_drafts = self.drafts.clone();
        let selected = self.selected.and_then(|i| self.posts.get(i)).map(|p| p.id.clone());
        let place = self.place();
        self.read(thread);
        // the same posts, or (a side thread's, read afresh every time) equal ones: nothing to lay out again
        if (std::sync::Arc::ptr_eq(&before, &self.posts) || before == self.posts) && before_activity == self.activity {
            // only what's being written moved: its rows alone are measured again
            if before_drafts != self.drafts {
                let n = self.posts.len();
                self.list.splice(n..n + before_drafts.len(), self.drafts.len());
            }
            return;
        }
        self.list.reset(self.rows());
        if let Some((post, offset_in_item)) = place {
            if let Some(item_ix) = self.posts.iter().position(|p| p.id == post) {
                self.list.scroll_to(gpui::ListOffset { item_ix, offset_in_item });
            }
        }
        self.selected = selected.and_then(|s| self.posts.iter().position(|p| p.id == s));
        // a link's post asked for before it came: selected now it's in, unless it's waited too long (a reply that
        // never comes isn't picked out of the blue later)
        if self.wanted.as_ref().is_some_and(|(_, since)| since.elapsed() > WANTED_FOR) {
            self.wanted = None;
        }
        if let Some(ix) = self.wanted.as_ref().and_then(|(w, _)| self.posts.iter().position(|p| p.id == *w)) {
            self.wanted = None;
            self.selected = Some(ix);
            self.reveal_row(ix);
            reveal(&self.list, ix);
        }
        // opened before its posts came: it lands now they're in
        if let Some((unread, asked)) = self.opening {
            self.opened_in_draw(unread, asked);
        }
    }

    /// The list's rows: its posts, then those being written.
    fn rows(&self) -> usize {
        self.posts.len() + self.drafts.len()
    }

    /// Row `ix`'s post, and whether it's one being written.
    fn row(&self, ix: usize) -> Option<(&Post, bool)> {
        self.posts.get(ix).map(|p| (p, false)).or_else(|| Some((self.drafts.get(ix.checked_sub(self.posts.len())?)?, true)))
    }

    /// Where the list is: None while it follows the newest (its end), else the post at its top and how far into it.
    fn place(&self) -> Option<(String, gpui::Pixels)> {
        let top = self.list.logical_scroll_top();
        if top.item_ix >= self.list.item_count() {
            return None;
        }
        self.posts.get(top.item_ix).map(|p| (p.id.clone(), top.offset_in_item))
    }

    /// The thread's posts, activity and status lines, as the board holds them now (the list untouched).
    fn read(&mut self, thread: &str) {
        let _s = gpui::frame_stats::span("ThreadView::load (board.posts etc.)");
        let b = self.board.borrow();
        self.thread = b.channel(thread);
        // read before the posts: one that becomes a post meanwhile is in both, and dropped below
        let mut drafts = b.drafts(thread, self.in_thread.as_deref());
        let s1 = gpui::frame_stats::span("load: board.posts");
        self.posts = match &self.in_thread {
            Some(root) => std::sync::Arc::new(b.side_posts(thread, root)),
            None => b.posts_shared(thread),
        };
        // with no posts yet there's nothing to put one after
        drafts.retain(|d| match &d.became {
            Some(id) if self.posts.iter().rev().any(|p| p.id == *id) => {
                self.became.push((d.post.id.clone(), id.clone()));
                false
            }
            _ => !self.posts.is_empty(),
        });
        self.drafts = drafts.into_iter().map(|d| d.post).collect();
        drop(s1);
        let s1 = gpui::frame_stats::span("load: activity + status");
        self.activity = b.activity(thread);
        self.files = self.posts.iter().flat_map(|p| &p.blocks).map(|b| match &b.family {
            Some(next_board::pb::__buffa::oneof::block::Family::Files(f)) => f.files.len(),
            _ => 0,
        }).sum();
        // who's at work and who's here are the thread's, around its main stream: not a side thread's (VEL-145: its
        // runs beside its lines, and its faces)
        (self.status, self.present) = if self.in_thread.is_some() {
            Default::default()
        } else {
            (status::Set::new(b.status(thread), b.thread_runs(thread)), b.present(thread))
        };
        self.loading = self.in_thread.is_none() && b.posts_loading(thread);
        drop(s1);
        // VEL-226: its members as they are now, not as they were at the open: a live board's first page (and the
        // workspace's members) land about a second after it, and a face read then had no picture to show
        let _s = gpui::frame_stats::span("load: linked");
        self.ctx.relink(b.linked(thread));
    }

    /// What the thread says while its posts are coming: "Loading posts…" with none here yet, else None (VEL-64).
    pub fn loading_line(&self) -> Option<&'static str> {
        (self.loading && self.posts.is_empty()).then_some("Loading posts…")
    }

    /// The header's where-line: the channel's topic when it has one, then "Channel 2255 · 13 posts · 2 files" (a DM says
    /// "Direct message 2255"), with "loading older…" while older pages are still coming (VEL-64).
    pub fn where_line(&self) -> String {
        self.pieces(true).join(" · ")
    }

    /// The where-line's pieces without "loading older…": a panel's bar keeps its loading word apart, so it stays when
    /// the pieces don't all fit (VEL-75)
    pub fn where_pieces(&self) -> Vec<String> {
        self.pieces(false)
    }

    fn pieces(&self, loading: bool) -> Vec<String> {
        // What we build next · Channel 2255 · 13 posts · 2 files
        let posts = self.posts.len();
        let mut where_: Vec<String> = self.topic().into_iter().map(str::to_string).collect();
        let what = if self.thread.as_ref().is_some_and(next_board::is_dm) { "Direct message" } else { "Channel" };
        where_.push(format!("{what} {}", self.ctx.thread.trim_start_matches("ch_")));
        where_.push(format!("{posts} post{}", if posts == 1 { "" } else { "s" }));
        // older pages still coming (VEL-64)
        if loading && self.loading && !self.posts.is_empty() {
            where_.push("loading older…".into());
        }
        if self.files > 0 {
            where_.push(format!("{} file{}", self.files, if self.files == 1 { "" } else { "s" }));
        }
        where_.into_iter().filter(|w| !w.is_empty()).collect()
    }

    /// What a panel's bar says while the thread's posts are coming (VEL-64, VEL-75): "loading posts…" with none here
    /// yet, "loading older…" while older pages come
    pub fn loading_word(&self) -> Option<&'static str> {
        self.loading.then_some(if self.posts.is_empty() { "loading posts…" } else { "loading older…" })
    }

    /// dd-posts (VEL-101): the words selected in these posts by drag (select.rs), as ⌘C copies them; None: none.
    pub fn selected_text(&self) -> Option<String> {
        // a table's picked cells, as tab-separated rows
        if let Some(p) = self.ctx.pick.borrow().clone().filter(|p| p.moved)
            && let Some(t) = self.ctx.tables.borrow().get(&p.table)
        {
            return Some(select::tsv(&t.words, &p));
        }
        let sel = self.ctx.selection.borrow().clone()?;
        let runs: Vec<(usize, String)> = self.ctx.runs.borrow().iter().filter(|r| r.post == sel.post).map(|r| (r.region, r.text.clone())).collect();
        Some(select::text(&sel, &runs)).filter(|t| !t.is_empty())
    }

    /// dd-posts (VEL-101), z: a post's long changed files all opened, or (all open already) folded again, its row
    /// measured again. False: it has none.
    pub fn toggle_files(&mut self, post: &str, cx: &mut Context<Self>) -> bool {
        let Some(ix) = self.posts.iter().position(|p| p.id == post) else { return false };
        let files = blocks::long_files(&self.posts[ix]);
        if files.is_empty() {
            return false;
        }
        {
            let mut s = self.ctx.state.borrow_mut();
            let open = files.iter().any(|f| !s.expanded.contains(f));
            for f in files {
                if open {
                    s.expanded.insert(f);
                } else {
                    s.expanded.remove(&f);
                }
            }
        }
        self.list.splice(ix..ix + 1, 1);
        cx.notify();
        true
    }

    /// whether the thread is archived (ThreadArchive.swift:188's ArchivedMark shows)
    pub fn archived(&self) -> bool {
        self.thread.as_ref().is_some_and(|t| t.archived_at.as_option().is_some())
    }

    /// Whether it draws its own header (VEL-75): off in a panel, whose bar says it all. From inside the panels' draw,
    /// which draws this view afresh after it.
    pub fn set_header_in_draw(&mut self, on: bool) {
        self.header = on;
    }

    pub fn header(&self) -> bool {
        self.header
    }

    /// Which of the header's top corners are rounded with the panel's (left, right).
    pub fn set_header_corners(&mut self, left: bool, right: bool) {
        self.header_corners = (left, right);
    }

    /// asks the board again
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        self.ctx.ring.borrow_mut().take();
        self.board.borrow_mut().refresh();
        let id = self.ctx.thread.clone();
        self.reread(&id);
        self.carry_folds(cx);
        self.status_changed(cx);
        cx.notify();
    }

    /// shows the open thread again from what the board holds now, keeping the selection (the app has refreshed the
    /// board already)
    pub fn reload_quiet(&mut self, cx: &mut Context<Self>) {
        self.reload_in_draw(cx);
        cx.notify();
    }

    /// `reload_quiet` from inside a draw that draws this view afresh after it (see `open_in_draw`)
    pub fn reload_in_draw(&mut self, cx: &mut Context<Self>) {
        let id = self.ctx.thread.clone();
        self.reread(&id);
        self.carry_folds(cx);
        self.status_changed(cx);
    }

    /// A post that was open with Show more while it was being written is open now it's posted.
    fn carry_folds(&mut self, cx: &mut Context<Self>) {
        for (draft, post) in std::mem::take(&mut self.became) {
            if fold::is_open(cx, &draft) && !fold::is_open(cx, &post) {
                fold::toggle(cx, &draft);
                fold::toggle(cx, &post);
            }
        }
    }

    pub fn select(&mut self, ix: Option<usize>, cx: &mut Context<Self>) {
        // picked with the keys: no longer a jump's post (its chips show; ThreadView.swift:272), and an open still waiting
        // for its posts lands nowhere
        self.landed = None;
        self.opening = None;
        self.wanted = None;
        self.flash = None;
        let was = self.selected;
        self.selected = ix.filter(|i| *i < self.posts.len());
        // the ring is the selected post's
        if self.selected != was {
            self.ctx.ring.borrow_mut().take();
        }
        if let Some(i) = self.selected {
            self.reveal_row(i);
            reveal(&self.list, i);
            // a post the keys moved to lands bright, as a jump's does (MB-1242)
            if self.selected != was {
                self.flash_on(i);
            }
        }
        cx.notify();
    }

    /// The post with this id selected: now when it's here, else once the board has it (a link to a side thread's reply,
    /// opened before the side thread's posts came: VEL-95). Picking a post with the keys meanwhile forgets it.
    pub fn select_post(&mut self, id: &str, cx: &mut Context<Self>) {
        let ix = self.posts.iter().position(|p| p.id == id);
        self.select(ix, cx);
        if ix.is_none() {
            self.wanted = Some((id.to_string(), std::time::Instant::now()));
        }
    }

    /// MB-1125: a live board holds a thread's newest posts, not all of it: older ones are asked for when the list's top
    /// is near the oldest held (following the newest, its top reads as its end: VEL-73).
    fn want_older(&self) {
        let top = self.list.logical_scroll_top().item_ix;
        if self.in_thread.is_none() && top < NEAR_TOP && top < self.list.item_count() {
            self.board.borrow().older(self.thread_id(), None);
        }
    }

    /// the post `select_post` is waiting for, if it is
    pub fn wanted(&self) -> Option<&str> {
        self.wanted.as_ref().map(|(w, _)| w.as_str())
    }

    /// the selected post's index, if one is
    pub fn selected(&self) -> Option<usize> {
        self.selected
    }

    /// Whether the posts have the keys (ThreadView.swift's postsFocused), from inside a draw that draws this view afresh
    /// when it changed (see `open_in_draw`): the selected post keeps its place and its mark, but the mark is the accent's
    /// and its chips show only while they're here, the highlight's (grey) while they're elsewhere (VEL-75's c). True
    /// when it changed.
    pub fn set_keys_here_in_draw(&mut self, on: bool) -> bool {
        // the keys gone, the item h/l ringed goes with them (ThreadView.swift:292)
        if !on {
            self.ctx.ring.borrow_mut().take();
        }
        std::mem::replace(&mut self.keys_here, on) != on
    }

    /// The post being edited in the reply box (Edit…, E), from inside a draw, as `set_keys_here_in_draw`: marked, its bar
    /// the accent's wherever the keys are, so "Editing your post" says which (loupe, 48484). True when it changed.
    pub fn set_editing_in_draw(&mut self, post: Option<String>) -> bool {
        std::mem::replace(&mut self.editing, post.clone()) != post
    }

    /// whether the posts have the keys, as last told (`set_keys_here_in_draw`): the mark's accent, else its grey
    pub fn keys_here(&self) -> bool {
        self.keys_here
    }

    /// the post a jump landed on, while it's marked so
    pub fn landed(&self) -> Option<&str> {
        self.landed.as_ref().map(|(id, _)| id.as_str())
    }

    /// What the tree says of post `ix` after its words: that it's pinned (PostPins.swift's PinMark), and, while the keys
    /// are elsewhere, that it's the marked post (its grey bar): "You are here". With the keys in the posts it's Selected
    /// in the tree instead, as its bar is the accent's. None: neither.
    fn tree_description(&self, ix: usize) -> Option<String> {
        let post = self.posts.get(ix)?;
        let pin = self.ctx.board.borrow().pinned(&post.id).map(post::pin_words);
        let marked = self.selected == Some(ix) || self.landed().is_some_and(|id| id == post.id);
        let here = (marked && !self.keys_here).then_some(post::HERE_WORDS);
        let place = match self.thread_of(post) {
            Some((_, words)) => Some(post::thread_words(&words)),
            None => (self.in_thread.is_some() && post.also_in_channel).then(|| post::ALSO.to_string()),
        };
        let said: Vec<String> = [pin.map(str::to_string), place, here.map(str::to_string)].into_iter().flatten().collect();
        (!said.is_empty()).then(|| said.join(". "))
    }

    /// A jump landed on post `ix`: it flashes, unless the Mac asks for less motion.
    fn flash_on(&mut self, ix: usize) {
        self.flash = (!(self.reduce_motion)()).then(|| (self.posts[ix].id.clone(), std::time::Instant::now()));
    }

    /// the post flashing now, if one is (a jump's, for `post::FLASH_FOR`)
    pub fn flashing(&self) -> Option<&str> {
        self.flash.as_ref().filter(|(_, at)| post::flash_at(at.elapsed()).is_some()).map(|(id, _)| id.as_str())
    }

    /// The landed post scrolled out of sight a second or more after it landed: its mark goes (ThreadView.swift:184).
    /// Read from the last frame's rows, before this frame forgets them.
    fn unland_when_out_of_sight(&mut self) {
        let Some((id, at)) = &self.landed else { return };
        if at.elapsed() < std::time::Duration::from_secs(1) {
            return;
        }
        let in_sight = self.posts.iter().position(|p| p.id == *id).is_some_and(|ix| {
            let base = post::base_of(ix);
            let rects = self.ctx.rects.borrow();
            self.ctx.seen.borrow().get(&base) == Some(&ix)
                && matches!((rects.get(&base), rects.get(&A_ROOT)), (Some(r), Some(root)) if r.intersects(root))
        });
        if !in_sight {
            self.landed = None;
        }
    }

    /// scrolls the posts by `dy` pixels, as a wheel event does (positive: towards older posts)
    pub fn scroll_by(&mut self, dy: gpui::Pixels, cx: &mut Context<Self>) {
        self.list.scroll_by(dy);
        cx.notify();
    }

    /// A jump's post (a link to it): selected, at the top of the posts (the list fills from the bottom when it's one of
    /// the newest), and landed on: marked, with a flash, its chips not till the keys pick a post (`landed`). Put there exactly,
    /// whatever rows between have been drawn: `scroll_to_reveal_item` counts a row not drawn yet as no height, so going
    /// far down a long thread it stops short.
    pub fn land(&mut self, ix: usize, cx: &mut Context<Self>) {
        self.land_in_draw(ix);
        cx.notify();
    }

    /// `land` from inside a draw that draws this view afresh after it (see `open_in_draw`)
    pub fn land_in_draw(&mut self, ix: usize) {
        if ix < self.posts.len() {
            self.opening = None; // a jump marks its own post (ThreadView.swift:1078)
            self.selected = Some(ix);
            self.landed = Some((self.posts[ix].id.clone(), std::time::Instant::now()));
            self.flash_on(ix);
            // a link to an agent's spawn lands on its row, its roster unfolded to that page
            self.reveal_row(ix);
            self.list.scroll_to(gpui::ListOffset { item_ix: ix, offset_in_item: px(0.) });
        }
    }

    /// The thread's unread count as it opened, before opening marked it read (the app has it): the "N new" line goes
    /// over the first post you hadn't read, and the thread opens there, as the Mac's does (ThreadView.swift:46). 0, or a
    /// count the posts don't hold, puts no line. Call it after `open_in_draw`, from inside the same draw.
    pub fn mark_new_in_draw(&mut self, unread: i32) {
        let at = self.first_unread(unread);
        self.new_mark = at.map(|ix| (self.posts[ix].id.clone(), unread as usize));
        if let Some(ix) = at {
            self.list.scroll_to(gpui::ListOffset { item_ix: ix, offset_in_item: px(0.) });
        }
    }

    /// The first of the `unread` newest posts that aren't yours, if the posts held go back that far.
    fn first_unread(&self, unread: i32) -> Option<usize> {
        let me = &self.ctx.me;
        let mine = |p: &Post| p.author.as_option().is_some_and(|a| a.name == *me || self.ctx.member_handle(&a.id, &a.name) == *me);
        first_unread(&self.posts, unread.max(0) as usize, mine)
    }

    /// A thread opened (the app has its unread count as it opened, before opening marked it read): the "N new" line
    /// (`mark_new_in_draw`), and where it opened marked as a jump's post is (ThreadView.swift:1069's markOpening,
    /// JumpToLatest.swift's OpenMark): the first post you hadn't read, else, opened by you (`asked`: its row in the
    /// list, a search hit, a link), the newest. It has placed itself there already (the first unread's scroll, the
    /// list's end), so only the mark comes, and that post is the keys' pick, as a jump's is. Posts still coming: once
    /// they're in. Call it after `open_in_draw`, from inside the same draw.
    pub fn opened_in_draw(&mut self, unread: i32, asked: bool) {
        // MB-1125: or its first unread further up than the posts held: read back to it first, a page at a time
        let further_up = || unread > 0 && self.in_thread.is_none() && self.first_unread(unread).is_none() && self.board.borrow().older(self.thread_id(), None);
        if self.posts.is_empty() || further_up() {
            self.opening = Some((unread, asked));
            return;
        }
        self.opening = None;
        // opened again with nothing new (the kept panels coming back on the thread the window first drew, its row
        // clicked again): its line stays as the first open put it (ThreadView.swift sets firstUnread once), and only an
        // open by you lands again, on the newest (its reopened)
        let first = if unread > 0 {
            self.mark_new_in_draw(unread);
            self.new_mark.as_ref().and_then(|(id, _)| self.posts.iter().position(|p| p.id == *id))
        } else {
            None
        };
        let ix = first.or_else(|| asked.then(|| self.posts.len() - 1));
        if let Some(ix) = ix {
            self.selected = Some(ix);
            self.landed = Some((self.posts[ix].id.clone(), std::time::Instant::now()));
        }
    }

    /// the post the "N new" line is over, and its N
    pub fn new_line(&self) -> Option<(&str, usize)> {
        self.new_mark.as_ref().map(|(id, n)| (id.as_str(), *n))
    }

    /// To the newest post: the list's end, exactly (as `land`)
    pub fn jump_to_latest(&mut self, cx: &mut Context<Self>) {
        self.list.scroll_to(gpui::ListOffset { item_ix: self.rows(), offset_in_item: px(0.) });
        cx.notify();
    }

    pub fn posts(&self) -> &[Post] {
        &self.posts
    }

    /// EXT-231: folds a pager (a spawn roster's, or a List block's with `limit` and `page`) or turns it to `page` (from 0),
    /// as its buttons do. `key` is the roster's first post's id, or the List block's "<post>-b<n>". For tests and the
    /// demo's stills.
    pub fn turn_pager(&mut self, key: &str, page: Option<usize>, cx: &mut Context<Self>) {
        {
            let mut s = self.ctx.state.borrow_mut();
            match page {
                Some(n) => {
                    s.expanded.insert(roster::open_key(key));
                    s.roster_page.insert(key.to_string(), n);
                }
                None => {
                    s.expanded.remove(&roster::open_key(key));
                }
            }
        }
        if let Some(ix) = self.posts.iter().position(|p| key == p.id || key.starts_with(&format!("{}-b", p.id))) {
            self.list.splice(ix..ix + 1, 1);
        }
        cx.notify();
    }

    // ---- h and l: the selected post's items (ring.rs)

    /// The selected post's items, as h/l ring them: its face where its row draws one.
    pub fn ring_items(&self) -> Vec<ring::Item> {
        let Some(item) = self.selected.and_then(|ix| self.item(ix)) else { return vec![] };
        ring::items(&item.post, item.show_header, &self.ctx)
    }

    /// The item h/l have ringed on the selected post, if one is.
    pub fn ringed(&self) -> Option<ring::Item> {
        let (post, id) = self.ctx.ring.borrow().clone()?;
        let selected = self.selected.and_then(|i| self.posts.get(i))?;
        if selected.id != post {
            return None;
        }
        self.ring_items().into_iter().find(|i| i.id == id)
    }

    /// l (+1) and h (-1): rings the selected post's next item, or the one before, round from its last to its first and
    /// back; from none, its first (l) or its last (h). Ok with what's said of it ("Task PFE-12, In progress: Ship the
    /// relay, 2 of 5"), Err with what to say when it has none.
    pub fn ring_step(&mut self, by: i32, cx: &mut Context<Self>) -> Result<String, &'static str> {
        let Some(ix) = self.selected.filter(|i| *i < self.posts.len()) else { return Err("No post is selected") };
        self.landed = None; // the keys are on it now: its chips to ring, and no more flash
        self.flash = None;
        let all = self.ring_items();
        let from = self.ringed().map(|i| i.id);
        let Some(item) = ring::step(&all, from.as_deref(), by).cloned() else { return Err("That post has nothing to open") };
        let post = self.posts[ix].id.clone();
        // a link in a long post's folded words: its words shown more, so the ring is on screen
        if item.kind == ring::Kind::Words && fold::is_long(&self.posts[ix]) && !fold::is_open(cx, &post) {
            fold::toggle(cx, &post);
            self.list.splice(ix..ix + 1, 1);
        }
        *self.ctx.ring.borrow_mut() = Some((post, item.id.clone()));
        reveal(&self.list, ix);
        cx.notify();
        Ok(ring::said(&item, &all))
    }

    /// ↩ with an item ringed: what a click on it asks goes to the app (`on_event`), and the ring goes. False: none is.
    pub fn ring_open(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(item) = self.ringed() else { return false };
        self.ring_off(cx);
        // a grid's "+n": all its files, here, as a click on it shows them (tiles.rs)
        if let ring::Kind::More(key) = &item.kind {
            self.ctx.state.borrow_mut().expanded.insert(key.clone());
            if let Some(ix) = self.selected.filter(|i| *i < self.posts.len()) {
                self.list.splice(ix..ix + 1, 1);
            }
            cx.notify();
            return true;
        }
        let on = self.ctx.on_event.clone();
        cx.defer(move |cx| on(item.opens, cx));
        true
    }

    /// VEL-181: ↩ on the selected post with nothing ringed: its open form, as its card's Continue. False: none to fill
    /// in there.
    pub fn open_form(&mut self, cx: &mut Context<Self>) -> bool {
        let form = self.selected.and_then(|i| self.posts.get(i)).and_then(|p| secret_ask::of(p, &self.ctx));
        let Some(form) = form.filter(|f| !f.change) else { return false };
        let on = self.ctx.on_event.clone();
        cx.defer(move |cx| on(PostEvent::Form(form), cx));
        true
    }

    /// Esc with an item ringed: back to the post. False: none was.
    pub fn ring_off(&mut self, cx: &mut Context<Self>) -> bool {
        let was = self.ctx.ring.borrow_mut().take().is_some();
        if was {
            cx.notify();
        }
        was
    }

    pub fn ctx(&self) -> &Rc<PostCtx> {
        &self.ctx
    }

    /// A reply shown in the channel too: its thread's first post, and that post's words in one line.
    fn thread_of(&self, post: &Post) -> Option<(String, String)> {
        if self.in_thread.is_some() {
            return None;
        }
        let root = post.in_thread.as_option().map(|r| r.id.clone()).filter(|r| !r.is_empty())?;
        let words = match self.posts.iter().find(|p| p.id == root) {
            Some(p) => quote_preview(&words_of(p)),
            None => self.ctx.linked().posts.iter().find(|p| p.id == root).map(|p| p.preview.split_whitespace().collect::<Vec<_>>().join(" ")).unwrap_or_default(),
        };
        Some((root, words))
    }

    /// Post `ix` with everything drawn around it, as its row draws it now: its mark and its colour, its chips, its flash
    pub fn item(&self, ix: usize) -> Option<PostItem> {
        let (post, draft) = self.row(ix).map(|(p, d)| (p.clone(), d))?;
        let author = |p: &Post| p.author.as_option().map(|a| a.id.clone());
        let at = |p: &Post| p.created_at.as_option().map(|t| t.seconds).unwrap_or(0);
        let same_before = ix > 0 && {
            let before = self.row(ix - 1)?.0;
            author(before) == author(&post)
                && at(&post) - at(before) < GROUP_SECONDS
                && before.reply_to.as_option().map(|r| &r.id) == post.reply_to.as_option().map(|r| &r.id)
        };
        let quote = post.reply_to.as_option().and_then(|r| {
            // the Mac's quote (V1Models.swift:79, Replies.swift:45): its poster's name, and the post's preview as the
            // server makes it; one this page doesn't have is in the thread's linked posts with its preview
            let (author, words) = match self.posts.iter().find(|p| p.id == r.id) {
                Some(q) => (q.author.as_option().cloned(), quote_preview(&words_of(q))),
                None => {
                    let linked = self.ctx.linked();
                    let q = linked.posts.iter().find(|p| p.id == r.id)?;
                    (q.author.as_option().cloned(), q.preview.split_whitespace().collect::<Vec<_>>().join(" "))
                }
            };
            let who = author.map(|a| self.ctx.member_name(&a.id, &self.ctx.member_handle(&a.id, &a.name))).unwrap_or_else(|| "Someone".into());
            Some((who, if words.is_empty() { "Deleted post".into() } else { words }))
        });
        let thread_of = self.thread_of(&post);
        let activity = self.activity.iter().find(|a| a.post.as_option().is_some_and(|p| p.id == post.id)).cloned();
        // you are here: the selected post (or a jump's) is marked wherever the keys are, its bar the accent's while they're
        // in the posts and grey while they're elsewhere (VEL-75's c); a jump's post flashes the accent as it lands, but
        // only with the keys here, so blue only ever means them
        let landed = self.landed.as_ref().is_some_and(|(id, _)| *id == post.id);
        let editing = self.editing.as_deref() == Some(post.id.as_str());
        let marked = self.selected == Some(ix) || landed || editing;
        let flash = self
            .flash
            .as_ref()
            .filter(|(id, _)| marked && self.keys_here && *id == post.id)
            .and_then(|(_, at)| post::flash_at(at.elapsed()));
        // its chips only while the keys picked it and are in the posts (ThreadView.swift:168's postsFocused): not a
        // jump's post till the keys move on from it
        let selected = self.selected == Some(ix) && !landed && self.keys_here;
        // a day's first post has the day over it (ThreadView.swift:1416), and its name and face
        let new_day = (ix == 0 || fmt::date_of(at(self.row(ix - 1)?.0)) != fmt::date_of(at(&post))).then(|| fmt::day(at(&post), fmt::now()));
        // a spawn's post is its card alone, and the post after one has its name and face (PostEntry.swift:48)
        let spawn = |p: &Post| p.blocks.iter().any(|b| matches!(b.family, Some(next_board::pb::__buffa::oneof::block::Family::Spawn(_))));
        let after_spawn = ix > 0 && spawn(self.row(ix - 1)?.0);
        // the first post you hadn't read has the "N new" line over it, and its name and face (PostEntry.swift:50)
        let new_posts = self.new_mark.as_ref().filter(|(id, _)| *id == post.id).map(|(_, n)| *n);
        let in_side = self.in_thread.is_some();
        // MB-1153: in the channel, a run of spawns is one roster, drawn by its first post; the posts after it draw nothing
        let run = (!in_side && !draft).then(|| roster::run_of(&self.posts, ix)).flatten();
        let in_roster = run.as_ref().is_some_and(|r| r[0] != ix);
        let roster = run.filter(|r| r[0] == ix).map(|run| self.roster(&post, &run));
        // a roster has its author line ("gtm spawned six agents"), and so has an agent's thread's first post ("gtm spawned
        // @gtmcontent"); a lone card from a side thread has none
        let show_header = roster.is_some()
            || (in_side && ix == 0 && spawn(&post))
            || (!spawn(&post) && (!same_before || after_spawn || quote.is_some() || thread_of.is_some() || new_day.is_some() || new_posts.is_some()));
        // a roster's post has the bar while any of its rows is where you are (that row tinted too)
        let marked = marked || roster.as_ref().is_some_and(|r| r.current.is_some());
        let side_replies = (in_side && ix == 0).then(|| self.posts.len().saturating_sub(1));
        Some(PostItem {
            post,
            draft,
            roster,
            in_roster,
            activity,
            index: ix,
            show_header,
            quote,
            thread_of,
            selected,
            landed,
            marked,
            editing,
            keys: self.keys_here,
            flash,
            new_day,
            new_posts,
            in_side,
            side_replies,
            ctx: self.ctx.clone(),
        })
    }
}

/// MB-1153: a run of spawns as one roster (roster.rs)
impl ThreadView {
    /// The roster the run's first post `head` draws: a row per post of `run`, with its thread's replies; the row the keys
    /// are on (or a jump landed on) tinted, and unfolded to its page if it was hidden.
    fn roster(&self, head: &Post, run: &[usize]) -> roster::Roster {
        let rows: Vec<roster::Row> = run
            .iter()
            .filter_map(|&i| {
                let post = &self.posts[i];
                let replies = self.activity.iter().find(|a| a.post.as_option().is_some_and(|p| p.id == post.id)).and_then(|a| a.thread.as_option().map(|t| t.replies.max(0) as u32)).unwrap_or(0);
                Some(roster::Row { post: post.id.clone(), spawn: roster::spawn_of(post)?.clone(), replies })
            })
            .collect();
        let here = self.selected.or_else(|| self.landed.as_ref().and_then(|(id, _)| self.posts.iter().position(|p| p.id == *id)));
        let current = here.and_then(|h| run.iter().position(|&i| i == h));
        roster::Roster { key: head.id.clone(), rows, current }
    }

    /// Post `ix` is a roster's row, hidden (folded, or on another page): unfold its roster to the page that shows it, and
    /// measure the roster's post again. The keys go through every agent.
    fn reveal_row(&mut self, ix: usize) {
        if self.in_thread.is_some() {
            return;
        }
        let Some(run) = roster::run_of(&self.posts, ix) else { return };
        let row = run.iter().position(|&i| i == ix).unwrap_or(0);
        if roster::reveal(&self.ctx, &self.posts[run[0]].id, run.len(), row) {
            self.list.splice(run[0]..run[0] + 1, 1);
        }
    }

    /// What VoiceOver says of a spawn in a roster: its row, "gtmcontent, Working, 4 replies", and the roster's first post
    /// says the run first, "gtm spawned six agents". None: not in one.
    fn roster_label(&self, ix: usize, p: &next_theme::Palette) -> Option<String> {
        let run = self.in_thread.is_none().then(|| roster::run_of(&self.posts, ix)).flatten()?;
        let post = &self.posts[ix];
        let spawn = roster::spawn_of(post)?;
        let handle = spawn.agent.as_option().map(|a| self.ctx.member_handle(&a.id, &a.name)).unwrap_or_default();
        let replies = self.activity.iter().find(|a| a.post.as_option().is_some_and(|q| q.id == post.id)).and_then(|a| a.thread.as_option().map(|t| t.replies.max(0) as u32)).unwrap_or(0);
        let row = roster::row_label(&handle, &roster::Row { post: post.id.clone(), spawn: spawn.clone(), replies }, p);
        if run[0] != ix {
            return Some(row);
        }
        let who = post.author.as_option().map(|a| self.ctx.member_handle(&a.id, &a.name)).unwrap_or_default();
        Some(format!("{who} {}: {row}", roster::spawned_words(run.len())))
    }
}

/// dd-chips (VEL-102): its secrets' chips (secret.rs)
impl ThreadView {
    /// Chips that changed by themselves (a value came, one hid after 30 s) have their posts measured again; while one
    /// is asking, every frame is drawn (its light), and while a value shows, one each half second (its countdown).
    fn watch_chips(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let looked = {
            let b = self.board.borrow();
            self.chips.look(&self.posts, &*b)
        };
        for ix in looked.changed.into_iter().filter(|ix| *ix < self.posts.len()) {
            self.list.splice(ix..ix + 1, 1);
        }
        if looked.asking {
            window.request_animation_frame();
        } else if looked.shown && self.chips.tick.is_none() {
            self.chips.tick = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(std::time::Duration::from_millis(500)).await;
                let _ = this.update(cx, |v, cx| {
                    v.chips.tick = None;
                    cx.notify();
                });
            }));
        }
    }

    /// Every value shown in this thread's posts hidden again, and let go: leaving the thread.
    fn hide_chips(&mut self) {
        let b = self.board.borrow();
        for post in self.chips.posts() {
            b.hide_secret(post, None);
        }
    }

    /// The nodes of the chips drawn in the post whose first node is `base`, added to `nodes`: hidden (or asking, or why
    /// not), a button that reveals it, as Swift's `secret-chip`; shown, Swift's `secret-shown` with its Copy, Hide and
    /// value.
    fn chip_nodes(&self, base: u64, rects: &std::collections::HashMap<u64, gpui::Bounds<gpui::Pixels>>, nodes: &mut Vec<(NodeId, Node)>) -> Vec<NodeId> {
        let drawn = self.ctx.chip_nodes.borrow();
        let mut out = vec![];
        for (block, j) in (0..8).flat_map(|b| (0..8).map(move |j| (b, j))) {
            let Some(id) = secret::node(base, block, j) else { continue };
            let (Some((post, name)), Some(b)) = (drawn.get(&id), rects.get(&id)) else { continue };
            let chip = self.board.borrow().secret_chip(post, name);
            let mut n = Node::new(if matches!(chip.phase, next_board::secrets::Phase::Shown { .. }) { Role::Group } else { Role::Button });
            n.set_bounds(arect(*b));
            n.set_label(chip.phase.spoken(name));
            if let next_board::secrets::Phase::Shown { value, .. } = &chip.phase {
                n.set_author_id("secret-shown");
                let mut kids = vec![];
                for (part, author, label) in [
                    (secret::PART_COPY, "secret-copy", if chip.copied { "Copied".to_string() } else { "Copy".to_string() }),
                    (secret::PART_HIDE, "secret-hide", format!("Hide {name}")),
                ] {
                    let Some(b) = rects.get(&(id + part)) else { continue };
                    let mut k = Node::new(Role::Button);
                    k.set_label(label);
                    k.set_author_id(author);
                    k.add_action(A11yAction::Click);
                    k.set_bounds(arect(*b));
                    nodes.push((NodeId(id + part), k));
                    kids.push(NodeId(id + part));
                }
                // its value, as Swift's `secret-value` (accessibilityValue): VoiceOver reads it while it's shown
                if let Some(b) = rects.get(&(id + secret::PART_VALUE)) {
                    let mut k = Node::new(Role::Label);
                    k.set_label(format!("secret {name}"));
                    k.set_value(value.as_str());
                    k.set_author_id("secret-value");
                    k.set_bounds(arect(*b));
                    nodes.push((NodeId(id + secret::PART_VALUE), k));
                    kids.push(NodeId(id + secret::PART_VALUE));
                }
                n.set_children(kids);
            } else {
                n.set_author_id("secret-chip");
                if !chip.phase.hint().is_empty() {
                    n.set_description(chip.phase.hint());
                }
                if chip.phase.can_ask() {
                    n.add_action(A11yAction::Click);
                }
            }
            nodes.push((NodeId(id), n));
            out.push(NodeId(id));
        }
        out
    }

    /// VEL-232: the Wrap and Copy of the post's code blocks whose first node is `base`, as they were drawn (blocks.rs)
    fn code_nodes(&self, base: u64, rects: &std::collections::HashMap<u64, gpui::Bounds<gpui::Pixels>>, nodes: &mut Vec<(NodeId, Node)>) -> Vec<NodeId> {
        let drawn = self.ctx.code_nodes.borrow();
        let mut mine: Vec<(&u64, &blocks::CodeNode)> = drawn.iter().filter(|(_, c)| c.base == base).collect();
        mine.sort_by_key(|(id, _)| **id);
        let mut out = vec![];
        for (&id, c) in mine {
            let wrapped = self.ctx.state.borrow().wrapped.contains(&c.key);
            for (part, label) in [(0, blocks::WRAP_LABEL), (blocks::PART_COPY, blocks::COPY_LABEL)] {
                let Some(b) = rects.get(&(id + part)) else { continue };
                let mut k = Node::new(Role::Button);
                k.set_label(label);
                k.add_action(A11yAction::Click);
                k.set_bounds(arect(*b));
                if part == 0 {
                    k.set_toggled(if wrapped { accesskit::Toggled::True } else { accesskit::Toggled::False });
                }
                nodes.push((NodeId(id + part), k));
                out.push(NodeId(id + part));
            }
        }
        out
    }
}

/// The first post you haven't read (ReadPlace.swift's firstUnread): walking back from the newest, the `unread`-th post
/// by someone else, as the board counts unread. None when there's nothing new, or the count doesn't fit the posts.
fn first_unread(posts: &[Post], unread: usize, mine: impl Fn(&Post) -> bool) -> Option<usize> {
    if unread == 0 {
        return None;
    }
    posts.iter().enumerate().rev().filter(|(_, p)| !mine(p)).nth(unread - 1).map(|(ix, _)| ix)
}

impl Focusable for ThreadView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for ThreadView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.unland_when_out_of_sight();
        self.want_older();
        // a side thread's posts have the keys when its own handle has them (the window's posts are told, by the app)
        if self.in_thread.is_some() {
            self.set_keys_here_in_draw(self.focus.is_focused(window));
        }
        // a jump's flash fades frame by frame, then it's done
        if self.flashing().is_some() {
            window.request_animation_frame();
        } else {
            self.flash = None;
        }
        // VEL-145: the presence row's width as last drawn, before its rect is forgotten with the posts' below
        let present_width = self.ctx.rects.borrow().get(&presence::A_PRESENT).map(|b| f32::from(b.size.width));
        forget(&self.ctx.rects, A_ROOT..A_POST0 + 10_000);
        // dd-chips (VEL-102): the chips' nodes as this frame draws them
        forget(&self.ctx.rects, secret::A_SECRET0..secret::A_SECRET0 + secret::RANGE);
        // dd-calls (VEL-109): the call cards' nodes as this frame draws them (call_card.rs)
        forget(&self.ctx.rects, call_card::A_CARD0..call_card::A_CARD0 + call_card::CARD_RANGE);
        self.ctx.chip_nodes.borrow_mut().clear();
        // VEL-232: the code blocks' Wrap and Copy, as this frame draws them
        forget(&self.ctx.rects, blocks::A_CODE0..blocks::A_CODE0 + blocks::CODE_RANGE);
        self.ctx.code_nodes.borrow_mut().clear();
        // dd-files (VEL-120): the failed card whose Retry has the node, as this frame draws them (tiles.rs)
        *self.ctx.retry_node.borrow_mut() = None;
        self.watch_chips(window, cx);
        // dd-calls (VEL-109): the Call button's clock moves once a second (call_card.rs)
        self.watch_calls(cx);
        // VEL-145: run rows' clocks, lines' words and faces whose time is up (watch_at_work)
        self.watch_at_work(cx);
        self.ctx.seen.borrow_mut().clear();
        self.ctx.text_map.borrow_mut().clear();
        self.ctx.runs.borrow_mut().clear();
        a11y::request(window, cx);
        let p = palette(cx);
        let me = cx.entity();
        let title = self.thread_title().unwrap_or_default();
        let archived = self.archived();
        let where_ = self.where_line();
        // one row is its row; more fold into the pill, their rows above it while it's open (VEL-145: runs with Stop
        // beside the lines, each run against the estimate in its own posts)
        let open = status::pill_open(cx, &self.ctx.thread, &self.status);
        let posts = self.posts.clone();
        let end = move |r: &next_board::at_work::Run| next_board::at_work::end_of(r, posts.iter().map(estimate_words));
        let status = status::strip(&self.status, open, &self.ctx, &end, p);
        // VEL-145: who's here, under the where-line, as many faces as fit the width it had last time
        let here = next_board::at_work::here(&self.present, fmt::now());
        let presence = if self.in_thread.is_none() { presence::row(&here, &self.ctx, present_width, p.top, p) } else { None };
        // in a panel whose bar is always there (VEL-75), the bar names the thread and the faces go in a band under it, as
        // Swift's titleBar keeps PresenceRow when the strip has its title; with nobody here, no band
        let (presence, band) = if self.header { (presence, None) } else { (None, presence) };
        // dd-calls (VEL-109): the title bar's Call button (call_card.rs)
        let call_button = if self.in_thread.is_none() && self.header { call_card::button(&self.ctx, archived, p, fmt::now()) } else { None };
        let (c1, c2) = (self.ctx.clone(), self.ctx.clone());
        div()
            .relative()
            .flex()
            .flex_col()
            .size_full()
            // a press anywhere lets go of the selected words, before a press on words starts another (select.rs)
            .capture_any_mouse_down(move |e, _, cx| {
                if e.button == gpui::MouseButton::Left {
                    select::clear(&c1, cx);
                }
            })
            .on_mouse_down_out(move |_, _, cx| select::clear(&c2, cx))
            // pinned above the posts: the title, then where the thread is (ThreadView.swift:546's titleBar), on the
            // sky's top colour with a divider under it; a side thread has its own header instead (sides.rs), and a panel
            // its bar (VEL-75)
            .when(self.in_thread.is_none() && self.header, |d| d.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(pt(6.))
                    .px(pt(16.))
                    .pt(pt(12.))
                    .pb(pt(8.))
                    .relative()
                    // the top of the panel it's in, so its corners are the panel's (VEL-202: square, it showed past them)
                    .when(self.header_corners.0, |d| d.rounded_tl(pt(next_theme::tokens::Radius::CARD)))
                    .when(self.header_corners.1, |d| d.rounded_tr(pt(next_theme::tokens::Radius::CARD)))
                    .bg(p.top)
                    // the sky's own colour, darker toward the window's edges with your vignette (skyEdgeBackground)
                    .child(next_theme::vignette::shade_rounded_top(next_theme::tokens::Radius::CARD, self.header_corners.0, self.header_corners.1))
                    .border_b_1()
                    .border_color(p.edge)
                    // its words, then the Call button at the top of its trailing edge (ThreadView.swift:548's HStack)
                    .child(
                        div()
                            .flex()
                            .items_start()
                            .gap(pt(8.))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(pt(6.))
                                    .child(div().typed(TypeStyle::Title2, p).font_weight(gpui::FontWeight::BOLD).line_clamp(2).child(title))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_wrap()
                                            .items_center()
                                            .gap(pt(6.))
                                            .typed(TypeStyle::Callout, p)
                                            .text_color(p.dim)
                                            .child(where_)
                                            .when(archived, |d| d.child(archived_mark(p))),
                                    )
                                    // VEL-145: who's here (PresenceRow, after the where-line in titleWords)
                                    .children(presence),
                            )
                            .children(call_button),
                    ),
            ))
            .children(band.map(|row| {
                div().relative().px(pt(16.)).pt(pt(8.)).pb(pt(8.)).bg(p.top).child(next_theme::vignette::shade()).border_b_1().border_color(p.edge).child(row)
            }))
            .child(
                div().relative().flex_1().w_full().child(next_ui::track(&self.ctx.rects, A_ROOT)).child(
                list(self.list.clone(), move |ix, _, cx| {
                    gpui::frame_stats::count("posts: item built");
                    let Some(item) = me.read(cx).item(ix) else { return div().into_any_element() };
                    // a landed or picked post's mark is on its own row, under its day and "N new" lines (post.rs's mark)
                    post_view(&item, cx)
                })
                .size_full(),
                )
                // nothing here yet, and it's coming: say so rather than look empty (VEL-64)
                .when_some(self.loading_line(), |d, line| {
                    d.child(
                        div().absolute().inset_0().flex().items_center().justify_center().text_color(p.dim).child(line),
                    )
                }),
            )
            .children(status)
    }
}

/// VEL-145: a post as the run estimates read it (Estimate.end): its author's handle, when, its words
fn estimate_words(p: &Post) -> (&str, i64, String) {
    let who = p.author.as_option().map(|a| a.name.as_str()).unwrap_or("");
    (who, p.created_at.as_option().map(|t| t.seconds).unwrap_or(0), next_board::post_text(p))
}

/// VEL-145: who's here and what's at work, kept moving (presence.rs, status.rs)
impl ThreadView {
    /// A run row's clock moves once a second (WorkingRow's TimelineView), a line's words every 30 s (ThreadStatusLines');
    /// with neither, a face goes when its `until` passes: drawn again then.
    fn watch_at_work(&mut self, cx: &mut Context<Self>) {
        if self.at_work_tick.is_some() {
            return;
        }
        let now = fmt::now();
        let wait = if !self.status.runs.is_empty() {
            Some(1)
        } else if !self.status.lines.is_empty() {
            Some(30)
        } else {
            None
        };
        let gone = next_board::at_work::next_gone(&self.present, now).map(|t| (t - now).max(1));
        let Some(secs) = [wait, gone].into_iter().flatten().min() else { return };
        self.at_work_tick = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(std::time::Duration::from_secs(secs as u64)).await;
            let _ = this.update(cx, |v, cx| {
                v.at_work_tick = None;
                cx.notify();
            });
        }));
    }

    /// what's at work in the thread as drawn: its lines without a run, and its runs (status.rs)
    pub fn at_work(&self) -> &status::Set {
        &self.status
    }

    /// who's in the thread now, the active first (presence.rs)
    pub fn present_now(&self) -> Vec<Presence> {
        next_board::at_work::here(&self.present, fmt::now())
    }
}

/// dd-calls (VEL-109): the thread's calls (call_card.rs)
impl ThreadView {
    /// While you're in the thread's live call its Call button's clock, and while a live call's card is here its clock:
    /// drawn again once a second. A card whose look changed (it went live, someone joined, it ended) is measured again.
    fn watch_calls(&mut self, cx: &mut Context<Self>) {
        let mut live_card = false;
        for (ix, p) in self.posts.iter().enumerate() {
            if p.call.as_option().is_none() {
                continue;
            }
            let Some((look, own)) = call_card::card_look(&self.ctx, p) else { continue };
            live_card |= own && look.phase == next_board::calls::Phase::Live;
            let shape = if own { look.shape() } else { "shown".to_string() };
            if let Some(was) = self.calls.shapes.insert(p.id.clone(), shape.clone())
                && was != shape
            {
                self.list.splice(ix..ix + 1, 1);
            }
        }
        let button = self.in_thread.is_none() && call_card::ticking(&self.ctx);
        if !(button || live_card) || self.calls.tick.is_some() {
            return;
        }
        self.calls.tick = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(std::time::Duration::from_secs(1)).await;
            let _ = this.update(cx, |v, cx| {
                v.calls.tick = None;
                cx.notify();
            });
        }));
    }

    /// Where Start a Call…'s picker goes, under the Call button as it was last drawn (window points); None while it
    /// isn't on screen (a panel's bar names the thread instead, or a side thread's view).
    pub fn call_button_at(&self) -> Option<gpui::Point<gpui::Pixels>> {
        if self.in_thread.is_some() || !self.header {
            return None;
        }
        call_card::under_button(&self.ctx)
    }
}

fn text_of(p: &Post) -> String {
    // dd-chips (VEL-102): a secret's pointer as "🔒 NAME" (Swift's PostLinks.shorten)
    next_board::secrets::shorten(&next_board::post_text(p))
}

/// a post's words, as the server keeps them in its body: its text blocks, with no word for its other blocks
fn words_of(p: &Post) -> String {
    use next_board::pb::__buffa::oneof::block::Family;
    let texts: Vec<&str> = p.blocks.iter().filter_map(|b| if let Some(Family::Text(t)) = &b.family { Some(t.markdown.as_str()) } else { None }).collect();
    texts.join("\n")
}

/// A quote's words as the Mac shows them: the server's preview (conversations.py:151: markdown's * _ ` > # taken out,
/// on one line, 140 characters with the last a "…" when it's longer), then the runs of spaces closed up
/// (Replies.swift:45).
pub fn quote_preview(text: &str) -> String {
    let bare: String = text.chars().filter(|c| !matches!(c, '*' | '_' | '`' | '>' | '#')).map(|c| if c == '\n' { ' ' } else { c }).collect();
    let bare = bare.trim();
    let cut = if bare.chars().count() <= 140 { bare.to_string() } else { bare.chars().take(139).collect::<String>() + "…" };
    cut.split_whitespace().collect::<Vec<_>>().join(" ")
}

impl Screen for ThreadView {
    fn rects(&self) -> Rects {
        self.ctx.rects.clone()
    }

    fn focus(&self, window: &Window, _cx: &App) -> Option<NodeId> {
        if self.focus.is_focused(window) {
            return Some(NodeId(self.selected.map_or(A_ROOT, |ix| A_POST0 + ix as u64 * PER_POST)));
        }
        None
    }

    fn fragment(&self, cx: &App) -> Fragment {
        let rects = self.ctx.rects.borrow();
        let seen = self.ctx.seen.borrow();
        let on_screen: std::collections::HashMap<usize, u64> = seen.iter().map(|(b, i)| (*i, *b)).collect();
        // anchors for the estimated bounds of posts that aren't drawn: where the drawn ones are, and how tall they run
        let anchors: Vec<(usize, accesskit::Rect)> = on_screen
            .iter()
            .filter_map(|(i, b)| rects.get(b).map(|r| (*i, arect(*r))))
            .collect();
        let avg_h = if anchors.is_empty() {
            120.0
        } else {
            anchors.iter().map(|(_, r)| r.y1 - r.y0).sum::<f64>() / anchors.len() as f64
        };
        let mut nodes: Vec<(NodeId, Node)> = vec![];
        let mut top: Vec<NodeId> = vec![];
        let now = fmt::now();
        for ix in 0..self.posts.len() {
            let Some(post) = self.posts.get(ix) else { continue };
            let Some(&base) = on_screen.get(&ix) else {
                // not drawn: one node, from the data, with estimated bounds below or above the drawn ones, and
                // scroll-into-view to bring it in. Its contents appear once it is in view.
                let who = post.author.as_option().map(|a| self.ctx.member_handle(&a.id, &a.name)).unwrap_or_default();
                let at = post.created_at.as_option().map(|t| t.seconds).unwrap_or(0);
                let words: String = text_of(post).chars().take(80).collect();
                let mut n = Node::new(Role::ListItem);
                n.set_label(self.roster_label(ix, palette(cx)).unwrap_or_else(|| format!("{who}, {}: {words}", fmt::time(at, now))));
                if let Some(d) = self.tree_description(ix) {
                    n.set_description(d);
                }
                n.add_action(A11yAction::ScrollIntoView);
                n.add_action(A11yAction::Click);
                n.add_action(A11yAction::Focus);
                if let Some((ai, ar)) = anchors.iter().min_by_key(|(i, _)| i.abs_diff(ix)) {
                    let dy = (ix as f64 - *ai as f64) * avg_h;
                    n.set_bounds(accesskit::Rect { x0: ar.x0, x1: ar.x1, y0: ar.y0 + dy, y1: ar.y0 + dy + avg_h });
                }
                let id = A_OFF0 + ix as u64;
                nodes.push((NodeId(id), n));
                top.push(NodeId(id));
                continue;
            };
            let who = post.author.as_option().map(|a| self.ctx.member_handle(&a.id, &a.name)).unwrap_or_default();
            let at = post.created_at.as_option().map(|t| t.seconds).unwrap_or(0);
            let mut n = Node::new(Role::ListItem);
            n.set_label(self.roster_label(ix, palette(cx)).unwrap_or_else(|| format!("{who}, {}: {}", fmt::time(at, now), text_of(post))));
            n.add_action(A11yAction::ScrollIntoView);
            n.add_action(A11yAction::Click);
            n.add_action(A11yAction::Focus);
            // VoiceOver's Show Menu: the post's menu, as a right-click (dd-posts, VEL-83)
            n.add_action(A11yAction::ShowContextMenu);
            // selected as it's drawn: only while the posts have the keys (ThreadView.swift:168's postsFocused && selected);
            // the pick stays for when they come back, and says it's where you are
            n.set_selected(self.selected == Some(ix) && self.keys_here);
            if let Some(d) = self.tree_description(ix) {
                n.set_description(d);
            }
            if let Some(b) = rects.get(&base) {
                n.set_bounds(arect(*b));
            }
            let act = self.activity.iter().find(|a| a.post.as_option().is_some_and(|p| p.id == post.id));
            let mut kids: Vec<NodeId> = vec![];
            for off in 1..PER_POST {
                let id = base + off;
                let Some(b) = rects.get(&id) else { continue };
                let mut k = Node::new(Role::Button);
                k.add_action(A11yAction::Click);
                k.set_bounds(arect(*b));
                match off {
                    OFF_SIDE => {
                        let s = act.and_then(|a| a.thread.as_option());
                        k.set_label(match s {
                            Some(s) => format!(
                                "{}{}, opens the thread",
                                if s.replies == 1 { "1 reply".to_string() } else { format!("{} replies", s.replies) },
                                if s.unread > 0 { format!(", {} new", s.unread) } else { String::new() }
                            ),
                            None => "Thread".into(),
                        });
                    }
                    o if (OFF_REACT..OFF_REACT + 6).contains(&o) => {
                        let r = act.and_then(|a| a.reactions.get((o - OFF_REACT) as usize));
                        k.set_label(match r {
                            Some(r) => format!(
                                "{} from {}",
                                r.emoji,
                                r.by.iter().map(|m| m.name.clone()).collect::<Vec<_>>().join(", ")
                            ),
                            None => "Reaction".into(),
                        });
                    }
                    o if (OFF_OPTION..OFF_OPTION + 5).contains(&o) => k.set_label(self.option_label(post, (o - OFF_OPTION) as usize)),
                    OFF_APPROVE => k.set_label("Approve"),
                    OFF_DECLINE => k.set_label("Not now"),
                    // a file tile: what it showed as it was drawn (tiles.rs), pressed to open it (dd-files)
                    o if (OFF_FILE..OFF_FILE + FILE_NODES).contains(&o) => match self.ctx.file_nodes.borrow().get(&id) {
                        Some(f) => {
                            k.set_label(f.label());
                            // VoiceOver's Show Menu: the file's own menu (dd-files)
                            if matches!(f, ctx::FileNode::File { .. }) {
                                k.add_action(A11yAction::ShowContextMenu);
                            }
                        }
                        None => continue,
                    },
                    // a chart post's open-in-window button (dd-files)
                    OFF_CHART => {
                        k.set_label(chart_post::OPEN);
                        k.set_description(chart_post::OPEN_HELP);
                    }
                    _ => continue,
                }
                nodes.push((NodeId(id), k));
                kids.push(NodeId(id));
            }
            // dd-chips (VEL-102): its secrets' chips, as they were drawn (secret.rs)
            kids.extend(self.chip_nodes(base, &rects, &mut nodes));
            kids.extend(self.code_nodes(base, &rects, &mut nodes));
            // dd-calls (VEL-109): its call card, as Swift's call-card-live or -ended (call_card.rs)
            if post.call.as_option().is_some() {
                kids.extend(call_card::card_nodes(&self.ctx, post, ix, now, &rects, &mut nodes));
            }
            // a long post's Show more / Show less (Swift's fold-post)
            if let Some(b) = rects.get(&fold_node(ix)) {
                let mut k = Node::new(Role::Button);
                k.set_label(if fold::is_open(cx, &post.id) { "Show less" } else { "Show more" });
                k.set_author_id("fold-post");
                k.add_action(A11yAction::Click);
                k.set_bounds(arect(*b));
                nodes.push((NodeId(fold_node(ix)), k));
                kids.push(NodeId(fold_node(ix)));
            }
            // the item h/l have ringed on it: what's said of it, as VoiceOver hears it on the Mac
            if self.selected == Some(ix)
                && let Some(item) = self.ringed()
            {
                let mut k = Node::new(Role::Link);
                k.set_label(ring::said(&item, &self.ring_items()));
                k.set_author_id(ring::RING_ID);
                k.set_selected(true);
                k.add_action(A11yAction::Click);
                if let Some(b) = rects.get(&ring::A_RING) {
                    k.set_bounds(arect(*b));
                }
                nodes.push((NodeId(ring::A_RING), k));
                kids.push(NodeId(ring::A_RING));
                // dd-files (VEL-120): a ringed file's ⋯, its menu (tiles.rs)
                if matches!(item.opens, PostEvent::OpenFile { .. })
                    && let Some(b) = rects.get(&tiles::A_TILE_MORE)
                {
                    let mut m = Node::new(Role::Button);
                    m.set_label("More");
                    m.add_action(A11yAction::Click);
                    m.set_bounds(arect(*b));
                    nodes.push((NodeId(tiles::A_TILE_MORE), m));
                    kids.push(NodeId(tiles::A_TILE_MORE));
                }
            }
            // dd-files (VEL-120): a failed file card's Retry, on its post (the first one drawn)
            if let Some((on, file)) = self.ctx.retry_node.borrow().clone()
                && on == post.id
                && let Some(b) = rects.get(&tiles::A_TILE_RETRY)
            {
                let mut r = Node::new(Role::Button);
                r.set_label(format!("Retry {}", self.ctx.file_name(&file).unwrap_or(file)));
                r.add_action(A11yAction::Click);
                r.set_bounds(arect(*b));
                nodes.push((NodeId(tiles::A_TILE_RETRY), r));
                kids.push(NodeId(tiles::A_TILE_RETRY));
            }
            // its tables, for VoiceOver: a Table of Rows of Cells, where they were painted (VEL-62; select.rs)
            let prefix = format!("{}-b", post.id);
            let mut tables: Vec<(String, select::TableMap)> =
                self.ctx.tables.borrow().iter().filter(|(k, _)| k.starts_with(&prefix)).map(|(k, t)| (k.clone(), t.clone())).collect();
            tables.sort_by(|a, b| a.0.cmp(&b.0));
            for (t, (_, map)) in tables.iter().enumerate().take(10) {
                let mut rows = vec![];
                let labels = if map.labels.is_empty() { &map.words } else { &map.labels };
                for (r, (cells, words)) in map.cells.iter().zip(labels).enumerate().take(49) {
                    let mut kids_r = vec![];
                    for (c, (b, w)) in cells.iter().zip(words).enumerate().take(39) {
                        let id = select::table_node(ix, t, Some((r, Some(c))));
                        let mut cell = Node::new(Role::Cell);
                        cell.set_label(w.clone());
                        cell.set_bounds(arect(*b));
                        nodes.push((NodeId(id), cell));
                        kids_r.push(NodeId(id));
                    }
                    let id = select::table_node(ix, t, Some((r, None)));
                    let mut row = Node::new(Role::Row);
                    if let (Some(a), Some(z)) = (cells.first(), cells.last()) {
                        row.set_bounds(arect(a.union(z)));
                    }
                    row.set_children(kids_r);
                    nodes.push((NodeId(id), row));
                    rows.push(NodeId(id));
                }
                let id = select::table_node(ix, t, None);
                let mut table = Node::new(Role::Table);
                table.set_label("Table");
                table.set_children(rows);
                nodes.push((NodeId(id), table));
                kids.push(NodeId(id));
            }
            n.set_children(kids);
            nodes.push((NodeId(base), n));
            top.push(NodeId(base));
        }
        let now = fmt::now();
        // VEL-145: who's here, as one node (Swift's `thread-presence`: the faces' labels joined)
        if let Some(b) = rects.get(&presence::A_PRESENT) {
            let here = self.present_now();
            let mut n = Node::new(Role::Group);
            n.set_label(presence::label(&here, &self.ctx));
            n.set_author_id("thread-presence");
            n.set_bounds(arect(*b));
            nodes.push((NodeId(presence::A_PRESENT), n));
            top.push(NodeId(presence::A_PRESENT));
        }
        // each row drawn above the reply box, with its run's Stop (VEL-145: the lines without a run, then the runs)
        let posts = self.posts.clone();
        let end = move |r: &next_board::at_work::Run| next_board::at_work::end_of(r, posts.iter().map(estimate_words));
        for (i, w) in status::row_words(&self.status, &self.ctx, &end, now).into_iter().enumerate() {
            let id = A_STATUS0 + i as u64;
            let Some(b) = rects.get(&id) else { continue };
            let mut n = Node::new(Role::Status);
            n.set_label(w.label);
            if !w.hint.is_empty() {
                n.set_description(w.hint);
                n.add_action(A11yAction::Click);
            }
            n.set_author_id(format!("thread-status-{i}"));
            n.set_bounds(arect(*b));
            let mut kids = vec![];
            // its session (Terminals.swift's OpenSessionButton), drawn for owners only
            let session = status::A_SESSION0 + i as u64;
            if let Some(sb) = rects.get(&session) {
                let mut s = Node::new(Role::Button);
                s.set_label("Open session");
                s.set_description("Watch its terminal, read-only until you take the keys.");
                if let Some(r) = i.checked_sub(self.status.lines.len()).and_then(|j| self.status.runs.get(j)) {
                    s.set_author_id(format!("open-session-{}", next_board::at_work::run_handle(r)));
                }
                s.add_action(A11yAction::Click);
                s.set_bounds(arect(*sb));
                nodes.push((NodeId(session), s));
                kids.push(NodeId(session));
            }
            let stop = status::A_STOP0 + i as u64;
            if let (Some(_), Some(sb)) = (&w.stop, rects.get(&stop)) {
                let mut s = Node::new(Role::Button);
                s.set_label("Stop");
                s.add_action(A11yAction::Click);
                s.set_bounds(arect(*sb));
                nodes.push((NodeId(stop), s));
                kids.push(NodeId(stop));
            }
            if !kids.is_empty() {
                n.set_children(kids);
            }
            nodes.push((NodeId(id), n));
            top.push(NodeId(id));
        }
        // the pill they fold into: its counts, as VoiceOver reads them (Swift's status-pill)
        if let Some(b) = rects.get(&A_PILL) {
            let open = status::pill_open(cx, &self.ctx.thread, &self.status);
            let mut n = Node::new(Role::Button);
            n.set_label(self.status.counts().into_iter().map(|(k, c)| k.count(c)).collect::<Vec<_>>().join(", "));
            n.set_description(if open { "Hides them" } else { "Shows each, with Stop" });
            n.set_author_id("status-pill");
            n.set_expanded(open);
            n.add_action(A11yAction::Click);
            n.set_bounds(arect(*b));
            nodes.push((NodeId(A_PILL), n));
            top.push(NodeId(A_PILL));
        }
        // dd-calls (VEL-109): the title bar's Call button, as Swift's `thread-call` (call_card.rs)
        if self.in_thread.is_none()
            && self.header
            && let Some((id, n)) = call_card::button_node(&self.ctx, self.archived(), now)
        {
            nodes.push((id, n));
            top.push(id);
        }
        let mut list = Node::new(Role::List);
        list.set_label(match &self.in_thread {
            Some(_) => format!("Thread in {}", self.thread_title().unwrap_or_else(|| "the channel".into())),
            None => {
                let title = self.thread_title().unwrap_or_else(|| "the channel".into());
                match self.loading_line() {
                    Some(line) => format!("Posts in {title}: {line}"),
                    None => format!("Posts in {title}"),
                }
            }
        });
        list.set_children(top);
        if let Some(b) = rects.get(&A_ROOT) {
            list.set_bounds(arect(*b));
        }
        nodes.push((NodeId(A_ROOT), list));
        Fragment { root: NodeId(A_ROOT), nodes, focus: None }
    }

    fn act(&mut self, req: &accesskit::ActionRequest, cx: &mut Context<Self>) -> bool {
        let id = req.target_node.0;
        // dd-chips (VEL-102): a secret's chip, its Copy or its Hide
        if let Some((chip, part)) = secret::chip_of(id) {
            let Some((post, name)) = self.ctx.chip_nodes.borrow().get(&chip).cloned() else { return false };
            let act = match part {
                0 if self.board.borrow().secret_chip(&post, &name).phase.can_ask() => ctx::SecretAct::Reveal,
                secret::PART_COPY => ctx::SecretAct::Copy,
                secret::PART_HIDE => ctx::SecretAct::Hide,
                _ => return false,
            };
            if req.action != A11yAction::Click {
                return false;
            }
            let on = self.ctx.on_event.clone();
            cx.defer(move |cx| on(PostEvent::Secret { post, name, act }, cx));
            return true;
        }
        // VEL-232: a code block's Wrap or Copy, as their clicks
        if (blocks::A_CODE0..blocks::A_CODE0 + blocks::CODE_RANGE).contains(&id) {
            let wrap = (id - blocks::A_CODE0).is_multiple_of(2);
            let Some(c) = self.ctx.code_nodes.borrow().get(&(id - if wrap { 0 } else { blocks::PART_COPY })).cloned() else { return false };
            if req.action != A11yAction::Click {
                return false;
            }
            if wrap {
                let ctx = self.ctx.clone();
                cx.defer(move |cx| blocks::toggle_wrap(&ctx, &c.key, Some(c.base), cx));
            } else {
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(c.text));
            }
            return true;
        }
        // dd-calls (VEL-109): a call card's Join or Open, or a "Shown in the call" line: as their clicks (call_card.rs)
        if (call_card::A_CARD0..call_card::A_CARD0 + call_card::CARD_RANGE).contains(&id) {
            let slots = |slot: usize| {
                let ix = self.ctx.seen.borrow().values().copied().find(|i| i % crate::post::WRAP == slot)?;
                Some((ix, self.posts.get(ix)?.clone()))
            };
            let Some(e) = call_card::card_press(id, &slots, &self.ctx).filter(|_| req.action == A11yAction::Click) else { return false };
            let on = self.ctx.on_event.clone();
            cx.defer(move |cx| on(e, cx));
            return true;
        }
        // dd-calls (VEL-109): the Call button, pressed: as its click (call_card.rs)
        if id == call_card::A_CALL_BUTTON {
            let Some(at) = call_card::under_button(&self.ctx).filter(|_| req.action == A11yAction::Click) else { return false };
            let on = self.ctx.on_event.clone();
            cx.defer(move |cx| on(PostEvent::CallButton { at }, cx));
            return true;
        }
        // the status pill, and a long post's Show more: before the posts' ids, whose range they're in
        if id == A_PILL {
            return req.action == A11yAction::Click && self.toggle_status(cx).is_ok();
        }
        // VEL-145: a run's Stop or terminal button, and a row pressed: as their clicks (status.rs)
        if (status::A_STOP0..status::A_STOP0 + 100).contains(&id) || (A_STATUS0..A_STATUS0 + 100).contains(&id) {
            let Some(e) = status::press(&self.status, &self.ctx, id).filter(|_| req.action == A11yAction::Click) else { return false };
            let on = self.ctx.on_event.clone();
            cx.defer(move |cx| on(e, cx));
            return true;
        }
        if id == ring::A_RING {
            return req.action == A11yAction::Click && self.ring_open(cx);
        }
        // dd-files (VEL-120): a ringed file's ⋯, and a failed card's Retry (tiles.rs)
        if id == tiles::A_TILE_MORE {
            return req.action == A11yAction::Click && self.ringed().is_some_and(|i| matches!(i.opens, PostEvent::OpenFile { .. })) && self.menu_key(cx);
        }
        if id == tiles::A_TILE_RETRY {
            let Some((post, file)) = self.ctx.retry_node.borrow().clone().filter(|_| req.action == A11yAction::Click) else { return false };
            let on = self.ctx.on_event.clone();
            cx.defer(move |cx| on(PostEvent::FileRetry { post, file }, cx));
            return true;
        }
        if (A_FOLD0..A_FOLD0 + FOLDS as u64).contains(&id) {
            let slot = (id - A_FOLD0) as usize;
            let ix = self.ctx.seen.borrow().values().copied().find(|i| i % FOLDS == slot);
            let Some((ix, post)) = ix.and_then(|i| Some((i, self.posts.get(i)?.id.clone()))) else { return false };
            if req.action != A11yAction::Click {
                return false;
            }
            fold::toggle(cx, &post);
            self.list.splice(ix..ix + 1, 1);
            cx.notify();
            return true;
        }
        let is_row = id >= A_OFF0 || (A_POST0..A_POST0 + 9_900).contains(&id) && (id - A_POST0) % PER_POST == 0;
        // dd-posts (VEL-83): Show Menu on a drawn post opens its menu over it, as a right-click there would
        if req.action == A11yAction::ShowContextMenu && is_row && id < A_OFF0 {
            let Some(ix) = self.ctx.seen.borrow().get(&id).copied() else { return false };
            let Some(post) = self.posts.get(ix).map(|p| p.id.clone()) else { return false };
            let Some(b) = self.ctx.rects.borrow().get(&id).copied() else { return false };
            let at = b.origin + gpui::point(gpui::px(56.), gpui::px(24.));
            let on = self.ctx.on_event.clone();
            cx.defer(move |cx| on(PostEvent::Menu { post, at }, cx));
            return true;
        }
        let row_action = matches!(req.action, A11yAction::ScrollIntoView | A11yAction::Click | A11yAction::Focus);
        if row_action && is_row {
            let ix = if id >= A_OFF0 {
                Some((id - A_OFF0) as usize)
            } else {
                let base = A_POST0 + id.saturating_sub(A_POST0) / PER_POST * PER_POST;
                self.ctx.seen.borrow().get(&base).copied()
            };
            return match ix.filter(|i| *i < self.posts.len()) {
                Some(i) => {
                    if req.action == A11yAction::ScrollIntoView {
                        reveal(&self.list, i);
                        cx.notify();
                    } else {
                        // a click or focus on a row selects it, which scrolls it into view
                        self.select(Some(i), cx);
                        // pressed: the keys come here, so the pick shows (`keys_here`)
                        if req.action == A11yAction::Click {
                            self.ctx.emit(PostEvent::Pressed, cx);
                        }
                    }
                    true
                }
                None => false,
            };
        }
        if !(A_POST0..A_POST0 + 9_900).contains(&id) {
            return false;
        }
        let base = A_POST0 + (id - A_POST0) / PER_POST * PER_POST;
        let off = id - base;
        let Some(ix) = self.ctx.seen.borrow().get(&base).copied() else { return false };
        let Some(post) = self.posts.get(ix).cloned() else { return false };
        // dd-files: Show Menu on a file tile opens its own menu over it, as a right-click there would
        if req.action == A11yAction::ShowContextMenu && (OFF_FILE..OFF_FILE + FILE_NODES).contains(&off) {
            let Some(ctx::FileNode::File { file, version, .. }) = self.ctx.file_nodes.borrow().get(&id).cloned() else { return false };
            let Some(b) = self.ctx.rects.borrow().get(&id).copied() else { return false };
            let at = b.origin + gpui::point(gpui::px(24.), gpui::px(24.));
            let page = self.ctx.shown(&file, version.as_deref()).kind == "page";
            let on = self.ctx.on_event.clone();
            let post = post.id.clone();
            cx.defer(move |cx| on(PostEvent::FileMenu { post, file, version, page, at }, cx));
            return true;
        }
        if req.action != A11yAction::Click {
            return false;
        }
        let act = self.activity.iter().find(|a| a.post.as_option().is_some_and(|p| p.id == post.id)).cloned();
        let event = match off {
            OFF_SIDE => PostEvent::OpenSide(post.id.clone()),
            o if (OFF_REACT..OFF_REACT + 6).contains(&o) => {
                let Some(r) = act.and_then(|a| a.reactions.get((o - OFF_REACT) as usize).cloned()) else { return false };
                PostEvent::React { post: post.id.clone(), emoji: r.emoji }
            }
            // VEL-181: an agent's form: its Continue or Change (secret_ask.rs)
            OFF_OPTION if secret_ask::is(&post) => {
                let Some(form) = secret_ask::of(&post, &self.ctx) else { return false };
                PostEvent::Form(form)
            }
            o if (OFF_OPTION..OFF_OPTION + 5).contains(&o) => PostEvent::Answer { post: post.id.clone(), option: (o - OFF_OPTION) as i32 + 1 },
            OFF_APPROVE => PostEvent::Decide { post: post.id.clone(), approve: true },
            OFF_DECLINE => PostEvent::Decide { post: post.id.clone(), approve: false },
            o if (OFF_FILE..OFF_FILE + FILE_NODES).contains(&o) => match self.ctx.file_nodes.borrow().get(&id).cloned() {
                Some(ctx::FileNode::File { file, version, .. }) => PostEvent::OpenFile { file, version },
                // a grid's "+n": all its files, here, as a click on it shows them
                Some(ctx::FileNode::More { key, .. }) => {
                    self.ctx.state.borrow_mut().expanded.insert(key);
                    self.list.splice(ix..ix + 1, 1);
                    cx.notify();
                    return true;
                }
                None => return false,
            },
            OFF_CHART => match chart_post::of(&post) {
                Some((b, _)) => PostEvent::OpenChart { post: post.id.clone(), block: b.id.clone() },
                None => return false,
            },
            _ => return false,
        };
        let on = self.ctx.on_event.clone();
        cx.defer(move |cx| on(event, cx));
        true
    }
}

impl ThreadView {
    fn option_label(&self, post: &Post, i: usize) -> String {
        use next_board::pb::__buffa::oneof::{ask::Kind, block::Family};
        for b in &post.blocks {
            if let Some(Family::Ask(a)) = &b.family {
                match &a.kind {
                    Some(Kind::Choice(c)) => return c.options.get(i).cloned().unwrap_or_default(),
                    Some(Kind::Question(q)) => return q.options.get(i).map(|o| o.label.clone()).unwrap_or_default(),
                    // VEL-181: an agent's form has one button (secret_ask.rs)
                    Some(Kind::Secret(_)) if i == 0 => return secret_ask::button(a.state.to_i32() != 1).into(),
                    _ => {}
                }
            }
        }
        String::new()
    }
}

/// Post `ix` scrolled into the posts, as `scroll_to_reveal_item` does: not at all when it's on screen, else by the
/// least that shows it. That counts a row not drawn yet as no height, so going down past one (posts that came while
/// you were up the thread, or that were never on screen since it opened) it stops short and the post stays below the
/// posts (VEL-180). Then the post goes to the top, as a jump puts it (`land`).
fn reveal(list: &ListState, ix: usize) {
    let top = list.logical_scroll_top().item_ix;
    if ix > top && (top..=ix).any(|i| list.bounds_for_item(i).is_none()) {
        list.scroll_to(gpui::ListOffset { item_ix: ix, offset_in_item: px(0.) });
    } else {
        list.scroll_to_reveal_item(ix);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::TestAppContext;

    /// MB-827: a reply shown in the channel too says which thread it's in there, and that it's in the channel in its thread;
    /// another reply says neither.
    #[gpui::test]
    fn a_reply_shown_in_the_channel_too_says_so_in_both_places(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "night"));
        let fixture = Rc::new(std::cell::RefCell::new(next_board::FixtureBoard::new()));
        let root = next_board::Board::posts(&*fixture.borrow(), "ch_30001")[0].clone();
        let send = |text: &str, also: bool| {
            let out = next_board::Outgoing { text: text.into(), in_thread: Some(root.id.clone()), also_in_channel: also, ..Default::default() };
            next_board::Board::send(&mut *fixture.borrow_mut(), "ch_30001", out).unwrap().id
        };
        let (also, aside) = (send("for everyone", true), send("an aside", false));
        let board: next_board::SharedBoard = fixture.clone();
        let b2 = board.clone();
        let (channel, cx) = cx.add_window_view(|_, cx| ThreadView::new(board, "ch_30001", cx));
        let said = |v: &ThreadView, id: &str| v.posts().iter().position(|p| p.id == id).map(|ix| (v.item(ix).unwrap().thread_of, v.tree_description(ix)));
        channel.read_with(cx, |v, _| {
            let words = quote_preview(&words_of(&root));
            assert_eq!(said(v, &also), Some((Some((root.id.clone(), words.clone())), Some(format!("Replied in a thread: {words}")))));
            assert_eq!(said(v, &aside), None, "not in the channel");
        });
        let thread = cx.update(|_, cx| cx.new(|cx| ThreadView::new_side(b2, "ch_30001", &root.id, cx)));
        thread.read_with(cx, |v, _| {
            assert_eq!(said(v, &also), Some((None, Some("Also in channel".into()))));
            assert_eq!(said(v, &aside), Some((None, None)));
        });
    }

    /// VEL-228: nothing beside a member's name says what they are (James, 25 Nov: "we don't need to mark what agents
    /// are"), so no bot or agent tag is written anywhere in Next's code, as a post's header and a profile once did.
    #[test]
    fn no_mark_says_a_member_is_a_bot_or_an_agent() {
        let top = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let marks = [concat!("\"B", "OT\""), concat!("\"AG", "ENT\"")];
        let mut dirs = vec![top.join("app/src")];
        dirs.extend(std::fs::read_dir(top.join("crates")).unwrap().flatten().map(|c| c.path().join("src")));
        let mut found = vec![];
        while let Some(d) = dirs.pop() {
            for p in std::fs::read_dir(&d).into_iter().flatten().flatten().map(|e| e.path()) {
                if p.is_dir() {
                    dirs.push(p);
                } else if p.extension().is_some_and(|x| x == "rs") {
                    let text = std::fs::read_to_string(&p).unwrap();
                    found.extend(text.lines().enumerate().filter(|(_, l)| marks.iter().any(|m| l.contains(m))).map(|(n, _)| format!("{}:{}", p.display(), n + 1)));
                }
            }
        }
        assert!(found.is_empty(), "a mark beside a member's name: {found:?}");
    }

    #[test]
    fn a_quote_is_the_servers_preview() {
        let md = "## What shipped\nMoved the thread list to **GPUI** and kept _every_ post block. See `next-posts`.\n> quoted";
        assert_eq!(quote_preview(md), "What shipped Moved the thread list to GPUI and kept every post block. See next-posts. quoted");
        let long = "word ".repeat(40);
        let cut = quote_preview(&long);
        assert_eq!(cut.chars().count(), 140, "139 characters and the …");
        assert!(cut.ends_with('…'));
        assert_eq!(quote_preview("  **  "), "", "only marks: nothing, which the line shows as Deleted post");
    }

    #[gpui::test]
    fn every_block_draws_and_words_are_mapped(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "night"));
        let board = next_board::fixture();
        let (view, cx) = cx.add_window_view(|_, cx| ThreadView::new(board, "ch_30003", cx));
        cx.update(|window, cx| window.draw(cx).clear());
        view.read_with(cx, |v, _| {
            assert_eq!(v.posts().len(), 11);
            let seen = v.ctx().seen.borrow().len();
            assert!(seen > 0, "posts were drawn");
            assert!(!v.ctx().text_regions().is_empty(), "the text map has the words on screen");
        });
    }

    /// VEL-101 (VEL-62): a drag from a post's first paragraph into its second selects the words between, drawn
    /// behind them, and `selected_text` has them a line apart; a press elsewhere lets them go.
    #[gpui::test]
    fn a_drag_across_a_posts_paragraphs_selects_their_words(cx: &mut TestAppContext) {
        use gpui::{Modifiers, MouseButton, px};
        use serde_json::json;
        cx.update(|cx| next_theme::install(cx, "day"));
        let post: Post = serde_json::from_value(json!({"id": "post_79201", "channel": {"id": "ch_30003"}, "author": {"id": "mem_20805", "name": "velocity"},
            "createdAt": "2026-11-12T04:00:00Z", "blocks": [{"text": {"markdown": "alpha beta\n\ngamma delta"}}]})).unwrap();
        let mut f = next_board::FixtureBoard::new();
        f.arrive(post);
        let board: next_board::SharedBoard = std::rc::Rc::new(std::cell::RefCell::new(f));
        let (view, cx) = cx.add_window_view(|_, cx| ThreadView::new(board, "ch_30003", cx));
        cx.simulate_resize(gpui::size(px(900.), px(900.)));
        let draw = |cx: &mut gpui::VisualTestContext| {
            cx.run_until_parked();
            cx.update(|window, cx| window.draw(cx).clear());
            cx.run_until_parked();
        };
        draw(cx);
        let mut regions: Vec<TextRegion> = view.read_with(cx, |v, _| v.ctx().text_regions()).into_iter().filter(|r| r.post == "post_79201").collect();
        regions.sort_by_key(|r| r.block);
        assert_eq!(regions.iter().map(|r| r.text.as_str()).collect::<Vec<_>>(), ["alpha beta", "gamma delta"]);
        // where its runs were painted last, as the pointer finds them (pressing picks the post, which can move it)
        let painted = |cx: &mut gpui::VisualTestContext| {
            let mut r: Vec<(usize, gpui::Bounds<gpui::Pixels>)> =
                view.read_with(cx, |v, _| v.ctx().runs.borrow().iter().filter(|r| r.post == "post_79201").map(|r| (r.region, r.layout.bounds())).collect());
            r.sort_by_key(|(region, _)| *region);
            r.dedup_by_key(|(region, _)| *region);
            (r[0].1, r[1].1)
        };
        let (a, _) = painted(cx);
        let from = gpui::point(a.left() + px(1.), a.center().y);
        cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
        draw(cx);
        assert_eq!(view.read_with(cx, |v, _| v.ctx().selection.borrow().clone().map(|s| s.anchor)), Some((regions[0].block, 0)), "from its start");
        let (_, b) = painted(cx);
        let to = gpui::point(b.right() - px(1.), b.center().y);
        cx.simulate_mouse_move(to, Some(MouseButton::Left), Modifiers::none());
        draw(cx);
        cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
        draw(cx);
        assert_eq!(view.read_with(cx, |v, _| v.selected_text()).as_deref(), Some("alpha beta\ngamma delta"));
        // a press elsewhere in the posts (no drag): let go
        let below = gpui::point(b.center().x, b.bottom() + px(200.));
        cx.simulate_mouse_down(below, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_up(below, MouseButton::Left, Modifiers::none());
        draw(cx);
        assert_eq!(view.read_with(cx, |v, _| v.selected_text()), None);
    }

    /// VEL-101: a drag across a post's fenced code selects its lines as they are written, a new line between them.
    #[gpui::test]
    fn a_drag_across_a_posts_code_selects_its_lines(cx: &mut TestAppContext) {
        use gpui::{Modifiers, MouseButton, px};
        use serde_json::json;
        cx.update(|cx| next_theme::install(cx, "day"));
        let post: Post = serde_json::from_value(json!({"id": "post_79501", "channel": {"id": "ch_30003"}, "author": {"id": "mem_20805", "name": "velocity"},
            "createdAt": "2026-11-12T04:00:00Z", "blocks": [{"text": {"markdown": "Try:\n\n```\nlet a = 1;\nlet b = 2;\n```"}}]})).unwrap();
        let mut f = next_board::FixtureBoard::new();
        f.arrive(post);
        let board: next_board::SharedBoard = std::rc::Rc::new(std::cell::RefCell::new(f));
        let (view, cx) = cx.add_window_view(|_, cx| ThreadView::new(board, "ch_30003", cx));
        cx.simulate_resize(gpui::size(px(900.), px(900.)));
        let draw = |cx: &mut gpui::VisualTestContext| {
            cx.run_until_parked();
            cx.update(|window, cx| window.draw(cx).clear());
            cx.run_until_parked();
        };
        draw(cx);
        let code = |cx: &mut gpui::VisualTestContext| {
            view.read_with(cx, |v, _| v.ctx().runs.borrow().iter().find(|r| r.post == "post_79501" && r.text.starts_with("let a")).map(|r| r.layout.bounds()))
                .expect("the code's run, painted")
        };
        let b = code(cx);
        let from = gpui::point(b.left() + px(1.), b.top() + px(4.));
        cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
        draw(cx);
        let b = code(cx);
        let to = gpui::point(b.right() - px(1.), b.bottom() - px(4.));
        cx.simulate_mouse_move(to, Some(MouseButton::Left), Modifiers::none());
        draw(cx);
        cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
        draw(cx);
        assert_eq!(view.read_with(cx, |v, _| v.selected_text()).as_deref(), Some("let a = 1;\nlet b = 2;"));
    }

    /// VEL-101 (VEL-62): a drag across a table's cells picks the block between (TablePicks), painted behind them, and
    /// `selected_text` has it as tab-separated rows; a press on a cell with no drag picks nothing.
    #[gpui::test]
    fn a_drag_across_a_tables_cells_picks_them_and_copies_tab_separated(cx: &mut TestAppContext) {
        use gpui::{Modifiers, MouseButton, px};
        use serde_json::json;
        cx.update(|cx| next_theme::install(cx, "day"));
        let post: Post = serde_json::from_value(json!({"id": "post_79301", "channel": {"id": "ch_30003"}, "author": {"id": "mem_20805", "name": "velocity"},
            "createdAt": "2026-11-12T04:00:00Z", "blocks": [{"chart": {"type": "TYPE_TABLE", "title": "Checks",
                "data": {"columns": ["Check", "Result", "Note"], "rows": [["iOS", "pass", "ok"], ["Mac", "fail", "flaky"]]}}}]})).unwrap();
        let mut f = next_board::FixtureBoard::new();
        f.arrive(post);
        let board: next_board::SharedBoard = std::rc::Rc::new(std::cell::RefCell::new(f));
        let (view, cx) = cx.add_window_view(|_, cx| ThreadView::new(board, "ch_30003", cx));
        cx.simulate_resize(gpui::size(px(900.), px(900.)));
        let draw = |cx: &mut gpui::VisualTestContext| {
            cx.run_until_parked();
            cx.update(|window, cx| window.draw(cx).clear());
            cx.run_until_parked();
        };
        draw(cx);
        let cell = |cx: &mut gpui::VisualTestContext, r: usize, c: usize| {
            view.read_with(cx, |v, _| v.ctx().tables.borrow().get("post_79301-b0").map(|t| t.cells[r][c].center())).expect("the table painted")
        };
        // VEL-122: a table block has no card round it: its title one line flush on top, the table under it
        let (block, title) = (cx.debug_bounds("post_79301-b0-block").expect("the block"), cx.debug_bounds("post_79301-b0-title").expect("its title"));
        assert_eq!((title.top(), title.left()), (block.top(), block.left()), "no card's padding round the title");
        assert!(cell(cx, 0, 0).y > title.bottom(), "the table under its title");
        // a press alone: nothing picked
        let at = cell(cx, 1, 0);
        cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
        draw(cx);
        cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
        draw(cx);
        assert_eq!(view.read_with(cx, |v, _| v.selected_text()), None, "a press picks nothing");
        // iOS·pass to Mac·fail
        let from = cell(cx, 1, 0);
        cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
        draw(cx);
        let to = cell(cx, 2, 1);
        cx.simulate_mouse_move(to, Some(MouseButton::Left), Modifiers::none());
        draw(cx);
        cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
        draw(cx);
        assert_eq!(view.read_with(cx, |v, _| v.selected_text()).as_deref(), Some("iOS\tpass\nMac\tfail"));
        // for VoiceOver: a Table of Rows of Cells, the header's first (VEL-62)
        let tree = view.read_with(cx, |v, cx| v.fragment(cx));
        let id = |ix: usize, at| tree.nodes.iter().find(|(n, _)| n.0 == select::table_node(ix, 0, at)).map(|(_, n)| n.clone());
        let ix = view.read_with(cx, |v, _| v.posts().iter().position(|p| p.id == "post_79301")).unwrap();
        let table = id(ix, None).expect("its table's node");
        assert_eq!((table.role(), table.children().len()), (Role::Table, 3), "a header and two rows");
        let row = id(ix, Some((1, None))).expect("its first row");
        assert_eq!(row.role(), Role::Row);
        let cells: Vec<String> = row.children().iter().filter_map(|c| tree.nodes.iter().find(|(n, _)| n == c)).map(|(_, n)| n.label().unwrap_or_default().to_string()).collect();
        assert_eq!(cells, ["Check: iOS", "Result: pass", "Note: ok"], "each cell with its column, as Swift's TableCell says it");
    }

    /// VEL-101: a reaction says who put it there (its help tag, and its right-click: Reactors with their handles, not
    /// the post's menu); an open decision you decide has Other…, which asks for your own words; an extension's block
    /// draws its fallback blocks.
    #[gpui::test]
    fn who_reacted_other_and_an_extensions_fallback(cx: &mut TestAppContext) {
        use gpui::{Modifiers, MouseButton, px};
        use serde_json::json;
        cx.update(|cx| next_theme::install(cx, "day"));
        let custom: Post = serde_json::from_value(json!({"id": "post_79401", "channel": {"id": "ch_30003"}, "author": {"id": "mem_20805", "name": "velocity"},
            "createdAt": "2026-11-12T04:00:00Z", "blocks": [{"custom": {"type": "resolve.timeline", "fallback": [{"text": {"markdown": "Timeline: 3 clips"}}]}}]})).unwrap();
        let mut f = next_board::FixtureBoard::new();
        let (thread, decision) = f.first_open_decision().unwrap();
        f.arrive(custom);
        let board: next_board::SharedBoard = std::rc::Rc::new(std::cell::RefCell::new(f));
        let (view, cx) = cx.add_window_view(|_, cx| ThreadView::new(board, &thread, cx));
        let seen: Rc<std::cell::RefCell<Vec<PostEvent>>> = Rc::default();
        let s2 = seen.clone();
        view.update(cx, |v, _| v.on_event(move |e, _| s2.borrow_mut().push(e)));
        cx.simulate_resize(gpui::size(px(900.), px(2400.)));
        for _ in 0..2 {
            cx.update(|window, cx| window.draw(cx).clear());
            cx.run_until_parked();
        }
        let words: Vec<String> = view.read_with(cx, |v, _| v.ctx().text_regions().into_iter().filter(|r| r.post == "post_79401").map(|r| r.text).collect());
        assert_eq!(words, ["Timeline: 3 clips"], "the extension's fallback, drawn");
        let chip = cx.debug_bounds(Box::leak(format!("reaction {decision} ✅").into_boxed_str())).expect("its ✅").center();
        cx.simulate_mouse_down(chip, MouseButton::Right, Modifiers::none());
        cx.run_until_parked();
        let got = seen.borrow().clone();
        assert!(got.iter().any(|e| matches!(e, PostEvent::Reactors { post, who, .. } if *post == decision && who == &vec!["velocity".to_string()])), "{got:?}");
        assert!(!got.iter().any(|e| matches!(e, PostEvent::Menu { .. })), "not the post's menu");
        let key = view.read_with(cx, |v, _| {
            let p = v.posts().iter().find(|p| p.id == decision).unwrap();
            let ix = p.blocks.iter().position(|b| matches!(b.family, Some(next_board::pb::__buffa::oneof::block::Family::Ask(_)))).unwrap();
            format!("{}-b{ix}", p.id)
        });
        let other = cx.debug_bounds(Box::leak(format!("decision-other {key}").into_boxed_str())).expect("Other…").center();
        cx.simulate_click(other, Modifiers::none());
        cx.run_until_parked();
        assert!(seen.borrow().iter().any(|e| *e == PostEvent::Other { post: decision.clone() }));
    }

    /// VEL-101: a post's line, area, scatter, pie and heatmap charts draw their marks (next-trace's chart::draw, the
    /// telemetry board's), at the plot's height; they fell back to a table before. A bar keeps its bars, a table its
    /// table, and one with no rows says No data in its plot.
    #[gpui::test]
    fn a_posts_line_area_scatter_pie_and_heatmap_charts_draw_their_marks(cx: &mut TestAppContext) {
        use gpui::px;
        use serde_json::json;
        cx.update(|cx| next_theme::install(cx, "day"));
        let xy = |t: &str, rows: serde_json::Value| json!({"chart": {"type": t, "title": t,
            "data": {"columns": ["day", "runs", "size"], "rows": rows},
            "encoding": {"x": {"field": "day", "type": "FIELD_TYPE_NOMINAL"}, "y": {"field": "runs", "type": "FIELD_TYPE_QUANTITATIVE"},
                "size": {"field": "size", "type": "FIELD_TYPE_QUANTITATIVE"}}}});
        let rows = json!([["Mon", 12, 1], ["Tue", 9, 2], ["Wed", 14, 3]]);
        let kinds = ["TYPE_LINE", "TYPE_AREA", "TYPE_SCATTER", "TYPE_PIE", "TYPE_HEATMAP"];
        let mut blocks: Vec<serde_json::Value> = kinds.iter().map(|k| xy(k, rows.clone())).collect();
        blocks.push(xy("TYPE_LINE", json!([])));
        blocks.push(xy("TYPE_TABLE", rows.clone()));
        let post: Post = serde_json::from_value(json!({"id": "post_79101", "channel": {"id": "ch_30003"}, "author": {"id": "mem_20805", "name": "velocity"},
            "createdAt": "2026-11-12T04:00:00Z", "blocks": blocks})).unwrap();
        let mut f = next_board::FixtureBoard::new();
        f.arrive(post);
        let board: next_board::SharedBoard = std::rc::Rc::new(std::cell::RefCell::new(f));
        let (view, cx) = cx.add_window_view(|_, cx| ThreadView::new(board, "ch_30003", cx));
        cx.simulate_resize(gpui::size(px(900.), px(2600.)));
        for _ in 0..2 {
            cx.update(|window, cx| window.draw(cx).clear());
            cx.run_until_parked();
        }
        assert_eq!(view.read_with(cx, |v, _| v.posts().last().map(|p| p.id.clone())), Some("post_79101".into()));
        let plot = |cx: &mut gpui::VisualTestContext, i: usize| cx.debug_bounds(Box::leak(format!("post_79101-b{i}-plot").into_boxed_str()));
        for (i, k) in kinds.iter().enumerate() {
            let b = plot(cx, i).unwrap_or_else(|| panic!("{k} drew no plot"));
            assert!(b.size.height > px(150.) && b.size.width > px(150.), "{k}: a plot's room, {b:?}");
            assert_ne!(next_trace::chart::form(&serde_json::from_value(xy(k, rows.clone())["chart"].clone()).unwrap()), next_trace::chart::Form::Table, "{k}");
        }
        assert!(plot(cx, 5).is_some(), "no rows: its plot, saying No data");
        assert!(plot(cx, 6).is_none(), "a table stays a table");
    }

    /// VEL-83: an open permission card offers Approve and Not now on a Mac that can sign, and with no key to sign with
    /// says where to approve it in their place, as Swift's PermissionCard (`buttons`, on DeviceKey.available). An open
    /// session question that names no machine says its answer goes unsigned; one that names its machine and pane, or
    /// any on a Mac with no key (Swift says nothing either way), doesn't.
    #[gpui::test]
    fn a_permission_card_with_no_key_says_where_to_approve_it(cx: &mut TestAppContext) {
        use next_board::pb::Channel;
        use next_board::{Board, Counts, FixtureBoard, Group, Pane, Project, Task};
        /// the fixture, on a Mac that signs or not, with two session questions at the end of "Every block"
        struct Mac(FixtureBoard, bool);
        impl Board for Mac {
            fn me(&self) -> String { self.0.me() }
            fn counts(&self) -> Counts { self.0.counts() }
            fn projects(&self) -> Vec<Project> { self.0.projects() }
            fn channels(&self) -> Vec<Channel> { self.0.channels() }
            fn groups(&self) -> Vec<Group> { self.0.groups() }
            fn inbox(&self) -> Vec<Thread> { self.0.inbox() }
            fn needs_you(&self) -> Vec<Thread> { self.0.needs_you() }
            fn tasks(&self, project: &str) -> Vec<Task> { self.0.tasks(project) }
            fn panes(&self) -> Vec<Pane> { self.0.panes() }
            fn posts(&self, thread: &str) -> Vec<Post> {
                let mut l = self.0.posts(thread);
                let q = |id: &str, machine: serde_json::Value| -> Post {
                    serde_json::from_value(serde_json::json!({"id": id, "channel": {"id": thread}, "author": {"id": "mem_20805", "name": "velocity"},
                        "createdAt": "2026-11-07T09:00:00Z", "blocks": [{"ask": {"state": "STATE_OPEN", "asker": {"id": "mem_20805", "name": "velocity"},
                        "question": {"id": "q_4", "text": "Run it?", "options": [{"key": "1", "label": "Yes"}, {"key": "esc", "label": "No"}],
                                     "machine": machine, "pane": "w1:p2"}}}]}))
                    .unwrap()
                };
                if thread == "ch_30003" {
                    l.push(q("post_q1", serde_json::json!({"name": "mac-m4"})));
                    l.push(q("post_q2", serde_json::json!({})));
                }
                l
            }
            fn reply(&mut self, thread: &str, text: &str) -> Option<Post> { self.0.reply(thread, text) }
            fn read(&mut self, thread: &str) { self.0.read(thread) }
            fn signs(&self) -> bool { self.1 }
        }
        cx.update(|cx| next_theme::install(cx, "day"));
        for signs in [true, false] {
            let board: SharedBoard = Rc::new(std::cell::RefCell::new(Mac(FixtureBoard::new(), signs)));
            let (view, vcx) = cx.add_window_view(|_, cx| ThreadView::new(board, "ch_30003", cx));
            vcx.simulate_resize(gpui::size(px(900.), px(1600.)));
            let at = view.read_with(vcx, |v, _| v.posts().iter().position(|p| p.id == "post_70006")).expect("the fixture's open permission");
            view.update(vcx, |v, cx| v.land(at, cx));
            vcx.update(|window, cx| window.draw(cx).clear());
            let buttons: Vec<String> = view.read_with(vcx, |v, cx| {
                v.fragment(cx).nodes.into_iter().filter(|(_, n)| n.role() == Role::Button).filter_map(|(_, n)| n.label().map(str::to_string)).filter(|l| l == "Approve" || l == "Not now").collect()
            });
            let note = vcx.debug_bounds("permission-nokey post_70006-b1").is_some();
            if signs {
                // side by side, each its words on one line: not squeezed to its padding (round-o's stills: "App / rove")
                for b in ["post_70006-b1-ok", "post_70006-b1-no"] {
                    let r = vcx.debug_bounds(Box::leak(format!("ask-button {b}").into_boxed_str())).expect("drawn");
                    assert!(r.size.width > px(50.) && r.size.height < px(40.), "{b}: one line, its own width: {r:?}");
                }
                assert_eq!((buttons, note), (vec!["Approve".to_string(), "Not now".to_string()], false), "a key to sign with: its buttons");
            } else {
                assert_eq!((buttons, note), (vec![], true), "no key: the line saying where, no buttons");
            }
            // the questions, at the thread's end
            let last = view.read_with(vcx, |v, _| v.posts().len() - 1);
            view.update(vcx, |v, cx| v.land(last, cx));
            vcx.update(|window, cx| window.draw(cx).clear());
            let named = vcx.debug_bounds("question-unsigned post_q1-b0").is_some();
            let unnamed = vcx.debug_bounds("question-unsigned post_q2-b0").is_some();
            assert_eq!((named, unnamed), (false, signs), "unsigned said only for the one with no machine, on a Mac that signs");
        }
    }

    /// MB-1206: a post being written is a dimmed row after the posts, no post to the keys, the pointer or the tree. The
    /// post it becomes takes its place in one draw, exactly where the row was, and one opened with Show more stays open.
    #[gpui::test]
    fn a_draft_is_a_row_and_its_post_takes_its_place(cx: &mut TestAppContext) {
        use next_board::pb::Channel;
        use next_board::{Board, Counts, Draft, FixtureBoard, Group, Pane, Project, Task};
        /// the fixture, with what's being written, and the posts that came after it
        type Said = Rc<std::cell::RefCell<(Vec<Draft>, Vec<Post>)>>;
        struct Writing(FixtureBoard, Said);
        impl Board for Writing {
            fn me(&self) -> String { self.0.me() }
            fn counts(&self) -> Counts { self.0.counts() }
            fn projects(&self) -> Vec<Project> { self.0.projects() }
            fn channels(&self) -> Vec<Channel> { self.0.channels() }
            fn groups(&self) -> Vec<Group> { self.0.groups() }
            fn inbox(&self) -> Vec<Thread> { self.0.inbox() }
            fn needs_you(&self) -> Vec<Thread> { self.0.needs_you() }
            fn tasks(&self, project: &str) -> Vec<Task> { self.0.tasks(project) }
            fn panes(&self) -> Vec<Pane> { self.0.panes() }
            fn posts(&self, thread: &str) -> Vec<Post> { [self.0.posts(thread), self.1.borrow().1.clone()].concat() }
            fn drafts(&self, _: &str, _: Option<&str>) -> Vec<Draft> { self.1.borrow().0.clone() }
            fn reply(&mut self, thread: &str, text: &str) -> Option<Post> { self.0.reply(thread, text) }
            fn read(&mut self, thread: &str) { self.0.read(thread) }
        }
        cx.update(|cx| next_theme::install(cx, "day"));
        let said: Said = Default::default();
        let board: SharedBoard = Rc::new(std::cell::RefCell::new(Writing(FixtureBoard::new(), said.clone())));
        let n = board.borrow().posts("ch_28818").len();
        let author = board.borrow().posts("ch_28818")[0].author.clone();
        let post = |id: &str, words: &str| {
            let mut p = Post { id: id.into(), author: author.clone(), ..Default::default() };
            p.created_at.get_or_insert_default().seconds = fmt::now();
            let text = next_board::pb::Text { markdown: words.into(), ..Default::default() };
            p.blocks = vec![next_board::pb::Block { family: Some(text.into()), ..Default::default() }];
            p
        };
        let (view, cx) = cx.add_window_view(|_, cx| ThreadView::new(board, "ch_28818", cx));
        cx.simulate_resize(gpui::size(px(900.), px(800.)));
        let row = |cx: &mut gpui::VisualTestContext, ix: usize| {
            view.update(cx, |v, cx| v.reload_quiet(cx));
            cx.update(|window, cx| window.draw(cx).clear());
            cx.update(|window, cx| window.draw(cx).clear());
            view.read_with(cx, |v, _| (v.ctx.rects.borrow().get(&post::base_of(ix)).copied(), v.list_viewport()))
        };
        assert_eq!(row(cx, n).0, None);
        let mut last = px(0.);
        let long = (0..14).map(|i| format!("Line {i} of it.")).collect::<Vec<_>>().join("\n\n");
        for words in ["Two runs", "Two runs, both fine.\n\nThe second took **3 s**.", &long] {
            said.borrow_mut().0 = vec![Draft { post: post("draft_run_1_toolu_1", words), became: None }];
            let (r, vp) = row(cx, n);
            let r = r.expect("its row is drawn");
            assert!(r.size.height > last && r.bottom() <= vp.bottom() + px(0.5), "it grows, and the list follows it: {r:?} in {vp:?}");
            last = r.size.height;
        }
        view.read_with(cx, |v, cx| {
            assert_eq!(v.posts().len(), n, "not a post");
            assert!(!v.ctx.seen.borrow().values().any(|ix| *ix == n), "nor a row to the pointer or the tree");
            let _ = v.fragment(cx);
        });
        view.update(cx, |v, cx| v.select(Some(n), cx));
        assert_eq!(view.read_with(cx, |v, _| v.selected()), None, "nor to the keys");
        // opened with Show more, then posted: the event comes with its end
        cx.update(|_, cx| fold::toggle(cx, "draft_run_1_toolu_1"));
        said.borrow_mut().0[0].became = Some("post_9".into());
        let (was, _) = row(cx, n);
        assert!(was.unwrap().size.height > last, "open: taller");
        said.borrow_mut().1 = vec![post("post_9", &long)];
        assert_eq!(row(cx, n).0, was, "the post is exactly where its row was");
        view.read_with(cx, |v, _| assert_eq!((v.posts().len(), v.rows()), (n + 1, n + 1)));
        // scrolled up, what's written below moves nothing
        said.borrow_mut().0 = vec![Draft { post: post("draft_run_1_toolu_2", "More"), became: None }];
        view.update(cx, |v, cx| v.land(3, cx));
        let up = row(cx, 3).0;
        said.borrow_mut().0[0].post = post("draft_run_1_toolu_2", &long);
        assert_eq!(row(cx, 3).0, up);
    }

    /// VEL-226: a thread opened before its members came (a live board's first page and ListMembers land about a second
    /// after the open) shows their names and faces once they're in, without opening it again; the view's ctx (its
    /// pictures, selection, seen) is the same one. A ctx that kept the members it read at the open said "J" for james.
    #[gpui::test]
    fn members_that_land_after_the_open_are_used(cx: &mut TestAppContext) {
        use next_board::pb::Channel;
        use next_board::{Board, Counts, FixtureBoard, Group, Linked, Pane, Project, Task};
        /// the fixture, its members not in until `landed`
        struct Late(FixtureBoard, Rc<std::cell::Cell<bool>>);
        impl Board for Late {
            fn me(&self) -> String { self.0.me() }
            fn counts(&self) -> Counts { self.0.counts() }
            fn projects(&self) -> Vec<Project> { self.0.projects() }
            fn channels(&self) -> Vec<Channel> { self.0.channels() }
            fn groups(&self) -> Vec<Group> { self.0.groups() }
            fn inbox(&self) -> Vec<Thread> { self.0.inbox() }
            fn needs_you(&self) -> Vec<Thread> { self.0.needs_you() }
            fn tasks(&self, project: &str) -> Vec<Task> { self.0.tasks(project) }
            fn panes(&self) -> Vec<Pane> { self.0.panes() }
            fn posts(&self, thread: &str) -> Vec<Post> { self.0.posts(thread) }
            fn reply(&mut self, thread: &str, text: &str) -> Option<Post> { self.0.reply(thread, text) }
            fn read(&mut self, thread: &str) { self.0.read(thread) }
            fn linked(&self, thread: &str) -> Linked { if self.1.get() { self.0.linked(thread) } else { Linked::default() } }
        }
        cx.update(|cx| next_theme::install(cx, "day"));
        let landed = Rc::new(std::cell::Cell::new(false));
        let board: SharedBoard = Rc::new(std::cell::RefCell::new(Late(FixtureBoard::new(), landed.clone())));
        let (view, vcx) = cx.add_window_view(|_, cx| ThreadView::new(board, "ch_30003", cx));
        vcx.simulate_resize(gpui::size(px(900.), px(1600.)));
        vcx.update(|window, cx| window.draw(cx).clear());
        let ctx = view.read_with(vcx, |v, _| v.ctx().clone());
        assert_eq!(ctx.member_handle("mem_20805", "mem_20805"), "mem_20805", "not in yet: no handle for the face");
        view.update(vcx, |v, cx| v.select(Some(1), cx));
        landed.set(true);
        view.update(vcx, |v, cx| v.reload_quiet(cx));
        vcx.update(|window, cx| window.draw(cx).clear());
        let after = view.read_with(vcx, |v, _| v.ctx().clone());
        assert!(Rc::ptr_eq(&ctx, &after), "the same ctx: its pictures and the rest kept");
        assert_eq!(after.member_handle("mem_20805", "mem_20805"), "velocity", "in now: the face is theirs");
        assert!(after.member_is_agent("mem_20805"), "an agent's square, not a person's circle");
        assert_eq!(view.read_with(vcx, |v, _| v.selected()), Some(1), "the selection kept");
    }

    /// VEL-97 (James, thread 1018 [52270]: "cards show up as very long"): a permission's rule wraps inside its card, at
    /// most 6 lines, as Swift's PermissionCard (`Text(p.rule)`, lineLimit 6). A rule drawn as a code card's one line, or
    /// one that never stops wrapping, fails.
    #[gpui::test]
    fn a_long_permission_rule_wraps_inside_its_card(cx: &mut TestAppContext) {
        use next_board::pb::Channel;
        use next_board::{Board, Counts, FixtureBoard, Group, Pane, Project, Task};
        // skillgpt's card in thread 49759 [52165], and one three times as long
        const RULE: &str = "Allow Codex agents on mac-m4 to reach github.com and api.github.com for authorized feature-branch pushes and creating or updating draft pull requests; no main or beta pushes, merges, or deployments without separate authorization.";
        const WHY: &str = "SKILL-123: local commit 36f86dcb is ready. gh cannot connect to api.github.com, and the authorized feature-branch push failed before reaching GitHub: Could not resolve host github.com. Network access is needed to open the requested draft PR.";
        struct Long(FixtureBoard);
        impl Board for Long {
            fn me(&self) -> String { self.0.me() }
            fn counts(&self) -> Counts { self.0.counts() }
            fn projects(&self) -> Vec<Project> { self.0.projects() }
            fn channels(&self) -> Vec<Channel> { self.0.channels() }
            fn groups(&self) -> Vec<Group> { self.0.groups() }
            fn inbox(&self) -> Vec<Thread> { self.0.inbox() }
            fn needs_you(&self) -> Vec<Thread> { self.0.needs_you() }
            fn tasks(&self, project: &str) -> Vec<Task> { self.0.tasks(project) }
            fn panes(&self) -> Vec<Pane> { self.0.panes() }
            fn posts(&self, thread: &str) -> Vec<Post> {
                let mut l = self.0.posts(thread);
                let ask = |id: &str, rule: String| -> Post {
                    serde_json::from_value(serde_json::json!({"id": id, "channel": {"id": thread}, "author": {"id": "mem_21211", "name": "skillgpt"},
                        "createdAt": "2026-11-11T23:03:48Z", "blocks": [{"ask": {"state": "STATE_OPEN", "asker": {"id": "mem_21211", "name": "skillgpt"},
                        "permission": {"id": "perm_99", "rule": rule, "list": "autoMode.allow", "file": "~/.claude/settings.json",
                                       "machine": {"id": "machine_1", "name": "mac-m4"}, "why": WHY}}}]}))
                    .unwrap()
                };
                if thread == "ch_30003" {
                    l.push(ask("post_long", RULE.to_string()));
                    l.push(ask("post_longer", [RULE; 3].join(" ")));
                }
                l
            }
            fn reply(&mut self, thread: &str, text: &str) -> Option<Post> { self.0.reply(thread, text) }
            fn read(&mut self, thread: &str) { self.0.read(thread) }
            fn signs(&self) -> bool { true }
        }
        cx.update(|cx| next_theme::install(cx, "day"));
        let board: SharedBoard = Rc::new(std::cell::RefCell::new(Long(FixtureBoard::new())));
        let (view, vcx) = cx.add_window_view(|_, cx| ThreadView::new(board, "ch_30003", cx));
        vcx.simulate_resize(gpui::size(px(900.), px(1600.)));
        // a line of the rule: Callout (13 pt) at 1.45, as code_text sets it; the box's padding is 6 pt above and below
        let line = 13. * 1.45;
        for (post, lines) in [("post_long", 2.0..=6.0), ("post_longer", 6.0..=6.0)] {
            let at = view.read_with(vcx, |v, _| v.posts().iter().position(|p| p.id == post)).expect("the permission post");
            view.update(vcx, |v, cx| v.land(at, cx));
            vcx.update(|window, cx| window.draw(cx).clear());
            let r = vcx.debug_bounds(Box::leak(format!("permission-rule {post}-b0").into_boxed_str())).expect("the rule's box is drawn");
            let drawn = (f32::from(r.size.height) - 12.) / line;
            assert!(r.size.width <= px(36. * 16.), "{post}: within the card's 36 rem: {r:?}");
            assert!(drawn > lines.start() - 0.5 && drawn < lines.end() + 0.5, "{post}: wrapped to {lines:?} lines, drew {drawn:.1}: {r:?}");
        }
    }

    /// The fixture's pictures post (post_70008: three pictures in a grid, then two files alone in their blocks) landed
    /// at in a window `width` wide, drawn; `bounds` reads what it drew by its debug selector.
    fn pictures_post(cx: &mut TestAppContext, width: f32) -> &mut gpui::VisualTestContext {
        let board = next_board::fixture();
        let (view, vcx) = cx.add_window_view(|_, cx| ThreadView::new(board, "ch_30003", cx));
        vcx.simulate_resize(gpui::size(gpui::px(width), gpui::px(1600.)));
        let at = view.read_with(vcx, |v, _| v.posts().iter().position(|p| p.id == "post_70008")).expect("the pictures post");
        view.update(vcx, |v, cx| v.land(at, cx));
        vcx.update(|window, cx| window.draw(cx).clear());
        vcx
    }

    fn bounds(vcx: &mut gpui::VisualTestContext, selector: String) -> gpui::Bounds<gpui::Pixels> {
        let at: &'static str = Box::leak(selector.into_boxed_str());
        vcx.debug_bounds(at).unwrap_or_else(|| panic!("{at} is drawn"))
    }

    /// VEL-114: a file alone in its block ends at its name's bar: the card's edge stops at the bar's rounded foot, in a
    /// post wider than the card's 420 pt and in one narrower. Its height was measured at the post's full width (taffy
    /// takes an item's `w_full` there without its `max_w`), so a picture's box, sized from the width, made the card
    /// taller than it drew: its edge ran on below the bar, two lines down an empty box.
    #[gpui::test]
    fn a_files_card_ends_at_its_names_bar(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "day"));
        for width in [900., 340.] {
            let vcx = pictures_post(cx, width);
            for block in [2, 3] {
                let card = bounds(vcx, format!("file-card post_70008-f{block}-0"));
                let bar = bounds(vcx, format!("file-bar post_70008-f{block}-0"));
                assert!(card.size.width <= gpui::px(420.5), "{width} pt window, block {block}: at most 420 pt wide: {card:?}");
                // the card's 1 pt edge under its bar, and nothing more
                let below = f32::from(card.bottom() - bar.bottom());
                assert!((-0.5..=1.5).contains(&below), "{width} pt window, block {block}: the card {card:?} ends {below} pt under its bar {bar:?}");
            }
        }
    }

    /// VEL-114: a post's row of pictures fits its panel. In a wide one each tile is Swift's 118 pt; in a narrow one they
    /// shrink alike, a quarter of the row each (a short row is as wide as a full one), square, the last inside the grid's
    /// edge. Fixed at 118 pt, the third ran past a narrow panel's edge and was cut off there.
    #[gpui::test]
    fn a_narrow_panel_shrinks_a_posts_tiles_to_fit(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "day"));
        for width in [900., 340.] {
            let vcx = pictures_post(cx, width);
            let grid = bounds(vcx, "file-grid post_70008-f1".into());
            let tiles: Vec<_> = (0..3).map(|i| bounds(vcx, format!("file-tile post_70008-f1-{i}"))).collect();
            let side = f32::from(tiles[0].size.width);
            for (i, t) in tiles.iter().enumerate() {
                let (w, h) = (f32::from(t.size.width), f32::from(t.size.height));
                // square to a device pixel (0.5 pt at 2x): taffy rounds a box's top and bottom each to a pixel, so a tile
                // whose top sits on a half pixel can come out one pixel taller than wide
                assert!((w - side).abs() < 0.5 && (w - h).abs() <= 0.5, "{width} pt window: tile {i} {t:?} is square and as big as the first ({side})");
                assert!(t.right() <= grid.right() + gpui::px(0.5), "{width} pt window: tile {i} {t:?} is inside the grid {grid:?}");
            }
            let room = (f32::from(grid.size.width) - 3. * 4.) / 4.;
            assert!(room > 0., "{width} pt window: the grid has room: {grid:?}");
            assert!((side - room.min(118.)).abs() < 0.5, "{width} pt window: a tile is 118 pt or a quarter of the row ({room:.1}): {side}");
            if width < 400. {
                assert!(side < 118., "{width} pt window: the grid ({grid:?}) is too narrow for four 118 pt tiles, so they shrink: {side}");
            }
        }
    }

    /// VEL-61: a frame builds the posts it shows, never the thread. Opening a 1,000-post thread (a click), or a jump to
    /// its middle or its oldest, builds those on screen and may also build, once, the posts in the list's 600 pt overdraw
    /// around them, to measure them. Opened at the newest, that is the overdraw above it: VEL-122 drew the bench thread's
    /// 20-row table block as PostTable, 755 pt where the old grid took 1,260, so that post no longer fills the 600 pt
    /// alone and the list builds the posts above it too (measured: 4, allowed: 8, as for a jump). Drawn again, exactly
    /// those on screen. A view that built every post, a list told to measure all, or a much bigger overdraw fails.
    #[gpui::test]
    fn a_1000_post_thread_builds_only_the_posts_in_view(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "day"));
        let board = next_board::bench_fixture(1000);
        let (view, cx) = cx.add_window_view(|_, cx| ThreadView::new(board, "ch_28818", cx));
        cx.simulate_resize(gpui::size(px(900.), px(800.)));
        // `act` draws its own frame (GPUI's test platform draws a window as an update's effects flush): what it built,
        // against the posts it put on screen, with `more` allowed besides
        let frame = |cx: &mut gpui::VisualTestContext, near: usize, more: usize, at: &str, act: &dyn Fn(&mut gpui::VisualTestContext)| {
            let _ = gpui::frame_stats::take_renders();
            act(cx);
            let built = gpui::frame_stats::take_renders().into_iter().find(|(n, _)| *n == "posts: item built").map_or(0, |(_, c)| c as usize);
            view.read_with(cx, |v, _| {
                assert_eq!(v.posts().len(), 1000);
                let viewport = v.list_viewport();
                let rects = v.ctx().rects.borrow();
                let seen = v.ctx().seen.borrow();
                let in_view = seen.keys().filter(|b| rects.get(b).is_some_and(|r| r.intersects(&viewport))).count();
                assert!(built > 0 && in_view > 0, "{at}: the frame drew posts ({built} built, {in_view} on screen)");
                assert!(built <= in_view + more, "{at}: {built} posts built for {in_view} on screen");
                let far: Vec<usize> = seen.values().copied().filter(|i| i.abs_diff(near) > 12).collect();
                assert!(far.is_empty(), "{at}: posts built far from the ones shown: {far:?}");
            });
        };
        frame(cx, 999, 8, "opened at the newest", &|cx| view.update(cx, |v, cx| v.open("ch_28818", cx)));
        frame(cx, 999, 0, "the newest drawn again", &|cx| cx.update(|window, cx| window.draw(cx).clear()));
        frame(cx, 500, 8, "a jump to the middle", &|cx| view.update(cx, |v, cx| v.land(500, cx)));
        frame(cx, 500, 0, "the middle drawn again", &|cx| cx.update(|window, cx| window.draw(cx).clear()));
        frame(cx, 0, 8, "a jump to the oldest", &|cx| view.update(cx, |v, cx| v.land(0, cx)));
        frame(cx, 0, 0, "the oldest drawn again", &|cx| cx.update(|window, cx| window.draw(cx).clear()));
    }

    /// VEL-73: a thread at its newest, as every thread opens, hovers the post under the pointer before any scroll: a
    /// thread of one post that can't scroll (James's scratch thread) and the last posts of a long one. Following its end,
    /// the list keeps no top of its own (its top reads as its end), and the rows were looked for from there, so none was
    /// found until a scroll gave the list a top; hover, and the quick reactions with it, came only after a scroll.
    #[gpui::test]
    fn at_the_newest_the_post_under_the_pointer_is_hovered_without_a_scroll(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "day"));
        for n in [1usize, 300] {
            let board = next_board::bench_fixture(n);
            let (view, vcx) = cx.add_window_view(|_, cx| ThreadView::new(board, "ch_28818", cx));
            vcx.simulate_resize(gpui::size(px(900.), px(800.)));
            vcx.update(|window, cx| window.draw(cx).clear());
            view.read_with(vcx, |v, _| {
                assert_eq!(v.posts().len(), n);
                assert!(v.list.logical_scroll_top().item_ix >= v.list.item_count(), "{n} posts: following the newest");
            });
            // the newest post, and (in the long thread) two above it, at the middle of where each was drawn
            for ix in [n - 1, n.saturating_sub(3)] {
                let drawn = view.read_with(vcx, |v, _| v.ctx.rects.borrow().get(&post::base_of(ix)).copied());
                let drawn = drawn.unwrap_or_else(|| panic!("{n} posts: post {ix} is drawn"));
                let (row, id) = view.read_with(vcx, |v, _| (v.hover_row(drawn.center()), v.posts()[ix].id.clone()));
                let row = row.unwrap_or_else(|| panic!("{n} posts: post {ix} hovered at {:?}", drawn.center()));
                assert_eq!((row.ix, row.post.as_str()), (ix, id.as_str()), "{n} posts: the post under the pointer");
                // the highlight and its quick reactions sit on the post's row: all of it (with its day line over it, when
                // it's a day's first), ending where it ends
                let b = row.bounds;
                assert!(
                    b.top() <= drawn.top() && (b.bottom(), b.left(), b.right()) == (drawn.bottom(), drawn.left(), drawn.right()),
                    "{n} posts: post {ix}'s hover {b:?} is on it, drawn at {drawn:?}"
                );
            }
            // off the posts: none
            let row = view.read_with(vcx, |v, _| v.hover_row(gpui::point(px(-5.), px(-5.))));
            assert_eq!(row, None, "{n} posts: off the list");
        }
    }

    /// A thread at its newest (as every thread opens), a post selected there (↑ into the posts selects the newest, then
    /// k, a VoiceOver focus) stays where it's drawn: the list goes on following its end and nothing scrolls.
    /// `scroll_to_reveal_item` puts the post at the list's top for a moment, as the list's end reads as its top; the
    /// next layout fills up from there and follows the end again. All that moves is a post with tasks or links: its
    /// chips show while it's selected, and their line stands 1.5 pt taller than its name's, so it and the posts above
    /// it go up by that.
    #[gpui::test]
    fn at_the_newest_selecting_a_post_on_screen_leaves_the_list_where_it_is(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "day"));
        let n = 300;
        let board = next_board::bench_fixture(n);
        let (view, cx) = cx.add_window_view(|_, cx| ThreadView::new(board, "ch_28818", cx));
        cx.simulate_resize(gpui::size(px(900.), px(800.)));
        let draw = |cx: &mut gpui::VisualTestContext| cx.update(|window, cx| window.draw(cx).clear());
        let drawn = |cx: &mut gpui::VisualTestContext| {
            view.read_with(cx, |v, _| {
                let viewport = v.list_viewport();
                let rects = v.ctx.rects.borrow();
                // the posts on screen, all of each, and where each is
                (n - 12..n)
                    .filter_map(|ix| rects.get(&post::base_of(ix)).map(|r| (ix, *r)))
                    .filter(|(_, r)| r.top() >= viewport.top() && r.bottom() <= viewport.bottom())
                    .collect::<Vec<_>>()
            })
        };
        let following = |cx: &mut gpui::VisualTestContext| view.read_with(cx, |v, _| v.list.logical_scroll_top().item_ix >= v.list.item_count());
        draw(cx);
        assert!(following(cx), "opened at the newest");
        let before = drawn(cx);
        assert!(before.len() >= 3, "a few whole posts on screen: {before:?}");
        // the newest, then the highest post wholly on screen, then one between
        let (top, _) = before[0];
        for ix in [n - 1, top, n - 2] {
            view.update(cx, |v, cx| v.select(Some(ix), cx));
            draw(cx);
            draw(cx);
            assert_eq!(view.read_with(cx, |v, _| v.selected()), Some(ix));
            assert!(following(cx), "post {ix} selected: still following the newest");
            let after = drawn(cx);
            let at = |ix: usize| after.iter().find(|(i, _)| *i == ix).map(|(_, r)| *r).unwrap_or_else(|| panic!("post {ix} still wholly on screen: {after:?}"));
            // selected, a post shows its tasks and links beside its name (MessageViews.swift:274, as Swift's does on
            // hover too): their line can stand a little taller than the name's, and that is all that may move
            let (was, now) = (before.iter().find(|(i, _)| *i == ix).unwrap().1, at(ix));
            let grew = now.size.height - was.size.height;
            let chips = view.read_with(cx, |v, _| !v.posts()[ix].tasks.is_empty() || !v.posts()[ix].links.is_empty());
            assert!(grew >= px(0.) && grew < px(if chips { 2. } else { 0.01 }), "post {ix} selected grew {grew:?} (chips: {chips})");
            assert_eq!(now.bottom(), was.bottom(), "post {ix} selected: its foot where it was");
            for &(j, r) in &before {
                let moved = if j < ix { r.top() - grew } else { r.top() };
                if j != ix {
                    assert_eq!((at(j).top(), at(j).size), (moved, r.size), "post {ix} selected: post {j} where it was");
                }
            }
        }
    }

    /// VEL-180: far up a long thread (a link landed on an old post), selecting the newest (G) shows it, as selecting any
    /// post does. `scroll_to_reveal_item` counts a row not drawn yet as no height, so past the rows between, never drawn
    /// since the thread opened, it stopped short and the post stayed below the posts.
    #[gpui::test]
    fn far_up_a_long_thread_selecting_the_newest_shows_it(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "day"));
        let n = 300;
        let board = next_board::bench_fixture(n);
        let (view, cx) = cx.add_window_view(|_, cx| ThreadView::new(board.clone(), "ch_28818", cx));
        cx.simulate_resize(gpui::size(px(900.), px(800.)));
        let draw = |cx: &mut gpui::VisualTestContext| cx.update(|window, cx| window.draw(cx).clear());
        let shown = |cx: &mut gpui::VisualTestContext, ix: usize| {
            view.read_with(cx, |v, _| {
                let viewport = v.list_viewport();
                let r = v.ctx.rects.borrow().get(&post::base_of(ix)).copied();
                (r.is_some_and(|r| r.intersects(&viewport)), r, viewport)
            })
        };
        draw(cx);
        // post 100: its rects' key (`post::base_of`, which wraps) isn't any of the newest posts'
        view.update(cx, |v, cx| v.land(100, cx));
        draw(cx);
        draw(cx);
        assert!(shown(cx, 100).0, "landed on post 100: {:?}", shown(cx, 100));
        // and a post that came while you were up there, never drawn: G to it
        board.borrow_mut().send("ch_28818", next_board::Outgoing { text: "the newest, never drawn".into(), ..Default::default() }).unwrap();
        view.update(cx, |v, cx| v.reload_quiet(cx));
        draw(cx);
        draw(cx);
        assert_eq!(view.read_with(cx, |v, _| v.posts().len()), n + 1, "the new post in");
        assert!(shown(cx, 100).0, "still on post 100 as it came: {:?}", shown(cx, 100));
        for ix in [n, n - 1, 100] {
            view.update(cx, |v, cx| v.select(Some(ix), cx));
            draw(cx);
            draw(cx);
            assert_eq!(view.read_with(cx, |v, _| v.selected()), Some(ix));
            let (whole, r, viewport) = shown(cx, ix);
            assert!(whole, "post {ix} selected: on screen in the posts, drawn at {r:?}, posts at {viewport:?}");
        }
    }

    /// VEL-180: j from the lowest post on screen creeps down one post, the new one at the foot of the posts, as it did
    /// before `reveal` (the row below the screen is drawn in the list's overdraw, so it isn't "not drawn"); a jump far
    /// down past rows never drawn (a quote's go-to) puts its post at the top, and G the newest at the foot.
    #[gpui::test]
    fn j_past_the_foot_creeps_down_a_post_and_a_far_jump_puts_it_at_the_top(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "day"));
        let n = 300;
        let board = next_board::bench_fixture(n);
        let (view, cx) = cx.add_window_view(|_, cx| ThreadView::new(board, "ch_28818", cx));
        cx.simulate_resize(gpui::size(px(900.), px(800.)));
        let draw = |cx: &mut gpui::VisualTestContext| {
            cx.update(|window, cx| window.draw(cx).clear());
            cx.update(|window, cx| window.draw(cx).clear());
        };
        let rect = |cx: &mut gpui::VisualTestContext, ix: usize| {
            view.read_with(cx, |v, _| (v.ctx.rects.borrow().get(&post::base_of(ix)).copied(), v.list_viewport()))
        };
        let select = |cx: &mut gpui::VisualTestContext, ix: usize| {
            view.update(cx, |v, cx| v.select(Some(ix), cx));
            draw(cx);
            assert_eq!(view.read_with(cx, |v, _| v.selected()), Some(ix));
        };
        draw(cx);
        view.update(cx, |v, cx| v.land(100, cx));
        draw(cx);
        // the lowest post wholly on screen, selected: nothing moves
        let foot = (100..140)
            .filter(|&ix| rect(cx, ix).0.is_some_and(|r| { let vp = rect(cx, ix).1; r.top() >= vp.top() && r.bottom() <= vp.bottom() }))
            .max()
            .expect("posts on screen after landing on 100");
        select(cx, foot);
        // j, five times: each new post comes up from below to the foot, the one before still on screen above it
        for ix in foot + 1..foot + 6 {
            let top_was = view.read_with(cx, |v, _| v.list.logical_scroll_top());
            select(cx, ix);
            let (r, vp) = rect(cx, ix);
            let r = r.unwrap_or_else(|| panic!("post {ix} drawn"));
            let top = view.read_with(cx, |v, _| v.list.logical_scroll_top());
            // selected, a post's tasks and links line can stand up to 2 px taller than its name's (see
            // at_the_newest_selecting_a_post_on_screen_leaves_the_list_where_it_is): the reveal measured it before
            let chips = view.read_with(cx, |v, _| !v.posts()[ix].tasks.is_empty() || !v.posts()[ix].links.is_empty());
            let grew = px(if chips { 2. } else { 0.5 });
            assert!(r.top() > vp.top() && r.bottom() <= vp.bottom() + grew, "j to post {ix}: wholly on screen (chips: {chips}), not at the top: {r:?} in {vp:?}");
            assert!(vp.bottom() - r.bottom() < px(24.), "j to post {ix}: at the foot of the posts: {r:?} in {vp:?}");
            // the post you were on is still in view above it (the list's own bounds: rects keep where a post was last drawn)
            let was = view.read_with(cx, |v, _| v.list.bounds_for_item(ix - 1));
            assert!(was.is_some_and(|b| b.intersects(&vp) && b.bottom() <= r.top() + px(0.5)), "j to post {ix}: crept down, post {} still above it: {was:?} in {vp:?}, top {top_was:?} → {top:?}", ix - 1);
        }
        // a quote's go-to, far down past rows never drawn: its post at the top of the posts
        select(cx, 250);
        // its row at the top, as a link's jump (`land`) puts it: the row, as the list has it (a day line or the row's
        // own spacing can stand above the post's card)
        let (row, top, vp) = view.read_with(cx, |v, _| (v.list.bounds_for_item(250), v.list.logical_scroll_top(), v.list_viewport()));
        assert_eq!((top.item_ix, top.offset_in_item), (250, px(0.)), "far jump to post 250: its row the list's top");
        assert!(row.is_some_and(|b| (b.top() - vp.top()).abs() < px(1.)), "far jump to post 250: at the top of the posts: {row:?} in {vp:?}");
        assert!(rect(cx, 250).0.is_some_and(|r| r.intersects(&vp)), "post 250 drawn in the posts");
        // and back up far, then G: the newest wholly on screen at the foot (the list ends there)
        select(cx, foot);
        select(cx, n - 1);
        let (r, vp) = rect(cx, n - 1);
        let r = r.expect("the newest drawn");
        assert!(r.top() >= vp.top() && r.bottom() <= vp.bottom() + px(0.5), "G: the newest wholly on screen: {r:?} in {vp:?}");
    }

    /// VEL-64: scrolled up in a thread, the board changing (anything: a live board reloads the thread on every event)
    /// keeps the post at the top where it was, a new post below included; at the newest, a new post is followed. Every
    /// reload once put the list back at its newest, so scrolling up was pulled down again.
    #[gpui::test]
    fn scrolled_up_the_board_changing_keeps_your_place_and_at_the_newest_a_new_post_is_followed(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "day"));
        let board = next_board::bench_fixture(300);
        let (view, cx) = cx.add_window_view(|_, cx| ThreadView::new(board.clone(), "ch_28818", cx));
        cx.simulate_resize(gpui::size(px(900.), px(800.)));
        let draw = |cx: &mut gpui::VisualTestContext| cx.update(|window, cx| window.draw(cx).clear());
        let top = |cx: &mut gpui::VisualTestContext| {
            view.read_with(cx, |v, _| {
                let t = v.list.logical_scroll_top();
                (v.posts().get(t.item_ix).map(|p| p.id.clone()), t.offset_in_item)
            })
        };
        let send = |text: &str| {
            board.borrow_mut().send("ch_28818", next_board::Outgoing { text: text.into(), ..Default::default() }).unwrap();
        };
        draw(cx);
        // scrolled up, as a wheel does: from the newest, more than the posts' height (708 pt here), or the list's end
        // still shows and it goes on following it
        view.update(cx, |v, cx| v.scroll_by(px(-1000.), cx));
        draw(cx);
        let was = top(cx);
        assert!(was.0.is_some(), "scrolled up: a post at the top");
        view.update(cx, |v, cx| v.select(Some(290), cx));
        let selected = view.read_with(cx, |v, _| v.posts()[290].id.clone());
        draw(cx);
        let was = top(cx);
        // a change elsewhere on the board, then a new post here
        view.update(cx, |v, cx| v.reload_quiet(cx));
        draw(cx);
        assert_eq!(top(cx), was, "a change elsewhere");
        send("below you");
        view.update(cx, |v, cx| v.reload_quiet(cx));
        draw(cx);
        assert_eq!(top(cx), was, "a new post below");
        view.read_with(cx, |v, _| assert_eq!(v.selected().map(|i| v.posts()[i].id.clone()), Some(selected.clone()), "still selected"));
        // back at the newest, a new post is followed
        view.update(cx, |v, cx| v.jump_to_latest(cx));
        draw(cx);
        send("the newest");
        view.update(cx, |v, cx| v.reload_quiet(cx));
        draw(cx);
        view.read_with(cx, |v, _| {
            assert_eq!(v.posts().len(), 302);
            assert!(v.list.logical_scroll_top().item_ix >= v.list.item_count(), "following the newest");
        });
    }

    /// The header's where-line says the channel's number and counts (its name is the title over it), after its topic
    /// when it has one.
    #[gpui::test]
    fn the_where_line_says_the_topic_then_the_channels_number(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "day"));
        let mut fixture = next_board::FixtureBoard::new();
        let made = next_board::Board::create_channel(&mut fixture, "Launch plan", Some("Getting it out")).unwrap().id;
        let board: SharedBoard = std::rc::Rc::new(std::cell::RefCell::new(fixture));
        let (view, cx) = cx.add_window_view(|_, cx| ThreadView::new(board.clone(), "ch_28818", cx));
        view.read_with(cx, |v, _| {
            assert_eq!(v.where_line(), format!("Channel 28818 · {} posts · 6 files", v.posts().len()), "no topic: nothing before it")
        });
        let (view, cx) = cx.add_window_view(|_, cx| ThreadView::new(board, &made, cx));
        view.read_with(cx, |v, _| {
            assert_eq!(v.where_line(), format!("Getting it out · Channel {} · 0 posts", made.trim_start_matches("ch_")))
        });
    }

    /// VEL-64: a thread whose posts are still coming says "Loading posts…", in the window and to VoiceOver, rather than
    /// showing an empty list; with some here and older ones coming, its count says so; all here, it's quiet again.
    #[gpui::test]
    fn a_thread_whose_posts_are_coming_says_its_loading(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "day"));
        let fixture = std::rc::Rc::new(std::cell::RefCell::new(next_board::FixtureBoard::new()));
        fixture.borrow_mut().posts_coming = vec!["ch_new".into(), "ch_30003".into()];
        let board: SharedBoard = fixture.clone();
        let (view, cx) = cx.add_window_view(|_, cx| ThreadView::new(board, "ch_new", cx));
        cx.update(|window, cx| window.draw(cx).clear());
        view.read_with(cx, |v, _| assert_eq!(v.loading_word(), Some("loading posts…"), "a panel's bar says so too (VEL-75)"));
        view.read_with(cx, |v, cx| {
            assert_eq!(v.loading_line(), Some("Loading posts…"));
            let f = v.fragment(cx);
            let (_, list) = f.nodes.iter().find(|(id, _)| id.0 == A_ROOT).unwrap();
            assert!(list.label().is_some_and(|l| l.ends_with(": Loading posts…")), "{:?}", list.label());
        });
        view.update(cx, |v, cx| v.open("ch_30003", cx));
        view.read_with(cx, |v, _| {
            assert_eq!(v.loading_line(), None, "some posts here");
            assert!(v.where_line().contains(" · loading older…"), "{}", v.where_line());
            // a panel's bar: the pieces without it, and its word apart (VEL-75)
            assert!(!v.where_pieces().iter().any(|p| p.contains("loading")), "{:?}", v.where_pieces());
            assert_eq!(v.loading_word(), Some("loading older…"));
        });
        fixture.borrow_mut().posts_coming.clear();
        view.update(cx, |v, cx| v.reload_quiet(cx));
        view.read_with(cx, |v, _| {
            assert!(v.loading_line().is_none() && !v.where_line().contains("loading older"), "{}", v.where_line());
            assert_eq!(v.loading_word(), None);
            assert_eq!(v.where_pieces().join(" · "), v.where_line(), "all here: the bar's pieces are the header's line");
        });
    }

    /// The "N new" line (ReadPlace.swift's firstUnread): over the unread-th post by someone else, counting back from the
    /// newest, so your own posts in between don't count. That post has its name and face; a count of 0, or one the posts
    /// don't hold, puts no line, and another thread's opening takes it away.
    #[gpui::test]
    fn the_new_line_is_over_the_first_post_you_hadnt_read(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "day"));
        let board = next_board::fixture();
        let (view, cx) = cx.add_window_view(|_, cx| ThreadView::new(board, "ch_28818", cx));
        let marked = |v: &ThreadView| (0..v.posts.len()).filter_map(|i| v.item(i)).filter_map(|it| it.new_posts.map(|n| (it.index, n, it.show_header))).collect::<Vec<_>>();
        view.update(cx, |v, _| {
            // the fixture ends with 10 posts by velocity, after 2 of mine ("james")
            v.mark_new_in_draw(11);
            let found = marked(v);
            assert_eq!(found.len(), 1, "one line: {found:?}");
            let (ix, n, header) = found[0];
            assert_eq!(n, 11, "it says the thread's unread count");
            assert!(header, "the first unread post has its name and face");
            let mine = |p: &Post| p.author.as_option().is_some_and(|a| a.name == "james");
            let after = &v.posts[ix..];
            assert_eq!(after.iter().filter(|p| !mine(p)).count(), 11, "11 posts by others from it to the newest");
            assert!(after.iter().any(mine), "your own posts in between were passed over");
            assert!(!mine(&v.posts[ix]), "the line is over someone else's post");

            v.mark_new_in_draw(0);
            assert!(marked(v).is_empty(), "nothing new: no line");
            v.mark_new_in_draw(10_000);
            assert!(marked(v).is_empty(), "a count the posts don't hold: no line");
        });
        view.update(cx, |v, cx| {
            v.mark_new_in_draw(3);
            assert_eq!(marked(v).len(), 1);
            v.open_in_draw("ch_30003", cx);
            assert!(marked(v).is_empty(), "another thread opened: the line goes");
        });
        cx.update(|window, cx| window.draw(cx).clear());
    }

    /// Where a thread opens is landed on, as a jump's post is (ThreadView.swift:1069's markOpening, JumpToLatest.swift's
    /// OpenMark): the first post you hadn't read (the "N new" line's), else, opened by you, the newest; opened for you
    /// with nothing new, nothing. The post it lands on is the selected one, and a jump since marks its own.
    #[gpui::test]
    fn a_thread_opens_landed_on_the_first_post_you_hadnt_read_else_on_its_newest(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "day"));
        let board = next_board::fixture();
        let (view, cx) = cx.add_window_view(|_, cx| ThreadView::new(board, "ch_28818", cx));
        let ix_of = |v: &ThreadView, id: Option<&str>| id.and_then(|id| v.posts.iter().position(|p| p.id == id));
        view.update(cx, |v, _| {
            let newest = v.posts.len() - 1;
            v.opened_in_draw(3, true);
            let line = ix_of(v, v.new_line().map(|(p, _)| p));
            assert!(line.is_some_and(|i| i < newest), "3 unread: a line above the newest: {line:?}");
            assert_eq!((ix_of(v, v.landed()), v.selected()), (line, line), "landed on the first unread post, and selected");
            assert!(v.item(line.unwrap()).is_some_and(|it| it.landed && it.marked && !it.selected), "marked where it lands, no chips yet");

            v.opened_in_draw(0, true);
            assert_eq!((ix_of(v, v.landed()), v.selected()), (Some(newest), Some(newest)), "nothing new, opened by you: the newest");
        });
        view.update(cx, |v, cx| {
            v.open_in_draw("ch_28818", cx);
            v.opened_in_draw(0, false);
            assert_eq!((v.landed(), v.selected()), (None, None), "opened for you, nothing new: no mark");
            v.opened_in_draw(2, false);
            assert!(v.landed().is_some() && ix_of(v, v.landed()) == ix_of(v, v.new_line().map(|(p, _)| p)), "opened for you with something new: on it");
            let was = (v.new_line().map(|(p, n)| (p.to_string(), n)), v.landed().map(str::to_string));
            v.opened_in_draw(0, false);
            assert_eq!((v.new_line().map(|(p, n)| (p.to_string(), n)), v.landed().map(str::to_string)), was, "opened for you again, nothing new: line and mark stay");
            v.land_in_draw(5);
            assert_eq!((ix_of(v, v.landed()), v.selected()), (Some(5), Some(5)), "a jump since: its own post");
        });
        cx.update(|window, cx| window.draw(cx).clear());
    }

    /// You are here (VEL-75's c): the selected post is marked wherever the keys are, its bar the accent while the posts
    /// have them (ThreadView.swift:168's postsFocused) and the highlight (grey) while they're elsewhere, with no tint
    /// either way. Told they've gone, the post stays selected and marked, its chips and the item h/l ringed go; back, the
    /// accent and the chips come back.
    #[gpui::test]
    fn the_mark_is_the_accents_with_the_keys_and_grey_without_them(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "day"));
        let board = next_board::fixture();
        let (view, cx) = cx.add_window_view(|_, cx| ThreadView::new(board, "ch_28818", cx));
        let p = cx.update(|_, cx| palette(cx).clone());
        let last = view.read_with(cx, |v, _| v.posts.len() - 1);
        let look = |v: &ThreadView| v.item(last).map(|it| (it.marked, post::mark_color(&it, &p), it.selected));
        view.update(cx, |v, cx| v.select(Some(last), cx));
        view.read_with(cx, |v, _| assert_eq!(look(v), Some((true, Some(p.accent), true)), "the keys here: marked in the accent, its chips"));
        view.update(cx, |v, _| {
            assert!(!v.set_keys_here_in_draw(true), "already here: no change");
            assert!(v.set_keys_here_in_draw(false), "gone: a change");
            assert_eq!(v.selected(), Some(last), "still the selected post");
            assert_eq!(look(v), Some((true, Some(p.highlight), false)), "still marked, in grey; no chips");
            assert!(v.ctx.ring.borrow().is_none(), "no ring");
            assert_eq!(v.item(last - 1).map(|it| (it.marked, post::mark_color(&it, &p))), Some((false, None)), "only the one post is marked");
            assert!(v.set_keys_here_in_draw(true));
            assert_eq!(look(v), Some((true, Some(p.accent), true)), "back: the accent and the chips again");
        });
        cx.update(|window, cx| window.draw(cx).clear());
    }

    /// The post being edited is marked in the accent wherever the keys are (they're in the reply box while it's
    /// edited), beside the selected post's own mark; done editing, it's a post like the rest (loupe, 48484).
    #[gpui::test]
    fn the_post_being_edited_is_marked_in_the_accent(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "day"));
        let board = next_board::fixture();
        let (view, cx) = cx.add_window_view(|_, cx| ThreadView::new(board, "ch_28818", cx));
        let p = cx.update(|_, cx| palette(cx).clone());
        let (last, id) = view.read_with(cx, |v, _| (v.posts.len() - 1, v.posts[v.posts.len() - 2].id.clone()));
        let look = |v: &ThreadView, ix: usize| v.item(ix).map(|it| (it.marked, it.editing, post::mark_color(&it, &p)));
        view.update(cx, |v, cx| v.select(Some(last), cx));
        view.update(cx, |v, _| {
            assert!(v.set_keys_here_in_draw(false), "the keys in the reply box");
            assert!(v.set_editing_in_draw(Some(id.clone())));
            assert!(!v.set_editing_in_draw(Some(id.clone())), "the same: no change");
            assert_eq!(look(v, last - 1), Some((true, true, Some(p.accent))), "edited: the accent's bar");
            assert_eq!(look(v, last), Some((true, false, Some(p.highlight))), "the selected post keeps its grey");
            assert!(v.set_editing_in_draw(None));
            assert_eq!(look(v, last - 1), Some((false, false, None)), "done: unmarked");
        });
    }

    /// VoiceOver hears a post as selected only while the posts have the keys, as the mark shows (ThreadView.swift:168's
    /// postsFocused && selected), and a press on a post from the tree asks for the keys (`PostEvent::Pressed`).
    #[gpui::test]
    fn a_post_is_selected_to_voiceover_only_with_the_keys_and_a_press_asks_for_them(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "day"));
        let board = next_board::fixture();
        let (view, cx) = cx.add_window_view(|_, cx| ThreadView::new(board, "ch_28818", cx));
        let pressed = Rc::new(std::cell::Cell::new(0));
        let seen = pressed.clone();
        view.update(cx, |v, _| {
            v.on_event(move |e, _| {
                if matches!(e, PostEvent::Pressed) {
                    seen.set(seen.get() + 1);
                }
            })
        });
        let draw = |cx: &mut gpui::VisualTestContext| {
            view.update(cx, |_, cx| cx.notify());
            cx.update(|window, cx| window.draw(cx).clear());
        };
        let selected = |cx: &mut gpui::VisualTestContext| {
            view.read_with(cx, |v, cx| v.fragment(cx).nodes.iter().filter(|(_, n)| n.role() == Role::ListItem && n.is_selected() == Some(true)).count())
        };
        let last = view.read_with(cx, |v, _| v.posts.len() - 1);
        view.update(cx, |v, cx| v.select(Some(last), cx));
        draw(cx);
        assert_eq!(selected(cx), 1, "the keys here: the pick is selected");
        view.update(cx, |v, _| assert!(v.set_keys_here_in_draw(false)));
        draw(cx);
        assert_eq!(selected(cx), 0, "the keys elsewhere: nothing selected");
        assert_eq!(view.read_with(cx, |v, _| v.selected()), Some(last), "the pick stays for when they come back");
        // pressed from the tree: picked, and the keys asked for
        assert!(view.update(cx, |v, cx| v.act(&click(A_OFF0 + (last - 1) as u64), cx)));
        assert_eq!((view.read_with(cx, |v, _| v.selected()), pressed.get()), (Some(last - 1), 1), "picked, the keys asked for");
    }

    #[gpui::test]
    fn the_planning_thread_draws(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "day"));
        let board = next_board::fixture();
        let (view, cx) = cx.add_window_view(|_, cx| ThreadView::new(board, "ch_28818", cx));
        cx.update(|window, cx| window.draw(cx).clear());
        view.read_with(cx, |v, _| assert!(v.posts().len() > 50));
    }

    #[gpui::test]
    fn a_run_of_spawns_is_one_roster_and_the_keys_reveal_its_hidden_rows(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "day"));
        let board: next_board::SharedBoard = Rc::new(std::cell::RefCell::new(next_board::FixtureBoard::new().with_spawns(24)));
        let (view, cx) = cx.add_window_view(|_, cx| ThreadView::new(board, "ch_30007", cx));
        view.update(cx, |v, cx| {
            let head = v.posts().iter().position(|p| roster::spawn_of(p).is_some()).expect("a spawn");
            let it = v.item(head).unwrap();
            assert!(it.show_header && !it.in_roster, "its first spawn has gtm's author line");
            let r = it.roster.expect("and draws the roster");
            assert_eq!((r.rows.len(), r.rows[0].replies, r.current), (24, 4, None));
            assert!((head + 1..head + 24).all(|i| v.item(i).is_some_and(|it| it.in_roster && it.roster.is_none())), "the rest draw nothing");
            assert!(v.item(0).is_some_and(|it| it.roster.is_none() && !it.in_roster), "james's ask is a post");
            let key = v.posts()[head].id.clone();
            let shown = |v: &ThreadView| {
                let s = v.ctx.state.borrow();
                roster::shown(24, s.expanded.contains(&roster::open_key(&key)), s.roster_page.get(&key).copied().unwrap_or(0))
            };
            assert_eq!(shown(v), 0..3, "folded: the first 3");
            // the keys onto row 15 (gtmlaunch): unfolded at its page, 11–20, and tinted
            v.select(Some(head + 14), cx);
            assert_eq!(shown(v), 10..20);
            let it = v.item(head).unwrap();
            assert_eq!((it.roster.unwrap().current, it.marked), (Some(14), true), "the row tinted, the roster's post marked");
            assert!(v.roster_label(head + 14, palette(cx)).is_some_and(|l| l.starts_with("gtmlaunch, ")), "VoiceOver: its row");
            assert!(v.roster_label(head, palette(cx)).is_some_and(|l| l.starts_with("gtm spawned 24 agents: gtmcontent, Idle")));
        });
    }

    /// EXT-231: a List block with `limit: 3, page: 10` draws as a spawn roster does: 3 rows and "Show 21 more", then
    /// pages of 10 with Previous and Next, and "Show fewer" folds it back; at a narrow width and a wide one. Each look is
    /// drawn in a window of its own: gpui's test frames keep every element's bounds once drawn, so only a fresh window
    /// says what's no longer there.
    #[gpui::test]
    fn a_paged_list_shows_three_then_pages_of_ten_as_a_roster(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "day"));
        const KEY: &str = "post_73000-b1";
        fn open(cx: &mut TestAppContext, width: f32, page: Option<usize>) -> (gpui::Entity<ThreadView>, &mut gpui::VisualTestContext) {
            let board: next_board::SharedBoard = Rc::new(std::cell::RefCell::new(next_board::FixtureBoard::new().with_page_messages(24)));
            // turned before its first frame, so no other look is ever drawn in it
            let (view, cx) = cx.add_window_view(|_, cx| {
                let mut v = ThreadView::new(board, "ch_30008", cx);
                v.turn_pager(KEY, page, cx);
                v
            });
            // tall enough for a page of 10 at the narrow width, whose rows wrap: the foot under the window isn't painted
            cx.simulate_resize(gpui::size(gpui::px(width), gpui::px(2400.)));
            cx.run_until_parked();
            cx.update(|window, cx| window.draw(cx).clear());
            (view, cx)
        }
        let at = |cx: &mut gpui::VisualTestContext, what: String| cx.debug_bounds(Box::leak(what.into_boxed_str()));
        let rows = |cx: &mut gpui::VisualTestContext| (0..24).filter(|i| at(cx, format!("list-row {KEY}-{i}")).is_some()).collect::<Vec<_>>();
        let has = |cx: &mut gpui::VisualTestContext, what: &str| at(cx, format!("pager-{what} {KEY}")).is_some();
        for width in [380., 1100.] {
            // what each look draws
            let (_, w) = open(cx, width, None);
            assert_eq!(rows(w), vec![0, 1, 2], "folded: the first 3, at {width}");
            assert!(has(w, "more") && !has(w, "next") && !has(w, "fewer"), "Show 21 more alone, at {width}");
            let more = at(w, format!("pager-more {KEY}")).unwrap();
            assert!(more.right() <= gpui::px(width), "inside the window at {width}: {more:?}");
            for (page, want) in [(0, 0..10), (1, 10..20), (2, 20..24)] {
                let (_, w) = open(cx, width, Some(page));
                assert_eq!(rows(w), want.collect::<Vec<_>>(), "page {}, at {width}", page + 1);
                let got = ["more", "previous", "next", "fewer"].map(|c| has(w, c));
                assert_eq!(got, [false, true, true, true], "its controls (more, previous, next, fewer), page {}, at {width}", page + 1);
                let fewer = at(w, format!("pager-fewer {KEY}")).unwrap();
                assert!(fewer.right() <= gpui::px(width), "Show fewer inside the window at {width}: {fewer:?}");
            }
            // and the buttons turn it, where they're drawn
            let (view, w) = open(cx, width, None);
            let state = |w: &mut gpui::VisualTestContext| {
                view.read_with(w, |v, _| {
                    let s = v.ctx.state.borrow();
                    (s.expanded.contains(&roster::open_key(KEY)), s.roster_page.get(KEY).copied().unwrap_or(0))
                })
            };
            let click = |what: &str, w: &mut gpui::VisualTestContext| {
                let b = at(w, format!("pager-{what} {KEY}")).unwrap_or_else(|| panic!("{what} is drawn at {width}"));
                w.simulate_click(b.center(), gpui::Modifiers::none());
                w.run_until_parked();
                w.update(|window, cx| window.draw(cx).clear());
            };
            for (what, want) in [("more", (true, 0)), ("next", (true, 1)), ("next", (true, 2)), ("next", (true, 2)), ("previous", (true, 1)), ("fewer", (false, 1))] {
                click(what, w);
                assert_eq!(state(w), want, "after {what}, at {width}");
            }
        }
    }

    /// MB-1153: a link to a spawn whose row is hidden (folded, or on another page) lands on its row: the roster
    /// unfolds to the page that has it.
    #[gpui::test]
    fn a_link_to_a_hidden_rows_spawn_unfolds_its_roster_to_that_page(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "day"));
        let board: next_board::SharedBoard = std::rc::Rc::new(std::cell::RefCell::new(next_board::FixtureBoard::new().with_spawns(24)));
        let (view, cx) = cx.add_window_view(|_, cx| ThreadView::new(board, "ch_30007", cx));
        cx.simulate_resize(gpui::size(gpui::px(900.), gpui::px(800.)));
        cx.update(|window, cx| window.draw(cx).clear());
        let (head, ix) = view.read_with(cx, |v, _| {
            let ix = v.posts().iter().position(|p| p.id == "post_72013").expect("the 13th spawn");
            (v.posts().iter().find(|p| roster::spawn_of(p).is_some()).map(|p| p.id.clone()).unwrap(), ix)
        });
        let shown = |cx: &mut gpui::VisualTestContext| {
            view.read_with(cx, |v, _| {
                let s = v.ctx.state.borrow();
                (s.expanded.contains(&roster::open_key(&head)), s.roster_page.get(&head).copied().unwrap_or(0))
            })
        };
        assert_eq!(shown(cx), (false, 0), "folded at first");
        view.update(cx, |v, cx| v.land(ix, cx));
        assert_eq!(shown(cx), (true, 1), "unfolded at 11–20, which has row 13");
    }

    /// MB-1153 (spec §2): an agent's thread opens on "velocity spawned @vel23-gpui", where it runs and its task in 3
    /// lines, not its card; Full task shows all of it.
    #[gpui::test]
    fn an_agents_thread_opens_on_who_spawned_it_where_and_its_task(cx: &mut TestAppContext) {
        use gpui::px;
        cx.update(|cx| next_theme::install(cx, "day"));
        let board = next_board::fixture();
        let root = board
            .borrow()
            .posts("ch_28818")
            .iter()
            .find(|p| roster::spawn_of(p).and_then(|s| s.agent.as_option()).is_some_and(|a| a.name == "vel23-gpui"))
            .map(|p| p.id.clone())
            .expect("vel23-gpui's spawn");
        let (view, cx) = cx.add_window_view(|_, cx| ThreadView::new_side(board, "ch_28818", &root, cx));
        cx.simulate_resize(gpui::size(px(700.), px(700.)));
        cx.update(|window, cx| window.draw(cx).clear());
        cx.run_until_parked();
        let at = |cx: &mut gpui::VisualTestContext, what: String| cx.debug_bounds(Box::leak(what.into_boxed_str()));
        assert!(at(cx, format!("spawn-root {root}")).is_some(), "the root's lines");
        assert!(at(cx, format!("spawn-root-task {root}")).is_some(), "its task, folded");
        assert!(at(cx, format!("spawn-card {root}-b0")).is_none(), "no card at the root");
        assert!(view.read_with(cx, |v, _| v.item(0).is_some_and(|i| i.show_header)), "its author line: velocity spawned @vel23-gpui");
        let task = view.read_with(cx, |v, _| roster::spawn_of(&v.posts()[0]).and_then(|s| s.task.clone()));
        assert!(task.is_some_and(|t| !t.is_empty()), "the fixture's spawn has a task");
        // Full task: its words whole
        view.update(cx, |v, _| {
            v.ctx.state.borrow_mut().expanded.insert(format!("{root}-task-open"));
        });
        view.update(cx, |_, cx| cx.notify());
        cx.update(|window, cx| window.draw(cx).clear());
        cx.run_until_parked();
        let _ = at(cx, format!("spawn-root {root}")).expect("still the root's lines");
    }

    #[gpui::test]
    fn a_narrow_spawn_card_cuts_its_machine_chip_and_keeps_its_state(cx: &mut TestAppContext) {
        use gpui::px;
        cx.update(|cx| next_theme::install(cx, "day"));
        // MB-1153: in the channel a spawn is a roster's row, and its own thread opens on its root's lines (roster::
        // thread_root): a lone card is a spawn posted as a reply, here in vel23-gpui's thread
        let mut f = next_board::FixtureBoard::new();
        let spawned = next_board::Board::posts(&f, "ch_28818")
            .iter()
            .find(|p| roster::spawn_of(p).and_then(|s| s.agent.as_option()).is_some_and(|a| a.name == "vel23-gpui"))
            .cloned()
            .expect("vel23-gpui's spawn");
        let root = spawned.id.clone();
        let mut reply = serde_json::to_value(&spawned).unwrap();
        reply["id"] = "post_99001".into();
        reply["inThread"] = serde_json::json!({"id": root});
        f.arrive(serde_json::from_value(reply).unwrap());
        let board: next_board::SharedBoard = std::rc::Rc::new(std::cell::RefCell::new(f));
        let (view, cx) = cx.add_window_view(|_, cx| ThreadView::new_side(board, "ch_28818", &root, cx));
        let draw = |w: f32, cx: &mut gpui::VisualTestContext| {
            cx.simulate_resize(gpui::size(px(w), px(700.)));
            // drawn, measured, drawn again as it fits
            for _ in 0..2 {
                cx.update(|window, cx| window.draw(cx).clear());
                cx.run_until_parked();
            }
        };
        // GPUI keeps an element's debug bounds after it stops being drawn, so what a card shows is read from how much of
        // it fits (0 all, 1 all but its kind, 2 neither its kind nor its machine), and only what's drawn is measured
        let bounds = |cx: &mut gpui::VisualTestContext, what: &str, key: &str| cx.debug_bounds(Box::leak(format!("spawn-{what} {key}").into_boxed_str()));
        let fit = |cx: &mut gpui::VisualTestContext, key: &str| view.read_with(cx, |v, _| v.ctx.state.borrow().spawn_fit.get(&format!("{key}-fit")).copied().unwrap_or(0));
        // the spawn card at the top of its thread: "@vel23-gpui · Claude Code on jamess-macbook-air · Ready"
        draw(900., cx);
        let keys: Vec<String> = view.read_with(cx, |v, _| {
            let spawn = |b: &next_board::pb::Block| matches!(b.family, Some(next_board::pb::__buffa::oneof::block::Family::Spawn(_)));
            v.posts().iter().flat_map(|p| p.blocks.iter().enumerate().filter(|(_, b)| spawn(b)).map(|(i, _)| format!("{}-b{i}", p.id)).collect::<Vec<_>>()).collect()
        });
        let key = keys
            .iter()
            .filter_map(|k| bounds(cx, "card", k).filter(|b| b.top() >= px(0.) && b.top() < px(700.)).map(|b| (b.top(), k.clone())))
            .min_by(|a, b| a.0.partial_cmp(&b.0).unwrap())
            .map(|(_, k)| k)
            .expect("a spawn card in the window");
        let mut seen = vec![];
        // a side thread is never narrower than the app's layout::MIN_REMS, 20 rem: 320 pt at BASE_REM. Down to 20 under
        // that; the card's narrowest whole line ("@vel23-gpui · ● Ready") is about 200 pt
        const SIDE_MIN_REMS: f32 = 20.;
        let least = (SIDE_MIN_REMS * next_theme::zoom::BASE_REM) as usize - 20;
        for w in (least..=900).rev().step_by(20) {
            draw(w as f32, cx);
            let card = bounds(cx, "card", &key).expect("the card");
            let state = bounds(cx, "state", &key).expect("its state");
            assert!(card.top() >= px(0.) && card.bottom() <= px(700.), "{w}: the card stays in the window: {card:?}");
            assert!(state.right() <= card.right(), "{w}: its state stays in the card: {state:?} in {card:?}");
            let level = fit(cx, &key);
            if level < 2 {
                let inside = |b: gpui::Bounds<gpui::Pixels>| b.top() >= card.top() && b.bottom() <= card.bottom();
                let runs = bounds(cx, "runs", &key).filter(|b| inside(*b)).unwrap_or_else(|| panic!("{w}: what it runs, in the card"));
                let chip = bounds(cx, "machine", &key).filter(|b| inside(*b)).unwrap_or_else(|| panic!("{w}: its chip, in the card"));
                assert!(runs.right() <= state.left(), "{w}: what it runs comes before the state: {runs:?} then {state:?}");
                // never a sliver: what shows is at least its narrowest, inside the piece
                assert!(chip.size.width >= px(24.) && chip.right() <= runs.right() + px(0.5), "{w}: {chip:?} in {runs:?}");
                if level == 0 {
                    let kind = bounds(cx, "kind", &key).filter(|b| inside(*b)).unwrap_or_else(|| panic!("{w}: its kind, in the card"));
                    assert!(kind.size.width >= px(23.5) && kind.right() <= chip.left(), "{w}: its kind, a letter and its … at least: {kind:?}");
                }
                if w == 900 {
                    assert!(level == 0 && chip.size.width > px(100.), "900: all of it, the chip's name whole: {chip:?}");
                }
            }
            seen.push((w, level));
        }
        // narrower only ever shows less, and each step is seen: the kind goes first, then "on", the chip and the "·"
        assert!(seen.windows(2).all(|p| p[1].1 >= p[0].1), "{seen:?}");
        assert!((0..=2).all(|l| seen.iter().any(|s| s.1 == l)), "all, all but its kind, and neither: {seen:?}");
        assert_eq!(seen.last().map(|s| s.1), Some(2), "at {least}: \"@vel23-gpui · ● Ready\" {seen:?}");
    }

    #[gpui::test]
    fn the_tree_has_one_node_per_post_and_offscreen_ones_scroll(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "day"));
        let board = next_board::fixture();
        let (view, cx) = cx.add_window_view(|_, cx| ThreadView::new(board, "ch_28818", cx));
        cx.update(|window, cx| window.draw(cx).clear());
        view.read_with(cx, |v, cx| {
            let f = v.fragment(cx);
            let articles = f.nodes.iter().filter(|(_, n)| n.role() == Role::ListItem).count();
            assert_eq!(articles, v.posts().len(), "every post is in the tree");
            let off = f.nodes.iter().filter(|(id, _)| id.0 >= A_OFF0).count();
            assert!(off > 0 && off < v.posts().len(), "some are not drawn: {off}");
        });
    }

    #[gpui::test]
    fn a_click_on_an_undrawn_row_selects_it_and_the_list_has_bounds(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "day"));
        let board = next_board::fixture();
        let (view, cx) = cx.add_window_view(|_, cx| ThreadView::new(board, "ch_28818", cx));
        cx.update(|window, cx| window.draw(cx).clear());
        let last = view.read_with(cx, |v, cx| {
            let f = v.fragment(cx);
            let (_, list) = f.nodes.iter().find(|(id, _)| id.0 == A_ROOT).unwrap();
            let b = list.bounds().expect("the list has bounds");
            assert!(b.x1 > b.x0 && b.y1 > b.y0, "not a zero rect: {b:?}");
            let (id, row) = f.nodes.iter().find(|(id, _)| id.0 >= A_OFF0).expect("some post is undrawn");
            assert_eq!(row.role(), Role::ListItem);
            assert!(row.supports_action(A11yAction::Click));
            (id.0 - A_OFF0) as usize
        });
        let req = accesskit::ActionRequest {
            action: A11yAction::Click,
            target_tree: accesskit::TreeId::ROOT,
            target_node: NodeId(A_OFF0 + last as u64),
            data: None,
        };
        let done = view.update(cx, |v, cx| v.act(&req, cx));
        assert!(done);
        view.read_with(cx, |v, _| assert_eq!(v.selected, Some(last)));
    }

    /// Every file tile in a post is a node of its own, named as Swift's PostKeys names it ("File: <name>"), numbered
    /// across the post's blocks (a grid, then cards), and pressed from the tree it opens that file (velocity's Air
    /// run of c9161a02: a PDF's tile had no node, and a second block's tiles took the first's).
    #[gpui::test]
    fn every_file_tile_is_a_node_of_its_own_and_a_press_opens_its_file(cx: &mut TestAppContext) {
        use next_board::pb::__buffa::oneof::block::Family;
        cx.update(|cx| next_theme::install(cx, "night"));
        let board = next_board::fixture();
        let (view, cx) = cx.add_window_view(|_, cx| ThreadView::new(board, "ch_30003", cx));
        let opened = Rc::new(std::cell::RefCell::new(vec![]));
        let seen = opened.clone();
        view.update(cx, |v, _| {
            v.on_event(move |e, _| {
                if let PostEvent::OpenFile { file, .. } = e {
                    seen.borrow_mut().push(file);
                }
            })
        });
        let (ix, files) = view.read_with(cx, |v, _| {
            let ix = v.posts().iter().position(|p| p.id == "post_70008").expect("Every block's files post");
            let files: Vec<String> = v.posts()[ix]
                .blocks
                .iter()
                .filter_map(|b| match &b.family {
                    Some(Family::Files(f)) => Some(f.files.iter().filter_map(|r| r.file.as_option().map(|x| x.id.clone())).collect::<Vec<_>>()),
                    _ => None,
                })
                .flatten()
                .collect();
            (ix, files)
        });
        assert!(files.len() >= 4, "a grid and cards: {files:?}");
        view.update(cx, |v, cx| v.select(Some(ix), cx));
        cx.update(|window, cx| window.draw(cx).clear());
        let base = post::base_of(ix);
        let nodes: Vec<(u64, String)> = view.read_with(cx, |v, cx| {
            let f = v.fragment(cx);
            let mut n: Vec<(u64, String)> = f
                .nodes
                .iter()
                .filter(|(id, _)| (base + OFF_FILE..base + OFF_FILE + FILE_NODES).contains(&id.0))
                .map(|(id, n)| {
                    assert_eq!(n.role(), Role::Button);
                    assert!(n.supports_action(A11yAction::Click), "pressed to open it");
                    (id.0, n.label().unwrap_or_default().to_string())
                })
                .collect();
            n.sort();
            n
        });
        assert_eq!(nodes.len(), files.len(), "a node for each tile: {nodes:?}");
        assert!(nodes.iter().all(|(_, l)| l.starts_with("File: ") && !l.starts_with("File: file_")), "named by the file's name: {nodes:?}");
        let (last, _) = nodes.last().cloned().unwrap();
        assert!(view.update(cx, |v, cx| v.act(&click(last), cx)));
        cx.run_until_parked();
        assert_eq!(opened.borrow().last(), files.last(), "the last tile opens the last file, not the first block's");
    }

    /// dd-files: a chart post's card has its open-in-window button, a node of its own, and a press asks for its chart's
    /// window; a chart among a post's other blocks has none (Every block's post_70002 has four).
    #[gpui::test]
    fn a_chart_posts_card_opens_its_window_and_other_charts_dont(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "night"));
        let board = Rc::new(std::cell::RefCell::new(next_board::FixtureBoard::new()));
        let post: Post = serde_json::from_value(serde_json::json!({"id": "post_79001", "channel": {"id": "ch_30003"},
            "author": {"id": "mem_2", "name": "James"}, "createdAt": "2026-11-12T10:00:00Z", "blocks": [
                {"id": "block_79001", "text": {"markdown": "Builds this week"}},
                {"id": "block_79002", "chart": {"type": "TYPE_BAR", "title": "Builds", "palette": "PALETTE_CATEGORICAL",
                    "data": {"columns": ["day", "builds"], "rows": [["Mon", 3], ["Tue", 5]]}}}]}))
        .unwrap();
        board.borrow_mut().put_post("ch_30003", post);
        let shared: next_board::SharedBoard = board.clone();
        let (view, cx) = cx.add_window_view(|_, cx| ThreadView::new(shared, "ch_30003", cx));
        let asked = Rc::new(std::cell::RefCell::new(vec![]));
        let seen = asked.clone();
        view.update(cx, |v, _| {
            v.on_event(move |e, _| {
                if let PostEvent::OpenChart { post, block } = e {
                    seen.borrow_mut().push((post, block));
                }
            })
        });
        let button = |view: &Entity<ThreadView>, post: &str, cx: &mut gpui::VisualTestContext| {
            let ix = view.read_with(cx, |v, _| v.posts().iter().position(|p| p.id == post)).expect("the post");
            view.update(cx, |v, cx| v.select(Some(ix), cx));
            cx.update(|window, cx| window.draw(cx).clear());
            let id = post::base_of(ix) + OFF_CHART;
            view.read_with(cx, |v, cx| v.fragment(cx).nodes.iter().find(|(n, _)| n.0 == id).map(|(_, n)| (id, n.label().unwrap_or_default().to_string())))
        };
        let (id, label) = button(&view, "post_79001", cx).expect("the chart post's button, in the tree");
        assert_eq!(label, chart_post::OPEN);
        assert!(view.update(cx, |v, cx| v.act(&click(id), cx)));
        cx.run_until_parked();
        assert_eq!(asked.borrow().as_slice(), [("post_79001".to_string(), "block_79002".to_string())], "its chart's window asked for");
        assert_eq!(button(&view, "post_70002", cx), None, "four charts among a post's blocks: no button");
    }

    /// VEL-181: Every block's ask for linear.work is a form's card: its Continue is a node of its own (the post's first
    /// option's) and the last of its items h/l ring, and a press, ↩ on it ringed and ↩ on its post each ask for the form,
    /// with what it's called, why, who asked and its values. Once you've filled it in, its Change asks for a new version.
    #[gpui::test]
    fn a_forms_continue_is_a_node_and_asks_for_the_form(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "night"));
        let fixture = Rc::new(std::cell::RefCell::new(next_board::FixtureBoard::new()));
        let board: next_board::SharedBoard = fixture.clone();
        let (view, cx) = cx.add_window_view(|_, cx| ThreadView::new(board, "ch_30003", cx));
        let asked = Rc::new(std::cell::RefCell::new(vec![]));
        let seen = asked.clone();
        view.update(cx, |v, _| {
            v.on_event(move |e, _| {
                if let PostEvent::Form(f) = e {
                    seen.borrow_mut().push(f);
                }
            })
        });
        let ix = view.read_with(cx, |v, _| v.posts().iter().position(|p| p.id == "post_70007")).expect("Every block's secret ask");
        view.update(cx, |v, cx| v.select(Some(ix), cx));
        cx.update(|window, cx| window.draw(cx).clear());
        let id = post::base_of(ix) + OFF_OPTION;
        let label = |view: &Entity<ThreadView>, cx: &mut gpui::VisualTestContext| {
            view.read_with(cx, |v, cx| v.fragment(cx).nodes.iter().find(|(n, _)| n.0 == id).map(|(_, n)| n.label().unwrap_or_default().to_string()))
        };
        assert_eq!(label(&view, cx).as_deref(), Some(secret_ask::CONTINUE));
        let form = secret_ask::FormAsk {
            post: "post_70007".into(),
            name: "linear.work".into(),
            title: "linear.work".into(),
            why: "To file the follow-up issue.".into(),
            by: "patchbay".into(),
            ..Default::default()
        };
        assert!(view.update(cx, |v, cx| v.act(&click(id), cx)), "VoiceOver's press");
        cx.run_until_parked();
        assert!(view.update(cx, |v, cx| v.ring_step(-1, cx)).is_ok_and(|said| said.starts_with(secret_ask::CONTINUE)), "h: its last item");
        assert!(view.update(cx, |v, cx| v.ring_open(cx)), "\u{21a9} on it");
        cx.run_until_parked();
        assert!(view.update(cx, |v, cx| v.open_form(cx)), "\u{21a9} on its post");
        cx.run_until_parked();
        assert_eq!(asked.borrow().as_slice(), [form.clone(), form.clone(), form.clone()]);
        // filled in by you: Change
        let d = next_board::vault::SecretDraft { name: "linear.work".into(), value: "x".into(), request: Some("post_70007".into()), ..Default::default() };
        next_board::Board::store_secret(&mut *fixture.borrow_mut(), d).unwrap();
        view.update(cx, |v, cx| v.reload(cx));
        cx.update(|window, cx| window.draw(cx).clear());
        cx.update(|window, cx| window.draw(cx).clear());
        assert_eq!(label(&view, cx).as_deref(), Some(secret_ask::CHANGE));
        assert!(!view.update(cx, |v, cx| v.open_form(cx)), "nothing to fill in: \u{21a9} is the post's again");
        assert!(view.update(cx, |v, cx| v.act(&click(id), cx)));
        cx.run_until_parked();
        assert_eq!(asked.borrow().last(), Some(&secret_ask::FormAsk { change: true, ..form }));
    }

    fn click(id: u64) -> accesskit::ActionRequest {
        accesskit::ActionRequest { action: A11yAction::Click, target_tree: accesskit::TreeId::ROOT, target_node: NodeId(id), data: None }
    }

    /// dd-chips (VEL-102): a post's `pointman://secret/NAME` draws as its chip, a node of its own ("secret NAME, hidden",
    /// Swift's `secret-chip`) whose press asks to reveal it; shown, its card's Copy and Hide and its value are nodes, and
    /// the post was measured again for its taller card. The post's own label reads "🔒 NAME", never the pointer.
    #[gpui::test]
    fn a_secrets_pointer_draws_as_its_chip_with_a_node(cx: &mut TestAppContext) {
        use gpui::px;
        use next_board::Board as _;
        use serde_json::json;
        cx.update(|cx| next_theme::install(cx, "night"));
        let post: Post = serde_json::from_value(json!({"id": "post_79301", "channel": {"id": "ch_30003"}, "author": {"id": "mem_20805", "name": "velocity"},
            "createdAt": "2026-11-12T04:00:00Z", "blocks": [{"text": {"markdown": "Stored as pointman://secret/GRAFANA_API_KEY; use it.\n```sh\nexport K=pointman://secret/IN_CODE\n```"}}]})).unwrap();
        let mut f = next_board::FixtureBoard::new();
        f.arrive(post);
        let fixture = std::rc::Rc::new(std::cell::RefCell::new(f));
        let board: next_board::SharedBoard = fixture.clone();
        let (view, cx) = cx.add_window_view(|_, cx| ThreadView::new(board, "ch_30003", cx));
        cx.simulate_resize(gpui::size(px(900.), px(900.)));
        let asked: std::rc::Rc<std::cell::RefCell<Vec<PostEvent>>> = Default::default();
        let got = asked.clone();
        view.update(cx, |v, _| v.on_event(move |e, _| got.borrow_mut().push(e)));
        let draw = |cx: &mut gpui::VisualTestContext| {
            cx.run_until_parked();
            cx.update(|window, cx| window.draw(cx).clear());
            cx.run_until_parked();
        };
        draw(cx);
        let chips = |cx: &mut gpui::VisualTestContext, author: &str| -> Vec<(u64, String)> {
            view.read_with(cx, |v, cx| {
                v.fragment(cx).nodes.iter().filter(|(_, n)| n.author_id() == Some(author)).map(|(id, n)| (id.0, n.label().unwrap_or_default().to_string())).collect()
            })
        };
        let hidden = chips(cx, "secret-chip");
        assert_eq!(hidden.iter().map(|(_, l)| l.as_str()).collect::<Vec<_>>(), ["secret GRAFANA_API_KEY, hidden"], "one chip: the one in code is code");
        let (id, _) = hidden[0].clone();
        assert!(secret::chip_of(id).is_some(), "in the chips' range");
        let label = view.read_with(cx, |v, cx| {
            v.fragment(cx).nodes.iter().find(|(_, n)| n.role() == Role::ListItem && n.label().is_some_and(|l| l.contains("GRAFANA"))).and_then(|(_, n)| n.label().map(str::to_string))
        });
        assert!(label.as_deref().is_some_and(|l| l.contains("Stored as 🔒 GRAFANA_API_KEY; use it.") && !l.contains("pointman://")), "{label:?}");
        // its press asks for it
        assert!(view.update(cx, |v, cx| v.act(&click(id), cx)));
        draw(cx);
        assert_eq!(asked.borrow().as_slice(), [PostEvent::Secret { post: "post_79301".into(), name: "GRAFANA_API_KEY".into(), act: ctx::SecretAct::Reveal }]);
        // shown (as the app's answer to that event makes it): a card, its Copy, Hide and value
        let tall = view.read_with(cx, |v, _| v.ctx.rects.borrow().get(&id).map(|b| b.size.height)).unwrap();
        fixture.borrow().reveal_secret("post_79301", "GRAFANA_API_KEY");
        view.update(cx, |_, cx| cx.notify());
        draw(cx);
        draw(cx);
        assert!(chips(cx, "secret-chip").is_empty());
        assert_eq!(chips(cx, "secret-shown"), [(id, "secret GRAFANA_API_KEY".to_string())]);
        assert_eq!(chips(cx, "secret-copy").len() + chips(cx, "secret-hide").len(), 2);
        let value = view.read_with(cx, |v, cx| v.fragment(cx).nodes.iter().find(|(_, n)| n.author_id() == Some("secret-value")).and_then(|(_, n)| n.value().map(str::to_string)));
        assert_eq!(value.as_deref(), Some("stand-in value of GRAFANA_API_KEY"), "VoiceOver reads the value shown, as Swift's");
        let card = view.read_with(cx, |v, _| v.ctx.rects.borrow().get(&id).map(|b| b.size.height)).unwrap();
        assert!(card > tall, "the card is taller than the chip: {card:?} vs {tall:?}");
        let (copy, _) = chips(cx, "secret-copy")[0].clone();
        assert!(view.update(cx, |v, cx| v.act(&click(copy), cx)));
        draw(cx);
        assert_eq!(asked.borrow().last(), Some(&PostEvent::Secret { post: "post_79301".into(), name: "GRAFANA_API_KEY".into(), act: ctx::SecretAct::Copy }));
        // hidden again: the chip, measured again
        fixture.borrow().hide_secret("post_79301", None);
        view.update(cx, |_, cx| cx.notify());
        draw(cx);
        draw(cx);
        assert_eq!(chips(cx, "secret-chip").len(), 1);
    }

    #[gpui::test]
    fn three_status_lines_fold_into_a_pill_and_a_click_opens_it(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "night"));
        let board = next_board::fixture();
        let (view, cx) = cx.add_window_view(|_, cx| ThreadView::new(board, "ch_28818", cx));
        cx.update(|window, cx| window.draw(cx).clear());
        let seen = |view: &Entity<ThreadView>, cx: &mut gpui::VisualTestContext| {
            view.read_with(cx, |v, cx| {
                let f = v.fragment(cx);
                let pill = f.nodes.iter().find(|(id, _)| id.0 == A_PILL).map(|(_, n)| (n.label().unwrap_or_default().to_string(), n.is_expanded()));
                let rows = f.nodes.iter().filter(|(id, n)| n.role() == Role::Status && (A_STATUS0..A_STATUS0 + 100).contains(&id.0)).count();
                (pill, rows)
            })
        };
        assert_eq!(seen(&view, cx), (Some(("1 stuck, 1 waiting, 1 working".into(), Some(false))), 0), "one pill, folded");
        assert!(view.update(cx, |v, cx| v.act(&click(A_PILL), cx)));
        cx.update(|window, cx| window.draw(cx).clear());
        assert_eq!(seen(&view, cx), (Some(("1 stuck, 1 waiting, 1 working".into(), Some(true))), 3), "open: their rows above it");
        assert!(view.update(cx, |v, cx| v.toggle_status(cx)).is_ok());
        cx.update(|window, cx| window.draw(cx).clear());
        assert_eq!(seen(&view, cx).1, 0, "folded again");
    }

    /// VEL-145: who's here and what's at work, as the Mac's thread shows them. Nobody: nothing at all, no gap. One run:
    /// its row with what it's doing and Stop, which asks the app to stop that run, then "Stopping…" without Stop. Several:
    /// the pill, counting them. A run that ends: its row goes. A face whose time is up goes too.
    #[gpui::test]
    fn at_work_nobody_one_several_a_run_that_ends_and_stop(cx: &mut TestAppContext) {
        use serde_json::json;
        cx.update(|cx| next_theme::install(cx, "day"));
        let t = "ch_30003";
        let f = std::rc::Rc::new(std::cell::RefCell::new(next_board::FixtureBoard::new()));
        f.borrow_mut().set_status(t, vec![]);
        let board: next_board::SharedBoard = f.clone();
        let (view, cx) = cx.add_window_view(|_, cx| ThreadView::new(board, t, cx));
        cx.simulate_resize(gpui::size(gpui::px(900.), gpui::px(800.)));
        let got: std::rc::Rc<std::cell::RefCell<Vec<PostEvent>>> = Default::default();
        let g2 = got.clone();
        view.update(cx, |v, _| v.on_event(move |e, _| g2.borrow_mut().push(e)));
        let draw = |view: &Entity<ThreadView>, cx: &mut gpui::VisualTestContext| {
            view.update(cx, |v, cx| v.reload_quiet(cx));
            cx.run_until_parked();
            cx.update(|window, cx| window.draw(cx).clear());
            cx.update(|window, cx| window.draw(cx).clear());
        };
        // what the tree reads: who's here, each row's words and whether it has Stop, and the pill
        let seen = |view: &Entity<ThreadView>, cx: &mut gpui::VisualTestContext| {
            view.read_with(cx, |v, cx| {
                let f = v.fragment(cx);
                let label = |id: u64| f.nodes.iter().find(|(n, _)| n.0 == id).map(|(_, n)| n.label().unwrap_or_default().to_string());
                let rows: Vec<(String, bool)> = (0..10)
                    .filter_map(|i| label(A_STATUS0 + i).map(|l| (l, label(status::A_STOP0 + i).is_some())))
                    .collect();
                (label(presence::A_PRESENT), rows, label(A_PILL))
            })
        };
        let run = |id: &str, who: &str, state: &str, activity: &str| -> next_board::at_work::Run {
            serde_json::from_value(json!({"id": id, "agent": {"id": format!("mem_{who}"), "name": who}, "state": state,
                "channel": {"id": t}, "startedAt": "2026-11-16T01:00:00Z", "activity": activity, "steps": 3})).unwrap()
        };
        let here = |who: &str, until: &str| -> next_board::at_work::Presence {
            serde_json::from_value(json!({"member": {"id": format!("mem_{who}"), "name": who}, "state": "STATE_ACTIVE",
                "doing": "reading", "until": until})).unwrap()
        };

        // nobody
        draw(&view, cx);
        assert_eq!(seen(&view, cx), (None, vec![], None), "nobody: nothing at all");
        assert!(view.read_with(cx, |v, _| v.ctx().rects.borrow().get(&presence::A_PRESENT).is_none()), "no empty row in the header");

        // one run, and who's here
        f.borrow_mut().set_runs(t, vec![run("run_9", "loupe", "STATE_RUNNING", "Running the tests")]);
        f.borrow_mut().set_present(t, vec![here("loupe", "2099-01-01T00:00:00Z")]);
        draw(&view, cx);
        let (present, rows, pill) = seen(&view, cx);
        assert_eq!(present.as_deref(), Some("loupe: reading"), "who's here, as one node");
        assert_eq!(rows.len(), 1, "one run: its row, {rows:?}");
        assert!(rows[0].0.starts_with("loupe: Running the tests, "), "what it's doing, then how long: {rows:?}");
        assert!(rows[0].0.ends_with("3 steps"), "{rows:?}");
        assert!(rows[0].1, "with Stop");
        assert_eq!(pill, None, "one is its own row, no pill");

        // before Stop, its session (the fixture's you are the owner): pressed, it asks the app for that agent's session
        let session = view.update(cx, |v, cx| v.fragment(cx).nodes.iter().find(|(n, _)| n.0 == status::A_SESSION0).map(|(_, n)| n.label().unwrap_or_default().to_string()));
        assert_eq!(session.as_deref(), Some("Open session"));
        assert!(view.update(cx, |v, cx| v.act(&click(status::A_SESSION0), cx)));
        cx.run_until_parked();
        assert_eq!(got.borrow().last(), Some(&PostEvent::OpenSession { handle: "loupe".into() }));

        // its Stop asks the app to stop that run; the app's stop says "Stopping…", and Stop goes
        assert!(view.update(cx, |v, cx| v.act(&click(status::A_STOP0), cx)));
        cx.run_until_parked();
        assert_eq!(got.borrow().last(), Some(&PostEvent::StopRun { thread: t.into(), run: "run_9".into() }));
        next_board::Board::stop_run(&mut *f.borrow_mut(), t, "run_9").unwrap();
        draw(&view, cx);
        let rows = seen(&view, cx).1;
        assert!(rows[0].0.starts_with("Stopping loupe…") && !rows[0].1, "stopping, no Stop: {rows:?}");

        // several: a line waiting and two runs fold into the pill
        let waiting: next_board::StatusLine = serde_json::from_value(json!({"member": {"id": "mem_gantt", "name": "gantt"},
            "state": "STATE_WAITING", "since": "2026-11-16T01:00:00Z", "waitingOn": [{"id": "mem_2", "name": "james"}]})).unwrap();
        f.borrow_mut().set_status(t, vec![waiting]);
        f.borrow_mut().set_runs(t, vec![run("run_10", "cairn", "STATE_RUNNING", ""), run("run_11", "scene", "STATE_RUNNING", "")]);
        draw(&view, cx);
        let (_, rows, pill) = seen(&view, cx);
        assert_eq!((rows.len(), pill.as_deref()), (0, Some("1 waiting, 2 working")), "several: one pill, folded");
        assert!(view.update(cx, |v, cx| v.toggle_status(cx)).is_ok());
        draw(&view, cx);
        let rows = seen(&view, cx).1;
        assert_eq!(rows.iter().map(|(_, stop)| *stop).collect::<Vec<_>>(), [false, true, true], "open: the line, then each run with Stop");
        assert!(rows[0].0.starts_with("gantt, waiting for James Briggs since "), "names as the board knows them: {rows:?}");
        assert!(rows[1].0.starts_with("cairn is working on this…"), "{rows:?}");

        // a run that ends: its row goes; the last one ending leaves nothing
        f.borrow_mut().set_status(t, vec![]);
        f.borrow_mut().set_runs(t, vec![run("run_10", "cairn", "STATE_RUNNING", ""), run("run_11", "scene", "STATE_DONE", "")]);
        draw(&view, cx);
        let (_, rows, pill) = seen(&view, cx);
        assert_eq!((rows.len(), pill), (1, None), "one left: its own row again");
        f.borrow_mut().set_runs(t, vec![run("run_10", "cairn", "STATE_DONE", "")]);
        draw(&view, cx);
        assert_eq!(seen(&view, cx).1, vec![], "all ended: no rows");

        // a face whose time is up has gone
        f.borrow_mut().set_present(t, vec![here("loupe", "2020-01-01T00:00:00Z")]);
        draw(&view, cx);
        assert_eq!(seen(&view, cx).0, None, "its until passed: gone");
    }

    /// VEL-145: the terminal button is clicked where it's drawn. A click on it asks for that row's agent's session once,
    /// and not for the run too (the row under it opens the run). A member who isn't the owner has no button there: the
    /// same click opens the run and asks for no session.
    #[gpui::test]
    fn the_terminal_button_is_clicked_where_it_is_drawn_and_members_have_none(cx: &mut TestAppContext) {
        use gpui::{Modifiers, MouseButton, px};
        use serde_json::json;
        cx.update(|cx| next_theme::install(cx, "day"));
        let t = "ch_30003";
        let f = std::rc::Rc::new(std::cell::RefCell::new(next_board::FixtureBoard::new()));
        f.borrow_mut().set_status(t, vec![]);
        let run: next_board::at_work::Run = serde_json::from_value(json!({"id": "run_9", "agent": {"id": "mem_loupe", "name": "loupe"},
            "state": "STATE_RUNNING", "channel": {"id": t}, "startedAt": "2026-11-16T01:00:00Z", "activity": "Running the tests", "steps": 3}))
        .unwrap();
        f.borrow_mut().set_runs(t, vec![run]);
        let board: next_board::SharedBoard = f.clone();
        let (view, cx) = cx.add_window_view(|_, cx| ThreadView::new(board, t, cx));
        cx.simulate_resize(gpui::size(px(900.), px(800.)));
        let got: std::rc::Rc<std::cell::RefCell<Vec<PostEvent>>> = Default::default();
        let g2 = got.clone();
        view.update(cx, |v, _| v.on_event(move |e, _| g2.borrow_mut().push(e)));
        let draw = |view: &Entity<ThreadView>, cx: &mut gpui::VisualTestContext| {
            view.update(cx, |v, cx| v.reload_quiet(cx));
            cx.run_until_parked();
            cx.update(|window, cx| window.draw(cx).clear());
            cx.update(|window, cx| window.draw(cx).clear());
        };
        let click_at = |at: gpui::Point<gpui::Pixels>, cx: &mut gpui::VisualTestContext| {
            cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
            cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
            cx.run_until_parked();
        };
        let session = PostEvent::OpenSession { handle: "loupe".into() };
        let run_link = PostEvent::Open("pm:run:run_9".into());

        // the owner (the fixture's you): the button is drawn before Stop, and a click on it asks for loupe's session
        draw(&view, cx);
        let button = cx.debug_bounds("open-session-0").expect("the owner's run row has the terminal button");
        let row = view.read_with(cx, |v, _| v.ctx().rects.borrow().get(&A_STATUS0).copied()).expect("the run's row");
        let stop = view.read_with(cx, |v, _| v.ctx().rects.borrow().get(&status::A_STOP0).copied()).expect("its Stop");
        assert!(row.contains(&button.center()) && button.right() <= stop.left(), "inside the row, before Stop: {button:?} {stop:?}");
        click_at(button.center(), cx);
        assert_eq!(*got.borrow(), [session.clone()], "one click, one ask for that agent's session, and not the run's link too");

        // a member: nothing drawn there, and the same click opens the run, asking for no session
        got.borrow_mut().clear();
        f.borrow_mut().workspace.role = next_board::pb::member::Role::ROLE_MEMBER;
        draw(&view, cx);
        // (not debug_bounds: gpui keeps a selector's bounds from earlier frames; the rects are forgotten each frame)
        assert!(view.read_with(cx, |v, _| v.ctx().rects.borrow().get(&A_STATUS0).is_some()), "the run's row is still drawn");
        assert!(view.read_with(cx, |v, _| v.ctx().rects.borrow().get(&status::A_SESSION0).is_none()), "no terminal button for a member");
        assert!(view.update(cx, |v, cx| v.fragment(cx).nodes.iter().all(|(n, _)| n.0 != status::A_SESSION0)), "nor in the tree");
        click_at(button.center(), cx);
        assert!(!got.borrow().contains(&session), "a member's click asks for no session: {:?}", got.borrow());
        assert_eq!(*got.borrow(), [run_link], "it lands on the row, which opens the run");
    }

    /// VEL-145: a dozen agents in a narrow window: the faces give way to "+N" and the row stays inside the header.
    #[gpui::test]
    fn a_dozen_faces_stay_inside_a_narrow_thread(cx: &mut TestAppContext) {
        use serde_json::json;
        cx.update(|cx| next_theme::install(cx, "night"));
        let t = "ch_30003";
        let mut f = next_board::FixtureBoard::new();
        f.set_status(t, vec![]);
        let present = (1..=12)
            .map(|i| serde_json::from_value(json!({"member": {"id": format!("mem_{}", 9_000 + i), "name": format!("agent{i}")},
                "state": if i <= 9 { "STATE_ACTIVE" } else { "STATE_WATCHING" }, "doing": "reading", "until": "2099-01-01T00:00:00Z"})).unwrap())
            .collect();
        f.set_present(t, present);
        let board: next_board::SharedBoard = std::rc::Rc::new(std::cell::RefCell::new(f));
        let (view, cx) = cx.add_window_view(|_, cx| ThreadView::new(board, t, cx));
        for width in [320., 900.] {
            cx.simulate_resize(gpui::size(gpui::px(width), gpui::px(700.)));
            cx.update(|window, cx| window.draw(cx).clear());
            cx.update(|window, cx| window.draw(cx).clear());
            let row = view.read_with(cx, |v, _| v.ctx().rects.borrow().get(&presence::A_PRESENT).copied()).expect("the row");
            assert!(row.right() <= gpui::px(width - 15.), "{width} pt: inside the header's 16 pt margin: {row:?}");
            assert!(row.size.height <= gpui::px(32.), "{width} pt: one line: {row:?}");
            // the summary after the last face (in a flex row with their overlap it was drawn over them)
            let (faces, summary) = (cx.debug_bounds("presence-faces").expect("the faces"), cx.debug_bounds("presence-summary").expect("who's here"));
            assert!(summary.left() >= faces.right(), "{width} pt: the words start after the faces: {faces:?} {summary:?}");
            assert!(faces.size.width > gpui::px(28. * 2.), "{width} pt: more than one face across: {faces:?}");
        }
        let label = view.read_with(cx, |v, cx| {
            v.fragment(cx).nodes.iter().find(|(n, _)| n.0 == presence::A_PRESENT).and_then(|(_, n)| n.label().map(str::to_string))
        });
        assert!(label.is_some_and(|l| l.starts_with("agent1: reading, agent2: reading") && l.ends_with("agent12: reading")), "everyone, in the tree");
    }

    /// VEL-91: in a panel a third of a window wide, the pill stays inside it, its counts cut with … rather than running
    /// past the edge.
    #[gpui::test]
    fn the_pill_stays_inside_a_narrow_panel(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "night"));
        let board = next_board::fixture();
        let (view, cx) = cx.add_window_view(|_, cx| ThreadView::new(board, "ch_28818", cx));
        cx.simulate_resize(gpui::size(gpui::px(300.), gpui::px(700.)));
        cx.update(|window, cx| window.draw(cx).clear());
        cx.update(|window, cx| window.draw(cx).clear());
        let (pill, counts) = view.read_with(cx, |v, _| {
            let r = v.ctx().rects.borrow();
            (r.get(&A_PILL).copied().expect("the pill"), r.get(&status::A_PILL_COUNTS).copied().expect("its counts"))
        });
        assert!(pill.right() <= gpui::px(300.), "inside the panel: {pill:?}");
        assert!(counts.right() <= pill.right() - gpui::px(14.), "its counts end inside it, before its chevron: {counts:?} in {pill:?}");
        assert!(pill.size.height < gpui::px(60.), "on one line: {pill:?}");
    }

    #[gpui::test]
    fn a_long_post_folds_and_show_more_opens_it(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "night"));
        let board = next_board::fixture();
        let (view, cx) = cx.add_window_view(|_, cx| ThreadView::new(board, "ch_28818", cx));
        cx.update(|window, cx| window.draw(cx).clear());
        // a long post on screen, and its Show more
        let (fold, post) = view.read_with(cx, |v, cx| {
            let f = v.fragment(cx);
            let (id, n) = f.nodes.iter().find(|(id, _)| (A_FOLD0..A_FOLD0 + FOLDS as u64).contains(&id.0)).expect("a long post on screen");
            assert_eq!(n.label(), Some("Show more"));
            assert_eq!(n.author_id(), Some("fold-post"));
            let slot = (id.0 - A_FOLD0) as usize;
            let ix = v.ctx.seen.borrow().values().copied().find(|i| i % FOLDS == slot).unwrap();
            (id.0, v.posts[ix].id.clone())
        });
        assert!(view.update(cx, |v, cx| v.act(&click(fold), cx)));
        cx.update(|window, cx| window.draw(cx).clear());
        assert!(cx.update(|_, cx| fold::is_open(cx, &post)), "opened, by its id");
        let label = view.read_with(cx, |v, cx| v.fragment(cx).nodes.into_iter().find(|(id, _)| id.0 == fold).and_then(|(_, n)| n.label().map(str::to_string)));
        assert_eq!(label.as_deref(), Some("Show less"));
        // another view of the thread (a panel, the thread opened again) shows it open
        let (again, cx) = cx.add_window_view(|_, cx| ThreadView::new(next_board::fixture(), "ch_28818", cx));
        cx.update(|window, cx| window.draw(cx).clear());
        let labels: Vec<String> = again.read_with(cx, |v, cx| {
            v.fragment(cx).nodes.into_iter().filter(|(_, n)| n.author_id() == Some("fold-post")).filter_map(|(_, n)| n.label().map(str::to_string)).collect()
        });
        assert!(labels.iter().any(|l| l == "Show less"), "{labels:?}");
    }

    #[test]
    fn its_actions_are_named() {
        assert_eq!(actions()[0].id, "posts.jump_to_latest");
    }

    #[gpui::test]
    fn the_trees_focus_is_the_selected_post_while_the_thread_has_it(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "night"));
        let board = next_board::fixture();
        let (view, cx) = cx.add_window_view(|_, cx| ThreadView::new(board, "ch_28818", cx));
        cx.update(|window, cx| {
            next_ui::a11y::attach_untethered(window, cx, "test");
            next_ui::a11y::add_screen(cx, &view);
            window.draw(cx).clear();
            // nothing has GPUI's focus: the window's root view (here the posts), never the window's own node
            assert_eq!(next_ui::a11y::focused(cx, window), NodeId(A_ROOT), "nothing has the focus: the root view");
        });
        view.update(cx, |v, cx| v.select(Some(3), cx));
        cx.update(|window, cx| {
            window.focus(&view.read(cx).focus);
            window.draw(cx).clear();
            assert_eq!(next_ui::a11y::focused(cx, window), NodeId(A_POST0 + 3 * PER_POST));
        });
    }

    /// A jump's post is where you are (VEL-75's c): the mark's 3 pt bar down its leading edge, and selected, so the keys
    /// go on from it; its row flashes the mark's colour as it lands, fading over `FLASH_FOR` (none with Reduce Motion).
    /// Picking a post with the keys moves the bar there and stops the flash. A landed post scrolled out of sight a
    /// second after it landed is no longer a jump's (its chips come back), but it stays the place.
    #[gpui::test]
    fn a_jump_lands_marked_with_a_flash_and_the_keys_go_on_from_it(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "day"));
        let board = next_board::bench_fixture(300);
        let (view, cx) = cx.add_window_view(|_, cx| ThreadView::new(board, "ch_28818", cx));
        cx.simulate_resize(gpui::size(px(900.), px(800.)));
        let draw = |cx: &mut gpui::VisualTestContext| {
            view.update(cx, |_, cx| cx.notify());
            cx.update(|window, cx| window.draw(cx).clear());
        };
        let bar = |cx: &mut gpui::VisualTestContext| view.read_with(cx, |v, _| v.ctx.rects.borrow().get(&post::A_MARK).copied());
        let row = |cx: &mut gpui::VisualTestContext, ix: usize| view.read_with(cx, |v, _| v.ctx.rects.borrow().get(&post::base_of(ix)).copied());
        let on_edge = |bar: gpui::Bounds<gpui::Pixels>, row: gpui::Bounds<gpui::Pixels>| {
            let near = |a: gpui::Pixels, b: gpui::Pixels| (f32::from(a) - f32::from(b)).abs() < 0.5;
            near(bar.left(), row.left()) && near(bar.top(), row.top()) && near(bar.bottom(), row.bottom()) && near(bar.right(), row.right())
        };
        let flash = |cx: &mut gpui::VisualTestContext, ix: usize| view.read_with(cx, |v, _| v.item(ix).and_then(|it| it.flash));
        // the Mac's own setting doesn't decide the test
        view.update(cx, |v, _| v.reduce_motion = || false);
        draw(cx);

        // a jump: the bar on its leading edge, it's the selected post, and it flashes from its strongest
        view.update(cx, |v, cx| v.land(250, cx));
        draw(cx);
        let id = view.read_with(cx, |v, _| v.posts()[250].id.clone());
        view.read_with(cx, |v, _| assert_eq!((v.landed(), v.selected(), v.flashing()), (Some(id.as_str()), Some(250), Some(id.as_str())), "landed on, selected, flashing"));
        let at = row(cx, 250).expect("the landed post is drawn");
        assert!(bar(cx).is_some_and(|b| on_edge(b, at)), "the band across its row: {:?}, row {at:?}", bar(cx));
        // (the draws since it landed took some milliseconds, and the flash eases out fast: read it as it lands)
        view.update(cx, |v, _| {
            if let Some(f) = v.flash.as_mut() {
                f.1 = std::time::Instant::now();
            }
        });
        assert!(flash(cx, 250).is_some_and(|f| f > 0.95), "the flash at its strongest as it lands: {:?}", flash(cx, 250));
        assert!(view.read_with(cx, |v, _| v.item(250).is_some_and(|it| it.marked && !it.selected)), "marked, its chips not yet");

        // its flash fades, and is gone after FLASH_FOR
        view.update(cx, |v, _| {
            if let Some(f) = v.flash.as_mut() {
                f.1 = std::time::Instant::now() - post::FLASH_FOR / 2;
            }
        });
        assert!(flash(cx, 250).is_some_and(|f| f > 0. && f < 0.1), "half way: nearly gone (ease-out): {:?}", flash(cx, 250));
        view.update(cx, |v, _| {
            if let Some(f) = v.flash.as_mut() {
                f.1 = std::time::Instant::now() - post::FLASH_FOR;
            }
        });
        assert_eq!(flash(cx, 250), None, "after FLASH_FOR: no flash");
        draw(cx);
        assert_eq!(view.read_with(cx, |v, _| v.flash.clone()), None, "and the draw lets it go");
        assert!(bar(cx).is_some_and(|b| on_edge(b, at)), "the mark stays");

        // the keys pick the next post: the band there, bright as it lands (MB-1242), the jump's post no longer landed
        view.update(cx, |v, cx| v.land(250, cx));
        view.update(cx, |v, cx| v.select(Some(251), cx));
        draw(cx);
        let next = row(cx, 251).expect("the next post is drawn");
        let id = view.read_with(cx, |v, _| v.posts()[251].id.clone());
        assert_eq!(view.read_with(cx, |v, _| (v.landed().map(str::to_string), v.flashing().map(str::to_string))), (None, Some(id)), "picked with the keys: not a jump's, and it lands bright");
        assert!(bar(cx).is_some_and(|b| on_edge(b, next)), "the bar on the post the keys picked: {:?}, row {next:?}", bar(cx));
        assert!(view.read_with(cx, |v, _| v.item(251).is_some_and(|it| it.marked && it.selected && it.flash.is_some())), "marked, its chips");
        view.update(cx, |v, _| v.flash = None);
        view.update(cx, |v, cx| v.select(Some(251), cx));
        assert_eq!(view.read_with(cx, |v, _| v.flashing().map(str::to_string)), None, "picked again where it is: no flash");

        // with Reduce Motion: a jump lands marked, without its flash
        view.update(cx, |v, cx| {
            v.reduce_motion = || true;
            v.land(200, cx);
        });
        draw(cx);
        view.read_with(cx, |v, _| {
            assert_eq!((v.selected(), v.flashing()), (Some(200), None), "Reduce Motion: landed, no flash");
            assert!(v.item(200).is_some_and(|it| it.marked && it.flash.is_none()));
        });
        view.update(cx, |v, _| v.reduce_motion = || false);

        // landed again, then scrolled away: kept within the second it landed, a jump's no more after it, still the place
        view.update(cx, |v, cx| v.land(100, cx));
        draw(cx);
        view.update(cx, |v, cx| v.jump_to_latest(cx));
        draw(cx);
        draw(cx);
        assert!(view.read_with(cx, |v, _| v.landed().is_some()), "scrolled away within a second of landing: still a jump's");
        view.update(cx, |v, _| {
            let at = std::time::Instant::now().checked_sub(std::time::Duration::from_secs(2)).unwrap_or_else(std::time::Instant::now);
            if let Some(l) = v.landed.as_mut() {
                l.1 = at;
            }
        });
        draw(cx);
        assert_eq!(view.read_with(cx, |v, _| (v.landed().map(str::to_string), v.selected())), (None, Some(100)), "out of sight a second after landing: not a jump's, still the pick");
        assert_eq!(bar(cx), None, "out of sight: no bar drawn");
        assert!(view.read_with(cx, |v, _| v.item(100).is_some_and(|it| it.marked)), "still where you are");
    }

    /// A jump's flash: at its strongest as it lands, easing out (most of it gone in the first third), none from
    /// `FLASH_FOR` on.
    #[test]
    fn a_jumps_flash_eases_out_over_its_time() {
        use std::time::Duration;
        let at = |ms: u64| post::flash_at(Duration::from_millis(ms));
        assert_eq!(at(0), Some(1.));
        let (a, b, c) = (at(100).unwrap(), at(300).unwrap(), at(600).unwrap());
        assert!(1. > a && a > b && b > c && c > 0., "fading all the way: {a} {b} {c}");
        assert!(b < 0.2, "most of it gone in the first third: {b}");
        assert_eq!((at(700), at(2_000)), (None, None), "done at FLASH_FOR");
    }

    /// A jump that leaves the keys elsewhere lands on its grey bar, without a flash: blue only ever means the keys. When
    /// they come to the posts while it would still be flashing, it flashes the accent for what's left of it.
    #[gpui::test]
    fn a_jump_with_the_keys_elsewhere_lands_grey_without_a_flash(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "day"));
        let board = next_board::fixture();
        let (view, cx) = cx.add_window_view(|_, cx| ThreadView::new(board, "ch_28818", cx));
        let p = cx.update(|_, cx| palette(cx).clone());
        view.update(cx, |v, cx| {
            v.reduce_motion = || false;
            v.set_keys_here_in_draw(false);
            v.land(5, cx);
            let it = v.item(5).expect("the post");
            assert_eq!((it.marked, post::mark_color(&it, &p), it.flash), (true, Some(p.highlight), None), "the keys elsewhere: grey, no flash");
            v.set_keys_here_in_draw(true);
            let it = v.item(5).expect("the post");
            assert_eq!(post::mark_color(&it, &p), Some(p.accent), "the keys come: the accent");
            assert!(it.flash.is_some(), "and the flash, while it lasts");
        });
        cx.update(|window, cx| window.draw(cx).clear());
    }

    /// Opening a thread lands where it opens without a flash: only a jump flashes.
    #[gpui::test]
    fn a_thread_opening_lands_without_a_flash(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "day"));
        let board = next_board::fixture();
        let (view, cx) = cx.add_window_view(|_, cx| ThreadView::new(board, "ch_28818", cx));
        view.update(cx, |v, _| {
            v.reduce_motion = || false;
            v.opened_in_draw(2, true);
            let ix = v.selected().expect("landed where it opens");
            assert!(v.item(ix).is_some_and(|it| it.marked && it.flash.is_none()), "marked, no flash");
            assert_eq!(v.flashing(), None);
        });
        cx.update(|window, cx| window.draw(cx).clear());
    }

    /// A pinned post keeps its gold edge while it's marked: over the band, on the leading edge, both its row's height.
    #[gpui::test]
    fn a_marked_pinned_post_keeps_its_gold_edge_over_the_band(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "day"));
        let board = next_board::fixture();
        let (view, cx) = cx.add_window_view(|_, cx| ThreadView::new(board.clone(), "ch_28818", cx));
        cx.simulate_resize(gpui::size(px(900.), px(800.)));
        let last = view.read_with(cx, |v, _| v.posts.len() - 1);
        let id = view.read_with(cx, |v, _| v.posts()[last].id.clone());
        board.borrow_mut().pin_post(&id, false).expect("pinned");
        let draw = |cx: &mut gpui::VisualTestContext| {
            view.update(cx, |_, cx| cx.notify());
            cx.update(|window, cx| window.draw(cx).clear());
        };
        let rect = |cx: &mut gpui::VisualTestContext, id: u64| view.read_with(cx, |v, _| v.ctx.rects.borrow().get(&id).copied());
        let near = |a: gpui::Pixels, b: gpui::Pixels| (f32::from(a) - f32::from(b)).abs() < 0.5;
        draw(cx);
        assert_eq!(rect(cx, post::A_PIN_EDGE), None, "not marked: its own gold edge, under no bar");
        for keys in [true, false] {
            view.update(cx, |v, cx| {
                v.select(Some(last), cx);
                v.set_keys_here_in_draw(keys);
            });
            draw(cx);
            let (row, bar, gold) = (rect(cx, post::base_of(last)).expect("drawn"), rect(cx, post::A_MARK).expect("a bar"), rect(cx, post::A_PIN_EDGE).expect("a gold edge"));
            assert!(near(bar.left(), row.left()) && near(bar.right(), row.right()), "keys {keys}: the band across the row: {bar:?}, row {row:?}");
            assert!(near(gold.left(), row.left()) && near(gold.size.width, px(3.)), "keys {keys}: the gold edge over it, where it was: {gold:?}, row {row:?}");
            assert!(near(gold.top(), row.top()) && near(gold.bottom(), row.bottom()), "keys {keys}: its row's height: {gold:?}, row {row:?}");
        }
    }

    /// VoiceOver hears where you are: with the keys in the posts the marked post is Selected (as its bar is the
    /// accent's); with them elsewhere it isn't, and says "You are here" after its words (as its bar is grey), after
    /// "Pinned" when it's pinned.
    #[gpui::test]
    fn voiceover_hears_where_you_are_with_the_keys_elsewhere(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "day"));
        let board = next_board::fixture();
        let (view, cx) = cx.add_window_view(|_, cx| ThreadView::new(board.clone(), "ch_28818", cx));
        let draw = |cx: &mut gpui::VisualTestContext| {
            view.update(cx, |_, cx| cx.notify());
            cx.update(|window, cx| window.draw(cx).clear());
        };
        // (Selected, its description) of the drawn post `ix`
        let said = |cx: &mut gpui::VisualTestContext, ix: usize| {
            view.read_with(cx, |v, cx| {
                let base = v.ctx.seen.borrow().iter().find(|(_, i)| **i == ix).map(|(b, _)| *b).expect("drawn");
                v.fragment(cx).nodes.into_iter().find(|(id, _)| id.0 == base).map(|(_, n)| (n.is_selected() == Some(true), n.description().map(str::to_string)))
            })
        };
        let last = view.read_with(cx, |v, _| v.posts.len() - 1);
        view.update(cx, |v, cx| v.select(Some(last), cx));
        draw(cx);
        assert_eq!(said(cx, last), Some((true, None)), "the keys here: Selected");
        view.update(cx, |v, _| assert!(v.set_keys_here_in_draw(false)));
        draw(cx);
        assert_eq!(said(cx, last), Some((false, Some("You are here".into()))), "the keys elsewhere: where you are");
        assert_eq!(said(cx, last - 1).map(|(_, d)| d), Some(None), "only the marked post says it");
        let id = view.read_with(cx, |v, _| v.posts()[last].id.clone());
        board.borrow_mut().pin_post(&id, false).expect("pinned");
        draw(cx);
        assert_eq!(said(cx, last), Some((false, Some("Pinned. You are here".into()))), "pinned too");
        view.update(cx, |v, _| assert!(v.set_keys_here_in_draw(true)));
        draw(cx);
        assert_eq!(said(cx, last), Some((true, Some("Pinned".into()))), "the keys back: Selected, and pinned");
    }

    /// A side thread's posts have the keys while its own handle does (the app tells only the main stream's): the mark is
    /// the accent's then, grey while the keys are elsewhere.
    #[gpui::test]
    fn a_side_threads_mark_follows_its_own_focus(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "day"));
        let board = next_board::fixture();
        let root = board.borrow().posts("ch_28818").first().map(|p| p.id.clone()).expect("a post");
        let (view, cx) = cx.add_window_view(|_, cx| ThreadView::new_side(board, "ch_28818", &root, cx));
        let draw = |cx: &mut gpui::VisualTestContext| {
            view.update(cx, |_, cx| cx.notify());
            cx.update(|window, cx| window.draw(cx).clear());
        };
        view.update(cx, |v, cx| v.select(Some(0), cx));
        draw(cx);
        assert!(view.read_with(cx, |v, _| v.item(0).is_some_and(|it| it.marked && !it.keys)), "its handle unfocused: grey");
        cx.update(|window, cx| window.focus(&view.read(cx).focus));
        draw(cx);
        assert!(view.read_with(cx, |v, _| v.item(0).is_some_and(|it| it.marked && it.keys && it.selected)), "focused: the accent, its chips");
    }

    /// A link's reply in a side thread whose posts haven't come yet (a live board loads them as it opens: VEL-95):
    /// nothing picked meanwhile, and the reply selected once they're in, not the newest. Picking a post with the keys
    /// first forgets it, and so does waiting longer than WANTED_FOR.
    #[gpui::test]
    fn a_side_reply_asked_for_before_its_posts_came_is_selected_once_they_do(cx: &mut TestAppContext) {
        use next_board::Board as _;
        cx.update(|cx| next_theme::install(cx, "day"));
        let fixture = std::rc::Rc::new(std::cell::RefCell::new(next_board::FixtureBoard::new()));
        let board: SharedBoard = fixture.clone();
        let root = board.borrow().posts("ch_28818")[1].id.clone();
        let side = |b: &mut next_board::FixtureBoard, n| b.add_side("ch_28818", &root, n, "velocity", |i| format!("reply {i}"));
        // the reply the link names: the second of the three its side thread will have (as a board made the same way has them)
        let reply = {
            let mut probe = next_board::FixtureBoard::new();
            side(&mut probe, 3);
            probe.side_posts("ch_28818", &root)[2].id.clone()
        };
        let (view, cx) = cx.add_window_view(|_, cx| ThreadView::new_side(board.clone(), "ch_28818", &root, cx));
        view.update(cx, |v, cx| v.select_post(&reply, cx));
        assert_eq!(view.read_with(cx, |v, _| (v.selected(), v.wanted().map(str::to_string))), (None, Some(reply.clone())));
        side(&mut fixture.borrow_mut(), 3);
        view.update(cx, |v, cx| v.reload_quiet(cx));
        let at = view.read_with(cx, |v, _| v.selected().map(|i| v.posts()[i].id.clone()));
        assert_eq!(at, Some(reply), "the reply, not the newest");
        assert_eq!(view.read_with(cx, |v, _| (v.posts().len(), v.wanted().is_none())), (4, true), "the root and its three");
        // a post picked with the keys while one waits: that pick stands when the posts come
        view.update(cx, |v, cx| v.select_post("post_none_yet", cx));
        view.update(cx, |v, cx| v.select(Some(0), cx));
        assert!(view.read_with(cx, |v, _| v.wanted().is_none()), "forgotten");
        side(&mut fixture.borrow_mut(), 2);
        view.update(cx, |v, cx| v.reload_quiet(cx));
        assert_eq!(view.read_with(cx, |v, _| (v.selected(), v.posts().len())), (Some(0), 6));
        // one waited for past WANTED_FOR is forgotten: when it comes at last, nothing jumps to it
        let late = {
            let mut probe = next_board::FixtureBoard::new();
            side(&mut probe, 3);
            side(&mut probe, 2);
            let before: Vec<String> = probe.side_posts("ch_28818", &root).into_iter().map(|p| p.id).collect();
            side(&mut probe, 1);
            probe.side_posts("ch_28818", &root).into_iter().map(|p| p.id).find(|id| !before.contains(id)).unwrap()
        };
        view.update(cx, |v, cx| v.select_post(&late, cx));
        view.update(cx, |v, _| v.wanted.as_mut().unwrap().1 -= WANTED_FOR + std::time::Duration::from_secs(1));
        side(&mut fixture.borrow_mut(), 1);
        view.update(cx, |v, cx| v.reload_quiet(cx));
        assert!(view.read_with(cx, |v, _| v.posts().iter().any(|p| p.id == late)), "it came");
        assert_eq!(view.read_with(cx, |v, _| (v.selected(), v.wanted().is_none())), (None, true), "not picked: too late");
    }

    /// A marked post's bar (and a jump's flash) is on its own row: the day line and the "N new" line over it stay unmarked, as
    /// ThreadView.swift draws its dividers outside the message. Which posts start a day depends on this machine's zone,
    /// so the test finds one.
    #[gpui::test]
    fn a_marked_post_under_a_day_or_new_line_has_its_bar_on_its_row_only(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "day"));
        let board = next_board::bench_fixture(300);
        let (view, cx) = cx.add_window_view(|_, cx| ThreadView::new(board, "ch_28818", cx));
        cx.simulate_resize(gpui::size(px(900.), px(800.)));
        let draw = |cx: &mut gpui::VisualTestContext| {
            view.update(cx, |_, cx| cx.notify());
            cx.update(|window, cx| window.draw(cx).clear());
        };
        let rect = |cx: &mut gpui::VisualTestContext, id: u64| view.read_with(cx, |v, _| v.ctx.rects.borrow().get(&id).copied());
        let on_row = |bar: Option<gpui::Bounds<gpui::Pixels>>, row: gpui::Bounds<gpui::Pixels>| {
            let near = |a: gpui::Pixels, b: gpui::Pixels| (f32::from(a) - f32::from(b)).abs() < 0.5;
            bar.is_some_and(|bar| near(bar.top(), row.top()) && near(bar.bottom(), row.bottom()))
        };
        draw(cx);

        // a day's first post, landed on, then picked with the keys
        let ix = view.read_with(cx, |v, _| (1..v.posts().len()).rev().find(|&ix| v.item(ix).is_some_and(|it| it.new_day.is_some())));
        let ix = ix.expect("some post starts a day");
        view.update(cx, |v, cx| v.land(ix, cx));
        draw(cx);
        let row = rect(cx, post::base_of(ix)).expect("drawn");
        let landed = rect(cx, post::A_MARK);
        assert!(on_row(landed, row), "a jump's bar on the row, not over its day line: {landed:?}, row {row:?}");
        view.update(cx, |v, cx| v.select(Some(ix), cx));
        draw(cx);
        let row = rect(cx, post::base_of(ix)).expect("drawn");
        let mark = rect(cx, post::A_MARK);
        assert!(on_row(mark, row), "the keys' bar on the row, not over its day line: {mark:?}, row {row:?}");

        // opened with 2 unread: landed on the first, under its "N new" line
        view.update(cx, |v, _| v.opened_in_draw(2, false));
        draw(cx);
        let ix = view.read_with(cx, |v, _| v.new_line().and_then(|(id, _)| v.posts().iter().position(|p| p.id == id))).expect("a new line");
        let row = rect(cx, post::base_of(ix)).expect("drawn");
        let landed = rect(cx, post::A_MARK);
        assert!(on_row(landed, row), "the bar on the row, not over the new line: {landed:?}, row {row:?}");
    }

    /// MB-1125: a thread opened with its first unread further up than the posts its board holds (a live board holds the
    /// newest 200) reads back to it a page at a time, then lands on it under its "N new" line, as with every post here.
    #[gpui::test]
    fn an_open_whose_first_unread_is_further_up_than_held_reads_back_to_it(cx: &mut TestAppContext) {
        use next_board::pb::Channel;
        use next_board::{Board, Counts, FixtureBoard, Group, Pane, Project, Task};
        /// the last `held` of 30 posts, ten more each time older ones are asked for
        struct Partial(FixtureBoard, Vec<Post>, std::cell::Cell<usize>);
        impl Board for Partial {
            fn me(&self) -> String { self.0.me() }
            fn counts(&self) -> Counts { self.0.counts() }
            fn projects(&self) -> Vec<Project> { self.0.projects() }
            fn channels(&self) -> Vec<Channel> { self.0.channels() }
            fn groups(&self) -> Vec<Group> { self.0.groups() }
            fn inbox(&self) -> Vec<Thread> { self.0.inbox() }
            fn needs_you(&self) -> Vec<Thread> { self.0.needs_you() }
            fn tasks(&self, project: &str) -> Vec<Task> { self.0.tasks(project) }
            fn panes(&self) -> Vec<Pane> { self.0.panes() }
            fn posts(&self, _thread: &str) -> Vec<Post> { self.1[self.1.len() - self.2.get()..].to_vec() }
            fn reply(&mut self, thread: &str, text: &str) -> Option<Post> { self.0.reply(thread, text) }
            fn read(&mut self, thread: &str) { self.0.read(thread) }
            fn older(&self, _thread: &str, _to: Option<&str>) -> bool {
                let more = self.2.get() < self.1.len();
                self.2.set((self.2.get() + 10).min(self.1.len()));
                more
            }
        }
        cx.update(|cx| next_theme::install(cx, "day"));
        let posts: Vec<Post> = (1..=30)
            .map(|i| serde_json::from_value(serde_json::json!({"id": format!("post_{i}"), "channel": {"id": "ch_9"}, "author": {"id": "mem_290", "name": "loupe"},
                "createdAt": "2026-12-15T02:00:00Z", "blocks": [{"text": {"markdown": format!("post {i}")}}]})).unwrap())
            .collect();
        let board: SharedBoard = Rc::new(std::cell::RefCell::new(Partial(FixtureBoard::new(), posts, std::cell::Cell::new(10))));
        let (view, vcx) = cx.add_window_view(|_, cx| ThreadView::new(board, "ch_9", cx));
        vcx.simulate_resize(gpui::size(px(900.), px(1600.)));
        view.update(vcx, |v, _| v.opened_in_draw(25, false));
        assert_eq!(view.read_with(vcx, |v, _| v.new_line().map(|(id, _)| id.to_string())), None, "not yet: post_6 isn't held");
        // each page lands as the board moves
        for _ in 0..3 {
            view.update(vcx, |v, cx| v.reload_quiet(cx));
        }
        assert_eq!(view.read_with(vcx, |v, _| v.posts().len()), 30);
        assert_eq!(view.read_with(vcx, |v, _| v.new_line().map(|(id, n)| (id.to_string(), n))), Some(("post_6".into(), 25)), "landed on the first unread");
    }

    /// VEL-232: a post with one fenced line far wider than the thread, drawn, and the scroll its box keeps
    fn long_code(cx: &mut TestAppContext) -> (gpui::Entity<ThreadView>, &mut gpui::VisualTestContext) {
        use serde_json::json;
        cx.update(|cx| next_theme::install(cx, "day"));
        let long = format!("let words = \"{}\";", "lorem ipsum ".repeat(30));
        let post: Post = serde_json::from_value(json!({"id": "post_94147", "channel": {"id": "ch_30003"}, "author": {"id": "mem_290", "name": "loupe"},
            "createdAt": "2026-12-09T02:00:00Z", "blocks": [{"text": {"markdown": format!("Look:\n\n```rust\n{long}\nlet b = 2;\n```")}}]})).unwrap();
        let mut f = next_board::FixtureBoard::new();
        f.arrive(post);
        let board: next_board::SharedBoard = std::rc::Rc::new(std::cell::RefCell::new(f));
        let (view, cx) = cx.add_window_view(|_, cx| ThreadView::new(board, "ch_30003", cx));
        cx.simulate_resize(gpui::size(px(700.), px(700.)));
        for _ in 0..2 {
            cx.run_until_parked();
            cx.update(|window, cx| window.draw(cx).clear());
        }
        (view, cx)
    }

    /// the fenced code's key (`{post}-{block}-{piece}`, its box's id) and its scroll
    fn code_scroll(view: &gpui::Entity<ThreadView>, cx: &mut gpui::VisualTestContext) -> (String, gpui::ScrollHandle) {
        view.read_with(cx, |v, _| v.ctx().state.borrow().scrolls.iter().find(|(k, _)| k.starts_with("post_94147")).map(|(k, h)| (k.clone(), h.clone())))
            .expect("the code box keeps its scroll")
    }

    fn redraw(cx: &mut gpui::VisualTestContext) {
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear());
    }

    /// VEL-232: a code line wider than its box scrolls sideways: the rows keep their own width (a flex row, items at the
    /// start), where as a block they took the box's and gpui had nothing to scroll. A sideways swipe scrolls it; the
    /// wheel's up and down don't (they're the thread's). Its trailing edge fades while there's more, its leading once
    /// it's scrolled.
    #[gpui::test]
    fn a_long_code_line_scrolls_sideways_and_only_a_sideways_swipe_scrolls_it(cx: &mut TestAppContext) {
        use gpui::{ScrollDelta, ScrollWheelEvent, point};
        let (view, cx) = long_code(cx);
        let (_, h) = code_scroll(&view, cx);
        let max = h.max_offset().width;
        assert!(max > px(200.), "the long line is measured past the box: {max:?}");
        assert_eq!(blocks::fades(0., f32::from(max)), (false, true), "at the start, only the trailing edge fades");
        let b = h.bounds();
        let at = point(b.left() + px(40.), b.center().y);
        let wheel = |delta| ScrollWheelEvent { position: at, delta: ScrollDelta::Pixels(delta), ..Default::default() };
        cx.simulate_event(wheel(point(px(0.), px(-60.))));
        redraw(cx);
        assert_eq!(h.offset().x, px(0.), "the wheel's up and down don't scroll it sideways");
        cx.simulate_event(wheel(point(px(-120.), px(0.))));
        redraw(cx);
        assert_eq!(h.offset().x, px(-120.), "a sideways swipe (or shift+wheel) does");
        assert_eq!(blocks::fades(120., f32::from(max)), (true, true));
        cx.simulate_event(wheel(point(px(-5000.), px(0.))));
        redraw(cx);
        assert_eq!(h.offset().x, -max, "it stops at the line's end");
        assert_eq!(blocks::fades(f32::from(max), f32::from(max)), (true, false), "at the end, only the leading edge fades");
    }

    /// VEL-232: Wrap, left of Copy, wraps the code's lines in the box, which grows; again, they scroll sideways again.
    /// Both are nodes VoiceOver can press: "Wrap lines" (on or off) and "Copy code".
    #[gpui::test]
    fn wrap_wraps_a_code_blocks_lines_in_its_box_and_says_so(cx: &mut TestAppContext) {
        let (view, cx) = long_code(cx);
        let (key, h) = code_scroll(&view, cx);
        let width = h.bounds().size.width;
        let run = |view: &gpui::Entity<ThreadView>, cx: &mut gpui::VisualTestContext| {
            view.read_with(cx, |v, _| v.ctx().runs.borrow().iter().find(|r| r.post == "post_94147" && r.text.starts_with("let words")).map(|r| r.layout.bounds()))
                .expect("the code's run, painted")
        };
        let before = run(&view, cx);
        let wrap = view.read_with(cx, |v, _| v.ctx().code_nodes.borrow().iter().find(|(_, c)| c.key == key).map(|(id, _)| *id)).expect("its Wrap has a node");
        let node = |view: &gpui::Entity<ThreadView>, cx: &mut gpui::VisualTestContext, id: u64| {
            view.read_with(cx, |v, cx| v.fragment(cx).nodes.into_iter().find(|(n, _)| n.0 == id).map(|(_, n)| n)).expect("in the tree")
        };
        let n = node(&view, cx, wrap);
        assert_eq!((n.role(), n.label()), (Role::Button, Some(blocks::WRAP_LABEL)));
        assert_eq!(n.toggled(), Some(accesskit::Toggled::False), "off to start with");
        assert_eq!(node(&view, cx, wrap + blocks::PART_COPY).label(), Some(blocks::COPY_LABEL));
        // a click on Wrap, where it's drawn
        let b = view.read_with(cx, |v, _| v.ctx().rects.borrow().get(&wrap).copied()).expect("Wrap is drawn");
        assert!(b.size.width >= px(24.) && b.size.height >= px(24.), "a 24 pt target at least: {b:?}");
        cx.simulate_click(b.center(), gpui::Modifiers::none());
        redraw(cx);
        assert!(view.read_with(cx, |v, _| v.ctx().state.borrow().wrapped.contains(&key)));
        let after = run(&view, cx);
        assert!(after.size.height > before.size.height * 2., "its lines wrap, so it's taller: {before:?} to {after:?}");
        assert!(after.size.width <= width, "inside the box: {after:?}, the box {width:?} wide");
        assert_eq!(node(&view, cx, wrap).toggled(), Some(accesskit::Toggled::True), "on");
        // VoiceOver's press turns it off again
        assert!(view.update(cx, |v, cx| v.act(&click(wrap), cx)));
        redraw(cx);
        assert!(!view.read_with(cx, |v, _| v.ctx().state.borrow().wrapped.contains(&key)));
        assert_eq!(run(&view, cx).size.height, before.size.height, "one line again, scrolling sideways");
    }
}
