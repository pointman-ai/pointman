//! Duplicate of… and Move to Project… (VEL-104; MB-576, MB-627), as the Swift app asks them (its KeyPicker): a list
//! over the board, typing narrows it (a task by its title or its number, a project by its name or key, an epic by its
//! title or ref), ↑↓ (⌃N ⌃P) move, Return picks, Esc clears what's typed, then backs out.
//!   - Duplicate of… (⌥⌘O, its card's ⋯): the board's other tasks, the open ones first in the board's order, then the
//!     closed; picking one closes the task as its duplicate
//!   - Move to Project… (⌥⌘P, its card's ⋯): the other projects that aren't archived; then "Under which epic?", No epic
//!     first, then that project's epics; picking moves it there, off this board

use gpui::{AnyElement, Context, KeyDownEvent, div, prelude::*};
use next_board::task_close::{self as tc, TaskClose};
use next_theme::Palette;
use next_theme::tokens::{self, Fill, Radius, Space, TypeStyle, Typed, pt};
use next_ui::accesskit::Role;

use crate::{Page, ProjectsView, score, task_title, title_of};

/// the picker's node ids: its heading, then its rows
pub(crate) const A_TPICK: u64 = 128_000;
pub(crate) const A_TPICK0: u64 = 128_001;
const ROWS: usize = 99;

/// What the picker picks for.
#[derive(Clone, Debug, PartialEq)]
pub enum PickFor {
    /// the original a task (its id) duplicates
    Duplicate(String),
    /// the project a task moves to
    Project(String),
    /// the epic it goes under there (task id, project key)
    Epic(String, String),
}

/// The picker while it's up.
#[derive(Clone, Debug, PartialEq)]
pub struct Pick {
    pub on: PickFor,
    /// what's typed
    pub query: String,
    /// the row moved to; None: the first
    pub at: Option<usize>,
}

/// A row: what it picks (None: No epic), and its words.
#[derive(Clone, Debug, PartialEq)]
pub struct PickRow {
    pub id: Option<String>,
    pub label: String,
}

/// Whether a click from the tree is on one of its rows.
pub(crate) fn clicks(id: u64) -> bool {
    (A_TPICK0..A_TPICK0 + ROWS as u64).contains(&id)
}

/// Whether what's typed names `r` (MB-12): "MB-12", "mb-12" or its number, "12".
pub fn names_ref(r: &str, query: &str) -> bool {
    let q = query.trim().to_lowercase();
    !q.is_empty() && (r.to_lowercase() == q || r.rsplit('-').next() == Some(q.as_str()))
}

impl ProjectsView {
    /// Its heading.
    pub fn pick_title(&self) -> &'static str {
        match self.pick.as_ref().map(|p| &p.on) {
            Some(PickFor::Duplicate(_)) => "Duplicate of\u{2026}",
            Some(PickFor::Project(_)) => "Move to which project?",
            Some(PickFor::Epic(..)) => "Under which epic?",
            None => "",
        }
    }

    /// Its rows for what's typed.
    pub fn pick_rows(&self) -> Vec<PickRow> {
        let Some(pick) = &self.pick else { return vec![] };
        let q = pick.query.as_str();
        let hit = |title: &str, r: &str| q.trim().is_empty() || score(title, q).is_some() || score(r, q).is_some() || names_ref(r, q);
        match &pick.on {
            PickFor::Duplicate(task) => {
                let others = self.tasks.iter().filter(|t| &t.id != task && hit(&task_title(t), &t.r#ref));
                let (closed, open): (Vec<_>, Vec<_>) = others.partition(|t| tc::closed(t));
                open.into_iter().chain(closed).map(|t| PickRow { id: Some(t.id.clone()), label: format!("{}  {}", t.r#ref, task_title(t)) }).collect()
            }
            PickFor::Project(_) => self
                .projects
                .iter()
                .filter(|p| p.archived_at.as_option().is_none() && p.key != self.key && hit(&title_of(p), &p.key))
                .map(|p| PickRow { id: Some(p.key.clone()), label: format!("{}  {}", p.key, title_of(p)) })
                .collect(),
            PickFor::Epic(_, project) => {
                let epics = self.board.borrow().epics(project);
                let none = (q.trim().is_empty() || score("No epic", q).is_some()).then(|| PickRow { id: None, label: "No epic".into() });
                none.into_iter()
                    .chain(epics.iter().filter(|e| hit(&e.work.as_option().map(|w| w.title.clone()).unwrap_or_default(), &e.r#ref)).map(|e| PickRow {
                        id: Some(e.id.clone()),
                        label: format!("{}  {}", e.r#ref, e.work.as_option().map(|w| w.title.clone()).unwrap_or_default()),
                    }))
                    .collect()
            }
        }
    }

    /// The row Return picks: the one moved to, else the first.
    pub fn pick_current(&self, rows: &[PickRow]) -> Option<usize> {
        let at = self.pick.as_ref()?.at.unwrap_or(0);
        (at < rows.len()).then_some(at)
    }

    /// Duplicate of… or Move to Project… for a task: the picker up; a closed task can't be closed again.
    pub fn open_pick(&mut self, on: PickFor, cx: &mut Context<Self>) {
        if let PickFor::Duplicate(task) = &on
            && !self.can_close(task)
        {
            self.notice = Some(tc::ALREADY_CLOSED.into());
            cx.notify();
            return;
        }
        self.card_menu = None;
        self.pick = Some(Pick { on, query: String::new(), at: None });
        cx.notify();
    }

    /// Picks row `i`: the duplicate's original (it closes), the project (then its epic), or the epic (it moves).
    pub fn pick_choose(&mut self, i: usize, cx: &mut Context<Self>) {
        let rows = self.pick_rows();
        let (Some(row), Some(pick)) = (rows.get(i).cloned(), self.pick.clone()) else { return };
        match pick.on {
            PickFor::Duplicate(task) => {
                self.pick = None;
                if let Some(of) = row.id {
                    self.close_task(&task, TaskClose::Duplicate(of), cx);
                }
            }
            PickFor::Project(task) => {
                let Some(key) = row.id else { return };
                self.pick = Some(Pick { on: PickFor::Epic(task, key), query: String::new(), at: None });
            }
            PickFor::Epic(task, key) => {
                self.pick = None;
                self.move_task_now(&task, &key, row.id.as_deref(), cx);
            }
        }
        cx.notify();
    }

    /// The move picked: off this board (its card closed, if it was open), the notice saying where; why not, else.
    fn move_task_now(&mut self, task: &str, project: &str, epic: Option<&str>, cx: &mut Context<Self>) {
        let Some(r) = self.tasks.iter().find(|t| t.id == task).map(|t| t.r#ref.clone()) else { return };
        let done = self.board.borrow_mut().move_to_project(task, project, epic);
        match done {
            Ok(()) => {
                self.notice = Some(tc::moved_line(&r, project));
                if self.card.as_deref() == Some(task) {
                    self.card = None;
                }
                if self.page == Page::Task(task.to_string()) && !self.card_only {
                    self.back(cx);
                }
            }
            Err(why) => self.notice = Some(why),
        }
        self.load_items();
        cx.notify();
    }

    /// A row pressed from the tree, as its click.
    pub(crate) fn pick_click(&mut self, id: u64, cx: &mut Context<Self>) -> bool {
        if self.pick.is_none() {
            return false;
        }
        self.pick_choose((id - A_TPICK0) as usize, cx);
        true
    }

    /// A key while the picker's up (its KeyPicker's): typing narrows, ↑↓ move, Return picks, Esc clears what's typed,
    /// then closes it. False: not its own (⌘ keys go on).
    pub(crate) fn pick_key(&mut self, e: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let k = &e.keystroke;
        if k.modifiers.platform || k.modifiers.alt || k.modifiers.function {
            return false;
        }
        let ctrl = k.modifiers.control;
        let rows = self.pick_rows();
        let Some(pick) = self.pick.as_mut() else { return false };
        let step = |at: Option<usize>, by: isize| -> Option<usize> {
            let from = at.unwrap_or(0) as isize;
            let to = (from + by).clamp(0, rows.len().saturating_sub(1) as isize);
            Some(to as usize)
        };
        match k.key.as_str() {
            "down" if !ctrl => pick.at = step(pick.at, 1),
            "n" if ctrl => pick.at = step(pick.at, 1),
            "up" if !ctrl => pick.at = step(pick.at, -1),
            "p" if ctrl => pick.at = step(pick.at, -1),
            _ if ctrl => return false,
            "enter" => {
                if let Some(i) = self.pick_current(&rows) {
                    self.pick_choose(i, cx);
                }
                return true;
            }
            "escape" if pick.query.is_empty() => self.pick = None,
            "escape" => {
                pick.query.clear();
                pick.at = None;
            }
            "backspace" => {
                pick.query.pop();
                pick.at = None;
            }
            _ => {
                let typed = k.key_char.clone().unwrap_or_default();
                if typed.is_empty() || typed.chars().any(char::is_control) {
                    return false;
                }
                pick.query.push_str(&typed);
                pick.at = None;
            }
        }
        cx.notify();
        true
    }

    /// The picker over the board, while it's up: its heading, what's typed, its rows (the current one in the accent's
    /// tint), on the view's own surface with an edge and a shadow.
    pub(crate) fn pick_el(&mut self, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let pick = self.pick.clone()?;
        let rows = self.pick_rows();
        let current = self.pick_current(&rows);
        let heading = self.pick_title();
        let tag = self.node(A_TPICK, Role::Heading, heading.into(), false, false);
        let typed = !pick.query.is_empty();
        let field = div()
            .px(pt(Space::S))
            .py(pt(Space::XS))
            .rounded(pt(Radius::CHIP))
            .bg(tokens::alpha(p.text, 0.06))
            .typed(TypeStyle::Body, p)
            .text_color(if typed { p.text } else { p.dim })
            .child(if typed { pick.query.clone() } else { "Type to find one".into() });
        let mut list = div().id("task-pick-rows").flex().flex_col().max_h(pt(320.)).overflow_y_scroll();
        for (i, row) in rows.iter().enumerate().take(ROWS) {
            let on = current == Some(i);
            let node = self.node(A_TPICK0 + i as u64, Role::MenuItem, row.label.clone(), on, true);
            list = list.child(
                div()
                    .id(("task-pick-row", i))
                    .relative()
                    .px(pt(Space::S))
                    .py(pt(Space::XS))
                    .rounded(pt(Radius::CHIP))
                    .cursor_pointer()
                    .truncate()
                    .when(on, |d| d.bg(tokens::alpha(p.accent, Fill::CHIP)))
                    .child(node)
                    .child(row.label.clone())
                    .on_click(cx.listener(move |v, _, _, cx| v.pick_choose(i, cx))),
            );
        }
        if rows.is_empty() {
            list = list.child(div().px(pt(Space::S)).py(pt(Space::XS)).text_color(p.dim).child("Nothing matches"));
        }
        Some(
            div()
                .id("task-pick")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .flex()
                .justify_center()
                .pt(pt(Space::XL))
                .occlude()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(pt(Space::S))
                        .w(pt(360.))
                        .max_h(pt(440.))
                        .p(pt(Space::M))
                        .rounded(pt(Radius::CONTROL))
                        .border_1()
                        .border_color(p.edge)
                        .bg(p.top)
                        .shadow_lg()
                        .text_color(p.text)
                        .typed(TypeStyle::Callout, p)
                        .child(div().relative().typed(TypeStyle::Headline, p).child(tag).child(heading))
                        .child(field)
                        .child(list),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use gpui::{Context, Entity, IntoElement, Render, TestAppContext, VisualTestContext, Window, div, prelude::*};
    use next_board::{Board, FixtureBoard, SharedBoard};

    use super::*;

    struct Host(Entity<ProjectsView>);
    impl Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size_full().child(self.0.clone())
        }
    }

    /// VEL's board drawn, VEL-40 picked, the board with the keys.
    fn board(cx: &mut TestAppContext) -> (Entity<ProjectsView>, Rc<RefCell<FixtureBoard>>, String, &mut VisualTestContext) {
        cx.update(|cx| next_theme::install(cx, "night"));
        let fixture = Rc::new(RefCell::new(FixtureBoard::new()));
        let shared: SharedBoard = fixture.clone();
        let (host, cx) = cx.add_window_view(|_, cx| Host(crate::view(shared, cx)));
        cx.simulate_resize(gpui::size(gpui::px(1000.), gpui::px(900.)));
        let v = host.read_with(cx, |h, _| h.0.clone());
        let id = v.update(cx, |v, cx| {
            v.open_project("VEL", cx);
            let id = v.tasks().iter().find(|t| t.r#ref == "VEL-40").map(|t| t.id.clone()).expect("VEL-40");
            v.card = Some(id.clone());
            id
        });
        cx.update(|window, cx| {
            let f = v.read(cx).focus.clone();
            window.focus(&f);
            window.draw(cx).clear()
        });
        (v, fixture, id, cx)
    }

    fn draw(cx: &mut VisualTestContext) {
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear());
        cx.run_until_parked();
    }

    #[test]
    fn a_number_names_a_ref() {
        assert!(names_ref("VEL-12", "12") && names_ref("VEL-12", "vel-12") && !names_ref("VEL-12", "1") && !names_ref("VEL-12", ""));
    }

    /// ⌥⌘O's picker: the board's other tasks, the open ones first; typing a number narrows it to that task, and Return
    /// closes VEL-40 as its duplicate.
    #[gpui::test]
    fn duplicate_of_picks_the_original_by_its_number(cx: &mut TestAppContext) {
        let (v, fixture, id, cx) = board(cx);
        assert!(v.update(cx, |v, cx| v.run_task_key("task.close_duplicate", cx)));
        draw(cx);
        let rows = v.read_with(cx, |v, _| v.pick_rows());
        assert!(rows.iter().all(|r| r.id.as_deref() != Some(id.as_str())), "not itself");
        let closed_at = rows.iter().position(|r| fixture.borrow().tasks("VEL").iter().any(|t| Some(&t.id) == r.id.as_ref() && tc::closed(t)));
        let open_after = closed_at.is_some_and(|c| rows[c..].iter().any(|r| fixture.borrow().tasks("VEL").iter().any(|t| Some(&t.id) == r.id.as_ref() && !tc::closed(t))));
        assert!(!open_after, "open ones first, then the closed");
        let original = fixture.borrow().tasks("VEL").into_iter().find(|t| t.id != id && !tc::closed(t)).expect("another open task");
        let number = original.r#ref.rsplit('-').next().unwrap().to_string();
        cx.simulate_keystrokes(&number.chars().map(|c| c.to_string()).collect::<Vec<_>>().join(" "));
        draw(cx);
        assert_eq!(v.read_with(cx, |v, _| v.pick_rows().first().and_then(|r| r.id.clone())), Some(original.id.clone()));
        cx.simulate_keystrokes("enter");
        draw(cx);
        let now = fixture.borrow().tasks("VEL").into_iter().find(|t| t.id == id).unwrap();
        assert_eq!(now.duplicate_of.as_option().map(|r| r.id.clone()), Some(original.id.clone()));
        assert!(v.read_with(cx, |v, _| v.pick.is_none()), "put away");
    }

    /// ⌥⌘P: the other projects, then Under which epic? with No epic first; picking No epic moves it off VEL's board.
    #[gpui::test]
    fn move_to_project_picks_a_project_then_an_epic(cx: &mut TestAppContext) {
        let (v, fixture, id, cx) = board(cx);
        v.update(cx, |v, cx| v.run_task_key("task.move_project", cx));
        draw(cx);
        let keys: Vec<String> = v.read_with(cx, |v, _| v.pick_rows().into_iter().filter_map(|r| r.id).collect());
        assert!(!keys.contains(&"VEL".to_string()) && keys.contains(&"GTM".to_string()), "{keys:?}");
        cx.simulate_keystrokes("g t m");
        cx.simulate_keystrokes("enter");
        draw(cx);
        assert_eq!(v.read_with(cx, |v, _| v.pick_title()), "Under which epic?");
        assert_eq!(v.read_with(cx, |v, _| v.pick_rows().first().map(|r| (r.id.clone(), r.label.clone()))), Some((None, "No epic".to_string())));
        cx.simulate_keystrokes("enter");
        draw(cx);
        assert!(fixture.borrow().tasks("VEL").iter().all(|t| t.id != id), "off VEL's board");
        assert!(fixture.borrow().tasks("GTM").iter().any(|t| t.id == id), "on GTM's");
        assert!(v.read_with(cx, |v, _| v.notice.clone()).is_some_and(|n| n.ends_with("moved to GTM")));
    }

    /// Esc clears what's typed, then puts the picker away with nothing done.
    #[gpui::test]
    fn esc_backs_out(cx: &mut TestAppContext) {
        let (v, fixture, _, cx) = board(cx);
        v.update(cx, |v, cx| v.run_task_key("task.move_project", cx));
        cx.simulate_keystrokes("g");
        cx.simulate_keystrokes("escape");
        assert_eq!(v.read_with(cx, |v, _| v.pick.as_ref().map(|p| p.query.clone())), Some(String::new()), "cleared");
        cx.simulate_keystrokes("escape");
        assert!(v.read_with(cx, |v, _| v.pick.is_none()));
        assert!(fixture.borrow().acts().is_empty(), "nothing done");
    }
}
