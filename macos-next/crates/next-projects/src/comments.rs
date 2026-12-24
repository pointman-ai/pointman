//! A task's comments on its card (VEL-86), as the Swift app's task card has them (ProjectItem.swift): under what the
//! task is, its own thread's posts, oldest first, then a box to add one ("Comment on VEL-40"). Before anyone has
//! commented: "No comments yet", and the box's first comment makes the task's thread (next-board's tasks.rs), so
//! opening the card posts nothing. Each post is drawn as a thread draws it (next-posts' `post_view`); what a click on
//! one asks (a link, a reaction) goes to the app as a [`CommentEvent`].

use std::rc::Rc;

use gpui::{AnyElement, Context, Entity, EventEmitter, Focusable, IntoElement, Window, div, prelude::*};
use next_board::tasks::{comments_at, task_thread, thread_of};
use next_board::Task;
use next_posts::ctx::{PostCtx, PostEvent, PostItem};
use next_reply::{ReplyBox, Sent, Target};
use next_theme::Palette;
use next_theme::tokens::{Space, TypeStyle, Typed, pt};

use crate::ProjectsView;

/// What the comments ask of the app: a post's click (a link, a reaction, its side thread…), or the box, once, as it's
/// made (so the app can give it the reply box's keys and its accessibility).
pub enum CommentEvent {
    Post(PostEvent),
    Made(Entity<ReplyBox>),
}
impl EventEmitter<CommentEvent> for ProjectsView {}

/// The card's comments: the task, where its comments go (its thread, or `task:<id>` before it has one), the box, and
/// the posts' context for that thread.
pub struct Comments {
    pub task: String,
    pub at: String,
    pub reply: Entity<ReplyBox>,
    ctx: Option<Rc<PostCtx>>,
}

/// "Comment on VEL-40" (Composer's placeholder on the Mac)
pub fn placeholder(t: &Task) -> String {
    format!("Comment on {}", if t.r#ref.is_empty() { "it" } else { &t.r#ref })
}

/// The task as the board has it now (its thread may have come since the board was read).
fn fresh(view: &ProjectsView, t: &Task) -> Task {
    view.board.borrow().tasks(&view.key).into_iter().find(|x| x.id == t.id).unwrap_or_else(|| t.clone())
}

impl ProjectsView {
    /// The box for this task's comments, pointed at where they go now: made the first time (the app hears of it), and
    /// pointed again when the task or its thread changes.
    fn comments_for(&mut self, t: &Task, cx: &mut Context<Self>) -> Entity<ReplyBox> {
        let at = comments_at(t);
        if let Some(c) = self.comments.as_mut() {
            if c.task != t.id || c.at != at {
                let moved_on = c.task != t.id;
                c.task = t.id.clone();
                c.at = at.clone();
                c.ctx = None;
                let (reply, ph) = (c.reply.clone(), placeholder(t));
                reply.update(cx, |r, cx| {
                    r.call(Some(ph), cx);
                    if moved_on || !at.starts_with(next_board::tasks::TASK_THREAD) {
                        r.open_quiet(Target::thread(&at), cx);
                    }
                });
            }
            return c.reply.clone();
        }
        let reply = self.make_box(cx);
        let ph = placeholder(t);
        reply.update(cx, |r, cx| {
            r.call(Some(ph), cx);
            r.open_quiet(Target::thread(&at), cx);
        });
        // a comment sent: the task's thread may be new, so its card reads the board again and the box follows it there
        cx.subscribe(&reply, |v: &mut ProjectsView, _, _: &Sent, cx| {
            v.load_items();
            cx.notify();
        })
        .detach();
        // ⎋ with no list open: the keys go back to the card, the draft kept (as a thread's box gives them to its posts)
        cx.subscribe(&reply, |v: &mut ProjectsView, _, _: &next_reply::Left, cx| {
            v.keys_back = true;
            cx.notify();
        })
        .detach();
        cx.emit(CommentEvent::Made(reply.clone()));
        self.comments = Some(Comments { task: t.id.clone(), at, reply: reply.clone(), ctx: None });
        reply
    }

    /// A reply box: its drafts kept as the window's are (a test's in memory only).
    fn make_box(&self, cx: &mut Context<Self>) -> Entity<ReplyBox> {
        #[cfg(not(test))]
        return next_reply::view(self.board.clone(), cx);
        #[cfg(test)]
        return next_reply::view_with(self.board.clone(), next_reply::drafts::Drafts::default(), cx);
    }

    /// The posts' context for the task's thread, made once per thread: a click on a post goes to the app.
    pub(crate) fn comments_ctx(&mut self, thread: &str, cx: &mut Context<Self>) -> Rc<PostCtx> {
        if let Some(ctx) = self.comments.as_ref().and_then(|c| c.ctx.clone()).filter(|c| c.thread == thread) {
            return ctx;
        }
        let mut ctx = PostCtx::new(self.board.clone(), thread);
        let me = cx.weak_entity();
        ctx.on_event = Rc::new(move |e, cx| {
            let _ = me.update(cx, |_, cx| cx.emit(CommentEvent::Post(e)));
        });
        let ctx = Rc::new(ctx);
        if let Some(c) = self.comments.as_mut() {
            c.ctx = Some(ctx.clone());
        }
        ctx
    }

    /// A task's card alone, as a task panel shows it (Swift's item panel): its panel's bar names it, so no header, and no
    /// Back to a board (⎋ does nothing of its own).
    pub fn card_only(&mut self, on: bool, cx: &mut Context<Self>) {
        self.card_only = on;
        cx.notify();
    }

    /// The open task's comment box, once it's been drawn: the app puts it in the window's accessibility tree.
    pub fn comment_box(&self) -> Option<Entity<ReplyBox>> {
        self.comments.as_ref().filter(|_| matches!(self.page, crate::Page::Task(_))).map(|c| c.reply.clone())
    }

    /// Whether the comment box has the keys: the card's own keys (⎋ Back, ⌘→) leave them to it.
    pub fn typing_comment(&self, window: &Window, cx: &gpui::App) -> bool {
        self.comments.as_ref().is_some_and(|c| c.reply.focus_handle(cx).contains_focused(window, cx))
    }

    /// The card's scroll with its comments under what it is, and the box below it.
    pub(crate) fn with_comments(&mut self, card: gpui::Stateful<gpui::Div>, t: &Task, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let t = fresh(self, t);
        let reply = self.comments_for(&t, cx);
        let posts = thread_of(&t).map(|th| (th.clone(), self.board.borrow().posts(&th))).unwrap_or_default();
        // Swift's Activity: its label and a rule, then the thread's posts (or "No comments yet")
        let mut list = div()
            .flex()
            .flex_col()
            .gap(pt(Space::XS))
            .child(div().typed(TypeStyle::Label, p).text_color(p.dim).child(next_theme::tokens::label("Activity")))
            .child(div().h(gpui::px(1.)).w_full().bg(p.quaternary));
        if posts.1.is_empty() {
            list = list.child(div().py(pt(Space::M)).typed(TypeStyle::Subheadline, p).text_color(p.dim).child("No comments yet"));
        }
        if !posts.1.is_empty() {
            let ctx = self.comments_ctx(&posts.0, cx);
            for (ix, post) in posts.1.iter().enumerate() {
                let item = PostItem {
                    post: post.clone(),
                    draft: false,
                    roster: None,
                    in_roster: false,
                    activity: None,
                    index: ix,
                    show_header: true,
                    quote: None,
                thread_of: None,
                    selected: false,
                    landed: false,
                    marked: false,
                    keys: false,
                    flash: None,
                    editing: false,
                    new_day: None,
                    new_posts: None,
                    in_side: false,
                    side_replies: None,
                    ctx: ctx.clone(),
                };
                list = list.child(next_posts::post::post_view(&item, cx));
            }
        }
        // Swift's ↓ over the box while there's more of the card below: it scrolls to the end
        let more = crate::card::more_below(&self.card_scroll).then(|| {
            let tag = self.node(crate::card::A_MORE_BELOW, next_ui::accesskit::Role::Button, "Scroll to the end".into(), false, true);
            div()
                .id("projects-task-more-below")
                .absolute()
                .right(pt(Space::L))
                .bottom(pt(Space::S))
                .flex()
                .items_center()
                .justify_center()
                .size(pt(32.))
                .rounded_full()
                .cursor_pointer()
                .bg(p.top)
                .border_1()
                .border_color(p.edge)
                .shadow_md()
                .child(tag)
                .child(next_theme::icon("arrow.down").size(TypeStyle::Body.size()).color(p.text))
                .on_click(cx.listener(|v, _, _, cx| {
                    v.card_scroll.scroll_to_bottom();
                    cx.notify();
                }))
        });
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(div().relative().flex_1().min_h_0().child(card.child(list)).children(more))
            // a click in the box is the box's: the card doesn't take the keys back from it
            .child(div().on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation()).child(reply))
            .into_any_element()
    }
}

/// Where a task's comments go, for a task not loaded (a ref): `task:<ref>`.
pub fn comments_of(task: &str) -> String {
    task_thread(task)
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use gpui::{TestAppContext, VisualTestContext};
    use next_board::{Board, FixtureBoard, SharedBoard};
    use next_ui::a11y::Screen;

    use super::*;

    struct Host(Entity<ProjectsView>);
    impl Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size_full().child(self.0.clone())
        }
    }

    /// A drawn window on the fixture's VEL-40 (no comments yet), the fixture kept to see what's asked of core, and what
    /// the card told the app.
    fn card(cx: &mut TestAppContext) -> (Entity<ProjectsView>, Rc<RefCell<FixtureBoard>>, Rc<RefCell<Vec<String>>>, &mut VisualTestContext) {
        cx.update(|cx| {
            next_theme::install(cx, "night");
            next_ui::text_input::bind_keys(cx);
        });
        let fixture = Rc::new(RefCell::new(FixtureBoard::new()));
        let board: SharedBoard = fixture.clone();
        let (host, cx) = cx.add_window_view(|_, cx| Host(crate::view(board, cx)));
        cx.simulate_resize(gpui::size(gpui::px(900.), gpui::px(900.)));
        let v = host.read_with(cx, |h, _| h.0.clone());
        let heard = Rc::new(RefCell::new(vec![]));
        let h = heard.clone();
        cx.update(|_, cx| {
            cx.subscribe(&v, move |_, e: &CommentEvent, _| {
                h.borrow_mut().push(match e {
                    CommentEvent::Made(_) => "made".to_string(),
                    CommentEvent::Post(p) => format!("{p:?}"),
                })
            })
            .detach()
        });
        v.update(cx, |v, cx| {
            v.open_project("VEL", cx);
            let id = v.tasks().iter().find(|t| t.r#ref == "VEL-40").map(|t| t.id.clone()).expect("VEL-40");
            v.open_task(&id, cx);
        });
        cx.update(|window, cx| window.draw(cx).clear());
        (v, fixture, heard, cx)
    }

    fn reply(v: &Entity<ProjectsView>, cx: &mut VisualTestContext) -> Entity<ReplyBox> {
        v.read_with(cx, |v, _| v.comments.as_ref().map(|c| c.reply.clone())).expect("the card's box")
    }

    fn at(v: &Entity<ProjectsView>, cx: &mut VisualTestContext) -> String {
        v.read_with(cx, |v, _| v.comments.as_ref().map(|c| c.at.clone()).unwrap_or_default())
    }

    /// how many of the task's posts the card drew last
    fn drawn(v: &Entity<ProjectsView>, cx: &mut VisualTestContext) -> usize {
        cx.update(|window, cx| window.draw(cx).clear());
        v.read_with(cx, |v, _| v.comments.as_ref().and_then(|c| c.ctx.clone()).map_or(0, |c| c.seen.borrow().len()))
    }

    fn comment(v: &Entity<ProjectsView>, cx: &mut VisualTestContext, text: &str) {
        let r = reply(v, cx);
        r.update(cx, |r, cx| {
            r.input().update(cx, |i, cx| i.set_text(text, cx));
            r.send(cx);
        });
        cx.update(|window, cx| window.draw(cx).clear());
    }

    /// Opened, the card asks nothing of core: its box is "Comment on VEL-40", aimed at the task's address, and the app
    /// hears of it once. The first comment makes the task's thread and shows under the card; the box goes to the
    /// thread, and the next comment goes there too.
    #[gpui::test]
    fn the_first_comment_makes_the_tasks_thread_and_shows_under_the_card(cx: &mut TestAppContext) {
        let (v, fixture, heard, cx) = card(cx);
        let id = v.read_with(cx, |v, _| v.task().map(|t| t.id.clone()).unwrap());
        assert_eq!(at(&v, cx), format!("task:{id}"));
        assert_eq!(v.read_with(cx, |v, _| v.task().map(placeholder)).as_deref(), Some("Comment on VEL-40"));
        assert_eq!(reply(&v, cx).read_with(cx, |r, _| r.placeholder()), "Comment on VEL-40", "the box says so, for VoiceOver too");
        assert!(fixture.borrow().writes.acts.is_empty(), "opening the card sends nothing");
        assert_eq!(drawn(&v, cx), 0, "no comments yet");
        assert_eq!(*heard.borrow(), ["made"]);

        comment(&v, cx, "On it");
        let thread = fixture.borrow().tasks("VEL").into_iter().find(|t| t.id == id).and_then(|t| thread_of(&t)).expect("its thread");
        assert_eq!(fixture.borrow().writes.acts, ["DiscussTask VEL-40"]);
        assert_eq!(at(&v, cx), thread, "the box follows the task to its thread");
        assert_eq!(reply(&v, cx).read_with(cx, |r, _| r.target().thread.clone()), thread);
        assert_eq!(drawn(&v, cx), 1);
        comment(&v, cx, "Done");
        assert_eq!(fixture.borrow().posts(&thread).len(), 2);
        assert_eq!(drawn(&v, cx), 2);
        assert_eq!(fixture.borrow().writes.acts, ["DiscussTask VEL-40"], "one thread");
        assert_eq!(*heard.borrow(), ["made"], "one box");
    }

    /// Core turning the thread down: its words on the box, the words kept, and still no comments.
    #[gpui::test]
    fn a_refused_first_comment_keeps_the_words_and_says_why(cx: &mut TestAppContext) {
        let (v, fixture, _, cx) = card(cx);
        fixture.borrow_mut().create_refuse = Some("not yours to discuss".into());
        comment(&v, cx, "On it");
        let r = reply(&v, cx);
        assert_eq!(r.read_with(cx, |r, _| r.error().map(str::to_string)).as_deref(), Some("not yours to discuss"));
        assert_eq!(r.read_with(cx, |r, cx| r.text(cx)), "On it");
        assert!(at(&v, cx).starts_with("task:"));
        assert_eq!(drawn(&v, cx), 0);
    }

    /// The card as Swift's: its state is a pill whose menu lists the other five columns, and a row there moves it; ⋯
    /// opens its Copy rows; the box lists only the fields that are set; ⎋ closes a menu before anything else.
    #[gpui::test]
    fn the_cards_state_pill_moves_it_and_its_box_lists_what_is_set(cx: &mut TestAppContext) {
        let (v, fixture, _, cx) = card(cx);
        let drawn = |v: &Entity<ProjectsView>, cx: &mut VisualTestContext, ids: std::ops::Range<u64>| {
            cx.update(|window, cx| window.draw(cx).clear());
            v.read_with(cx, |v, _| {
                let mut on: Vec<(u64, String)> = v.rects.borrow().keys().filter(|k| ids.contains(k)).map(|k| (*k, v.meta[k].label.clone())).collect();
                on.sort();
                on
            })
        };
        let fields: Vec<String> = drawn(&v, cx, crate::A_FIELD0..crate::A_FIELD0 + 20).into_iter().map(|(_, l)| l).collect();
        assert!(fields.iter().all(|f| !f.starts_with("Owner")), "VEL-40 has no owner: {fields:?}");
        assert!(fields.iter().any(|f| f.starts_with("Priority: ")), "{fields:?}");
        assert!(!fields.iter().any(|f| f.starts_with("State") || f.starts_with("Where it stands")), "Swift's rows only: {fields:?}");
        assert!(drawn(&v, cx, crate::A_MOVE0..crate::A_MOVE0 + 6).is_empty(), "the menu's shut");
        assert_eq!(drawn(&v, cx, crate::card::A_STATE..crate::card::A_STATE + 1)[0].1, "State: Backlog. Move it");

        // the pill: the five other columns
        let press = |id: u64| next_ui::accesskit::ActionRequest {
            action: next_ui::accesskit::Action::Click,
            target_tree: next_ui::accesskit::TreeId::ROOT,
            target_node: next_ui::accesskit::NodeId(id),
            data: None,
        };
        v.update(cx, |v, cx| assert!(v.act(&press(crate::card::A_STATE), cx)));
        let rows: Vec<String> = drawn(&v, cx, crate::A_MOVE0..crate::A_MOVE0 + 6).into_iter().map(|(_, l)| l).collect();
        assert_eq!(rows, ["Triage", "Todo", "In progress", "In review", "Done"]);
        // ⎋ shuts it, and stays on the card
        cx.update(|window, cx| window.focus(&v.read(cx).focus));
        cx.simulate_keystrokes("escape");
        assert!(drawn(&v, cx, crate::A_MOVE0..crate::A_MOVE0 + 6).is_empty());
        v.read_with(cx, |v, _| assert!(matches!(v.page, crate::Page::Task(_))));
        // a row moves it, as a column's drop does
        v.update(cx, |v, cx| assert!(v.act(&press(crate::card::A_STATE), cx)));
        v.update(cx, |v, cx| assert!(v.act(&press(crate::A_MOVE0 + 3), cx)));
        assert_eq!(fixture.borrow().writes.acts.last().map(String::as_str), Some("TransitionTask VEL-40 to=In progress"));
        assert_eq!(drawn(&v, cx, crate::card::A_STATE..crate::card::A_STATE + 1)[0].1, "State: In progress. Move it");
        assert!(drawn(&v, cx, crate::A_MOVE0..crate::A_MOVE0 + 6).is_empty(), "and the menu shuts");
        // ⋯: Copy VEL-40, Copy Link
        v.update(cx, |v, cx| assert!(v.act(&press(crate::card::A_CARD_MORE), cx)));
        let more: Vec<String> = drawn(&v, cx, crate::card::A_COPY_REF..crate::card::A_COPY_LINK + 1).into_iter().map(|(_, l)| l).collect();
        assert_eq!(more, ["Copy VEL-40", "Copy Link"]);
    }

    /// The card's boxes keep their height in its scroll (the fields' rows are drawn, not squeezed to nothing), and while
    /// there's more of it below, a ↓ over the box scrolls to the end; at the end it goes.
    #[gpui::test]
    fn the_cards_boxes_keep_their_height_and_a_down_arrow_says_theres_more(cx: &mut TestAppContext) {
        let (v, _, _, cx) = card(cx);
        cx.simulate_resize(gpui::size(gpui::px(600.), gpui::px(420.)));
        let draw = |cx: &mut VisualTestContext| {
            cx.update(|window, cx| window.draw(cx).clear());
            cx.update(|window, cx| window.draw(cx).clear());
        };
        draw(cx);
        let (field, fields) = v.read_with(cx, |v, _| {
            let r = v.rects.borrow();
            (r.get(&crate::A_FIELD0).copied().expect("a field's row"), r.get(&crate::card::A_FIELDS).copied().expect("the fields' box"))
        });
        let rows = v.read_with(cx, |v, _| v.task().map(|t| crate::card::field_rows(v, t).len())).unwrap_or(0);
        assert!(rows > 1 && fields.size.height >= field.size.height * rows as f32, "the box holds its {rows} rows: {fields:?}, a row {field:?}");
        let arrow = |v: &Entity<ProjectsView>, cx: &mut VisualTestContext| v.read_with(cx, |v, _| v.rects.borrow().contains_key(&crate::card::A_MORE_BELOW));
        assert!(arrow(&v, cx), "more below: the ↓ is there");
        let press = next_ui::accesskit::ActionRequest {
            action: next_ui::accesskit::Action::Click,
            target_tree: next_ui::accesskit::TreeId::ROOT,
            target_node: next_ui::accesskit::NodeId(crate::card::A_MORE_BELOW),
            data: None,
        };
        v.update(cx, |v, cx| assert!(v.act(&press, cx)));
        draw(cx);
        assert!(!arrow(&v, cx), "at the end: no ↓");
    }

    /// A card alone (a task panel): no header over it, and ⎋ leaves it on the card.
    #[gpui::test]
    fn a_card_alone_has_no_header_and_no_back(cx: &mut TestAppContext) {
        let (v, _, _, cx) = card(cx);
        let header = |v: &Entity<ProjectsView>, cx: &mut VisualTestContext| {
            cx.update(|window, cx| window.draw(cx).clear());
            v.read_with(cx, |v, _| v.rects.borrow().contains_key(&crate::A_BACK))
        };
        assert!(header(&v, cx), "on the Projects screen: Back to the board");
        v.update(cx, |v, cx| v.card_only(true, cx));
        assert!(!header(&v, cx), "alone: no header");
        cx.update(|window, cx| window.focus(&v.read(cx).focus));
        cx.simulate_keystrokes("escape");
        v.read_with(cx, |v, _| assert!(matches!(v.page, crate::Page::Task(_)), "⎋ leaves it on the card"));
    }

    /// Typing a comment: ⎋ is the box's (it gives the keys back), not the card's Back to the board.
    #[gpui::test]
    fn escape_in_the_box_doesnt_leave_the_card(cx: &mut TestAppContext) {
        let (v, _, _, cx) = card(cx);
        let r = reply(&v, cx);
        cx.update(|window, cx| window.focus(&r.focus_handle(cx)));
        assert!(cx.update(|window, cx| v.read(cx).typing_comment(window, cx)));
        cx.simulate_keystrokes("escape");
        v.read_with(cx, |v, _| assert!(matches!(v.page, crate::Page::Task(_)), "still on the card"));
        cx.update(|window, cx| window.draw(cx).clear());
        assert!(cx.update(|window, cx| !v.read(cx).typing_comment(window, cx) && v.read(cx).focus.is_focused(window)), "the card has the keys back");
        // with the card's own keys, ⎋ goes back to the board
        cx.update(|window, cx| window.focus(&v.read(cx).focus));
        cx.simulate_keystrokes("escape");
        v.read_with(cx, |v, _| assert!(v.page == crate::Page::Project, "back on the board"));
    }
}
