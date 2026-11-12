//! Editing your own post in the reply box (VEL-83): Edit… (or E on a selected post, or Edit Your Last Post…) puts the
//! post's words in the box under an "Editing your post" line; Return saves them to the post (`Board::edit_post`, Swift's
//! EditPostSheet's Save), Esc or the line's × leaves them as they were. The draft that was in the box waits meanwhile
//! and comes back after, as it was: an edit is never saved as a draft, and never sent as a new post.
//!
//! A decision answered in your own words (VEL-101, DecisionCard.swift's "Other…") is the same: the box empties under
//! a "Your answer" line, Return sends its words as the decision's answer (`Board::answer_ask` with words), ⇧↩ starting
//! a line as the reply box's keys do (MB-853), and Esc leaves it unanswered, the draft back.

use gpui::{AnyElement, Context, div, prelude::*};
use next_theme::palette;
use next_ui::accesskit::{Action as A11yAction, Node, Role};
use next_ui::track;

use crate::{ReplyBox, Target, drafts};

/// the line's node ids: in the box's 110_000..120_000
pub const A_EDIT: u64 = 110_006;
pub const A_EDIT_CANCEL: u64 = 110_007;

/// What the box says while it edits (its placeholder, the line over it).
pub const EDITING: &str = "Editing your post";
/// What it says while it answers a decision in your own words.
pub const ANSWERING: &str = "Your answer";

/// The post being edited, and what the box had before.
#[derive(Clone, Debug, PartialEq)]
pub struct Editing {
    pub thread: String,
    pub post: String,
    /// the box's text before the edit (its draft): back after
    pub draft: String,
    /// a decision answered in your own words (`post` asks it), not your post edited
    pub answer: bool,
}

/// The edit went: its post's id.
pub struct Edited(pub String);
impl gpui::EventEmitter<Edited> for ReplyBox {}

impl ReplyBox {
    /// Edits `post` (in `thread`) from here: its words in the box, the keys in it. The box stays on the thread (and
    /// side thread) it was on, when that's the post's.
    pub fn edit(&mut self, thread: &str, post: &str, words: &str, cx: &mut Context<Self>) {
        if self.target.thread != thread {
            self.open(Target::thread(thread), cx);
        }
        let draft = self.input.read(cx).value().to_string();
        let draft = match self.editing.take() {
            // editing another already: its draft is still the one to bring back
            Some(e) => e.draft,
            None => draft,
        };
        self.editing = Some(Editing { thread: thread.to_string(), post: post.to_string(), draft, answer: false });
        self.input.update(cx, |t, cx| {
            t.set_text(words, cx);
            t.set_placeholder(EDITING, cx);
        });
        self.shown.clear();
        self.input.update(cx, |t, _| t.set_menu_open(false));
        self.error = None;
        self.want_focus = true;
        cx.notify();
    }

    /// "Other…" on a decision (`post`, in `thread`): the box empties for your own words, Return sending them as its
    /// answer; the draft waits meanwhile, as an edit's does.
    pub fn answer_in_words(&mut self, thread: &str, post: &str, cx: &mut Context<Self>) {
        self.edit(thread, post, "", cx);
        if let Some(e) = self.editing.as_mut() {
            e.answer = true;
        }
        self.input.update(cx, |t, cx| t.set_placeholder(ANSWERING, cx));
        cx.notify();
    }

    pub fn editing(&self) -> Option<&Editing> {
        self.editing.as_ref()
    }

    /// Return while editing: the words to the post. Empty words aren't saved (a post needs some); one the board can't
    /// take keeps the box as it is, saying why.
    pub(crate) fn save_edit(&mut self, cx: &mut Context<Self>) {
        let Some(e) = self.editing.clone() else { return };
        let words = self.input.read(cx).value().trim().to_string();
        if words.is_empty() {
            self.error = Some(if e.answer { "An answer needs some words: Esc leaves it unanswered" } else { "A post needs some words: Esc leaves it as it was" }.into());
            cx.notify();
            return;
        }
        let done = if e.answer { self.board.borrow_mut().answer_ask(&e.post, None, Some(&words)) } else { self.board.borrow_mut().edit_post(&e.post, &words) };
        match done {
            Ok(()) => {
                self.end_edit(cx);
                cx.emit(Edited(e.post));
            }
            Err(why) => {
                self.error = Some(why);
                cx.notify();
            }
        }
    }

    /// Esc or ×: the edit left, the draft back. Whether there was one.
    pub fn cancel_edit(&mut self, cx: &mut Context<Self>) -> bool {
        if self.editing.is_none() {
            return false;
        }
        self.end_edit(cx);
        true
    }

    fn end_edit(&mut self, cx: &mut Context<Self>) {
        let Some(e) = self.editing.take() else { return };
        let ph = self.placeholder();
        self.input.update(cx, |t, cx| {
            t.set_text(&e.draft, cx);
            t.set_placeholder(&ph, cx);
        });
        self.drafts.save(&e.draft, &self.target.place(), drafts::now());
        self.picker.text_changed(&e.draft);
        self.shown.clear();
        self.input.update(cx, |t, _| t.set_menu_open(false));
        self.error = None;
        cx.notify();
    }

    /// The line over the box while it edits, in the quote's place and look: what it's doing, and × to stop.
    pub(crate) fn edit_row(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let answer = self.editing.as_ref()?.answer;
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
                .child(track(&self.rects, A_EDIT))
                .child(div().font_weight(gpui::FontWeight::SEMIBOLD).child(if answer { ANSWERING } else { EDITING }))
                .child(div().flex_1().overflow_hidden().whitespace_nowrap().text_color(p.dim).child(if answer {
                    "Return sends it as your answer · ⇧↩ new line · Esc leaves it unanswered"
                } else {
                    "Return saves · Esc leaves it as it was"
                }))
                .child(
                    div()
                        .id("reply-edit-cancel")
                        .relative()
                        .cursor_pointer()
                        .text_color(p.dim)
                        .px_1()
                        .child(track(&self.rects, A_EDIT_CANCEL))
                        .child("\u{00D7}")
                        .on_click(cx.listener(|v, _, _, cx| {
                            v.cancel_edit(cx);
                        })),
                )
                .into_any_element(),
        )
    }

    /// Its nodes for the accessibility tree: the line, and its button.
    pub(crate) fn edit_nodes(&self, bounds: &dyn Fn(&mut Node, u64), add: &mut dyn FnMut(u64, Node)) {
        let Some(e) = self.editing.as_ref() else { return };
        let mut n = Node::new(Role::GenericContainer);
        n.set_label(if e.answer {
            format!("{ANSWERING}: Return sends it, Escape leaves it unanswered")
        } else {
            format!("{EDITING}: Return saves, Escape leaves it as it was")
        });
        bounds(&mut n, A_EDIT);
        add(A_EDIT, n);
        let mut c = Node::new(Role::Button);
        c.set_label("Stop editing");
        c.add_action(A11yAction::Click);
        bounds(&mut c, A_EDIT_CANCEL);
        add(A_EDIT_CANCEL, c);
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use gpui::{EntityInputHandler, TestAppContext, WindowHandle};
    use next_board::{FixtureBoard, SharedBoard, posts};

    use super::*;
    use crate::drafts::Drafts;

    fn setup(cx: &mut TestAppContext) -> (WindowHandle<ReplyBox>, SharedBoard) {
        cx.update(|cx| next_theme::install(cx, "night"));
        let board: SharedBoard = Rc::new(RefCell::new(FixtureBoard::new()));
        let b = board.clone();
        let w = cx.add_window(move |_, cx| ReplyBox::build(b, Drafts::in_memory(), cx));
        (w, board)
    }

    fn type_text(w: &WindowHandle<ReplyBox>, cx: &mut TestAppContext, text: &str) {
        w.update(cx, |r, window, cx| r.input.update(cx, |t, cx| t.replace_text_in_range(None, text, window, cx))).unwrap();
    }

    fn text(w: &WindowHandle<ReplyBox>, cx: &mut TestAppContext) -> String {
        w.read_with(cx, |r, cx| r.text(cx)).unwrap()
    }

    fn press(w: &WindowHandle<ReplyBox>, cx: &mut TestAppContext) {
        w.update(cx, |r, window, cx| r.input.update(cx, |t, cx| t.dispatch_submit(window, cx))).unwrap();
    }

    /// VEL-101, "Other…": the box empties under "Your answer" (the draft waiting); Return sends its words as the
    /// decision's answer, not as a post of its own, and the draft comes back; Esc leaves a decision unanswered.
    #[gpui::test]
    fn other_answers_a_decision_in_your_own_words(cx: &mut TestAppContext) {
        let (w, board) = setup(cx);
        // the fixture's first open decision (setup's board is a fixture as it starts)
        let (thread, decision) = FixtureBoard::new().first_open_decision().unwrap();
        w.update(cx, |r, _, cx| r.open(Target::thread(&thread), cx)).unwrap();
        type_text(&w, cx, "half a reply");
        w.update(cx, |r, _, cx| r.answer_in_words(&thread, &decision, cx)).unwrap();
        assert_eq!(text(&w, cx), "", "emptied for your words");
        assert_eq!(w.read_with(cx, |r, _| (r.placeholder(), r.editing().map(|e| e.answer))).unwrap(), (ANSWERING.to_string(), Some(true)));
        // Esc: unanswered, the draft back
        assert!(w.update(cx, |r, _, cx| r.cancel_edit(cx)).unwrap());
        assert_eq!(text(&w, cx), "half a reply");
        w.update(cx, |r, _, cx| r.answer_in_words(&thread, &decision, cx)).unwrap();
        type_text(&w, cx, "Neither: ship on Monday");
        let before = board.borrow().posts(&thread).len();
        press(&w, cx);
        let p = board.borrow().posts(&thread).into_iter().find(|p| p.id == decision).unwrap();
        let ans = posts::ask_of(&p).and_then(|a| a.answer.as_option().cloned()).expect("answered");
        assert_eq!((ans.choice, ans.text.as_deref()), (None, Some("Neither: ship on Monday")));
        assert_eq!(board.borrow().posts(&thread).len(), before + 1, "your answer, as core posts it: no post of its own besides");
        assert_eq!(text(&w, cx), "half a reply", "the draft back");
        assert!(w.read_with(cx, |r, _| r.editing().is_none()).unwrap());
    }

    /// your reply in thr_30001, to edit
    fn yours(board: &SharedBoard) -> String {
        board.borrow_mut().reply("thr_30001", "frist try").unwrap().id
    }

    fn words_of(board: &SharedBoard, post: &str) -> String {
        posts::editable_text(board.borrow().posts("thr_30001").iter().find(|p| p.id == post).unwrap())
    }

    /// Edit…: the post's words in the box under "Editing your post"; Return saves them to the post, not as a new one,
    /// and the draft that was in the box comes back, never overwritten by the edit's words.
    #[gpui::test]
    fn an_edit_opens_the_posts_words_and_return_saves_them_to_the_post(cx: &mut TestAppContext) {
        let (w, board) = setup(cx);
        let post = yours(&board);
        w.update(cx, |r, _, cx| r.open(Target::thread("thr_30001"), cx)).unwrap();
        type_text(&w, cx, "half a reply");
        let before = board.borrow().posts("thr_30001").len();
        w.update(cx, |r, _, cx| r.edit("thr_30001", &post, "frist try", cx)).unwrap();
        assert_eq!(text(&w, cx), "frist try");
        assert_eq!(w.read_with(cx, |r, _| r.placeholder()).unwrap(), EDITING);
        assert!(w.read_with(cx, |r, _| r.editing().is_some_and(|e| e.post == post)).unwrap());
        w.update(cx, |r, window, cx| r.input.update(cx, |t, cx| t.replace_text_in_range(Some(0..9), "first try", window, cx))).unwrap();
        assert_eq!(w.read_with(cx, |r, _| r.drafts.text("thread-thr_30001")).unwrap(), "half a reply", "an edit isn't the draft");
        press(&w, cx);
        assert_eq!(words_of(&board, &post), "first try", "saved to the post");
        assert_eq!(board.borrow().posts("thr_30001").len(), before, "not sent as a new post");
        assert_eq!(text(&w, cx), "half a reply", "the draft back");
        assert!(w.read_with(cx, |r, _| r.editing().is_none()).unwrap());
        assert_ne!(w.read_with(cx, |r, _| r.placeholder()).unwrap(), EDITING);
    }

    /// Esc (or ×) leaves the post as it was, the draft back and the keys in the box; empty words aren't saved; a post
    /// that isn't yours says why, the words kept to try again.
    #[gpui::test]
    fn esc_leaves_the_post_as_it_was_and_empty_words_or_someone_elses_post_arent_saved(cx: &mut TestAppContext) {
        let (w, board) = setup(cx);
        let post = yours(&board);
        w.update(cx, |r, _, cx| r.open(Target::thread("thr_30001"), cx)).unwrap();
        w.update(cx, |r, _, cx| r.edit("thr_30001", &post, "frist try", cx)).unwrap();
        type_text(&w, cx, " and more");
        w.update(cx, |r, _, cx| r.escaped(cx)).unwrap();
        assert_eq!(words_of(&board, &post), "frist try", "as it was");
        assert_eq!(text(&w, cx), "");
        assert!(w.read_with(cx, |r, _| r.editing().is_none()).unwrap());
        // empty words
        w.update(cx, |r, _, cx| r.edit("thr_30001", &post, "", cx)).unwrap();
        press(&w, cx);
        assert!(w.read_with(cx, |r, _| r.editing().is_some() && r.error.as_deref().is_some_and(|e| e.contains("needs some words"))).unwrap());
        assert_eq!(words_of(&board, &post), "frist try");
        assert!(w.update(cx, |r, _, cx| r.cancel_edit(cx)).unwrap());
        assert!(!w.update(cx, |r, _, cx| r.cancel_edit(cx)).unwrap(), "nothing to leave");
        // velocity's post: the board says no, the words stay
        let theirs = board.borrow().posts("thr_30001").iter().find(|p| !board.borrow().is_mine(p)).unwrap().id.clone();
        w.update(cx, |r, _, cx| r.edit("thr_30001", &theirs, "mine now", cx)).unwrap();
        press(&w, cx);
        assert!(w.read_with(cx, |r, _| r.error.as_deref() == Some("You can only edit your own posts")).unwrap());
        assert_eq!(text(&w, cx), "mine now");
        // another thread opened: the edit is left
        w.update(cx, |r, _, cx| r.open(Target::thread("thr_28818"), cx)).unwrap();
        assert!(w.read_with(cx, |r, _| r.editing().is_none()).unwrap());
    }

    /// The "/" list is read from the board again as "/" is typed (a live board's changes: core's, read again when old).
    #[gpui::test]
    fn slash_reads_the_boards_commands_again(cx: &mut TestAppContext) {
        let (w, _) = setup(cx);
        w.update(cx, |r, _, cx| r.open(Target::thread("thr_30001"), cx)).unwrap();
        w.update(cx, |r, _, _| r.picker.commands.clear()).unwrap();
        type_text(&w, cx, "/");
        assert!(w.read_with(cx, |r, _| !r.picker.commands.is_empty()).unwrap(), "read again on /");
    }
}
