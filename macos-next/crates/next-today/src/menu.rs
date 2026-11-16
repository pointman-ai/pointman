//! A todo's row menu (VEL-104), as TodayBlocks.swift's: right-clicked, or VoiceOver's Show Menu on it: Done (or Not
//! done), Edit, Move up and Move down (not past either end), then Delete under a line. In the accessibility tree a Menu
//! of MenuItems, the first with the focus; a click outside, or Esc, closes it. Edit from the tree waits for the next
//! draw, which has the window its text box needs.

use gpui::{AnyElement, Context, Pixels, Point, anchored, deferred, div, prelude::*, px};
use next_theme::palette;
use next_theme::tokens::{self, Fill, Radius, Space, pt};
use next_ui::accesskit::{Action as A11yAction, Node, NodeId, Role};
use next_ui::{arect, track};

use crate::{A_ROW0, TodayView};

/// the menu's node ids: the menu, then its items
pub const A_MENU: u64 = 209_000;
const A_MENU_END: u64 = 209_010;

/// Its items for a todo: (words, what it does, whether a line goes over it). `done`: it's ticked; `first`/`last`: at
/// that end, so it doesn't move that way.
pub fn items(done: bool, first: bool, last: bool) -> Vec<(&'static str, &'static str, bool)> {
    let mut out = vec![(if done { "Not done" } else { "Done" }, "tick", false), ("Edit", "edit", false)];
    if !first {
        out.push(("Move up", "up", false));
    }
    if !last {
        out.push(("Move down", "down", false));
    }
    out.push(("Delete", "delete", true));
    out
}

pub(crate) fn owns(id: u64) -> bool {
    (A_MENU..A_MENU_END).contains(&id)
}

impl TodayView {
    fn menu_items(&self) -> Vec<(&'static str, &'static str, bool)> {
        let Some((id, _)) = &self.menu else { return vec![] };
        let todos = self.todos();
        let Some(ix) = todos.iter().position(|i| &i.id == id) else { return vec![] };
        items(todos[ix].done, ix == 0, ix + 1 == todos.len())
    }

    /// A todo right-clicked: its menu there, the keys on its row.
    pub fn open_menu(&mut self, id: &str, at: Point<Pixels>, cx: &mut Context<Self>) {
        self.at = Some(crate::At::Row(id.to_string()));
        self.menu = Some((id.to_string(), at));
        cx.notify();
    }

    /// VoiceOver's Show Menu on row `n`.
    pub(crate) fn show_menu(&mut self, n: usize, cx: &mut Context<Self>) -> bool {
        let Some(id) = self.todos().get(n).map(|i| i.id.clone()) else { return false };
        let at = self.rects.borrow().get(&(A_ROW0 + n as u64)).map(|b| gpui::point(b.origin.x + px(60.), b.origin.y + b.size.height / 2.)).unwrap_or_default();
        self.open_menu(&id, at, cx);
        true
    }

    /// An item of the open menu: as its key does (Space, ↩, ⌥⌘↑ ⌥⌘↓, ⌘⌫); Edit waits for the window (`edit_wanted`).
    pub(crate) fn menu_run(&mut self, run: &str, cx: &mut Context<Self>) {
        let Some((id, _)) = self.menu.take() else { return };
        match run {
            "tick" => self.tick(&id, cx),
            "edit" => self.edit_wanted = Some(id),
            "up" => self.move_by(&id, -1, cx),
            "down" => self.move_by(&id, 1, cx),
            "delete" => self.delete(&id, cx),
            _ => {}
        }
        cx.notify();
    }

    /// A press from the tree on one of its items.
    pub(crate) fn menu_press(&mut self, node: u64, cx: &mut Context<Self>) -> bool {
        let Some((_, run, _)) = self.menu_items().get(node.wrapping_sub(A_MENU + 1) as usize).copied() else { return false };
        self.menu_run(run, cx);
        true
    }

    /// The open menu's nodes; the item with the focus.
    pub(crate) fn menu_nodes(&self, nodes: &mut Vec<(NodeId, Node)>, kids: &mut Vec<NodeId>) -> Option<NodeId> {
        self.menu.as_ref()?;
        let rects = self.rects.borrow();
        let mut its = vec![];
        for (i, (words, _, _)) in self.menu_items().into_iter().enumerate() {
            let id = A_MENU + 1 + i as u64;
            let mut n = Node::new(Role::MenuItem);
            n.set_label(words);
            n.add_action(A11yAction::Click);
            if let Some(b) = rects.get(&id) {
                n.set_bounds(arect(*b));
            }
            nodes.push((NodeId(id), n));
            its.push(NodeId(id));
        }
        let first = its.first().copied();
        let mut m = Node::new(Role::Menu);
        m.set_label("Todo");
        if let Some(b) = rects.get(&A_MENU) {
            m.set_bounds(arect(*b));
        }
        m.set_children(its);
        nodes.push((NodeId(A_MENU), m));
        kids.push(NodeId(A_MENU));
        first
    }

    /// The open menu over Today, closed by a click outside it.
    pub(crate) fn menu_el(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (_, at) = self.menu.clone()?;
        let p = palette(cx).clone();
        let mut rows = vec![];
        for (i, (words, run, line)) in self.menu_items().into_iter().enumerate() {
            if line {
                rows.push(div().my(pt(Space::XS)).h(px(1.)).bg(p.edge).into_any_element());
            }
            rows.push(
                div()
                    .id(("todo-menu-item", i))
                    .relative()
                    .child(track(&self.rects, A_MENU + 1 + i as u64))
                    .px(pt(Space::S))
                    .py(pt(Space::XS))
                    .rounded(pt(Radius::CHIP))
                    .cursor_pointer()
                    .whitespace_nowrap()
                    .when(run == "delete", |d| d.text_color(p.alert))
                    .hover(|d| d.bg(tokens::alpha(p.accent, Fill::CHIP)))
                    .child(words)
                    .on_click(cx.listener(move |v, _, _, cx| v.menu_run(run, cx)))
                    .into_any_element(),
            );
        }
        Some(
            div()
                .id("todo-menu-away")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .on_mouse_down(gpui::MouseButton::Left, cx.listener(|v, _, _, cx| {
                    v.menu = None;
                    cx.notify();
                }))
                // `at` is in the window's points (the click's, its row's box): there, kept inside the window, and over
                // the panels beside Today, as the post menu is
                .child(
                    deferred(
                        anchored().position(at).snap_to_window_with_margin(gpui::Edges::all(px(8.))).child(
                            div()
                                .id("todo-menu")
                                .occlude()
                                // a file's Mac view under it comes off while it's up (VEL-147)
                                .child(next_ui::cover())
                                .relative()
                                .child(track(&self.rects, A_MENU))
                                .min_w(pt(160.))
                                .p(pt(Space::XS))
                                .rounded(pt(Radius::CONTROL))
                                .border_1()
                                .border_color(p.edge)
                                .bg(p.surface)
                                .shadow_md()
                                .text_color(p.text)
                                .children(rows),
                        ),
                    )
                    .with_priority(1),
                )
                .into_any_element(),
        )
    }
}

/// A todo being dragged to another's place (PaneChecklist's .onMove): its id, and its words for the ghost.
#[derive(Clone)]
pub struct TodoDrag {
    pub id: String,
    pub text: String,
}

/// What follows the pointer while a todo is dragged.
pub struct TodoGhost(pub String);

impl gpui::Render for TodoGhost {
    fn render(&mut self, _: &mut gpui::Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx).clone();
        div().px_2().py_1().rounded_md().bg(p.surface).border_1().border_color(p.accent).text_color(p.text).child(self.0.clone())
    }
}

impl TodayView {
    /// A todo dropped on another's row takes its place: before it when it came from below, after it when from above,
    /// the same write as ⌥⌘↑ ⌥⌘↓ (`today::reorder`). Dropped on itself, it stays.
    pub fn drop_todo(&mut self, id: &str, on: &str, cx: &mut Context<Self>) {
        let items = self.todos();
        let (Some(from), Some(to)) = (items.iter().position(|i| i.id == id), items.iter().position(|i| i.id == on)) else { return };
        if from == to {
            return;
        }
        self.send(crate::TODOS, crate::TODOS, next_board::today::reorder(id, on, to < from), cx);
        self.at = Some(crate::At::Row(id.to_string()));
    }
}

#[cfg(test)]
mod menu_tests {
    use super::*;

    #[test]
    fn a_todos_menu_is_swifts() {
        let words = |v: Vec<(&'static str, &'static str, bool)>| v.into_iter().map(|(w, _, l)| (w, l)).collect::<Vec<_>>();
        assert_eq!(words(items(false, true, false)), [("Done", false), ("Edit", false), ("Move down", false), ("Delete", true)]);
        assert_eq!(words(items(true, false, true)), [("Not done", false), ("Edit", false), ("Move up", false), ("Delete", true)]);
    }
}
