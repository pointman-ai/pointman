//! What the workspace's extensions say of themselves, in the Swift apps' words (ios/MessageBoard/Support/Extensions.swift's
//! ExtensionList): what needs you, where each is, what it adds, and their order. Settings › Agents & Extensions and the
//! extensions manager (VEL-189) both say them from here.

use crate::agents_writes::{Change, installed_on, machines_words, runs_in_core};
use crate::{Extension, Node, pb};

/// The word for the programs agents run on (Claude Code, Codex CLI), said here alone: AGC-94 renames it.
pub const HARNESS: (&str, &str) = ("Harness", "Harnesses");

/// What kind of thing it is, in a word or two.
pub fn kind_word(e: &Extension) -> &'static str {
    use pb::extension::Kind::*;
    match e.kind.as_known() {
        Some(KIND_MCP) => "MCP server",
        Some(KIND_HARNESS) => HARNESS.0,
        Some(KIND_BEHAVIOUR) => "Behaviour",
        Some(KIND_PROFILE) => "Agent profile",
        Some(KIND_CONFIGURATION) => "Configuration",
        _ => "Extension",
    }
}

/// "a, b and c"
pub fn list(items: &[String]) -> String {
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

// ---------------------------------------------------------------- the manager's (VEL-189)

/// Whether it's installed: on a node, in core, or ready (Marketplace.isInstalled); an MCP server made here is, signed in to
/// or not.
pub fn installed(e: &Extension) -> bool {
    crate::mcp_writes::is_server(e) || !installed_on(e).is_empty() || runs_in_core(e) || e.state == pb::extension::State::STATE_READY
}

/// The kinds the manager filters by, with their words (Marketplace.kinds): what an extension is, then what it offers.
pub const KINDS: [(&str, &str); 10] = [
    ("pane", "Panes"),
    ("mcp", "MCP servers"),
    ("behavior", "Behaviours"),
    ("configuration", "Configuration"),
    ("harness", HARNESS.1),
    ("commands", "Commands"),
    ("video", "Video"),
    ("board", "Boards"),
    ("links", "Links"),
    ("profile", "Profiles"),
];

/// Whether it's one of kind `kind` (`KINDS`).
pub fn is_kind(e: &Extension, kind: &str) -> bool {
    use pb::extension::Kind::*;
    use pb::package::pane::Format::*;
    let format = |f| e.panes.iter().any(|p| p.format.as_known() == Some(f));
    match kind {
        "pane" => !e.panes.is_empty(),
        "mcp" => e.kind == KIND_MCP || e.mcp_server.is_set(),
        "behavior" => e.kind == KIND_BEHAVIOUR,
        "configuration" => e.kind == KIND_CONFIGURATION,
        "harness" => e.kind == KIND_HARNESS,
        "commands" => !e.commands.is_empty(),
        "video" => format(FORMAT_VIDEO),
        "board" => format(FORMAT_BOARD),
        "links" => !e.links.is_empty(),
        "profile" => e.kind == KIND_PROFILE,
        _ => false,
    }
}

/// How long one is Just added, from when its release came into the catalogue: 14 days.
pub const JUST_ADDED: i64 = 14 * 24 * 3600;

/// When its release came into the workspace's catalogue, in unix seconds; None for one of core's own or an MCP server.
pub fn added_at(e: &Extension) -> Option<i64> {
    e.source.as_option()?.added_at.as_option().map(|t| t.seconds)
}

/// An installed one's state, as its card says it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Badge {
    Working,
    NeedsYou,
    Update,
    Offline,
    Installed,
}

impl Badge {
    pub fn words(self) -> &'static str {
        match self {
            Badge::Working => "Working\u{2026}",
            Badge::NeedsYou => "Needs you",
            Badge::Update => "Update",
            Badge::Offline => "Offline",
            Badge::Installed => "Installed",
        }
    }
}

/// What most wants saying of it: a change on its way, what needs you, an update, every machine it's on off; None for one
/// that isn't installed.
pub fn badge(e: &Extension, online: &[String], working: bool) -> Option<Badge> {
    if working {
        return Some(Badge::Working);
    }
    if !installed(e) {
        return None;
    }
    let on = installed_on(e);
    Some(if problem(e).is_some() {
        Badge::NeedsYou
    } else if update_to(e).is_some() {
        Badge::Update
    } else if !on.is_empty() && !on.iter().any(|m| online.contains(m)) {
        Badge::Offline
    } else {
        Badge::Installed
    })
}

/// The online machines, once each, by name: where one can be added.
pub fn online(nodes: &[Node]) -> Vec<String> {
    let mut out: Vec<String> = nodes.iter().filter(|n| n.online).map(crate::ext_forms::machine_of).collect();
    out.sort();
    out.dedup();
    out
}

/// An extension on one machine, as its node says: the version there and how it is.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OnMachine {
    pub machine: String,
    pub version: Option<String>,
    /// running, starting, failed, off; installed for a harness
    pub state: Option<String>,
}

impl OnMachine {
    pub fn failed(&self) -> bool {
        self.state.as_deref() == Some("failed")
    }

    /// "0.9.1 · running"
    pub fn words(&self) -> String {
        let state = self.state.as_deref().map(|s| if s == "failed" { "not working" } else { s });
        [self.version.as_deref(), state].into_iter().flatten().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" \u{b7} ")
    }
}

/// Each machine with it, once (its first node that says), in the order core has them.
pub fn on_machines(e: &Extension) -> Vec<OnMachine> {
    let mut out: Vec<OnMachine> = vec![];
    for n in &e.nodes {
        let machine = n.machine.as_option().map(|m| m.name.clone()).filter(|m| !m.is_empty());
        let machine = machine.or_else(|| n.node.as_option().map(|x| x.id.clone())).unwrap_or_default();
        if !machine.is_empty() && !out.iter().any(|o| o.machine == machine) {
            out.push(OnMachine { machine, version: n.version.clone(), state: n.state.clone() });
        }
    }
    out
}

/// A pane an extension declares that's picked by hand, with no target (its manifest's `opens` has "menu"), as What
/// goes here? lists it (VEL-203; Swift's ExtensionPanes.MenuPane); or (`settings`) Next's own pane of the extension's
/// page in Settings (EXT-182).
#[derive(Clone, Debug, PartialEq)]
pub struct MenuPane {
    pub extension: String,
    pub pane: String,
    pub title: String,
    /// the extension's page in Settings, as a pane Next draws itself: no node needs to run the extension
    pub settings: bool,
}

/// A settings pane's `pane`: not one an extension declares, so never one it draws.
pub const SETTINGS_PANE: &str = "next.settings";

/// EXT-190: the page in Settings an installed extension declares (`[settings_page]`): its title (else the extension's
/// name, else its id) and its keys, in order. None: it declares none, lists no key, or no machine has it yet. (A
/// behaviour on a machine is still "available" until an agent has it on: its page is there all the same.)
pub fn settings_page(e: &Extension) -> Option<(String, Vec<String>)> {
    if e.state.as_known() == Some(pb::extension::State::STATE_AVAILABLE) && e.nodes.is_empty() {
        return None;
    }
    let page = e.settings_page.as_option()?;
    let keys: Vec<String> = page.keys.iter().filter(|k| !k.is_empty()).cloned().collect();
    if keys.is_empty() {
        return None;
    }
    let title = [page.title.trim(), e.name.trim(), e.id.as_str()].into_iter().find(|t| !t.is_empty()).unwrap_or_default();
    Some((title.to_string(), keys))
}

impl MenuPane {
    /// The spec it opens as, Swift's `.ext(extension, open: pane, target: [:])`: no machine, so core opens it where a
    /// node runs the extension.
    pub fn spec(&self) -> serde_json::Map<String, serde_json::Value> {
        let mut s = serde_json::Map::new();
        s.insert("extension".into(), self.extension.clone().into());
        s.insert("open".into(), self.pane.clone().into());
        s.insert("target".into(), serde_json::Value::Object(Default::default()));
        s
    }

    /// EXT-213: its spec on one machine (by name), as rota's names its machine (`rota_spec`).
    pub fn spec_on(&self, machine: &str) -> serde_json::Map<String, serde_json::Value> {
        let mut s = self.spec();
        s.insert("machine".into(), machine.into());
        s
    }
}

/// EXT-213: a machine a menu pane's list offers it on: its name, and why it can't open there now (None: it can).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PaneMachine {
    pub machine: String,
    pub why: Option<&'static str>,
}

/// EXT-213: the machines a menu pane's extension is on, as its machine list has them (Terminal's "Shell on …" rows): those
/// running it and online first, then the rest with why, each in core's order; and the row picked to start, the machine
/// last picked for it (`last`) while it can open there, else the first. None while it runs on one machine or none: it
/// opens as before, where core picks, with no list.
pub fn pane_machines(e: &Extension, online: &[String], last: Option<&str>) -> Option<(Vec<PaneMachine>, usize)> {
    let on = on_machines(e);
    if on.iter().filter(|o| o.state.as_deref() == Some("running")).count() < 2 {
        return None;
    }
    let why = |o: &OnMachine| match o.state.as_deref() {
        _ if !online.contains(&o.machine) => Some("offline"),
        Some("running") => None,
        Some("failed") => Some("not working"),
        Some("starting") => Some("starting"),
        _ => Some("not running"),
    };
    let mut rows: Vec<PaneMachine> = on.iter().map(|o| PaneMachine { machine: o.machine.clone(), why: why(o) }).collect();
    rows.sort_by_key(|r| r.why.is_some());
    let at = rows.iter().position(|r| r.why.is_none() && Some(r.machine.as_str()) == last).unwrap_or(0);
    Some((rows, at))
}

/// Each pane picked by hand that the extensions running now declare (in core, or on a node that says it's running), in
/// the list's order. Rota's accounts aren't one: What goes here? has them as a kind of its own (Swift's listedNatively).
/// EXT-182: after an extension's own, its page in Settings (`settings_page`) as a pane, running or not: Next draws it.
pub fn menu_panes(list: &[Extension]) -> Vec<MenuPane> {
    use pb::package::pane::Opens::OPENS_MENU;
    let runs = |e: &Extension| runs_in_core(e) || e.nodes.iter().any(|n| n.state.as_deref() == Some("running"));
    let mut out = vec![];
    for e in list {
        if runs(e) {
            for p in e.panes.iter().filter(|p| p.opens.iter().any(|o| o.as_known() == Some(OPENS_MENU))) {
                if (e.id.as_str(), p.id.as_str()) != ("rota", "accounts") {
                    let title = if p.title.is_empty() { p.id.clone() } else { p.title.clone() };
                    out.push(MenuPane { extension: e.id.clone(), pane: p.id.clone(), title, settings: false });
                }
            }
        }
        if let Some((title, _)) = settings_page(e) {
            out.push(MenuPane { extension: e.id.clone(), pane: SETTINGS_PANE.into(), title, settings: true });
        }
    }
    out
}

/// Whether version `a` comes before `b`, part by part as numbers ("0.9.0" before "0.10.0"); a prerelease before its
/// release. Something that isn't a version comes before nothing (Marketplace.older).
pub fn older(a: &str, b: &str) -> bool {
    fn parts(v: &str) -> Option<(Vec<u64>, String)> {
        let (core, pre) = v.strip_prefix('v').unwrap_or(v).split_once('-').unwrap_or((v.strip_prefix('v').unwrap_or(v), ""));
        let nums: Option<Vec<u64>> = core.split('.').map(|p| p.parse().ok()).collect();
        Some((nums?, pre.to_string()))
    }
    let (Some((x, xp)), Some((y, yp))) = (parts(a), parts(b)) else { return false };
    for i in 0..x.len().max(y.len()) {
        let (p, q) = (x.get(i).copied().unwrap_or(0), y.get(i).copied().unwrap_or(0));
        if p != q {
            return p < q;
        }
    }
    match (xp.is_empty(), yp.is_empty()) {
        (true, _) => false,
        (false, true) => true,
        (false, false) => xp < yp,
    }
}

/// The oldest version a machine has, else the catalogue's; None for one with none, or not one of its own (core's "1").
pub fn version(e: &Extension) -> Option<String> {
    let mut have: Vec<String> = on_machines(e).into_iter().filter_map(|o| o.version).filter(|v| !v.is_empty()).collect();
    have.sort_by(|a, b| if older(a, b) { std::cmp::Ordering::Less } else if older(b, a) { std::cmp::Ordering::Greater } else { std::cmp::Ordering::Equal });
    have.into_iter().next().or_else(|| Some(e.version.clone())).filter(|v| v.contains('.'))
}

/// The newer version the workspace's catalogue has, when a machine runs an older one. A harness's versions are its
/// machine's own, and one in core has none to update.
pub fn update_to(e: &Extension) -> Option<String> {
    if runs_in_core(e) || e.kind == pb::extension::Kind::KIND_HARNESS || e.version.is_empty() {
        return None;
    }
    on_machines(e).iter().any(|o| o.version.as_deref().is_some_and(|v| older(v, &e.version))).then(|| e.version.clone())
}

/// A change sent for an extension, and where it's got to: kept by the board, so it outlives the screen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Changing {
    pub change: Change,
    /// when it was sent, in unix seconds
    pub since: i64,
    /// core took it: the machines are next
    pub taken: bool,
    /// core's words, when it turned it down
    pub refused: Option<String>,
}

/// What a change's line says now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    Working(String),
    Done(String),
    Failed(String),
}

/// How long the machines have to say (Swift's 20 reads, 3 s apart), and how long a finished change is still said.
pub const MACHINES_HAVE: i64 = 60;
pub const SAID_FOR: i64 = 600;
pub const NOT_SAID: &str = "The machines haven't said yet. One that's off does it when it's back.";

/// Where a change is, from the workspace's list as it is now (`e`; None: it's left the list) and the machines online
/// (Swift's MarketplaceStore.act and ExtensionList.done). None once it's old news.
pub fn step(c: &Changing, e: Option<&Extension>, online: &[String], now: i64) -> Option<Step> {
    if now - c.since > SAID_FOR {
        return None;
    }
    if let Some(why) = &c.refused {
        return Some(Step::Failed(format!("Didn't go through: {why}")));
    }
    let on = e.map(on_machines).unwrap_or_default();
    // the machines it went to: those named, else every online one
    let to = |m: &Option<Vec<String>>| m.clone().unwrap_or_else(|| online.to_vec());
    let up = |m: &String| on.iter().any(|o| &o.machine == m && matches!(o.state.as_deref(), Some("running" | "installed")));
    let (names, doing, done, said) = match &c.change {
        Change::Add(m) => {
            let went = to(m);
            (machines_words(m), "Adding to", !went.is_empty() && went.iter().all(up), "Added to")
        }
        Change::Remove(m) => {
            let gone = match m {
                None => on.is_empty(),
                Some(list) => !on.iter().any(|o| list.contains(&o.machine)),
            };
            (machines_words(m), "Removing from", gone, "Removed from")
        }
        Change::Update(m) => {
            let newest = e.map(|e| e.version.clone()).unwrap_or_default();
            let left = on.iter().any(|o| m.contains(&o.machine) && o.version.as_deref().is_some_and(|v| older(v, &newest)));
            (list(m), "Updating on", !left, "Updated on")
        }
    };
    if !c.taken {
        return Some(Step::Working(format!("{doing} {names}\u{2026}")));
    }
    if done {
        return Some(Step::Done(format!("{said} {names}")));
    }
    let touched: Vec<String> = match &c.change {
        Change::Add(m) => to(m),
        Change::Update(m) => m.clone(),
        Change::Remove(_) => vec![],
    };
    let failing: Vec<String> = on.iter().filter(|o| o.failed() && touched.contains(&o.machine)).map(|o| o.machine.clone()).collect();
    // one failing before it was sent has a moment to come back
    if !failing.is_empty() && now - c.since > 10 {
        return Some(Step::Failed(format!("Not working on {}", list(&failing))));
    }
    if now - c.since > MACHINES_HAVE {
        return Some(Step::Failed(NOT_SAID.into()));
    }
    Some(Step::Working(format!("{doing} {names}: waiting for the machines\u{2026}")))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn ext(v: serde_json::Value) -> Extension {
        serde_json::from_value(v).unwrap()
    }

    fn on(machine: &str, state: &str, version: &str) -> serde_json::Value {
        json!({"node": {"id": "node_1"}, "machine": {"name": machine}, "state": state, "version": version})
    }

    #[test]
    fn the_panes_picked_by_hand_are_those_the_running_extensions_declare() {
        let pane = |id: &str, title: &str, opens: &[&str]| json!({"id": id, "title": title, "opens": opens});
        let list = [
            ext(json!({"id": "screen", "nodes": [on("mac-m4", "running", "0.6.0")], "panes": [pane("live", "Screen", &["OPENS_MENU", "OPENS_COMMAND"])]})),
            // opened only for something (a link, a command's target): not picked by hand
            ext(json!({"id": "linear", "nodes": [on("mac-m4", "running", "0.8.0")], "panes": [pane("board", "Linear", &["OPENS_COMMAND"])]})),
            // rota's accounts are the Rota kind; its other panes are its own rows
            ext(json!({"id": "rota", "nodes": [on("nixos", "running", "0.17.1")],
                       "panes": [pane("accounts", "Rota", &["OPENS_MENU"]), pane("board", "Rota board", &["OPENS_MENU"])]})),
            // no node runs it now
            ext(json!({"id": "cam", "nodes": [on("mac-m4", "off", "0.4.0")], "panes": [pane("live", "Camera", &["OPENS_MENU"])]})),
            ext(json!({"id": "trace", "runsIn": "RUNS_IN_CORE", "panes": [pane("trace", "Trace", &["OPENS_MENU"]), pane("live", "", &["OPENS_MENU"])]})),
        ];
        let got: Vec<(String, String, String)> = menu_panes(&list).into_iter().map(|p| (p.extension, p.pane, p.title)).collect();
        let want = [("screen", "live", "Screen"), ("rota", "board", "Rota board"), ("trace", "trace", "Trace"), ("trace", "live", "live")];
        assert_eq!(got, want.map(|(a, b, c)| (a.to_string(), b.to_string(), c.to_string())));
        let spec = menu_panes(&list)[0].spec();
        assert_eq!(serde_json::Value::Object(spec), json!({"extension": "screen", "open": "live", "target": {}}), "no machine: core picks one that runs it");
    }

    #[test]
    fn a_menu_pane_on_two_machines_lists_them_online_first_with_the_last_picked_to_start() {
        let e = ext(json!({"id": "screen", "nodes": [on("nixos", "off", "0.6.0"), on("air", "running", "0.6.0"), on("mac-m4", "running", "0.6.0"),
                                                       on("mini", "failed", "0.6.0"), on("away", "running", "0.6.0")]}));
        let online: Vec<String> = ["nixos", "air", "mac-m4", "mini"].map(String::from).to_vec();
        let (rows, at) = pane_machines(&e, &online, None).expect("three run it: a list");
        let got: Vec<(&str, Option<&str>)> = rows.iter().map(|r| (r.machine.as_str(), r.why)).collect();
        assert_eq!(got, [("air", None), ("mac-m4", None), ("nixos", Some("not running")), ("mini", Some("not working")), ("away", Some("offline"))]);
        assert_eq!(at, 0, "nothing picked yet: the first");
        assert_eq!(pane_machines(&e, &online, Some("mac-m4")).map(|l| l.1), Some(1), "the one picked last");
        assert_eq!(pane_machines(&e, &online, Some("away")).map(|l| l.1), Some(0), "not while it can't open there");
        // running on one machine (or none): no list, it opens straight away
        let one = ext(json!({"id": "screen", "nodes": [on("mac-m4", "running", "0.6.0"), on("nixos", "off", "0.6.0")]}));
        assert_eq!(pane_machines(&one, &online, None), None);
        let pane = MenuPane { extension: "screen".into(), pane: "live".into(), title: "Screen".into(), settings: false };
        assert_eq!(serde_json::Value::Object(pane.spec_on("nixos")), json!({"extension": "screen", "open": "live", "target": {}, "machine": "nixos"}));
    }

    #[test]
    fn an_installed_extensions_settings_page_is_a_pane_running_or_not() {
        let page = json!({"title": "Ambient", "keys": ["app.panes.opacity", "movie"]});
        let pane = json!({"id": "scenes", "title": "Scenes", "opens": ["OPENS_MENU"]});
        let list = [
            // installed, no node running it: its Settings page is still a pane (Next draws it), its own pane isn't
            ext(json!({"id": "ambient", "name": "Ambient", "state": "STATE_READY", "nodes": [on("mac-m4", "off", "0.1.0")],
                       "panes": [pane.clone()], "settingsPage": page})),
            // declares none
            ext(json!({"id": "screen", "state": "STATE_READY", "nodes": [on("mac-m4", "running", "0.6.0")]})),
            // no title: the extension's name; no keys: none
            ext(json!({"id": "cam", "name": "Camera", "state": "STATE_READY", "settingsPage": {"keys": ["fps"]}})),
            ext(json!({"id": "empty", "state": "STATE_READY", "settingsPage": {"title": "Empty", "keys": []}})),
            // only available, on no machine: nothing to set yet
            ext(json!({"id": "rain", "state": "STATE_AVAILABLE", "settingsPage": {"title": "Rain", "keys": ["movie"]}})),
            // a behaviour on a machine that no agent has on yet is "available" too: it's installed, so its page is a pane
            ext(json!({"id": "snow", "state": "STATE_AVAILABLE", "nodes": [on("mac-m4", "installed", "0.1.1")],
                       "settingsPage": {"title": "Snow", "keys": ["movie"]}})),
        ];
        let got: Vec<(String, String, bool)> = menu_panes(&list).into_iter().map(|p| (p.extension, p.title, p.settings)).collect();
        let want = [("ambient", "Ambient", true), ("cam", "Camera", true), ("snow", "Snow", true)];
        assert_eq!(got, want.map(|(a, b, c)| (a.to_string(), b.to_string(), c)));
        let running = ext(json!({"id": "ambient", "name": "Ambient", "state": "STATE_READY", "nodes": [on("mac-m4", "running", "0.1.0")],
                                 "panes": [pane], "settingsPage": {"keys": ["movie"]}}));
        let got: Vec<(String, bool)> = menu_panes(&[running]).into_iter().map(|p| (p.title, p.settings)).collect();
        assert_eq!(got, [("Scenes".to_string(), false), ("Ambient".to_string(), true)], "its own panes first, then its Settings page");
    }

    #[test]
    fn versions_compare_by_their_numbers() {
        assert!(older("0.9.0", "0.10.0") && !older("0.10.0", "0.9.0"));
        assert!(older("1.0", "1.0.1") && !older("1.0.0", "1.0"));
        assert!(older("1.0.0-rc1", "1.0.0") && older("v1.0.0-rc1", "1.0.0-rc2") && !older("1.0.0", "1.0.0-rc1"));
        assert!(!older("unknown", "1.0.0") && !older("1.0.0", ""), "what isn't a version comes before nothing");
    }

    #[test]
    fn an_update_is_there_when_a_machine_runs_an_older_one() {
        let e = ext(json!({"id": "demo", "version": "0.10.0", "kind": "KIND_EXTENSION", "nodes": [on("one", "running", "0.10.0"), on("two", "running", "0.9.2")]}));
        assert_eq!((version(&e).as_deref(), update_to(&e).as_deref()), (Some("0.9.2"), Some("0.10.0")), "the oldest machine's decides");
        let harness = ext(json!({"id": "demo", "version": "3.0.0", "kind": "KIND_HARNESS", "nodes": [on("one", "installed", "2.0.0")]}));
        assert_eq!(update_to(&harness), None, "its versions are its machine's own");
        let core = ext(json!({"id": "demo", "version": "1", "kind": "KIND_EXTENSION", "runsIn": "RUNS_IN_CORE"}));
        assert_eq!((version(&core), update_to(&core)), (None, None));
    }

    #[test]
    fn a_change_says_where_it_has_got_to() {
        let at = |states: &[(&str, &str, &str)]| ext(json!({"id": "demo", "version": "2.0.0", "nodes": states.iter().map(|(m, s, v)| on(m, s, v)).collect::<Vec<_>>()}));
        let online = vec!["one".to_string(), "two".to_string()];
        let sent = |change: Change, taken: bool| Changing { change, since: 100, taken, refused: None };
        let say = |c: &Changing, e: &Extension, now: i64| step(c, Some(e), &online, now);
        let working = |w: &str| Some(Step::Working(w.to_string()));
        // added everywhere: each online machine runs it
        let add = sent(Change::Add(None), false);
        assert_eq!(say(&add, &at(&[]), 101), working("Adding to every machine…"));
        let add = sent(Change::Add(None), true);
        assert_eq!(say(&add, &at(&[("one", "running", "2.0.0")]), 102), working("Adding to every machine: waiting for the machines…"));
        assert_eq!(say(&add, &at(&[("one", "running", "2.0.0"), ("two", "running", "2.0.0")]), 103), Some(Step::Done("Added to every machine".into())));
        // one that comes up failing, once it's had a moment; none that says
        assert_eq!(say(&add, &at(&[("one", "failed", "2.0.0")]), 105), working("Adding to every machine: waiting for the machines…"));
        assert_eq!(say(&add, &at(&[("one", "failed", "2.0.0")]), 120), Some(Step::Failed("Not working on one".into())));
        assert_eq!(say(&add, &at(&[]), 161), Some(Step::Failed(NOT_SAID.into())));
        assert_eq!(say(&add, &at(&[]), 701), None, "old news");
        // updated: no machine it went to is older; removed: it's gone from each it went from
        let update = sent(Change::Update(vec!["one".into()]), true);
        assert!(matches!(say(&update, &at(&[("one", "running", "1.0.0")]), 101), Some(Step::Working(_))));
        assert_eq!(say(&update, &at(&[("one", "running", "2.0.0"), ("two", "running", "1.0.0")]), 102), Some(Step::Done("Updated on one".into())));
        let remove = sent(Change::Remove(Some(vec!["two".into()])), true);
        assert_eq!(say(&remove, &at(&[("one", "running", "2.0.0")]), 102), Some(Step::Done("Removed from two".into())));
        assert_eq!(step(&sent(Change::Remove(None), true), None, &online, 102), Some(Step::Done("Removed from every machine".into())), "it left the list");
        let refused = Changing { refused: Some("owners and admins only".into()), ..sent(Change::Add(None), false) };
        assert_eq!(say(&refused, &at(&[]), 101), Some(Step::Failed("Didn't go through: owners and admins only".into())));
    }

    #[test]
    fn the_word_for_a_harness_is_said_once() {
        let e = ext(json!({"id": "demo", "kind": "KIND_HARNESS"}));
        assert_eq!(kind_word(&e), HARNESS.0);
    }

    #[test]
    fn a_configuration_is_its_own_kind_and_keeps_its_settings_page() {
        let e = ext(json!({"id": "ambient", "name": "Ambient", "kind": "KIND_CONFIGURATION", "state": "STATE_READY",
                           "nodes": [on("mac-m4", "installed", "0.2.0")], "settingsPage": {"keys": ["movie"]}}));
        assert_eq!((kind_word(&e), place(&e).as_str()), ("Configuration", "On mac-m4"), "where it's installed, not which agents have it");
        assert!(is_kind(&e, "configuration") && !is_kind(&e, "behavior") && KINDS.iter().any(|k| k.0 == "configuration"));
        let got: Vec<(String, bool)> = menu_panes(std::slice::from_ref(&e)).into_iter().map(|p| (p.title, p.settings)).collect();
        assert_eq!(got, [("Ambient".to_string(), true)]);
    }
}
