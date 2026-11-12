//! A task's Close as and Delete… on its board and its card (VEL-104; MB-576), as the Swift app has them
//! (ProjectBoard.swift's TaskCloseItems, Projects.swift's `closeTask` and `deleteTask`):
//!   - its card's ⋯: Close as Done and Close as Not Needed while it's open, Delete… for the workspace's owners and
//!     admins (card.rs draws them)
//!   - the window's ⌥⌘↩, ⌥⌘X and ⌥⌘⌫ (keys.toml's task.*) on the open card, else the picked one on the board
//!
//! A close shows at once ("VEL-40 closed: not needed"), the card moving to Done. Delete… asks first, on the next draw
//! (which has the window): "Delete VEL-40?", then it's gone. Core's refusal comes back through the board's
//! `take_refused`, the task as it was.

use gpui::{Context, PromptLevel, Window};
use next_board::task_close::{self as tc, TaskClose};

use crate::{Page, ProjectsView, task_title};

impl ProjectsView {
    /// Close as Done or Not needed: closed at once, the notice saying so; why not, else.
    pub fn close_task(&mut self, id: &str, how: TaskClose, cx: &mut Context<Self>) {
        let Some(r) = self.tasks.iter().find(|t| t.id == id).map(|t| t.r#ref.clone()) else { return };
        let of = match &how {
            TaskClose::Duplicate(of) => self.tasks.iter().find(|t| &t.id == of).map(|t| t.r#ref.clone()).unwrap_or_else(|| of.clone()),
            _ => String::new(),
        };
        let done = self.board.borrow_mut().close_task(id, how.clone());
        self.notice = Some(match done {
            Ok(()) => tc::closed_line(&r, &how, &of),
            Err(why) => why,
        });
        self.card_menu = None;
        self.load_items();
        cx.notify();
    }

    /// Delete…: asked on the next draw, for an owner or an admin; else why not.
    pub fn want_delete(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.board.borrow().can_delete_tasks() {
            self.delete_asked = Some(id.to_string());
        } else {
            self.notice = Some(tc::OWNERS_ONLY.into());
        }
        self.card_menu = None;
        cx.notify();
    }

    /// Each draw: Delete…'s question, when it's been asked for ("Delete VEL-40?", Delete or Cancel).
    pub(crate) fn ask_delete_now(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.delete_asked.take() else { return };
        let Some(t) = self.tasks.iter().find(|t| t.id == id) else { return };
        let (ask, detail) = (tc::delete_ask(&t.r#ref), tc::delete_detail(&task_title(t)));
        let answer = window.prompt(PromptLevel::Critical, &ask, Some(&detail), &["Delete", "Cancel"], cx);
        cx.spawn_in(window, async move |this, cx| {
            if answer.await == Ok(0) {
                let _ = this.update(cx, |v, cx| v.delete_now(&id, cx));
            }
        })
        .detach();
    }

    /// Delete answered yes: gone from the board (its card closed, if it was open), the notice saying so; why not, else.
    pub fn delete_now(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(r) = self.tasks.iter().find(|t| t.id == id).map(|t| t.r#ref.clone()) else { return };
        let done = self.board.borrow_mut().delete_task(id);
        match done {
            Ok(()) => {
                self.notice = Some(tc::deleted_line(&r));
                if self.card.as_deref() == Some(id) {
                    self.card = None;
                }
                if self.page == Page::Task(id.to_string()) && !self.card_only {
                    self.back(cx);
                }
            }
            Err(why) => self.notice = Some(why),
        }
        self.load_items();
        cx.notify();
    }

    /// The window's task.* keys on the open card, else the picked one: true if there was one to act on.
    pub fn run_task_key(&mut self, action: &str, cx: &mut Context<Self>) -> bool {
        let Some(t) = self.task().cloned() else {
            self.notice = Some(tc::NO_TASK.into());
            cx.notify();
            return false;
        };
        match action {
            "task.close_done" => self.close_task(&t.id, TaskClose::Done, cx),
            "task.close_not_needed" => self.close_task(&t.id, TaskClose::NotNeeded, cx),
            "task.delete" => self.want_delete(&t.id, cx),
            "task.close_duplicate" => self.open_pick(crate::task_pick::PickFor::Duplicate(t.id.clone()), cx),
            "task.move_project" => self.open_pick(crate::task_pick::PickFor::Project(t.id.clone()), cx),
            _ => return false,
        }
        true
    }

    /// Whether Close as shows on a task: it's still open.
    pub fn can_close(&self, id: &str) -> bool {
        self.tasks.iter().find(|t| t.id == id).is_some_and(|t| !tc::closed(t))
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use gpui::{Context, Entity, IntoElement, Render, TestAppContext, VisualTestContext, Window, div, prelude::*};
    use next_board::{Board, FixtureBoard, SharedBoard};
    use next_board::task_close::closed;
    use next_ui::a11y::Screen;

    use super::*;

    struct Host(Entity<ProjectsView>);
    impl Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size_full().child(self.0.clone())
        }
    }

    /// A drawn window on the fixture's VEL-40's card, and the fixture.
    fn card(cx: &mut TestAppContext) -> (Entity<ProjectsView>, Rc<RefCell<FixtureBoard>>, String, &mut VisualTestContext) {
        cx.update(|cx| next_theme::install(cx, "night"));
        let fixture = Rc::new(RefCell::new(FixtureBoard::new()));
        let board: SharedBoard = fixture.clone();
        let (host, cx) = cx.add_window_view(|_, cx| Host(crate::view(board, cx)));
        cx.simulate_resize(gpui::size(gpui::px(900.), gpui::px(900.)));
        let v = host.read_with(cx, |h, _| h.0.clone());
        let id = v.update(cx, |v, cx| {
            v.open_project("VEL", cx);
            let id = v.tasks().iter().find(|t| t.r#ref == "VEL-40").map(|t| t.id.clone()).expect("VEL-40");
            v.open_task(&id, cx);
            id
        });
        cx.update(|window, cx| window.draw(cx).clear());
        (v, fixture, id, cx)
    }

    fn draw(cx: &mut VisualTestContext) {
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear());
        cx.run_until_parked();
    }

    fn is_closed(f: &Rc<RefCell<FixtureBoard>>, id: &str) -> bool {
        f.borrow().tasks("VEL").iter().any(|t| t.id == id && closed(t))
    }

    /// ⌥⌘X on the open card closes it as not needed, saying so; its ⋯ then has no Close as.
    #[gpui::test]
    fn the_task_keys_close_the_open_card(cx: &mut TestAppContext) {
        let (v, fixture, id, cx) = card(cx);
        assert!(v.update(cx, |v, cx| v.run_task_key("task.close_not_needed", cx)));
        draw(cx);
        assert!(is_closed(&fixture, &id));
        assert_eq!(v.read_with(cx, |v, _| v.notice.clone()).as_deref(), Some("VEL-40 closed: not needed"));
        assert!(!v.read_with(cx, |v, _| v.can_close(&id)), "Close as is off once it's closed");
        assert!(fixture.borrow().acts().iter().any(|a| a.starts_with("TransitionTask VEL-40 to=done outcome=OUTCOME_NOT_PLANNED")));
    }

    /// ⋯'s Close as Done, pressed from the tree, closes it as done.
    #[gpui::test]
    fn the_cards_more_menu_closes_it_as_done(cx: &mut TestAppContext) {
        let (v, fixture, id, cx) = card(cx);
        v.update(cx, |v, cx| v.toggle_card_menu(crate::card::CardMenu::More, cx));
        draw(cx);
        let req = next_ui::accesskit::ActionRequest {
            action: next_ui::accesskit::Action::Click,
            target_tree: next_ui::accesskit::TreeId::ROOT,
            target_node: next_ui::accesskit::NodeId(crate::card::A_CLOSE_DONE),
            data: None,
        };
        assert!(v.update(cx, |v, cx| Screen::act(v, &req, cx)));
        draw(cx);
        assert!(is_closed(&fixture, &id));
        assert!(fixture.borrow().acts().iter().any(|a| a.contains("outcome=OUTCOME_COMPLETED")));
    }

    /// ⌥⌘⌫ asks first ("Delete VEL-40?"); Delete deletes it, and the card goes back to the board. A member is told
    /// only owners and admins can.
    #[gpui::test]
    fn delete_asks_first_then_deletes(cx: &mut TestAppContext) {
        let (v, fixture, id, cx) = card(cx);
        fixture.borrow_mut().workspace.role = next_board::pb::member::Role::ROLE_MEMBER;
        v.update(cx, |v, cx| v.run_task_key("task.delete", cx));
        assert_eq!(v.read_with(cx, |v, _| v.notice.clone()).as_deref(), Some(tc::OWNERS_ONLY));
        fixture.borrow_mut().workspace.role = next_board::pb::member::Role::ROLE_OWNER;
        v.update(cx, |v, cx| v.run_task_key("task.delete", cx));
        draw(cx);
        assert!(cx.has_pending_prompt(), "it asks first");
        cx.simulate_prompt_answer("Delete");
        draw(cx);
        assert!(fixture.borrow().tasks("VEL").iter().all(|t| t.id != id), "gone");
        assert_eq!(v.read_with(cx, |v, _| v.notice.clone()).as_deref(), Some("VEL-40 deleted"));
        assert!(v.read_with(cx, |v, _| v.page != Page::Task(id.clone())), "back to the board");
    }
}
