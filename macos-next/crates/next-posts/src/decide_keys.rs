//! VEL-158: a decision answered from the keyboard, with the keys on its post (a thread's posts, or a side thread's): an
//! option's number picks it, drawn picked on the card; ↩ sends the pick as a click on it does; Esc lets go of it. Only
//! an open decision that waits on you takes them (blocks.rs's `decides_me`), only with no ⌘, ⌃, ⌥ or ⇧; a reply box
//! that has the keys never sends them here. A permission card keeps A and N (the app's `card_key`).

use gpui::Context;
use next_board::Post;
use next_board::pb::__buffa::oneof::ask::Kind;

use crate::ThreadView;
use crate::blocks::decides_me;

/// What a key did on the selected post's decision.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DecisionKey {
    /// an option picked (from 1), drawn picked; ↩ sends it
    Picked { post: String, option: i32 },
    /// ↩ with an option picked: answer the decision with it, as its click does
    Send { post: String, option: i32 },
    /// Esc with an option picked: nothing picked now
    LetGo,
}

/// How many options `post`'s decision has, if it's an open choice that waits on the reader of `view`.
fn open_choices(view: &ThreadView, post: &Post) -> Option<usize> {
    let a = next_board::posts::ask_of(post)?;
    let Some(Kind::Choice(c)) = &a.kind else { return None };
    (a.state.to_i32() == 1 && decides_me(&a.decides, &view.ctx)).then_some(c.options.len())
}

impl ThreadView {
    /// The option picked on the post selected now, if a key picked one there.
    pub fn picked(&self) -> Option<(String, i32)> {
        let post = self.selected.and_then(|i| self.posts.get(i))?;
        self.ctx.state.borrow().picked.clone().filter(|(p, _)| *p == post.id)
    }

    /// A key on the selected post (`key` as gpui names it, with no modifiers): its decision's, or None. A digit from 1
    /// to the card's last option picks it; ↩ sends the pick; Esc lets go of it. ↩ and Esc with nothing picked, and a
    /// digit past the card's options, are the posts' own.
    pub fn decision_key(&mut self, key: &str, cx: &mut Context<Self>) -> Option<DecisionKey> {
        let post = self.selected.and_then(|i| self.posts.get(i))?.clone();
        let count = open_choices(self, &post)?;
        let done = match key {
            "enter" => {
                let (_, option) = self.picked()?;
                self.ctx.state.borrow_mut().picked = None;
                DecisionKey::Send { post: post.id, option }
            }
            "escape" => {
                self.picked()?;
                self.ctx.state.borrow_mut().picked = None;
                DecisionKey::LetGo
            }
            _ => {
                let n: usize = key.parse().ok().filter(|n| (1..=count.min(9)).contains(n))?;
                self.ctx.state.borrow_mut().picked = Some((post.id.clone(), n as i32));
                DecisionKey::Picked { post: post.id, option: n as i32 }
            }
        };
        cx.notify();
        Some(done)
    }
}
