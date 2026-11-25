//! VEL-105 step 4: Settings › Agents' writes and words, as the Swift app's Agents & Extensions page has them
//! (Support/Extensions.swift's ExtensionRow and ExtensionList; Panes/PaneSettings.swift's AgentPanesSection;
//! Settings/McpServerForm.swift's Sign In):
//!
//! - **An extension on your machines:** Add on Every Machine, Add Only on M (each online machine it isn't on), Remove
//!   from Every Machine, Remove Only from M (each machine it's on, when it's on more than one), as the row's menu; Remove
//!   asks first. InstallExtension and UninstallExtension, for the workspace's owners and admins; one that runs in core
//!   has neither.
//! - **Holding back one agent:** `app.panes.blocked`, a list of handles, beside `app.panes.agents` (config_writes.rs).
//! - **Signing in** to an extension or an MCP server: CreateSignIn, whose link opens in the browser; a machine that
//!   hasn't made one yet, or failed to, says so in Swift's words.

use crate::extensions::Changing;
use crate::{Extension, pb};

/// What a choice of the row's menu does: to every machine (None), or only these. Update: these machines' nodes to the
/// newest, whatever version they kept to before (VEL-189, the extensions manager's).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    Add(Option<Vec<String>>),
    Remove(Option<Vec<String>>),
    Update(Vec<String>),
}

/// One choice of an extension's menu: its words and what it does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    pub words: String,
    pub change: Change,
}

/// It runs in core: no machine to add it to or take it from.
pub fn runs_in_core(e: &Extension) -> bool {
    e.runs_in == pb::extension::RunsIn::RUNS_IN_CORE
}

/// The machines it's on, once each (a machine can have two nodes) (ExtensionList.installedOn).
pub fn installed_on(e: &Extension) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for n in &e.nodes {
        let m = n.machine.as_option().map(|m| if m.name.is_empty() { m.id.clone() } else { m.name.clone() });
        let m = m.filter(|m| !m.is_empty()).unwrap_or_else(|| n.node.as_option().map(|x| x.id.clone()).unwrap_or_default());
        if !m.is_empty() && !out.contains(&m) {
            out.push(m);
        }
    }
    out
}

/// Online machines it could be added to: not there yet; none for one in core (ExtensionList.addable).
pub fn addable(e: &Extension, machines: &[String]) -> Vec<String> {
    if runs_in_core(e) {
        return vec![];
    }
    let on = installed_on(e);
    machines.iter().filter(|m| !on.contains(m)).cloned().collect()
}

/// The row's menu, as ExtensionRow's contextMenu: Add on Every Machine and Add Only on each machine it isn't on, while
/// there's one; Remove from Every Machine, and Remove Only from each when it's on more than one. Only for the
/// workspace's owners and admins (`edits`); none for one in core.
pub fn menu(e: &Extension, machines: &[String], edits: bool) -> Vec<Choice> {
    if !edits || runs_in_core(e) {
        return vec![];
    }
    let mut out = vec![];
    let add = addable(e, machines);
    if !add.is_empty() {
        out.push(Choice { words: "Add on Every Machine".into(), change: Change::Add(None) });
        out.extend(add.iter().map(|m| Choice { words: format!("Add Only on {m}"), change: Change::Add(Some(vec![m.clone()])) }));
    }
    let on = installed_on(e);
    if !on.is_empty() {
        out.push(Choice { words: "Remove from Every Machine".into(), change: Change::Remove(None) });
        if on.len() > 1 {
            out.extend(on.iter().map(|m| Choice { words: format!("Remove Only from {m}"), change: Change::Remove(Some(vec![m.clone()])) }));
        }
    }
    out
}

/// "every machine", "mac-m4" (ExtensionRow.machines).
pub fn machines_words(to: &Option<Vec<String>>) -> String {
    match to {
        None => "every machine".into(),
        Some(list) => list.join(", "),
    }
}

/// Remove's question and what it says (ExtensionRow's confirmationDialog).
pub fn remove_ask(name: &str, from: &Option<Vec<String>>) -> String {
    format!("Remove {name} from {}?", machines_words(from))
}
pub const REMOVE_WHY: &str = "Each node stops it and turns it off there. Agents on those machines lose what it adds; it can be added again.";
pub const REMOVE_YES: &str = "Remove";
/// The start of the line when core turns an add or a remove down.
pub const ADD_REFUSED: &str = "Couldn't add it";
pub const REMOVE_REFUSED: &str = "Couldn't remove it";
pub const UPDATE_REFUSED: &str = "Couldn't update it";

/// InstallExtension's and UninstallExtension's request: the extension, and its machines unless it's every one.
pub fn change_request(id: &str, machines: &Option<Vec<String>>) -> serde_json::Value {
    let mut req = serde_json::json!({"extension": {"id": id}});
    if let Some(list) = machines {
        req["nodes"] = serde_json::Value::Array(list.iter().map(|m| serde_json::json!({"name": m})).collect());
    }
    req
}

/// A change's call: its method, its request, and how its refusal's line starts. Update is InstallExtension with `want`
/// empty, the newest (Swift's MarketplaceStore.update).
pub fn change_call(id: &str, change: &Change) -> (&'static str, serde_json::Value, &'static str) {
    match change {
        Change::Add(m) => ("InstallExtension", change_request(id, m), ADD_REFUSED),
        Change::Remove(m) => ("UninstallExtension", change_request(id, m), REMOVE_REFUSED),
        Change::Update(m) => {
            let mut req = change_request(id, &Some(m.clone()));
            req["want"] = serde_json::Value::from("");
            ("InstallExtension", req, UPDATE_REFUSED)
        }
    }
}

// ---------------------------------------------------------------- signing in

/// Where a sign-in got to (CreateSignIn's answer): its link to open, still waiting for the machine's, or failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SignIn {
    Link(String),
    Waiting,
    Failed(String),
}

impl SignIn {
    /// From CreateSignIn's `sign_in` (`url`, `state`, `error`).
    pub fn of(v: &serde_json::Value) -> SignIn {
        if let Some(url) = v["url"].as_str().filter(|u| !u.is_empty()) {
            return SignIn::Link(url.to_string());
        }
        let state = v["state"].as_str().unwrap_or_default().to_lowercase();
        if state.contains("failed") {
            return SignIn::Failed(v["error"].as_str().filter(|e| !e.is_empty()).unwrap_or(NO_LINK).to_string());
        }
        SignIn::Waiting
    }

    /// What the row says about it (ExtensionRow.signIn's problems); None once its link has opened.
    pub fn words(&self) -> Option<String> {
        match self {
            SignIn::Link(_) => None,
            SignIn::Waiting => Some(WAITING.into()),
            SignIn::Failed(why) => Some(why.clone()),
        }
    }
}

pub const WAITING: &str = "Still waiting for the machine's sign-in link: try again in a moment.";
pub const NO_LINK: &str = "The machine didn't make a sign-in link. Is its node running?";
pub const SIGN_IN_REFUSED: &str = "Couldn't start signing in";

// ---------------------------------------------------------------- holding back an agent

/// The handles held back, as `app.panes.blocked` has them: trimmed, without "@", lowercased, once each, as core reads
/// them (pane_agents.allowed).
pub fn blocked_of(v: Option<&serde_json::Value>) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for h in v.and_then(serde_json::Value::as_array).into_iter().flatten().filter_map(serde_json::Value::as_str) {
        let h = h.trim().trim_start_matches('@').to_lowercase();
        if !h.is_empty() && !out.contains(&h) {
            out.push(h);
        }
    }
    out
}

/// The section's footer (AgentPanesSection).
pub const PANES_FOOTER: &str = "Agents you work with open, move and close panes beside their work, on the device they name, each change with Undo. They never see what's in a pane, and a shell still needs this device to sign.";

// ---------------------------------------------------------------- the fixture's

/// The fixture board's adds, removes and sign-ins, as core's answers would have them, kept for tests; `refuse`: core's
/// words for the next one, which then changes nothing; `sign_in_as`: what the next CreateSignIn answers.
#[derive(Clone, Debug, Default)]
pub struct FixtureAgents {
    pub changes: Vec<(String, Change)>,
    /// each extension's last change and where it's got to (`Board::extension_change`)
    pub changing: std::collections::HashMap<String, Changing>,
    pub sign_ins: Vec<String>,
    pub sign_in: Option<(String, Result<SignIn, String>)>,
    pub sign_in_as: Option<SignIn>,
    pub refuse: Option<String>,
}

impl FixtureAgents {
    pub fn change(&mut self, id: &str, change: Change) -> Result<(), String> {
        if let Some(why) = self.refuse.take() {
            return Err(format!("{}: {why}", change_call(id, &change).2));
        }
        self.changing.insert(id.to_string(), Changing { change: change.clone(), since: crate::unix_now(), taken: true, refused: None });
        self.changes.push((id.to_string(), change));
        Ok(())
    }

    pub fn start_sign_in(&mut self, id: &str) -> Result<(), String> {
        if let Some(why) = self.refuse.take() {
            self.sign_in = Some((id.to_string(), Err(why.clone())));
            return Err(format!("{SIGN_IN_REFUSED}: {why}"));
        }
        self.sign_ins.push(id.to_string());
        let got = self.sign_in_as.clone().unwrap_or_else(|| SignIn::Link(format!("https://pointman.ai/oauth/start?extension={id}")));
        self.sign_in = Some((id.to_string(), Ok(got)));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn ext(v: serde_json::Value) -> Extension {
        crate::from(v)
    }

    /// The menu is Swift's: Add on every machine and on each it isn't on; Remove from every machine, and from each when
    /// it's on more than one; nothing for one in core, nor for someone who can't change the workspace's.
    #[test]
    fn an_extensions_menu_adds_where_it_isnt_and_removes_where_it_is() {
        let e = ext(json!({"id": "linear", "name": "Linear", "runsIn": "RUNS_IN_NODE",
            "nodes": [{"node": {"id": "node_3"}, "machine": {"name": "mac-m4"}}, {"node": {"id": "node_9"}, "machine": {"name": "nixos"}}]}));
        let machines = vec!["mac-m4".to_string(), "nixos".to_string(), "studio".to_string()];
        let words: Vec<String> = menu(&e, &machines, true).into_iter().map(|c| c.words).collect();
        assert_eq!(words, ["Add on Every Machine", "Add Only on studio", "Remove from Every Machine", "Remove Only from mac-m4", "Remove Only from nixos"]);
        assert!(menu(&e, &machines, false).is_empty(), "not an owner or admin");
        let core = ext(json!({"id": "github", "name": "GitHub", "runsIn": "RUNS_IN_CORE"}));
        assert!(menu(&core, &machines, true).is_empty(), "it runs in core");
        let one = ext(json!({"id": "grok", "name": "Grok", "runsIn": "RUNS_IN_NODE", "nodes": [{"node": {"id": "node_3"}, "machine": {"name": "mac-m4"}}]}));
        let words: Vec<String> = menu(&one, &machines[..1], true).into_iter().map(|c| c.words).collect();
        assert_eq!(words, ["Remove from Every Machine"], "on one, and nowhere else to add it");
        assert_eq!(remove_ask("Linear", &Some(vec!["nixos".into()])), "Remove Linear from nixos?");
        assert_eq!(remove_ask("Linear", &None), "Remove Linear from every machine?");
        assert_eq!(change_request("linear", &Some(vec!["nixos".into()])), json!({"extension": {"id": "linear"}, "nodes": [{"name": "nixos"}]}));
        assert_eq!(change_request("linear", &None), json!({"extension": {"id": "linear"}}), "unset: every node");
    }

    /// A sign-in's answer: its link, else still waiting, else the machine's failure in its words (or Swift's).
    #[test]
    fn a_sign_in_opens_its_link_or_says_why_not() {
        assert_eq!(SignIn::of(&json!({"url": "https://x/oauth"})), SignIn::Link("https://x/oauth".into()));
        assert_eq!(SignIn::of(&json!({"state": "STATE_PENDING"})).words().as_deref(), Some(WAITING));
        assert_eq!(SignIn::of(&json!({"state": "STATE_FAILED"})).words().as_deref(), Some(NO_LINK));
        assert_eq!(SignIn::of(&json!({"state": "STATE_FAILED", "error": "no browser"})).words().as_deref(), Some("no browser"));
    }

    /// The held-back handles as core reads them: trimmed, no "@", once each.
    #[test]
    fn held_back_handles_read_as_core_reads_them() {
        assert_eq!(blocked_of(Some(&json!(["@Cairn", " scene ", "cairn"]))), ["cairn", "scene"]);
        assert!(blocked_of(Some(&json!("cairn"))).is_empty(), "a list only");
        assert!(blocked_of(None).is_empty());
    }
}
