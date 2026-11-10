//! A box called something of its own (VEL-86): a task card's comment box is "Comment on VEL-40", as the Mac's
//! Composer is, in its field and for VoiceOver, rather than "Reply to the thread". A quote or a side thread still says
//! what it answers.

use gpui::Context;

use crate::ReplyBox;

impl ReplyBox {
    /// What the box is called from now on, wherever it's pointed (None: "Reply to …" again).
    pub fn call(&mut self, name: Option<String>, cx: &mut Context<Self>) {
        self.called = name;
        let ph = self.placeholder();
        self.input.update(cx, |t, cx| t.set_placeholder(&ph, cx));
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use next_board::FixtureBoard;

    use crate::drafts::Drafts;
    use crate::{Target, view_with};

    /// Called something, the box says it, pointed anywhere; a quote still says whom it answers; uncalled, it's the
    /// thread's again.
    #[gpui::test]
    fn a_box_called_something_says_it_wherever_it_points(cx: &mut gpui::TestAppContext) {
        let board: next_board::SharedBoard = std::rc::Rc::new(std::cell::RefCell::new(FixtureBoard::new()));
        let b = cx.update(|cx| view_with(board, Drafts::default(), cx));
        b.update(cx, |b, cx| {
            b.open(Target::thread("thr_28818"), cx);
            assert_eq!(b.placeholder(), "Reply to Planning");
            b.call(Some("Comment on VEL-40".into()), cx);
            assert_eq!(b.placeholder(), "Comment on VEL-40");
            b.open(Target::thread("task:task_1840"), cx);
            assert_eq!(b.placeholder(), "Comment on VEL-40", "kept across opens");
            b.open(Target::side("thr_28818", "post_1"), cx);
            assert_ne!(b.placeholder(), "Comment on VEL-40", "a side thread says what it is");
            b.call(None, cx);
            b.open(Target::thread("thr_28818"), cx);
            assert_eq!(b.placeholder(), "Reply to Planning");
        });
    }
}
