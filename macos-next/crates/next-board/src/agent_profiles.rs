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
    let runs_in = [Some(harness(a, catalogue)), a.model.clone().filter(|m| !m.is_empty()).map(|m| format!("model {m}"))]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ");
    vec![
        ("Machine", machine.unwrap_or_else(|| "Not set".into())),
        ("Folder", a.folder.clone().filter(|f| !f.is_empty()).unwrap_or_else(|| "Not set".into())),
        ("Harness", runs_in),
        ("Tools", tools(a)),
        ("Session", if a.resident == Some(true) { "Stays open between posts" } else { "A new run each time it's woken" }.into()),
        ("Limits", limits(a.limits.as_option())),
    ]
}

/// The extension it runs in: its harness's id, Claude Code's when unset.
pub fn harness_id(a: &pb::Agent) -> String {
    a.harness.as_option().map(|c| c.id.clone()).filter(|c| !c.is_empty()).unwrap_or_else(|| "claude".into())
}

/// Its harness's name: the catalogue's, else the names kept for older servers, else its id.
pub fn harness(a: &pb::Agent, catalogue: &[Extension]) -> String {
    let id = harness_id(a);
    if let Some(e) = catalogue.iter().find(|e| is_harness(e) && e.id == id).filter(|e| !e.name.is_empty()) {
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
            format!("Edited by {who}{when}. Its machine still checks every wake against the folders and harnesses it allows.")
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

pub fn is_harness(e: &Extension) -> bool {
    e.kind.as_known() == Some(pb::extension::Kind::KIND_HARNESS)
}

pub fn is_profile(e: &Extension) -> bool {
    e.kind.as_known() == Some(pb::extension::Kind::KIND_PROFILE)
}

/// A configuration with no guidance: only settings, for whole machines, so nothing to give an agent.
fn is_settings_only(e: &Extension) -> bool {
    e.kind == pb::extension::Kind::KIND_CONFIGURATION && !e.adds.iter().any(|a| a.as_known() == Some(pb::extension::Adds::ADDS_GUIDANCE))
}

fn has(e: &Extension, handle: &str) -> bool {
    e.agents.iter().any(|m| m.name.eq_ignore_ascii_case(handle))
}

fn sorted(mut list: Vec<Extension>) -> Vec<Extension> {
    use pb::extension::Kind::*;
    let rank = |e: &Extension| match e.kind.as_known() {
        Some(KIND_MCP) => 0,
        Some(KIND_BEHAVIOUR | KIND_CONFIGURATION) => 1,
        _ => 2,
    };
    list.sort_by_key(|e| (rank(e), e.name.to_lowercase()));
    list
}

/// The workspace's extensions given it, MCP servers first, each by name; not its profile (that's under How it runs).
pub fn granted(handle: &str, all: &[Extension]) -> Vec<Extension> {
    sorted(all.iter().filter(|e| has(e, handle) && !is_profile(e)).cloned().collect())
}

/// Those it could be given: not given yet, not in core (GitHub is everyone's), not a harness, a profile or a configuration
/// with no guidance, and a kind this app knows.
pub fn offered(handle: &str, all: &[Extension]) -> Vec<Extension> {
    sorted(
        all.iter()
            .filter(|e| !has(e, handle) && !crate::agents_writes::runs_in_core(e) && e.kind.as_known().is_some() && !is_harness(e) && !is_profile(e) && !is_settings_only(e))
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
        Some(KIND_CONFIGURATION) => "Configuration",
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

// ---- Edit how it runs (AgentSettingsEditor), owners and admins

pub const EDIT_HOW: &str = "Edit how it runs";
pub const FOLDER_FOOTER: &str = "The machine has to allow this folder; it refuses anything else and says why.";
pub const SESSION_FOOTER: &str = "An open session answers later posts without starting again, and is put away after 30 minutes idle.";
pub const LIMITS_TITLE: &str = "Limits";
pub const LIMITS_FOOTER: &str = "0 means no limit.";
/// the form's rows, in Tab's order
pub const FORM_LABELS: [&str; 9] =
    ["Machine", "Folder", "Harness", "Model", "Tools", "Keep its session open", "Stop a run after (min)", "Runs an hour", "Budget a run ($)"];
/// the rows that are choices, not typed: Machine, Harness, Tools, and the switch
pub const FORM_CHOICES: [usize; 4] = [0, 2, 4, 5];
pub const FORM_SWITCH: usize = 5;
pub const BOARD_TOOLS: &str = "The board's only (starts faster)";
pub const ALL_TOOLS: &str = "Every connector";
pub const ON: &str = "On";
pub const OFF: &str = "Off";

/// The editor's title: "How @velocity runs".
pub fn edit_title(handle: &str) -> String {
    format!("How @{handle} runs")
}

/// The machines it can be moved to: those the workspace has, and its own, each once, sorted (Swift's Picker).
pub fn machine_choices(a: &pb::Agent, machines: &[String]) -> Vec<String> {
    let mut out: Vec<String> = machines.iter().cloned().chain(a.machine.as_option().map(|m| m.name.clone())).filter(|m| !m.is_empty()).collect();
    out.sort();
    out.dedup();
    out
}

/// The harnesses it can run in: the catalogue's harnesses, and its own even when the catalogue hasn't it, by name (Swift's
/// AgentSettings.harnesses): (id, name).
pub fn harness_choices(a: &pb::Agent, catalogue: &[Extension]) -> Vec<(String, String)> {
    let current = harness_id(a);
    let mut out: Vec<(String, String)> = catalogue.iter().filter(|e| is_harness(e)).map(|e| (e.id.clone(), e.name.clone())).collect();
    if !out.iter().any(|(id, _)| *id == current) {
        let name = harness(a, &[]);
        out.push((current, name));
    }
    out.sort_by_key(|(id, name)| (name.to_lowercase(), id.clone()));
    out
}

/// The form as it opens (Swift's `fill`): each row's text, in FORM_LABELS' order; a choice's is the words it shows.
pub fn form_of(a: &pb::Agent, machines: &[String], catalogue: &[Extension]) -> Vec<String> {
    let l = a.limits.as_option();
    let machine = a.machine.as_option().map(|m| m.name.clone()).filter(|m| !m.is_empty()).or_else(|| machine_choices(a, machines).first().cloned());
    let id = harness_id(a);
    let app = harness_choices(a, catalogue).into_iter().find(|(i, _)| *i == id).map(|(_, n)| n).unwrap_or(id);
    vec![
        machine.unwrap_or_default(),
        a.folder.clone().unwrap_or_default(),
        app,
        a.model.clone().unwrap_or_default(),
        tools(a),
        if a.resident == Some(true) { ON } else { OFF }.into(),
        short_number(l.and_then(|l| l.max_duration.as_option()).map(|d| d.seconds as f64 / 60.0).unwrap_or(0.0)),
        short_number(l.and_then(|l| l.max_runs_per_hour).unwrap_or(0) as f64),
        short_number(l.and_then(|l| l.max_budget_usd).unwrap_or(0.0)),
    ]
}

/// A choice row's next value, ← or → (`by` -1 or 1), going round: its machines, its harnesses by name, the two tool
/// choices, On and Off.
pub fn cycled(row: usize, now: &str, by: i32, machines: &[String], harnesses: &[(String, String)]) -> String {
    let list: Vec<String> = match row {
        0 => machines.to_vec(),
        2 => harnesses.iter().map(|(_, n)| n.clone()).collect(),
        4 => vec![BOARD_TOOLS.into(), ALL_TOOLS.into()],
        FORM_SWITCH => vec![OFF.into(), ON.into()],
        _ => return now.to_string(),
    };
    if list.is_empty() {
        return now.to_string();
    }
    let at = list.iter().position(|v| v == now).map(|i| i as i32).unwrap_or(-1);
    let n = list.len() as i32;
    list[((at + by).rem_euclid(n)) as usize].clone()
}

/// What changed between the agent and the form (AgentSettings.changes), only those settings. None: nothing did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AgentChanges {
    pub machine: Option<String>,
    pub folder: Option<String>,
    /// its harness's id
    pub harness: Option<String>,
    /// "" clears it: its harness's own default
    pub model: Option<String>,
    pub tools_all: Option<bool>,
    pub resident: Option<bool>,
    /// minutes, runs an hour, dollars a run; 0 is no limit
    pub limits: Option<(f64, f64, f64)>,
}

/// The form's rows as changes, or why a number won't do ("Runs an hour isn't a number").
pub fn changes_of(a: &pb::Agent, form: &[String], harnesses: &[(String, String)]) -> Result<Option<AgentChanges>, String> {
    let row = |i: usize| form.get(i).map(|t| t.trim().to_string()).unwrap_or_default();
    let number = |i: usize| -> Result<f64, String> {
        let t = row(i);
        if t.is_empty() {
            return Ok(0.0);
        }
        t.parse::<f64>().ok().filter(|n| n.is_finite() && *n >= 0.0).ok_or_else(|| format!("{} isn't a number", FORM_LABELS[i]))
    };
    let text = |new: String, old: Option<String>| (new != old.unwrap_or_default()).then_some(new);
    let mut c = AgentChanges {
        machine: text(row(0), a.machine.as_option().map(|m| m.name.clone())),
        folder: text(row(1), a.folder.clone()),
        model: text(row(3), a.model.clone()),
        ..Default::default()
    };
    let app = row(2);
    let id = harnesses.iter().find(|(_, n)| *n == app).map(|(i, _)| i.clone()).unwrap_or(app);
    if id != harness_id(a) {
        c.harness = Some(id);
    }
    let all = row(4) == ALL_TOOLS;
    if all != (tools(a) == ALL_TOOLS) {
        c.tools_all = Some(all);
    }
    let resident = row(FORM_SWITCH) == ON;
    if resident != (a.resident == Some(true)) {
        c.resident = Some(resident);
    }
    let (minutes, runs, budget) = (number(6)?, number(7)?, number(8)?);
    let l = a.limits.as_option();
    let old = (
        l.and_then(|l| l.max_duration.as_option()).map(|d| d.seconds as f64 / 60.0).unwrap_or(0.0),
        l.and_then(|l| l.max_runs_per_hour).unwrap_or(0) as f64,
        l.and_then(|l| l.max_budget_usd).unwrap_or(0.0),
    );
    if (minutes, runs, budget) != old {
        c.limits = Some((minutes, runs, budget));
    }
    Ok((c != AgentChanges::default()).then_some(c))
}

/// UpdateAgent's request: the changed settings, the mask naming each (a model or folder emptied is named but not
/// given, which clears it).
pub fn update_request(handle: &str, c: &AgentChanges) -> Value {
    let mut changes = serde_json::Map::new();
    let mut mask: Vec<&str> = vec![];
    if let Some(m) = &c.machine {
        mask.push("machine");
        if !m.is_empty() {
            changes.insert("machine".into(), json!({"name": m}));
        }
    }
    if let Some(f) = &c.folder {
        mask.push("folder");
        if !f.is_empty() {
            changes.insert("folder".into(), json!(f));
        }
    }
    if let Some(id) = &c.harness {
        mask.push("harness");
        changes.insert("harness".into(), json!({"id": id}));
    }
    if let Some(m) = &c.model {
        mask.push("model");
        if !m.is_empty() {
            changes.insert("model".into(), json!(m));
        }
    }
    if let Some(all) = c.tools_all {
        mask.push("tools");
        changes.insert("tools".into(), json!(if all { "TOOLS_ALL" } else { "TOOLS_BOARD" }));
    }
    if let Some(r) = c.resident {
        mask.push("resident");
        changes.insert("resident".into(), json!(r));
    }
    if let Some((minutes, runs, budget)) = c.limits {
        mask.push("limits");
        changes.insert(
            "limits".into(),
            json!({"maxDuration": format!("{}s", (minutes * 60.0).round() as i64), "maxRunsPerHour": runs.round() as i64, "maxBudgetUsd": budget}),
        );
    }
    json!({"agent": {"name": handle}, "changes": changes, "updateMask": mask.join(",")})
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
            "machine": {"name": "mac-m4"}, "folder": "~/vel29", "harness": {"id": "claude"}, "model": "opus",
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

    /// Edit how it runs: each change on the agent, as core's answer has it; its settings are now core's, edited by you.
    pub(crate) fn fixture_update_agent(&mut self, handle: &str, c: &AgentChanges) -> Result<(), String> {
        if let Some(why) = self.agent_profiles.refuse.clone() {
            return Err(format!("{NOTES_REFUSED}: {why}"));
        }
        let me = crate::Board::me(self);
        let h = handle.trim_start_matches('@');
        let a = self.agent_profiles.agents.iter_mut().find(|a| a.handle.eq_ignore_ascii_case(h)).ok_or_else(|| format!("{NOTES_REFUSED}: @{h} isn't in the registry"))?;
        let mut answer: pb::Agent = from(json!({}));
        if let Some(changes) = update_request(h, c).get("changes").cloned() {
            answer = from(changes);
        }
        if c.machine.is_some() {
            a.machine = answer.machine.clone();
        }
        if c.folder.is_some() {
            a.folder = answer.folder.clone();
        }
        if c.harness.is_some() {
            a.harness = answer.harness.clone();
        }
        if c.model.is_some() {
            a.model = answer.model.clone();
        }
        if c.tools_all.is_some() {
            a.tools = answer.tools;
        }
        if c.resident.is_some() {
            a.resident = answer.resident;
        }
        if c.limits.is_some() {
            a.limits = answer.limits.clone();
        }
        let edited: pb::Agent = from(json!({"source": "SOURCE_CORE", "updatedBy": {"name": me}, "updatedAt": crate::iso(crate::unix_now())}));
        a.source = edited.source;
        a.updated_by = edited.updated_by;
        a.updated_at = edited.updated_at;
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

    /// How it runs, as Swift's rows say it: its machine, folder, harness and model, tools, session and limits; its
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
                ("Harness", "Claude Code · model opus"),
                ("Tools", "The board's only (starts faster)"),
                ("Session", "Stays open between posts"),
                ("Limits", "Stops after 90 min · 10 runs an hour"),
            ]
        );
        assert_eq!(voice(&a), "Heart · 1×");
        let now = a.updated_at.as_option().unwrap().seconds + 2 * 86_400;
        assert_eq!(source(&a, now), "Edited by @james 2\u{a0}days\u{a0}ago. Its machine still checks every wake against the folders and harnesses it allows.");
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

    /// Edit how it runs, as AgentSettingsEditor: the form opens as the agent is; nothing changed is no changes; each
    /// change is sent alone and named in the mask (an emptied model is named, not given, which clears it); a word
    /// where a number goes says so; Save applies them on the fixture, as edited by you.
    #[test]
    fn edit_how_it_runs_sends_only_what_changed() {
        let mut b = FixtureBoard::new();
        let a = velocity(&b);
        let machines = vec!["nixos".to_string(), "jamess-macbook-air".to_string()];
        let harnesses = harness_choices(&a, &b.extensions());
        let form = form_of(&a, &machines, &b.extensions());
        assert_eq!(form[0], "mac-m4");
        assert_eq!((form[4].as_str(), form[5].as_str(), form[6].as_str(), form[7].as_str(), form[8].as_str()), (BOARD_TOOLS, ON, "90", "10", "0"));
        assert_eq!(changes_of(&a, &form, &harnesses), Ok(None), "as it was: nothing to save");
        assert_eq!(machine_choices(&a, &machines), ["jamess-macbook-air", "mac-m4", "nixos"]);
        assert_eq!(cycled(0, "nixos", 1, &machine_choices(&a, &machines), &harnesses), "jamess-macbook-air", "goes round");
        assert_eq!(cycled(FORM_SWITCH, ON, 1, &[], &harnesses), OFF);
        assert_eq!(cycled(4, BOARD_TOOLS, -1, &[], &harnesses), ALL_TOOLS);

        let mut edit = form.clone();
        edit[0] = "nixos".into();
        edit[3] = "".into();
        edit[4] = ALL_TOOLS.into();
        edit[7] = "12".into();
        let c = changes_of(&a, &edit, &harnesses).unwrap().expect("changes");
        assert_eq!(c, AgentChanges { machine: Some("nixos".into()), model: Some("".into()), tools_all: Some(true), limits: Some((90.0, 12.0, 0.0)), ..Default::default() });
        assert_eq!(
            update_request("velocity", &c),
            json!({"agent": {"name": "velocity"}, "updateMask": "machine,model,tools,limits",
                   "changes": {"machine": {"name": "nixos"}, "tools": "TOOLS_ALL", "limits": {"maxDuration": "5400s", "maxRunsPerHour": 12, "maxBudgetUsd": 0.0}}})
        );
        edit[8] = "five".into();
        assert_eq!(changes_of(&a, &edit, &harnesses), Err("Budget a run ($) isn't a number".into()));

        edit[8] = "0".into();
        b.update_agent("velocity", &c).unwrap();
        let after = velocity(&b);
        assert_eq!(rows(&after, &b.extensions())[0].1, "nixos");
        assert_eq!(after.model, None, "cleared");
        assert_eq!(tools(&after), ALL_TOOLS);
        assert_eq!(limits(after.limits.as_option()), "Stops after 90 min · 12 runs an hour");
        assert_eq!(after.updated_by.as_option().map(|m| m.name.clone()).as_deref(), Some("james"));
        assert_eq!(changes_of(&after, &edit, &harnesses), Ok(None), "the form now matches it");
    }

    /// A configuration is offered only when it has guidance for agents (Ambient's note); one that's only settings isn't.
    #[test]
    fn a_configuration_is_offered_only_with_guidance() {
        let e = |id: &str, adds: &[&str]| -> Extension {
            serde_json::from_value(serde_json::json!({"id": id, "kind": "KIND_CONFIGURATION", "adds": adds})).unwrap()
        };
        let all = [e("ambient", &["ADDS_GUIDANCE"]), e("theme", &[])];
        let ids: Vec<String> = offered("velocity", &all).into_iter().map(|e| e.id).collect();
        assert_eq!(ids, ["ambient"]);
        assert_eq!(kind_words(&all[0]), "Configuration");
    }

    /// Extensions: what it's been given (not its profile), MCP servers first; what it could be given (not in core, not a
    /// harness or a profile); giving one moves it across, taking it away moves it back; a connector leaves its own list.
    #[test]
    fn extensions_are_given_and_taken_away_on_the_fixture() {
        let mut b = FixtureBoard::new();
        let before = granted("velocity", &b.extensions());
        let offer = offered("velocity", &b.extensions());
        assert!(offer.iter().all(|e| !is_harness(e) && !is_profile(e) && !crate::agents_writes::runs_in_core(e)));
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
