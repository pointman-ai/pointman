//! A terminal as a panel of the main window (the Mac app's TerminalPanel.swift): as many as you open, each showing one
//! of the board's terminals in its own pane (the same pane wherever that terminal is shown). With none yet it's Open a
//! terminal: the board's terminals, as the Terminals screen lists them, the first nine numbered (their number opens
//! them), typing finds one, ↑↓ (⌃P ⌃N) and ↩ pick, and Esc clears what's typed, then puts the panel back to What goes
//! here?. What it opened last is kept as the Mac app keeps it in a layout (`Spec`), so ↩ with nothing typed opens it
//! again.
//!
//! A terminal that's this Mac's opens at once; one opened on another device opens here once this Mac's device is in
//! (`next_board::row_action`), after the machine-key check if it's new to this Mac. After the board's terminals come
//! the Mac app's "Shell on …" rows: a new shell on each of your machines, in the folder it last opened in (home at
//! first), numbered after the terminals; a folder typed (~/… or /…) offers a shell there on each machine that takes
//! terminals. While there's nothing to list it says why: loading, offline, failed (with Retry, ↩ too), or no machine
//! yet.
//!
//! When the program ends, the panel does what your `app.panes.terminal.on_exit` says: Close (`PanelEvent::Close`; the
//! window decides, as its last panel stays), or back to Open a terminal with no line to open it again. Done in the
//! pane's own bar puts it back to Open a terminal, with that line.
//!
//! Its accessibility nodes are 142000–142999; the pane it shows is a screen of its own (140000s).

use next_actions::hints::Hints;
use gpui::{
    App, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement, KeyDownEvent, Render, Subscription, Window,
    WindowId, div, prelude::*, rems,
};
use next_board::{
    APPROVE, KeyCheck, ListLoad, OnExit, RowAction, SharedBoard, Terminal, machine_away, pb, row_action, row_state,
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
/// what it says while it has no rows (loading, offline, failed, none), and failed's Retry
pub const A_TP_STATE: u64 = 142_006;
pub const A_TP_RETRY: u64 = 142_007;
/// the label between the board's terminals and the machines' new shells
pub const A_TP_SECTION: u64 = 142_008;
/// Open a terminal's rows, by their place (the "again" row is the last)
pub const A_TP_ROW0: u64 = 142_100;
pub const A_TP_END: u64 = 143_000;

/// The label over the machines' new shells when terminals are open above them, so a number can't seem to mean either
/// (drawn in capitals, as Swift's section labels are).
pub const NEW_SHELL: &str = "New shell";

/// What Open a terminal says when none of your machines has a node yet: how to start one, and the key that opens it.
pub const NONE: &str =
    "No machine of yours has a node yet. Run pointman init on one, and its shell shows here: its number opens it.";

/// A shell row's line while its machine is offline: the row's title names the machine, and a folder means nothing on a
/// machine that can't be reached, so it says only this.
pub const OFFLINE: &str = "offline";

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
    /// its terminal took the focus (a click in it, which GPUI never sees, or the keys): it's the window's active panel
    /// now, and the panels' mark goes to it (James [80874])
    Focused,
}

/// What a row of Open a terminal opens.
#[derive(Clone, Debug, PartialEq)]
pub enum Opens {
    /// one of the board's terminals (its place in the board's list)
    Terminal(usize),
    /// a new shell on a machine, in `folder` ("" for home); `typed`: the folder was typed, so the machine keeps it once
    /// it opens (Terminals.swift's `saveFolder`)
    Shell { machine: pb::MachineRef, folder: String, typed: bool },
    /// Open … again
    Again,
}

/// A row of Open a terminal.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub opens: Opens,
    /// its number key (1 to 9): the board's terminals, then the machines' shells, as the list is with nothing typed
    pub number: Option<usize>,
    pub title: String,
    pub detail: String,
    /// why it can't open now
    pub unavailable: Option<String>,
}

/// A machine Open a terminal offers a shell on, as the Mac app's `model.machines` lists them (Nodes.machines): those
/// with a Python node first, most recently seen first, then the rest in the nodes' order.
#[derive(Clone, Debug, PartialEq)]
struct Machine {
    at: pb::MachineRef,
    online: bool,
    /// a node of it is on the stream, online, and takes terminals (MachineNodes.takesTerminals; core says 409 otherwise)
    takes: bool,
}

fn machines(nodes: &[pb::Node]) -> Vec<Machine> {
    let name = |n: &pb::Node| n.machine.as_option().map(|m| m.name.clone()).filter(|m| !m.is_empty()).unwrap_or_else(|| n.name.clone());
    let mut pythons: Vec<&pb::Node> = nodes.iter().filter(|n| n.publishing.as_option().is_some()).collect();
    pythons.sort_by_key(|n| std::cmp::Reverse(n.last_seen_at.as_option().map_or(0, |t| t.seconds)));
    let mut order: Vec<String> = vec![];
    for n in pythons.into_iter().chain(nodes.iter()) {
        let m = name(n);
        if !m.is_empty() && !order.contains(&m) {
            order.push(m);
        }
    }
    order
        .into_iter()
        .map(|m| {
            let its: Vec<&pb::Node> = nodes.iter().filter(|n| name(n) == m).collect();
            let at = its
                .iter()
                .find_map(|n| n.machine.as_option().filter(|r| !r.id.is_empty()).cloned())
                .unwrap_or_else(|| pb::MachineRef { name: m.clone(), ..Default::default() });
            let takes = its.iter().any(|n| n.via == pb::node::Via::VIA_STREAM && n.online && n.kinds.iter().any(|k| k == "terminal.open"));
            Machine { online: its.iter().any(|n| n.online), takes, at }
        })
        .collect()
}

/// a machine's name as rows say it (its id when core gave no name)
fn machine_name(m: &pb::MachineRef) -> &str {
    if m.name.is_empty() { &m.id } else { &m.name }
}

/// The new shell a "Shell on …" row opens: its machine, a shell, its folder (none for home).
fn shell_on(machine: &pb::MachineRef, folder: &str) -> Terminal {
    let mut t = json!({"machine": {"id": machine.id, "name": machine.name}, "kind": "KIND_SHELL"});
    if !folder.is_empty() {
        t["folder"] = json!(folder);
    }
    serde_json::from_value(t).unwrap_or_default()
}

/// A shell this panel asked the board for: shown once the board lists a terminal it didn't have, on that machine, a
/// shell, held by this Mac.
#[derive(Clone, Debug)]
struct Opening {
    like: Terminal,
    before: Vec<String>,
}

impl Opening {
    fn is(&self, t: &Terminal) -> bool {
        let m = &self.like.machine;
        let same = (!m.id.is_empty() && m.id == t.machine.id) || (!m.name.is_empty() && m.name == t.machine.name);
        same && t.kind == self.like.kind && !self.before.contains(&t.id)
    }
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
    /// its terminal taking the focus (`PanelEvent::Focused`)
    focus_in: Option<Subscription>,
    /// what it opened last: Open … again, and what a layout keeps
    again: Option<Spec>,
    query: String,
    at: usize,
    /// the terminal picked that isn't shown yet (its id) and why: Open here asked (until it's this Mac's), or what the
    /// board says can't be done
    waiting: Option<(String, RowAction)>,
    refused: Option<String>,
    /// a new terminal asked for from here (a machine's shell, or one like a terminal opened elsewhere): it shows once
    /// the board has it
    opening: Option<Opening>,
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
            focus_in: None,
            again,
            query: String::new(),
            at: 0,
            waiting: None,
            refused: None,
            opening: None,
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
    /// Whether no strip is over it, so its terminal's top corners are the panel's (VEL-206).
    pub fn set_top_round(&mut self, on: bool, cx: &mut Context<Self>) {
        if let Some(p) = &self.pane {
            p.update(cx, |p, _| p.set_top_round(on));
        }
    }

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

    /// The board's terminals, then a shell on each machine (or, with a folder typed, a shell there on each machine that
    /// takes terminals), then this panel's last one again: each with its number, and why it can't open.
    pub fn rows(&self) -> Vec<Row> {
        let typed = self.query.trim();
        let q = typed.to_lowercase();
        let folder = (typed.starts_with('~') || typed.starts_with('/')).then(|| typed.to_string());
        let device = self.board.borrow().device_state();
        let nodes = self.board.borrow().nodes();
        let number = |at: usize| (at < 9).then_some(at + 1);
        let mut out: Vec<Row> = vec![];
        for (i, t) in self.terminals.iter().enumerate() {
            let (title, machine) = row_title(t);
            if !q.is_empty() && !title.to_lowercase().contains(&q) && !machine.to_lowercase().contains(&q) {
                continue;
            }
            let here = self.board.borrow().holds_terminal(&t.id);
            let away = machine_away(&t.machine, &nodes);
            let detail = match row_state(t, here, away, device.as_ref()) {
                // its line is why it can't open, "<machine> is offline", which says both
                _ if away => String::new(),
                Some(state) => format!("{machine} · {state}"),
                None => machine,
            };
            let unavailable = match row_action(here, away, device.as_ref()) {
                RowAction::Approve => Some(APPROVE.to_string()),
                RowAction::Blocked(why) => Some(why),
                RowAction::Away => Some(format!("{} is offline", t.machine.name)),
                RowAction::Show | RowAction::OpenHere => None,
            };
            out.push(Row { opens: Opens::Terminal(i), number: number(i), title, detail, unavailable });
        }
        // a new shell needs this Mac's device in, as opening one from another device does
        let shell_unavailable = |m: &Machine| -> Option<String> {
            let name = machine_name(&m.at);
            if !m.online {
                return Some(format!("{name} is offline"));
            }
            if !m.takes {
                return Some("no terminals yet".into());
            }
            match row_action(false, false, device.as_ref()) {
                RowAction::Approve => Some(APPROVE.to_string()),
                RowAction::Blocked(why) => Some(why),
                _ => None,
            }
        };
        // a shell row's title names its machine: offline, its line says only that
        let shell_row_unavailable = |m: &Machine| if m.online { shell_unavailable(m) } else { Some(OFFLINE.to_string()) };
        let all = machines(&nodes);
        match &folder {
            Some(folder) => {
                for m in all.iter().filter(|m| m.takes) {
                    out.push(Row {
                        opens: Opens::Shell { machine: m.at.clone(), folder: folder.clone(), typed: true },
                        number: None,
                        title: format!("Shell on {} in {folder}", machine_name(&m.at)),
                        detail: String::new(),
                        unavailable: shell_row_unavailable(m),
                    });
                }
            }
            None => {
                for (j, m) in all.iter().enumerate() {
                    let name = machine_name(&m.at);
                    let title = format!("Shell on {name}");
                    if !q.is_empty() && !title.to_lowercase().contains(&q) {
                        continue;
                    }
                    let kept = crate::folders::saved(name);
                    out.push(Row {
                        number: number(self.terminals.len() + j),
                        detail: match (m.online, kept.is_empty()) {
                            (false, _) => String::new(),
                            (true, true) => "home".into(),
                            (true, false) => kept.clone(),
                        },
                        opens: Opens::Shell { machine: m.at.clone(), folder: kept, typed: false },
                        title,
                        unavailable: shell_row_unavailable(m),
                    });
                }
            }
        }
        if let Some(again) = self.again.as_ref().filter(|_| q.is_empty()) {
            let open = self.terminals.iter().find(|t| again.matches(t));
            // its machine by name, while the board has it
            let name = open.map(|t| {
                let (what, machine) = row_title(t);
                format!("{what} on {machine}")
            });
            // a shell that isn't open now opens anew there, as the Mac app's does; an agent's session can't
            let unavailable = match (open, self.again_shell(&all)) {
                (None, None) => Some("not open on its machine now".to_string()),
                (None, Some((m, _))) => shell_unavailable(&m),
                (Some(_), _) => None,
            };
            out.push(Row { opens: Opens::Again, number: None, title: format!("Open {} again", name.unwrap_or_else(|| again.title())), detail: String::new(), unavailable });
        }
        out
    }

    /// Where the "New shell" label goes: before the first new shell's row, when one of the board's terminals is listed
    /// above it (with only one group there's nothing to tell apart).
    pub fn section_at(rows: &[Row]) -> Option<usize> {
        let first = rows.iter().position(|r| matches!(r.opens, Opens::Shell { .. }))?;
        rows[..first].iter().any(|r| matches!(r.opens, Opens::Terminal(_))).then_some(first)
    }

    /// Open … again's shell, when what it opened was a shell: its machine (as the nodes have it) and folder.
    fn again_shell(&self, all: &[Machine]) -> Option<(Machine, String)> {
        let again = self.again.as_ref().filter(|a| !a.session())?;
        let m = again.word("machine")?;
        let found = all.iter().find(|x| x.at.id == m || x.at.name == m).cloned();
        let machine = found.unwrap_or_else(|| {
            // a machine the nodes don't list: core finds it by id or name, and says if it can't
            let at = if m.starts_with("machine_") { pb::MachineRef { id: m.to_string(), ..Default::default() } } else { pb::MachineRef { name: m.to_string(), ..Default::default() } };
            Machine { at, online: true, takes: true }
        });
        Some((machine, again.word("folder").unwrap_or_default().to_string()))
    }

    /// the row picked first: Open … again while it has one (Swift's `preferred`)
    fn preferred(&self) -> usize {
        let rows = self.rows();
        rows.iter().position(|r| r.opens == Opens::Again).unwrap_or(0)
    }

    /// Opens a row's terminal: shown here at once when its bytes are this Mac's, else Open here (once this Mac's device
    /// is in), else why not.
    pub fn pick(&mut self, row: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(r) = self.rows().get(row).cloned() else { return };
        self.at = row;
        let ix = match &r.opens {
            Opens::Terminal(ix) => Some(*ix),
            Opens::Shell { machine, folder, typed } => return self.open_shell(machine, folder, *typed, r.unavailable, cx),
            Opens::Again => self.again.as_ref().and_then(|a| self.terminals.iter().position(|t| a.matches(t))),
        };
        let Some(t) = ix.and_then(|ix| self.terminals.get(ix)).cloned() else {
            // Open … again, a shell no longer open: a new one there
            let machines = machines(&self.board.borrow().nodes());
            match (r.opens, r.unavailable, self.again_shell(&machines)) {
                (Opens::Again, None, Some((m, folder))) => self.open_shell(&m.at, &folder, false, None, cx),
                (_, why, _) => {
                    self.refused = why;
                    cx.notify();
                }
            }
            return;
        };
        self.refused = None;
        let here = self.board.borrow().holds_terminal(&t.id);
        let away = machine_away(&t.machine, &self.board.borrow().nodes());
        let device = self.board.borrow().device_state();
        match row_action(here, away, device.as_ref()) {
            RowAction::Show => self.show(&t, window, cx),
            RowAction::OpenHere => {
                let before = self.terminals.iter().map(|t| t.id.clone()).collect();
                match self.board.borrow().open_terminal(&t) {
                    Ok(()) => {
                        self.waiting = Some((t.id.clone(), RowAction::OpenHere));
                        // core gives the one opened here an id of its own
                        self.opening = Some(Opening { like: t.clone(), before });
                    }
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

    /// A new shell on `machine` in `folder` ("" for home), signed by this Mac's device: it shows once the board has it.
    /// `typed`: the folder was typed, so the machine keeps it for its row.
    fn open_shell(&mut self, machine: &pb::MachineRef, folder: &str, typed: bool, unavailable: Option<String>, cx: &mut Context<Self>) {
        self.waiting = None;
        if let Some(why) = unavailable {
            // nothing opens; the line under the rows says why, with the machine's name a row's "offline" leaves to its title
            self.refused = Some(if why == OFFLINE { format!("{} is offline", machine_name(machine)) } else { why });
            cx.notify();
            return;
        }
        let like = shell_on(machine, folder);
        let before = self.terminals.iter().map(|t| t.id.clone()).collect();
        let opened = self.board.borrow().open_terminal(&like);
        match opened {
            Ok(()) => {
                if typed {
                    crate::folders::save(folder, machine_name(machine));
                }
                self.refused = None;
                self.opening = Some(Opening { like, before });
            }
            Err(why) => {
                self.refused = Some(why);
                self.opening = None;
            }
        }
        cx.notify();
    }

    /// Opens a shell on a machine (Machines' Open terminal): its row's folder and checks, as picking it does.
    pub fn open_shell_on(&mut self, machine: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.query.clear();
        let row = self.rows().iter().position(|r| matches!(&r.opens, Opens::Shell { machine: m, .. } if m.name == machine || m.id == machine));
        match row {
            Some(row) => self.pick(row, window, cx),
            None => {
                self.refused = Some(format!("{machine} isn't one of your machines with a node"));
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
        self.focus_in = Some(cx.on_focus_in(&p.focus_handle(cx), window, |_, _, cx| cx.emit(PanelEvent::Focused)));
        self.pane = Some(p.clone());
        self.waiting = None;
        self.opening = None;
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
        self.opening = None;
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
        if let (None, Some(o)) = (&self.waiting, &self.opening) {
            let m = machine_name(&o.like.machine);
            return Some(match o.like.folder.as_deref().filter(|f| !f.is_empty()) {
                Some(f) => format!("Opening a shell on {m} in {f}…"),
                None => format!("Opening a shell on {m}…"),
            });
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

    /// What Open a terminal says about its list, and whether it offers Retry: while there are no rows, why (loading,
    /// offline, failed, no machine takes terminals yet, nothing matches what's typed); with rows, only that the list
    /// is old (offline, failed), and with no terminal open, how to start one by its key.
    pub fn state_line(&self) -> (Option<String>, bool) {
        let rows = self.rows();
        let load = self.board.borrow().terminals_load();
        let opens = |r: &Row| r.unavailable.is_none() && matches!(r.opens, Opens::Shell { .. });
        match load {
            ListLoad::Failed { offline: true, .. } if rows.is_empty() => {
                (Some("Offline: your machines show here once Pointman reaches the board again.".into()), false)
            }
            ListLoad::Failed { offline: true, .. } => (Some("Offline: these are your machines as they were.".into()), false),
            ListLoad::Failed { why, .. } if rows.is_empty() => (Some(format!("Couldn't load your machines: {why}")), true),
            ListLoad::Failed { why, .. } => (Some(format!("Couldn't load your machines again: {why}")), true),
            ListLoad::Loading if rows.is_empty() => (Some("Loading your machines…".into()), false),
            _ if rows.is_empty() && !self.query.is_empty() => (Some(format!("Nothing matches \"{}\"", self.query.trim())), false),
            _ if rows.is_empty() => (Some(NONE.into()), false),
            // the first shell that can open, by its key (the rows say why each other one can't)
            _ if self.terminals.is_empty() && self.query.is_empty() => {
                let first = rows.iter().find(|r| opens(r));
                (first.and_then(|r| r.number.map(|n| format!("No shells open. {n} opens a {}.", r.title.replacen("Shell", "shell", 1)))), false)
            }
            _ => (None, false),
        }
    }

    /// Retry: core's lists read again, Loading until they're here.
    pub fn retry(&mut self, cx: &mut Context<Self>) {
        self.board.borrow_mut().reload_terminals();
        cx.notify();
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
            return;
        }
        let Some(o) = self.opening.clone() else { return };
        // the new one, once core lists it and this Mac holds its key
        let new = self.terminals.iter().find(|t| o.is(t) && self.board.borrow().holds_terminal(&t.id)).cloned();
        if let Some(t) = new {
            self.show(&t, window, cx);
        } else if let Some(why) = self.board.borrow().open_problem() {
            // it didn't open: why, in core's or the machine's words
            self.opening = None;
            self.waiting = None;
            self.refused = Some(why);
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
            // nothing to pick and the lists failed: ↩ is Retry
            "enter" if self.rows().is_empty() && self.state_line().1 => self.retry(cx),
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
                // a row's number opens it (the board's terminals, then the machines' shells), while nothing's typed
                if let Some(d) = typed.parse::<usize>().ok().filter(|d| (1..=9).contains(d) && self.query.is_empty()) {
                    if let Some(row) = self.rows().iter().position(|r| r.number == Some(d)) {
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

impl TerminalPanelView {
    /// The keys that work here now, for the window's hints bar (MB-1254).
    /// Every key without ⌘ is the shell's while it shows a terminal, so those aren't said.
    pub fn key_hints<'k>(&self, keys: &'k next_actions::Keys, cx: &App) -> Hints<'k> {
        let Some(p) = &self.pane else {
            return Hints::new("Open a terminal", keys)
                .key(&["down", "up"], "Move")
                .key(&["enter"], "Open")
                .when(self.query.is_empty(), |h| h.say("1–9", "Open by number"))
                .key(&["escape"], if self.query.is_empty() { "Back" } else { "Clear" });
        };
        p.read(cx).key_hints(keys)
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
        let check = self.board.borrow().key_check().filter(|_| matches!(self.waiting, Some((_, RowAction::OpenHere))) || self.opening.is_some());
        // KeyPicker's look (TerminalPanel.swift's opener): 30 pt rows, each with its number's badge and the terminal's
        // mark, the row Return picks in the accent (22%, its edge at 60%), the rest faint, one that can't open at half
        let mut list = div().flex().flex_col().gap(pt(Space::XS)).w_full();
        let rows = self.rows();
        let empty = rows.is_empty();
        let section = Self::section_at(&rows);
        for (pos, r) in rows.into_iter().enumerate() {
            if section == Some(pos) {
                // Swift's section label (the projects card's): capitals in the label style, dim, over the rows' badges
                list = list.child(
                    div()
                        .relative()
                        .w_full()
                        .px(pt(Space::S))
                        .pt(pt(Space::S))
                        .typed(TypeStyle::Label, &p)
                        .text_color(p.dim)
                        .child(track(&self.rects, A_TP_SECTION))
                        .child(next_theme::tokens::label(NEW_SHELL)),
                );
            }
            let on = pos == self.at;
            let number = r.number.map(|n| n.to_string());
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
            let mark = match &r.opens {
                Opens::Terminal(_) | Opens::Shell { typed: false, .. } => "apple.terminal",
                Opens::Shell { typed: true, .. } => "folder",
                Opens::Again => "arrow.clockwise",
            };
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
                .when(!on, |d| d.hover(|d| d.bg(alpha(p.text, Fill::HOVER_TARGET))))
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
                                .text_color(p.dim)
                                .child(l)
                        })),
                )
                .on_click(cx.listener(move |v, _, window, cx| {
                    window.focus(&v.focus);
                    v.pick(pos, window, cx);
                }));
            list = list.child(row);
        }
        let (state, retry) = self.state_line();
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
                // 320 pt, or the panel's width where that's less: a width of its own, so its lines are measured at the
                // width they're drawn at. With only a cap, a pass measured the none line as one long line and its three
                // drawn lines ran onto the note under it (VEL-146's stills)
                .w(pt(320.))
                .max_w_full()
                .child(field)
                .when(!empty, |d| d.child(list))
                // loading, offline, failed (with Retry), or none: in place of the rows; offline or failed with rows still
                // here (what core gave last): under them
                .when_some(state, |d, words| {
                    d.child(
                        div()
                            .relative()
                            .w_full()
                            .py(pt(Space::S))
                            .typed(if empty { TypeStyle::Callout } else { TypeStyle::Caption }, &p)
                            .text_color(p.dim)
                            .text_center()
                            .child(track(&self.rects, A_TP_STATE))
                            .child(words),
                    )
                })
                .when(retry, |d| {
                    d.child(button("terminal-panel-retry", "Retry", A_TP_RETRY).on_click(cx.listener(|v, _, _, cx| v.retry(cx))))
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
                            .child("A shell is sealed between this Mac and its machine. An agent's session, opened from its channel, shows here too."),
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
            let rows = self.rows();
            let section = Self::section_at(&rows);
            for (pos, r) in rows.into_iter().enumerate() {
                if let (true, Some(b)) = (section == Some(pos), rects.get(&A_TP_SECTION)) {
                    let mut n = Node::new(Role::Heading);
                    n.set_label(NEW_SHELL);
                    n.set_bounds(arect(*b));
                    nodes.push((NodeId(A_TP_SECTION), n));
                    kids.push(NodeId(A_TP_SECTION));
                }
                let id = A_TP_ROW0 + pos as u64;
                let Some(b) = rects.get(&id) else { continue };
                let mut n = Node::new(Role::ListItem);
                let number = r.number.map(|n| format!("{n} ")).unwrap_or_default();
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
            if let (Some(b), (Some(words), _)) = (rects.get(&A_TP_STATE), self.state_line()) {
                let mut n = Node::new(Role::Label);
                n.set_label(words);
                n.set_bounds(arect(*b));
                nodes.push((NodeId(A_TP_STATE), n));
                kids.push(NodeId(A_TP_STATE));
            }
            for (id, label) in [(A_TP_RETRY, "Retry"), (A_TP_CANCEL, "Cancel"), (A_TP_TRUST, "They match: Trust")] {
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
            A_TP_RETRY => {
                self.retry(cx);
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
    use next_board::{Board, Channel, Counts, DeviceState, FixtureBoard, Group, Pane, Post, Project, Task, Thread};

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
        assert_eq!(titles(&v, cx), ["~/vel29", "@velocity's session", "~/pointman", "Shell on mac-m4", "Shell on jamess-macbook-air", "Shell on nixos"]);
        v.read_with(cx, |v, _| {
            let rows = v.rows();
            assert_eq!(rows[2].unavailable.as_deref(), Some("nixos is offline"), "nixos's node is offline: Away");
            assert_eq!(rows[2].detail, "", "its line says it once: nixos is offline, not nixos · Away · nixos is offline");
            assert_eq!((rows[1].detail.as_str(), v.title_now()), ("jamess-macbook-air", "Terminal".to_string()));
            // then a new shell on each machine, numbered after the terminals, in its folder (home at first)
            let shells: Vec<_> = rows[3..].iter().map(|r| (r.number, r.detail.as_str(), r.unavailable.as_deref())).collect();
            assert_eq!(shells, [(Some(4), "home", None), (Some(5), "home", None), (Some(6), "", Some(OFFLINE))]);
            assert_eq!(v.state_line(), (None, false), "terminals open: nothing to say");
            assert_eq!(TerminalPanelView::section_at(&rows), Some(3), "New shell between the terminals and the shells");
        });
        cx.update(|window, cx| window.draw(cx).clear());
        let heading = v.read_with(cx, |v, cx| {
            let nodes = v.fragment(cx).nodes;
            let at = |id: u64| nodes.iter().position(|(n, _)| n.0 == id);
            let heading = nodes.iter().find(|(id, _)| id.0 == A_TP_SECTION).map(|(_, n)| (n.role(), n.label().map(str::to_string)));
            (heading, at(A_TP_ROW0 + 2) < at(A_TP_SECTION) && at(A_TP_SECTION) < at(A_TP_ROW0 + 3))
        });
        assert_eq!(heading, (Some((Role::Heading, Some(NEW_SHELL.to_string()))), true), "read between the two groups");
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
        v.read_with(cx, |v, _| assert_eq!(v.at(), 6, "↩ opens it again"));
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
        assert_eq!(titles(&v, cx), ["~/pointman", "Shell on nixos"]);
        cx.simulate_keystrokes("enter");
        v.read_with(cx, |v, _| {
            assert!(v.pane().is_none(), "nixos is away: nothing opens");
            assert_eq!(v.notice().as_deref(), Some("nixos is away: it's offline. ~/pointman opens again once nixos is back."));
        });
        cx.simulate_keystrokes("escape");
        v.read_with(cx, |v, _| assert_eq!(v.query(), ""));
        assert_eq!(titles(&v, cx).len(), 6);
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
        assert_eq!(titles(&v, cx), ["~/vel29", "@velocity's session", "~/pointman", "Shell on mac-m4", "Shell on jamess-macbook-air", "Shell on nixos"], "no Open … again");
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
        v.read_with(cx, |v, _| assert_eq!(v.at(), 6, "picked first: ↩ opens it"));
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

    /// VEL-146: a board that signs, with the terminals, nodes and load it's given: what it's asked to open is kept, and
    /// what it holds shows.
    struct Shells {
        fx: FixtureBoard,
        terminals: RefCell<Vec<Terminal>>,
        nodes: Vec<pb::Node>,
        load: ListLoad,
        reloads: usize,
        opened: RefCell<Vec<Terminal>>,
        held: RefCell<Vec<String>>,
    }

    impl Shells {
        fn new(terminals: Vec<Terminal>, nodes: Vec<pb::Node>, load: ListLoad) -> Rc<RefCell<Shells>> {
            Rc::new(RefCell::new(Shells {
                fx: FixtureBoard::new(),
                terminals: RefCell::new(terminals),
                nodes,
                load,
                reloads: 0,
                opened: RefCell::new(vec![]),
                held: RefCell::new(vec![]),
            }))
        }
    }

    impl Board for Shells {
        fn me(&self) -> String { self.fx.me() }
        fn counts(&self) -> Counts { self.fx.counts() }
        fn projects(&self) -> Vec<Project> { self.fx.projects() }
        fn channels(&self) -> Vec<Channel> { self.fx.channels() }
        fn groups(&self) -> Vec<Group> { self.fx.groups() }
        fn inbox(&self) -> Vec<Thread> { self.fx.inbox() }
        fn needs_you(&self) -> Vec<Thread> { self.fx.needs_you() }
        fn tasks(&self, p: &str) -> Vec<Task> { self.fx.tasks(p) }
        fn panes(&self) -> Vec<Pane> { self.fx.panes() }
        fn posts(&self, t: &str) -> Vec<Post> { self.fx.posts(t) }
        fn reply(&mut self, t: &str, text: &str) -> Option<Post> { self.fx.reply(t, text) }
        fn read(&mut self, t: &str) { self.fx.read(t) }
        fn terminals(&self) -> Vec<Terminal> { self.terminals.borrow().clone() }
        fn terminals_load(&self) -> ListLoad { self.load.clone() }
        fn reload_terminals(&mut self) {
            self.reloads += 1;
            self.load = ListLoad::Loading;
        }
        fn nodes(&self) -> Vec<pb::Node> { self.nodes.clone() }
        fn device_state(&self) -> Option<DeviceState> { Some(DeviceState::In) }
        fn holds_terminal(&self, id: &str) -> bool { self.held.borrow().iter().any(|h| h == id) }
        fn open_terminal(&self, like: &Terminal) -> Result<(), String> {
            self.opened.borrow_mut().push(like.clone());
            Ok(())
        }
    }

    /// what a shell open asked the board for: its machine's id, its kind, its folder
    fn asked(t: &Terminal) -> (String, bool, Option<String>) {
        (t.machine.id.clone(), t.kind == pb::terminal::Kind::KIND_SHELL, t.folder.clone())
    }

    /// No terminal open (James's, 16 Nov): a new shell on each machine, numbered from 1, and the line saying how to
    /// start one by its key; 1 opens a shell on mac-m4, which shows once core lists it and this Mac holds it. A folder
    /// typed offers a shell there on each machine that takes terminals, and the machine keeps it for its row.
    #[gpui::test]
    fn with_no_terminal_open_each_machine_offers_a_shell_and_its_number_opens_one(cx: &mut TestAppContext) {
        let shells = Shells::new(vec![], FixtureBoard::new().nodes(), ListLoad::Loaded);
        let board: SharedBoard = shells.clone();
        let (v, cx, heard) = open(cx, board, None);
        assert_eq!(titles(&v, cx), ["Shell on mac-m4", "Shell on jamess-macbook-air", "Shell on nixos"]);
        v.read_with(cx, |v, _| {
            let numbers: Vec<_> = v.rows().iter().map(|r| r.number).collect();
            assert_eq!(numbers, [Some(1), Some(2), Some(3)]);
            // "Shell on nixos" names it: its line is "offline", not "home · nixos is offline"
            assert_eq!((v.rows()[2].detail.as_str(), v.rows()[2].unavailable.as_deref()), ("", Some(OFFLINE)));
            assert_eq!(v.state_line(), (Some("No shells open. 1 opens a shell on mac-m4.".into()), false));
            assert_eq!(TerminalPanelView::section_at(&v.rows()), None, "only shells: no label");
        });
        cx.update(|window, cx| window.draw(cx).clear());
        let label = v.read_with(cx, |v, cx| {
            v.fragment(cx).nodes.into_iter().find(|(id, _)| id.0 == A_TP_ROW0).and_then(|(_, n)| n.label().map(str::to_string))
        });
        assert_eq!(label.as_deref(), Some("1 Shell on mac-m4, home"));
        // VoiceOver reads each row as it's drawn: its number, title, folder, and why it can't open
        let labels = v.read_with(cx, |v, cx| {
            let nodes = v.fragment(cx).nodes;
            (0..3).map(|i| nodes.iter().find(|(id, _)| id.0 == A_TP_ROW0 + i).and_then(|(_, n)| n.label().map(str::to_string))).collect::<Vec<_>>()
        });
        assert_eq!(labels, [Some("1 Shell on mac-m4, home".into()), Some("2 Shell on jamess-macbook-air, home".into()), Some("3 Shell on nixos: offline".into())]);

        // 3, nixos's, offline: nothing opens, and the line under the rows says whose
        cx.simulate_keystrokes("3");
        assert!(shells.borrow().opened.borrow().is_empty(), "nothing asked of the board");
        v.read_with(cx, |v, _| {
            assert_eq!(v.notice().as_deref(), Some("nixos is offline"));
            assert!(v.pane().is_none());
        });

        // 1: a shell on mac-m4, in its home
        cx.simulate_keystrokes("1");
        assert_eq!(shells.borrow().opened.borrow().iter().map(asked).collect::<Vec<_>>(), [("machine_1".to_string(), true, None)]);
        v.read_with(cx, |v, _| assert_eq!(v.notice().as_deref(), Some("Opening a shell on mac-m4…")));
        // core lists it, but this Mac doesn't hold it yet: still opening
        let new: Terminal = serde_json::from_value(json!({"id": "term_20", "machine": {"id": "machine_1", "name": "mac-m4"}, "kind": "KIND_SHELL"})).unwrap();
        shells.borrow().terminals.borrow_mut().push(new);
        v.update(cx, |_, cx| cx.notify());
        cx.run_until_parked();
        v.read_with(cx, |v, _| assert!(v.pane().is_none()));
        shells.borrow().held.borrow_mut().push("term_20".into());
        v.update(cx, |_, cx| cx.notify());
        cx.run_until_parked();
        v.read_with(cx, |v, cx| assert_eq!(v.shows(cx).as_deref(), Some("term_20")));
        assert_eq!(*heard.borrow(), [PanelEvent::Took("term_20".into())]);
    }

    /// A folder typed (~/… or /…): a shell there on each machine that takes terminals (nixos is offline), and once one
    /// opens its machine keeps the folder for its row, as the Mac app's typed folder does.
    #[gpui::test]
    fn a_folder_typed_offers_a_shell_there_and_its_machine_keeps_it(cx: &mut TestAppContext) {
        let shells = Shells::new(vec![], FixtureBoard::new().nodes(), ListLoad::Loaded);
        let board: SharedBoard = shells.clone();
        let (v, cx, _) = open(cx, board, None);
        // typed as the field takes it (each key's character)
        v.update(cx, |v, cx| {
            v.query = "~/x".into();
            v.at = 0;
            cx.notify();
        });
        assert_eq!(titles(&v, cx), ["Shell on mac-m4 in ~/x", "Shell on jamess-macbook-air in ~/x"]);
        v.read_with(cx, |v, _| assert!(v.rows().iter().all(|r| r.number.is_none()), "no numbers while a folder's typed"));
        cx.simulate_keystrokes("down enter");
        assert_eq!(
            shells.borrow().opened.borrow().iter().map(asked).collect::<Vec<_>>(),
            [("machine_16530".to_string(), true, Some("~/x".to_string()))]
        );
        v.read_with(cx, |v, _| assert_eq!(v.notice().as_deref(), Some("Opening a shell on jamess-macbook-air in ~/x…")));
        cx.simulate_keystrokes("escape");
        v.read_with(cx, |v, _| {
            let air = v.rows().into_iter().find(|r| r.title == "Shell on jamess-macbook-air").unwrap();
            assert_eq!(air.detail, "~/x", "the Air's shell opens there from now on");
            assert_eq!(air.opens, Opens::Shell { machine: air_ref(), folder: "~/x".into(), typed: false });
        });
    }

    fn air_ref() -> pb::MachineRef {
        pb::MachineRef { id: "machine_16530".into(), name: "jamess-macbook-air".into(), ..Default::default() }
    }

    /// VEL-146's stills: from Loading to none, the none line's three lines ran onto the grey note under it, and the
    /// search field above it was squeezed, the column kept at Loading's height. Now the field keeps its height, the
    /// line's box holds every line its words take at its width with its padding, and the column grows (centred, so
    /// its top moves up).
    #[gpui::test]
    fn from_loading_to_none_the_none_line_has_room_for_its_lines(cx: &mut TestAppContext) {
        let shells = Shells::new(vec![], vec![], ListLoad::Loading);
        let board: SharedBoard = shells.clone();
        let (v, cx, _) = open(cx, board, None);
        cx.simulate_resize(gpui::size(gpui::px(720.), gpui::px(900.)));
        cx.update(|window, cx| window.draw(cx).clear());
        let rect = |v: &Entity<TerminalPanelView>, cx: &mut VisualTestContext, id| v.read_with(cx, |v, _| v.rects.borrow().get(&id).copied()).unwrap();
        let loading = rect(&v, cx, A_TP_FIELD);

        shells.borrow_mut().load = ListLoad::Loaded;
        v.update(cx, |_, cx| cx.notify());
        cx.run_until_parked();
        assert_eq!(v.read_with(cx, |v, _| v.state_line()), (Some(NONE.into()), false));
        cx.update(|window, cx| window.draw(cx).clear());
        let (field, b) = (rect(&v, cx, A_TP_FIELD), rect(&v, cx, A_TP_STATE));
        let (strip, lines, line, pad) = cx.update(|window, cx| {
            let p = palette(cx).clone();
            let style = TypeStyle::Callout;
            let size = style.rems().to_pixels(window.rem_size());
            let mut font = gpui::font(style.family(&p));
            font.weight = style.weight();
            let run = gpui::TextRun { len: NONE.len(), font, color: gpui::black(), background_color: None, underline: None, strikethrough: None };
            let shaped = window.text_system().shape_text(NONE.into(), size, &[run], Some(b.size.width), None).unwrap();
            let lines: usize = shaped.iter().map(|l| l.wrap_boundaries.len() + 1).sum();
            let px = |points: f32| pt(points).to_pixels(window.rem_size());
            (px(Parts::PANEL_STRIP), lines, size * style.leading(&p), px(Space::S))
        });
        assert_eq!(lines, 3, "at {:?} wide it wraps to three lines, as in the stills", b.size.width);
        assert_eq!(field.size.height, strip, "the field isn't squeezed");
        let needs = line * lines as f32 + pad * 2.;
        assert!(b.size.height >= needs - gpui::px(0.5), "the line's box is {:?} tall; its {lines} lines and padding take {needs:?}", b.size.height);
        assert!(field.origin.y < loading.origin.y, "the column grew, so its top moved up: {:?} then {:?}", loading.origin.y, field.origin.y);
    }

    /// While there are no rows, the panel says why: loading, offline, failed with Retry (which reads the lists again),
    /// or that none of your machines has a node yet, with how to start one.
    #[gpui::test]
    fn with_no_rows_it_says_loading_offline_failed_with_retry_or_none(cx: &mut TestAppContext) {
        let shells = Shells::new(vec![], vec![], ListLoad::Loading);
        let board: SharedBoard = shells.clone();
        let (v, cx, _) = open(cx, board, None);
        let state = |v: &Entity<TerminalPanelView>, cx: &mut VisualTestContext| v.read_with(cx, |v, _| v.state_line());
        assert!(titles(&v, cx).is_empty());
        assert_eq!(state(&v, cx), (Some("Loading your machines…".into()), false));

        shells.borrow_mut().load = ListLoad::Failed { why: "core couldn't be reached".into(), offline: true };
        assert_eq!(state(&v, cx), (Some("Offline: your machines show here once Pointman reaches the board again.".into()), false));

        shells.borrow_mut().load = ListLoad::Failed { why: "Only the workspace's owners list their terminals.".into(), offline: false };
        assert_eq!(state(&v, cx), (Some("Couldn't load your machines: Only the workspace's owners list their terminals.".into()), true));
        cx.update(|window, cx| window.draw(cx).clear());
        let retry = v.read_with(cx, |v, cx| v.fragment(cx).nodes.into_iter().any(|(id, n)| id.0 == A_TP_RETRY && n.label() == Some("Retry")));
        assert!(retry, "Retry is in the tree");
        assert!(v.update(cx, |v, cx| v.act(&ActionRequest { action: A11yAction::Click, target_tree: next_ui::accesskit::TreeId::ROOT, target_node: NodeId(A_TP_RETRY), data: None }, cx)));
        assert_eq!(shells.borrow().reloads, 1, "Retry reads them again");
        assert_eq!(state(&v, cx), (Some("Loading your machines…".into()), false));
        // and ↩ is Retry while there's nothing to pick
        shells.borrow_mut().load = ListLoad::Failed { why: "busy".into(), offline: false };
        cx.simulate_keystrokes("enter");
        assert_eq!(shells.borrow().reloads, 2, "↩ reads them again");
        assert_eq!(state(&v, cx), (Some("Loading your machines…".into()), false));
        // not while offline: there's no Retry then
        shells.borrow_mut().load = ListLoad::Failed { why: "core couldn't be reached".into(), offline: true };
        cx.simulate_keystrokes("enter");
        assert_eq!(shells.borrow().reloads, 2, "offline: ↩ does nothing");

        shells.borrow_mut().load = ListLoad::Loaded;
        assert_eq!(state(&v, cx), (Some(NONE.into()), false));
        cx.simulate_keystrokes("z z");
        assert_eq!(state(&v, cx), (Some("Nothing matches \"zz\"".into()), false));
        cx.simulate_keystrokes("escape");

        // a machine whose node is on the stream: its shell, and the line how to start it by its key
        shells.borrow_mut().nodes = FixtureBoard::new().nodes();
        assert_eq!(state(&v, cx), (Some("No shells open. 1 opens a shell on mac-m4.".into()), false));
        // failed again with rows here: they stay, and the line says they're old, with Retry
        shells.borrow_mut().load = ListLoad::Failed { why: "busy".into(), offline: false };
        assert_eq!(titles(&v, cx).len(), 3);
        assert_eq!(state(&v, cx), (Some("Couldn't load your machines again: busy".into()), true));
    }
}
