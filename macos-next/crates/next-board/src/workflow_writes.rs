//! Workflows' writes (VEL-46), as Swift's list does them (ios/MessageBoard/Workflows/WorkflowsList.swift,
//! Support/WorkflowEditor.swift): switching one on or off is a person's save of its file with its `on` line set
//! (`WorkflowFile.setting`), at the revision read (`SaveWorkflow {workflow, text, revision}`); switching on shows first
//! what each step would do (a dry run of that file, `TestWorkflow {workflow, text}`); Test is the dry run of the saved
//! file with the last event its trigger saw; Delete is `DeleteWorkflow {workflow}`.
//!
//! On, off and Delete show at once and are put back if core turns them down, with a line saying why (core's words). A
//! dry run's answer comes by its ticket (`Board::tested`).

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
    tests: Vec<Result<DryRun, String>>,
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
    answers: Vec<Result<Workflow, String>>,
}

/// What core says to a save from a revision that isn't the newest (409), in Swift's words.
pub const CHANGED_SINCE: &str = "It's changed since you opened it. Open it again to see what changed.";

/// The canary's file as core has it (Swift's keys-smoke WorkflowFixtures.live): its revision 2, which runs.
pub const CANARY: &str = "name = \"Canary fired\"\non = true\n\n[trigger]\nkind = \"canary\"\n\n[[step]]\nid = \"say\"\npost = { channel = \"#security\", thread = \"Canary\", text = \"Decoy {{ event.memo }} used from {{ event.src_ip }}\" }\n\n[[step]]\nid = \"check\"\nwake = { agent = \"shipwright\", instructions = \"A decoy fired. Check the machine its memo names, and report.\" }\n";

/// gtm-traffic-refresh's revision 13, which runs, and 14, an agent's draft beside it (made up, as the list's row is).
pub const GTM_LIVE: &str = "name = \"GTM traffic refresh\"\non = true\n\n[trigger]\nkind = \"schedule\"\ncron = \"0 6 * * 1\"\n\n[[step]]\nid = \"refresh\"\nwake = { agent = \"gtm\", instructions = \"Refresh last week's traffic numbers.\" }\n";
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
        got.workflow = row.into();
        got.file = crate::from::<crate::pb::WorkflowFile>(serde_json::json!({"revision": revision, "text": text, "savedBy": {"id": format!("mem_{by}"), "name": by}})).into();
        got
    }

    /// A dry run of a file as typed, answered at once: each `[[step]]`'s id, saying it would run.
    pub fn test_text(&mut self, name: &str, text: &str) -> u64 {
        self.acts.push(format!("TestWorkflow {name} text"));
        self.tried.push((name.to_string(), text.to_string()));
        let answer = match &self.refuse {
            Some(why) => Err(why.clone()),
            None => Ok(DryRun {
                steps: step_ids(text).into_iter().map(|id| StepWould { would: format!("would run {id}"), step: id, kind: "step".into() }).collect(),
                event: "{\"sample\":true}".into(),
            }),
        };
        self.tests.push(answer);
        self.tests.len() as u64
    }

    /// A person's save, answered at once: from the newest revision (else core's 409, in Swift's words), or revision 0
    /// for a new one; the file then runs as `me` when it says on.
    pub fn save(&mut self, all: &[Workflow], name: &str, text: &str, revision: i32, me: &str) -> u64 {
        self.acts.push(format!("SaveWorkflow {name} revision={revision} text"));
        self.saves.push((name.to_string(), revision, text.to_string()));
        let row = self.list(all).into_iter().find(|w| w.name == name);
        let answer = match (&self.refuse, row) {
            (Some(why), _) => Err(why.clone()),
            (None, Some(w)) if revision == 0 => Err(format!("{} is taken: a workflow has that id already", w.name)),
            (None, Some(w)) if revision != w.revision => Err(CHANGED_SINCE.to_string()),
            (None, None) if revision != 0 => Err(format!("{name} isn't on the board")),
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
            (Some(why), _) => Err(why.clone()),
            (None, Some(w)) if w.revision == revision && w.live_revision.is_some_and(|l| l != revision) && w.rejected_revision != Some(revision) => {
                self.rejected.insert(name.to_string(), revision);
                Ok(self.list(all).into_iter().find(|w| w.name == name).expect("there"))
            }
            (None, _) => Err(format!("Revision {revision} of {name} isn't a draft waiting")),
        };
        self.answers.push(answer);
        self.answers.len() as u64
    }

    pub fn saved(&self, ticket: u64) -> Option<Result<Workflow, String>> {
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
            (Some(why), _) => Err(why.clone()),
            (None, None) => Err(format!("{name} has no file here to try")),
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

    pub fn tested(&self, ticket: u64) -> Option<Result<DryRun, String>> {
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
        // from a revision that's not the newest: core's 409, in Swift's words
        let t = b.save_workflow("canary", &text, 2).unwrap();
        assert_eq!(b.saved(t), Some(Err(CHANGED_SINCE.into())));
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
        assert!(b.saved(t).unwrap().unwrap_err().contains("is taken"));
        // core turning writes down: the editor says why
        b.wf.refuse = Some("core is down".into());
        let t = b.save_workflow("canary", &text, 3).unwrap();
        assert_eq!(b.saved(t), Some(Err("core is down".into())));
        assert_eq!(b.wf.saves.len(), 5);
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
