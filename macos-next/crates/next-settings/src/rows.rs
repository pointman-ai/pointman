//! Each page as rows, built from what the board says, the settings file and the keys: what the view draws and the
//! keys move through, kept apart from drawing so it's tested without a window. A row with an `id` is a stop: ↑↓
//! land on it, Return and ←→ act on it.

use std::collections::HashMap;

use next_actions::Keys;
use next_board::{Board, Connection, Device, Extension, Machine, Member, Node, pb};
use next_theme::settings::Settings;

use crate::pages::Page;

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
}

impl Data {
    pub fn of(board: &dyn Board) -> Data {
        Data {
            me: board.me(),
            profile: board.profile(),
            connection: board.connection(),
            devices: board.devices(),
            apps: board.apps(),
            nodes: board.nodes(),
            machine_keys: board.machine_keys(),
            extensions: board.extensions(),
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
    /// the themes, as a grid of swatches: "automatic" then every theme's id
    Themes { options: Vec<String>, current: usize },
    /// an action and its keys in force
    Key { action: String, name: String, keys: Vec<String>, default: bool, doc: String },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    /// its stop's id (a search's target, the a11y tree's name for it); None: not a stop
    pub id: Option<String>,
    pub kind: Kind,
}

impl Row {
    fn stop(id: impl Into<String>, kind: Kind) -> Row {
        Row { id: Some(id.into()), kind }
    }
    fn plain(kind: Kind) -> Row {
        Row { id: None, kind }
    }
    fn section(t: &str) -> Row {
        Row::plain(Kind::Section(t.into()))
    }
    fn note(t: &str) -> Row {
        Row::plain(Kind::Note(t.into()))
    }
    fn info(id: Option<String>, title: &str, lines: Vec<String>, badge: Option<(String, Tone)>) -> Row {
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

/// The group heading of an action's keys (Keys.swift's groupName).
pub fn group_name(group: &str) -> String {
    match group {
        "sidebar" => "In the Sidebar".into(),
        "list" => "In the Thread List".into(),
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
        Some(KIND_CLIENT) => "Client",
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

fn awake_words(n: &Node) -> Option<String> {
    let a = n.awake.as_option()?;
    use pb::keep_awake::Mode::*;
    let mode = match a.mode.as_known() {
        Some(MODE_OFF) => "Off",
        Some(MODE_WORKING) => "While agents work",
        Some(MODE_ALWAYS) => "Always",
        Some(MODE_SCHEDULE) => "On a schedule",
        _ => "Not set",
    };
    let now = if a.holding { "awake now" } else { "may sleep" };
    let mut s = format!("Keep awake: {mode}, {now}");
    if !a.why.is_empty() {
        s += &format!(" ({})", a.why);
    }
    if let Some(b) = &a.blocked {
        s += &format!(", held back: {b}");
    }
    Some(s)
}

fn node_row(n: &Node, id: String) -> Row {
    let mut lines = vec![];
    let mut head = n.platform.clone().unwrap_or_default();
    if let Some(v) = &n.version {
        head += &format!("{}node {v}", if head.is_empty() { "" } else { " · " });
    }
    if let Some(d) = n.disk_free_gb {
        head += &format!(" · {d:.0} GB free");
    }
    lines.push(head);
    if let Some(a) = awake_words(n) {
        lines.push(a);
    }
    if let Some(h) = n.awake.as_option().and_then(|a| a.hint.clone()) {
        lines.push(h);
    }
    let running = n.extensions.iter().filter(|e| e.state.as_deref() == Some("running")).count();
    let failed: Vec<String> = n.extensions.iter().filter(|e| e.state.as_deref() == Some("failed")).map(|e| e.id.clone()).collect();
    let mut ext = format!("{} extension{} running", running, if running == 1 { "" } else { "s" });
    if !failed.is_empty() {
        ext += &format!(", {} failing", list(&failed));
    }
    if !n.sessions.is_empty() {
        let agents: Vec<String> = n.sessions.iter().filter_map(|s| s.agent.as_option().map(|a| format!("@{}", a.name))).collect();
        ext += &format!(" · {} agent session{}: {}", agents.len(), if agents.len() == 1 { "" } else { "s" }, list(&agents));
    }
    lines.push(ext);
    let badge = if n.online {
        if failed.is_empty() { ("Online".to_string(), Tone::Good) } else { ("Online, a failure".to_string(), Tone::Warm) }
    } else {
        (at(n.last_seen_at.as_option().map(|t| t.seconds)).map(|t| format!("Offline since {t}")).unwrap_or_else(|| "Offline".into()), Tone::Alert)
    };
    let name = n.machine.as_option().map(|m| m.name.clone()).filter(|s| !s.is_empty()).unwrap_or_else(|| n.name.clone());
    Row::info(Some(id), &name, lines, Some(badge))
}

fn machine_key_row(m: &Machine, id: String) -> Row {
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
            let c = &data.connection;
            let board = if c.board.is_empty() { "Not connected".to_string() } else { host(&c.board) };
            out.push(Row::info(
                Some("account.board".into()),
                "Board",
                vec![board],
                Some(if c.live { ("Live".into(), Tone::Good) } else { ("Polling".into(), Tone::Warm) }),
            ));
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
            }
            out.push(Row::note("Letting a device in and removing one are signed by this device: not in Pointman Next yet."));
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
            }
            if data.apps.is_empty() {
                out.push(Row::info(Some("account.sign-ins".into()), "None", vec![], None));
            }
        }
        Page::General => {
            out.push(Row::section("Notifications"));
            out.push(Row::stop(
                "general.notifications",
                Kind::Toggle { title: "Banners for mentions, DMs and replies in your threads".into(), on: settings.notifications },
            ));
            out.push(Row::section("Zoom"));
            let steps = next_theme::zoom::steps();
            let now = next_theme::zoom::snap(settings.zoom);
            let current = steps.iter().position(|s| (s - now).abs() < 0.001).unwrap_or(5);
            out.push(Row::stop("general.zoom", Kind::Choice { title: "Zoom".into(), options: zoom_words(), current }));
            out.push(Row::note("Zoom is this Mac's, as View › Zoom In (⌘+) and Zoom Out (⌘−) set it."));
            out.push(Row::section("Reply box"));
            out.push(Row::stop("general.vim", Kind::Toggle { title: "Vim keys".into(), on: settings.vim }));
            out.push(Row::note("Esc for normal mode, i to type again, as in Vim. The open reply box switches at once."));
        }
        Page::Appearance => {
            out.push(Row::section("Theme"));
            let options = theme_ids();
            let current = options.iter().position(|t| *t == settings.theme).unwrap_or(0);
            out.push(Row::stop("appearance.theme", Kind::Themes { options, current }));
            out.push(Row::note("Automatic is Day by day and Night by night, as the Mac's appearance is. The theme is this Mac's own."));
        }
        Page::Keys => {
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
                "↑↓ to move, Return to record a key in place of its keys, + to add one, ⌫ for none, D for its own, Esc to stop recording. A second key within a second makes a sequence, as ⌃W then H. Yours are kept in the settings file.",
            ));
        }
        Page::Terminals => {
            out.push(Row::section("Terminals"));
            out.push(Row::info(Some("terminals.app".into()), "Terminal settings", vec!["Come with the terminal pane: not in Pointman Next yet.".into()], None));
        }
        Page::Agents => {
            let (profiles, rest): (Vec<Extension>, Vec<Extension>) =
                data.extensions.iter().cloned().partition(|e| e.kind == pb::extension::Kind::KIND_PROFILE);
            out.push(Row::section("Extensions"));
            for (i, e) in ordered(&rest).iter().enumerate() {
                out.push(extension_row(e, (i == 0).then(|| "agents.extensions".to_string())));
            }
            if rest.is_empty() {
                out.push(Row::info(Some("agents.extensions".into()), "None yet", vec![], None));
            }
            out.push(Row::note("Anything added to Pointman, MCP servers and the clients agents run on too. Some run on your machines' nodes, some in core. Adding, removing and signing in: not in Pointman Next yet."));
            if !profiles.is_empty() {
                out.push(Row::section("Agent profiles"));
                for (i, e) in ordered(&profiles).iter().enumerate() {
                    out.push(extension_row(e, (i == 0).then(|| "agents.profiles".to_string())));
                }
                out.push(Row::note("Agents packaged to share. /spawn <name> --profile <profile> makes an agent from one on a machine it's added to."));
            }
        }
        Page::Machines => {
            out.push(Row::section("Machines"));
            let mut nodes = data.nodes.clone();
            nodes.sort_by_key(|n| (!n.online, n.name.to_lowercase()));
            for (i, n) in nodes.iter().enumerate() {
                out.push(node_row(n, if i == 0 { "machines.list".to_string() } else { format!("machines.node.{}", n.id) }));
            }
            if nodes.is_empty() {
                out.push(Row::info(Some("machines.list".into()), "No machines yet", vec!["`pointman init` on a machine adds its node.".into()], None));
            }
            out.push(Row::note("The machines whose nodes run your agents and extensions. Keep awake is each node's node.toml: changing it is not in Pointman Next yet."));
        }
        Page::Security => {
            out.push(Row::section("Machine keys"));
            for (i, m) in data.machine_keys.iter().enumerate() {
                out.push(machine_key_row(m, if i == 0 { "security.machines".to_string() } else { format!("security.machine.{}", m.name) }));
            }
            if data.machine_keys.is_empty() {
                out.push(Row::info(Some("security.machines".into()), "None yet", vec![], None));
            }
            out.push(Row::note("Machines whose agents can hold secrets. Approve one only if its fingerprint matches what it shows: `pointman machine fingerprint` on it. Approving: not in Pointman Next yet."));
        }
        Page::Advanced => {
            out.push(Row::section("Connection"));
            let c = &data.connection;
            out.push(Row::info(Some("advanced.connection".into()), "Board", vec![if c.board.is_empty() { "Not connected".into() } else { c.board.clone() }], None));
            out.push(Row::info(None, "Updates", vec![if c.live { "Live".into() } else { "Polling".into() }], None));
            if let Some(v) = &c.core_version {
                out.push(Row::info(None, "Core's version", vec![v.clone()], None));
            }
            out.push(Row::section("Settings file"));
            out.push(Row { id: Some("advanced.files".into()), kind: Kind::Info { title: "This Mac's".into(), lines: vec![file.to_string()], badge: None, mono: true } });
            out.push(Row::note("Theme, zoom, notifications, vim keys and your keys. The app takes a change made by hand within a couple of seconds."));
            out.push(Row::section("About"));
            out.push(Row::info(Some("advanced.about".into()), "Pointman Next", vec![format!("Version {}", env!("CARGO_PKG_VERSION")), "The Mac app on GPUI".into()], None));
        }
    }
    out
}

/// Your keys as Keys' clash check takes them, with `id`'s set to `list` (`None`: its own again).
pub fn keys_with(settings: &Settings, id: &str, list: Option<&[String]>) -> HashMap<String, Vec<String>> {
    let mut values: HashMap<String, Vec<String>> =
        settings.keys.iter().map(|(k, v)| (format!("app.keys.{}", k.trim_start_matches("app.keys.")), v.clone())).collect();
    let key = format!("app.keys.{id}");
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

#[cfg(test)]
mod tests {
    use super::*;

    fn data() -> Data {
        Data::of(&next_board::FixtureBoard::new())
    }

    fn all(page: Page, s: &Settings) -> Vec<Row> {
        let mut k = Keys::builtin();
        k.adopt(&s.keys);
        rows(page, &data(), s, &k, "/tmp/settings.toml")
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
            Kind::Choice { options, current, .. } => Some(options[*current].clone()),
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
        let s = Settings::parse("[keys]\n\"go.inbox\" = [\"opt+cmd+9\"]\n");
        let rows = all(Page::Keys, &s);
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
        let infos: Vec<(&String, &Vec<String>)> = rows
            .iter()
            .filter_map(|r| match &r.kind {
                Kind::Info { title, lines, .. } => Some((title, lines)),
                _ => None,
            })
            .collect();
        assert_eq!(infos.last().unwrap().0, "nixos");
        let m4 = infos.iter().find(|i| i.0 == "mac-m4").unwrap();
        assert!(m4.1.iter().any(|l| l.starts_with("Keep awake: While agents work, awake now")), "{:?}", m4.1);
        assert!(m4.1.iter().any(|l| l.contains("resolve failing")), "{:?}", m4.1);
    }

    #[test]
    fn your_keys_for_the_clash_check() {
        let s = Settings::parse("[keys]\n\"go.inbox\" = [\"opt+cmd+9\"]\n");
        let v = keys_with(&s, "go.search", Some(&["cmd+j".to_string()]));
        assert_eq!(v["app.keys.go.inbox"], vec!["opt+cmd+9"]);
        assert_eq!(v["app.keys.go.search"], vec!["cmd+j"]);
        assert!(!keys_with(&s, "go.inbox", None).contains_key("app.keys.go.inbox"));
    }
}
