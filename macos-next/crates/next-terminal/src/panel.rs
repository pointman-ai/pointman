//! A terminal as a panel of the main window (the Mac app's TerminalPanel.swift): as many as you open, each showing one
//! of the board's terminals in its own pane (the same pane wherever that terminal is shown). With none yet it's Open a
//! terminal: the board's terminals, as the Terminals screen lists them, the first nine numbered (their number opens
//! them), typing finds one, ↑↓ (⌃P ⌃N) and ↩ pick, and Esc clears what's typed, then puts the panel back to What goes
//! here?. What it opened last is kept as the Mac app keeps it in a layout (`Spec`), so ↩ with nothing typed opens it
//! again.
//!
//! A terminal that's this Mac's opens at once; one opened on another device opens here once this Mac's device is in
//! (`next_board::row_action`), after the machine-key check if it's new to this Mac. Next doesn't start new shells: the
//! Mac app's per-machine "Shell on …" rows wait for that.
//!
//! When the program ends, the panel does what your `app.panes.terminal.on_exit` says: Close (`PanelEvent::Close`; the
//! window decides, as its last panel stays), or back to Open a terminal with no line to open it again. Done in the
//! pane's own bar puts it back to Open a terminal, with that line.
//!
//! Its accessibility nodes are 142000–142999; the pane it shows is a screen of its own (140000s).

use gpui::{
    App, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement, KeyDownEvent, Render, Subscription, Window,
    WindowId, div, prelude::*, rems,
};
use next_board::{
    APPROVE, KeyCheck, OnExit, RowAction, SharedBoard, Terminal, machine_away, pb, row_action, row_state,
};
use next_theme::tokens::{Fill, Parts, Radius, Space, TypeStyle, Typed, alpha, pt};
use next_theme::{icon, palette};
use next_ui::a11y::{self, Fragment, Screen};
use next_ui::accesskit::{Action as A11yAction, ActionRequest, Node, NodeId, Role};
use next_ui::{Rects, arect, forget, track};
use serde_json::{Map, Value, json};

use crate::view::row_title;
use crate::{Phase, TerminalPane, pane};

pub const A_TP: u64 = 142_000;
pub const A_TP_FIELD: u64 = 142_001;
pub const A_TP_NOTICE: u64 = 142_002;
pub const A_TP_OPEN: u64 = 142_003;
pub const A_TP_TRUST: u64 = 142_004;
pub const A_TP_CANCEL: u64 = 142_005;
/// Open a terminal's rows, by their place (the "again" row is the last)
pub const A_TP_ROW0: u64 = 142_100;
pub const A_TP_END: u64 = 143_000;

/// KeyPicker.swift's fills: its field and rows (the text colour at 0.05), and the row Return picks (the accent at 0.22,
/// its edge at 0.6). // vel63-token
const FIELD: f32 = 0.05;
const PICKED: f32 = 0.22;
const PICKED_EDGE: f32 = 0.6;

/// What a terminal panel opened, as the Mac app keeps it in a layout (PanelLayoutBridge.terminalSpec, the panel's
/// `pane`): `{"kind": "terminal", "terminal": {"kind": "shell" | "session", "machine", "agent": {"name", "id"},
/// "folder"}}`, and whatever else it had, kept as it came.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Spec(pub Map<String, Value>);

impl Spec {
    /// A terminal's spec; `keeping` the one it had, when it's the same terminal (its other fields stay, as Swift's).
    pub fn of(t: &Terminal, keeping: Option<&Spec>) -> Spec {
        let session = t.kind == pb::terminal::Kind::KIND_SESSION;
        let machine = if t.machine.id.is_empty() { t.machine.name.clone() } else { t.machine.id.clone() };
        let mut target = Map::new();
        target.insert("kind".into(), json!(if session { "session" } else { "shell" }));
        target.insert("machine".into(), json!(machine));
        if let Some(a) = t.agent.as_option() {
            let mut agent = Map::new();
            agent.insert("name".into(), json!(a.name));
            if !a.id.is_empty() {
                agent.insert("id".into(), json!(a.id));
            }
            target.insert("agent".into(), Value::Object(agent));
        }
        if let Some(f) = &t.folder {
            target.insert("folder".into(), json!(f));
        }
        if let Some(c) = &t.command {
            target.insert("command".into(), json!(c));
        }
        let mut raw = keeping.filter(|k| k.matches(t)).map(|k| k.0.clone()).unwrap_or_default();
        raw.insert("kind".into(), json!("terminal"));
        raw.insert("terminal".into(), Value::Object(target));
        Spec(raw)
    }

    /// what it opens: its `terminal`, else (a layout from before) its own fields
    fn target(&self) -> &Map<String, Value> {
        self.0.get("terminal").and_then(Value::as_object).unwrap_or(&self.0)
    }

    fn word(&self, k: &str) -> Option<&str> {
        self.target().get(k).and_then(Value::as_str).filter(|s| !s.is_empty())
    }

    /// an agent's session: its handle
    fn agent(&self) -> Option<&str> {
        let a = self.target().get("agent")?;
        a.as_object().and_then(|a| a.get("name")).and_then(Value::as_str).or_else(|| a.as_str())
    }

    fn session(&self) -> bool {
        self.word("kind") == Some("session") || (self.word("kind").is_none() && self.agent().is_some())
    }

    /// Whether it's this terminal: its machine (by id or name), its kind, and its agent or folder.
    pub fn matches(&self, t: &Terminal) -> bool {
        let Some(m) = self.word("machine") else { return false };
        if m != t.machine.id && m != t.machine.name {
            return false;
        }
        let session = t.kind == pb::terminal::Kind::KIND_SESSION;
        if self.session() != session {
            return false;
        }
        if session {
            self.agent() == t.agent.as_option().map(|a| a.name.as_str())
        } else {
            self.word("folder") == t.folder.as_deref()
        }
    }

    /// What it's called: the agent's session or the shell's folder, and its machine.
    pub fn title(&self) -> String {
        let what = match self.agent().filter(|_| self.session()) {
            Some(a) => format!("@{a}'s session"),
            None => self.word("folder").unwrap_or("Shell").to_string(),
        };
        match self.word("machine") {
            Some(m) => format!("{what} on {m}"),
            None => what,
        }
    }
}

/// What a terminal panel tells the window.
#[derive(Clone, Debug, PartialEq)]
pub enum PanelEvent {
    /// it shows this terminal now: anywhere else showing it lets it go
    Took(String),
    /// its program ended and `on_exit` says close: the panel closes (the window's last goes back to What goes here?)
    Close,
    /// Esc with nothing typed: back to What goes here?
    Back,
}

/// A row of Open a terminal.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    /// the board's terminal it opens (its place in the board's list), or None: Open … again
    pub terminal: Option<usize>,
    pub title: String,
    pub detail: String,
    /// why it can't open now
    pub unavailable: Option<String>,
}

pub struct TerminalPanelView {
    board: SharedBoard,
    focus: FocusHandle,
    rects: Rects,
    window: Option<WindowId>,
    terminals: Vec<Terminal>,
    /// the terminal it shows
    pane: Option<Entity<TerminalPane>>,
    watch: Option<Subscription>,
    /// what it opened last: Open … again, and what a layout keeps
    again: Option<Spec>,
    query: String,
    at: usize,
    /// the terminal picked that isn't shown yet (its id) and why: Open here asked (until it's this Mac's), or what the
    /// board says can't be done
    waiting: Option<(String, RowAction)>,
    refused: Option<String>,
    /// a row the accessibility tree picked, opened on the next frame (which has the window)
    pending: bool,
}

impl EventEmitter<PanelEvent> for TerminalPanelView {}

/// A new terminal panel, at Open a terminal (`again`: what a layout says it had).
pub fn terminal_panel(board: SharedBoard, again: Option<Spec>, cx: &mut App) -> Entity<TerminalPanelView> {
    cx.new(|cx| TerminalPanelView::new(board, again, cx))
}

impl TerminalPanelView {
    pub fn new(board: SharedBoard, again: Option<Spec>, cx: &mut Context<Self>) -> Self {
        let terminals = board.borrow().terminals();
        let mut v = TerminalPanelView {
            board,
            focus: cx.focus_handle(),
            rects: Rects::default(),
            window: None,
            terminals,
            pane: None,
            watch: None,
            again,
            query: String::new(),
            at: 0,
            waiting: None,
            refused: None,
            pending: false,
        };
        v.at = v.preferred();
        v
    }

    #[cfg(test)]
    fn title_now(&self) -> String {
        if self.pane.is_some() { "Terminal: …".into() } else { "Terminal".into() }
    }

    /// the terminal it shows
    pub fn pane(&self) -> Option<&Entity<TerminalPane>> {
        self.pane.as_ref()
    }

    /// the id of the terminal it shows
    pub fn shows(&self, cx: &App) -> Option<String> {
        self.pane.as_ref().map(|p| p.read(cx).id().to_string())
    }

    /// what it opened last, as a layout keeps it
    pub fn spec(&self) -> Option<&Spec> {
        self.again.as_ref()
    }

    pub fn query(&self) -> &str {
        &self.query
    }

    pub fn at(&self) -> usize {
        self.at
    }

    /// The panel's title: the terminal's (its program's title, else its folder or agent's session, and machine), else
    /// Open a terminal's.
    pub fn title(&self, cx: &App) -> String {
        match &self.pane {
            Some(p) => {
                let p = p.read(cx);
                format!("{} on {}", p.title(), p.machine())
            }
            None => "Terminal".into(),
        }
    }

    /// The board's terminals, then this panel's last one again: each with its number's place, and why it can't open.
    pub fn rows(&self) -> Vec<Row> {
        let q = self.query.to_lowercase();
        let device = self.board.borrow().device_state();
        let nodes = self.board.borrow().nodes();
        let mut out: Vec<Row> = vec![];
        for (i, t) in self.terminals.iter().enumerate() {
            let (title, machine) = row_title(t);
            if !q.is_empty() && !title.to_lowercase().contains(&q) && !machine.to_lowercase().contains(&q) {
                continue;
            }
            let here = self.board.borrow().holds_terminal(&t.id);
            let away = machine_away(&t.machine, &nodes);
            let detail = match row_state(t, here, away, device.as_ref()) {
                Some(state) => format!("{machine} · {state}"),
                None => machine,
            };
            let unavailable = match row_action(here, away, device.as_ref()) {
                RowAction::Approve => Some(APPROVE.to_string()),
                RowAction::Blocked(why) => Some(why),
                RowAction::Away => Some(format!("{} is offline", t.machine.name)),
                RowAction::Show | RowAction::OpenHere => None,
            };
            out.push(Row { terminal: Some(i), title, detail, unavailable });
        }
        if let Some(again) = self.again.as_ref().filter(|_| q.is_empty()) {
            let open = self.terminals.iter().find(|t| again.matches(t));
            // its machine by name, while the board has it
            let name = open.map(|t| {
                let (what, machine) = row_title(t);
                format!("{what} on {machine}")
            });
            out.push(Row {
                terminal: None,
                title: format!("Open {} again", name.unwrap_or_else(|| again.title())),
                detail: String::new(),
                unavailable: open.is_none().then(|| "not open on its machine now".to_string()),
            });
        }
        out
    }

    /// the row picked first: Open … again while it has one (Swift's `preferred`)
    fn preferred(&self) -> usize {
        let rows = self.rows();
        rows.iter().position(|r| r.terminal.is_none()).unwrap_or(0)
    }

    /// Opens a row's terminal: shown here at once when its bytes are this Mac's, else Open here (once this Mac's device
    /// is in), else why not.
    pub fn pick(&mut self, row: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(r) = self.rows().get(row).cloned() else { return };
        self.at = row;
        let ix = match r.terminal {
            Some(ix) => Some(ix),
            None => self.again.as_ref().and_then(|a| self.terminals.iter().position(|t| a.matches(t))),
        };
        let Some(t) = ix.and_then(|ix| self.terminals.get(ix)).cloned() else {
            self.refused = r.unavailable;
            cx.notify();
            return;
        };
        self.refused = None;
        let here = self.board.borrow().holds_terminal(&t.id);
        let away = machine_away(&t.machine, &self.board.borrow().nodes());
        let device = self.board.borrow().device_state();
        match row_action(here, away, device.as_ref()) {
            RowAction::Show => self.show(&t, window, cx),
            RowAction::OpenHere => {
                match self.board.borrow().open_terminal(&t) {
                    Ok(()) => self.waiting = Some((t.id.clone(), RowAction::OpenHere)),
                    Err(why) => self.refused = Some(why),
                }
                cx.notify();
            }
            other => {
                self.waiting = Some((t.id.clone(), other));
                cx.notify();
            }
        }
    }

    /// The panel shows a terminal, with the keys.
    fn show(&mut self, t: &Terminal, window: &mut Window, cx: &mut Context<Self>) {
        let wid = *self.window.get_or_insert_with(|| window.window_handle().window_id());
        let p = pane(&self.board, t, wid, cx);
        self.again = Some(Spec::of(t, self.again.as_ref()));
        self.watch = Some(cx.observe_in(&p, window, |v, _, window, cx| v.check(window, cx)));
        self.pane = Some(p.clone());
        self.waiting = None;
        self.refused = None;
        self.query.clear();
        crate::remember_window(window);
        window.focus(&p.focus_handle(cx));
        cx.emit(PanelEvent::Took(t.id.clone()));
        cx.notify();
    }

    /// A terminal opened for this panel by something else (an agent's shell, which the app opens itself; dd-panes): it
    /// shows here once it's this Mac's, as a picked row's open does. Nothing while it shows already, or shows another.
    pub fn wait_for(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.pane.is_some() || self.waiting.as_ref().is_some_and(|(w, _)| w == id) {
            return;
        }
        self.waiting = Some((id.to_string(), RowAction::OpenHere));
        cx.notify();
    }

    /// Another place shows its terminal now (another panel, beside the thread): this one goes back to Open a terminal,
    /// with the line to open it again.
    pub fn let_go(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.pane.as_ref().is_some_and(|p| p.read(cx).id() == id) {
            self.back_to_opener(true, cx);
        }
    }

    /// Back to Open a terminal; `again`: keeping the line to open the last one again.
    fn back_to_opener(&mut self, again: bool, cx: &mut Context<Self>) {
        self.pane = None;
        self.watch = None;
        if !again {
            self.again = None;
        }
        self.waiting = None;
        self.refused = None;
        self.query.clear();
        self.at = self.preferred();
        cx.notify();
    }

    /// Its terminal ended (the program, or Done in its bar): what `on_exit` says, or Done's back to Open a terminal.
    fn check(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.pane.clone() else { return };
        let phase = p.read(cx).phase().clone();
        let had_keys = p.focus_handle(cx).is_focused(window);
        match phase {
            Phase::Done => self.back_to_opener(true, cx),
            Phase::Closed(_) => {
                p.update(cx, |p, cx| p.dismiss(cx));
                let on_exit = self.board.borrow().terminal_config().on_exit;
                match on_exit {
                    OnExit::Retry => self.back_to_opener(false, cx),
                    OnExit::Close => {
                        self.back_to_opener(true, cx);
                        cx.emit(PanelEvent::Close);
                    }
                }
            }
            Phase::Live | Phase::Unavailable => return,
        }
        if had_keys {
            window.focus(&self.focus);
        }
    }

    /// The person's answer to the machine-key check.
    pub fn answer(&mut self, trust: bool, cx: &mut Context<Self>) {
        self.board.borrow().answer_key_check(trust);
        cx.notify();
    }

    /// What Open a terminal says under its rows: why the last pick didn't open, or what it waits for.
    pub fn notice(&self) -> Option<String> {
        if let Some(why) = &self.refused {
            return Some(why.clone());
        }
        let (id, action) = self.waiting.as_ref()?;
        let t = self.terminals.iter().find(|t| &t.id == id)?;
        let (title, machine) = row_title(t);
        Some(match action {
            RowAction::OpenHere => format!("Opening {title} on {machine} here…"),
            RowAction::Approve => APPROVE.into(),
            RowAction::Away => format!("{machine} is away: it's offline. {title} opens again once {machine} is back."),
            RowAction::Blocked(why) => why.clone(),
            RowAction::Show => return None,
        })
    }

    /// The board as it is now: its terminals (keeping the row picked), and a terminal opened here showing once it's this
    /// Mac's.
    fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = self.board.borrow().terminals();
        if now != self.terminals {
            self.terminals = now;
            self.at = self.at.min(self.rows().len().saturating_sub(1));
        }
        if let Some((id, RowAction::OpenHere)) = self.waiting.clone()
            && self.board.borrow().holds_terminal(&id)
            && let Some(t) = self.terminals.iter().find(|t| t.id == id).cloned()
        {
            self.show(&t, window, cx);
        }
    }

    /// A key while Open a terminal has the keys. False: not its own.
    pub fn key(&mut self, k: &gpui::Keystroke, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.pane.is_some() || k.modifiers.platform || k.modifiers.alt || k.modifiers.function {
            return false;
        }
        let ctrl = k.modifiers.control;
        let n = self.rows().len().max(1);
        match k.key.as_str() {
            "down" if !ctrl => self.at = (self.at + 1) % n,
            "n" if ctrl => self.at = (self.at + 1) % n,
            "up" if !ctrl => self.at = (self.at + n - 1) % n,
            "p" if ctrl => self.at = (self.at + n - 1) % n,
            _ if ctrl => return false,
            "enter" => {
                let at = self.at;
                self.pick(at, window, cx);
                return true;
            }
            "escape" if self.query.is_empty() => {
                cx.emit(PanelEvent::Back);
                return true;
            }
            "escape" => {
                self.query.clear();
                self.at = self.preferred();
            }
            "backspace" => {
                self.query.pop();
                self.at = 0;
            }
            _ => {
                let typed = k.key_char.clone().unwrap_or_default();
                // a row's number opens it (the board's first nine), while nothing's typed
                if let Some(d) = typed.parse::<usize>().ok().filter(|d| (1..=9).contains(d) && self.query.is_empty()) {
                    if let Some(row) = self.rows().iter().position(|r| r.terminal == Some(d - 1)) {
                        self.pick(row, window, cx);
                    }
                    return true;
                }
                if typed.is_empty() || typed.chars().any(char::is_control) {
                    return false;
                }
                self.query.push_str(&typed);
                self.at = 0;
            }
        }
        cx.notify();
        true
    }

    fn on_key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.key(&e.keystroke, window, cx) {
            cx.stop_propagation();
        }
    }
}

impl Focusable for TerminalPanelView {
    /// the terminal's, while it shows one; else Open a terminal's
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match &self.pane {
            Some(p) => p.focus_handle(cx),
            None => self.focus.clone(),
        }
    }
}

impl Render for TerminalPanelView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.window.is_none() {
            self.window = Some(window.window_handle().window_id());
            crate::remember_window(window);
        }
        self.refresh(window, cx);
        if std::mem::take(&mut self.pending) {
            let at = self.at;
            self.pick(at, window, cx);
        }
        forget(&self.rects, A_TP..A_TP_END);
        a11y::request(window, cx);
        let p = palette(cx).clone();
        if let Some(pane) = self.pane.clone() {
            // the panel is the terminal: its strip is the pane's bar
            pane.update(cx, |p, _| p.set_bare(true));
            return div().relative().size_full().flex().child(track(&self.rects, A_TP)).child(pane).into_any_element();
        }
        let check = self.board.borrow().key_check().filter(|_| matches!(self.waiting, Some((_, RowAction::OpenHere))));
        // KeyPicker's look (TerminalPanel.swift's opener): 30 pt rows, each with its number's badge and the terminal's
        // mark, the row Return picks in the accent (22%, its edge at 60%), the rest faint, one that can't open at half
        let mut list = div().flex().flex_col().gap(pt(Space::XS)).w_full();
        for (pos, r) in self.rows().into_iter().enumerate() {
            let on = pos == self.at;
            let number = r.terminal.filter(|i| *i < 9).map(|i| format!("{}", i + 1));
            let line = match (&r.unavailable, r.detail.is_empty()) {
                (Some(why), true) => Some(why.clone()),
                (Some(why), false) => Some(format!("{} · {why}", r.detail)),
                (None, true) => None,
                (None, false) => Some(r.detail.clone()),
            };
            let badge = number.map(|n| {
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(pt(18.))
                    .rounded(pt(4.))
                    .bg(alpha(p.text, Fill::HOVER_TARGET))
                    .typed(TypeStyle::Caption, &p)
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(p.dim)
                    .child(n)
            });
            let mark = if r.terminal.is_some() { "apple.terminal" } else { "arrow.clockwise" };
            let row = div()
                .id(("terminal-panel-row", pos))
                .relative()
                .flex()
                .items_center()
                .gap(pt(Space::S))
                .px(pt(Space::S))
                .min_h(pt(Parts::PANEL_STRIP))
                .rounded(pt(Radius::CHIP))
                .border_1()
                .border_color(alpha(p.accent, if on { PICKED_EDGE } else { 0. }))
                .bg(if on { alpha(p.accent, PICKED) } else { alpha(p.text, FIELD) })
                .cursor_pointer()
                .when(r.unavailable.is_some(), |d| d.opacity(0.5))
                .child(track(&self.rects, A_TP_ROW0 + pos as u64))
                .children(badge)
                .child(div().flex().flex_none().justify_center().w(pt(18.)).child(icon(mark).color(p.text)))
                // the title, a gap, then its machine (KeyPicker.swift's row): the machine gives way first, all of it, and
                // the title keeps its width; only a title wider than the row on its own is cut, at the row's end
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .flex()
                        .items_center()
                        .child(div().flex_none().whitespace_nowrap().text_color(p.text).child(r.title.clone()))
                        .child(div().flex_1().min_w(pt(Space::S)))
                        .children(line.map(|l| {
                            div()
                                .flex_initial()
                                .min_w_0()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .typed(TypeStyle::Caption, &p)
                                .text_color(p.faint)
                                .child(l)
                        })),
                )
                .on_click(cx.listener(move |v, _, window, cx| {
                    window.focus(&v.focus);
                    v.pick(pos, window, cx);
                }));
            list = list.child(row);
        }
        let empty = self.terminals.is_empty();
        let field = div()
            .relative()
            .flex()
            .items_center()
            .gap(pt(Space::S))
            .w_full()
            .px(pt(Space::S))
            .h(pt(Parts::PANEL_STRIP))
            .rounded(pt(Radius::CHIP))
            .bg(alpha(p.text, FIELD))
            .text_color(if self.query.is_empty() { p.dim } else { p.text })
            .child(track(&self.rects, A_TP_FIELD))
            .child(icon("magnifyingglass").color(p.faint))
            .child(if self.query.is_empty() { "Find a terminal".to_string() } else { self.query.clone() });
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
        let body = match check {
            Some(KeyCheck { machine, fingerprint }) => div()
                .flex()
                .flex_col()
                .gap_2()
                .w(rems(22.))
                .child(div().font_weight(gpui::FontWeight::SEMIBOLD).child(format!("Check {machine}'s key")))
                .child(div().text_sm().text_color(p.dim).child(format!(
                    "Before this Mac seals anything to {machine}, make sure the key the board has is the one the machine shows."
                )))
                .child(div().text_sm().child(format!("On {machine}, run  pointman machine fingerprint  — it should show")))
                .child(div().text_lg().font_weight(gpui::FontWeight::MEDIUM).child(fingerprint))
                .child(
                    div()
                        .flex()
                        .gap_3()
                        .child(button("terminal-panel-cancel", "Cancel", A_TP_CANCEL).on_click(cx.listener(|v, _, _, cx| v.answer(false, cx))))
                        .child(button("terminal-panel-trust", "They match: Trust", A_TP_TRUST).on_click(cx.listener(|v, _, _, cx| v.answer(true, cx)))),
                )
                .into_any_element(),
            None => div()
                .flex()
                .flex_col()
                .items_center()
                .gap(pt(Space::XS))
                .w_full()
                .max_w(pt(320.))
                .child(field)
                .child(if empty {
                    div().py(pt(Space::S)).typed(TypeStyle::Callout, &p).text_color(p.dim).child("No terminals open on your machines").into_any_element()
                } else {
                    list.into_any_element()
                })
                .when_some(self.notice(), |d, why| {
                    let alert = self.refused.is_some() || matches!(self.waiting, Some((_, RowAction::Blocked(_))));
                    d.child(
                        div()
                            .relative()
                            .w_full()
                            .pt(pt(Space::XS))
                            .typed(TypeStyle::Caption, &p)
                            .text_color(if alert { p.alert } else { p.dim })
                            .child(track(&self.rects, A_TP_NOTICE))
                            .child(why),
                    )
                })
                .into_any_element(),
        };
        div()
            .id("terminal-panel")
            .relative()
            .key_context("TerminalPanel")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            // in the middle while it fits, from the top and scrolling in a panel too short for it
            .overflow_y_scroll()
            .p(pt(Space::XL))
            .child(track(&self.rects, A_TP))
            .child(
                div()
                    .my_auto()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(pt(Space::M))
                    .w_full()
                    .child(div().typed(TypeStyle::Headline, &p).child("Open a terminal"))
                    .child(body)
                    .child(
                        div()
                            .w_full()
                            .max_w(pt(320.))
                            .typed(TypeStyle::Caption, &p)
                            .text_color(p.faint)
                            .text_center()
                            .child("Your machines' terminals, as the Terminals screen lists them. A new shell isn't in Pointman Next yet."),
                    ),
            )
            .into_any_element()
    }
}

impl Screen for TerminalPanelView {
    fn rects(&self) -> Rects {
        self.rects.clone()
    }

    fn fragment(&self, _cx: &App) -> Fragment {
        let rects = self.rects.borrow();
        let mut nodes = vec![];
        let mut kids = vec![];
        if self.pane.is_none() {
            if let Some(b) = rects.get(&A_TP_FIELD) {
                let mut s = Node::new(Role::SearchInput);
                s.set_label("Find a terminal");
                s.set_value(self.query.clone());
                s.set_bounds(arect(*b));
                nodes.push((NodeId(A_TP_FIELD), s));
                kids.push(NodeId(A_TP_FIELD));
            }
            for (pos, r) in self.rows().into_iter().enumerate() {
                let id = A_TP_ROW0 + pos as u64;
                let Some(b) = rects.get(&id) else { continue };
                let mut n = Node::new(Role::ListItem);
                let number = r.terminal.filter(|i| *i < 9).map(|i| format!("{} ", i + 1)).unwrap_or_default();
                let mut label = format!("{number}{}", r.title);
                if !r.detail.is_empty() {
                    label.push_str(&format!(", {}", r.detail));
                }
                if let Some(why) = &r.unavailable {
                    label.push_str(&format!(": {why}"));
                }
                n.set_label(label);
                n.set_selected(pos == self.at);
                n.add_action(A11yAction::Click);
                n.set_bounds(arect(*b));
                nodes.push((NodeId(id), n));
                kids.push(NodeId(id));
            }
            if let (Some(b), Some(why)) = (rects.get(&A_TP_NOTICE), self.notice()) {
                let mut n = Node::new(Role::Label);
                n.set_label(why);
                n.set_bounds(arect(*b));
                nodes.push((NodeId(A_TP_NOTICE), n));
                kids.push(NodeId(A_TP_NOTICE));
            }
            for (id, label) in [(A_TP_CANCEL, "Cancel"), (A_TP_TRUST, "They match: Trust")] {
                if let Some(b) = rects.get(&id) {
                    let mut n = Node::new(Role::Button);
                    n.set_label(label);
                    n.add_action(A11yAction::Click);
                    n.set_bounds(arect(*b));
                    nodes.push((NodeId(id), n));
                    kids.push(NodeId(id));
                }
            }
        }
        let mut root = Node::new(Role::Group);
        root.set_label(if self.pane.is_some() { "Terminal panel" } else { "Open a terminal" });
        root.set_children(kids);
        if let Some(b) = rects.get(&A_TP) {
            root.set_bounds(arect(*b));
        }
        nodes.push((NodeId(A_TP), root));
        Fragment { root: NodeId(A_TP), nodes, focus: None }
    }

    /// the row picked while Open a terminal has the keys
    fn focus(&self, window: &Window, _cx: &App) -> Option<NodeId> {
        (self.pane.is_none() && self.focus.is_focused(window)).then(|| NodeId(A_TP_ROW0 + self.at as u64))
    }

    fn act(&mut self, req: &ActionRequest, cx: &mut Context<Self>) -> bool {
        if req.action != A11yAction::Click || self.pane.is_some() {
            return false;
        }
        match req.target_node.0 {
            A_TP_TRUST | A_TP_CANCEL => {
                self.answer(req.target_node.0 == A_TP_TRUST, cx);
                true
            }
            id if (A_TP_ROW0..A_TP_END).contains(&id) => {
                // picked by the accessibility tree: it's opened on the next frame, which has the window
                let row = (id - A_TP_ROW0) as usize;
                if row >= self.rows().len() {
                    return false;
                }
                self.at = row;
                self.pending = true;
                cx.notify();
                true
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use gpui::{TestAppContext, VisualTestContext};
    use next_board::{Board, DeviceState, FixtureBoard};

    use super::*;
    use crate::view::tests::Signing;

    fn pane_for(board: &SharedBoard, id: &str, window: &mut Window, cx: &mut App) -> Entity<TerminalPane> {
        let t = board.borrow().terminals().into_iter().find(|t| t.id == id).unwrap();
        pane(board, &t, window.window_handle().window_id(), cx)
    }

    fn open(cx: &mut TestAppContext, board: SharedBoard, again: Option<Spec>) -> (Entity<TerminalPanelView>, &mut VisualTestContext, Rc<RefCell<Vec<PanelEvent>>>) {
        cx.update(|cx| next_theme::install(cx, "night"));
        let (v, cx) = cx.add_window_view(|_, cx| TerminalPanelView::new(board, again, cx));
        let heard = Rc::new(RefCell::new(vec![]));
        let h = heard.clone();
        cx.update(|_, app| app.subscribe(&v, move |_, e: &PanelEvent, _| h.borrow_mut().push(e.clone())).detach());
        v.update_in(cx, |v, window, _| window.focus(&v.focus));
        cx.run_until_parked();
        (v, cx, heard)
    }

    fn titles(v: &Entity<TerminalPanelView>, cx: &mut VisualTestContext) -> Vec<String> {
        v.read_with(cx, |v, _| v.rows().into_iter().map(|r| r.title).collect())
    }

    #[gpui::test]
    fn open_a_terminal_lists_the_boards_terminals_and_a_number_opens_one_with_the_keys(cx: &mut TestAppContext) {
        let (v, cx, heard) = open(cx, next_board::fixture(), None);
        assert_eq!(titles(&v, cx), ["~/vel29", "@velocity's session", "~/pointman"]);
        v.read_with(cx, |v, _| {
            let rows = v.rows();
            assert_eq!(rows[2].unavailable.as_deref(), Some("nixos is offline"), "nixos's node is offline: Away");
            assert_eq!((rows[1].detail.as_str(), v.title_now()), ("jamess-macbook-air", "Terminal".to_string()));
        });
        // 2 opens velocity's session, which takes the keys
        cx.simulate_keystrokes("2");
        let pane = v.read_with(cx, |v, _| v.pane().cloned()).expect("the session shows");
        v.read_with(cx, |v, cx| {
            assert_eq!(v.shows(cx).as_deref(), Some("term_11"));
            assert_eq!(v.title(cx), "@velocity's session on jamess-macbook-air");
            let spec = v.spec().expect("kept as a layout keeps it");
            assert_eq!(spec.0["terminal"], json!({"kind": "session", "machine": "machine_2", "agent": {"name": "velocity", "id": "mem_20805"}}));
        });
        assert!(cx.update(|window, cx| pane.focus_handle(cx).is_focused(window)), "the terminal has the keys");
        assert_eq!(*heard.borrow(), [PanelEvent::Took("term_11".into())]);
        // the same pane wherever the terminal is shown
        let again = cx.update(|window, cx| pane_for(&next_board::fixture(), "term_11", window, cx));
        assert_eq!(again, pane);

        // Done in its bar: back to Open a terminal, its line to open it again picked, and ↩ opens it
        pane.update_in(cx, |p, window, cx| p.run("terminal.done", window, cx));
        cx.run_until_parked();
        v.read_with(cx, |v, _| assert!(v.pane().is_none()));
        assert_eq!(titles(&v, cx).last().map(String::as_str), Some("Open @velocity's session on jamess-macbook-air again"));
        v.read_with(cx, |v, _| assert_eq!(v.at(), 3, "↩ opens it again"));
        assert!(cx.update(|window, cx| v.read(cx).focus.is_focused(window)), "the keys came back to the panel");
        cx.simulate_keystrokes("enter");
        v.read_with(cx, |v, cx| assert_eq!(v.shows(cx).as_deref(), Some("term_11")));
    }

    // dd-panes
    /// A terminal opened for the panel elsewhere (an agent's shell): the panel shows it once the board has it, with no
    /// row picked; told again, or of another while it shows one, nothing changes.
    #[gpui::test]
    fn a_terminal_it_waits_for_shows_once_the_board_has_it(cx: &mut TestAppContext) {
        let (v, cx, _) = open(cx, next_board::fixture(), None);
        v.update(cx, |v, cx| v.wait_for("term_11", cx));
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear());
        cx.run_until_parked();
        v.read_with(cx, |v, cx| assert_eq!(v.shows(cx).as_deref(), Some("term_11")));
        v.update(cx, |v, cx| v.wait_for("term_10", cx));
        cx.update(|window, cx| window.draw(cx).clear());
        cx.run_until_parked();
        v.read_with(cx, |v, cx| assert_eq!(v.shows(cx).as_deref(), Some("term_11"), "it keeps what it shows"));
    }

    #[gpui::test]
    fn typing_finds_a_terminal_and_esc_clears_then_goes_back_to_what_goes_here(cx: &mut TestAppContext) {
        let (v, cx, heard) = open(cx, next_board::fixture(), None);
        cx.simulate_keystrokes("n i x");
        v.read_with(cx, |v, _| assert_eq!(v.query(), "nix"));
        assert_eq!(titles(&v, cx), ["~/pointman"]);
        cx.simulate_keystrokes("enter");
        v.read_with(cx, |v, _| {
            assert!(v.pane().is_none(), "nixos is away: nothing opens");
            assert_eq!(v.notice().as_deref(), Some("nixos is away: it's offline. ~/pointman opens again once nixos is back."));
        });
        cx.simulate_keystrokes("escape");
        v.read_with(cx, |v, _| assert_eq!(v.query(), ""));
        assert_eq!(titles(&v, cx).len(), 3);
        cx.simulate_keystrokes("down down up");
        v.read_with(cx, |v, _| assert_eq!(v.at(), 1));
        assert!(heard.borrow().is_empty());
        cx.simulate_keystrokes("escape");
        assert_eq!(*heard.borrow(), [PanelEvent::Back]);
    }

    #[gpui::test]
    fn when_its_program_ends_the_panel_does_what_on_exit_says(cx: &mut TestAppContext) {
        // close (app.toml's default): the window closes the panel; the panel keeps its line to open it again
        let (v, cx, heard) = open(cx, next_board::fixture(), None);
        cx.simulate_keystrokes("1");
        let pane = v.read_with(cx, |v, _| v.pane().cloned()).unwrap();
        pane.update(cx, |p, cx| p.ended(0, cx));
        cx.run_until_parked();
        assert_eq!(*heard.borrow(), [PanelEvent::Took("term_12".into()), PanelEvent::Close]);
        v.read_with(cx, |v, _| assert!(v.pane().is_none() && v.spec().is_some()));
        pane.read_with(cx, |p, _| assert_eq!(*p.phase(), Phase::Done, "it starts again when it's next asked for"));
    }

    #[gpui::test]
    fn with_on_exit_retry_it_goes_back_to_open_a_terminal_with_no_line_to_open_it_again(cx: &mut TestAppContext) {
        let board = next_board::fixture_with(|f| f.terminal_config.on_exit = OnExit::Retry);
        let (v, cx, heard) = open(cx, board, None);
        cx.simulate_keystrokes("2");
        let pane = v.read_with(cx, |v, _| v.pane().cloned()).unwrap();
        pane.update(cx, |p, cx| p.ended(1, cx));
        cx.run_until_parked();
        assert_eq!(*heard.borrow(), [PanelEvent::Took("term_11".into())], "the panel stays");
        v.read_with(cx, |v, _| assert!(v.pane().is_none() && v.spec().is_none()));
        assert_eq!(titles(&v, cx), ["~/vel29", "@velocity's session", "~/pointman"], "no Open … again");
    }

    #[gpui::test]
    fn one_opened_on_another_device_waits_for_this_macs_device_then_opens_here_after_the_key_check(cx: &mut TestAppContext) {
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
        let (v, cx, _) = open(cx, board, None);
        v.read_with(cx, |v, _| assert_eq!(v.rows()[0].unavailable.as_deref(), Some(APPROVE)));
        cx.simulate_keystrokes("1");
        v.read_with(cx, |v, _| {
            assert!(v.pane().is_none());
            assert_eq!(v.notice().as_deref(), Some(APPROVE));
        });
        assert!(signing.borrow().opened.borrow().is_empty(), "nothing opens while the device waits");

        // James lets it in: 1 opens one like the shell on mac-m4, here
        signing.borrow_mut().device = Some(DeviceState::In);
        cx.simulate_keystrokes("1");
        assert_eq!(*signing.borrow().opened.borrow(), ["term_12"]);
        v.read_with(cx, |v, _| assert_eq!(v.notice().as_deref(), Some("Opening ~/vel29 on mac-m4 here…")));
        // the machine's key, to compare first: the answer goes to the board
        signing.borrow_mut().check = Some(KeyCheck { machine: "mac-m4".into(), fingerprint: "9F91-BD99-0A58-A985".into() });
        cx.run_until_parked();
        v.update(cx, |_, cx| cx.notify());
        cx.run_until_parked();
        assert!(v.read_with(cx, |v, _| v.rects.borrow().contains_key(&A_TP_TRUST)), "the key check is shown");
        v.update(cx, |v, cx| v.answer(true, cx));
        assert_eq!(*signing.borrow().answered.borrow(), [true]);
        // it's this Mac's now: the panel shows it
        signing.borrow_mut().check = None;
        signing.borrow().held.borrow_mut().push("term_12".into());
        v.update(cx, |_, cx| cx.notify());
        cx.run_until_parked();
        v.read_with(cx, |v, cx| assert_eq!(v.shows(cx).as_deref(), Some("term_12")));
    }

    #[gpui::test]
    fn a_layouts_terminal_offers_to_open_it_again_and_another_place_taking_it_lets_it_go(cx: &mut TestAppContext) {
        // as the Mac app keeps velocity's session in a layout
        let kept = Spec(
            json!({"kind": "terminal", "terminal": {"kind": "session", "machine": "machine_2", "agent": {"name": "velocity", "id": "mem_20805"}}, "ref": "p1"})
                .as_object()
                .cloned()
                .unwrap(),
        );
        let (v, cx, _) = open(cx, next_board::fixture(), Some(kept.clone()));
        assert_eq!(titles(&v, cx).last().map(String::as_str), Some("Open @velocity's session on jamess-macbook-air again"));
        v.read_with(cx, |v, _| assert_eq!(v.at(), 3, "picked first: ↩ opens it"));
        cx.simulate_keystrokes("enter");
        v.read_with(cx, |v, cx| {
            assert_eq!(v.shows(cx).as_deref(), Some("term_11"));
            assert_eq!(v.spec().unwrap().0.get("ref"), Some(&json!("p1")), "the same terminal keeps what else the layout had");
        });
        v.update(cx, |v, cx| v.let_go("term_12", cx));
        v.read_with(cx, |v, _| assert!(v.pane().is_some(), "another terminal: nothing changes"));
        v.update(cx, |v, cx| v.let_go("term_11", cx));
        v.read_with(cx, |v, _| assert!(v.pane().is_none() && v.spec().is_some()));
    }

    #[test]
    fn a_spec_is_the_mac_apps_and_finds_its_terminal() {
        let board = next_board::fixture();
        let all = board.borrow().terminals();
        let (shell, session, nixos) = (&all[0], &all[1], &all[2]);
        let s = Spec::of(shell, None);
        assert_eq!(Value::Object(s.0.clone()), json!({"kind": "terminal", "terminal": {"kind": "shell", "machine": "machine_4", "folder": "~/vel29"}}));
        assert!(s.matches(shell) && !s.matches(session) && !s.matches(nixos));
        assert_eq!(s.title(), "~/vel29 on machine_4");
        // a layout from before: the spec's own fields, the machine by name
        let old = Spec(json!({"kind": "terminal", "machine": "mac-m4", "folder": "~/vel29"}).as_object().cloned().unwrap());
        assert!(old.matches(shell) && !old.matches(nixos));
        // another terminal: what the old spec had isn't kept
        let mut with_ref = s.0.clone();
        with_ref.insert("ref".into(), json!("p9"));
        assert_eq!(Spec::of(nixos, Some(&Spec(with_ref.clone()))).0.get("ref"), None);
        assert_eq!(Spec::of(shell, Some(&Spec(with_ref))).0.get("ref"), Some(&json!("p9")));
        // a session by its agent's handle
        let swift = Spec(json!({"kind": "terminal", "terminal": {"kind": "session", "machine": "jamess-macbook-air", "agent": {"name": "velocity"}}}).as_object().cloned().unwrap());
        assert!(swift.matches(session) && !swift.matches(shell));
        assert_eq!(swift.title(), "@velocity's session on jamess-macbook-air");
    }
}
