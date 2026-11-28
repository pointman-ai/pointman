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
pub const KINDS: [(&str, &str); 9] = [
    ("pane", "Panes"),
    ("mcp", "MCP servers"),
    ("behavior", "Behaviours"),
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
}
