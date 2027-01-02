//! Machines (VEL-47 round 14): what's wrong with the machines first, then each machine with its nodes, what its agents
//! use, Open terminal, what it runs and its permission rules, then the agents that arrived in the last three days. As
//! the Mac app's Machines panel (macos/MessageBoardMac/Views/ThreadListView.swift's MachinesListView). Open terminal, a
//! problem's thread and Settings are events the app acts on.
//!
//! VEL-105 step 7 (dd-machines): Updates and sign-ins fixes, as MachineParts.swift's UpkeepSection and UpkeepRow: each
//! part you may fix has its button (Update, Sign in, Restart; Add for a credential, which opens its form), Fix all N
//! over them does every one that isn't a form, and with nothing to fix, Check now. What each row says while its fix
//! runs is the board's (`Board::fix_progress`), so it outlives a reload. Keep awake and approving keys are Settings'.
//!
//! Swift: ios/MessageBoard/Support/MachineHealth.swift, Nodes.swift, MachineParts.swift, PermissionLists.swift,
//! Terminals.swift's OpenTerminalRow, Charts/TelemetryView.swift's NewAgentsSection. Node ids 230_000 to 239_999.
//!
//! Keys: ↑↓ (k j) through the rows that do something (each problem, Fix all, each part you may fix, Check now, each
//! machine's row, Show all, Open terminal, What it runs, Permissions, each new agent); ↩ or Space does it; → (l) opens What it runs or Permissions, ← (h) closes
//! it, else goes back to the sidebar. Not here yet: the folder field beside Open terminal, the rows' right-click menus
//! and references (⌥⌘L), a machine's Claude accounts (rota's pane), the stale-status banner.

pub mod model;

use next_actions::hints::Hints;
use std::collections::{HashMap, HashSet};

use gpui::{
    AnyElement, App, Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight, IntoElement, KeyDownEvent, Render, Rgba,
    ScrollHandle, SharedString, Stateful, Div, Window, div, point, prelude::*, px, rems,
};
use next_board::health_fix::{self, Progress};
use next_board::machines::Rules;
use next_board::{Board, SharedBoard, pb};
use next_theme::tokens::{Fill, Radius, Shell, Space, TypeStyle, Typed, pt};
use next_theme::{Palette, icon, palette};
use next_ui::a11y::{self, Fragment, Screen};
use next_ui::accesskit::{self, Action as A11yAction, Node, NodeId, Role};
use next_ui::{Rects, arect, forget, track};

use model::*;

/// this screen's node ids: 230_000 to 239_999
pub const A_ROOT: u64 = 230_000;
/// 230_001 was the title, now the panel's
/// Status, or Needs attention
pub const A_STATUS: u64 = 230_002;
pub const A_ALL_GOOD: u64 = 230_003;
/// Updates and sign-ins
pub const A_UPKEEP: u64 = 230_004;
/// its line when nothing needs anything: up to date, nothing reported, loading
pub const A_UPKEEP_STATE: u64 = 230_005;
pub const A_MACHINES: u64 = 230_006;
pub const A_NO_MACHINES: u64 = 230_007;
pub const A_NEW_AGENTS: u64 = 230_008;
pub const A_NEW_FOOT: u64 = 230_009;
/// VEL-105 step 7: Fix all N, over Updates and sign-ins
pub const A_FIX_ALL: u64 = 230_010;
/// Check now, beside "Everything's up to date"
pub const A_CHECK: u64 = 230_011;
/// a part's fix button (or, while it runs, its progress): + its place among the parts that need something (up to 100)
pub const A_FIX0: u64 = 230_400;
/// a problem: + its place (up to 100)
pub const A_PROBLEM0: u64 = 230_100;
/// a part that needs something: + its place (up to 100)
pub const A_NEED0: u64 = 230_200;
/// a new agent: + its place (up to 8)
pub const A_AGENT0: u64 = 230_300;
/// a machine's nodes: + 200 × its place (up to 40) + one of the M_ offsets
pub const A_MACHINE0: u64 = 231_000;
const PER_MACHINE: u64 = 200;
const MACHINES_MAX: usize = 40;
pub const M_ROW: u64 = 0;
pub const M_TERMINAL: u64 = 1;
pub const M_RUNS: u64 = 2;
pub const M_RULES: u64 = 3;
pub const M_USAGE: u64 = 4;
pub const M_SHOW_ALL: u64 = 5;
/// the rules' footer, or why there are none
pub const M_RULES_WORDS: u64 = 6;
/// What it runs when there's nothing to list: not reported, loading
pub const M_PARTS_WORDS: u64 = 7;
/// the machine's whole card
pub const M_CARD: u64 = 8;
/// a node's line: + its place (up to 10)
pub const M_NODE0: u64 = 10;
/// a session's row: + its place (up to 60)
pub const M_SESSION0: u64 = 20;
/// a part's row: + its place (up to 60)
pub const M_PART0: u64 = 80;
/// a permission list: + its place (5)
pub const M_LIST0: u64 = 140;
/// a rule: + its place across the lists (up to 50)
pub const M_RULE0: u64 = 150;
const A_END: u64 = 240_000;

/// a machine's node id
pub fn machine_node(place: usize, offset: u64) -> u64 {
    A_MACHINE0 + PER_MACHINE * place as u64 + offset
}

/// the lists' keys in settings.json, as Swift's identifiers have them (`permissions-<key>`)
const LIST_KEYS: [&str; 5] = ["permissions.allow", "permissions.ask", "permissions.deny", "autoMode.allow", "autoMode.environment"];

/// What Machines asks of the window it's in.
#[derive(Clone, Debug, PartialEq)]
pub enum MachinesEvent {
    /// a failed run's thread, or the thread a new agent was spawned in
    OpenThread { thread: String },
    /// Open terminal on a machine whose node takes terminals (owners only)
    OpenTerminal { machine: String },
    /// a Settings item: machines' keys (Privacy & Security), or keep awake (Machines)
    OpenSettings { item: String },
    /// VEL-105 step 7: a credential's Add: the store sheet on its extension's form (`Root::want_credential_form`)
    AddCredential { form: next_board::ext_forms::ExtensionForm },
    /// something to say in the window's status line: a form its machine hasn't described yet, a fix that couldn't start
    Notice { words: String },
    /// a row menu's link: a failed run, its agent (menu.rs)
    OpenLink { link: String },
    /// ← (h) on a row: the keys go back to the sidebar
    Left,
}

/// A machine's disclosure: What it runs, or Permissions.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Fold {
    Runs,
    Rules,
}

/// A row that does something, where the keys can be.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Stop {
    /// by its id
    Problem(String),
    /// by its name, each of these
    Machine(String),
    ShowAll(String),
    Terminal(String),
    Fold(String, Fold),
    /// by its place in New agents
    Agent(usize),
    /// VEL-105 step 7: Fix all N; a part's fix, by its row's key ("mac-m4/harness/claude"); Check now
    FixAll,
    Fix(String),
    CheckNow,
}

/// What the screen shows, read from the board (`reload`).
#[derive(Clone, Debug, Default)]
pub struct Shown {
    /// core's status has been read (Swift's `status != nil`): All good, or No machine has checked in, can be said
    pub loaded: bool,
    /// core's time, else this Mac's
    pub now: i64,
    pub problems: Vec<Problem>,
    pub machines: Vec<MachineNodes>,
    /// None: not read yet
    pub health: Option<Vec<pb::Health>>,
    pub upkeep: Vec<Need>,
    pub arrivals: Vec<pb::TelemetryEvent>,
    /// you own the workspace: Open terminal is yours
    pub owner: bool,
    /// VEL-105 step 7: who you are, and whether you're the workspace's owner or an admin (updates and restarts are
    /// theirs); each fix's words by its row's key; Check now under way
    pub me: String,
    pub owns: bool,
    pub progress: HashMap<String, Progress>,
    pub checking: bool,
}

impl Shown {
    /// What Fix all does: each part you may fix that isn't a form (someone fills that in) and isn't being fixed now
    /// (UpkeepSection.mine).
    pub fn mine(&self) -> Vec<&Need> {
        self.upkeep
            .iter()
            .filter(|n| !n.is_form() && n.can_fix(&self.me, self.owns) && !self.progress.get(&n.id()).is_some_and(|p| p.running))
            .collect()
    }
}

fn now_of(b: &dyn Board) -> i64 {
    b.workspace_status().and_then(|s| s.time.as_option().map(|t| t.seconds)).unwrap_or_else(|| jiff::Timestamp::now().as_second())
}

fn problems_of(b: &dyn Board) -> Vec<Problem> {
    problems(&b.nodes(), &b.recent_runs(), &b.machine_keys(), now_of(b))
}

/// Everything Machines shows, from the board as it is now.
pub fn read(b: &dyn Board) -> Shown {
    let nodes = b.nodes();
    let now = now_of(b);
    let health = b.health();
    Shown {
        loaded: b.workspace_status().is_some(),
        now,
        problems: problems(&nodes, &b.recent_runs(), &b.machine_keys(), now),
        machines: machines(&nodes),
        upkeep: health.as_deref().map(upkeep).unwrap_or_default(),
        health,
        arrivals: b.telemetry_events("agents", NEW_AGENT_DAYS).map(|e| arrivals(&e)).unwrap_or_default(),
        owner: b.profile().is_some_and(|m| m.role == pb::member::Role::ROLE_OWNER),
        me: b.me(),
        owns: b.owns_workspace() == Some(true),
        progress: b.fix_progress(),
        checking: b.checking_health(),
    }
}

/// Whether anything's wrong with the machines: the sidebar's red on Machines.
pub fn needs_attention(board: &SharedBoard) -> bool {
    !problems_of(&*board.borrow()).is_empty()
}

/// The sidebar's count, as Swift's badge: what's wrong now, failed runs only if newer than `seen_at` (when you last
/// looked at Machines, in seconds).
pub fn badge_of(board: &SharedBoard, seen_at: i64) -> usize {
    badge(&problems_of(&*board.borrow()), seen_at)
}

pub struct MachinesView {
    board: SharedBoard,
    pub shown: Shown,
    pub at: Option<Stop>,
    /// the disclosures open, by machine
    pub open: HashSet<(String, Fold)>,
    /// machines whose sessions all show (Show all)
    pub all_usage: HashSet<String>,
    focus: FocusHandle,
    rects: Rects,
    scroll: ScrollHandle,
    /// the row with the keys moved: the next render scrolls it into view
    reveal: bool,
    /// VEL-105 step 7: a row's menu, open where it was right-clicked, from the panel's corner (menu.rs)
    pub menu: Option<(Stop, gpui::Point<gpui::Pixels>)>,
}

/// The screen, on the board's machines.
pub fn view(board: SharedBoard, cx: &mut App) -> Entity<MachinesView> {
    cx.new(|cx| MachinesView::new(board, cx))
}

impl EventEmitter<MachinesEvent> for MachinesView {}

impl MachinesView {
    pub fn new(board: SharedBoard, cx: &mut Context<Self>) -> MachinesView {
        let shown = read(&*board.borrow());
        MachinesView {
            board,
            shown,
            at: None,
            open: HashSet::new(),
            all_usage: HashSet::new(),
            focus: cx.focus_handle(),
            rects: Rects::default(),
            scroll: ScrollHandle::new(),
            reveal: false,
            menu: None,
        }
    }

    /// Reads the machines again from the board. The keys stay on their row while it's still there.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        self.shown = read(&*self.board.borrow());
        if let Some(at) = &self.at
            && !self.stops().contains(at)
        {
            self.at = self.stops().into_iter().next();
        }
        // a menu whose row went closes
        if self.menu.as_ref().is_some_and(|(s, _)| !self.stops().contains(s)) {
            self.menu = None;
        }
        cx.notify();
    }

    /// The rows that do something, in order.
    pub fn stops(&self) -> Vec<Stop> {
        let s = &self.shown;
        let mut out: Vec<Stop> = s.problems.iter().take(100).map(|p| Stop::Problem(p.id.clone())).collect();
        // VEL-105 step 7: Fix all, each fix you may do, or Check now
        if s.mine().len() > 1 {
            out.push(Stop::FixAll);
        }
        out.extend(s.upkeep.iter().take(100).filter(|n| n.can_fix(&s.me, s.owns)).map(|n| Stop::Fix(n.id())));
        if s.upkeep.is_empty() && s.health.is_some() {
            out.push(Stop::CheckNow);
        }
        for m in s.machines.iter().take(MACHINES_MAX) {
            let name = &m.machine;
            out.push(Stop::Machine(name.clone()));
            if m.usage().len() > USAGE_FIRST {
                out.push(Stop::ShowAll(name.clone()));
            }
            if s.owner {
                out.push(Stop::Terminal(name.clone()));
            }
            out.push(Stop::Fold(name.clone(), Fold::Runs));
            out.push(Stop::Fold(name.clone(), Fold::Rules));
        }
        out.extend((0..s.arrivals.len()).map(Stop::Agent));
        out
    }

    fn place(&self, machine: &str) -> Option<usize> {
        self.shown.machines.iter().take(MACHINES_MAX).position(|m| m.machine == machine)
    }

    /// a row's node id
    pub fn node_of(&self, stop: &Stop) -> Option<u64> {
        Some(match stop {
            Stop::Problem(id) => A_PROBLEM0 + self.shown.problems.iter().position(|p| &p.id == id)? as u64,
            Stop::Machine(m) => machine_node(self.place(m)?, M_ROW),
            Stop::ShowAll(m) => machine_node(self.place(m)?, M_SHOW_ALL),
            Stop::Terminal(m) => machine_node(self.place(m)?, M_TERMINAL),
            Stop::Fold(m, Fold::Runs) => machine_node(self.place(m)?, M_RUNS),
            Stop::Fold(m, Fold::Rules) => machine_node(self.place(m)?, M_RULES),
            Stop::Agent(i) => A_AGENT0 + *i as u64,
            Stop::FixAll => A_FIX_ALL,
            Stop::Fix(key) => A_FIX0 + self.shown.upkeep.iter().take(100).position(|n| &n.id() == key)? as u64,
            Stop::CheckNow => A_CHECK,
        })
    }

    pub fn is_open(&self, machine: &str, fold: Fold) -> bool {
        self.open.contains(&(machine.to_string(), fold))
    }

    fn set_open(&mut self, machine: &str, fold: Fold, open: bool) {
        let key = (machine.to_string(), fold);
        if open {
            self.open.insert(key);
        } else {
            self.open.remove(&key);
        }
    }

    /// Does what a row does: a problem goes where it's about, a machine's row opens its keep-awake settings, Show all
    /// shows its sessions, Open terminal asks for one, a disclosure opens or closes, a new agent opens its thread.
    pub fn press(&mut self, stop: &Stop, cx: &mut Context<Self>) {
        match stop {
            Stop::Problem(id) => match self.shown.problems.iter().find(|p| &p.id == id).and_then(|p| p.route.clone()) {
                Some(Route::Thread(thread)) => cx.emit(MachinesEvent::OpenThread { thread }),
                Some(Route::Settings(item)) => cx.emit(MachinesEvent::OpenSettings { item }),
                Some(Route::Machine(m)) if self.place(&m).is_some() => {
                    self.at = Some(Stop::Machine(m));
                    self.reveal = true;
                }
                _ => {}
            },
            Stop::Machine(_) => cx.emit(MachinesEvent::OpenSettings { item: AWAKE_ITEM.into() }),
            Stop::ShowAll(m) => {
                if !self.all_usage.remove(m) {
                    self.all_usage.insert(m.clone());
                }
            }
            Stop::Terminal(m) => {
                if self.shown.machines.iter().any(|x| &x.machine == m && x.takes_terminals()) {
                    cx.emit(MachinesEvent::OpenTerminal { machine: m.clone() });
                }
            }
            Stop::Fold(m, f) => {
                let open = self.is_open(m, *f);
                self.set_open(m, *f, !open);
            }
            Stop::Agent(i) => {
                if let Some(t) = self.shown.arrivals.get(*i).and_then(|e| e.channel.as_option()) {
                    cx.emit(MachinesEvent::OpenThread { thread: t.id.clone() });
                }
            }
            Stop::FixAll => {
                let fixes: Vec<health_fix::Fix> = self.shown.mine().into_iter().map(Need::fix).collect();
                self.fix(fixes, cx);
            }
            Stop::Fix(key) => self.fix_one(key, cx),
            Stop::CheckNow => {
                if !self.shown.checking {
                    let done = self.board.borrow_mut().check_health();
                    if let Err(words) = done {
                        cx.emit(MachinesEvent::Notice { words });
                    }
                    self.reload(cx);
                }
            }
        }
        cx.notify();
    }

    /// VEL-105 step 7: a part's button (UpkeepRow.fix): a credential opens its form, or says its machine hasn't said
    /// what it is yet; the rest starts its fix, unless it's running.
    fn fix_one(&mut self, key: &str, cx: &mut Context<Self>) {
        let Some(n) = self.shown.upkeep.iter().find(|n| n.id() == key).cloned() else { return };
        if !n.can_fix(&self.shown.me, self.shown.owns) || self.shown.progress.get(key).is_some_and(|p| p.running) {
            return;
        }
        if n.is_form() {
            let forms = self.board.borrow().extension_forms();
            let form = n.form_of().and_then(|(ext, id)| next_board::ext_forms::find(&forms, ext, id, Some(n.machine.as_str())).cloned());
            match form {
                Some(form) => cx.emit(MachinesEvent::AddCredential { form }),
                None => cx.emit(MachinesEvent::Notice { words: health_fix::form_not_said(&n.machine, &n.title()) }),
            }
            return;
        }
        self.fix(vec![n.fix()], cx);
    }

    /// Starts these fixes on the board (UpkeepModel.start): their rows say what they're doing at once.
    fn fix(&mut self, fixes: Vec<health_fix::Fix>, cx: &mut Context<Self>) {
        if fixes.is_empty() {
            return;
        }
        let done = self.board.borrow_mut().fix_health(fixes);
        if let Err(words) = done {
            cx.emit(MachinesEvent::Notice { words });
        }
        self.reload(cx);
    }

    /// The keys on a machine's row, scrolled into view (a reference to it: Open a Reference… on a post). False: no
    /// machine of that name here.
    pub fn point_at(&mut self, machine: &str, cx: &mut Context<Self>) -> bool {
        if self.place(machine).is_none() {
            return false;
        }
        self.at = Some(Stop::Machine(machine.to_string()));
        self.reveal = true;
        cx.notify();
        true
    }

    /// The keys to Machines itself, on its first row if none has them.
    pub fn take_keys(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.at.is_none() {
            self.at = self.stops().into_iter().next();
        }
        window.focus(&self.focus);
        cx.notify();
    }

    /// whether Machines has the keys
    pub fn has_keys(&self, window: &Window, _cx: &App) -> bool {
        self.focus.is_focused(window)
    }

    /// keys.toml's actions Machines does: Reload reads it again. False: not Machines'.
    pub fn run(&mut self, id: &str, _window: &mut Window, cx: &mut Context<Self>) -> bool {
        match id {
            "view.refresh" | "view.force_reload" => self.reload(cx),
            _ => return false,
        }
        true
    }

    fn step(&mut self, by: i32) -> bool {
        let stops = self.stops();
        if stops.is_empty() {
            return false;
        }
        let ix = self.at.as_ref().and_then(|a| stops.iter().position(|s| s == a));
        let next = match ix {
            None => 0,
            Some(i) => {
                let j = i as i32 + by;
                if j < 0 || j >= stops.len() as i32 {
                    return true; // at an end: stays, and the key is still Machines'
                }
                j as usize
            }
        };
        self.at = Some(stops[next].clone());
        self.reveal = true;
        true
    }

    fn on_key(&mut self, e: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let k = &e.keystroke;
        // Esc closes a row's menu first (menu.rs)
        if self.menu.is_some() && k.key == "escape" {
            self.menu = None;
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if k.modifiers.number_of_modifiers() != 0 {
            return;
        }
        let fold = match &self.at {
            Some(Stop::Fold(m, f)) => Some((m.clone(), *f)),
            _ => None,
        };
        let done = match k.key.as_str() {
            "up" | "k" => self.step(-1),
            "down" | "j" => self.step(1),
            "enter" | "space" => match self.at.clone() {
                Some(s) => {
                    self.press(&s, cx);
                    true
                }
                None => self.step(1),
            },
            "right" | "l" => match fold {
                Some((m, f)) => {
                    self.set_open(&m, f, true);
                    true
                }
                None => false,
            },
            "left" | "h" => {
                match fold.filter(|(m, f)| self.is_open(m, *f)) {
                    Some((m, f)) => self.set_open(&m, f, false),
                    None => cx.emit(MachinesEvent::Left),
                }
                true
            }
            _ => false,
        };
        if done {
            cx.stop_propagation();
            cx.notify();
        }
    }

    /// Scrolls the row with the keys into view, from where it was drawn last; the first row, to the top, so the
    /// page's title and its section's heading show with it.
    fn scroll_to_at(&mut self) {
        let Some(id) = self.at.as_ref().and_then(|a| self.node_of(a)) else { return };
        let Some(r) = self.rects.borrow().get(&id).copied() else { return };
        let b = self.scroll.bounds();
        let mut off = self.scroll.offset();
        if self.stops().first() == self.at.as_ref() {
            self.scroll.set_offset(point(off.x, px(0.)));
            return;
        }
        let pad = px(8.);
        if r.bottom() + pad > b.bottom() {
            off.y -= r.bottom() + pad - b.bottom();
        }
        if r.top() - pad < b.top() {
            off.y += b.top() - (r.top() - pad);
        }
        let max = self.scroll.max_offset().height;
        off.y = off.y.min(px(0.)).max(-max);
        self.scroll.set_offset(point(off.x, off.y));
    }
}

impl MachinesView {
    /// The keys that work here now, for the window's hints bar (MB-1254).
    pub fn key_hints<'k>(&self, keys: &'k next_actions::Keys) -> Hints<'k> {
        let h = Hints::new("Machines", keys);
        if self.menu.is_some() {
            return h.key(&["escape"], "Close");
        }
        let h = h.key(&["down", "up"], "Move");
        let Some(at) = &self.at else { return h };
        match at {
            Stop::Fold(m, f) if self.is_open(m, *f) => h.key(&["left"], "Fold"),
            Stop::Fold(..) => h.key(&["right"], "Unfold"),
            Stop::Problem(_) | Stop::Agent(_) => h.key(&["enter"], "Open"),
            Stop::Machine(_) => h.key(&["enter"], "Keep-awake settings"),
            Stop::ShowAll(m) => h.key(&["enter"], if self.all_usage.contains(m) { "Show less" } else { "Show all" }),
            Stop::Terminal(_) => h.key(&["enter"], "Open a terminal"),
            Stop::FixAll => h.key_said(&["enter"], "Fix all"),
            Stop::Fix(_) => h.key_said(&["enter"], "Fix"),
            Stop::CheckNow => h.key(&["enter"], "Check now"),
        }
    }
}

/// Whether a key is Machines' own while it has the keys, so the window lets it through: ↑↓ ↩ Space ← → and j k h l.
pub fn owns(ks: &gpui::Keystroke, v: &MachinesView, window: &Window, cx: &App) -> bool {
    v.has_keys(window, cx)
        && ks.modifiers.number_of_modifiers() == 0
        && matches!(ks.key.as_str(), "up" | "down" | "enter" | "space" | "left" | "right" | "j" | "k" | "h" | "l")
}

// ---- drawing

fn alpha(c: Rgba, a: f32) -> Rgba {
    Rgba { a: c.a * a, ..c }
}

fn tone(p: &Palette, t: Tone) -> Rgba {
    match t {
        Tone::Alert => p.alert,
        Tone::Warm => p.warm,
        Tone::Dim => p.dim,
        Tone::Done => p.done,
    }
}

/// A section of the inset list (ThreadListView.swift:729's `Section("Status")`): its header as AppKit draws one, bold and
/// in the secondary colour, in the title's own case, then its rows.
fn heading(p: &Palette, rects: &Rects, node: u64, title: &str) -> Div {
    div()
        .relative()
        .flex()
        .flex_col()
        .gap(pt(Space::XS))
        .child(track(rects, node))
        .child(div().px(pt(Shell::ROW_INSET)).typed(TypeStyle::Caption, p).font_weight(FontWeight::BOLD).text_color(p.dim).child(title.to_string()))
        .child(rule(p))
}

/// the inset list's line (mac-machines-*.png): under a section's header, and under each of its rows, from the row's
/// inset to its end, in the text's colour this faint (NSColor.separatorColor), as the Inbox panel's
fn rule(p: &Palette) -> Div {
    div().mx(pt(Shell::ROW_INSET)).h(px(1.)).bg(alpha(p.text, SEPARATOR))
}

/// a separator's strength over the text's colour (list_panels.rs's SEPARATOR)
const SEPARATOR: f32 = 0.1;

/// what stands where a fix's button was while it runs: Swift's MarkLoader (Next has no loader yet), still
const RUNNING: &str = "arrow.triangle.2.circlepath";

/// A section's rows: on the list itself, no card behind them (`.listStyle(.inset)`).
fn card(_p: &Palette) -> Div {
    div().flex().flex_col()
}

/// MachineDot (Nodes.swift:321): green online, red not, `size` points across.
fn dot(p: &Palette, online: bool, size: f32) -> Div {
    div().flex_none().mt(pt(5.)).size(pt(size)).rounded_full().bg(if online { p.done } else { p.alert })
}

/// a line inside a card that isn't a row of its own: indented under the machine's name, past its dot
fn line(rects: &Rects, node: u64, indent: f32) -> Div {
    div()
        .relative()
        .flex()
        .items_start()
        .gap(pt(Space::S))
        .pl(pt(Shell::ROW_INSET + indent * 16.))
        .pr(pt(Shell::ROW_INSET))
        .py(pt(2.))
        .child(track(rects, node))
}

impl MachinesView {
    /// A row that can have the keys: picked, it's lit; a click picks it and does it.
    fn row(&self, key: SharedString, node: u64, stop: Option<Stop>, keys_here: bool, p: &Palette, cx: &mut Context<Self>) -> Stateful<Div> {
        let on = keys_here && stop.is_some() && self.at == stop;
        let mut d = div()
            .id(key)
            .relative()
            .flex()
            .items_start()
            .gap(pt(Space::M))
            .px(pt(Shell::ROW_INSET))
            .py(pt(Space::XS))
            .rounded(pt(Radius::CONTROL))
            // picked, the accent at a chip's opacity, as a list's picked row while it has the keys (PaneBackdrop.swift:103)
            .when(on, |d| d.bg(alpha(p.accent, Fill::CHIP)))
            .child(track(&self.rects, node));
        if let Some(s) = stop {
            // VEL-105 step 7: its menu where it's right-clicked, when it has one (menu.rs)
            let m = s.clone();
            d = d
                .cursor_pointer()
                .on_click(cx.listener(move |v, _, window, cx| {
                    v.at = Some(s.clone());
                    window.focus(&v.focus);
                    v.press(&s, cx);
                }))
                .on_mouse_down(gpui::MouseButton::Right, cx.listener(move |v, e: &gpui::MouseDownEvent, window, cx| {
                    window.focus(&v.focus);
                    v.open_menu(m.clone(), e.position, cx);
                }));
        }
        d
    }

    fn status_el(&self, keys_here: bool, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let s = &self.shown;
        let title = if s.problems.is_empty() { "Status" } else { "Needs attention" };
        let mut c = card(p);
        if s.problems.is_empty() && s.loaded {
            let n = s.machines.len();
            c = c.child(
                line(&self.rects, A_ALL_GOOD, 0.)
                    .py(pt(Space::XS))
                    .items_center()
                    .typed(TypeStyle::Body, p)
                    .text_color(if n == 0 { p.dim } else { p.done })
                    .child(icon(if n == 0 { "circle.dashed" } else { "checkmark.circle.fill" }).color(if n == 0 { p.dim } else { p.done }))
                    .child(all_good(n)),
            );
            c = c.child(rule(p));
        }
        for (i, pr) in s.problems.iter().enumerate().take(100) {
            let stop = Stop::Problem(pr.id.clone());
            c = c.child(
                self.row(format!("machines-problem-{i}").into(), A_PROBLEM0 + i as u64, Some(stop), keys_here, p, cx)
                    // MachineProblemRow (MachineHealth.swift:106): its symbol in red, 24 wide, the title, the detail in callout
                    .child(div().flex_none().w(pt(24.)).flex().justify_center().child(icon(pr.icon()).weight(FontWeight::SEMIBOLD).color(p.alert)))
                    .child(
                        div()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .gap(pt(2.))
                            .child(div().typed(TypeStyle::Body, p).font_weight(FontWeight::SEMIBOLD).text_color(p.text).child(pr.title.clone()))
                            .when(!pr.detail.is_empty(), |d| d.child(div().typed(TypeStyle::Callout, p).text_color(p.dim).line_clamp(3).child(pr.detail.clone()))),
                    ),
            );
            c = c.child(rule(p));
        }
        let show_card = !s.problems.is_empty() || s.loaded;
        heading(p, &self.rects, A_STATUS, title).when(show_card, |d| d.child(c)).into_any_element()
    }

    /// Updates and sign-ins (UpkeepSection): Fix all N in its header when more than one is yours; each part that needs
    /// something with its fix, its words while that runs, or whose it is; with nothing to do, how they are and Check now.
    fn upkeep_el(&self, keys_here: bool, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let s = &self.shown;
        let picked = |stop: Stop| keys_here && self.at.as_ref() == Some(&stop);
        let mut c = card(p);
        if s.upkeep.is_empty() {
            let (words, color) = match &s.health {
                None => ("Loading…", p.dim),
                Some(h) if h.is_empty() => ("No machine has reported its parts yet", p.dim),
                Some(_) => ("Everything's up to date", p.done),
            };
            let mut row = line(&self.rects, A_UPKEEP_STATE, 0.).py(pt(Space::XS)).items_center().typed(TypeStyle::Body, p).text_color(color).child(div().flex_1().child(words));
            // Check now: a bare text action, blue (MB-803); while it runs, the mark in its place
            if s.health.is_some() {
                let on = picked(Stop::CheckNow);
                row = row.child(
                    div()
                        .id("upkeep-check")
                        .relative()
                        .flex_none()
                        .child(track(&self.rects, A_CHECK))
                        .px(pt(Space::XS))
                        .rounded(pt(Radius::CONTROL))
                        .when(on, |d| d.bg(alpha(p.accent, Fill::CHIP)))
                        .when(s.checking, |d| d.child(icon(RUNNING).size(TypeStyle::Caption.size()).color(p.dim)))
                        .when(!s.checking, |d| {
                            d.cursor_pointer().text_color(p.accent).child(health_fix::CHECK_NOW).on_click(cx.listener(|v, _, window, cx| {
                                v.at = Some(Stop::CheckNow);
                                window.focus(&v.focus);
                                v.press(&Stop::CheckNow, cx);
                            }))
                        }),
                );
            }
            c = c.child(row);
            c = c.child(rule(p));
        }
        for (i, n) in s.upkeep.iter().enumerate().take(100) {
            let key = n.id();
            let progress = s.progress.get(&key);
            let running = progress.is_some_and(|x| x.running);
            let may = n.can_fix(&s.me, s.owns);
            let stop = Stop::Fix(key.clone());
            let on = may && picked(stop.clone());
            // its line, or what its fix says now: in red once it's failed
            let words = progress.map(|x| x.words.clone()).unwrap_or_else(|| n.line());
            let words_color = if progress.is_some_and(|x| x.failed) { p.alert } else { p.dim };
            let right: Option<AnyElement> = if may {
                let b = div().id(("upkeep-fix", i)).relative().flex_none().child(track(&self.rects, A_FIX0 + i as u64));
                Some(if running {
                    b.child(icon(RUNNING).size(TypeStyle::Caption.size()).color(p.dim)).into_any_element()
                } else {
                    // a bordered small button (`.buttonStyle(.bordered).controlSize(.small)`)
                    b.px(rems(0.6))
                        .py(rems(0.15))
                        .rounded(rems(0.4))
                        .border_1()
                        .border_color(p.edge)
                        .cursor_pointer()
                        .typed(TypeStyle::Callout, p)
                        .text_color(p.text)
                        .child(n.verb())
                        .on_click(cx.listener(move |v, _, window, cx| {
                            v.at = Some(stop.clone());
                            window.focus(&v.focus);
                            v.press(&stop, cx);
                        }))
                        .into_any_element()
                })
            } else {
                n.mark().map(|m| {
                    let color = if m == "Failing" { p.alert } else { p.accent };
                    div().flex_none().typed(TypeStyle::Caption, p).font_weight(FontWeight::SEMIBOLD).text_color(color).child(m).into_any_element()
                })
            };
            c = c.child(
                line(&self.rects, A_NEED0 + i as u64, 0.)
                    .py(pt(Space::XS))
                    .items_center()
                    .rounded(pt(Radius::CONTROL))
                    .when(on, |d| d.bg(alpha(p.accent, Fill::CHIP)))
                    // its kind's symbol, 28 wide, in the secondary colour
                    .child(div().flex_none().w(pt(28.)).flex().justify_center().child(icon(part_icon(&n.part.kind)).color(p.dim)))
                    .child(
                        div()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .gap(rems(0.1))
                            .child(div().typed(TypeStyle::Body, p).font_weight(FontWeight::SEMIBOLD).text_color(p.text).child(n.title()))
                            .child(div().typed(TypeStyle::Subheadline, p).text_color(words_color).line_clamp(2).child(words)),
                    )
                    .children(right),
            );
            c = c.child(rule(p));
        }
        // the header: its title, and Fix all N on the right (a text action, blue)
        let mine = s.mine().len();
        let fix_all = (mine > 1).then(|| {
            div()
                .id("upkeep-fix-all")
                .relative()
                .flex_none()
                .child(track(&self.rects, A_FIX_ALL))
                .px(pt(Space::XS))
                .rounded(pt(Radius::CONTROL))
                .when(picked(Stop::FixAll), |d| d.bg(alpha(p.accent, Fill::CHIP)))
                .cursor_pointer()
                .typed(TypeStyle::Subheadline, p)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(p.accent)
                .child(health_fix::fix_all(mine))
                .on_click(cx.listener(|v, _, window, cx| {
                    v.at = Some(Stop::FixAll);
                    window.focus(&v.focus);
                    v.press(&Stop::FixAll, cx);
                }))
        });
        div()
            .relative()
            .flex()
            .flex_col()
            .gap(pt(Space::XS))
            .child(track(&self.rects, A_UPKEEP))
            .child(
                div()
                    .flex()
                    .items_center()
                    .px(pt(Shell::ROW_INSET))
                    .child(div().flex_1().typed(TypeStyle::Caption, p).font_weight(FontWeight::BOLD).text_color(p.dim).child("Updates and sign-ins"))
                    .children(fix_all),
            )
            .child(rule(p))
            .child(c)
            .into_any_element()
    }

    fn machine_el(&self, place: usize, m: &MachineNodes, keys_here: bool, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let s = &self.shown;
        let name = m.machine.clone();
        let n = |off: u64| machine_node(place, off);
        let mut c = card(p).relative().child(track(&self.rects, n(M_CARD)));
        // the machine: online or not, its awake mark; with a Python node, its line and disk
        let awake = m.online() && m.settings_node().and_then(|x| x.awake.as_option()).is_some_and(|a| a.holding);
        let mut who = div().flex_1().flex().flex_col().gap(rems(0.1)).child(
            div()
                .flex()
                .items_center()
                .gap(rems(0.4))
                .child(div().typed(TypeStyle::Body, p).font_weight(FontWeight::SEMIBOLD).text_color(p.text).child(name.clone()))
                .when(awake, |d| d.child(icon("sun.max.fill").size(12.).color(p.warm))),
        );
        if let Some(l) = m.python_line(s.now) {
            who = who.child(div().typed(TypeStyle::Caption, p).text_color(p.dim).child(l));
        }
        c = c.child(
            self.row(format!("machines-{place}-row").into(), n(M_ROW), Some(Stop::Machine(name.clone())), keys_here, p, cx)
                .child(dot(p, m.online(), 9.))
                .child(who)
                .children(m.disk().map(|(d, low)| div().flex_none().typed(TypeStyle::Caption, p).text_color(if low { p.alert } else { p.dim }).child(d))),
        );
        if m.shows_nodes() {
            for (i, node) in m.nodes.iter().enumerate().take(10) {
                c = c.child(
                    line(&self.rects, n(M_NODE0 + i as u64), 1.15)
                        .child(dot(p, node.online, 7.))
                        .child(div().flex_none().typed(TypeStyle::Caption, p).font_weight(FontWeight::MEDIUM).text_color(p.text).child(node_title(node)))
                        .child(div().flex_1().typed(TypeStyle::Caption, p).text_color(p.dim).child(node_line(node, m, s.now))),
                );
            }
        }
        // what its agents use
        let usage = m.usage();
        if !usage.is_empty() {
            c = c.child(line(&self.rects, n(M_USAGE), 1.15).typed(TypeStyle::Caption, p).font_weight(FontWeight::MEDIUM).text_color(p.dim).child(usage_header(&usage)));
            let all = self.all_usage.contains(&name);
            for (i, u) in usage.iter().enumerate().take(if all { 60 } else { USAGE_FIRST }) {
                c = c.child(
                    line(&self.rects, n(M_SESSION0 + i as u64), 1.15)
                        .child(
                            div()
                                .flex_1()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .typed(TypeStyle::Body, p)
                                        .text_color(if u.agent { p.text } else { p.dim })
                                        .when(u.agent, |d| d.font_weight(FontWeight::MEDIUM))
                                        .child(session_name(u)),
                                )
                                .when(!session_detail(u).is_empty(), |d| d.child(div().typed(TypeStyle::Caption, p).text_color(p.dim).child(session_detail(u)))),
                        )
                        .child(div().flex_none().typed(TypeStyle::Body, p).text_color(p.text).child(u.ram_mb.map(size).unwrap_or_else(|| "–".into()))),
                );
            }
            if usage.len() > USAGE_FIRST {
                let words = if all { "Show fewer".to_string() } else { format!("Show all {}", usage.len()) };
                c = c.child(
                    self.row(format!("machines-{place}-all").into(), n(M_SHOW_ALL), Some(Stop::ShowAll(name.clone())), keys_here, p, cx)
                        .pl(rems(1.75))
                        .child(div().typed(TypeStyle::Caption, p).text_color(p.accent).child(words)),
                );
            }
        }
        // the machine, its nodes and what its agents use are one row of the list: its line under them all
        c = c.child(rule(p));
        // a shell there: owners only
        if s.owner {
            let takes = m.takes_terminals();
            let caption = if takes {
                format!("A shell on {name}, sealed between this device and it.")
            } else {
                format!("{name}'s node doesn't take terminals yet: it needs the Rust node on the stream.")
            };
            c = c.child(
                self.row(format!("machines-{place}-terminal").into(), n(M_TERMINAL), Some(Stop::Terminal(name.clone())), keys_here, p, cx).child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(rems(0.3))
                        .child(
                            div()
                                .flex_none()
                                .px(rems(0.7))
                                .py(rems(0.2))
                                .rounded(rems(0.4))
                                .border_1()
                                .border_color(p.edge)
                                .typed(TypeStyle::Body, p)
                                .text_color(if takes { p.text } else { p.dim })
                                .child("› Open terminal"),
                        )
                        .child(div().typed(TypeStyle::Caption, p).text_color(p.dim).child(caption)),
                ),
            );
            c = c.child(rule(p));
        }
        // What it runs, and Permissions
        for (fold, title, off) in [(Fold::Runs, "What it runs", M_RUNS), (Fold::Rules, "Permissions", M_RULES)] {
            let open = self.is_open(&name, fold);
            c = c.child(
                self.row(format!("machines-{place}-{title}").into(), n(off), Some(Stop::Fold(name.clone(), fold)), keys_here, p, cx)
                    // a DisclosureGroup in callout (ThreadListView.swift:766): its chevron, then its name
                    .items_center()
                    .child(div().flex_none().w(pt(12.)).flex().justify_center().child(icon(if open { "chevron.down" } else { "chevron.right" }).size(TypeStyle::Caption2.size()).weight(FontWeight::SEMIBOLD).color(p.dim)))
                    .child(div().typed(TypeStyle::Callout, p).text_color(p.text).child(title)),
            );
            if open {
                c = c.child(match fold {
                    Fold::Runs => self.parts_el(place, &name, p),
                    Fold::Rules => self.rules_el(place, &name, p),
                });
            }
            c = c.child(rule(p));
        }
        c.into_any_element()
    }

    fn parts_el(&self, place: usize, machine: &str, p: &Palette) -> AnyElement {
        let n = |off: u64| machine_node(place, off);
        let parts: Vec<pb::health::Part> = self
            .shown
            .health
            .iter()
            .flatten()
            .find(|h| h.machine.as_option().is_some_and(|m| m.name == machine))
            .map(|h| h.parts.clone())
            .unwrap_or_default();
        let mut col = div().flex().flex_col().gap(rems(0.2)).pb(rems(0.3));
        if parts.is_empty() {
            let words = if self.shown.health.is_some() { format!("{machine} hasn't reported what it runs yet.") } else { "Loading…".into() };
            return col.child(line(&self.rects, n(M_PARTS_WORDS), 1.4).typed(TypeStyle::Body, p).text_color(p.dim).child(words)).into_any_element();
        }
        let mut k = 0u64;
        for (title, rows) in parts_by_kind(&parts) {
            col = col.child(div().pl(rems(2.0)).pt(rems(0.2)).typed(TypeStyle::Caption, p).font_weight(FontWeight::SEMIBOLD).text_color(p.dim).child(title));
            for (part, under) in rows {
                if k >= 60 {
                    break;
                }
                let (words, t) = part_status(&part);
                col = col.child(
                    line(&self.rects, n(M_PART0 + k), if under { 2.4 } else { 1.4 })
                        .child(
                            div()
                                .flex_1()
                                .flex()
                                .flex_col()
                                .child(div().typed(TypeStyle::Body, p).text_color(p.text).child(part.name.clone().unwrap_or_else(|| part.id.clone())))
                                .children(part_detail(&part).map(|d| div().typed(TypeStyle::Caption, p).text_color(p.dim).child(d))),
                        )
                        .child(div().flex_none().typed(TypeStyle::Caption, p).font_weight(FontWeight::SEMIBOLD).text_color(tone(p, t)).child(words)),
                );
                k += 1;
            }
        }
        col.into_any_element()
    }

    fn rules_el(&self, place: usize, machine: &str, p: &Palette) -> AnyElement {
        let n = |off: u64| machine_node(place, off);
        let rules = self.board.borrow().permission_rules(machine);
        let mut col = div().flex().flex_col().gap(rems(0.3)).pb(rems(0.3));
        if let Some(Rules::Lists(l)) = &rules {
            let mut r = 0u64;
            for (i, (title, list)) in rule_lists(l).into_iter().enumerate() {
                let mut g = div().relative().flex().flex_col().gap(rems(0.1)).pl(rems(2.0)).pr(rems(0.6)).child(track(&self.rects, n(M_LIST0 + i as u64)));
                g = g.child(div().typed(TypeStyle::Caption, p).font_weight(FontWeight::SEMIBOLD).text_color(p.dim).child(title));
                if list.is_empty() {
                    g = g.child(div().typed(TypeStyle::Body, p).text_color(alpha(p.dim, 0.7)).child("None"));
                }
                for rule in list {
                    let builtin = rule == "$defaults";
                    let mut el = div().relative().typed(TypeStyle::Body, p).text_color(if builtin { p.dim } else { p.text });
                    if !builtin {
                        el = el.font_family("Menlo");
                    }
                    if r < 50 {
                        el = el.child(track(&self.rects, n(M_RULE0 + r)));
                    }
                    g = g.child(el.child(rule_shown(&rule)));
                    r += 1;
                }
                col = col.child(g);
            }
        }
        let words = rules_words(machine, rules.as_ref()).unwrap_or_else(|| "Loading…".into());
        col.child(line(&self.rects, n(M_RULES_WORDS), 1.4).typed(TypeStyle::Caption, p).text_color(p.dim).child(words)).into_any_element()
    }

    fn agents_el(&self, keys_here: bool, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let s = &self.shown;
        if s.arrivals.is_empty() {
            return None;
        }
        let mut c = card(p);
        for (i, e) in s.arrivals.iter().enumerate() {
            let at = e.at.as_option().map(|t| t.seconds).unwrap_or(0);
            c = c.child(
                self.row(format!("machines-agent-{i}").into(), A_AGENT0 + i as u64, Some(Stop::Agent(i)), keys_here, p, cx)
                    // AgentEventRow (TelemetryView.swift:413): its symbol in the accent, 24 wide
                    .child(div().flex_none().w(pt(24.)).flex().justify_center().child(
                        icon(if e.what == pb::telemetry_event::What::WHAT_SPAWNED { "sparkles" } else { "person.crop.circle.badge.plus" }).color(p.accent),
                    ))
                    .child(
                        div()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .gap(rems(0.1))
                            .child(div().typed(TypeStyle::Body, p).font_weight(FontWeight::SEMIBOLD).text_color(p.text).child(agent_headline(e)))
                            .child(div().typed(TypeStyle::Subheadline, p).text_color(p.dim).line_clamp(2).child(agent_detail(e))),
                    )
                    .child(div().flex_none().mono(TypeStyle::Caption).text_color(p.dim).child(event_time(at, s.now))),
            );
            c = c.child(rule(p));
        }
        Some(
            heading(p, &self.rects, A_NEW_AGENTS, "New agents")
                .child(c)
                .child(
                    div()
                        .relative()
                        .typed(TypeStyle::Caption, p)
                        .text_color(p.dim)
                        .child(track(&self.rects, A_NEW_FOOT))
                        .child(format!("The last {NEW_AGENT_DAYS} days. Telemetry has every day.")),
                )
                .into_any_element(),
        )
    }
}

impl Focusable for MachinesView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for MachinesView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if std::mem::take(&mut self.reveal) {
            self.scroll_to_at();
        }
        forget(&self.rects, A_ROOT..A_END);
        a11y::request(window, cx);
        let p = palette(cx).clone();
        let keys_here = self.focus.is_focused(window);
        // the inset list across the panel, its sections one under another; its title is the panel's (ThreadListView.swift:787)
        let mut col = div().flex().flex_col().gap(pt(Space::L)).w_full().px(pt(Shell::ROW_INSET)).py(pt(Space::S));
        col = col.child(self.status_el(keys_here, &p, cx));
        col = col.child(self.upkeep_el(keys_here, &p, cx));
        let mut ms = heading(&p, &self.rects, A_MACHINES, "Machines");
        if self.shown.machines.is_empty() && self.shown.loaded {
            ms = ms.child(card(&p).child(line(&self.rects, A_NO_MACHINES, 0.).py(pt(Space::XS)).typed(TypeStyle::Body, &p).text_color(p.dim).child("No machine has checked in yet.")));
        }
        let machines = self.shown.machines.clone();
        for (place, m) in machines.iter().enumerate().take(MACHINES_MAX) {
            ms = ms.child(self.machine_el(place, m, keys_here, &p, cx));
        }
        col = col.child(ms);
        col = col.children(self.agents_el(keys_here, &p, cx));
        div()
            .id("machines")
            .relative()
            .size_full()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .child(track(&self.rects, A_ROOT))
            .child(div().id("machines-scroll").size_full().overflow_y_scroll().track_scroll(&self.scroll).flex().flex_col().items_center().child(col))
            .children(self.menu_el(cx))
    }
}

// ---- the accessibility tree

impl Screen for MachinesView {
    fn rects(&self) -> Rects {
        self.rects.clone()
    }

    fn focus(&self, window: &Window, _cx: &App) -> Option<NodeId> {
        if !self.focus.is_focused(window) {
            return None;
        }
        Some(NodeId(self.at.as_ref().and_then(|a| self.node_of(a)).unwrap_or(A_ROOT)))
    }

    fn fragment(&self, _cx: &App) -> Fragment {
        let rects = self.rects.borrow();
        let mut nodes: Vec<(NodeId, Node)> = vec![];
        let put = |nodes: &mut Vec<(NodeId, Node)>, id: u64, mut n: Node| -> Option<NodeId> {
            let b = rects.get(&id)?;
            n.set_bounds(arect(*b));
            nodes.push((NodeId(id), n));
            Some(NodeId(id))
        };
        let label = |role: Role, words: String| {
            let mut n = Node::new(role);
            n.set_label(words);
            n
        };
        let button = |words: String, picked: bool| {
            let mut n = Node::new(Role::Button);
            n.set_label(words);
            n.add_action(A11yAction::Click);
            if picked {
                n.set_selected(true);
            }
            n
        };
        let s = &self.shown;
        let picked = |stop: Stop| self.at.as_ref() == Some(&stop);
        let mut kids = vec![];

        // Status / Needs attention
        let mut sk = vec![];
        if s.problems.is_empty() && s.loaded {
            sk.extend(put(&mut nodes, A_ALL_GOOD, label(Role::Label, all_good(s.machines.len()))));
        }
        for (i, pr) in s.problems.iter().enumerate().take(100) {
            let mut b = button(pr.title.clone(), picked(Stop::Problem(pr.id.clone())));
            b.set_description(pr.detail.clone());
            if !pr.refs.is_empty() {
                b.add_action(A11yAction::ShowContextMenu);
            }
            b.set_author_id(format!("machine-problem-{}", pr.id));
            sk.extend(put(&mut nodes, A_PROBLEM0 + i as u64, b));
        }
        let mut g = label(Role::Group, if s.problems.is_empty() { "Status".into() } else { "Needs attention".into() });
        g.set_children(sk);
        kids.extend(put(&mut nodes, A_STATUS, g));

        // Updates and sign-ins: Fix all, each part with its fix (Swift's identifiers: upkeep-fix-all, upkeep-<action>-<part>)
        let mut uk = vec![];
        let mine = s.mine().len();
        if mine > 1 {
            let mut b = button(health_fix::fix_all(mine), picked(Stop::FixAll));
            b.set_author_id("upkeep-fix-all");
            uk.extend(put(&mut nodes, A_FIX_ALL, b));
        }
        if s.upkeep.is_empty() {
            let words = match &s.health {
                None => "Loading…",
                Some(h) if h.is_empty() => "No machine has reported its parts yet",
                Some(_) => "Everything's up to date",
            };
            uk.extend(put(&mut nodes, A_UPKEEP_STATE, label(Role::Label, words.into())));
            if s.health.is_some() {
                let mut b = button(health_fix::CHECK_NOW.into(), picked(Stop::CheckNow));
                if s.checking {
                    b.set_disabled();
                }
                b.set_author_id("upkeep-check");
                uk.extend(put(&mut nodes, A_CHECK, b));
            }
        }
        for (i, n) in s.upkeep.iter().enumerate().take(100) {
            let progress = s.progress.get(&n.id());
            let words = progress.map(|x| x.words.clone()).unwrap_or_else(|| n.line());
            let mut l = label(Role::Label, format!("{}: {}", n.title(), words));
            let may = n.can_fix(&s.me, s.owns);
            if !may && let Some(m) = n.mark() {
                l.set_description(m);
            }
            l.set_author_id(format!("upkeep-row-{}", n.id()));
            uk.extend(put(&mut nodes, A_NEED0 + i as u64, l));
            if may {
                // its button, or while it runs its words, as MarkLoader's label
                let running = progress.is_some_and(|x| x.running);
                let mut b = button(if running { words.clone() } else { n.verb() }, picked(Stop::Fix(n.id())));
                if running {
                    b.set_disabled();
                }
                b.set_description(n.title());
                b.set_author_id(format!("upkeep-{}-{}", n.action(), n.part.id));
                uk.extend(put(&mut nodes, A_FIX0 + i as u64, b));
            }
        }
        let mut g = label(Role::Group, "Updates and sign-ins".into());
        g.set_children(uk);
        kids.extend(put(&mut nodes, A_UPKEEP, g));

        // Machines
        let mut mk = vec![];
        if s.machines.is_empty() && s.loaded {
            mk.extend(put(&mut nodes, A_NO_MACHINES, label(Role::Label, "No machine has checked in yet.".into())));
        }
        for (place, m) in s.machines.iter().enumerate().take(MACHINES_MAX) {
            let n = |off: u64| machine_node(place, off);
            let name = &m.machine;
            let mut ck = vec![];
            let mut row = button(format!("{name}, {}", if m.online() { "online" } else { "offline" }), picked(Stop::Machine(name.clone())));
            let mut about: Vec<String> = m.python_line(s.now).into_iter().collect();
            about.extend(m.disk().map(|d| d.0));
            if let Some(a) = m.settings_node().and_then(|x| x.awake.as_option()).filter(|a| m.online() && a.holding) {
                about.push(format!("kept awake: {}", a.why));
            }
            if !about.is_empty() {
                row.set_description(about.join(" · "));
            }
            row.set_author_id(format!("machine-{name}"));
            row.add_action(A11yAction::ShowContextMenu);
            ck.extend(put(&mut nodes, n(M_ROW), row));
            if m.shows_nodes() {
                for (i, node) in m.nodes.iter().enumerate().take(10) {
                    ck.extend(put(&mut nodes, n(M_NODE0 + i as u64), label(Role::Label, format!("{}: {}", node_title(node), node_line(node, m, s.now)))));
                }
            }
            let usage = m.usage();
            if !usage.is_empty() {
                let mut h = label(Role::Label, usage_header(&usage));
                h.set_author_id(format!("usage-{name}"));
                ck.extend(put(&mut nodes, n(M_USAGE), h));
                for (i, u) in usage.iter().enumerate().take(60) {
                    let mut l = label(Role::Label, format!("{}: {}", session_name(u), u.ram_mb.map(size).unwrap_or_else(|| "–".into())));
                    let d = session_detail(u);
                    if !d.is_empty() {
                        l.set_description(d);
                    }
                    ck.extend(put(&mut nodes, n(M_SESSION0 + i as u64), l));
                }
                if usage.len() > USAGE_FIRST {
                    let all = self.all_usage.contains(name);
                    let words = if all { "Show fewer".to_string() } else { format!("Show all {}", usage.len()) };
                    ck.extend(put(&mut nodes, n(M_SHOW_ALL), button(words, picked(Stop::ShowAll(name.clone())))));
                }
            }
            if s.owner {
                let mut b = button("Open terminal".into(), picked(Stop::Terminal(name.clone())));
                if !m.takes_terminals() {
                    b.set_disabled();
                    b.set_description(format!("{name}'s node doesn't take terminals yet: it needs the Rust node on the stream."));
                }
                b.set_author_id(format!("open-terminal-{name}"));
                ck.extend(put(&mut nodes, n(M_TERMINAL), b));
            }
            for (fold, title, off) in [(Fold::Runs, "What it runs", M_RUNS), (Fold::Rules, "Permissions", M_RULES)] {
                let mut b = button(title.into(), picked(Stop::Fold(name.clone(), fold)));
                b.set_expanded(self.is_open(name, fold));
                ck.extend(put(&mut nodes, n(off), b));
            }
            if self.is_open(name, Fold::Runs) {
                ck.extend(put(&mut nodes, n(M_PARTS_WORDS), label(Role::Label, if s.health.is_some() { format!("{name} hasn't reported what it runs yet.") } else { "Loading…".into() })));
                let parts: Vec<pb::health::Part> =
                    s.health.iter().flatten().find(|h| h.machine.as_option().is_some_and(|x| &x.name == name)).map(|h| h.parts.clone()).unwrap_or_default();
                let mut k = 0u64;
                for (title, rows) in parts_by_kind(&parts) {
                    for (part, _) in rows {
                        if k >= 60 {
                            break;
                        }
                        let mut l = label(Role::Label, format!("{}: {}", part.name.clone().unwrap_or_else(|| part.id.clone()), part_status(&part).0));
                        l.set_description([Some(title.to_string()), part_detail(&part)].into_iter().flatten().collect::<Vec<_>>().join(" · "));
                        ck.extend(put(&mut nodes, n(M_PART0 + k), l));
                        k += 1;
                    }
                }
            }
            if self.is_open(name, Fold::Rules) {
                let rules = self.board.borrow().permission_rules(name);
                if let Some(Rules::Lists(l)) = &rules {
                    let mut r = 0u64;
                    for (i, (title, list)) in rule_lists(l).into_iter().enumerate() {
                        let mut lk = vec![];
                        for rule in &list {
                            if r < 50 {
                                lk.extend(put(&mut nodes, n(M_RULE0 + r), label(Role::Label, rule_shown(rule))));
                            }
                            r += 1;
                        }
                        let mut g = label(Role::Group, title.into());
                        if list.is_empty() {
                            g.set_description("None");
                        }
                        g.set_author_id(format!("permissions-{}", LIST_KEYS[i]));
                        g.set_children(lk);
                        ck.extend(put(&mut nodes, n(M_LIST0 + i as u64), g));
                    }
                }
                let words = rules_words(name, rules.as_ref()).unwrap_or_else(|| "Loading…".into());
                ck.extend(put(&mut nodes, n(M_RULES_WORDS), label(Role::Label, words)));
            }
            let mut g = label(Role::Group, name.clone());
            g.set_children(ck);
            mk.extend(put(&mut nodes, n(M_CARD), g));
        }
        let mut g = label(Role::Group, "Machines".into());
        g.set_children(mk);
        kids.extend(put(&mut nodes, A_MACHINES, g));

        // New agents
        if !s.arrivals.is_empty() {
            let mut ak = vec![];
            for (i, e) in s.arrivals.iter().enumerate() {
                let mut b = button(agent_headline(e), picked(Stop::Agent(i)));
                b.set_description(agent_detail(e));
                ak.extend(put(&mut nodes, A_AGENT0 + i as u64, b));
            }
            ak.extend(put(&mut nodes, A_NEW_FOOT, label(Role::Label, format!("The last {NEW_AGENT_DAYS} days. Telemetry has every day."))));
            let mut g = label(Role::Group, "New agents".into());
            g.set_children(ak);
            kids.extend(put(&mut nodes, A_NEW_AGENTS, g));
        }

        // VEL-105 step 7: a row's menu, its first item with the focus (menu.rs)
        let focus = self.menu_nodes(&mut nodes, &mut kids);
        let mut root = label(Role::Group, "Machines".into());
        root.set_children(kids);
        if let Some(b) = rects.get(&A_ROOT) {
            root.set_bounds(arect(*b));
        }
        nodes.push((NodeId(A_ROOT), root));
        Fragment { root: NodeId(A_ROOT), nodes, focus }
    }

    fn act(&mut self, req: &accesskit::ActionRequest, cx: &mut Context<Self>) -> bool {
        let id = req.target_node.0;
        if !(A_ROOT..A_END).contains(&id) {
            return false;
        }
        // VEL-105 step 7: a menu's item, or Show Menu on a row (menu.rs)
        if menu::owns(id) {
            return req.action == A11yAction::Click && self.menu_press(id, cx);
        }
        if req.action == A11yAction::ShowContextMenu {
            return self.show_menu(id, cx);
        }
        if req.action != A11yAction::Click {
            return id == A_ROOT;
        }
        let Some(stop) = self.stops().into_iter().find(|s| self.node_of(s) == Some(id)) else { return false };
        self.at = Some(stop.clone());
        self.press(&stop, cx);
        true
    }
}

// VEL-105 step 7: the rows' menus
mod menu;
pub use menu::Item as MenuItem;

#[cfg(test)]
mod tests;
