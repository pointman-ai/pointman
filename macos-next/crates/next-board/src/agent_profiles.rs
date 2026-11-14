//! VEL-105 step 6b: an agent's settings on its profile, as the Mac app's AgentSettingsSection, the notes under it and
//! AgentExtensionsSection (ios/MessageBoard/Profiles/AgentSettings.swift): How it runs (GetAgent), Notes from your
//! workspace (UpdateAgent's `notes`, owners and admins), and the extensions it's been given (GrantAgentExtension,
//! RevokeAgentExtension, owners and admins). Swift's words, kept here so the panel and its tests say the same.
//!
//! The fixture has one agent with settings, @velocity; another handle answers as core's 404 does (not in the registry),
//! and its profile shows none of these sections, as Swift's `missing`.

use serde_json::{Value, json};

use crate::{Extension, FixtureBoard, from, pb};

/// What GetAgent answered for a handle.
#[derive(Clone, Debug, PartialEq)]
pub enum AgentRead {
    Loaded(pb::Agent),
    /// not in the registry (404), or a core without it: the profile shows no agent sections
    Missing,
    /// why it couldn't be read: "Can't load its settings" and Try Again
    Failed(String),
}

pub const HOW_IT_RUNS: &str = "How it runs";
pub const CANT_LOAD: &str = "Can't load its settings";
pub const TRY_AGAIN: &str = "Try Again";
pub const NOTES_TITLE: &str = "Notes from your workspace";
pub const NONE_YET: &str = "None yet.";
/// core's limit (Agent.notes's max_len, Swift's AgentNotes.limit)
pub const NOTES_LIMIT: usize = 4000;
pub const EXTENSIONS_TITLE: &str = "Extensions";
pub const EXTENSIONS_FOOTER: &str =
    "MCP servers, behaviours and other extensions it gets, besides those every agent on its machine has. A change restarts it once it's idle.";
pub const ADD_EXTENSION: &str = "Add Extension";
pub const REMOVE: &str = "Remove";
pub const TAKE_AWAY: &str = "Take Away";
pub const TAKE_AWAY_WHY: &str = "It loses what that adds once it's next idle. It can be given again here.";
pub const CANCEL: &str = "Cancel";
/// what a give or take-away core turned down says first
pub const NOT_THROUGH: &str = "Didn't go through";
/// what notes core turned down say first
pub const NOTES_REFUSED: &str = "Not saved";
/// claude.ai connectors' names start with this (`claude.ai Gmail`)
pub const CONNECTOR: &str = "claude.ai ";

// ---- How it runs

/// Each setting as a label and its value in words (AgentSettings.rows).
pub fn rows(a: &pb::Agent, catalogue: &[Extension]) -> Vec<(&'static str, String)> {
    let machine = a.machine.as_option().map(|m| m.name.clone()).filter(|n| !n.is_empty());
    let runs_in = [Some(client(a, catalogue)), a.model.clone().filter(|m| !m.is_empty()).map(|m| format!("model {m}"))]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ");
    vec![
        ("Machine", machine.unwrap_or_else(|| "Not set".into())),
        ("Folder", a.folder.clone().filter(|f| !f.is_empty()).unwrap_or_else(|| "Not set".into())),
        ("Runs in", runs_in),
        ("Tools", tools(a)),
        ("Session", if a.resident == Some(true) { "Stays open between posts" } else { "A new run each time it's woken" }.into()),
        ("Limits", limits(a.limits.as_option())),
    ]
}

/// The extension it runs in: its client's id, Claude Code's when unset.
pub fn client_id(a: &pb::Agent) -> String {
    a.client_extension.as_option().map(|c| c.id.clone()).filter(|c| !c.is_empty()).unwrap_or_else(|| "claude".into())
}

/// Its client's name: the catalogue's, else the names kept for older servers, else its id.
pub fn client(a: &pb::Agent, catalogue: &[Extension]) -> String {
    let id = client_id(a);
    if let Some(e) = catalogue.iter().find(|e| is_client(e) && e.id == id).filter(|e| !e.name.is_empty()) {
        return e.name.clone();
    }
    match id.as_str() {
        "claude" => "Claude Code".into(),
        "codex" => "Codex".into(),
        "gemini" => "Gemini CLI".into(),
        _ => id,
    }
}

/// "Every connector", or "The board's only (starts faster)" (the default).
pub fn tools(a: &pb::Agent) -> String {
    match a.tools.as_ref().and_then(|t| t.as_known()) {
        Some(pb::agent::Tools::TOOLS_ALL) => "Every connector".into(),
        _ => "The board's only (starts faster)".into(),
    }
}

/// "No limits", or "Stops after 90 min · 10 runs an hour · $5 a run"; 0 is no limit.
pub fn limits(l: Option<&pb::agent::Limits>) -> String {
    let mut bits = vec![];
    if let Some(m) = l.and_then(|l| l.max_duration.as_option()).map(|d| d.seconds / 60).filter(|m| *m > 0) {
        bits.push(format!("Stops after {m} min"));
    }
    if let Some(r) = l.and_then(|l| l.max_runs_per_hour).filter(|r| *r > 0) {
        bits.push(format!("{r} runs an hour"));
    }
    if let Some(b) = l.and_then(|l| l.max_budget_usd).filter(|b| *b > 0.0) {
        bits.push(format!("${} a run", short_number(b)));
    }
    if bits.is_empty() { "No limits".into() } else { bits.join(" · ") }
}

/// As `%g` writes it: 5, 2.5.
fn short_number(n: f64) -> String {
    if n.fract() == 0.0 { format!("{}", n as i64) } else { format!("{n}") }
}

/// Its voice in calls, read-only here (Choose Voice… is left over): "Heart · 1×", or "None yet".
pub fn voice(a: &pb::Agent) -> String {
    let Some(id) = a.voice.clone().filter(|v| !v.is_empty()) else { return "None yet".into() };
    let word = id.split_once('_').map(|(_, w)| w.to_string()).unwrap_or(id);
    let mut name: String = word.chars().take(1).flat_map(char::to_uppercase).collect();
    name.extend(word.chars().skip(1));
    let speed = (a.voice_speed.unwrap_or(1.0).clamp(0.5, 2.0) * 10.0).round() / 10.0;
    format!("{name} · {}×", short_number(speed))
}

/// The profile it's from, as its row says it: "Reviewer 1.2", or "<id>, not in the catalogue now".
pub fn profile(a: &pb::Agent, catalogue: &[Extension]) -> Option<String> {
    let id = a.profile.as_option().map(|p| p.id.clone()).filter(|p| !p.is_empty())?;
    Some(match catalogue.iter().find(|e| e.id == id && is_profile(e)) {
        Some(e) if e.version.is_empty() => e.name.clone(),
        Some(e) => format!("{} {}", e.name, e.version),
        None => format!("{id}, not in the catalogue now"),
    })
}

/// Where its settings came from (AgentSettings.source), its edit's time as Swift's Fmt.ago says it.
pub fn source(a: &pb::Agent, now: i64) -> String {
    use pb::agent::Source::*;
    match a.source.as_known() {
        Some(SOURCE_CORE) => {
            let who = a.updated_by.as_option().map(|m| format!("@{}", m.name)).filter(|w| w.len() > 1).unwrap_or_else(|| "someone".into());
            let when = a.updated_at.as_option().map(|t| format!(" {}", ago(t.seconds, now))).unwrap_or_default();
            format!("Edited by {who}{when}. Its machine still checks every wake against the folders and apps it allows.")
        }
        Some(SOURCE_NODE) => "As its machine's wake.toml says, until someone edits it here.".into(),
        _ => "Not set up to wake yet.".into(),
    }
}

/// "just now", "5 min. ago", "1 hr. ago", "3 days ago" (RelativeDateTimeFormatter's short style), held together.
pub fn ago(then: i64, now: i64) -> String {
    let s = (now - then).max(0);
    let words = if s < 45 {
        "just now".to_string()
    } else if s < 3600 {
        format!("{} min. ago", (s / 60).max(1))
    } else if s < 86_400 {
        format!("{} hr. ago", s / 3600)
    } else {
        let d = s / 86_400;
        format!("{d} {} ago", if d == 1 { "day" } else { "days" })
    };
    words.replace(' ', "\u{a0}")
}

// ---- Notes from your workspace

/// The button under them: "Edit notes" once there are some, else "Add notes".
pub fn notes_button(has: bool) -> &'static str {
    if has { "Edit notes" } else { "Add notes" }
}

/// Their footer on the profile.
pub fn notes_about(handle: &str) -> String {
    format!("What @{handle} should know here, added to every run after its persona. Upgrades of its profile leave them alone.")
}

/// The editor's title.
pub fn notes_title(handle: &str) -> String {
    format!("Notes for @{handle}")
}

/// The editor's footer, with the count: "Added to @velocity's runs after its persona, … 120/4000".
pub fn notes_footer(handle: &str, draft: &str) -> String {
    format!(
        "Added to @{handle}'s runs after its persona, under \u{201c}Notes from your workspace\u{201d}. Empty clears them. {}/{NOTES_LIMIT}",
        draft.chars().count()
    )
}

/// Save will do: trimmed, no more than 4000 characters (AgentNotes.fits).
pub fn notes_fit(draft: &str) -> bool {
    draft.trim().chars().count() <= NOTES_LIMIT
}

/// UpdateAgent's request: the notes trimmed, the mask naming them alone; empty clears them.
pub fn notes_request(handle: &str, text: &str) -> Value {
    json!({"agent": {"name": handle}, "changes": {"notes": text.trim()}, "updateMask": "notes"})
}

// ---- Extensions

pub fn is_client(e: &Extension) -> bool {
    e.kind.as_known() == Some(pb::extension::Kind::KIND_CLIENT)
}

pub fn is_profile(e: &Extension) -> bool {
    e.kind.as_known() == Some(pb::extension::Kind::KIND_PROFILE)
}

fn has(e: &Extension, handle: &str) -> bool {
    e.agents.iter().any(|m| m.name.eq_ignore_ascii_case(handle))
}

fn sorted(mut list: Vec<Extension>) -> Vec<Extension> {
    use pb::extension::Kind::*;
    let rank = |e: &Extension| match e.kind.as_known() {
        Some(KIND_MCP) => 0,
        Some(KIND_BEHAVIOUR) => 1,
        _ => 2,
    };
    list.sort_by_key(|e| (rank(e), e.name.to_lowercase()));
    list
}

/// The workspace's extensions given it, MCP servers first, each by name; not its profile (that's under How it runs).
pub fn granted(handle: &str, all: &[Extension]) -> Vec<Extension> {
    sorted(all.iter().filter(|e| has(e, handle) && !is_profile(e)).cloned().collect())
}

/// Those it could be given: not given yet, not in core (GitHub is everyone's), not a client or a profile, and a kind
/// this app knows.
pub fn offered(handle: &str, all: &[Extension]) -> Vec<Extension> {
    sorted(
        all.iter()
            .filter(|e| !has(e, handle) && !crate::agents_writes::runs_in_core(e) && e.kind.as_known().is_some() && !is_client(e) && !is_profile(e))
            .cloned()
            .collect(),
    )
}

/// "MCP server", "Behaviour", "Extension".
pub fn kind_words(e: &Extension) -> &'static str {
    use pb::extension::Kind::*;
    match e.kind.as_known() {
        Some(KIND_MCP) => "MCP server",
        Some(KIND_BEHAVIOUR) => "Behaviour",
        _ => "Extension",
    }
}

/// Its claude.ai connectors, from its own `mcp_servers`.
pub fn connectors(a: &pb::Agent) -> Vec<String> {
    a.mcp_servers.iter().filter(|s| s.starts_with(CONNECTOR)).cloned().collect()
}

/// A connector's name without "claude.ai ".
pub fn connector_name(id: &str) -> &str {
    id.strip_prefix(CONNECTOR).unwrap_or(id)
}

/// The ask before taking one away.
pub fn take_away_ask(name: &str, handle: &str) -> String {
    format!("Take {name} from @{handle}?")
}

/// What a give or a take-away says once core has it.
pub fn changed(handle: &str, id: &str, add: bool) -> String {
    if add { format!("Gave @{handle} {id}: it picks it up once it's idle") } else { format!("Took {id} from @{handle}") }
}

/// GrantAgentExtension's or RevokeAgentExtension's request.
pub fn grant_request(handle: &str, id: &str) -> Value {
    json!({"agent": {"name": handle}, "name": id})
}

// ---- the fixture

/// The fixture's agents with settings, and what the profile's writes did to them.
pub struct FixtureAgentProfiles {
    pub agents: Vec<pb::Agent>,
    /// a give, take-away or notes' save core turns down, in its words (tests)
    pub refuse: Option<String>,
}

impl Default for FixtureAgentProfiles {
    fn default() -> Self {
        let velocity: pb::Agent = from(json!({
            "id": "mem_5", "handle": "velocity", "name": "Velocity",
            "machine": {"name": "mac-m4"}, "folder": "~/vel29", "clientExtension": {"id": "claude"}, "model": "opus",
            "tools": "TOOLS_BOARD", "resident": true,
            "limits": {"maxDuration": "5400s", "maxRunsPerHour": 10},
            "mcpServers": ["claude.ai Gmail"],
            "notes": "Leads the Next work. Builds on the Air, never on the m4.",
            "voice": "af_heart", "voiceSpeed": 1.0,
            "source": "SOURCE_CORE", "wakes": true, "updatedAt": "2026-11-10T09:00:00Z", "updatedBy": {"name": "james"},
        }));
        FixtureAgentProfiles { agents: vec![velocity], refuse: None }
    }
}

impl FixtureBoard {
    /// GetAgent, from the fixture: @velocity's settings; anyone else as core's 404.
    pub(crate) fn fixture_agent(&self, handle: &str) -> AgentRead {
        let h = handle.trim_start_matches('@');
        match self.agent_profiles.agents.iter().find(|a| a.handle.eq_ignore_ascii_case(h)) {
            Some(a) => AgentRead::Loaded(a.clone()),
            None => AgentRead::Missing,
        }
    }

    /// The workspace's notes for it: trimmed, empty clears them; more than 4000 characters, or no such agent, refused.
    pub(crate) fn fixture_agent_notes(&mut self, handle: &str, text: &str) -> Result<(), String> {
        if !notes_fit(text) {
            return Err(format!("{NOTES_REFUSED}: notes are at most {NOTES_LIMIT} characters"));
        }
        if let Some(why) = self.agent_profiles.refuse.clone() {
            return Err(format!("{NOTES_REFUSED}: {why}"));
        }
        let h = handle.trim_start_matches('@');
        let a = self.agent_profiles.agents.iter_mut().find(|a| a.handle.eq_ignore_ascii_case(h)).ok_or_else(|| format!("{NOTES_REFUSED}: @{h} isn't in the registry"))?;
        a.notes = Some(text.trim().to_string()).filter(|t| !t.is_empty());
        self.changes += 1;
        Ok(())
    }

    /// An extension given or taken away: its `agents` gain or lose the handle; a claude.ai connector leaves the
    /// agent's own list. Nothing reaches a machine.
    pub(crate) fn fixture_grant(&mut self, handle: &str, id: &str, add: bool) -> Result<(), String> {
        if let Some(why) = self.agent_profiles.refuse.clone() {
            return Err(format!("{NOT_THROUGH}: {why}"));
        }
        let h = handle.trim_start_matches('@').to_string();
        if id.starts_with(CONNECTOR) {
            let a = self.agent_profiles.agents.iter_mut().find(|a| a.handle.eq_ignore_ascii_case(&h)).ok_or_else(|| format!("{NOT_THROUGH}: @{h} isn't in the registry"))?;
            a.mcp_servers.retain(|s| s != id);
            if add {
                a.mcp_servers.push(id.to_string());
            }
        } else {
            let e = self.extensions.iter_mut().find(|e| e.id == id).ok_or_else(|| format!("{NOT_THROUGH}: no extension called {id}"))?;
            e.agents.retain(|m| !m.name.eq_ignore_ascii_case(&h));
            if add {
                e.agents.push(from(json!({"name": h})));
            }
        }
        self.changes += 1;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Board;

    fn velocity(b: &FixtureBoard) -> pb::Agent {
        match b.agent_settings("velocity") {
            Some(AgentRead::Loaded(a)) => a,
            other => panic!("velocity's settings: {other:?}"),
        }
    }

    /// How it runs, as Swift's rows say it: its machine, folder, client and model, tools, session and limits; its
    /// voice read-only; who edited it last and when. Someone without settings is core's 404: no sections.
    #[test]
    fn how_it_runs_says_each_setting_in_words() {
        let b = FixtureBoard::new();
        let a = velocity(&b);
        let r = rows(&a, &b.extensions());
        let words: Vec<(&str, &str)> = r.iter().map(|(l, v)| (*l, v.as_str())).collect();
        assert_eq!(
            words,
            [
                ("Machine", "mac-m4"),
                ("Folder", "~/vel29"),
                ("Runs in", "Claude Code · model opus"),
                ("Tools", "The board's only (starts faster)"),
                ("Session", "Stays open between posts"),
                ("Limits", "Stops after 90 min · 10 runs an hour"),
            ]
        );
        assert_eq!(voice(&a), "Heart · 1×");
        let now = a.updated_at.as_option().unwrap().seconds + 2 * 86_400;
        assert_eq!(source(&a, now), "Edited by @james 2\u{a0}days\u{a0}ago. Its machine still checks every wake against the folders and apps it allows.");
        assert_eq!(b.agent_settings("nobody"), Some(AgentRead::Missing));

        let none: pb::Agent = from(json!({"handle": "x"}));
        assert_eq!(limits(none.limits.as_option()), "No limits");
        assert_eq!(rows(&none, &[])[0].1, "Not set");
        assert_eq!(voice(&none), "None yet");
        assert_eq!(source(&none, 0), "Not set up to wake yet.");
        let paid: pb::Agent = from(json!({"limits": {"maxBudgetUsd": 2.5}, "tools": "TOOLS_ALL", "voice": "bm_george", "voiceSpeed": 1.25}));
        assert_eq!(limits(paid.limits.as_option()), "$2.5 a run");
        assert_eq!(tools(&paid), "Every connector");
        assert_eq!(voice(&paid), "George · 1.3×");
        assert_eq!((ago(100, 120), ago(0, 300), ago(0, 7200)), ("just\u{a0}now".into(), "5\u{a0}min.\u{a0}ago".into(), "2\u{a0}hr.\u{a0}ago".into()));
    }

    /// Notes, as AgentNotesEditor saves them: trimmed, shown at once; empty clears them; 4001 characters refused, and a
    /// refusal leaves them as they were. The footer counts.
    #[test]
    fn notes_are_saved_trimmed_cleared_and_kept_to_4000() {
        let mut b = FixtureBoard::new();
        b.set_agent_notes("velocity", "  Reviews looks.\n").unwrap();
        assert_eq!(velocity(&b).notes.as_deref(), Some("Reviews looks."));
        assert!(b.set_agent_notes("velocity", &"x".repeat(4001)).unwrap_err().starts_with(NOTES_REFUSED));
        b.agent_profiles.refuse = Some("owners and admins only".into());
        assert_eq!(b.set_agent_notes("velocity", "x").unwrap_err(), "Not saved: owners and admins only");
        assert_eq!(velocity(&b).notes.as_deref(), Some("Reviews looks."));
        b.agent_profiles.refuse = None;
        b.set_agent_notes("velocity", "").unwrap();
        assert_eq!(velocity(&b).notes, None);
        assert!(b.set_agent_notes("nobody", "x").is_err());

        assert_eq!(notes_footer("velocity", "héllo"), "Added to @velocity's runs after its persona, under \u{201c}Notes from your workspace\u{201d}. Empty clears them. 5/4000");
        assert!(notes_fit(&format!("  {}  ", "x".repeat(4000))) && !notes_fit(&"x".repeat(4001)));
        assert_eq!((notes_button(false), notes_button(true)), ("Add notes", "Edit notes"));
        assert_eq!(notes_request("velocity", " a "), json!({"agent": {"name": "velocity"}, "changes": {"notes": "a"}, "updateMask": "notes"}));
    }

    /// Extensions: what it's been given (not its profile), MCP servers first; what it could be given (not in core, not a
    /// client or a profile); giving one moves it across, taking it away moves it back; a connector leaves its own list.
    #[test]
    fn extensions_are_given_and_taken_away_on_the_fixture() {
        let mut b = FixtureBoard::new();
        let before = granted("velocity", &b.extensions());
        let offer = offered("velocity", &b.extensions());
        assert!(offer.iter().all(|e| !is_client(e) && !is_profile(e) && !crate::agents_writes::runs_in_core(e)));
        assert!(before.iter().all(|e| !is_profile(e)));
        let Some(first) = offer.first().cloned() else { return };
        b.grant_extension("velocity", &first.id, true).unwrap();
        assert!(granted("velocity", &b.extensions()).iter().any(|e| e.id == first.id), "given");
        assert!(!offered("velocity", &b.extensions()).iter().any(|e| e.id == first.id));
        b.grant_extension("velocity", &first.id, false).unwrap();
        assert_eq!(granted("velocity", &b.extensions()).len(), before.len(), "taken away");

        assert_eq!(connectors(&velocity(&b)), ["claude.ai Gmail"]);
        b.grant_extension("velocity", "claude.ai Gmail", false).unwrap();
        assert!(connectors(&velocity(&b)).is_empty());
        assert_eq!(connector_name("claude.ai Gmail"), "Gmail");

        b.agent_profiles.refuse = Some("owners and admins only".into());
        assert_eq!(b.grant_extension("velocity", &first.id, true).unwrap_err(), "Didn't go through: owners and admins only");
        assert!(b.grant_extension("velocity", "no-such", true).is_err());
        assert_eq!(take_away_ask("Linear", "velocity"), "Take Linear from @velocity?");
        assert_eq!(changed("velocity", "linear", true), "Gave @velocity linear: it picks it up once it's idle");
        assert_eq!(grant_request("velocity", "linear"), json!({"agent": {"name": "velocity"}, "name": "linear"}));
    }
}
