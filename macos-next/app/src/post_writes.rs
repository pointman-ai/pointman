//! Answering a decision, and your own posts' Edit… and Delete, from the window (VEL-83), as the Mac app does them:
//!   - a decision's option clicked (a post's Ask card, the main thread's, a side thread's or a panel's): the board's
//!     `answer_ask`, shown answered at once (DecisionCard.swift's `send`)
//!   - E on the selected post, Edit Your Last Post… (⌘E's thread.edit_last), or Edit… in a post's menu: its words in
//!     the reply box to change (`ReplyBox::edit`); someone else's says "You can only edit your own posts"
//!     (ThreadView.swift's `post.edit`)
//!   - dd or Delete on the selected post, or Delete in its menu: "Delete this post?" first (ThreadView.swift's alert,
//!     "It can't be undone."), then the board's `delete_post`
//!   - a post's menu, with Edit… and Delete on your own: post_menu.rs (VEL-101)
//!
//! A child module of root.rs, so it reaches the window's own fields.

use gpui::{Context, PromptLevel, Window};
use next_board::posts::{DELETE_ASK, DELETE_DETAIL};

use super::Root;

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

    /// A permission card's Approve (signed by this Mac's device) or Not now: on the board, or why not on the status line.
    pub(crate) fn decide_permission(&mut self, post: &str, approve: bool, cx: &mut Context<Self>) {
        let done = self.board.borrow_mut().decide_permission(post, approve);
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

    /// VEL-158: a key on `view`'s selected post for its decision (decide_keys.rs): a number picks an option, ↩ sends
    /// the pick as its click does (`answer_ask`), Esc lets go. False: not the decision's key.
    pub(crate) fn decision_key(&mut self, view: &gpui::Entity<next_posts::ThreadView>, key: &str, plain: bool, cx: &mut Context<Self>) -> bool {
        use next_posts::decide_keys::DecisionKey;
        if !plain {
            return false;
        }
        match view.update(cx, |v, cx| v.decision_key(key, cx)) {
            None => return false,
            Some(DecisionKey::Picked { option, .. }) => self.status = format!("Option {option} picked: ↩ to send it, ⎋ to let go"),
            Some(DecisionKey::LetGo) => self.status = "Nothing picked".into(),
            Some(DecisionKey::Send { post, option }) => {
                self.status.clear();
                self.answer_ask(&post, option, cx);
            }
        }
        cx.notify();
        true
    }

    /// A or N on the selected post while its permission card is open: Approve or Not now, as the Mac's `cardKey`
    /// (ThreadView.swift; James, 5179 [5994]), which keys.toml leaves to the card. False: another key, or no such card.
    /// The thread's decision keys (VEL-158) come first.
    pub(super) fn card_key(&mut self, ks: &gpui::Keystroke, cx: &mut Context<Self>) -> bool {
        if let Some(v) = self.posts_view.clone()
            && self.decision_key(&v, &ks.key, ks.modifiers.number_of_modifiers() == 0, cx)
        {
            return true;
        }
        if ks.modifiers.number_of_modifiers() != 0 || !matches!(ks.key.as_str(), "a" | "n") {
            return false;
        }
        let Some((thread, post)) = self.selected_post() else { return false };
        if !self.find(&thread, &post).is_some_and(|p| next_board::posts::open_permission(&p).is_some()) {
            return false;
        }
        self.decide_permission(&post, ks.key == "a", cx);
        true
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

    pub(super) fn find(&self, thread: &str, post: &str) -> Option<next_board::Post> {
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
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::root::Area;
    use crate::sidebar::Place;
    use gpui::{TestAppContext, VisualTestContext};
    use next_board::{Board as _, FixtureBoard, SharedBoard, posts};
    use next_theme::settings::Settings;
    use std::cell::RefCell;
    use std::rc::Rc;

    pub(crate) type Fixture = Rc<RefCell<FixtureBoard>>;

    /// The window on the fixture's thread with an open decision, as the posts show it, and that decision's post.
    pub(crate) fn window(cx: &mut TestAppContext) -> (gpui::Entity<Root>, &mut VisualTestContext, Fixture, String, String) {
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

    pub(crate) fn draw(cx: &mut VisualTestContext) {
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear());
        cx.run_until_parked();
    }

    /// what next-posts raises for a click on the open thread's posts, through the handler Root gave the view
    pub(crate) fn emit(root: &gpui::Entity<Root>, cx: &mut VisualTestContext, e: next_posts::PostEvent) {
        let v = root.read_with(cx, |r, _| r.posts_view.clone()).expect("the posts view");
        let ctx = v.read_with(cx, |v, _| v.ctx().clone());
        cx.update(|_, cx| ctx.emit(e, cx));
        draw(cx);
    }

    pub(crate) fn run(root: &gpui::Entity<Root>, cx: &mut VisualTestContext, id: &str) -> bool {
        let done = cx.update(|window, cx| root.update(cx, |r, cx| r.run(id, window, cx)));
        draw(cx);
        done
    }

    /// picks the post in the open thread, as j/k would
    pub(crate) fn select(root: &gpui::Entity<Root>, cx: &mut VisualTestContext, fixture: &Fixture, thread: &str, post: &str) {
        let ix = fixture.borrow().posts(thread).iter().position(|p| p.id == post).expect("in the thread");
        root.update(cx, |r, _| r.post_ix = Some(ix));
    }

    pub(crate) fn status(root: &gpui::Entity<Root>, cx: &mut VisualTestContext) -> String {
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

    /// A permission card's Approve or Not now goes to the board (it was dropped): decided by you; a second tap says
    /// it's been answered.
    #[gpui::test]
    fn a_permission_cards_buttons_decide_it_on_the_board(cx: &mut TestAppContext) {
        let (root, cx, fixture, thread, _) = window(cx);
        let perm = fixture.borrow().posts(&thread).iter().find(|p| posts::open_permission(p).is_some()).map(|p| p.id.clone()).expect("an open permission");
        emit(&root, cx, next_posts::PostEvent::Decide { post: perm.clone(), approve: false });
        let p = fixture.borrow().posts(&thread).into_iter().find(|p| p.id == perm).unwrap();
        assert_eq!(posts::ask_of(&p).unwrap().state.to_i32(), 4, "declined");
        emit(&root, cx, next_posts::PostEvent::Decide { post: perm.clone(), approve: true });
        assert_eq!(status(&root, cx), "That's been answered already");
    }

    /// A and N on a selected post with an open permission card decide it, as the Mac's cardKey: N says not now; A on a
    /// card decided already says so. On a post with no permission card, they're not the card's.
    #[gpui::test]
    fn a_and_n_on_a_selected_permission_card_decide_it(cx: &mut TestAppContext) {
        let (root, cx, fixture, thread, decision) = window(cx);
        let key = |root: &gpui::Entity<Root>, cx: &mut VisualTestContext, k: &str| {
            let done = cx.update(|window, cx| root.update(cx, |r, cx| r.on_key(&gpui::Keystroke::parse(k).unwrap(), window, cx)));
            draw(cx);
            done
        };
        let perm = fixture.borrow().posts(&thread).iter().find(|p| posts::open_permission(p).is_some()).map(|p| p.id.clone()).expect("an open permission");
        select(&root, cx, &fixture, &thread, &decision);
        root.update(cx, |r, cx| assert!(!r.card_key(&gpui::Keystroke::parse("a").unwrap(), cx), "a decision: not a permission card's key"));
        select(&root, cx, &fixture, &thread, &perm);
        root.update(cx, |r, cx| assert!(!r.card_key(&gpui::Keystroke::parse("cmd-a").unwrap(), cx), "⌘A isn't the card's"));
        assert!(key(&root, cx, "n"), "N: the card's");
        let p = fixture.borrow().posts(&thread).into_iter().find(|p| p.id == perm).unwrap();
        assert_eq!(posts::ask_of(&p).unwrap().state.to_i32(), 4, "declined");
        root.update(cx, |r, cx| assert!(!r.card_key(&gpui::Keystroke::parse("a").unwrap(), cx), "decided: no longer open, not the card's"));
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
}
