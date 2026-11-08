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
}

impl WorkflowsFixture {
    /// The list as it is here: switched and deleted ones changed.
    pub fn list(&self, all: &[Workflow]) -> Vec<Workflow> {
        all.iter()
            .filter(|w| !self.deleted.contains(&w.name))
            .map(|w| {
                let mut w = w.clone();
                if let Some(on) = self.on.get(&w.name) {
                    w.on = *on;
                }
                w
            })
            .collect()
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
