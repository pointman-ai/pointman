//! The Terminals screen: the terminals open on your machines (the board's), and the one you pick, live, beside the
//! list. The sidebar's Terminals row opens it, filling the window as Files and Workflows do. Its own accessibility nodes
//! are 141000–141999; the pane it shows is a screen of its own (140000s), in the tree while it's shown.
//!
//! Keys while the list has them: ↓/j and ↑/k pick, ↩/→/l gives the terminal the keyboard.

use gpui::{
    App, Context, Entity, FocusHandle, Focusable, IntoElement, KeyDownEvent, Render, Window, WindowId, div, prelude::*, rems,
};
use next_board::{SharedBoard, Terminal, pb};
use next_theme::palette;
use next_ui::a11y::{self, Fragment, Screen};
use next_ui::accesskit::{Action as A11yAction, ActionRequest, Node, NodeId, Role};
use next_ui::{Rects, arect, forget, track};

use crate::{TerminalPane, pane};

pub const A_VIEW: u64 = 141_000;
pub const A_LIST: u64 = 141_001;
pub const A_EMPTY: u64 = 141_002;
pub const A_ROW0: u64 = 141_100;
pub const A_END: u64 = 142_000;

pub struct TerminalsView {
    board: SharedBoard,
    terminals: Vec<Terminal>,
    selected: usize,
    pane: Option<Entity<TerminalPane>>,
    focus: FocusHandle,
    rects: Rects,
    window: Option<WindowId>,
}

/// The Terminals screen, on the first terminal the board lists.
pub fn terminals_view(board: SharedBoard, cx: &mut App) -> Entity<TerminalsView> {
    cx.new(|cx| {
        let terminals = board.borrow().terminals();
        TerminalsView { board, terminals, selected: 0, pane: None, focus: cx.focus_handle(), rects: Rects::default(), window: None }
    })
}

/// A terminal as a row says it: a shell's folder, or the agent's session; and where it is.
pub fn row_title(t: &Terminal) -> (String, String) {
    let title = if t.kind == pb::terminal::Kind::KIND_SESSION {
        t.agent.as_option().map(|a| format!("@{}'s session", a.name)).unwrap_or_else(|| "Session".into())
    } else {
        t.folder.clone().unwrap_or_else(|| "Shell".into())
    };
    (title, t.machine.name.clone())
}

impl TerminalsView {
    /// the pane it shows now
    pub fn pane(&self) -> Option<&Entity<TerminalPane>> {
        self.pane.as_ref()
    }

    pub fn terminals(&self) -> &[Terminal] {
        &self.terminals
    }

    pub fn selected(&self) -> usize {
        self.selected
    }

    /// Picks a terminal: its pane is shown (made the first time).
    pub fn select(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(t) = self.terminals.get(ix).cloned() else { return };
        self.selected = ix;
        if let Some(w) = self.window {
            self.pane = Some(pane(&self.board, &t, w, cx));
        }
        cx.notify();
    }

    /// The picked terminal takes the keyboard.
    pub fn open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(p) = &self.pane {
            window.focus(&p.focus_handle(cx));
            cx.notify();
        }
    }

    fn on_key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let k = &e.keystroke;
        if k.modifiers.platform || k.modifiers.control || k.modifiers.alt {
            return;
        }
        let n = self.terminals.len();
        match k.key.as_str() {
            "down" | "j" if n > 0 => self.select((self.selected + 1).min(n - 1), cx),
            "up" | "k" => self.select(self.selected.saturating_sub(1), cx),
            "enter" | "right" | "l" => self.open(window, cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    /// The terminals as the board has them now, keeping the one picked (by id).
    fn refresh(&mut self, cx: &mut Context<Self>) {
        let now = self.board.borrow().terminals();
        if now == self.terminals {
            return;
        }
        let picked = self.terminals.get(self.selected).map(|t| t.id.clone());
        self.terminals = now;
        self.selected = picked.and_then(|id| self.terminals.iter().position(|t| t.id == id)).unwrap_or(0);
        let ix = self.selected;
        self.select(ix, cx);
    }
}

impl Focusable for TerminalsView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for TerminalsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.window.is_none() {
            self.window = Some(window.window_handle().window_id());
            crate::remember_window(window);
            let ix = self.selected;
            self.select(ix, cx);
        }
        self.refresh(cx);
        forget(&self.rects, A_VIEW..A_END);
        a11y::request(window, cx);
        let p = palette(cx).clone();
        let list_focused = self.focus.is_focused(window);
        let rows: Vec<_> = self
            .terminals
            .iter()
            .enumerate()
            .map(|(i, t)| {
                let (title, machine) = row_title(t);
                let on = i == self.selected;
                div()
                    .id(("terminal-row", i))
                    .relative()
                    .flex()
                    .flex_col()
                    .mx_1()
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .cursor_pointer()
                    .when(on, |d| d.bg(p.surface))
                    .when(on && list_focused, |d| d.border_1().border_color(p.accent))
                    .child(track(&self.rects, A_ROW0 + i as u64))
                    .child(div().font_weight(gpui::FontWeight::MEDIUM).child(title))
                    .child(div().text_xs().text_color(p.dim).child(machine))
                    .on_click(cx.listener(move |v, _, window, cx| {
                        v.select(i, cx);
                        window.focus(&v.focus);
                    }))
            })
            .collect();
        let list = div()
            .relative()
            .w(rems(16.))
            .flex_none()
            .flex()
            .flex_col()
            .border_r_1()
            .border_color(p.edge)
            .child(track(&self.rects, A_LIST))
            .child(div().px_3().py_2().font_weight(gpui::FontWeight::SEMIBOLD).child("Terminals"))
            .when_some(self.board.borrow().device_problem(), |d, why| {
                d.child(div().id("device-problem").px_3().pb_2().text_xs().text_color(p.alert).child(why))
            })
            .child(div().id("terminals-scroll").flex_1().overflow_y_scroll().children(rows));
        let right = match &self.pane {
            Some(pane) => div().flex_1().min_w_0().p(rems(0.75)).child(pane.clone()),
            None => div()
                .relative()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_color(p.dim)
                .child(track(&self.rects, A_EMPTY))
                .child("No terminals open on your machines"),
        };
        div()
            .relative()
            .key_context("Terminals")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .flex()
            .flex_row()
            .size_full()
            .child(track(&self.rects, A_VIEW))
            .child(list)
            .child(right)
    }
}

impl Screen for TerminalsView {
    fn rects(&self) -> Rects {
        self.rects.clone()
    }

    fn fragment(&self, _cx: &App) -> Fragment {
        let rects = self.rects.borrow();
        let mut nodes = vec![];
        let mut rows = vec![];
        for (i, t) in self.terminals.iter().enumerate() {
            let id = A_ROW0 + i as u64;
            let Some(b) = rects.get(&id) else { continue };
            let (title, machine) = row_title(t);
            let mut n = Node::new(Role::ListItem);
            n.set_label(format!("{title} on {machine}"));
            n.set_selected(i == self.selected);
            n.add_action(A11yAction::Click);
            n.set_bounds(arect(*b));
            nodes.push((NodeId(id), n));
            rows.push(NodeId(id));
        }
        let mut list = Node::new(Role::List);
        list.set_label(format!("Terminals: {}", self.terminals.len()));
        list.set_children(rows);
        if let Some(b) = rects.get(&A_LIST) {
            list.set_bounds(arect(*b));
        }
        nodes.push((NodeId(A_LIST), list));
        let mut kids = vec![NodeId(A_LIST)];
        if let Some(b) = rects.get(&A_EMPTY) {
            let mut e = Node::new(Role::Label);
            e.set_label("No terminals open on your machines");
            e.set_bounds(arect(*b));
            nodes.push((NodeId(A_EMPTY), e));
            kids.push(NodeId(A_EMPTY));
        }
        let mut root = Node::new(Role::Group);
        root.set_label("Terminals");
        root.set_children(kids);
        if let Some(b) = rects.get(&A_VIEW) {
            root.set_bounds(arect(*b));
        }
        nodes.push((NodeId(A_VIEW), root));
        Fragment { root: NodeId(A_VIEW), nodes, focus: None }
    }

    /// the picked row while the list has the keyboard
    fn focus(&self, window: &Window, _cx: &App) -> Option<NodeId> {
        self.focus.is_focused(window).then(|| NodeId(A_ROW0 + self.selected as u64))
    }

    fn act(&mut self, req: &ActionRequest, cx: &mut Context<Self>) -> bool {
        let id = req.target_node.0;
        if req.action != A11yAction::Click || !(A_ROW0..A_END).contains(&id) {
            return false;
        }
        let ix = (id - A_ROW0) as usize;
        if ix >= self.terminals.len() {
            return false;
        }
        self.select(ix, cx);
        true
    }
}
