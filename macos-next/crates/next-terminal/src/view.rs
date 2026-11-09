//! The Terminals screen: the terminals open on your machines (the board's), and the one you pick, live, beside the
//! list. The sidebar's Terminals row opens it, filling the window as Files and Workflows do. Its own accessibility nodes
//! are 141000–141999; the pane it shows is a screen of its own (140000s), in the tree while it's shown.
//!
//! Keys while the list has them: ↓/j and ↑/k pick, ↩/→/l gives the terminal the keyboard.
//!
//! On a live board each row says where its terminal is (here, or the device that opened it). One opened elsewhere can
//! be opened again here, signed by this Mac's device, once that device is in; until then the row says to approve it
//! (`next_board::row_action`). A terminal whose machine is offline is Away: its row says so and nothing opens until
//! the machine is back (a pane already made for it is kept for then). Before anything is sealed to a machine's key the person hasn't confirmed here, the
//! screen asks them to compare it with what the machine shows (terminals-signing.md §6).

use gpui::{
    App, Context, Entity, FocusHandle, Focusable, IntoElement, KeyDownEvent, Render, Window, WindowId, div, prelude::*, rems,
};
use next_board::{APPROVE, DeviceState, KeyCheck, RowAction, SharedBoard, Terminal, machine_away, pb, row_action, row_state};
use next_theme::palette;
use next_ui::a11y::{self, Fragment, Screen};
use next_ui::accesskit::{Action as A11yAction, ActionRequest, Node, NodeId, Role};
use next_ui::{Rects, arect, forget, track};

use crate::{TerminalPane, pane};

pub const A_VIEW: u64 = 141_000;
pub const A_LIST: u64 = 141_001;
pub const A_EMPTY: u64 = 141_002;
pub const A_OPEN: u64 = 141_003;
pub const A_TRUST: u64 = 141_004;
pub const A_CANCEL: u64 = 141_005;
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
    /// what the picked row does when it isn't shown here (live boards)
    action: Option<RowAction>,
    /// the device's state when the rows were last worked out
    device: Option<DeviceState>,
    /// each row's machine is offline (the board's nodes), when the rows were last worked out
    away: Vec<bool>,
    /// why the last Open here didn't start
    refused: Option<String>,
}

/// The Terminals screen, on the first terminal the board lists.
pub fn terminals_view(board: SharedBoard, cx: &mut App) -> Entity<TerminalsView> {
    cx.new(|cx| {
        let terminals = board.borrow().terminals();
        let device = board.borrow().device_state();
        let away = away_of(&terminals, &board);
        TerminalsView {
            board,
            terminals,
            selected: 0,
            pane: None,
            focus: cx.focus_handle(),
            rects: Rects::default(),
            window: None,
            action: None,
            device,
            away,
            refused: None,
        }
    })
}

/// Whether each terminal's machine is offline, as the board's nodes say.
fn away_of(terminals: &[Terminal], board: &SharedBoard) -> Vec<bool> {
    let nodes = board.borrow().nodes();
    terminals.iter().map(|t| machine_away(&t.machine, &nodes)).collect()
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

    /// whether a row's machine is offline
    pub fn away(&self, ix: usize) -> bool {
        self.away.get(ix).copied().unwrap_or(false)
    }

    /// A row's two lines: its title, then its machine and where it is ("nixos · Away").
    pub fn row_words(&self, ix: usize) -> (String, String) {
        let Some(t) = self.terminals.get(ix) else { return Default::default() };
        let (title, machine) = row_title(t);
        let here = self.board.borrow().holds_terminal(&t.id);
        match row_state(t, here, self.away(ix), self.device.as_ref()) {
            Some(state) => (title, format!("{machine} · {state}")),
            None => (title, machine),
        }
    }

    /// Picks a terminal: its pane is shown (made the first time) when its bytes are here; else what can be done.
    pub fn select(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(t) = self.terminals.get(ix).cloned() else { return };
        self.selected = ix;
        self.refused = None;
        let here = self.board.borrow().holds_terminal(&t.id);
        match row_action(here, self.away(ix), self.device.as_ref()) {
            RowAction::Show => {
                self.action = None;
                if let Some(w) = self.window {
                    self.pane = Some(pane(&self.board, &t, w, cx));
                }
            }
            other => {
                self.action = Some(other);
                self.pane = None;
            }
        }
        cx.notify();
    }

    /// Open here: one like the picked terminal, on this Mac (only once its device is in; the board says why not).
    pub fn open_here(&mut self, cx: &mut Context<Self>) {
        let Some(t) = self.terminals.get(self.selected).cloned() else { return };
        if self.away(self.selected) {
            return;
        }
        self.refused = self.board.borrow().open_terminal(&t).err();
        cx.notify();
    }

    /// The person's answer to the machine-key check.
    pub fn answer(&mut self, trust: bool, cx: &mut Context<Self>) {
        self.board.borrow().answer_key_check(trust);
        cx.notify();
    }

    /// What the right side says when no pane is shown.
    pub fn notice(&self) -> String {
        if let Some(why) = &self.refused {
            return why.clone();
        }
        match (&self.action, self.terminals.get(self.selected)) {
            (Some(RowAction::OpenHere), Some(t)) => {
                let (title, machine) = row_title(t);
                format!("{title} on {machine} is open on another device. Open one like it here, signed by this Mac.")
            }
            (Some(RowAction::Approve), _) => APPROVE.into(),
            (Some(RowAction::Away), Some(t)) => {
                let (title, machine) = row_title(t);
                format!("{machine} is away: it's offline. {title} opens again once {machine} is back.")
            }
            (Some(RowAction::Blocked(why)), _) => why.clone(),
            _ => "No terminals open on your machines".into(),
        }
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
        let device = self.board.borrow().device_state();
        let away = away_of(&now, &self.board);
        let here_changed = self.action.is_some()
            && self.terminals.get(self.selected).is_some_and(|t| self.board.borrow().holds_terminal(&t.id));
        if now == self.terminals && device == self.device && away == self.away && !here_changed {
            return;
        }
        self.device = device;
        self.away = away;
        let picked = self.terminals.get(self.selected).map(|t| t.id.clone());
        self.terminals = now;
        self.selected = picked.and_then(|id| self.terminals.iter().position(|t| t.id == id)).unwrap_or(0);
        let ix = self.selected;
        self.select(ix, cx);
    }
}

/// Why this Mac's device key can't sign, for the list's header.
fn device_problem(state: Option<DeviceState>) -> Option<String> {
    match state {
        Some(DeviceState::Problem(why)) => Some(why),
        _ => None,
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
            .map(|(i, _)| {
                let (title, machine) = self.row_words(i);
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
            .when_some(device_problem(self.board.borrow().device_state()), |d, why| {
                d.child(div().id("device-problem").px_3().pb_2().text_xs().text_color(p.alert).child(why))
            })
            .child(div().id("terminals-scroll").flex_1().overflow_y_scroll().children(rows));
        let button = |id: &'static str, label: &'static str, node: u64| {
            div()
                .id(id)
                .relative()
                .px_3()
                .py_1()
                .rounded_md()
                .border_1()
                .border_color(p.edge)
                .bg(p.surface)
                .cursor_pointer()
                .child(track(&self.rects, node))
                .child(label)
        };
        let check = self.board.borrow().key_check();
        let problem = self.board.borrow().open_problem();
        // on this screen it's on its own: its bar and edge (a panel draws it bare)
        if let Some(pane) = self.pane.clone() {
            pane.update(cx, |p, _| p.set_bare(false));
        }
        let right = match (&self.pane, check) {
            (_, Some(KeyCheck { machine, fingerprint })) => div()
                .relative()
                .flex_1()
                .flex()
                .flex_col()
                .gap_3()
                .p(rems(1.5))
                .child(div().id("key-check").font_weight(gpui::FontWeight::SEMIBOLD).child(format!("Check {machine}'s key")))
                .child(div().text_sm().text_color(p.dim).child(format!(
                    "Before this Mac seals anything to {machine}, make sure the key the board has is the one the machine shows."
                )))
                .child(div().text_sm().child(format!("1. On {machine}, run  pointman machine fingerprint")))
                .child(div().text_sm().child("2. It should show"))
                .child(div().id("key-check-fingerprint").text_xl().font_weight(gpui::FontWeight::MEDIUM).child(fingerprint))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .gap_3()
                        .child(button("key-check-cancel", "Cancel", A_CANCEL).on_click(cx.listener(|v, _, _, cx| v.answer(false, cx))))
                        .child(button("key-check-trust", "They match: Trust", A_TRUST).on_click(cx.listener(|v, _, _, cx| v.answer(true, cx)))),
                ),
            (Some(pane), None) => div().flex_1().min_w_0().p(rems(0.75)).child(pane.clone()),
            (None, None) => div()
                .relative()
                .flex_1()
                .flex()
                .flex_col()
                .gap_3()
                .items_center()
                .justify_center()
                .text_color(if self.refused.is_some() || matches!(self.action, Some(RowAction::Blocked(_))) { p.alert } else { p.dim })
                .child(track(&self.rects, A_EMPTY))
                .child(self.notice())
                .when(matches!(self.action, Some(RowAction::OpenHere)), |d| {
                    d.child(button("open-here", "Open here", A_OPEN).text_color(p.text).on_click(cx.listener(|v, _, _, cx| v.open_here(cx))))
                })
                .when_some(problem.filter(|_| self.refused.is_none()), |d, why| d.child(div().text_xs().text_color(p.alert).child(why))),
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
            let (title, _) = self.row_words(i);
            let mut n = Node::new(Role::ListItem);
            n.set_label(match row_state(t, self.board.borrow().holds_terminal(&t.id), self.away(i), self.device.as_ref()) {
                Some(state) => format!("{title} on {}, {state}", t.machine.name),
                None => format!("{title} on {}", t.machine.name),
            });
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
            e.set_label(self.notice());
            e.set_bounds(arect(*b));
            nodes.push((NodeId(A_EMPTY), e));
            kids.push(NodeId(A_EMPTY));
        }
        for (id, label) in [(A_OPEN, "Open here"), (A_CANCEL, "Cancel"), (A_TRUST, "They match: Trust")] {
            if let Some(b) = rects.get(&id) {
                let mut n = Node::new(Role::Button);
                n.set_label(label);
                n.add_action(A11yAction::Click);
                n.set_bounds(arect(*b));
                nodes.push((NodeId(id), n));
                kids.push(NodeId(id));
            }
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
        if req.action != A11yAction::Click {
            return false;
        }
        match id {
            A_OPEN => {
                self.open_here(cx);
                return true;
            }
            A_TRUST | A_CANCEL => {
                self.answer(id == A_TRUST, cx);
                return true;
            }
            _ => {}
        }
        if !(A_ROW0..A_END).contains(&id) {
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

#[cfg(test)]
pub(crate) mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use next_board::{Board, Channel, Counts, FixtureBoard, Group, Node, Pane, Post, Project, Task, Thread};

    use super::*;

    /// The fixture's terminals on a board that signs: this Mac holds none of them, its device is in `device`, and what
    /// it's asked to open or answer is kept.
    pub(crate) struct Signing {
        pub(crate) fx: FixtureBoard,
        pub(crate) device: Option<DeviceState>,
        pub(crate) opened: RefCell<Vec<String>>,
        pub(crate) check: Option<KeyCheck>,
        pub(crate) answered: RefCell<Vec<bool>>,
        /// the workspace's nodes (the fixture's: nixos offline)
        pub(crate) nodes: Vec<Node>,
        /// the terminals this Mac holds
        pub(crate) held: RefCell<Vec<String>>,
    }

    impl Board for Signing {
        fn me(&self) -> String { self.fx.me() }
        fn counts(&self) -> Counts { self.fx.counts() }
        fn projects(&self) -> Vec<Project> { self.fx.projects() }
        fn channels(&self) -> Vec<Channel> { self.fx.channels() }
        fn groups(&self) -> Vec<Group> { self.fx.groups() }
        fn threads(&self, c: &str) -> Vec<Thread> { self.fx.threads(c) }
        fn inbox(&self) -> Vec<Thread> { self.fx.inbox() }
        fn needs_you(&self) -> Vec<Thread> { self.fx.needs_you() }
        fn tasks(&self, p: &str) -> Vec<Task> { self.fx.tasks(p) }
        fn panes(&self) -> Vec<Pane> { self.fx.panes() }
        fn posts(&self, t: &str) -> Vec<Post> { self.fx.posts(t) }
        fn reply(&mut self, t: &str, text: &str) -> Option<Post> { self.fx.reply(t, text) }
        fn read(&mut self, t: &str) { self.fx.read(t) }
        fn terminals(&self) -> Vec<Terminal> { self.fx.terminals() }
        fn nodes(&self) -> Vec<Node> { self.nodes.clone() }
        fn device_state(&self) -> Option<DeviceState> { self.device.clone() }
        fn holds_terminal(&self, id: &str) -> bool { self.held.borrow().iter().any(|h| h == id) }
        fn open_terminal(&self, like: &Terminal) -> Result<(), String> {
            match self.device {
                Some(DeviceState::In) => {
                    self.opened.borrow_mut().push(like.id.clone());
                    Ok(())
                }
                _ => Err(APPROVE.into()),
            }
        }
        fn key_check(&self) -> Option<KeyCheck> { self.check.clone() }
        fn answer_key_check(&self, trust: bool) { self.answered.borrow_mut().push(trust) }
    }

    #[gpui::test]
    fn a_row_opened_elsewhere_asks_for_this_macs_device_then_opens_one_here(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "night"));
        let signing = Rc::new(RefCell::new(Signing {
            fx: FixtureBoard::new(),
            device: Some(DeviceState::Waiting),
            opened: RefCell::new(vec![]),
            check: None,
            answered: RefCell::new(vec![]),
            nodes: FixtureBoard::new().nodes(),
            held: RefCell::new(vec![]),
        }));
        let board: SharedBoard = signing.clone();
        let v = cx.update(|cx| terminals_view(board, cx));
        v.update(cx, |v, cx| v.select(0, cx));
        v.read_with(cx, |v, _| {
            assert!(v.pane().is_none(), "not this Mac's: nothing shows");
            assert_eq!(v.notice(), APPROVE);
        });
        v.update(cx, |v, cx| v.open_here(cx));
        assert!(signing.borrow().opened.borrow().is_empty(), "nothing opens while the device waits");

        // James lets it in: the row offers Open here, and it opens one like the shell on mac-m4
        signing.borrow_mut().device = Some(DeviceState::In);
        v.update(cx, |v, cx| v.refresh(cx));
        v.read_with(cx, |v, _| assert!(v.notice().contains("Open one like it here"), "{}", v.notice()));
        v.update(cx, |v, cx| v.open_here(cx));
        assert_eq!(*signing.borrow().opened.borrow(), ["term_12"]);

        // its machine's key, to compare: the answer goes to the board
        signing.borrow_mut().check = Some(KeyCheck { machine: "mac-m4".into(), fingerprint: "9F91-BD99-0A58-A985".into() });
        v.update(cx, |v, cx| v.answer(false, cx));
        assert_eq!(*signing.borrow().answered.borrow(), [false]);

        // a device key that couldn't be made: the row says why
        signing.borrow_mut().device = Some(DeviceState::Problem("This device has no Secure Enclave, so it can't sign what it opens.".into()));
        v.update(cx, |v, cx| v.refresh(cx));
        v.read_with(cx, |v, _| assert!(v.notice().contains("no Secure Enclave")));
    }

    #[gpui::test]
    fn a_row_whose_machine_is_offline_is_away_and_opens_nothing_until_it_is_back(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "night"));
        let signing = Rc::new(RefCell::new(Signing {
            fx: FixtureBoard::new(),
            device: Some(DeviceState::In),
            opened: RefCell::new(vec![]),
            check: None,
            answered: RefCell::new(vec![]),
            nodes: FixtureBoard::new().nodes(),
            held: RefCell::new(vec![]),
        }));
        let board: SharedBoard = signing.clone();
        let v = cx.update(|cx| terminals_view(board, cx));
        // term_10 is on nixos, whose node is offline
        v.update(cx, |v, cx| v.select(2, cx));
        v.read_with(cx, |v, _| {
            assert_eq!(v.terminals()[2].id, "term_10");
            assert!(v.away(2) && !v.away(0) && !v.away(1));
            assert_eq!(v.row_words(2), ("~/pointman".to_string(), "nixos · Away".to_string()));
            assert_eq!(v.row_words(0).1, "mac-m4 · On James's MacBook Pro");
            assert_eq!(v.action, Some(RowAction::Away));
            assert!(v.pane().is_none(), "nothing opens");
            assert_eq!(v.notice(), "nixos is away: it's offline. ~/pointman opens again once nixos is back.");
        });
        v.update(cx, |v, cx| v.open_here(cx));
        assert!(signing.borrow().opened.borrow().is_empty(), "Open here does nothing while it's away");

        // nixos comes back: the row offers Open here again, and it opens
        signing.borrow_mut().nodes.iter_mut().filter(|n| n.name == "nixos").for_each(|n| n.online = true);
        v.update(cx, |v, cx| v.refresh(cx));
        v.read_with(cx, |v, _| {
            assert!(!v.away(2));
            assert_eq!(v.row_words(2).1, "nixos · Opened elsewhere");
            assert_eq!(v.action, Some(RowAction::OpenHere));
            assert!(v.notice().contains("Open one like it here"), "{}", v.notice());
        });
        v.update(cx, |v, cx| v.open_here(cx));
        assert_eq!(*signing.borrow().opened.borrow(), ["term_10"]);

        // it goes away again while picked: Away at once, on the next look at the board
        signing.borrow_mut().nodes.iter_mut().filter(|n| n.name == "nixos").for_each(|n| n.online = false);
        v.update(cx, |v, cx| v.refresh(cx));
        v.read_with(cx, |v, _| assert_eq!(v.action, Some(RowAction::Away)));
    }

    #[gpui::test]
    fn the_fixtures_rows_show_as_before(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "night"));
        let v = cx.update(|cx| terminals_view(next_board::fixture(), cx));
        v.update(cx, |v, cx| v.select(1, cx));
        v.read_with(cx, |v, _| {
            assert_eq!(v.action, None, "a board that signs nothing: every row shows");
            assert_eq!(v.notice(), "No terminals open on your machines");
        });
    }
}
