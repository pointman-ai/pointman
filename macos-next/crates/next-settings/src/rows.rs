//! Each page as rows, built from what the board says, the settings file and the keys: what the view draws and the
//! keys move through, kept apart from drawing so it's tested without a window. A row with an `id` is a stop: ↑↓
//! land on it, Return and ←→ act on it.

use std::collections::HashMap;

use next_actions::Keys;
use next_board::{Board, Connection, Device, DeviceState, Extension, Machine, Member, Node, RowAction, Terminal, pb};
use next_theme::settings::Settings;

use crate::pages::Page;
use crate::storage::Storage;

/// What the pages are made from: one read of the board.
#[derive(Clone, Debug, Default)]
pub struct Data {
    pub me: String,
    pub profile: Option<Member>,
    pub connection: Connection,
    pub devices: Vec<Device>,
    pub apps: Vec<pb::App>,
    pub nodes: Vec<Node>,
    pub machine_keys: Vec<Machine>,
    pub extensions: Vec<Extension>,
    /// the workspace's Traces kept for, 0 for good; None: not known yet
    pub trace_days: Option<i32>,
    /// whether you change it: the workspace's owner or an admin (false too while that's not known)
    pub owns_workspace: bool,
    /// your "Open web links in" (`app.links.open`)
    pub links_open: next_board::LinksOpen,
    /// your Today's sections, in order (`app.today.sections`)
    pub today_sections: Vec<String>,
    /// whether this Mac's device shares its panes; None while core doesn't list it (the row isn't shown, as Swift's)
    pub shares_panes: Option<bool>,
    /// your terminal panes' settings (`app.panes.terminal.*`)
    pub terminal_config: next_board::TerminalConfig,
    /// your panes' bar and opacity and the window's vignette (`app.panes.bar`, `app.panes.opacity`, `app.vignette`)
    pub look_config: next_board::LookConfig,
    /// whether this Mac checks for a newer build by itself (`app.mac.updates`)
    pub mac_updates: bool,
    /// whether agents may arrange your panes (`app.panes.agents`; dd-panes)
    pub panes_agents: bool,
    /// VEL-105 step 4: the agents held back from your panes, and the workspace's agents' handles (agents.rs)
    pub panes_blocked: Vec<String>,
    pub agent_handles: Vec<String>,
    /// the vault's items: their names, kinds, who can use them, last use and expiry are shown (a note is the item's
    /// page's, as in Vault.swift)
    pub secrets: Vec<pb::Secret>,
    /// your terminals open now, from all your devices
    pub terminals: Vec<Terminal>,
    /// the ones this app holds the keys of (shown here)
    pub held: Vec<String>,
    /// this Mac's device key as the board knows it (None: a board that signs nothing)
    pub device_state: Option<DeviceState>,
    /// Pointman Next's own folder, measured off the main thread; None until it has been
    pub storage: Option<Storage>,
    /// VEL-105 step 5: this board keeps images' copies and downloaded files (`Board::media_folders`), and each folder
    /// measured off the main thread (None until it has been)
    pub keeps_media: bool,
    pub media: Option<(Storage, Storage)>,
    /// how Pointman Next checks for a newer build, as the app's updater has it now; None: the app hasn't said
    pub updates: Option<Updates>,
    /// whether you're the workspace's owner: every machine's settings are yours to change (Keep awake)
    pub owner: bool,
    /// VEL-105 step 7 (dd-machines): each machine's node update you may do from Keep awake (its fix and its line), and
    /// what each fix says now (awake_update.rs)
    pub node_updates: Vec<(next_board::health_fix::Fix, String)>,
    pub fix_progress: HashMap<String, next_board::health_fix::Progress>,
    /// each machine's last keep-awake change, by its name, as the board has it
    pub awake_phases: HashMap<String, next_board::awake::Phase>,
    /// what Machines has open: kept while the board is read again (awake.rs)
    pub awake: crate::awake::Here,
    /// the test board as the app opened it at launch; None: none is set
    pub test_board: Option<TestBoard>,
    /// dd-security (VEL-105 step 3): what Privacy & Security has open, kept while the board is read again (security.rs)
    pub security: crate::security::Here,
    /// dd-notify (VEL-105 step 2): what Account has up, kept while the board is read again (account.rs)
    pub account: crate::account::Here,
    /// dd-notify (VEL-105 step 4): what Agents has up (agents.rs)
    pub agents: crate::agents::Here,
    /// VEL-105 step 5b, dd-termapp: where terminals can open on this Mac, Pointman's own pane first (Board::terminal_apps)
    pub terminal_apps: Vec<next_board::TerminalApp>,
}

/// Settings › Advanced › Test board as the app opened it at launch (the settings file's `[test_board] url`; next-live's
/// test_board): the app sets it as a global when one is set. Never its token.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TestBoard {
    /// its host: "test.pointman.network"
    pub host: String,
    /// where its token was found ("Token in the Keychain"); None: nowhere, or not looked for
    pub token: Option<String>,
    /// why it isn't open, the fixture in its place; None: it's open
    pub problem: Option<String>,
}

impl gpui::Global for TestBoard {}

/// Settings › General › Updates as the window's updater has them now (next-updates; the Mac app's UpdatesSection). The
/// app sets it as a global whenever a check moves on; Settings shows it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Updates {
    /// `app.mac.updates` as this Mac reads it
    pub automatic: bool,
    /// "0.0.0 (202611061200)"
    pub this_build: String,
    /// how the last check went
    pub status: String,
    /// when it checks, or why it doesn't
    pub footer: String,
}

impl gpui::Global for Updates {}

impl Data {
    pub fn of(board: &dyn Board) -> Data {
        let terminals = board.terminals();
        Data {
            me: board.me(),
            profile: board.profile(),
            connection: board.connection(),
            devices: board.devices(),
            apps: board.apps(),
            nodes: board.nodes(),
            machine_keys: board.machine_keys(),
            extensions: board.extensions(),
            trace_days: board.trace_days(),
            owns_workspace: board.owns_workspace() == Some(true),
            secrets: board.secrets(),
            links_open: board.links_open(),
            today_sections: board.today_sections(),
            shares_panes: board.shares_panes(),
            terminal_config: board.terminal_config(),
            look_config: board.look_config(),
            mac_updates: board.mac_updates(),
            panes_agents: board.panes_agents(),
            panes_blocked: board.panes_blocked(),
            agent_handles: {
                let mut h: Vec<String> = board.members().iter().filter(|m| m.kind == pb::member::Kind::KIND_AGENT).map(|m| m.handle.clone()).collect();
                h.sort();
                h
            },
            held: terminals.iter().filter(|t| board.holds_terminal(&t.id)).map(|t| t.id.clone()).collect(),
            terminals,
            device_state: board.device_state(),
            storage: None,
            keeps_media: board.media_folders().is_some(),
            media: None,
            updates: None,
            owner: board.owner_of_workspace() == Some(true),
            node_updates: crate::awake_update::of(board),
            fix_progress: board.fix_progress(),
            awake_phases: next_board::awake::machines(&board.nodes()).into_iter().map(|m| {
                let p = board.awake_phase(&m);
                (m, p)
            }).collect(),
            awake: crate::awake::Here { now: next_board::unix_now(), ..Default::default() },
            test_board: None,
            security: Default::default(),
            account: Default::default(),
            agents: Default::default(),
            terminal_apps: board.terminal_apps(),
        }
    }

    /// what waits on you on a page, for its badge: devices to let in, machine keys to approve
    pub fn waiting(&self, page: Page) -> usize {
        match page {
            Page::Account => self.devices.iter().filter(|d| d.state == pb::device::State::STATE_WAITING).count(),
            Page::Security => self
                .machine_keys
                .iter()
                .filter(|m| m.state == pb::machine::State::STATE_PENDING || m.state == pb::machine::State::STATE_CHANGED)
                .count(),
            Page::Agents => self.extensions.iter().filter(|e| problem(e).is_some()).count(),
            _ => 0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Tone {
    Plain,
    Good,
    Warm,
    Alert,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    /// a section's heading
    Section(String),
    /// a section's footer: what it's for
    Note(String),
    /// you: initials, name, the rest
    Card { initials: String, title: String, sub: String },
    /// something to read: a title, lines under it, a badge at the end
    Info { title: String, lines: Vec<String>, badge: Option<(String, Tone)>, mono: bool },
    Toggle { title: String, on: bool },
    /// one of a few: ←→ or a click pick another
    Choice { title: String, options: Vec<String>, current: usize },
    /// a share, `least` to 100%: ←→ by 5% (PaneSettings.swift's OpacityRow, VignetteRow), and a line under its title
    Slider { title: String, value: f64, least: f64, caption: Option<String> },
    /// the themes, as a grid of swatches: "automatic" then every theme's id
    Themes { options: Vec<String>, current: usize },
    /// an action and its keys in force
    Key { action: String, name: String, keys: Vec<String>, default: bool, doc: String },
    /// something Return does: a title, a line under it, the key that does it from anywhere on the page, and a tick
    /// when it's the one in force (Keep awake's rows and modes)
    Action { title: String, detail: Option<String>, shortcut: Option<String>, on: bool },
    /// a text field of a form (an MCP server's): Return types in it (mcp_form.rs)
    Field { title: String, value: String, placeholder: String, mono: bool },
    /// a button: Add MCP Server…, a form's Save or Cancel; Return presses it
    Button { title: String, role: ButtonRole, enabled: bool },
    /// VEL-105: buttons on one row (a keep-awake time's Cancel and Save, Delete Time at its far end; loupe): ←→ pick
    /// one, Return presses the picked one, a click the one under it
    Buttons { buttons: Vec<RowButton>, picked: usize },
}

/// One of a `Kind::Buttons` row's buttons: what pressing it does (its id, as a `Kind::Button` row's), its words, its
/// look, whether it can be pressed, and whether it sits at the row's far end.
#[derive(Clone, Debug, PartialEq)]
pub struct RowButton {
    pub id: String,
    pub title: String,
    pub role: ButtonRole,
    pub enabled: bool,
    pub end: bool,
}

/// VEL-105 step 5: Settings › Advanced › Storage's Clear Images and Clear Everything, Downloads Too (lib.rs `clear_media`)
pub const CLEAR_IMAGES: &str = "advanced.storage.images";
pub const CLEAR_ALL: &str = "advanced.storage.all";

/// How a button looks: the form's default (Add, Save), one that takes something away, or the rest.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ButtonRole {
    Plain,
    Default,
    Destructive,
    /// VEL-105: the same answer as a card's in Needs you, in the same blue (Account's Let in; loupe)
    Primary,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    /// its stop's id (a search's target, the a11y tree's name for it); None: not a stop
    pub id: Option<String>,
    pub kind: Kind,
}

impl Row {
    pub(crate) fn stop(id: impl Into<String>, kind: Kind) -> Row {
        Row { id: Some(id.into()), kind }
    }
    pub(crate) fn plain(kind: Kind) -> Row {
        Row { id: None, kind }
    }
    pub(crate) fn section(t: &str) -> Row {
        Row::plain(Kind::Section(t.into()))
    }
    pub(crate) fn note(t: &str) -> Row {
        Row::plain(Kind::Note(t.into()))
    }
    pub(crate) fn info(id: Option<String>, title: &str, lines: Vec<String>, badge: Option<(String, Tone)>) -> Row {
        Row { id, kind: Kind::Info { title: title.into(), lines, badge, mono: false } }
    }
}

/// The zoom's steps as Settings › General shows them: "50%" … "200%".
pub fn zoom_words() -> Vec<String> {
    next_theme::zoom::steps().iter().map(|z| format!("{:.0}%", z * 100.)).collect()
}

/// "automatic", then every built-in theme's id, in the themes' order.
pub fn theme_ids() -> Vec<String> {
    std::iter::once("automatic".to_string()).chain(next_theme::theme::all().into_iter().map(|p| p.id)).collect()
}

/// A theme's name as its swatch says it.
pub fn theme_name(id: &str) -> String {
    if id == "automatic" {
        return "Automatic".into();
    }
    next_theme::theme::named(id).map(|p| p.name).unwrap_or_else(|| id.to_string())
}

/// The terminal themes Settings › Terminals offers, as (id, name): Automatic, then each theme with terminal colours of
/// its own, by name (PaneSettings.swift's PaneLooks.terminalThemes).
pub fn terminal_themes() -> Vec<(String, String)> {
    let mut own: Vec<(String, String)> =
        next_theme::theme::all().into_iter().filter(|p| p.terminal.is_some()).map(|p| (p.id, p.name)).collect();
    own.sort_by(|a, b| (a.1.to_lowercase(), &a.0).cmp(&(b.1.to_lowercase(), &b.0)));
    std::iter::once((next_board::TERMINAL_THEME_AUTO.to_string(), "Automatic".to_string())).chain(own).collect()
}

/// `app.panes.terminal.theme` as its row says it: the theme's name, or Automatic for one it doesn't offer (Swift draws
/// an id it doesn't know as Automatic, so it shows it as that)
pub fn terminal_theme_name(id: &str) -> String {
    let themes = terminal_themes();
    let found = themes.iter().find(|(t, _)| t == id).or_else(|| themes.first());
    found.map(|(_, name)| name.clone()).unwrap_or_default()
}

/// `app.panes.terminal.on_exit` in the Mac's words
pub fn on_exit_words(on_exit: next_board::OnExit) -> &'static str {
    match on_exit {
        next_board::OnExit::Close => "Close its pane",
        next_board::OnExit::Retry => "Back to Open a terminal",
    }
}

/// an opacity as the Mac's row says it, a whole percent: "60%"
pub fn percent(opacity: f64) -> String {
    format!("{:.0}%", opacity * 100.)
}

/// An opacity `by` 5% steps on, in whole percents, kept to 10–100% (PaneLooks.stepped).
pub fn opacity_stepped(value: f64, by: i32) -> f64 {
    stepped(value, by, next_board::LEAST_OPACITY)
}

/// A slider's share `by` 5% steps on, in whole percents, kept to `least`–100% (PaneLooks.stepped, VignetteRow.stepped).
pub fn stepped(value: f64, by: i32, least: f64) -> f64 {
    (((value + 0.05 * by as f64) * 100.).round() / 100.).clamp(least, 1.)
}

/// What a slider row changes, by its id: its key in your settings and the least it goes to.
pub fn slider(id: &str) -> Option<(&'static str, f64)> {
    match id {
        "terminals.opacity" => Some((next_board::TERMINAL_OPACITY_KEY, next_board::LEAST_OPACITY)),
        "appearance.pane-opacity" => Some((next_board::PANES_OPACITY_KEY, next_board::LEAST_OPACITY)),
        "appearance.vignette" => Some((next_board::VIGNETTE_KEY, 0.)),
        _ => None,
    }
}

/// A slider's value as `data` reads it, and set while it moves, by its row's id.
pub fn slider_value<'a>(data: &'a mut Data, id: &str) -> Option<&'a mut f64> {
    match id {
        "terminals.opacity" => Some(&mut data.terminal_config.opacity),
        "appearance.pane-opacity" => Some(&mut data.look_config.opacity),
        "appearance.vignette" => Some(&mut data.look_config.vignette),
        _ => None,
    }
}

/// `app.panes.bar` in the Mac's words, in its picker's order (PaneSettings.swift's PaneLookSection)
pub fn pane_bar_words(bar: next_board::PaneBar) -> &'static str {
    match bar {
        next_board::PaneBar::Always => "Always",
        next_board::PaneBar::Hover => "On hover",
        next_board::PaneBar::Hidden => "Hidden",
    }
}

/// "Open web links in"'s choices, in the Mac's order and words.
pub const LINKS_CHOICES: [(next_board::LinksOpen, &str); 2] =
    [(next_board::LinksOpen::Pane, "A pane beside the channel"), (next_board::LinksOpen::Browser, "Your browser")];

/// The choices ←→ go round, as Swift's `cycled`; the rest stop at either end.
pub fn wraps(id: &str) -> bool {
    matches!(id, "general.links" | "terminals.on-exit" | "terminals.theme" | "appearance.pane-bar" | "terminals.app")
}

/// VEL-105 step 5b: "Open terminals in"'s choices, Pointman's own pane and the apps installed on this Mac (the Mac's
/// picker lists only those), and which is picked: the settings file's, while it's installed, else the pane, as
/// terminals then open (TerminalApp::chosen).
pub fn terminal_app_choices(data: &Data, settings: &Settings) -> (Vec<next_board::TerminalApp>, usize) {
    let apps = if data.terminal_apps.is_empty() { vec![next_board::TerminalApp::Pointman] } else { data.terminal_apps.clone() };
    let picked = next_board::TerminalApp::chosen(&settings.terminal_app, &apps);
    let current = apps.iter().position(|a| *a == picked).unwrap_or(0);
    (apps, current)
}

/// A row that opens something (Return, Space or a click): Today's sections' editor.
pub fn opens(id: &str) -> bool {
    id == "general.today"
}

/// An Info row drawn as Swift's ExtensionRow and McpServerRow (Extensions.swift, McpServerForm.swift): its lines under
/// its name in the secondary caption, its state at the end. Every other Info row is LabeledContent, its lines on the
/// right. Agents & Extensions' extensions and agent profiles (VEL-105).
pub fn stacked(id: &str) -> bool {
    id == "agents.extensions" || id == "agents.profiles" || id.starts_with(crate::agents::EXTENSION)
}

/// The group heading of an action's keys (Keys.swift's groupName).
pub fn group_name(group: &str) -> String {
    match group {
        "sidebar" => "In the Sidebar".into(),
        "list" => "In the List".into(),
        "needs" => "In Needs You".into(),
        "post" => "On a Selected Post".into(),
        "pinned" => "In Pinned".into(),
        "files" => "A File Open Full Size".into(),
        "extensions" => "In the Extensions Manager".into(),
        "trace" => "In a Trace".into(),
        "workflows" => "In Workflows".into(),
        "graph" => "In a Workflow's Graph".into(),
        "instructions" => "A Pane's Instructions".into(),
        "profile" => "An Agent's Profile".into(),
        "voice" => "In the Voice Picker".into(),
        "call" => "In a Call".into(),
        "form" => "In a Credential Form".into(),
        "screen" => "A Screen Pane".into(),
        g => {
            let mut c = g.chars();
            c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
        }
    }
}

fn initials(name: &str) -> String {
    name.split_whitespace().filter_map(|w| w.chars().next()).take(2).collect::<String>().to_uppercase()
}

fn role(r: &buffa::EnumValue<pb::member::Role>) -> &'static str {
    use pb::member::Role::*;
    match r.as_known() {
        Some(ROLE_OWNER) => "Owner",
        Some(ROLE_ADMIN) => "Admin",
        Some(ROLE_GUEST) => "Guest",
        Some(ROLE_AGENT) => "Agent",
        _ => "Member",
    }
}

fn host(url: &str) -> String {
    url.split("://").nth(1).unwrap_or(url).trim_end_matches('/').to_string()
}

/// "2026-11-07 08:10", from a timestamp's seconds
fn at(secs: Option<i64>) -> Option<String> {
    secs.map(next_board::when)
}

/// "a, b and c"
fn list(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// What needs you about an extension, if anything: "Not working on mac-m4", "Needs you to sign in".
pub fn problem(e: &Extension) -> Option<String> {
    let failing: Vec<String> = e
        .nodes
        .iter()
        .filter(|n| n.state.as_deref() == Some("failed"))
        .map(|n| n.machine.as_option().map(|m| m.name.clone()).unwrap_or_else(|| n.node.as_option().map(|x| x.id.clone()).unwrap_or_default()))
        .collect();
    if !failing.is_empty() {
        return Some(format!("Not working on {}", list(&failing)));
    }
    if e.state == pb::extension::State::STATE_NEEDS_SIGN_IN {
        let per_workspace = e.sign_in.as_option().is_some_and(|s| s.per == pb::extension::sign_in_state::Per::PER_WORKSPACE);
        return Some(if per_workspace { "Not connected".into() } else { "Needs you to sign in".into() });
    }
    None
}

/// The machines an extension is on, once each.
fn installed_on(e: &Extension) -> Vec<String> {
    let mut seen: Vec<String> = vec![];
    for n in &e.nodes {
        let name = n.machine.as_option().map(|m| m.name.clone()).unwrap_or_else(|| n.node.as_option().map(|x| x.id.clone()).unwrap_or_default());
        if !seen.contains(&name) {
            seen.push(name);
        }
    }
    seen
}

/// Where it is: "In core, so it works with every machine off", "On mac-m4 and nixos", "On for @velocity".
pub fn place(e: &Extension) -> String {
    use pb::extension::Kind as K;
    if e.runs_in == pb::extension::RunsIn::RUNS_IN_CORE {
        return "In core, so it works with every machine off".into();
    }
    let agents: Vec<String> = e.agents.iter().map(|a| format!("@{}", a.name)).collect();
    if e.kind == K::KIND_BEHAVIOUR {
        return if agents.is_empty() { "Not on for any agent yet".into() } else { format!("On for {}", list(&agents)) };
    }
    let at = installed_on(e);
    let on = if at.is_empty() { "Not on a machine yet".to_string() } else { format!("On {}", list(&at)) };
    if e.kind == K::KIND_PROFILE {
        let from = if agents.is_empty() {
            "no agent from it yet".to_string()
        } else {
            format!("{} {} from it", list(&agents), if agents.len() == 1 { "is" } else { "are" })
        };
        return format!("{on} · {from}");
    }
    on
}

/// What it adds, in words: "Commands · Tools for agents".
pub fn adds(e: &Extension) -> Option<String> {
    use pb::extension::Adds::*;
    let words: Vec<&str> = e
        .adds
        .iter()
        .filter_map(|a| match a.as_known() {
            Some(ADDS_COMMANDS) => Some("Commands"),
            Some(ADDS_TOOLS) => Some("Tools for agents"),
            Some(ADDS_EVENTS) => Some("Events"),
            Some(ADDS_MCP) => Some("An MCP server"),
            Some(ADDS_GUIDANCE) => Some("Guidance for agents"),
            Some(ADDS_LINKS) => Some("Link pills"),
            Some(ADDS_ACCOUNTS) => Some("Accounts"),
            Some(ADDS_AGENT) => Some("An agent"),
            _ => None,
        })
        .collect();
    (!words.is_empty()).then(|| words.join(" · "))
}

fn kind_word(e: &Extension) -> &'static str {
    use pb::extension::Kind::*;
    match e.kind.as_known() {
        Some(KIND_MCP) => "MCP server",
        Some(KIND_HARNESS) => "Harness",
        Some(KIND_BEHAVIOUR) => "Behaviour",
        Some(KIND_PROFILE) => "Agent profile",
        _ => "Extension",
    }
}

/// Ones that need you first, then ready ones, then the rest, each by name.
pub fn ordered(list: &[Extension]) -> Vec<Extension> {
    let rank = |e: &Extension| -> u8 {
        if problem(e).is_some() {
            return 0;
        }
        match e.state.as_known() {
            Some(pb::extension::State::STATE_READY) => 1,
            Some(pb::extension::State::STATE_AVAILABLE) => 2,
            _ => 3,
        }
    };
    let mut v = list.to_vec();
    v.sort_by_key(|e| (rank(e), e.name.to_lowercase()));
    v
}

fn extension_row(e: &Extension, id: Option<String>) -> Row {
    let mut lines = vec![];
    let mut head = kind_word(e).to_string();
    if !e.version.is_empty() && e.version.contains('.') {
        head += &format!(" · {}", e.version);
    }
    if let Some(s) = &e.summary {
        head += &format!(" · {s}");
    }
    lines.push(head);
    lines.push(place(e));
    if let Some(a) = adds(e) {
        lines.push(a);
    }
    let badge = if let Some(p) = problem(e) {
        Some((p, Tone::Alert))
    } else {
        match e.state.as_known() {
            Some(pb::extension::State::STATE_READY) => Some(("Ready".to_string(), Tone::Good)),
            Some(pb::extension::State::STATE_AVAILABLE) => Some(("Not added".to_string(), Tone::Plain)),
            _ => None,
        }
    };
    Row::info(id.or_else(|| Some(format!("agents.extension.{}", e.id))), &e.name, lines, badge)
}

fn device_kind(d: &Device) -> &'static str {
    use pb::device::Kind::*;
    match d.kind.as_known() {
        Some(KIND_MOBILE) => "iPhone or iPad",
        Some(KIND_DESKTOP) => "Mac",
        Some(KIND_MACHINE) => "A machine's own key",
        _ => "Device",
    }
}

fn device_state(d: &Device) -> (String, Tone) {
    use pb::device::State::*;
    match d.state.as_known() {
        Some(STATE_WAITING) => ("Waiting to be let in".into(), Tone::Warm),
        Some(STATE_ROOT) => ("Pinned on a machine".into(), Tone::Good),
        Some(STATE_JOINED) => ("Let in".into(), Tone::Good),
        _ => ("Unknown".into(), Tone::Plain),
    }
}

pub(crate) fn machine_key_row(m: &Machine, id: String) -> Row {
    use pb::machine::State::*;
    let mut lines = vec![m.fingerprint.clone()];
    if let (true, Some(old)) = (m.state == STATE_CHANGED, &m.approved_fingerprint) {
        lines.push(format!("Still using the approved key {old} until you approve the new one."));
    }
    let badge = match m.state.as_known() {
        Some(STATE_APPROVED) => ("Approved", Tone::Good),
        Some(STATE_CHANGED) => ("New key", Tone::Warm),
        Some(STATE_REJECTED) => ("Turned down", Tone::Alert),
        _ => ("Waiting", Tone::Warm),
    };
    Row { id: Some(id), kind: Kind::Info { title: m.name.clone(), lines, badge: Some((badge.0.into(), badge.1)), mono: true } }
}

/// How long traces are kept, as Settings says it (TraceKeep.words): "90 days", "1 year", "Forever".
pub fn trace_words(days: i32) -> String {
    match days {
        0 => "Forever".into(),
        1 => "1 day".into(),
        365 => "1 year".into(),
        d => format!("{d} days"),
    }
}

/// Traces kept for's choices (TraceKeep.choices): 30 days, 90, a year, for good.
pub const TRACE_CHOICES: [i32; 4] = [30, 90, 365, 0];

/// Forever is the longest.
fn trace_length(days: i32) -> i64 {
    if days == 0 { i64::MAX } else { days as i64 }
}

/// The choices, shortest first and Forever last, with `days` among them when it isn't one (TraceKeep.choices(with:)).
pub fn trace_choices(days: i32) -> Vec<i32> {
    let mut all = TRACE_CHOICES.to_vec();
    if !all.contains(&days) {
        all.push(days);
        all.sort_by_key(|d| trace_length(*d));
    }
    all
}

/// ← and →: the next choice shorter or longer, stopping at either end (TraceKeep.stepped: a held key never sweeps round
/// into the shortest).
pub fn trace_stepped(days: i32, by: i32) -> i32 {
    let all = trace_choices(days);
    let Some(i) = all.iter().position(|d| *d == days) else { return days };
    all[(i as i32 + by).clamp(0, all.len() as i32 - 1) as usize]
}

/// Going from `from` to `to` deletes words: core's hourly prune removes what's older, for good (TraceKeep.shortens).
pub fn trace_shortens(from: i32, to: i32) -> bool {
    trace_length(to) < trace_length(from)
}

/// Asked before a shorter time is sent, the same on every app (TraceKeep.ask, askWhy, askYes).
pub fn trace_ask(days: i32) -> String {
    format!("Delete agents' run words older than {}?", trace_words(days).to_lowercase())
}
pub const TRACE_ASK_WHY: &str = "Core removes them within the hour, and they can't be brought back. Their shape stays.";
pub const TRACE_ASK_YES: &str = "Delete Older Words";

/// What a vault item holds, in words: its kind, never what's in it.
fn secret_kind(s: &pb::Secret) -> &'static str {
    use pb::secret::Kind::*;
    match s.kind.as_known() {
        Some(KIND_VALUE) => "A value",
        Some(KIND_ENV) => "An .env",
        Some(KIND_FILE) => "A file",
        _ => "No version ready yet",
    }
}

/// A vault item's row: its name and kind, who can use it and its last use (Vault.swift's summary line), and its expiry,
/// times in this Mac's time zone (`offset` seconds east of UTC). Its note is on the item's own page, as the Mac's row
/// doesn't show it either; its machines, versions and the rest of its log stay out, and a value is never there to show.
pub(crate) fn secret_row(s: &pb::Secret, id: String, offset: i64) -> Row {
    let local = |t: i64| next_board::when(t + offset);
    let mut lines = vec![secret_kind(s).to_string()];
    lines.extend(Some(next_board::security::summary(s, local)).filter(|l| !l.is_empty()));
    if let Some(t) = s.expires_at.as_option() {
        lines.push(format!("{} {}", if s.expired { "Expired" } else { "Expires" }, local(t.seconds)));
    }
    let badge = s.expired.then(|| ("Expired".to_string(), Tone::Warm));
    Row::info(Some(id), &s.name, lines, badge)
}

/// A terminal as its row says it (the Terminals screen's words): an agent's session, or a shell's folder.
pub fn terminal_title(t: &Terminal) -> String {
    if t.kind == pb::terminal::Kind::KIND_SESSION {
        t.agent.as_option().map(|a| format!("@{}'s session", a.name)).unwrap_or_else(|| "Session".into())
    } else {
        t.folder.clone().unwrap_or_else(|| "Shell".into())
    }
}

/// A terminal's row: its title, its machine and when it opened, and where it is (`next_board::row_state`: Here, on a
/// device, Away), with what opening it here waits on.
fn terminal_row(t: &Terminal, data: &Data, id: String) -> Row {
    let here = data.held.contains(&t.id);
    let away = next_board::machine_away(&t.machine, &data.nodes);
    let mut head = t.machine.name.clone();
    if let Some(when) = at(t.opened_at.as_option().map(|t| t.seconds)) {
        head += &format!(" · opened {when}");
    }
    let mut lines = vec![head];
    match next_board::row_action(here, away, data.device_state.as_ref()) {
        RowAction::Approve => lines.push(next_board::APPROVE.into()),
        RowAction::Blocked(why) => lines.push(why),
        _ => {}
    }
    let badge = next_board::row_state(t, here, away, data.device_state.as_ref()).map(|s| {
        let tone = if away {
            Tone::Alert
        } else if here {
            Tone::Good
        } else {
            Tone::Plain
        };
        (s, tone)
    });
    Row::info(Some(id), &terminal_title(t), lines, badge)
}

/// What a page shows.
pub fn rows(page: Page, data: &Data, settings: &Settings, keys: &Keys, file: &str) -> Vec<Row> {
    let mut out = vec![];
    match page {
        Page::Account => {
            let (name, handle, sub) = match &data.profile {
                Some(m) => (m.name.clone(), m.handle.clone(), format!("@{} · {}", m.handle, role(&m.role))),
                None => (data.me.clone(), data.me.clone(), format!("@{}", data.me)),
            };
            out.push(Row::stop("account.profile", Kind::Card { initials: initials(if name.is_empty() { &handle } else { &name }), title: name, sub }));
            // VEL-105 step 2: Choose Photo… or Change Photo…, and Remove with one (account.rs)
            crate::account::photo_buttons(data, &mut out);
            let c = &data.connection;
            let board = if c.board.is_empty() { "Not connected".to_string() } else { host(&c.board) };
            out.push(Row::info(
                Some("account.board".into()),
                "Board",
                vec![board],
                Some(if c.live { ("Live".into(), Tone::Good) } else { ("Polling".into(), Tone::Warm) }),
            ));
            // VEL-105 step 2: Pair a Device…, its sheet over the page (account.rs)
            out.push(Row::stop(crate::account::PAIR, Kind::Button { title: "Pair a Device…".into(), role: ButtonRole::Plain, enabled: true }));
            out.push(Row::section("This device"));
            match data.devices.iter().find(|d| d.current) {
                Some(d) => out.push(Row {
                    id: Some("account.this-device".into()),
                    kind: Kind::Info { title: d.label.clone(), lines: vec![d.fingerprint.clone()], badge: Some(device_state(d)), mono: true },
                }),
                None => out.push(Row::info(Some("account.this-device".into()), "No key on this device yet", vec![], None)),
            }
            out.push(Row::note("What signs your terminals, keys and answers: its key never leaves this device."));
            out.push(Row::section("Devices"));
            let others: Vec<&Device> = data.devices.iter().filter(|d| !d.current).collect();
            if others.is_empty() {
                out.push(Row::info(Some("account.devices".into()), "None yet", vec![], None));
            }
            for (i, d) in others.iter().enumerate() {
                let id = if i == 0 { "account.devices".to_string() } else { format!("account.device.{}", d.id) };
                let mut lines = vec![device_kind(d).to_string(), d.fingerprint.clone()];
                if let Some(by) = &d.approved_by {
                    lines.push(format!("Let in by {by}"));
                }
                out.push(Row { id: Some(id), kind: Kind::Info { title: d.label.clone(), lines, badge: Some(device_state(d)), mono: false } });
                // VEL-105 step 2: Let in, Remove… (account.rs)
                crate::account::device_buttons(d, &data.devices, &mut out);
            }
            out.push(Row::note(&crate::account::devices_footer(&data.devices)));
            out.push(Row::section("Apps signed in as you"));
            for (i, a) in data.apps.iter().enumerate() {
                let id = if i == 0 { "account.sign-ins".to_string() } else { format!("account.app.{}", a.id) };
                let mut lines = vec![];
                if let Some(t) = at(a.last_used_at.as_option().map(|t| t.seconds)) {
                    lines.push(format!("Last used {t}"));
                }
                if a.device {
                    lines.push("Paired as a device".into());
                }
                let badge = a.current.then(|| ("This app".to_string(), Tone::Plain));
                out.push(Row::info(Some(id), &a.name, lines, badge));
                // VEL-105 step 2: Sign Out, for each but this app (account.rs)
                crate::account::app_button(a, &mut out);
            }
            if data.apps.is_empty() {
                out.push(Row::info(Some("account.sign-ins".into()), "None", vec![], None));
            }
            // VEL-105 step 2: a write's line, then Sign Out of This Mac… (account.rs)
            crate::account::foot(data, &mut out);
        }
        Page::General => {
            // the Mac's first section has no header: where links open, Today's sections and the zoom, one footer under
            // them (SettingsPageContent.swift:176-205)
            // the Mac's two choices, in its words (←→ go round, as its picker's stop)
            let current = LINKS_CHOICES.iter().position(|(l, _)| *l == data.links_open).unwrap_or(0);
            let options = LINKS_CHOICES.iter().map(|(_, w)| w.to_string()).collect();
            out.push(Row::stop("general.links", Kind::Choice { title: "Open web links in".into(), options, current }));
            out.push(Row::info(Some("general.today".into()), "Today's sections", vec![], Some((today_summary(&data.today_sections, 4), Tone::Plain))));
            let steps = next_theme::zoom::steps();
            let now = next_theme::zoom::snap(settings.zoom);
            let current = steps.iter().position(|s| (s - now).abs() < 0.001).unwrap_or(5);
            out.push(Row::stop("general.zoom", Kind::Choice { title: "Zoom".into(), options: zoom_words(), current }));
            // an agent's page opens in a pane (VEL-85: app's page.rs); a link you click opens in the browser yet
            out.push(Row::note(
                "Agents open web pages in a pane to show you, unless they open in your browser. Zoom is this Mac's, as View › Zoom In (⌘+) and Zoom Out (⌘−) set it. In Pointman Next an agent's page opens in a pane; a link you click opens in this Mac's browser either way, for now.",
            ));
            out.push(Row::section("Notifications"));
            out.push(Row::stop(
                "general.notifications",
                Kind::Toggle { title: "Banners for mentions, DMs and replies in your channels".into(), on: settings.notifications },
            ));
            // only once core lists this Mac's device, as PaneSettings.swift's SharePanesSection
            if let Some(on) = data.shares_panes {
                out.push(Row::section("Panes"));
                // VEL-105 step 5: a switch, as Swift's (the board's `share_panes`; lib.rs `set_share_panes`)
                out.push(Row::stop("general.share-panes", Kind::Toggle { title: "Share panes with my other devices".into(), on }));
                out.push(Row::note("Each device has panes of its own, unless you share them: devices that share show the same ones."));
            }
            if let Some(u) = &data.updates {
                out.push(Row::section("Updates"));
                // the board's at once, as Swift's toggle reads your config (the updater follows it)
                out.push(Row::stop("general.updates", Kind::Toggle { title: "Check for updates automatically".into(), on: data.mac_updates }));
                out.push(Row::info(Some("general.updates.build".into()), "This build", vec![], Some((u.this_build.clone(), Tone::Plain))));
                out.push(Row::info(
                    Some("general.updates.check".into()),
                    &u.status,
                    vec!["Check for Updates…, in the Pointman Next menu, checks now.".into()],
                    None,
                ));
                out.push(Row::note(&u.footer));
            }
        }
        Page::Appearance => {
            out.push(Row::section("Theme"));
            let options = theme_ids();
            let current = options.iter().position(|t| *t == settings.theme).unwrap_or(0);
            out.push(Row::stop("appearance.theme", Kind::Themes { options, current }));
            out.push(Row::note("Automatic is Day by day and Night by night, as the Mac's appearance is. The theme is this Mac's own."));
            // the Mac's Scene (ThemeSettings): Background and Motion switch a theme's scene, which Pointman Next doesn't draw
            // yet, so only the Vignette (VignetteRow)
            let look = &data.look_config;
            out.push(Row::section("Scene"));
            out.push(Row::stop(
                "appearance.vignette",
                Kind::Slider {
                    title: "Vignette".into(),
                    value: look.vignette,
                    least: 0.,
                    caption: Some("Darker toward the window's edges, for glasses".into()),
                },
            ));
            // the Mac's Panes (PaneSettings.swift's PaneLookSection)
            out.push(Row::section("Panes"));
            let current = next_board::PaneBar::ALL.iter().position(|b| *b == look.bar).unwrap_or(1);
            let options = next_board::PaneBar::ALL.iter().map(|b| pane_bar_words(*b).to_string()).collect();
            out.push(Row::stop("appearance.pane-bar", Kind::Choice { title: "Pane bar".into(), options, current }));
            out.push(Row::stop(
                "appearance.pane-opacity",
                Kind::Slider { title: "Pane opacity".into(), value: look.opacity, least: next_board::LEAST_OPACITY, caption: None },
            ));
            out.push(Row::note(
                "Below 100%, the theme's backdrop shows through panes. These follow you to each of your devices and to ~/.config/pointman/app.toml, unless a group's or a device's file there sets one.",
            ));
        }
        Page::Keys => {
            // the Mac's Keys page starts with the reply box's Vim keys (SettingsPageContent.swift's ReplyBoxSection)
            out.push(Row::section("Reply box"));
            out.push(Row::stop("keys.vim", Kind::Toggle { title: "Vim keys".into(), on: settings.vim }));
            out.push(Row::note("Esc for normal mode, i to type again, as in Vim. The open reply box switches at once."));
            let mut groups: Vec<(String, Vec<&next_actions::Action>)> = vec![];
            for a in keys.actions_here() {
                let g = group_name(a.group());
                match groups.iter_mut().find(|(n, _)| *n == g) {
                    Some((_, v)) => v.push(a),
                    None => groups.push((g, vec![a])),
                }
            }
            let mut first = true;
            for (g, actions) in &groups {
                out.push(Row::section(&format!("Keys: {g}")));
                for a in actions {
                    let ks = keys.keys(&a.id);
                    let default = ks == a.defaults;
                    out.push(Row {
                        id: Some(if first { "keys.actions".to_string() } else { a.id.clone() }),
                        kind: Kind::Key {
                            action: a.id.clone(),
                            name: a.name.clone(),
                            keys: ks.iter().map(|t| t.symbol()).collect(),
                            default,
                            doc: a.doc.clone(),
                        },
                    });
                    first = false;
                }
            }
            out.push(Row::note(
                "↑↓ to move, Return to record a key in place of its keys, + to add one, ⌫ for none, D for its own, Esc to stop recording. A second key within a second makes a sequence, as ⌃W then H. Keys follow you to each of your devices.",
            ));
        }
        Page::Terminals => {
            out.push(Row::section("Your terminals"));
            for (i, t) in data.terminals.iter().enumerate() {
                out.push(terminal_row(t, data, if i == 0 { "terminals.list".to_string() } else { format!("terminals.terminal.{}", t.id) }));
            }
            if data.terminals.is_empty() {
                out.push(Row::info(Some("terminals.list".into()), "None open", vec![], None));
            }
            out.push(Row::note("Open on your machines now, from all your devices. The Terminals screen shows one, and opens one like it here."));
            // the Mac's two sections (TerminalApps.swift's TerminalAppSection, PaneSettings.swift's TerminalSettingsSection),
            // both changed by ←→: where terminals open is this Mac's (the settings file), your terminal panes' are core's
            out.push(Row::section("On this Mac"));
            let (apps, current) = terminal_app_choices(data, settings);
            let options = apps.iter().map(|a| a.name().to_string()).collect();
            out.push(Row::stop("terminals.app", Kind::Choice { title: "Open terminals in".into(), options, current }));
            out.push(Row::note(
                "In your own app, the terminal opens beside Pointman and stays linked: its pane shows where it is, and closing either closes both. It needs `pointman attach` on this Mac.",
            ));
            out.push(Row::section("Terminal panes"));
            let tc = &data.terminal_config;
            let current = next_board::OnExit::ALL.iter().position(|o| *o == tc.on_exit).unwrap_or(0);
            let options = next_board::OnExit::ALL.iter().map(|o| on_exit_words(*o).to_string()).collect();
            out.push(Row::stop("terminals.on-exit", Kind::Choice { title: "When a terminal ends".into(), options, current }));
            let themes = terminal_themes();
            // one it doesn't offer is drawn as Automatic, so it's picked as that
            let current = themes.iter().position(|(id, _)| *id == tc.theme).unwrap_or(0);
            let options = themes.into_iter().map(|(_, name)| name).collect();
            out.push(Row::stop("terminals.theme", Kind::Choice { title: "Terminal theme".into(), options, current }));
            out.push(Row::stop(
                "terminals.opacity",
                Kind::Slider { title: "Terminal opacity".into(), value: tc.opacity, least: next_board::LEAST_OPACITY, caption: None },
            ));
            out.push(Row::note(
                "Below 100%, the theme's backdrop shows behind a terminal's text. These follow you to each of your devices and to ~/.config/pointman/app.toml, unless a group's or a device's file there sets one.",
            ));
        }
        Page::Agents => {
            let (profiles, rest): (Vec<Extension>, Vec<Extension>) =
                data.extensions.iter().cloned().partition(|e| e.kind == pb::extension::Kind::KIND_PROFILE);
            out.push(Row::section("Extensions"));
            for (i, e) in ordered(&rest).iter().enumerate() {
                let id = (i == 0).then(|| "agents.extensions".to_string());
                // an MCP server as Swift's McpServerRow: Return opens its form, ⌫ removes it (mcp_form.rs); any other
                // extension a stop of its own, whose Return opens its menu (agents.rs, VEL-105)
                out.push(if next_board::mcp_writes::is_server(e) {
                    crate::mcp_form::server_row(e, id, data)
                } else {
                    extension_row(e, id.or_else(|| Some(format!("{}{}", crate::agents::EXTENSION, e.id))))
                });
            }
            crate::agents::extensions_line(data, &mut out);
            if rest.is_empty() {
                out.push(Row::info(Some("agents.extensions".into()), "None yet", vec![], None));
            }
            // the workspace's owners and admins add MCP servers (Swift's canEditAgents)
            if data.owns_workspace {
                out.push(Row::stop(crate::mcp_form::ADD, Kind::Button { title: "Add MCP Server…".into(), role: ButtonRole::Plain, enabled: true }));
            }
            out.push(Row::note("Anything added to Pointman, MCP servers and the harnesses agents run on too. Some run on your machines' nodes, some in core. GitHub's Return shows its accounts and repos; any other's Return signs in to it, adds it to your machines or takes it off them."));
            // dd-panes: PaneSettings.swift's AgentPanesSection, as a plain row (its look is loupe's)
            out.push(Row::section("Panes"));
            out.push(Row::stop("agents.panes", Kind::Toggle { title: "Let agents arrange my panes".into(), on: data.panes_agents }));
            // VEL-105 step 4: Not @handle for each held back, Not this agent…, Swift's footer (agents.rs)
            crate::agents::panes_rows(data, &mut out);
            if !profiles.is_empty() {
                out.push(Row::section("Agent profiles"));
                for (i, e) in ordered(&profiles).iter().enumerate() {
                    out.push(extension_row(e, (i == 0).then(|| "agents.profiles".to_string())));
                }
                out.push(Row::note("Agents packaged to share. /spawn <name> --profile <profile> makes an agent from one on a machine it's added to."));
            }
        }
        Page::Machines => match crate::awake::shown(data) {
            Some(m) => {
                let several = next_board::awake::machines(&data.nodes).len() > 1;
                crate::awake::page(data, &m, several, &mut out);
            }
            None => {
                out.push(Row::section("Machines"));
                crate::awake::list(data, &mut out);
                if data.nodes.is_empty() {
                    out.push(Row::info(Some("machines.list".into()), "No machine has checked in yet.", vec!["`pointman init` on a machine adds its node.".into()], None));
                }
                out.push(Row::note("Each machine's own settings, kept in its node.toml. Changes reach an offline machine when it's back."));
            }
        },
        Page::Security => {
            // dd-security (VEL-105 step 3): Machine keys and Vault, or a vault item's own page in the page's place
            if crate::security::rows(data, &mut out) {
                return out;
            }
            out.push(Row::section("Workspace"));
            // the workspace's owners and admins pick it (←→), as Swift's picker; everyone else reads it
            match data.trace_days {
                Some(days) if data.owns_workspace => {
                    let all = trace_choices(days);
                    let current = all.iter().position(|d| *d == days).unwrap_or_default();
                    let options = all.into_iter().map(trace_words).collect();
                    out.push(Row::stop("security.traces", Kind::Choice { title: "Traces kept for".into(), options, current }));
                }
                kept => {
                    let kept = kept.map(trace_words).unwrap_or_else(|| "Not known yet".into());
                    out.push(Row::info(Some("security.traces".into()), "Traces kept for", vec![kept], None));
                }
            }
            // TraceKeep.footer: to those who can't change it, who can (not before it's known, as Swift's)
            let who = if data.owns_workspace || data.trace_days.is_none() { "" } else { " The workspace's owners and admins change it." };
            out.push(Row::note(&format!("After this long, agents' runs lose their words and logs: prompts, replies, thinking, tool calls and results. Their shape stays: tools, timings, tokens and cost.{who}")));
        }
        Page::Advanced => {
            out.push(Row::section("Connection"));
            let c = &data.connection;
            out.push(Row::info(Some("advanced.connection".into()), "Board", vec![if c.board.is_empty() { "Not connected".into() } else { c.board.clone() }], None));
            out.push(Row::info(None, "Updates", vec![if c.live { "Live".into() } else { "Polling".into() }], None));
            if let Some(v) = &c.core_version {
                out.push(Row::info(None, "Core's version", vec![v.clone()], None));
            }
            out.push(test_board_row(data.test_board.as_ref()));
            out.push(Row::section("Storage"));
            // what's measured is the settings file's folder: layouts.json and drafts.json sit beside it
            let size = data.storage.as_ref().map_or_else(|| "Measuring…".to_string(), Storage::words);
            let folder = file.rsplit_once('/').map_or(file, |(d, _)| d).to_string();
            out.push(Row { id: Some("advanced.storage".into()), kind: Kind::Info { title: "Pointman Next's own".into(), lines: vec![size, folder], badge: None, mono: false } });
            // VEL-105 step 5: images' copies and downloaded files, and clearing them, as Swift's StorageSection
            if let Some((images, downloads)) = &data.media {
                out.push(Row::info(None, "Images", vec![], Some((crate::storage::size_words(images.bytes), Tone::Plain))));
                out.push(Row::info(None, "Downloaded files", vec![], Some((crate::storage::size_words(downloads.bytes), Tone::Plain))));
            }
            if data.keeps_media {
                out.push(Row::stop(CLEAR_IMAGES, Kind::Button { title: "Clear Images".into(), role: ButtonRole::Plain, enabled: true }));
                out.push(Row::stop(CLEAR_ALL, Kind::Button { title: "Clear Everything, Downloads Too".into(), role: ButtonRole::Destructive, enabled: true }));
            }
            out.push(Row::note("Its own folder holds its settings, pane layouts, reply drafts and downloaded files. Images come back as you scroll to them. Downloaded files are kept to open offline."));
            out.push(Row::section("Settings file"));
            out.push(Row { id: Some("advanced.files".into()), kind: Kind::Info { title: "This Mac's".into(), lines: vec![file.to_string()], badge: None, mono: true } });
            out.push(Row::note("Theme, zoom, notifications and vim keys. The app takes a change made by hand within a couple of seconds."));
            out.push(Row::section("About"));
            out.push(Row::info(Some("advanced.about".into()), "Pointman Next", vec![format!("Version {}", env!("CARGO_PKG_VERSION")), "The Mac app on GPUI".into()], None));
        }
    }
    out
}

/// Advanced's Test board row, read-only: Off, or its host with where its token was found (never the token), or why
/// it isn't open.
fn test_board_row(test_board: Option<&TestBoard>) -> Row {
    let id = Some("advanced.test-board".to_string());
    let Some(t) = test_board else { return Row::info(id, "Test board", vec!["Off".into()], None) };
    let lines = std::iter::once(t.host.clone()).chain(t.token.clone()).chain(t.problem.clone()).collect();
    let badge = if t.problem.is_some() { ("Not open", Tone::Alert) } else { ("On", Tone::Warm) };
    Row::info(id, "Test board", lines, Some((badge.0.into(), badge.1)))
}

/// Your keys (the board's `your_keys`) as Keys' clash check takes them, with `id`'s set to `list` (`None`: its own
/// again).
pub fn keys_with(yours: &HashMap<String, Vec<String>>, id: &str, list: Option<&[String]>) -> HashMap<String, Vec<String>> {
    let mut values = yours.clone();
    let key = format!("{}{id}", next_board::KEYS_PREFIX);
    match list {
        Some(l) => {
            values.insert(key, l.to_vec());
        }
        None => {
            values.remove(&key);
        }
    }
    values
}

/// A Today section's name as the row lists it (TodayOrder.short): core's in a word or two, an extension's
/// (`ext:github/reviews`) by its name, its first letter capital.
pub fn today_short(id: &str) -> String {
    match id {
        "rings" => "Summary".into(),
        "needs_you" => "Needs you".into(),
        "todos" => "Todos".into(),
        "done" => "Done".into(),
        "pinned" => "Pinned".into(),
        _ => {
            let name = id.strip_prefix("ext:").and_then(|r| r.split_once('/')).map_or(id, |(_, n)| n);
            let words = name.replace(['_', '-'], " ");
            let mut c = words.chars();
            c.next().map_or(String::new(), |f| f.to_uppercase().chain(c).collect())
        }
    }
}

/// Today's sections as the row says them (TodayOrder.summary): in order, once each; past `most`, how many more.
pub fn today_summary(order: &[String], most: usize) -> String {
    let mut ids: Vec<&str> = vec![];
    for id in order.iter().map(String::as_str).filter(|s| !s.is_empty()) {
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    if ids.is_empty() {
        return "None, just the date".into();
    }
    let names = ids.iter().take(most).map(|id| today_short(id)).collect::<Vec<_>>().join(", ");
    if ids.len() > most { format!("{names} +{}", ids.len() - most) } else { names }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data() -> Data {
        Data::of(&next_board::FixtureBoard::new())
    }

    fn all(page: Page, s: &Settings) -> Vec<Row> {
        all_with(page, s, &HashMap::new())
    }

    /// with your keys from core
    fn all_with(page: Page, s: &Settings, yours: &HashMap<String, Vec<String>>) -> Vec<Row> {
        let mut k = Keys::builtin();
        k.adopt(yours);
        rows(page, &data(), s, &k, "/tmp/settings.toml")
    }

    fn inbox_opt_cmd_9() -> HashMap<String, Vec<String>> {
        [("app.keys.go.inbox".to_string(), vec!["opt+cmd+9".to_string()])].into()
    }

    fn ids(rows: &[Row]) -> Vec<String> {
        rows.iter().filter_map(|r| r.id.clone()).collect()
    }

    #[test]
    fn every_items_row_is_on_its_page() {
        let s = Settings::default();
        for item in crate::pages::ITEMS {
            assert!(ids(&all(item.page, &s)).contains(&item.id.to_string()), "{} isn't on {:?}", item.id, item.page);
        }
    }

    #[test]
    fn stops_are_unique_on_each_page() {
        let s = Settings::default();
        for p in Page::ALL {
            let mut v = ids(&all(p, &s));
            let n = v.len();
            v.sort();
            v.dedup();
            assert_eq!(v.len(), n, "{p:?}");
            assert!(n > 0, "{p:?} has a stop");
        }
    }

    #[test]
    fn account_shows_you_your_devices_and_waiting() {
        let rows = all(Page::Account, &Settings::default());
        assert!(matches!(&rows[0].kind, Kind::Card { initials, title, .. } if initials == "JB" && title == "James Briggs"));
        let board = rows.iter().find(|r| r.id.as_deref() == Some("account.board")).unwrap();
        assert!(matches!(&board.kind, Kind::Info { lines, badge: Some((b, Tone::Good)), .. } if lines[0] == "pointman.ai" && b == "Live"));
        assert_eq!(data().waiting(Page::Account), 1);
        assert_eq!(data().waiting(Page::Security), 2);
    }

    #[test]
    fn general_has_your_notifications_and_zoom() {
        let s = Settings::parse("zoom = 1.25\nnotifications = false\n");
        let rows = all(Page::General, &s);
        assert!(rows.iter().any(|r| matches!(&r.kind, Kind::Toggle { on: false, .. })));
        let zoom = rows.iter().find_map(|r| match &r.kind {
            Kind::Choice { title, options, current } if title == "Zoom" => Some(options[*current].clone()),
            _ => None,
        });
        assert_eq!(zoom.as_deref(), Some("125%"));
        assert_eq!(zoom_words().first().map(String::as_str), Some("50%"));
    }

    #[test]
    fn the_theme_in_force_is_picked() {
        let rows = all(Page::Appearance, &Settings::parse("theme = \"day\""));
        let Kind::Themes { options, current } = &rows.iter().find(|r| r.id.is_some()).unwrap().kind else { panic!() };
        assert_eq!(options[0], "automatic");
        assert_eq!(options[*current], "day");
        assert_eq!(theme_name("day"), "Day");
        assert_eq!(theme_name("automatic"), "Automatic");
    }

    #[test]
    fn keys_list_every_mac_action_with_yours() {
        let s = Settings::default();
        let rows = all_with(Page::Keys, &s, &inbox_opt_cmd_9());
        let k = Keys::builtin();
        let n = k.actions_here().count();
        assert_eq!(rows.iter().filter(|r| matches!(r.kind, Kind::Key { .. })).count(), n);
        let inbox = rows.iter().find_map(|r| match &r.kind {
            Kind::Key { action, keys, default, .. } if action == "go.inbox" => Some((keys.clone(), *default)),
            _ => None,
        });
        assert_eq!(inbox, Some((vec!["⌥⌘9".to_string()], false)));
        assert!(rows.iter().any(|r| matches!(&r.kind, Kind::Section(t) if t == "Keys: In the Sidebar")));
    }

    /// VEL-105 (velocity's stills): an extension's lines go under its name, as Swift's ExtensionRow and McpServerRow,
    /// not on the right as a key's note does; a line never ends in a dot (an MCP server with no URL yet).
    #[test]
    fn extensions_have_their_lines_under_their_names() {
        let names: Vec<String> = data().extensions.iter().map(|e| e.name.clone()).collect();
        let rows = all(Page::Agents, &Settings::default());
        let ext: Vec<&Row> = rows.iter().filter(|r| matches!(&r.kind, Kind::Info { title, .. } if names.contains(title))).collect();
        assert!(ext.len() >= 5, "{ext:?}");
        for r in &ext {
            assert!(r.id.as_deref().is_some_and(stacked), "{r:?}");
            let Kind::Info { lines, .. } = &r.kind else { unreachable!() };
            assert!(lines.iter().all(|l| !l.trim_end().ends_with('·')), "{lines:?}");
        }
        for r in all(Page::Security, &Settings::default()) {
            assert!(!r.id.as_deref().is_some_and(stacked), "{r:?}: Privacy & Security keeps LabeledContent's");
        }
    }

    #[test]
    fn extensions_needing_you_come_first() {
        let rows = all(Page::Agents, &Settings::default());
        let first = rows.iter().find(|r| r.id.as_deref() == Some("agents.extensions")).unwrap();
        let Kind::Info { title, badge, .. } = &first.kind else { panic!() };
        assert!(title == "DaVinci Resolve" || title == "Linear", "{title}");
        assert_eq!(badge.as_ref().unwrap().1, Tone::Alert);
        let gh = data().extensions.into_iter().find(|e| e.id == "github").unwrap();
        assert_eq!(place(&gh), "In core, so it works with every machine off");
        let profile = data().extensions.into_iter().find(|e| e.id == "reviewer").unwrap();
        assert_eq!(place(&profile), "On mac-m4 · @shipwright is from it");
        assert!(rows.iter().any(|r| matches!(&r.kind, Kind::Section(t) if t == "Agent profiles")));
    }

    #[test]
    fn machines_online_first_with_keep_awake() {
        let rows = all(Page::Machines, &Settings::default());
        let infos: Vec<(&String, &Vec<String>, Option<&String>)> = rows
            .iter()
            .filter_map(|r| match &r.kind {
                Kind::Info { title, lines, badge, .. } => Some((title, lines, badge.as_ref().map(|b| &b.0))),
                _ => None,
            })
            .collect();
        assert_eq!(infos.iter().map(|i| i.0.as_str()).collect::<Vec<_>>(), ["jamess-macbook-air", "mac-m4", "nixos"]);
        let m4 = infos.iter().find(|i| i.0 == "mac-m4").unwrap();
        assert_eq!((m4.1[0].as_str(), m4.2.map(String::as_str)), ("Kept awake · 2 agent runs", Some("Awake")));
        assert_eq!(infos[2].2.map(String::as_str), Some("Offline"));
        assert_eq!(ids(&rows), ["machines.list", "machines.machine.mac-m4", "machines.machine.nixos"]);
    }

    #[test]
    fn vault_rows_carry_names_kinds_who_last_use_and_expiry_in_this_macs_time() {
        // an item with every field core can send set, each to words of its own
        let full: pb::Secret = serde_json::from_value(serde_json::json!({
            "name": "NAME_ONE", "id": "secret_7", "note": "the note", "kind": "KIND_ENV", "keys": ["KEY_WORD"],
            "createdBy": {"id": "mem_7", "name": "creator-word"}, "createdAt": "2026-10-01T00:00:00Z", "version": 9,
            "expiresAt": "2026-12-01T10:00:00Z", "expired": false,
            "access": [{"id": "mem_8", "name": "access-word"}], "machines": [{"id": "machine_8", "name": "sealed-word"}],
            "versions": [{"id": "sec_77", "secret": {"name": "NAME_ONE"}, "version": 9, "storedBy": {"id": "mem_9", "name": "stored-word"},
                          "machine": {"id": "machine_9", "name": "version-machine-word"}, "at": "2026-10-01T00:00:00Z",
                          "expiresAt": "2026-12-01T10:00:00Z", "status": "STATUS_READY"}],
            "log": [{"action": "ACTION_RUN", "version": 9, "by": {"id": "mem_10", "name": "user-word"},
                     "machine": {"id": "machine_10", "name": "use-machine-word"}, "detail": "detail-word", "at": "2026-11-01T00:00:00Z"}]
        }))
        .unwrap();
        let bare: pb::Secret = serde_json::from_value(serde_json::json!({"name": "NAME_TWO", "kind": "KIND_VALUE"})).unwrap();
        // a Mac 8 hours east of UTC: the times are its own (loupe: a time reads as local to whoever sees it)
        let awake = crate::awake::Here { offset: 8 * 3600, ..Default::default() };
        let data = Data { secrets: vec![full, bare], awake, ..Data::default() };
        let rows = rows(Page::Security, &data, &Settings::default(), &Keys::builtin(), "/tmp/settings.toml");
        let vault: Vec<&Row> = rows.iter().filter(|r| r.id.as_deref().is_some_and(|i| i == "security.vault" || i.starts_with("security.vault."))).collect();
        assert_eq!(vault.len(), 2);
        assert_eq!(vault[0].id.as_deref(), Some("security.vault"));
        assert_eq!(vault[1].id.as_deref(), Some("security.vault.NAME_TWO"));
        let said = |r: &Row| match &r.kind {
            Kind::Info { title, lines, badge, mono } => {
                assert!(!mono);
                let mut all = vec![title.clone()];
                all.extend(lines.iter().cloned());
                all.extend(badge.iter().map(|b| b.0.clone()));
                all
            }
            k => panic!("a vault row is something to read, not {k:?}"),
        };
        // Vault.swift's summary under the name: who can use it, then the latest use and when, 00:00 UTC as 08:00 here;
        // and the expiry, 10:00 UTC as 18:00
        assert_eq!(
            said(vault[0]),
            [
                "NAME_ONE",
                "An .env",
                "@access-word · @user-word ran a command with v9 on use-machine-word · 2026-11-01 08:00",
                "Expires 2026-12-01 18:00"
            ],
            "no note: the Mac's row has none"
        );
        assert_eq!(said(vault[1]), ["NAME_TWO", "A value"], "nobody listed and never used: no summary line");
        let words = format!("{:?}", vault);
        for never in ["the note", "KEY_WORD", "creator", "sealed-word", "version-machine", "sec_77", "stored-word", "detail-word", "secret_7", "10:00"] {
            assert!(!words.contains(never), "{never} in {words}");
        }
        // none stored: says so, and is still the stop a search lands on
        let empty = super::rows(Page::Security, &Data::default(), &Settings::default(), &Keys::builtin(), "/tmp/settings.toml");
        let none = empty.iter().find(|r| r.id.as_deref() == Some("security.vault")).unwrap();
        assert!(matches!(&none.kind, Kind::Info { title, lines, .. } if title == "Nothing stored yet" && lines.is_empty()));
        let traces = empty.iter().find(|r| r.id.as_deref() == Some("security.traces")).unwrap();
        assert!(matches!(&traces.kind, Kind::Info { lines, .. } if lines[0] == "Not known yet"));
    }

    #[test]
    fn no_terminals_open_says_so_and_keeps_the_settings_rows() {
        let rows = rows(Page::Terminals, &Data::default(), &Settings::default(), &Keys::builtin(), "/tmp/settings.toml");
        assert_eq!(ids(&rows), ["terminals.list", "terminals.app", "terminals.on-exit", "terminals.theme", "terminals.opacity"]);
        assert!(matches!(&rows[1].kind, Kind::Info { title, .. } if title == "None open"));
        // the Mac's sections, its headings and its footers, in its order
        let words: Vec<String> = rows
            .iter()
            .filter_map(|r| match &r.kind {
                Kind::Section(t) => Some(format!("# {t}")),
                Kind::Note(t) => Some(t.split(':').next().unwrap().to_string()),
                _ => None,
            })
            .collect();
        assert_eq!(words, [
            "# Your terminals",
            "Open on your machines now, from all your devices. The Terminals screen shows one, and opens one like it here.",
            "# On this Mac",
            "In your own app, the terminal opens beside Pointman and stays linked",
            "# Terminal panes",
            "Below 100%, the theme's backdrop shows behind a terminal's text. These follow you to each of your devices and to ~/.config/pointman/app.toml, unless a group's or a device's file there sets one.",
        ]);
    }

    #[test]
    fn open_terminals_in_offers_the_apps_on_this_mac_and_picks_the_files() {
        use next_board::TerminalApp;
        let row = |data: &Data, app: &str| {
            let s = Settings { terminal_app: app.into(), ..Settings::default() };
            rows(Page::Terminals, data, &s, &Keys::builtin(), "/tmp/settings.toml").into_iter().find(|r| r.id.as_deref() == Some("terminals.app")).unwrap().kind
        };
        // a board that can't ask macOS: the pane only
        let only = row(&Data::default(), "ghostty");
        assert!(matches!(&only, Kind::Choice { title, options, current: 0 } if title == "Open terminals in" && options == &["Pointman"]), "{only:?}");
        let data = Data { terminal_apps: vec![TerminalApp::Pointman, TerminalApp::Ghostty, TerminalApp::Terminal], ..Data::default() };
        let mac = row(&data, "terminal");
        assert!(matches!(&mac, Kind::Choice { options, current: 2, .. } if options == &["Pointman", "Ghostty", "Terminal"]), "{mac:?}");
        assert!(matches!(row(&data, "kitty"), Kind::Choice { current: 0, .. }), "not installed: the pane, where it opens");
        assert!(matches!(row(&data, "pointman"), Kind::Choice { current: 0, .. }));
        assert!(wraps("terminals.app"), "←→ go round, as Swift's `cycled`");
    }

    #[test]
    fn the_terminal_themes_are_the_macs_choices_and_one_it_doesnt_offer_is_automatic() {
        let themes = terminal_themes();
        assert_eq!(themes[0], ("auto".to_string(), "Automatic".to_string()), "Automatic first");
        // every theme with a [terminal] of its own, by name, and none without
        let names: Vec<&str> = themes[1..].iter().map(|(_, n)| n.as_str()).collect();
        let mut sorted = names.clone();
        sorted.sort_by_key(|n| n.to_lowercase());
        assert_eq!(names, sorted, "by name");
        for (id, _) in &themes[1..] {
            assert!(next_theme::theme::named(id).unwrap().terminal.is_some(), "{id} has terminal colours");
        }
        assert!(themes.iter().any(|(id, name)| id == "amber" && name == "Amber"));
        assert!(!themes.iter().any(|(id, _)| id == "night" || id == "day"), "no [terminal]: not a choice");
        assert_eq!(themes.len(), 1 + next_theme::theme::all().iter().filter(|p| p.terminal.is_some()).count());
        assert_eq!(terminal_theme_name("amber"), "Amber");
        assert_eq!(terminal_theme_name("auto"), "Automatic");
        assert_eq!(terminal_theme_name("nope"), "Automatic", "one it doesn't know");
        assert_eq!(terminal_theme_name("night"), "Automatic", "one it doesn't offer");
        assert_eq!((percent(1.), percent(0.6), percent(0.1), percent(0.555)), ("100%".into(), "60%".into(), "10%".into(), "56%".into()));
        assert_eq!((on_exit_words(next_board::OnExit::Close), on_exit_words(next_board::OnExit::Retry)), ("Close its pane", "Back to Open a terminal"));
    }

    /// Read-only: Off, or its host and where its token is (never the token), or why it isn't open.
    #[test]
    fn the_test_board_row_says_which_and_whether_its_token_is_there() {
        let s = Settings::default();
        let k = Keys::builtin();
        let row = |t: Option<TestBoard>| {
            let data = Data { test_board: t, ..data() };
            rows(Page::Advanced, &data, &s, &k, "/tmp/settings.toml").into_iter().find(|r| r.id.as_deref() == Some("advanced.test-board")).unwrap().kind
        };
        let info = |k: Kind| match k {
            Kind::Info { title, lines, badge, .. } => (title, lines, badge),
            other => panic!("{other:?}"),
        };
        assert_eq!(info(row(None)), ("Test board".into(), vec!["Off".to_string()], None));
        let on = TestBoard { host: "test.pointman.network".into(), token: Some("Token in the Keychain".into()), problem: None };
        assert_eq!(info(row(Some(on))), ("Test board".into(), vec!["test.pointman.network".to_string(), "Token in the Keychain".into()], Some(("On".into(), Tone::Warm))));
        let no_token = TestBoard { host: "test.pointman.network".into(), token: None, problem: Some("no token for test.pointman.network: …".into()) };
        assert_eq!(info(row(Some(no_token))).1, vec!["test.pointman.network".to_string(), "no token for test.pointman.network: …".into()]);
        let refused = TestBoard { host: "james.pointman.network".into(), token: None, problem: Some("james.pointman.network is James's real board: a test board can never be it".into()) };
        let (_, lines, badge) = info(row(Some(refused)));
        assert_eq!(lines, vec!["james.pointman.network".to_string(), "james.pointman.network is James's real board: a test board can never be it".into()]);
        assert_eq!(badge, Some(("Not open".into(), Tone::Alert)));
        // it sits under the board it's in place of
        let ids = ids(&all(Page::Advanced, &s));
        assert_eq!(&ids[..2], ["advanced.connection".to_string(), "advanced.test-board".into()]);
    }

    #[test]
    fn your_keys_for_the_clash_check() {
        let yours = inbox_opt_cmd_9();
        let v = keys_with(&yours, "go.search", Some(&["cmd+j".to_string()]));
        assert_eq!(v["app.keys.go.inbox"], vec!["opt+cmd+9"]);
        assert_eq!(v["app.keys.go.search"], vec!["cmd+j"]);
        assert!(!keys_with(&yours, "go.inbox", None).contains_key("app.keys.go.inbox"));
    }
}
