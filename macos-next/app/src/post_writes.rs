//! Answering a decision, and your own posts' Edit… and Delete, from the window (VEL-83), as the Mac app does them:
//!   - a decision's option clicked (a post's Ask card, the main thread's, a side thread's or a panel's): the board's
//!     `answer_ask`, shown answered at once (DecisionCard.swift's `send`)
//!   - E on the selected post, Edit Your Last Post… (⌘E's thread.edit_last), or Edit… in a post's menu: its words in
//!     the reply box to change (`ReplyBox::edit`); someone else's says "You can only edit your own posts"
//!     (ThreadView.swift's `post.edit`)
//!   - dd or Delete on the selected post, or Delete in its menu: "Delete this post?" first (ThreadView.swift's alert,
//!     "It can't be undone."), then the board's `delete_post`
//!   - a post right-clicked: its menu (MessageViews.swift's PostMenu): Copy Text and Copy Link, and on your own posts
//!     Edit… and Delete under a line
//!
//! A child module of root.rs, so it reaches the window's own fields.

use gpui::{AnyElement, Context, Pixels, Point, PromptLevel, Window, div, prelude::*, px};
use next_board::posts::{DELETE_ASK, DELETE_DETAIL};
use next_theme::palette;
use next_theme::tokens::{Fill, Radius, Space, alpha, pt};

use super::Root;

/// A post's menu, open where it was right-clicked.
#[derive(Clone, Debug, PartialEq)]
pub struct PostMenu {
    pub thread: String,
    pub post: String,
    /// where (window points)
    pub at: Point<Pixels>,
    /// yours: Edit… and Delete too
    pub mine: bool,
}

/// The menu's items: their words, what they do, and whether it's the destructive one (under a line, in the alert's
/// colour), as Swift's PostMenu orders them.
pub fn menu_items(mine: bool) -> Vec<(&'static str, &'static str, bool)> {
    let mut items = vec![("Copy Text", "post.copy_text", false), ("Copy Link", "post.copy_link", false)];
    if mine {
        items.push(("Edit…", "post.edit", false));
        items.push(("Delete", "post.delete", true));
    }
    items
}

/// A post's link, as Swift's PostActions.link: its thread's, with the post (pointman://thread/40?post=12).
pub fn post_link(thread: &str, post: &str) -> String {
    format!("pointman://thread/{}?post={}", thread.trim_start_matches("thr_"), post.trim_start_matches("post_"))
}

impl Root {
    /// A decision's option clicked (from 1): answered on the board, or why not on the status line.
    pub(crate) fn answer_ask(&mut self, post: &str, option: i32, cx: &mut Context<Self>) {
        let done = self.board.borrow_mut().answer_ask(post, Some(option), None);
        match done {
            Ok(()) => self.posts_stale = true,
            Err(why) => self.status = why,
        }
        cx.notify();
    }

    /// The selected post in the open thread: (thread, post id).
    fn selected_post(&self) -> Option<(String, String)> {
        let thread = self.current_thread()?;
        let ix = self.post_ix?;
        let post = self.board.borrow().posts(&thread).get(ix).map(|p| p.id.clone())?;
        Some((thread, post))
    }

    /// E, dd and Edit Your Last Post… (Root::run): the selected post's, or your newest's.
    pub(super) fn run_post_write(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match id {
            "thread.edit_last" => {
                let Some(thread) = self.current_thread() else { return false };
                let last = {
                    let b = self.board.borrow();
                    b.posts(&thread).iter().rev().find(|p| b.is_mine(p)).map(|p| p.id.clone())
                };
                match last {
                    Some(post) => self.edit_in_box(&thread, &post, cx),
                    None => {
                        self.status = "You haven't posted here yet".into();
                        cx.notify();
                    }
                }
                true
            }
            "post.edit" | "post.delete" => {
                let Some((thread, post)) = self.selected_post() else { return self.run("thread.select_post", window, cx) };
                if id == "post.edit" { self.edit_in_box(&thread, &post, cx) } else { self.ask_delete(&thread, &post, window, cx) }
                true
            }
            _ => false,
        }
    }

    fn find(&self, thread: &str, post: &str) -> Option<next_board::Post> {
        let b = self.board.borrow();
        b.posts(thread).into_iter().find(|p| p.id == post).or_else(|| b.side_posts(thread, b.post_side_of(post).as_deref().unwrap_or(post)).into_iter().find(|p| p.id == post))
    }

    /// Your post's words in the reply box to change, the keys in it; someone else's says so.
    pub(super) fn edit_in_box(&mut self, thread: &str, post: &str, cx: &mut Context<Self>) {
        let Some(p) = self.find(thread, post) else { return };
        if !self.board.borrow().is_mine(&p) {
            self.status = "You can only edit your own posts".into();
            cx.notify();
            return;
        }
        let words = next_board::posts::editable_text(&p);
        self.ring_off(cx);
        self.area = super::Area::Thread;
        self.reply.update(cx, |r, cx| {
            r.edit(thread, post, &words, cx);
            r.focus(cx);
        });
        cx.notify();
    }

    /// "Delete this post?" first, as a sheet on the window (Delete or Cancel); Delete deletes it.
    pub(super) fn ask_delete(&mut self, thread: &str, post: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.find(thread, post) else { return };
        if !self.board.borrow().is_mine(&p) {
            self.status = "You can only delete your own posts".into();
            cx.notify();
            return;
        }
        let answer = window.prompt(PromptLevel::Warning, DELETE_ASK, Some(DELETE_DETAIL), &["Delete", "Cancel"], cx);
        let post = post.to_string();
        cx.spawn_in(window, async move |this, cx| {
            if answer.await == Ok(0) {
                let _ = this.update(cx, |r, cx| r.delete_now(&post, cx));
            }
        })
        .detach();
    }

    /// Delete answered yes: gone on the board, or why not on the status line.
    pub(crate) fn delete_now(&mut self, post: &str, cx: &mut Context<Self>) {
        let done = self.board.borrow_mut().delete_post(post);
        match done {
            Ok(()) => {
                self.posts_stale = true;
                // the selection stays on the post that took its place (or the one before, at the end)
                if let (Some(t), Some(ix)) = (self.current_thread(), self.post_ix) {
                    let n = self.board.borrow().posts(&t).len();
                    self.post_ix = n.checked_sub(1).map(|last| ix.min(last));
                }
            }
            Err(why) => self.status = why,
        }
        cx.notify();
    }

    /// A post right-clicked: its menu there.
    pub(crate) fn open_post_menu(&mut self, thread: &str, post: &str, at: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(p) = self.find(thread, post) else { return };
        let mine = self.board.borrow().is_mine(&p);
        self.post_menu = Some(PostMenu { thread: thread.to_string(), post: post.to_string(), at, mine });
        cx.notify();
    }

    fn post_menu_run(&mut self, menu: &PostMenu, run: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.post_menu = None;
        match run {
            "post.copy_text" => {
                if let Some(p) = self.find(&menu.thread, &menu.post) {
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(next_board::post_text(&p)));
                    self.status = "Copied the post".into();
                }
            }
            "post.copy_link" => {
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(post_link(&menu.thread, &menu.post)));
                self.status = "Copied the post's link".into();
            }
            "post.edit" => self.edit_in_box(&menu.thread, &menu.post, cx),
            "post.delete" => self.ask_delete(&menu.thread, &menu.post, window, cx),
            _ => {}
        }
        cx.notify();
    }

    /// The open post menu, over everything, closed by a click outside it (the thread's More menu's way).
    pub(super) fn post_menu_element(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let menu = self.post_menu.clone()?;
        let p = palette(cx).clone();
        let mut items = vec![];
        for (i, (title, run, alert)) in menu_items(menu.mine).into_iter().enumerate() {
            // Edit… and Delete under a line, as the Mac's Divider
            if run == "post.edit" {
                items.push(div().my(pt(Space::XS)).h(px(1.)).bg(p.edge).into_any_element());
            }
            let m = menu.clone();
            items.push(
                div()
                    .id(("post-menu-item", i))
                    .px(pt(Space::S))
                    .py(pt(Space::XS))
                    .rounded(pt(Radius::CHIP))
                    .cursor_pointer()
                    .whitespace_nowrap()
                    .when(alert, |d| d.text_color(p.alert))
                    .hover(|d| d.bg(alpha(p.accent, Fill::CHIP)))
                    .child(title)
                    .on_click(cx.listener(move |r, _, window, cx| r.post_menu_run(&m, run, window, cx)))
                    .into_any_element(),
            );
        }
        Some(
            div()
                .id("post-menu-away")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .on_mouse_down(gpui::MouseButton::Left, cx.listener(|r, _, _, cx| {
                    r.post_menu = None;
                    cx.notify();
                }))
                .on_mouse_down(gpui::MouseButton::Right, cx.listener(|r, _, _, cx| {
                    r.post_menu = None;
                    cx.notify();
                }))
                .child(
                    div()
                        .id("post-menu")
                        .occlude()
                        .absolute()
                        .left(menu.at.x)
                        .top(menu.at.y)
                        .min_w(pt(160.))
                        .p(pt(Space::XS))
                        .rounded(pt(Radius::CONTROL))
                        .border_1()
                        .border_color(p.edge)
                        .bg(p.surface)
                        .shadow_md()
                        .text_color(p.text)
                        .children(items),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::root::Area;
    use crate::sidebar::Place;
    use gpui::{TestAppContext, VisualTestContext};
    use next_board::{Board as _, FixtureBoard, SharedBoard, posts};
    use next_theme::settings::Settings;
    use std::cell::RefCell;
    use std::rc::Rc;

    type Fixture = Rc<RefCell<FixtureBoard>>;

    /// The window on the fixture's thread with an open decision, as the posts show it, and that decision's post.
    fn window(cx: &mut TestAppContext) -> (gpui::Entity<Root>, &mut VisualTestContext, Fixture, String, String) {
        cx.update(|cx| {
            next_theme::install(cx, "night");
            next_ui::text_input::bind_keys(cx);
        });
        let fixture: Fixture = Rc::new(RefCell::new(FixtureBoard::new()));
        let (thread, decision) = fixture.borrow().first_open_decision().expect("an open decision");
        let channel = {
            let b = fixture.borrow();
            b.channels().iter().find(|c| b.threads(&c.id).iter().any(|t| t.id == thread)).map(|c| c.id.clone()).expect("its channel")
        };
        let board: SharedBoard = fixture.clone();
        let (root, cx) = cx.add_window_view(|window, cx| {
            next_ui::a11y::attach_untethered(window, cx, "Pointman Next");
            Root::new(board, Settings::default(), window, cx)
        });
        let t = thread.clone();
        root.update(cx, |r, _| {
            r.open_place(Place::Channel(channel));
            let ix = r.items.iter().position(|i| i.thread.as_deref() == Some(t.as_str())).expect("the thread");
            r.open_item(ix);
            r.area = Area::Thread;
        });
        draw(cx);
        (root, cx, fixture, thread, decision)
    }

    fn draw(cx: &mut VisualTestContext) {
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear());
        cx.run_until_parked();
    }

    /// what next-posts raises for a click on the open thread's posts, through the handler Root gave the view
    fn emit(root: &gpui::Entity<Root>, cx: &mut VisualTestContext, e: next_posts::PostEvent) {
        let v = root.read_with(cx, |r, _| r.posts_view.clone()).expect("the posts view");
        let ctx = v.read_with(cx, |v, _| v.ctx().clone());
        cx.update(|_, cx| ctx.emit(e, cx));
        draw(cx);
    }

    fn run(root: &gpui::Entity<Root>, cx: &mut VisualTestContext, id: &str) -> bool {
        let done = cx.update(|window, cx| root.update(cx, |r, cx| r.run(id, window, cx)));
        draw(cx);
        done
    }

    /// picks the post in the open thread, as j/k would
    fn select(root: &gpui::Entity<Root>, cx: &mut VisualTestContext, fixture: &Fixture, thread: &str, post: &str) {
        let ix = fixture.borrow().posts(thread).iter().position(|p| p.id == post).expect("in the thread");
        root.update(cx, |r, _| r.post_ix = Some(ix));
    }

    fn status(root: &gpui::Entity<Root>, cx: &mut VisualTestContext) -> String {
        root.read_with(cx, |r, _| r.status.clone())
    }

    /// VEL-83: a decision's option clicked in the posts is answered on the board (it was dropped): answered by you, your
    /// answer posted as a reply to it, and the card drawn again; a second click says it's been answered.
    #[gpui::test]
    fn a_decisions_option_clicked_answers_it_on_the_board(cx: &mut TestAppContext) {
        let (root, cx, fixture, thread, decision) = window(cx);
        let before = fixture.borrow().posts(&thread).len();
        emit(&root, cx, next_posts::PostEvent::Answer { post: decision.clone(), option: 2 });
        let now = fixture.borrow().posts(&thread);
        let p = now.iter().find(|p| p.id == decision).unwrap();
        let ask = posts::ask_of(p).unwrap();
        assert_eq!(ask.state.to_i32(), 2, "answered");
        assert_eq!(ask.answer.as_option().and_then(|a| a.choice), Some(2));
        assert_eq!(now.len(), before + 1, "your answer, posted");
        emit(&root, cx, next_posts::PostEvent::Answer { post: decision.clone(), option: 1 });
        assert_eq!(status(&root, cx), "That's been answered already");
        assert_eq!(fixture.borrow().posts(&thread).len(), before + 1, "nothing more posted");
    }

    /// E on your post: its words in the reply box; Return saves them to the post. On someone else's: says so.
    #[gpui::test]
    fn e_edits_your_selected_post_in_the_reply_box_and_return_saves_it(cx: &mut TestAppContext) {
        let (root, cx, fixture, thread, decision) = window(cx);
        let mine = fixture.borrow_mut().reply(&thread, "frist").unwrap().id;
        root.update(cx, |r, cx| r.sync_board(cx));
        draw(cx);
        select(&root, cx, &fixture, &thread, &decision);
        assert!(run(&root, cx, "post.edit"));
        assert_eq!(status(&root, cx), "You can only edit your own posts");
        select(&root, cx, &fixture, &thread, &mine);
        assert!(run(&root, cx, "post.edit"));
        let reply = root.read_with(cx, |r, _| r.reply.clone());
        assert_eq!(reply.read_with(cx, |r, cx| (r.text(cx), r.editing().map(|e| e.post.clone()))), ("frist".into(), Some(mine.clone())));
        assert_eq!(root.read_with(cx, |r, _| r.area), Area::Thread, "the keys in the box");
        let input = reply.read_with(cx, |r, _| r.input().clone());
        input.update(cx, |t, cx| t.set_text("first", cx));
        reply.update(cx, |r, cx| r.send(cx));
        draw(cx);
        let words = |f: &Fixture| posts::editable_text(f.borrow().posts(&thread).iter().find(|p| p.id == mine).unwrap());
        assert_eq!(words(&fixture), "first");
        // Edit Your Last Post…: your newest
        assert!(run(&root, cx, "thread.edit_last"));
        assert_eq!(reply.read_with(cx, |r, _| r.editing().map(|e| e.post.clone())), Some(mine.clone()));
    }

    /// dd on your post: "Delete this post?" first; Cancel keeps it, Delete deletes it; someone else's says so, asking
    /// nothing.
    #[gpui::test]
    fn dd_asks_first_then_deletes_your_post(cx: &mut TestAppContext) {
        let (root, cx, fixture, thread, decision) = window(cx);
        let mine = fixture.borrow_mut().reply(&thread, "oops").unwrap().id;
        root.update(cx, |r, cx| r.sync_board(cx));
        draw(cx);
        let here = |f: &Fixture| f.borrow().posts(&thread).iter().any(|p| p.id == mine);
        select(&root, cx, &fixture, &thread, &decision);
        assert!(run(&root, cx, "post.delete"));
        assert!(!cx.has_pending_prompt(), "not yours: nothing asked");
        assert_eq!(status(&root, cx), "You can only delete your own posts");
        select(&root, cx, &fixture, &thread, &mine);
        assert!(run(&root, cx, "post.delete"));
        assert!(cx.has_pending_prompt(), "asked first");
        cx.simulate_prompt_answer("Cancel");
        draw(cx);
        assert!(here(&fixture), "kept");
        assert!(run(&root, cx, "post.delete"));
        cx.simulate_prompt_answer("Delete");
        draw(cx);
        assert!(!here(&fixture), "deleted");
    }

    /// A right-click on a post opens its menu there: Edit… and Delete on yours only; a click outside closes it.
    #[gpui::test]
    fn a_right_click_opens_the_posts_menu_with_edit_and_delete_on_yours(cx: &mut TestAppContext) {
        let (root, cx, fixture, thread, decision) = window(cx);
        let mine = fixture.borrow_mut().reply(&thread, "mine").unwrap().id;
        root.update(cx, |r, cx| r.sync_board(cx));
        draw(cx);
        let at = gpui::point(px(200.), px(150.));
        emit(&root, cx, next_posts::PostEvent::Menu { post: decision.clone(), at });
        assert_eq!(root.read_with(cx, |r, _| r.post_menu.clone().map(|m| (m.post, m.mine, m.at))), Some((decision.clone(), false, at)));
        emit(&root, cx, next_posts::PostEvent::Menu { post: mine.clone(), at });
        assert_eq!(root.read_with(cx, |r, _| r.post_menu.clone().map(|m| m.mine)), Some(true));
        cx.simulate_mouse_down(gpui::point(px(5.), px(5.)), gpui::MouseButton::Left, gpui::Modifiers::none());
        draw(cx);
        assert!(root.read_with(cx, |r, _| r.post_menu.is_none()), "closed by a click outside");
    }

    /// Swift's PostMenu: Copy Text and Copy Link on every post; Edit… and Delete (the destructive one) on yours only.
    #[test]
    fn edit_and_delete_are_on_your_own_posts_only() {
        let theirs: Vec<_> = menu_items(false).into_iter().map(|(t, _, _)| t).collect();
        assert_eq!(theirs, ["Copy Text", "Copy Link"]);
        let mine = menu_items(true);
        assert_eq!(mine.iter().map(|(t, _, _)| *t).collect::<Vec<_>>(), ["Copy Text", "Copy Link", "Edit…", "Delete"]);
        assert_eq!(mine.iter().filter(|(_, _, alert)| *alert).map(|(t, _, _)| *t).collect::<Vec<_>>(), ["Delete"]);
        assert_eq!(post_link("thr_28818", "post_46595"), "pointman://thread/28818?post=46595");
    }
}
