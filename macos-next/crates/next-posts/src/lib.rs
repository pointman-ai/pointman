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
pub mod ctx;
pub mod fmt;
pub mod fold;
pub mod grid;
pub mod hover;
pub mod md;
pub mod post;
pub mod ring;
pub mod status;
pub mod text;

use std::rc::Rc;

use gpui::{
    App, Context, Entity, FocusHandle, Focusable, IntoElement, ListAlignment, ListState, Render, Window, div, list,
    prelude::*, px, rems,
};
use next_actions::Action;
use next_board::{Post, PostActivity, SharedBoard, StatusLine, Thread};
use next_theme::palette;
use next_ui::a11y::{self, Fragment, Screen};
use next_ui::accesskit::{self, Action as A11yAction, Node, NodeId, Role};
use next_ui::{Rects, arect, forget};

pub use ctx::{PostCtx, PostEvent, PostItem, TextRegion};
pub use post::post_view;

use blocks::{OFF_APPROVE, OFF_DECLINE, OFF_FILE, OFF_OPTION, OFF_REACT, OFF_SIDE};
use post::{A_FOLD0, A_OFF0, A_PILL, A_POST0, A_ROOT, A_STATUS0, FOLDS, PER_POST, fold_node};

/// A post by the same person within this many seconds of the one before it has no name or face of its own.
const GROUP_SECONDS: i64 = 5 * 60;

type Handler = Rc<std::cell::RefCell<Rc<dyn Fn(PostEvent, &mut App)>>>;

pub struct ThreadView {
    board: SharedBoard,
    thread: Option<Thread>,
    posts: std::sync::Arc<Vec<Post>>,
    activity: Vec<PostActivity>,
    status: Vec<StatusLine>,
    ctx: Rc<PostCtx>,
    selected: Option<usize>,
    list: ListState,
    focus: FocusHandle,
    handler: Handler,
    hover: Entity<hover::RowHover>,
    /// a side thread's view: the post whose side thread it shows (Board::side_posts), else the thread's main stream
    side_of: Option<String>,
    /// the thread's posts still coming (Board::posts_loading): none yet, or older pages (VEL-64)
    loading: bool,
}

/// The screen: a thread's posts (the first thread of the first channel, until the app says which; the
/// `POINTMAN_NEXT_THREAD` variable picks another for the demo).
pub fn view(board: SharedBoard, cx: &mut App) -> Entity<ThreadView> {
    let thread = std::env::var("POINTMAN_NEXT_THREAD").ok().unwrap_or_else(|| {
        let b = board.borrow();
        b.channels().first().and_then(|c| b.threads(&c.id).first().map(|t| t.id.clone())).unwrap_or_default()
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
                            l3.scroll_to_reveal_item(ix);
                            v.selected = Some(ix);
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
        let mut v = ThreadView {
            board,
            thread: None,
            posts: Default::default(),
            activity: vec![],
            status: vec![],
            ctx: Rc::new(ctx),
            selected: None,
            list,
            focus: cx.focus_handle(),
            handler,
            hover: cx.new(|_| hover::RowHover::default()),
            side_of: None,
            loading: false,
        };
        v.load(thread);
        v
    }

    /// A post's side thread: the post first, then its replies (Board::side_posts).
    pub fn new_side(board: SharedBoard, thread: &str, root: &str, cx: &mut Context<Self>) -> ThreadView {
        let mut v = ThreadView::new(board, thread, cx);
        v.side_of = Some(root.to_string());
        v.load(thread);
        v
    }

    /// the post whose side thread this view shows, if it's a side thread's
    pub fn side_of(&self) -> Option<&str> {
        self.side_of.as_deref()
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

    /// The row at a window position, if it is in the list.
    pub fn hover_row(&self, pos: gpui::Point<gpui::Pixels>) -> Option<hover::HoverRow> {
        if !self.list.viewport_bounds().contains(&pos) {
            return None;
        }
        let start = self.list.logical_scroll_top().item_ix;
        for ix in start..self.posts.len() {
            let b = self.list.bounds_for_item(ix)?;
            if b.contains(&pos) {
                let time = self.item(ix).filter(|i| !i.show_header).map(|_| {
                    let at = self.posts[ix].created_at.as_option().map(|t| t.seconds).unwrap_or(0);
                    fmt::time(at, fmt::now())
                });
                return Some(hover::HoverRow { ix, bounds: b, time });
            }
            if b.top() > pos.y {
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
        let s1 = gpui::frame_stats::span("open: fresh_ctx");
        self.ctx = Rc::new(self.fresh_ctx(thread));
        drop(s1);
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
        self.list.reset(self.posts.len());
        self.selected = None;
    }

    /// The thread's posts read again, keeping your place (VEL-64): following the newest, the list goes on following it;
    /// scrolled up, the post at the top stays where it was, whatever came in below or above it, and the selected post
    /// stays selected. When nothing in this thread changed (most of the board's changes are elsewhere's), the list
    /// isn't touched at all. Every reload once put the list back at its newest, pulling you down as you scrolled up.
    fn reread(&mut self, thread: &str) {
        let (before, before_activity) = (self.posts.clone(), std::mem::take(&mut self.activity));
        let selected = self.selected.and_then(|i| self.posts.get(i)).map(|p| p.id.clone());
        let place = self.place();
        self.read(thread);
        if std::sync::Arc::ptr_eq(&before, &self.posts) && before_activity == self.activity {
            return;
        }
        self.list.reset(self.posts.len());
        if let Some((post, offset_in_item)) = place {
            if let Some(item_ix) = self.posts.iter().position(|p| p.id == post) {
                self.list.scroll_to(gpui::ListOffset { item_ix, offset_in_item });
            }
        }
        self.selected = selected.and_then(|s| self.posts.iter().position(|p| p.id == s));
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
        let s1 = gpui::frame_stats::span("load: find the thread (all channels' threads cloned)");
        self.thread = b.channels().iter().flat_map(|c| b.threads(&c.id)).find(|t| t.id == thread);
        drop(s1);
        let s1 = gpui::frame_stats::span("load: board.posts");
        self.posts = match &self.side_of {
            Some(root) => std::sync::Arc::new(b.side_posts(thread, root)),
            None => b.posts_shared(thread),
        };
        drop(s1);
        let s1 = gpui::frame_stats::span("load: activity + status");
        self.activity = b.activity(thread);
        // who's at work is the thread's, under its main stream: not a side thread's
        self.status = if self.side_of.is_some() { vec![] } else { b.status(thread) };
        self.loading = self.side_of.is_none() && b.posts_loading(thread);
        drop(s1);
    }

    /// What the thread says while its posts are coming: "Loading posts…" with none here yet, else None (VEL-64).
    pub fn loading_line(&self) -> Option<&'static str> {
        (self.loading && self.posts.is_empty()).then_some("Loading posts…")
    }

    /// The header's count: "12 posts", and "· loading older…" while older pages are still coming (VEL-64).
    pub fn count_line(&self) -> String {
        let count = self.posts.len();
        if self.loading && count > 0 { format!("{count} posts · loading older…") } else { format!("{count} posts") }
    }

    /// asks the board again
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        self.ctx.ring.borrow_mut().take();
        self.board.borrow_mut().refresh();
        let id = self.ctx.thread.clone();
        self.reread(&id);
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
        self.status_changed(cx);
    }

    pub fn select(&mut self, ix: Option<usize>, cx: &mut Context<Self>) {
        let was = self.selected;
        self.selected = ix.filter(|i| *i < self.posts.len());
        // the ring is the selected post's
        if self.selected != was {
            self.ctx.ring.borrow_mut().take();
        }
        if let Some(i) = self.selected {
            self.list.scroll_to_reveal_item(i);
        }
        cx.notify();
    }

    /// the selected post's index, if one is
    pub fn selected(&self) -> Option<usize> {
        self.selected
    }

    /// scrolls the posts by `dy` pixels, as a wheel event does (positive: towards older posts)
    pub fn scroll_by(&mut self, dy: gpui::Pixels, cx: &mut Context<Self>) {
        self.list.scroll_by(dy);
        cx.notify();
    }

    /// A jump's post (a link to it): selected, at the top of the posts (the list fills from the bottom when it's one of
    /// the newest). Put there exactly, whatever rows between have been drawn: `scroll_to_reveal_item` counts a row not
    /// drawn yet as no height, so going far down a long thread it stops short.
    pub fn land(&mut self, ix: usize, cx: &mut Context<Self>) {
        self.land_in_draw(ix);
        cx.notify();
    }

    /// `land` from inside a draw that draws this view afresh after it (see `open_in_draw`)
    pub fn land_in_draw(&mut self, ix: usize) {
        if ix < self.posts.len() {
            self.selected = Some(ix);
            self.list.scroll_to(gpui::ListOffset { item_ix: ix, offset_in_item: px(0.) });
        }
    }

    /// To the newest post: the list's end, exactly (as `land`)
    pub fn jump_to_latest(&mut self, cx: &mut Context<Self>) {
        self.list.scroll_to(gpui::ListOffset { item_ix: self.posts.len(), offset_in_item: px(0.) });
        cx.notify();
    }

    pub fn posts(&self) -> &[Post] {
        &self.posts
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
        self.list.scroll_to_reveal_item(ix);
        cx.notify();
        Ok(ring::said(&item, &all))
    }

    /// ↩ with an item ringed: what a click on it asks goes to the app (`on_event`), and the ring goes. False: none is.
    pub fn ring_open(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(item) = self.ringed() else { return false };
        self.ring_off(cx);
        let on = self.ctx.on_event.clone();
        cx.defer(move |cx| on(item.opens, cx));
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

    fn item(&self, ix: usize) -> Option<PostItem> {
        let post = self.posts.get(ix)?.clone();
        let author = |p: &Post| p.author.as_option().map(|a| a.id.clone());
        let at = |p: &Post| p.created_at.as_option().map(|t| t.seconds).unwrap_or(0);
        let same_before = ix > 0 && {
            let before = &self.posts[ix - 1];
            author(before) == author(&post)
                && at(&post) - at(before) < GROUP_SECONDS
                && before.reply_to.as_option().map(|r| &r.id) == post.reply_to.as_option().map(|r| &r.id)
        };
        let quote = post.reply_to.as_option().and_then(|r| {
            let q = self.posts.iter().find(|p| p.id == r.id)?;
            let who = q.author.as_option().map(|a| self.ctx.member_handle(&a.id, &a.name)).unwrap_or_default();
            let words: String = next_board::post_text(q).replace('\n', " ").chars().take(90).collect();
            Some((who, words))
        });
        let activity = self.activity.iter().find(|a| a.post.as_option().is_some_and(|p| p.id == post.id)).cloned();
        Some(PostItem { post, activity, index: ix, show_header: !same_before || quote.is_some(), quote, ctx: self.ctx.clone() })
    }
}

impl Focusable for ThreadView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for ThreadView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        forget(&self.ctx.rects, A_ROOT..A_POST0 + 10_000);
        self.ctx.seen.borrow_mut().clear();
        self.ctx.text_map.borrow_mut().clear();
        a11y::request(window, cx);
        let p = palette(cx);
        let me = cx.entity();
        let title = self.thread.as_ref().map(|t| t.title.clone()).unwrap_or_default();
        // one line is its row; more fold into the pill, their rows above it while it's open
        let status = if status::folds(&self.status) {
            let open = status::pill_open(cx, &self.ctx.thread, &self.status);
            let mut rows = if open { status::status_rows(&self.status, &self.ctx, &p) } else { vec![] };
            rows.push(status::pill(&self.status, open, &self.ctx, &p));
            rows
        } else {
            status::status_rows(&self.status, &self.ctx, &p)
        };
        div()
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .gap(rems(0.6))
                    .px(rems(1.0))
                    .py(rems(0.6))
                    .border_b_1()
                    .border_color(p.edge)
                    .child(div().text_size(rems(1.0)).font_weight(gpui::FontWeight::SEMIBOLD).child(title))
                    .child(div().text_size(rems(0.75)).text_color(p.dim).child(self.count_line())),
            )
            .child(
                div().relative().flex_1().w_full().child(next_ui::track(&self.ctx.rects, A_ROOT)).child(
                list(self.list.clone(), move |ix, _, cx| {
                    gpui::frame_stats::count("posts: item built");
                    let Some(item) = me.read(cx).item(ix) else { return div().into_any_element() };
                    let selected = me.read(cx).selected == Some(ix);
                    let el = post_view(&item, cx);
                    if selected {
                        let p = palette(cx);
                        div().border_l_2().border_color(p.accent).child(el).into_any_element()
                    } else {
                        el
                    }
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
            .when(!status.is_empty(), |d| {
                d.child(div().flex().flex_col().items_center().gap(rems(0.4)).px(rems(1.0)).py(rems(0.5)).children(status))
            })
    }
}

fn text_of(p: &Post) -> String {
    next_board::post_text(p)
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
                n.set_label(format!("{who}, {}: {words}", fmt::time(at, now)));
                if let Some(side) = self.ctx.board.borrow().pinned(&post.id) {
                    n.set_description(post::pin_words(side));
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
            n.set_label(format!("{who}, {}: {}", fmt::time(at, now), text_of(post)));
            n.add_action(A11yAction::ScrollIntoView);
            n.add_action(A11yAction::Click);
            n.add_action(A11yAction::Focus);
            n.set_selected(self.selected == Some(ix));
            if let Some(side) = self.ctx.board.borrow().pinned(&post.id) {
                n.set_description(post::pin_words(side));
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
                        let s = act.and_then(|a| a.side.as_option());
                        k.set_label(match s {
                            Some(s) => format!(
                                "{}{}, opens the side thread",
                                if s.count == 1 { "1 reply".to_string() } else { format!("{} replies", s.count) },
                                if s.unread > 0 { format!(", {} new", s.unread) } else { String::new() }
                            ),
                            None => "Side thread".into(),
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
                    OFF_DECLINE => k.set_label("Decline"),
                    o if (OFF_FILE..OFF_FILE + 5).contains(&o) => {
                        k.set_role(Role::Image);
                        k.set_label(self.file_label(post, (o - OFF_FILE) as usize));
                    }
                    _ => continue,
                }
                nodes.push((NodeId(id), k));
                kids.push(NodeId(id));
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
            }
            n.set_children(kids);
            nodes.push((NodeId(base), n));
            top.push(NodeId(base));
        }
        let now = fmt::now();
        for (i, l) in self.status.iter().enumerate() {
            let id = A_STATUS0 + i as u64;
            let Some(b) = rects.get(&id) else { continue };
            let (headline, detail, _) = status::words(l, now);
            let who = l.member.as_option().map(|m| m.name.clone()).unwrap_or_default();
            let mut n = Node::new(Role::Status);
            n.set_label(format!("{who}: {headline}, {detail}"));
            n.set_bounds(arect(*b));
            nodes.push((NodeId(id), n));
            top.push(NodeId(id));
        }
        // the pill they fold into: its counts, as VoiceOver reads them (Swift's status-pill)
        if let Some(b) = rects.get(&A_PILL) {
            let open = status::pill_open(cx, &self.ctx.thread, &self.status);
            let mut n = Node::new(Role::Button);
            n.set_label(status::counts(&self.status).into_iter().map(|(k, c)| k.count(c)).collect::<Vec<_>>().join(", "));
            n.set_description(if open { "Hides them" } else { "Shows each" });
            n.set_author_id("status-pill");
            n.set_expanded(open);
            n.add_action(A11yAction::Click);
            n.set_bounds(arect(*b));
            nodes.push((NodeId(A_PILL), n));
            top.push(NodeId(A_PILL));
        }
        let mut list = Node::new(Role::List);
        list.set_label(match &self.side_of {
            Some(_) => format!("Side thread in {}", self.thread.as_ref().map(|t| t.title.as_str()).unwrap_or("the thread")),
            None => {
                let title = self.thread.as_ref().map(|t| t.title.as_str()).unwrap_or("the thread");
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
        // the status pill, and a long post's Show more: before the posts' ids, whose range they're in
        if id == A_PILL {
            return req.action == A11yAction::Click && self.toggle_status(cx).is_ok();
        }
        if id == ring::A_RING {
            return req.action == A11yAction::Click && self.ring_open(cx);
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
                        self.list.scroll_to_reveal_item(i);
                        cx.notify();
                    } else {
                        // a click or focus on a row selects it, which scrolls it into view
                        self.select(Some(i), cx);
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
            o if (OFF_OPTION..OFF_OPTION + 5).contains(&o) => PostEvent::Answer { post: post.id.clone(), option: (o - OFF_OPTION) as i32 + 1 },
            OFF_APPROVE => PostEvent::Decide { post: post.id.clone(), approve: true },
            OFF_DECLINE => PostEvent::Decide { post: post.id.clone(), approve: false },
            o if (OFF_FILE..OFF_FILE + 5).contains(&o) => match self.file_id(&post, (o - OFF_FILE) as usize) {
                Some(f) => PostEvent::OpenFile(f),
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
                    _ => {}
                }
            }
        }
        String::new()
    }

    fn file_id(&self, post: &Post, i: usize) -> Option<String> {
        use next_board::pb::__buffa::oneof::block::Family;
        let mut n = 0;
        for b in &post.blocks {
            if let Some(Family::Files(f)) = &b.family {
                for fr in &f.files {
                    if n == i {
                        return fr.file.as_option().map(|x| x.id.clone());
                    }
                    n += 1;
                }
            }
        }
        None
    }

    fn file_label(&self, post: &Post, i: usize) -> String {
        use next_board::pb::__buffa::oneof::block::Family;
        let mut n = 0;
        for b in &post.blocks {
            if let Some(Family::Files(f)) = &b.family {
                for fr in &f.files {
                    if n == i {
                        let id = fr.file.as_option().map(|x| x.id.clone()).unwrap_or_default();
                        // its name, never its id (file_9001 says nothing to VoiceOver)
                        return fr.alt.clone().or_else(|| self.ctx.file_name(&id)).unwrap_or_else(|| "File".into());
                    }
                    n += 1;
                }
            }
        }
        String::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::TestAppContext;

    #[gpui::test]
    fn every_block_draws_and_words_are_mapped(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "night"));
        let board = next_board::fixture();
        let (view, cx) = cx.add_window_view(|_, cx| ThreadView::new(board, "thr_30003", cx));
        cx.update(|window, cx| window.draw(cx).clear());
        view.read_with(cx, |v, _| {
            assert_eq!(v.posts().len(), 11);
            let seen = v.ctx().seen.borrow().len();
            assert!(seen > 0, "posts were drawn");
            assert!(!v.ctx().text_regions().is_empty(), "the text map has the words on screen");
        });
    }

    /// VEL-61: a frame builds the posts it shows, never the thread. Opening a 1,000-post thread (a click) builds those on
    /// screen and at most 2 more; a jump to its middle or its oldest may also build, once, the posts in the list's 600 pt
    /// overdraw above and below, to measure them; drawn again, exactly those on screen. A view that built every post, a
    /// list told to measure all, or a much bigger overdraw fails.
    #[gpui::test]
    fn a_1000_post_thread_builds_only_the_posts_in_view(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "day"));
        let board = next_board::bench_fixture(1000);
        let (view, cx) = cx.add_window_view(|_, cx| ThreadView::new(board, "thr_28818", cx));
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
        frame(cx, 999, 2, "opened at the newest", &|cx| view.update(cx, |v, cx| v.open("thr_28818", cx)));
        frame(cx, 999, 0, "the newest drawn again", &|cx| cx.update(|window, cx| window.draw(cx).clear()));
        frame(cx, 500, 8, "a jump to the middle", &|cx| view.update(cx, |v, cx| v.land(500, cx)));
        frame(cx, 500, 0, "the middle drawn again", &|cx| cx.update(|window, cx| window.draw(cx).clear()));
        frame(cx, 0, 8, "a jump to the oldest", &|cx| view.update(cx, |v, cx| v.land(0, cx)));
        frame(cx, 0, 0, "the oldest drawn again", &|cx| cx.update(|window, cx| window.draw(cx).clear()));
    }

    /// VEL-64: scrolled up in a thread, the board changing (anything: a live board reloads the thread on every event)
    /// keeps the post at the top where it was, a new post below included; at the newest, a new post is followed. Every
    /// reload once put the list back at its newest, so scrolling up was pulled down again.
    #[gpui::test]
    fn scrolled_up_the_board_changing_keeps_your_place_and_at_the_newest_a_new_post_is_followed(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "day"));
        let board = next_board::bench_fixture(300);
        let (view, cx) = cx.add_window_view(|_, cx| ThreadView::new(board.clone(), "thr_28818", cx));
        cx.simulate_resize(gpui::size(px(900.), px(800.)));
        let draw = |cx: &mut gpui::VisualTestContext| cx.update(|window, cx| window.draw(cx).clear());
        let top = |cx: &mut gpui::VisualTestContext| {
            view.read_with(cx, |v, _| {
                let t = v.list.logical_scroll_top();
                (v.posts().get(t.item_ix).map(|p| p.id.clone()), t.offset_in_item)
            })
        };
        let send = |text: &str| {
            board.borrow_mut().send("thr_28818", next_board::Outgoing { text: text.into(), ..Default::default() }).unwrap();
        };
        draw(cx);
        // scrolled up a little, as a wheel does
        view.update(cx, |v, cx| v.scroll_by(px(-700.), cx));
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

    /// VEL-64: a thread whose posts are still coming says "Loading posts…", in the window and to VoiceOver, rather than
    /// showing an empty list; with some here and older ones coming, its count says so; all here, it's quiet again.
    #[gpui::test]
    fn a_thread_whose_posts_are_coming_says_its_loading(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "day"));
        let fixture = std::rc::Rc::new(std::cell::RefCell::new(next_board::FixtureBoard::new()));
        fixture.borrow_mut().posts_coming = vec!["thr_new".into(), "thr_30003".into()];
        let board: SharedBoard = fixture.clone();
        let (view, cx) = cx.add_window_view(|_, cx| ThreadView::new(board, "thr_new", cx));
        cx.update(|window, cx| window.draw(cx).clear());
        view.read_with(cx, |v, cx| {
            assert_eq!(v.loading_line(), Some("Loading posts…"));
            let f = v.fragment(cx);
            let (_, list) = f.nodes.iter().find(|(id, _)| id.0 == A_ROOT).unwrap();
            assert!(list.label().is_some_and(|l| l.ends_with(": Loading posts…")), "{:?}", list.label());
        });
        view.update(cx, |v, cx| v.open("thr_30003", cx));
        view.read_with(cx, |v, _| {
            assert_eq!(v.loading_line(), None, "some posts here");
            assert_eq!(v.count_line(), "11 posts · loading older…");
        });
        fixture.borrow_mut().posts_coming.clear();
        view.update(cx, |v, cx| v.reload_quiet(cx));
        view.read_with(cx, |v, _| assert_eq!((v.loading_line(), v.count_line().as_str()), (None, "11 posts")));
    }

    #[gpui::test]
    fn the_planning_thread_draws(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "day"));
        let board = next_board::fixture();
        let (view, cx) = cx.add_window_view(|_, cx| ThreadView::new(board, "thr_28818", cx));
        cx.update(|window, cx| window.draw(cx).clear());
        view.read_with(cx, |v, _| assert!(v.posts().len() > 50));
    }

    #[gpui::test]
    fn the_tree_has_one_node_per_post_and_offscreen_ones_scroll(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "day"));
        let board = next_board::fixture();
        let (view, cx) = cx.add_window_view(|_, cx| ThreadView::new(board, "thr_28818", cx));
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
        let (view, cx) = cx.add_window_view(|_, cx| ThreadView::new(board, "thr_28818", cx));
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

    fn click(id: u64) -> accesskit::ActionRequest {
        accesskit::ActionRequest { action: A11yAction::Click, target_tree: accesskit::TreeId::ROOT, target_node: NodeId(id), data: None }
    }

    #[gpui::test]
    fn three_status_lines_fold_into_a_pill_and_a_click_opens_it(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "night"));
        let board = next_board::fixture();
        let (view, cx) = cx.add_window_view(|_, cx| ThreadView::new(board, "thr_28818", cx));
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

    #[gpui::test]
    fn a_long_post_folds_and_show_more_opens_it(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "night"));
        let board = next_board::fixture();
        let (view, cx) = cx.add_window_view(|_, cx| ThreadView::new(board, "thr_28818", cx));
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
        let (again, cx) = cx.add_window_view(|_, cx| ThreadView::new(next_board::fixture(), "thr_28818", cx));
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
        let (view, cx) = cx.add_window_view(|_, cx| ThreadView::new(board, "thr_28818", cx));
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
}
