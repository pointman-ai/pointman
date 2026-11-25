//! What the workspace's extensions say of themselves, in the Swift apps' words (ios/MessageBoard/Support/Extensions.swift's
//! ExtensionList): what needs you, where each is, what it adds, and their order. Settings › Agents & Extensions and the
//! extensions manager (VEL-189) both say them from here.

use crate::agents_writes::installed_on;
use crate::{Extension, pb};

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
