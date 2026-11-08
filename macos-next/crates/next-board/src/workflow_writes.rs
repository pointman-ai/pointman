//! Workflows' writes (VEL-46), as Swift's list does them (ios/MessageBoard/Workflows/WorkflowsList.swift,
//! Support/WorkflowEditor.swift): switching one on or off is a person's save of its file with its `on` line set
//! (`WorkflowFile.setting`), at the revision read (`SaveWorkflow {workflow, text, revision}`); switching on shows first
//! what each step would do (a dry run of that file, `TestWorkflow {workflow, text}`); Test is the dry run of the saved
//! file with the last event its trigger saw; Delete is `DeleteWorkflow {workflow}`.
//!
//! On, off and Delete show at once and are put back if core turns them down, with a line saying why (core's words). A
//! dry run's answer comes by its ticket (`Board::tested`). A refused save or dry run keeps what core sent (Swift's
//! `WorkflowCalls.Refused`): a 422's problems, each where it is, and a 409's revision.

use std::collections::HashMap;

use serde_json::Value;

use crate::pb::Workflow;

/// What a refused switch's line starts with: "Couldn't switch canary on: …".
pub const SWITCH_REFUSED: &str = "Couldn't switch";
/// What a refused delete's line starts with: "Couldn't delete canary: …".
pub const DELETE_REFUSED: &str = "Couldn't delete";

/// The file with its `on` line saying `on` (Swift's `WorkflowFile.setting(on:in:)`): the line before the first table
/// changed, else one put under `name`, else at the top.
pub fn setting(on: bool, text: &str) -> String {
    let mut lines: Vec<String> = text.split('\n').map(str::to_string).collect();
    let header = lines.iter().position(|l| l.trim_start().starts_with('[')).unwrap_or(lines.len());
    let is_on = |l: &str| {
        let t = l.split('#').next().unwrap_or_default().trim();
        t.split_once('=').is_some_and(|(k, v)| k.trim() == "on" && matches!(v.trim(), "true" | "false"))
    };
    let is_name = |l: &str| l.split_once('=').is_some_and(|(k, _)| k.trim() == "name");
    if let Some(i) = lines[..header].iter().position(|l| is_on(l)) {
        lines[i] = format!("on = {on}");
    } else if let Some(i) = lines[..header].iter().position(|l| is_name(l)) {
        lines.insert(i + 1, format!("on = {on}"));
    } else {
        lines.insert(0, format!("on = {on}"));
    }
    lines.join("\n")
}

/// One step of a dry run: its id, its kind, and what it would do, in a line, or why it's skipped.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StepWould {
    pub step: String,
    pub kind: String,
    pub would: String,
}

/// What a dry run says (`TestWorkflowResponse`): each step, in order, and the event it tried, as JSON.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DryRun {
    pub steps: Vec<StepWould>,
    pub event: String,
}

/// A dry run from core's answer, as the API's JSON has it.
pub fn dry_run_of(v: &Value) -> DryRun {
    let steps = v["steps"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|s| StepWould {
            step: s["step"].as_str().unwrap_or_default().into(),
            kind: s["kind"].as_str().unwrap_or_default().trim_start_matches("WORKFLOW_STEP_KIND_").to_lowercase(),
            would: s["would"].as_str().unwrap_or_default().into(),
        })
        .collect();
    let event = v.get("event").filter(|e| !e.is_null()).map(|e| e.to_string()).unwrap_or_default();
    DryRun { steps, event }
}

/// A step's line before switching on (Swift's `Workflows.stepLine`): one line, its whitespace collapsed, its `@`s
/// broken so nobody's mentioned, and cut at 200 characters marked "(cut short)", as core's card does.
pub fn step_line(s: &str) -> String {
    let one = s.split_whitespace().collect::<Vec<_>>().join(" ").replace('@', "@\u{2060}");
    if one.chars().count() <= STEP_SHOWN {
        return one;
    }
    one.chars().take(STEP_SHOWN - 1).collect::<String>() + "… (cut short)"
}

/// How much of a step's line shows (Swift's `Workflows.stepShown`).
pub const STEP_SHOWN: usize = 200;

/// A workflow's name as people read it: its title, else its name.
pub fn title_of(w: &Workflow) -> String {
    if w.title.is_empty() { w.name.clone() } else { w.title.clone() }
}

/// One thing wrong with a file, as core's 422 lists it (`workflow_graph.problem`; Swift's `Refused.Problem`): where it
/// is (a node's id, `step 2`, `name`; empty for the whole file), what's wrong, its code, how to fix it, and whether
/// it's only a warning.
#[derive(Clone, Debug, Default, PartialEq, serde::Deserialize)]
pub struct Problem {
    pub at: Option<String>,
    pub message: String,
    pub code: Option<String>,
    pub fix: Option<String>,
    #[serde(default)]
    pub warning: bool,
}

/// A save, a rejection or a dry run core turned down (Swift's `WorkflowCalls.Refused`): its status (0: not core's, or
/// not a status), core's words, a file's problems (422), and the revision core has now (409).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Refused {
    pub status: u16,
    pub message: String,
    pub problems: Vec<Problem>,
    pub revision: Option<i32>,
}

impl Refused {
    /// The editor's line for it, as Swift's save says it: a 409's "It's changed since you opened it (revision 7)…"
    /// ("?" when core didn't say which), else core's words.
    pub fn line(&self) -> String {
        if self.status == 409 {
            let rev = self.revision.map(|r| r.to_string()).unwrap_or_else(|| "?".into());
            format!("It's changed since you opened it (revision {rev}). Open it again to see what changed.")
        } else {
            self.message.clone()
        }
    }

    /// Core's 409 to a save from a revision that isn't the newest (`workflows.Stale`): the revision it has now, in its
    /// words.
    pub fn changed_since(revision: Option<i32>) -> Refused {
        let message = match revision {
            Some(r) => format!("the workflow has changed since revision {}: read it again", if r > 0 { r - 1 } else { 0 }),
            None => "the workflow has changed: read it again".into(),
        };
        Refused { status: 409, message, problems: vec![], revision }
    }

    /// Core's 422 for a file with `problems`, its message theirs joined as core joins them (`workflows.Problems`).
    pub fn problems(problems: Vec<Problem>) -> Refused {
        let joined = problems
            .iter()
            .map(|p| match p.at.as_deref() {
                Some(at) if !at.is_empty() => format!("{at}: {}", p.message),
                _ => p.message.clone(),
            })
            .collect::<Vec<_>>()
            .join("; ");
        Refused { status: 422, message: joined.chars().take(2000).collect(), problems, revision: None }
    }
}

/// Words alone: not core's status (the fixture's refusals, a call that didn't reach core).
impl From<String> for Refused {
    fn from(message: String) -> Refused {
        Refused { message, ..Default::default() }
    }
}

/// Core's node kinds (`workflow_graph.CATALOG`), in its order: a step list's trigger and steps are one of these.
pub const KINDS: &[&str] = &[
    "trigger.webhook", "trigger.canary", "trigger.schedule", "trigger.event", "trigger.manual", "post", "wake", "panel", "needs_you", "ask",
    "wait", "stop", "if", "join", "foreach", "call", "run", "field", "const", "template",
];

/// Core's words for a kind that's planned but not here yet (`workflow_graph.LATER`).
fn later(kind: &str) -> Option<&'static str> {
    (kind == "trigger.extension").then_some("an extension's events start workflows in version 2")
}

/// Edit distance, as core's `_lev`.
fn lev(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut d: Vec<usize> = (0..=b.len()).collect();
    for (n, ca) in a.chars().enumerate() {
        let mut prev = d[0];
        d[0] = n + 1;
        for (m, cb) in b.iter().enumerate() {
            let here = (d[m + 1] + 1).min(d[m] + 1).min(prev + usize::from(ca != *cb));
            prev = d[m + 1];
            d[m + 1] = here;
        }
    }
    d[b.len()]
}

/// The kind nearest `word` (core's `nearest`: the first of the closest, in KINDS' order).
fn nearest(word: &str) -> &'static str {
    KINDS.iter().copied().min_by_key(|k| lev(word, k)).unwrap_or_default()
}

/// A step's node id as core makes it (`_node_id`): lower case, anything but a-z, 0-9 and _ made _, 64 at most.
fn node_id(raw: &str) -> String {
    let id: String = raw.to_lowercase().chars().map(|c| if c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' { c } else { '_' }).take(64).collect();
    if id.is_empty() { "step".into() } else { id }
}

/// What core's check says of a step list's kinds (`validate`'s E_UNKNOWN_KIND): a problem for its trigger's kind (at
/// `t`, the node it makes) and each step's (at its id) that isn't one of core's. Only kinds: the rest of a file isn't
/// checked here.
pub fn kind_problems(text: &str) -> Vec<Problem> {
    // (where, kind) in the file's order: the trigger's, then each step's
    let mut kinds: Vec<(String, String)> = vec![];
    let mut table = "";
    let mut step: Option<(usize, Option<String>, Vec<String>)> = None;
    let mut steps = 0;
    // a step of one kind, at its node's id (a step with none, or more than one, is another of core's problems)
    fn end_step(step: &mut Option<(usize, Option<String>, Vec<String>)>, kinds: &mut Vec<(String, String)>) {
        if let Some((n, id, ks)) = step.take()
            && ks.len() == 1
        {
            kinds.push((node_id(&id.unwrap_or_else(|| format!("step{n}"))), ks[0].clone()));
        }
    }
    for l in text.lines() {
        let t = l.split(" #").next().unwrap_or_default().trim();
        if t.starts_with('[') {
            end_step(&mut step, &mut kinds);
            table = match t {
                "[trigger]" => {
                    kinds.push(("t".into(), String::new()));
                    "trigger"
                }
                "[[step]]" => {
                    steps += 1;
                    step = Some((steps, None, vec![]));
                    "step"
                }
                _ => "",
            };
            continue;
        }
        let Some((k, v)) = t.split_once('=') else { continue };
        let k = k.trim();
        if k.is_empty() || !k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            continue;
        }
        match table {
            "trigger" if k == "kind" => {
                if let Some(t) = kinds.iter_mut().rev().find(|(at, _)| at == "t") {
                    t.1 = v.trim().trim_matches('"').to_string();
                }
            }
            "step" => {
                let Some((_, id, ks)) = step.as_mut() else { continue };
                match k {
                    "id" => *id = Some(v.trim().trim_matches('"').to_string()),
                    "if" | "after" => {}
                    _ => ks.push(k.to_string()),
                }
            }
            _ => {}
        }
    }
    end_step(&mut step, &mut kinds);
    kinds
        .into_iter()
        .filter_map(|(at, kind)| {
            let kind = if at == "t" && !kind.starts_with("trigger.") { format!("trigger.{kind}") } else { kind };
            (!KINDS.contains(&kind.as_str())).then(|| Problem {
                message: later(&kind).map(str::to_string).unwrap_or_else(|| format!("Unknown kind {kind}.")),
                fix: Some(format!("Did you mean {}?", nearest(&kind))),
                code: Some("E_UNKNOWN_KIND".into()),
                at: Some(at),
                warning: false,
            })
        })
        .collect()
}

/// How a refused write is put back.
#[derive(Debug)]
enum Back {
    /// on or off as it was, unless it's been switched since (`made`: what the write made it)
    Switch { name: String, was: bool, made: bool },
    /// a deleted workflow back in the list
    Deleted(String),
}

/// The fixture's workflow writes: what's changed here, how core answers, and what's been asked of it.
#[derive(Debug, Default)]
pub struct WorkflowsFixture {
    /// switched here: on or off, by name
    pub on: HashMap<String, bool>,
    /// deleted here
    pub deleted: Vec<String>,
    /// set: core turns down every write from now on, saying this
    pub refuse: Option<String>,
    /// what's been asked of core, in order: `SaveWorkflow canary on=false revision=12`, `TestWorkflow canary`,
    /// `DeleteWorkflow canary`
    pub acts: Vec<String>,
    /// dry runs' answers, by ticket (from 1)
    tests: Vec<Result<DryRun, Refused>>,
    turned_down: Vec<(Back, String)>,
    /// the editor's: revisions saved here, by name ((revision, text, who saved it), oldest first), on top of the seeds
    saved_here: HashMap<String, Vec<(i32, String, String)>>,
    /// workflows made here (a save at revision 0)
    pub made: Vec<Workflow>,
    /// the revision that runs since a person's save here, by name
    live: HashMap<String, i32>,
    /// drafts turned down here, by name: the revision
    pub rejected: HashMap<String, i32>,
    /// files as typed in a dry run: (name, text)
    pub tried: Vec<(String, String)>,
    /// saves sent: (name, revision, text)
    pub saves: Vec<(String, i32, String)>,
    /// saves' and rejections' answers, by ticket (from 1)
    answers: Vec<Result<Workflow, Refused>>,
}

/// The canary's file as core has it (Swift's keys-smoke WorkflowFixtures.live): its revision 2, which runs.
pub const CANARY: &str = "name = \"Canary fired\"\non = true\n\n[trigger]\nkind = \"canary\"\n\n[[step]]\nid = \"say\"\npost = { channel = \"#security\", thread = \"Canary\", text = \"Decoy {{ event.memo }} used from {{ event.src_ip }}\" }\n\n[[step]]\nid = \"check\"\nwake = { agent = \"shipwright\", instructions = \"A decoy fired. Check the machine its memo names, and report.\" }\n";

/// gtm-traffic-refresh's revision 13, which runs, and 14, an agent's draft beside it (made up, as the list's row is).
pub const GTM_LIVE: &str = "name = \"GTM traffic refresh\"\non = true\n\n[trigger]\nkind = \"schedule\"\ncron = \"0 6 * * 1\"\n\n[[step]]\nid = \"refresh\"\nwake = { agent = \"gtm\", instructions = \"Refresh last week's traffic numbers.\" }\n\n[[step]]\nid = \"log\"\npost = { channel = \"#gtm-log\", text = \"Traffic refreshed.\" }\n";
pub const GTM_DRAFT: &str = "name = \"GTM traffic refresh\"\non = true\n\n[trigger]\nkind = \"schedule\"\ncron = \"0 6 * * 1\"\n\n[[step]]\nid = \"refresh\"\nwake = { agent = \"gtm\", instructions = \"Refresh last week's traffic numbers, and say what moved.\" }\n\n[[step]]\nid = \"tell\"\npost = { channel = \"#gtm\", thread = \"Traffic\", text = \"Last week's numbers are in.\" }\n";

/// A top-level line's value in a workflow's file (before its first table): `name = "x"` gives x.
pub fn top_value(text: &str, key: &str) -> Option<String> {
    for l in text.lines() {
        let t = l.trim_start();
        if t.starts_with('[') {
            break;
        }
        let t = t.split(" #").next().unwrap_or_default();
        if let Some((k, v)) = t.split_once('=')
            && k.trim() == key
        {
            return Some(v.trim().trim_matches('"').to_string());
        }
    }
    None
}

/// Whether the file, saved, says on (`on = true` before its first table).
pub fn says_on(text: &str) -> bool {
    top_value(text, "on").as_deref() == Some("true")
}

/// The file with its `name` line saying `title` (the line changed, else one put at the top): what the editor's Name
/// field writes.
pub fn naming(title: &str, text: &str) -> String {
    let quoted = format!("name = \"{}\"", title.replace('\\', "\\\\").replace('"', "\\\""));
    let mut lines: Vec<String> = text.split('\n').map(str::to_string).collect();
    let header = lines.iter().position(|l| l.trim_start().starts_with('[')).unwrap_or(lines.len());
    match lines[..header].iter().position(|l| l.split_once('=').is_some_and(|(k, _)| k.trim() == "name")) {
        Some(i) => lines[i] = quoted,
        None => lines.insert(0, quoted),
    }
    lines.join("\n")
}

/// Each `[[step]]`'s id in a file, in order.
pub fn step_ids(text: &str) -> Vec<String> {
    let mut ids = vec![];
    let mut in_step = false;
    for l in text.lines() {
        let t = l.trim();
        if t.starts_with('[') {
            in_step = t == "[[step]]";
            continue;
        }
        if in_step
            && let Some((k, v)) = t.split_once('=')
            && k.trim() == "id"
        {
            ids.push(v.trim().trim_matches('"').to_string());
            in_step = false;
        }
    }
    ids
}

/// The revision a listed workflow's file is at before anything's saved here: the row's.
fn all_revision(w: &Workflow) -> i32 {
    w.revision
}

/// A workflow's file as the fixture makes it up from its row and graph, when there's no seed: its name and on lines,
/// its trigger's kind, a step for each node that isn't the trigger.
fn made_up(w: &Workflow, graph: Option<&crate::pb::WorkflowGraph>) -> String {
    let kind = format!("{:?}", w.trigger.as_known().unwrap_or_default()).trim_start_matches("WORKFLOW_TRIGGER_KIND_").to_lowercase();
    let mut t = format!("name = \"{}\"\non = {}\n\n[trigger]\nkind = \"{kind}\"\n", w.title, w.on);
    for n in graph.map(|g| g.nodes.iter().filter(|n| !n.kind.starts_with("trigger.")).collect::<Vec<_>>()).unwrap_or_default() {
        t.push_str(&format!("\n[[step]]\nid = \"{}\"\nrun = {{ kind = \"{}\" }}\n", n.id, n.kind));
    }
    t
}

impl WorkflowsFixture {
    /// The list as it is here: switched and deleted ones changed.
    pub fn list(&self, all: &[Workflow]) -> Vec<Workflow> {
        all.iter()
            .chain(self.made.iter())
            .filter(|w| !self.deleted.contains(&w.name))
            .map(|w| {
                let mut w = w.clone();
                if let Some(on) = self.on.get(&w.name) {
                    w.on = *on;
                }
                if let Some((rev, _, _)) = self.saved_here.get(&w.name).and_then(|v| v.last()) {
                    w.revision = *rev;
                }
                if let Some(live) = self.live.get(&w.name) {
                    w.live_revision = Some(*live);
                }
                if let Some(r) = self.rejected.get(&w.name) {
                    w.rejected_revision = Some(*r);
                }
                w
            })
            .collect()
    }

    /// Every revision of a workflow's file here, oldest first: its seed (the canary's and gtm-traffic-refresh's are
    /// Swift's and made up; the rest made up from the row and its graph), then what's been saved here.
    fn revisions(&self, w: &Workflow, graph: Option<&crate::pb::WorkflowGraph>) -> Vec<(i32, String, String)> {
        let mut v = match w.name.as_str() {
            "canary" => vec![(2, CANARY.to_string(), "shipwright".to_string())],
            "gtm-traffic-refresh" => vec![(13, GTM_LIVE.to_string(), "james".to_string()), (14, GTM_DRAFT.to_string(), "pm-cli".to_string())],
            _ if self.made.iter().any(|m| m.name == w.name) => vec![],
            _ => {
                let base = all_revision(w);
                vec![(base, made_up(w, graph), "james".to_string())]
            }
        };
        v.extend(self.saved_here.get(&w.name).cloned().unwrap_or_default());
        v
    }

    /// GetWorkflow's answer here: the row as it is now, its newest file, and core's graph and diff where the fixture
    /// has them. None: no such workflow.
    pub fn file(&self, all: &[Workflow], details: &HashMap<String, crate::pb::GetWorkflowResponse>, name: &str) -> Option<crate::pb::GetWorkflowResponse> {
        let row = self.list(all).into_iter().find(|w| w.name == name)?;
        let newest = self.revisions(&row, details.get(name).and_then(|d| d.graph.as_option())).last().cloned()?;
        Some(self.answer_with(details, row, newest))
    }

    /// GetWorkflow {revision}'s answer here: that revision's file. None: no such workflow or revision.
    pub fn revision_of(&self, all: &[Workflow], details: &HashMap<String, crate::pb::GetWorkflowResponse>, name: &str, revision: i32) -> Option<crate::pb::GetWorkflowResponse> {
        let row = self.list(all).into_iter().find(|w| w.name == name)?;
        let at = self.revisions(&row, details.get(name).and_then(|d| d.graph.as_option())).into_iter().find(|r| r.0 == revision)?;
        Some(self.answer_with(details, row, at))
    }

    fn answer_with(&self, details: &HashMap<String, crate::pb::GetWorkflowResponse>, row: Workflow, (revision, text, by): (i32, String, String)) -> crate::pb::GetWorkflowResponse {
        let mut got = details.get(&row.name).cloned().unwrap_or_default();
        // core's diff comes only with a draft that waits beside the revision that runs
        let waits = row.revision == revision && row.live_revision.is_some_and(|l| l != revision) && row.rejected_revision != Some(revision);
        if !waits {
            got.diff = Default::default();
        }
        got.workflow = row.into();
        got.file = crate::from::<crate::pb::WorkflowFile>(serde_json::json!({"revision": revision, "text": text, "savedBy": {"id": format!("mem_{by}"), "name": by}})).into();
        got
    }

    /// A dry run of a file as typed, answered at once: each `[[step]]`'s id, saying it would run; a trigger or step
    /// kind that isn't core's, core's 422 with a problem for each.
    pub fn test_text(&mut self, name: &str, text: &str) -> u64 {
        self.acts.push(format!("TestWorkflow {name} text"));
        self.tried.push((name.to_string(), text.to_string()));
        let problems = kind_problems(text);
        let answer = match &self.refuse {
            Some(why) => Err(Refused::from(why.clone())),
            None if !problems.is_empty() => Err(Refused::problems(problems)),
            None => Ok(DryRun {
                steps: step_ids(text).into_iter().map(|id| StepWould { would: format!("would run {id}"), step: id, kind: "step".into() }).collect(),
                event: "{\"sample\":true}".into(),
            }),
        };
        self.tests.push(answer);
        self.tests.len() as u64
    }

    /// A person's save, answered at once: from the newest revision (else core's 409, with the newest), or revision 0
    /// for a new one; the file then runs as `me` when it says on. A trigger or step kind that isn't core's: core's
    /// 422, checked first, as core reads the file before its revision.
    pub fn save(&mut self, all: &[Workflow], name: &str, text: &str, revision: i32, me: &str) -> u64 {
        self.acts.push(format!("SaveWorkflow {name} revision={revision} text"));
        self.saves.push((name.to_string(), revision, text.to_string()));
        let row = self.list(all).into_iter().find(|w| w.name == name);
        let problems = kind_problems(text);
        let answer = match (&self.refuse, row) {
            (Some(why), _) => Err(Refused::from(why.clone())),
            (None, _) if !problems.is_empty() => Err(Refused::problems(problems)),
            (None, Some(w)) if revision == 0 => Err(format!("{} is taken: a workflow has that id already", w.name).into()),
            (None, Some(w)) if revision != w.revision => Err(Refused::changed_since(Some(w.revision))),
            (None, None) if revision != 0 => Err(format!("{name} isn't on the board").into()),
            (None, row) => {
                let next = row.as_ref().map(|w| w.revision + 1).unwrap_or(1);
                if row.is_none() {
                    let title = top_value(text, "name").unwrap_or_else(|| name.to_string());
                    self.made.push(crate::from(serde_json::json!({"id": format!("flow_{name}"), "name": name, "title": title, "revision": 1})));
                }
                self.saved_here.entry(name.to_string()).or_default().push((next, text.to_string(), me.to_string()));
                self.on.insert(name.to_string(), says_on(text));
                self.live.insert(name.to_string(), next);
                Ok(self.list(all).into_iter().find(|w| w.name == name).expect("just saved"))
            }
        };
        self.answers.push(answer);
        self.answers.len() as u64
    }

    /// An agent's draft turned down, answered at once: it must be the one waiting.
    pub fn reject(&mut self, all: &[Workflow], name: &str, revision: i32) -> u64 {
        self.acts.push(format!("RejectWorkflow {name} revision={revision}"));
        let row = self.list(all).into_iter().find(|w| w.name == name);
        let answer = match (&self.refuse, row) {
            (Some(why), _) => Err(Refused::from(why.clone())),
            (None, Some(w)) if w.revision == revision && w.live_revision.is_some_and(|l| l != revision) && w.rejected_revision != Some(revision) => {
                self.rejected.insert(name.to_string(), revision);
                Ok(self.list(all).into_iter().find(|w| w.name == name).expect("there"))
            }
            (None, _) => Err(format!("Revision {revision} of {name} isn't a draft waiting").into()),
        };
        self.answers.push(answer);
        self.answers.len() as u64
    }

    pub fn saved(&self, ticket: u64) -> Option<Result<Workflow, Refused>> {
        self.answers.get((ticket as usize).checked_sub(1)?).cloned()
    }

    pub fn switch(&mut self, all: &[Workflow], name: &str, on: bool) -> Result<(), String> {
        let Some(w) = self.list(all).into_iter().find(|w| w.name == name) else { return Err(format!("{name} isn't on the board")) };
        if w.on == on {
            return Ok(());
        }
        self.acts.push(format!("SaveWorkflow {name} on={on} revision={}", w.revision));
        self.on.insert(name.into(), on);
        if let Some(why) = &self.refuse {
            let line = format!("{SWITCH_REFUSED} {} {}: {why}", title_of(&w), if on { "on" } else { "off" });
            self.turned_down.push((Back::Switch { name: name.into(), was: w.on, made: on }, line));
        }
        Ok(())
    }

    pub fn delete(&mut self, all: &[Workflow], name: &str) -> Result<(), String> {
        let Some(w) = self.list(all).into_iter().find(|w| w.name == name) else { return Err(format!("{name} isn't on the board")) };
        self.acts.push(format!("DeleteWorkflow {name}"));
        self.deleted.push(name.into());
        if let Some(why) = &self.refuse {
            self.turned_down.push((Back::Deleted(name.into()), format!("{DELETE_REFUSED} {}: {why}", title_of(&w))));
        }
        Ok(())
    }

    /// A dry run, answered at once: the steps of its graph (its trigger left out), each saying what it would do.
    pub fn test(&mut self, graph: Option<&crate::pb::WorkflowGraph>, name: &str, on: Option<bool>) -> u64 {
        self.acts.push(match on {
            Some(on) => format!("TestWorkflow {name} text(on={on})"),
            None => format!("TestWorkflow {name}"),
        });
        let answer = match (&self.refuse, graph) {
            (Some(why), _) => Err(Refused::from(why.clone())),
            (None, None) => Err(format!("{name} has no file here to try").into()),
            (None, Some(g)) => {
                let steps = g
                    .nodes
                    .iter()
                    .filter(|n| !n.kind.starts_with("trigger."))
                    .map(|n| StepWould { step: n.id.clone(), kind: n.kind.clone(), would: format!("would run {} ({})", n.id, n.kind) })
                    .collect();
                Ok(DryRun { steps, event: "{\"sample\":true}".into() })
            }
        };
        self.tests.push(answer);
        self.tests.len() as u64
    }

    pub fn tested(&self, ticket: u64) -> Option<Result<DryRun, Refused>> {
        self.tests.get((ticket as usize).checked_sub(1)?).cloned()
    }

    /// The writes core turned down, put back unless changed since: their lines, newest first.
    pub fn take_turned_down(&mut self) -> Vec<String> {
        let mut lines = vec![];
        for (back, line) in std::mem::take(&mut self.turned_down).into_iter().rev() {
            match back {
                Back::Switch { name, was, made } => {
                    if self.on.get(&name) == Some(&made) {
                        self.on.insert(name, was);
                        lines.push(line);
                    }
                }
                Back::Deleted(name) => {
                    if let Some(i) = self.deleted.iter().position(|d| *d == name) {
                        self.deleted.remove(i);
                        lines.push(line);
                    }
                }
            }
        }
        lines
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Board, FixtureBoard};

    #[test]
    fn the_editors_saves_rejections_and_dry_runs_answer_by_ticket() {
        let mut b = FixtureBoard::new();
        // a file read, a revision beside a draft
        let canary = b.workflow("canary").unwrap();
        assert_eq!(canary.file.as_option().map(|f| (f.revision, f.text.as_str())), Some((2, CANARY)));
        assert_eq!(b.workflow_revision("gtm-traffic-refresh", 13).and_then(|g| g.file.as_option().map(|f| f.text.clone())).as_deref(), Some(GTM_LIVE));
        assert!(b.workflow_revision("gtm-traffic-refresh", 12).is_none());
        // a dry run of a file as typed: its steps
        let t = b.test_workflow_text("canary", CANARY).unwrap();
        assert_eq!(b.tested(t).unwrap().unwrap().steps.iter().map(|s| s.step.as_str()).collect::<Vec<_>>(), ["say", "check"]);
        // a save from the revision read: the next revision, live, on as the file says
        let text = setting(false, &naming("Canary, off", CANARY));
        let t = b.save_workflow("canary", &text, 2).unwrap();
        let row = b.saved(t).unwrap().unwrap();
        assert_eq!((row.revision, row.live_revision, row.on), (3, Some(3), false));
        assert_eq!(b.workflow("canary").unwrap().file.as_option().map(|f| f.text.clone()), Some(text.clone()));
        // from a revision that's not the newest: core's 409, with the newest, in Swift's words
        let t = b.save_workflow("canary", &text, 2).unwrap();
        let r = b.saved(t).unwrap().unwrap_err();
        assert_eq!(r, Refused::changed_since(Some(3)));
        assert_eq!((r.status, r.revision), (409, Some(3)));
        assert_eq!(r.line(), "It's changed since you opened it (revision 3). Open it again to see what changed.");
        // a draft turned down: no longer waiting; twice is refused
        let t = b.reject_workflow("gtm-traffic-refresh", 14).unwrap();
        assert_eq!(b.saved(t).unwrap().unwrap().rejected_revision, Some(14));
        let t = b.reject_workflow("gtm-traffic-refresh", 14).unwrap();
        assert!(b.saved(t).unwrap().is_err());
        // a new one at revision 0, in the list; its id taken after
        let t = b.save_workflow("pr-review", "name = \"PR review\"\non = false\n", 0).unwrap();
        assert_eq!(b.saved(t).unwrap().unwrap().title, "PR review");
        assert!(b.workflows().iter().any(|w| w.name == "pr-review" && w.revision == 1));
        let t = b.save_workflow("pr-review", "x", 0).unwrap();
        assert!(b.saved(t).unwrap().unwrap_err().message.contains("is taken"));
        // core turning writes down: the editor says why
        b.wf.refuse = Some("core is down".into());
        let t = b.save_workflow("canary", &text, 3).unwrap();
        assert_eq!(b.saved(t), Some(Err(Refused::from("core is down".to_string()))));
        assert_eq!(b.wf.saves.len(), 5);
    }

    #[test]
    fn a_kind_that_isnt_cores_is_its_422_with_a_problem_each() {
        let mut b = FixtureBoard::new();
        let bad = CANARY.replace("kind = \"canary\"", "kind = \"cron\"").replace("post = {", "posst = {");
        // a dry run of it as typed
        let t = b.test_workflow_text("canary", &bad).unwrap();
        let r = b.tested(t).unwrap().unwrap_err();
        assert_eq!((r.status, r.revision), (422, None));
        let shown = |p: &Problem| (p.at.clone().unwrap_or_default(), p.message.clone(), p.code.clone().unwrap_or_default(), p.fix.clone().unwrap_or_default());
        assert_eq!(
            r.problems.iter().map(shown).collect::<Vec<_>>(),
            [
                ("t".into(), "Unknown kind trigger.cron.".into(), "E_UNKNOWN_KIND".into(), "Did you mean trigger.event?".into()),
                ("say".into(), "Unknown kind posst.".into(), "E_UNKNOWN_KIND".into(), "Did you mean post?".into()),
            ]
        );
        assert_eq!(r.message, "t: Unknown kind trigger.cron.; say: Unknown kind posst.", "core's Problems joined");
        assert_eq!(r.line(), r.message);
        // a save of it, even from an older revision: the 422, as core reads the file first; nothing saved
        let t = b.save_workflow("canary", &bad, 1).unwrap();
        assert_eq!(b.saved(t).unwrap().unwrap_err().problems, r.problems);
        assert_eq!(b.workflow("canary").unwrap().file.as_option().map(|f| f.revision), Some(2));
        // a 409 with no revision says ?
        assert_eq!(Refused { status: 409, ..Default::default() }.line(), "It's changed since you opened it (revision ?). Open it again to see what changed.");
    }

    #[test]
    fn kinds_are_read_as_core_reads_a_step_list() {
        assert!(kind_problems(CANARY).is_empty() && kind_problems(GTM_DRAFT).is_empty());
        assert!(kind_problems("x").is_empty() && kind_problems("name = \"PR review\"\non = false\n").is_empty(), "only kinds are checked");
        let ps = kind_problems("name = \"x\"\n[trigger]\nkind = \"extension\"\n\n[[step]]\npanell = { person = \"j\" }\n\n[[step]]\nid = \"Tell-Them\"\nif = [{ field = \"a\", is = \"b\" }]\nwake = { agent = \"a\" }\n\n[[step]]\nid = \"two\"\npost = {}\nwake = {}\n");
        assert_eq!(ps.iter().map(|p| (p.at.as_deref().unwrap(), p.message.as_str())).collect::<Vec<_>>(), [
            ("t", "an extension's events start workflows in version 2"),
            ("step1", "Unknown kind panell."),
        ], "a step with no id is step<n>; one of two kinds isn't this problem");
        assert_eq!(ps[1].fix.as_deref(), Some("Did you mean panel?"));
        assert_eq!(lev("kitten", "sitting"), 3);
    }

    #[test]
    fn the_on_line_is_set_where_swift_sets_it() {
        assert_eq!(setting(false, "name = \"x\"\non = true\n\n[[node]]\non = true"), "name = \"x\"\non = false\n\n[[node]]\non = true");
        assert_eq!(setting(true, "name = \"x\"\ntitle = \"X\"\n[trigger]"), "name = \"x\"\non = true\ntitle = \"X\"\n[trigger]");
        assert_eq!(setting(true, "title = \"X\""), "on = true\ntitle = \"X\"");
        assert_eq!(setting(true, "on = false  # for now\n"), "on = true\n", "a comment after it goes with it, as Swift's");
    }

    #[test]
    fn a_dry_run_reads_cores_answer_and_step_lines_are_swifts() {
        let d = dry_run_of(&serde_json::json!({"event": {"a": 1}, "steps": [{"step": "post", "kind": "WORKFLOW_STEP_KIND_POST", "would": "post in #x"}]}));
        assert_eq!(d.steps, [StepWould { step: "post".into(), kind: "post".into(), would: "post in #x".into() }]);
        assert_eq!(d.event, r#"{"a":1}"#);
        let long = step_line(&"a".repeat(250));
        assert!(long.ends_with("… (cut short)") && long.starts_with(&"a".repeat(199)) && !long.starts_with(&"a".repeat(200)));
        assert_eq!(step_line("post  in\n#x for @james"), "post in #x for @\u{2060}james");
    }

    #[test]
    fn switching_and_deleting_show_at_once_and_a_refusal_goes_back_with_its_line() {
        let mut b = FixtureBoard::new();
        let on = |b: &FixtureBoard, n: &str| b.workflows().iter().find(|w| w.name == n).map(|w| w.on);
        assert_eq!(on(&b, "canary"), Some(true));
        let v = b.version();
        b.switch_workflow("canary", false).unwrap();
        assert!(b.version() > v);
        assert_eq!(on(&b, "canary"), Some(false), "at once");
        b.delete_workflow("cve-scan-fix").unwrap();
        assert_eq!(on(&b, "cve-scan-fix"), None, "gone at once");
        assert!(b.take_refused().is_empty());
        b.wf.refuse = Some("only the workspace's owners delete a workflow; archive it instead".into());
        b.delete_workflow("canary").unwrap();
        b.switch_workflow("release-core", false).unwrap();
        assert_eq!((on(&b, "canary"), on(&b, "release-core")), (None, Some(false)));
        let lines = b.take_refused();
        assert_eq!(on(&b, "canary"), Some(false), "back, as it was (switched off before)");
        assert_eq!(on(&b, "release-core"), Some(true));
        assert!(lines.iter().any(|l| l == "Couldn't delete Canary fired: only the workspace's owners delete a workflow; archive it instead"), "{lines:?}");
        assert!(lines.iter().any(|l| l.starts_with("Couldn't switch") && l.ends_with(" off: only the workspace's owners delete a workflow; archive it instead")), "{lines:?}");
        assert_eq!(b.wf.acts[..2], ["SaveWorkflow canary on=false revision=".to_string() + &b.workflows().iter().find(|w| w.name == "canary").unwrap().revision.to_string(), "DeleteWorkflow cve-scan-fix".into()]);
    }

    #[test]
    fn a_dry_run_is_answered_by_its_ticket() {
        let mut b = FixtureBoard::new();
        let t = b.test_workflow("canary", None).unwrap();
        let d = b.tested(t).unwrap().unwrap();
        assert!(!d.steps.is_empty() && d.steps.iter().all(|s| !s.kind.starts_with("trigger.")), "{d:?}");
        let t2 = b.test_workflow("release-apps", Some(true)).unwrap();
        assert!(b.tested(t2).unwrap().is_err(), "no file here to try");
        assert_eq!(b.wf.acts, ["TestWorkflow canary", "TestWorkflow release-apps text(on=true)"]);
        assert_eq!(b.tested(99), None);
    }
}
