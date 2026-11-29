//! The template for a screen crate. Copy this folder to `crates/next-<screen>`, rename it, and replace the view.
//!
//! What a screen crate gives the app:
//!   - `pub fn view(board, cx) -> Entity<…>`: the screen, drawing from a `Board` (never from the network).
//!   - `pub fn actions() -> Vec<Action>`: its own actions, for the menus and the keys (the app registers them).
//!   - an accessibility tree: `impl Screen`, and `a11y::add_screen(cx, &entity)` once the view exists.
//!   - `examples/demo-example.rs`: the screen alone in a window with fixtures (`cargo run -p next-<screen> --example demo-<screen>`).
//! Sizes are rems (the whole-app zoom follows); colours come from `next_theme::palette(cx)`; nothing else is global.

use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, Focusable, IntoElement, ListAlignment, ListState, Render, Window, div,
    list, prelude::*, px,
};
use next_actions::Action;
use next_board::{SharedBoard, Thread};
use next_theme::palette;
use next_ui::a11y::{self, Fragment, Screen};
use next_ui::accesskit::{self, Action as A11yAction, Node, NodeId, Role};
use next_ui::{Rects, arect, forget, track};

/// this screen's node ids
const A_LIST: u64 = 50_000;
const A_ROW0: u64 = 50_100;

pub struct ThreadsView {
    board: SharedBoard,
    channel: String,
    threads: Vec<Thread>,
    selected: usize,
    list: ListState,
    rects: Rects,
    focus: FocusHandle,
}

/// The screen: your channels (Next's own names are the old ones until VEL-186: a `Thread` is a channel).
pub fn view(board: SharedBoard, cx: &mut App) -> Entity<ThreadsView> {
    let channel = board.borrow().channels().first().map(|c| c.id.clone()).unwrap_or_default();
    cx.new(|cx| {
        let threads = board.borrow().channels();
        let list = ListState::new(threads.len(), ListAlignment::Top, px(200.));
        ThreadsView { board, channel, threads, selected: 0, list, rects: Rects::default(), focus: cx.focus_handle() }
    })
}

/// Its own actions: ids are `<group>.<name>`, and the group is the screen's; a default key is optional.
pub fn actions() -> Vec<Action> {
    vec![Action::custom("example.reload", "Reload the Example", &[])]
}

impl ThreadsView {
    pub fn select(&mut self, ix: usize, cx: &mut Context<Self>) {
        if ix < self.threads.len() {
            self.selected = ix;
            cx.notify();
        }
    }

    /// what the `example.reload` action does: asks the board again
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        self.board.borrow_mut().refresh();
        self.threads = self.board.borrow().channels();
        self.list.reset(self.threads.len());
        cx.notify();
    }

    pub fn selected(&self) -> Option<&Thread> {
        self.threads.get(self.selected)
    }

    fn row(&self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let Some(t) = self.threads.get(ix) else { return div().into_any_element() };
        let p = palette(cx);
        let on = ix == self.selected;
        div()
            .id(("example-row", ix))
            .relative()
            .flex()
            .flex_col()
            .px_3()
            .py_2()
            .rounded_md()
            .cursor_pointer()
            .when(on, |d| d.bg(p.surface).border_1().border_color(p.edge))
            .child(track(&self.rects, A_ROW0 + ix as u64))
            .child(div().font_weight(gpui::FontWeight::SEMIBOLD).child(next_board::title(t)))
            .child(div().text_color(p.dim).text_xs().child(t.topic.clone().unwrap_or_default()))
            .on_click(cx.listener(move |v, _, _, cx| v.select(ix, cx)))
            .into_any_element()
    }
}

impl Focusable for ThreadsView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for ThreadsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        forget(&self.rects, A_LIST..A_ROW0 + 1_000_000);
        a11y::request(window, cx);
        let me = cx.entity();
        div()
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .p_2()
            .child(track(&self.rects, A_LIST))
            .child(list(self.list.clone(), move |ix, _, cx| me.update(cx, |v, cx| v.row(ix, cx))).flex_1().w_full())
            .child(div().p_2().text_xs().text_color(palette(cx).dim).child(format!("{} channels", self.threads.len())))
    }
}

impl Screen for ThreadsView {
    fn rects(&self) -> Rects {
        self.rects.clone()
    }

    fn fragment(&self, _cx: &App) -> Fragment {
        let rects = self.rects.borrow();
        let mut visible: Vec<usize> =
            rects.keys().filter(|k| **k >= A_ROW0).map(|k| (*k - A_ROW0) as usize).filter(|i| *i < self.threads.len()).collect();
        visible.sort();
        let mut nodes = vec![];
        for ix in &visible {
            let t = &self.threads[*ix];
            let mut n = Node::new(Role::ListItem);
            n.set_label(format!("{}: {}", next_board::title(t), t.topic.clone().unwrap_or_default()));
            n.set_selected(*ix == self.selected);
            n.add_action(A11yAction::Click);
            if let Some(b) = rects.get(&(A_ROW0 + *ix as u64)) {
                n.set_bounds(arect(*b));
            }
            nodes.push((NodeId(A_ROW0 + *ix as u64), n));
        }
        let mut list = Node::new(Role::List);
        list.set_label("Your channels".to_string());
        list.set_children(visible.iter().map(|i| NodeId(A_ROW0 + *i as u64)).collect::<Vec<_>>());
        if let Some(b) = rects.get(&A_LIST) {
            list.set_bounds(arect(*b));
        }
        nodes.push((NodeId(A_LIST), list));
        Fragment { root: NodeId(A_LIST), nodes, focus: None }
    }

    fn act(&mut self, req: &accesskit::ActionRequest, cx: &mut Context<Self>) -> bool {
        let id = req.target_node.0;
        if id >= A_ROW0 && req.action == A11yAction::Click {
            self.select((id - A_ROW0) as usize, cx);
            return true;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::TestAppContext;

    #[gpui::test]
    fn the_view_lists_your_channels(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "night"));
        let board = next_board::fixture();
        let names: Vec<String> = board.borrow().channels().iter().map(next_board::title).collect();
        let v = cx.update(|cx| view(board, cx));
        v.read_with(cx, |v, _| assert_eq!(v.selected().map(next_board::title), names.first().cloned()));
        v.update(cx, |v, cx| v.select(2, cx));
        v.read_with(cx, |v, _| assert_eq!(v.selected().map(next_board::title), names.get(2).cloned()));
    }

    #[test]
    fn its_actions_are_named() {
        assert_eq!(actions()[0].id, "example.reload");
    }
}
