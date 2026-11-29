//! The workflow editor (FLOW-4), as Swift's (ios/MessageBoard/Support/WorkflowEditor.swift, Workflows/WorkflowSheet.swift):
//! one workflow's file in a sheet over the list, on three pages, Make, Test and Log (⌃⇥ between them). Return on a row
//! opens it, N a new one. Make edits the file: its Name, then, when the fields can show the file (file.rs), its three
//! parts: 1 When this happens (the trigger's kind as chips, ⌥⌘K's picker, and its own fields), its `where`, and 3 Do
//! this, a card for each step with its id, its fields as core's schema has them (a `{{ }}` picker on the long ones),
//! its `if`, and buttons to move it or take it out; ⌥⌘A's picker adds one. ⌥⌘E edits the file as text instead (and a
//! file the fields can't show, a graph's, opens that way). Tab goes through the fields. ⌃⌘↩ is a dry run of the file as
//! typed, on Test, nothing saved; ⌃⌘O sets its `on`; ⌘↩ saves as you, from the revision read: a save that leaves it on
//! shows every step first, and Return saves. An agent's draft opens beside the revision that runs, as a diff: ⌘↩
//! accepts the draft's own text, ⌃⌘⌫ turns it down. Esc closes the sheet (the summary or a picker first).
//!
//! Saves wait for core's answer (`Board::save_workflow`, `saved`), as Swift's do: nothing shows as saved before it.

use std::cell::Cell;

use gpui::{AnyElement, Context, Entity, FocusHandle, Focusable, FontWeight, MouseButton, Rgba, ScrollHandle, Window, div, point, prelude::*, px, rems};
use next_board::workflow_writes::{Problem, naming, says_on, setting, step_line, top_value};
use next_board::{Board, Workflow, WorkflowEvent, WorkflowRun};
use next_theme::Palette;
use next_theme::tokens::{TypeStyle, Typed};
use next_ui::accesskit::{Action as A11yAction, Node, NodeId, Role};
use next_ui::{TextInput, track};

use crate::graph::Mark;
use crate::{WorkflowsView, canvas};
use crate::file::{self, Schema, WorkflowFile};
use crate::words as w;

// the editor's accessibility node ids: 178,000 to 178,999
pub const A_SHEET: u64 = 178_000;
pub const A_PAGE: u64 = 178_001; // + page (Make, Test, Log)
pub const A_NAME: u64 = 178_010;
pub const A_FILE: u64 = 178_011;
pub const A_MESSAGE: u64 = 178_012;
pub const A_CANCEL: u64 = 178_020;
pub const A_TEST: u64 = 178_021;
pub const A_SAVE: u64 = 178_022;
pub const A_REJECT: u64 = 178_023;
pub const A_LINE: u64 = 178_100; // + a line on Test, the Log, or the draft's diff
pub const A_SUMMARY: u64 = 178_500;
pub const A_SUMMARY_YES: u64 = 178_501;
pub const A_SUMMARY_NO: u64 = 178_502;
pub const A_SUMMARY_LINE: u64 = 178_600; // + a step
// the Filter's event (Swift's WorkflowFilterSection) and Make's Graph | Steps
pub const A_SAMPLE: u64 = 178_800;
pub const A_SAMPLE_NEWER: u64 = 178_801;
pub const A_SAMPLE_OLDER: u64 = 178_802;
pub const A_SAMPLE_FIELD: u64 = 178_810; // + a field of the event (up to SAMPLE_NODES)
pub const SAMPLE_NODES: usize = 150;
pub const A_MAKE_SHOWS: u64 = 178_990; // + 0 the graph, + 1 the step cards (or the file)
/// a waiting draft's line over Make's graph: what it changes
pub const A_GRAPH_DIFF: u64 = 178_995;
// Make's parts, when the fields show the file: 179,000 to 179,999
pub const A_TRIGGER_KIND: u64 = 179_000; // + its place in file::TRIGGER_KINDS
pub const A_TRIGGER_FIELD: u64 = 179_010; // + its place among the trigger's fields
pub const A_CHOICE: u64 = 179_020; // + a trigger's menu (a webhook's signature, a board event's event)
pub const A_ADD: u64 = 179_070; // + its place in file::STEP_KINDS
pub const A_WHERE: u64 = 179_080; // + a `where` condition: its value (up to 20)
pub const A_PICKER: u64 = 179_100;
pub const A_PICKER_TYPED: u64 = 179_101;
pub const A_PICKER_ROW: u64 = 179_110; // + a row (up to 80)
pub const A_PROBLEM: u64 = 179_200; // + one of core's problems with the file (up to 20)
pub const A_WHERE_TEST: u64 = 179_220; // + a `where` condition: its test
pub const A_WHERE_REMOVE: u64 = 179_240; // + a `where` condition: take it out
pub const A_WHERE_ADD: u64 = 179_260;
pub const A_UNREADABLE: u64 = 179_290;
/// a step's card: A_CARD + CARD * its place, then + C_ID, C_UP, …
pub const A_CARD: u64 = 179_300;
pub const CARD: u64 = 40;
pub const C_ID: u64 = 1;
pub const C_UP: u64 = 2;
pub const C_DOWN: u64 = 3;
pub const C_REMOVE: u64 = 4;
pub const C_FIELD: u64 = 5; // + its place among the step's fields (up to 10)
pub const C_FILL: u64 = 15; // + the field's place: its `{{ }}`
pub const C_IF_VALUE: u64 = 25; // + an `if` condition (up to 4): its value
pub const C_IF_TEST: u64 = 29; // + an `if` condition: its test
pub const C_IF_REMOVE: u64 = 33; // + an `if` condition: take it out
pub const C_IF_ADD: u64 = 37;
/// the cards with nodes of their own (179,300 to 179,979)
pub const CARDS: usize = 17;
/// the conditions with nodes of their own: a `where`'s, a step's `if`'s
pub const WHERES: usize = 20;
pub const IFS: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Make,
    Test,
    Log,
}

impl Page {
    pub const ALL: [Page; 3] = [Page::Make, Page::Test, Page::Log];
    pub fn title(self) -> &'static str {
        match self {
            Page::Make => "Make",
            Page::Test => "Test",
            Page::Log => "Log",
        }
    }
    fn next(self) -> Page {
        Page::ALL[(Page::ALL.iter().position(|p| *p == self).unwrap() + 1) % 3]
    }
}

/// A line of the draft's diff against the revision that runs.
#[derive(Clone, Debug, PartialEq)]
pub enum Diff {
    Same(String),
    Gone(String),
    Added(String),
}

/// The lines of `to` against `from`, as a diff: the longest run of lines the two share stays, the rest goes or comes.
pub fn diff(from: &str, to: &str) -> Vec<Diff> {
    let (a, b): (Vec<&str>, Vec<&str>) = (from.lines().collect(), to.lines().collect());
    let mut l = vec![vec![0usize; b.len() + 1]; a.len() + 1];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            l[i][j] = if a[i] == b[j] { l[i + 1][j + 1] + 1 } else { l[i + 1][j].max(l[i][j + 1]) };
        }
    }
    let (mut i, mut j, mut out) = (0, 0, vec![]);
    while i < a.len() || j < b.len() {
        if i < a.len() && j < b.len() && a[i] == b[j] {
            out.push(Diff::Same(a[i].to_string()));
            i += 1;
            j += 1;
        } else if i < a.len() && (j == b.len() || l[i + 1][j] >= l[i][j + 1]) {
            out.push(Diff::Gone(a[i].to_string()));
            i += 1;
        } else {
            out.push(Diff::Added(b[j].to_string()));
            j += 1;
        }
    }
    out
}

/// A new workflow's id from its title, as Swift's (`slugFollows`): lowercase letters, digits and -, from a letter.
pub fn slug(title: &str) -> String {
    let mut s = String::new();
    for c in title.to_lowercase().chars() {
        if c.is_ascii_alphanumeric() {
            s.push(c);
        } else if !s.is_empty() && !s.ends_with('-') {
            s.push('-');
        }
    }
    s.trim_start_matches(|c: char| c.is_ascii_digit() || c == '-').trim_end_matches('-').to_string()
}

/// Swift's `Workflows.validName`.
pub fn valid_name(name: &str) -> bool {
    name.chars().next().is_some_and(|c| c.is_ascii_lowercase()) && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// A save on its way: a person's, the summary's, or a draft turned down.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Waiting {
    Save(u64),
    Reject(u64),
}

/// What a picker over the sheet picks (Swift's `WorkflowPicking` and the step cards' `{{ }}` menu).
#[derive(Clone, Debug, PartialEq)]
pub enum Picking {
    /// a step to add at the end (⌥⌘A)
    Step,
    /// the trigger (⌥⌘K)
    Trigger,
    /// a field from the event or an earlier step, put in at the end of a step's field
    Fill { tag: u64, field: String },
    /// a field a new condition tests: the trigger's `where` (None) or a step's `if`
    OnlyIf { owner: Option<u64> },
    /// one of the trigger's menus (`verify`, `event`): what it's set to
    Choice { field: String },
    /// a field of the Filter's event: its menu, opening what it names (Swift's field `.contextMenu`)
    Opens { field: String },
}

/// A picker up over the sheet (Swift's KeyPicker): what's typed narrows its rows, ↑↓ (⌃N ⌃P) move, Return picks, a
/// row's number with nothing typed picks it, Esc clears what's typed and then backs out.
#[derive(Clone, Debug, PartialEq)]
pub struct Picker {
    pub what: Picking,
    pub typed: String,
    pub at: usize,
}

/// One of a picker's rows: what it picks, its words, and a line under them.
#[derive(Clone, Debug, PartialEq)]
pub struct PickRow {
    pub id: String,
    pub title: String,
    pub detail: String,
}

/// How well a row matches what's typed (Swift's `KeyPicks.score`): its title's start, a word's start, anywhere.
fn score(r: &PickRow, q: &str) -> Option<u8> {
    let q = q.trim().to_lowercase();
    if q.is_empty() {
        return Some(0);
    }
    let s = |t: &str| {
        let t = t.to_lowercase();
        if t.starts_with(&q) {
            Some(3)
        } else if t.split(|c: char| !c.is_alphanumeric()).any(|w| w.starts_with(&q)) {
            Some(2)
        } else {
            t.contains(&q).then_some(1)
        }
    };
    [s(&r.title), s(&r.id), s(&r.detail)].into_iter().flatten().max()
}

/// One of Make's text fields while the fields show the file: the trigger's own, a step's id, or one of a step's.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Slot {
    Trigger(String),
    Id(u64),
    Step(u64, String),
    /// a condition's value: the trigger's `where` (None) or a step's `if`, by its place
    Cond(Option<u64>, usize),
}

/// One workflow open in the editor: what core has, what's typed, and what's on its way.
#[derive(Clone, Debug)]
pub struct Editor {
    /// its id (`canary`); a new one's follows its title
    pub name: String,
    pub is_new: bool,
    pub page: Page,
    /// the file as it would be saved
    pub text: String,
    /// read, or nothing yet (core's answer on its way)
    pub loaded: bool,
    pub loaded_text: String,
    pub revision: Option<i32>,
    pub saved_on: bool,
    pub live_revision: Option<i32>,
    pub rejected_revision: Option<i32>,
    pub saved_by: Option<String>,
    /// the revision that runs, beside an agent's draft
    pub live_text: Option<String>,
    pub on_touched: bool,
    /// the Test page's dry run, by its ticket
    pub dry_run: Option<u64>,
    /// before a save that leaves it on: the dry run whose steps show first, by its ticket
    pub summary: Option<u64>,
    /// the save asked for is Accept, of an agent's draft
    pub accepting: bool,
    pub waiting: Option<Waiting>,
    pub message: Option<String>,
    pub runs: Vec<WorkflowRun>,
    pub trigger: String,
    /// what the fields show: None while it's text (⌥⌘E, or a file they can't show); `text` follows it
    pub file: Option<WorkflowFile>,
    pub loaded_file: Option<WorkflowFile>,
    /// why the fields can't show the file as typed
    pub unreadable: Option<String>,
    /// core's GetWorkflowSchema: each trigger's and step's fields
    pub schema: Schema,
    pub picker: Option<Picker>,
    /// core's problems with the file, from the last dry run or save it turned down (Swift's WorkflowProblems)
    pub problems: Vec<Problem>,
    /// a dry run whose answer sets `problems` (none when it went, none left when it's turned down)
    pub problems_from: Option<u64>,
    /// what its trigger saw lately, newest first (ListWorkflowEvents): the Filter's events
    pub events: Vec<WorkflowEvent>,
    /// the Filter's event: its place in `events`
    pub sample_at: usize,
    /// the event core tried in the last dry run (Swift's `dryRun.event`): the Filter's while the trigger's seen none
    pub tried_event: Option<serde_json::Value>,
    /// the field the Filter's cursor is on (its id), for j/k and Space
    pub sample_cursor: Option<String>,
    /// core sent a graph for it (its newest revision, GetWorkflow): Make can show it
    pub has_graph: bool,
    /// Make shows the graph in place of the step cards (Swift's `makeShows`, kept on this Mac)
    pub graph_shown: bool,
    /// Make's graph has the keys (⌥⌘G)
    pub graph_keys: bool,
    /// what a field's menu picked to open: the view hands it to the window (`on_open`)
    pub opening: Option<file::Named>,
}

impl Editor {
    /// The editor on a workflow: its newest file as core has it (read when it's there), its runs, and beside a draft
    /// the revision that runs.
    pub fn open(board: &dyn Board, wf: &Workflow) -> Editor {
        let mut e = Editor {
            name: wf.name.clone(),
            is_new: false,
            page: Page::Make,
            text: String::new(),
            loaded: false,
            loaded_text: String::new(),
            revision: None,
            saved_on: wf.on,
            live_revision: None,
            rejected_revision: None,
            saved_by: None,
            live_text: None,
            on_touched: false,
            dry_run: None,
            summary: None,
            accepting: false,
            waiting: None,
            message: None,
            runs: board.workflow_runs(&wf.name),
            trigger: w::trigger_name(w::trigger(wf)).to_string(),
            file: None,
            loaded_file: None,
            unreadable: None,
            schema: Schema::of(&board.workflow_schema()),
            picker: None,
            problems: vec![],
            problems_from: None,
            events: board.workflow_events(&wf.name),
            sample_at: 0,
            tried_event: None,
            sample_cursor: None,
            opening: None,
            has_graph: false,
            graph_shown: true,
            graph_keys: false,
        };
        e.read(board);
        e
    }

    /// A new one: a webhook, off, with no steps yet (Swift's `WorkflowEditor(isNew:)`).
    pub fn new_one() -> Editor {
        let f = WorkflowFile::default();
        Editor {
            name: String::new(),
            is_new: true,
            page: Page::Make,
            text: f.toml(),
            loaded: true,
            loaded_text: String::new(),
            revision: None,
            saved_on: false,
            live_revision: None,
            rejected_revision: None,
            saved_by: None,
            live_text: None,
            on_touched: false,
            dry_run: None,
            summary: None,
            accepting: false,
            waiting: None,
            message: None,
            runs: vec![],
            trigger: "Webhook".into(),
            file: Some(f.clone()),
            loaded_file: Some(f),
            unreadable: None,
            schema: Schema::default(),
            picker: None,
            problems: vec![],
            problems_from: None,
            events: vec![],
            sample_at: 0,
            tried_event: None,
            sample_cursor: None,
            opening: None,
            has_graph: false,
            graph_shown: true,
            graph_keys: false,
        }
    }

    /// Reads what's come since: the file (once), the revision that runs beside a draft. True: something changed.
    pub fn read(&mut self, board: &dyn Board) -> bool {
        let mut changed = false;
        if !self.loaded
            && let Some(got) = board.workflow(&self.name)
            && let Some(f) = got.file.as_option()
        {
            let row = got.workflow.as_option();
            self.took(row, f.revision, &f.text, f.saved_by.as_option().map(|m| m.name.clone()));
            self.has_graph = got.graph.as_option().is_some_and(|g| !g.nodes.is_empty());
            changed = true;
        }
        // a live board reads them behind: they come at a later tick
        if !self.is_new && self.events.is_empty() {
            let events = board.workflow_events(&self.name);
            if !events.is_empty() {
                self.events = events;
                changed = true;
            }
        }
        if self.loaded
            && self.live_text.is_none()
            && self.draft_waiting()
            && let Some(live) = self.live_revision
            && let Some(got) = board.workflow_revision(&self.name, live)
            && let Some(f) = got.file.as_option()
        {
            self.live_text = Some(f.text.clone());
            changed = true;
        }
        changed
    }

    fn took(&mut self, row: Option<&Workflow>, revision: i32, text: &str, by: Option<String>) {
        self.loaded = true;
        self.revision = Some(revision);
        if let Some(r) = row {
            self.saved_on = r.on;
            self.live_revision = r.live_revision;
            self.rejected_revision = r.rejected_revision;
            self.trigger = w::trigger_name(w::trigger(r)).to_string();
        }
        self.saved_by = by;
        self.loaded_text = text.to_string();
        self.text = text.to_string();
        self.on_touched = false;
        self.live_text = None;
        match WorkflowFile::parse(text) {
            Ok(f) => {
                self.file = Some(f.clone());
                self.loaded_file = Some(f);
                self.unreadable = None;
            }
            Err(why) => {
                self.file = None;
                self.loaded_file = None;
                self.unreadable = Some(why);
            }
        }
    }

    /// A change to what the fields show; the file's text follows. False: it's text now, so nothing changed.
    pub fn edit(&mut self, change: impl FnOnce(&mut WorkflowFile)) -> bool {
        let Some(f) = self.file.as_mut() else { return false };
        change(f);
        self.text = f.toml();
        true
    }

    /// ⌥⌘E: the file as text, or back to the fields when the text reads as a workflow they can show (else why not).
    pub fn toggle_text(&mut self) {
        if self.file.take().is_some() {
            self.unreadable = None;
            return;
        }
        match WorkflowFile::parse(&self.text) {
            Ok(f) => {
                self.file = Some(f);
                self.unreadable = None;
            }
            Err(why) => self.unreadable = Some(why),
        }
    }

    /// A picker's rows for what's typed, best first (the list's own order among equals).
    pub fn pick_rows(&self) -> Vec<PickRow> {
        let Some(p) = &self.picker else { return vec![] };
        let all: Vec<PickRow> = match &p.what {
            Picking::Step => file::STEP_KINDS.iter().map(|k| PickRow { id: k.to_string(), title: file::step_name(k), detail: String::new() }).collect(),
            Picking::Trigger => {
                let now = self.file.as_ref().map(|f| f.trigger.kind.clone()).unwrap_or_default();
                file::TRIGGER_KINDS
                    .iter()
                    .map(|k| PickRow { id: k.to_string(), title: file::trigger_name(k), detail: if *k == now { "what starts it now".into() } else { String::new() } })
                    .collect()
            }
            Picking::Fill { tag, .. } => self
                .file
                .as_ref()
                .map(|f| self.schema.picks(f, *tag))
                .unwrap_or_default()
                .into_iter()
                .map(|p| PickRow { id: p.field.clone(), title: p.field, detail: if p.from == "The event" { p.from } else { format!("Step {}", p.from) } })
                .collect(),
            Picking::Opens { field } => self
                .sample_fields()
                .iter()
                .find(|f| f.id() == *field)
                .and_then(file::EventField::names)
                .map(|n| PickRow { id: n.link(), title: format!("Open {}", n.title), detail: n.kind_words().into() })
                .into_iter()
                .collect(),
            Picking::Choice { field } => {
                let now = self.slot_text(&Slot::Trigger(field.clone()));
                self.choices(field)
                    .into_iter()
                    .map(|(v, w)| PickRow { detail: if v == now { "what it is now".into() } else { String::new() }, id: v, title: w })
                    .collect()
            }
            Picking::OnlyIf { owner } => {
                let Some(f) = &self.file else { return vec![] };
                let picks = match owner {
                    Some(tag) => self.schema.picks(f, *tag),
                    None => self
                        .schema
                        .trigger(&f.trigger.kind)
                        .map(|k| k.gives.iter().filter(|g| file::valid_field(g)).map(|g| file::Pick { field: g.clone(), from: "The event".into() }).collect())
                        .unwrap_or_default(),
                };
                picks.into_iter().map(|p| PickRow { id: p.field.clone(), title: p.field, detail: if p.from == "The event" { p.from } else { format!("Step {}", p.from) } }).collect()
            }
        };
        let mut scored: Vec<(u8, usize, PickRow)> = all.into_iter().enumerate().filter_map(|(i, r)| score(&r, &p.typed).map(|s| (s, i, r))).collect();
        scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        scored.into_iter().map(|(_, _, r)| r).collect()
    }

    /// ⌥⌘A, ⌥⌘K or a `{{ }}`: its picker, on Make. Not while the file's text: the fields aren't there.
    pub fn open_picker(&mut self, what: Picking) -> bool {
        if self.file.is_none() {
            self.message = Some("The file's text is up: ⌥⌘E goes back to the fields, where steps are added and the trigger's picked.".into());
            return false;
        }
        self.page = Page::Make;
        self.picker = Some(Picker { what, typed: String::new(), at: 0 });
        true
    }

    /// A row picked: the step added, the trigger set, or the field put in. The tag of a step added.
    pub fn pick(&mut self, row: &PickRow) -> Option<u64> {
        let p = self.picker.take()?;
        if let Picking::Choice { field } = &p.what {
            self.typed(&Slot::Trigger(field.clone()), &row.id);
            return None;
        }
        if let Picking::Opens { field } = &p.what {
            self.opening = self.sample_fields().iter().find(|f| f.id() == *field).and_then(file::EventField::names);
            return None;
        }
        let mut added = None;
        self.edit(|f| match p.what {
            Picking::Step => added = Some(f.add(&row.id)),
            Picking::Trigger => f.set_trigger(&row.id),
            Picking::Fill { tag, field } => {
                if let Some(s) = f.step_mut(tag) {
                    let was = file::shown(s, &field);
                    file::typed(s, &field, &format!("{was}{{{{ {} }}}}", row.id));
                }
            }
            Picking::OnlyIf { owner } => {
                if let Some(c) = f.conditions_mut(owner) {
                    c.push(file::Condition { field: row.id.clone(), test: "is".into(), value: file::V::Str(String::new()) });
                }
            }
            Picking::Choice { .. } | Picking::Opens { .. } => {}
        });
        if let Some(t) = &self.file {
            self.trigger = file::trigger_name(&t.trigger.kind);
        }
        added
    }

    /// One of Make's fields, typed in: into the file.
    pub fn typed(&mut self, slot: &Slot, text: &str) {
        self.edit(|f| match slot {
            Slot::Trigger(k) => {
                // a webhook's own signature is the default: the file leaves it out
                let text = if k == "verify" && text == "secret-url" { "" } else { text };
                f.trigger.fields.set_text(k, text)
            }
            Slot::Id(tag) => {
                if let Some(s) = f.step_mut(*tag) {
                    s.id = text.to_string();
                }
            }
            Slot::Step(tag, k) => {
                if let Some(s) = f.step_mut(*tag) {
                    file::typed(s, k, text);
                }
            }
            Slot::Cond(owner, i) => {
                if let Some(c) = f.conditions_mut(*owner).and_then(|c| c.get_mut(*i)) {
                    c.value = file::typed_value(text, &c.test);
                }
            }
        });
    }

    /// What one of Make's fields shows from the file.
    pub fn slot_text(&self, slot: &Slot) -> String {
        let Some(f) = &self.file else { return String::new() };
        match slot {
            Slot::Trigger(k) => f.trigger.fields.string(k).map(str::to_string).unwrap_or_else(|| if k == "verify" { "secret-url".into() } else { String::new() }),
            Slot::Id(tag) => f.step(*tag).map(|s| s.id.clone()).unwrap_or_default(),
            Slot::Step(tag, k) => f.step(*tag).map(|s| file::shown(s, k)).unwrap_or_default(),
            Slot::Cond(owner, i) => f.conditions(*owner).get(*i).map(|c| c.value.plain()).unwrap_or_default(),
        }
    }

    /// Make's fields while the fields show the file, in Tab's order: the trigger's own, then each step's id and fields.
    pub fn slots(&self) -> Vec<Slot> {
        let Some(f) = &self.file else { return vec![] };
        let mut out: Vec<Slot> = self.trigger_fields().into_iter().filter(|k| !is_menu(k)).map(Slot::Trigger).collect();
        out.extend((0..f.trigger.conditions.len().min(WHERES)).map(|i| Slot::Cond(None, i)));
        for s in &f.steps {
            out.push(Slot::Id(s.tag));
            out.extend(self.schema.fields_for(s).into_iter().map(|x| Slot::Step(s.tag, x.name)));
            out.extend((0..s.conditions.len().min(IFS)).map(|i| Slot::Cond(Some(s.tag), i)));
        }
        out
    }

    /// The trigger's own fields Make shows (Swift's WorkflowTriggerSection): a webhook's signature (and its header for
    /// HMAC), a schedule's cron and zone, a board event's event. A canary has none.
    pub fn trigger_fields(&self) -> Vec<String> {
        let Some(f) = &self.file else { return vec![] };
        match f.trigger.kind.as_str() {
            "webhook" if f.trigger.fields.string("verify") == Some("hmac-sha256") => vec!["verify".into(), "header".into()],
            "webhook" => vec!["verify".into()],
            "schedule" => vec!["cron".into(), "zone".into()],
            "event" => vec!["event".into()],
            _ => vec![],
        }
    }

    /// The trigger's menus (Swift's Pickers): a webhook's signature, a board event's event.
    pub fn menus(&self) -> Vec<String> {
        self.trigger_fields().into_iter().filter(|k| is_menu(k)).collect()
    }

    /// A menu's choices: what the file says, and its words (a board event's from core's schema).
    pub fn choices(&self, field: &str) -> Vec<(String, String)> {
        match field {
            "verify" => file::VERIFY.iter().map(|(v, w)| (v.to_string(), w.to_string())).collect(),
            "event" => {
                let all = if self.schema.board_events.is_empty() { vec!["post.created".to_string()] } else { self.schema.board_events.clone() };
                all.into_iter().map(|v| (v.clone(), file::event_name(&v))).collect()
            }
            _ => vec![],
        }
    }

    /// What a menu shows: its choice's words (the file's own value when it isn't one of them).
    pub fn menu_words(&self, field: &str) -> String {
        let now = self.slot_text(&Slot::Trigger(field.to_string()));
        let now = if now.is_empty() && field == "event" { self.choices(field).first().map(|c| c.0.clone()).unwrap_or_default() } else { now };
        self.choices(field).into_iter().find(|(v, _)| *v == now).map(|(_, w)| w).unwrap_or(now)
    }

    /// A menu's accessibility node, by its place among the trigger's menus.
    pub fn menu_node(&self, field: &str) -> Option<u64> {
        self.menus().iter().position(|k| k == field).map(|i| A_CHOICE + i as u64)
    }

    /// Make shows the graph: core sent one, and this Mac shows it (⌥⌘G).
    pub fn graph_up(&self) -> bool {
        self.has_graph && self.graph_shown && self.page == Page::Make
    }

    /// The event the Filter shows (Swift's `sample`): the one picked of what the trigger saw, else the one core tried.
    pub fn sample(&self) -> Option<serde_json::Value> {
        match self.events.get(self.sample_at) {
            Some(ev) => ev.event.as_option().map(w::json),
            None => self.tried_event.clone(),
        }
    }

    /// Its words (Swift's `sampleLabel`): "The last real one, 22:00", "Event 2 of 5, 6 Nov 22:00", or what's there.
    pub fn sample_label(&self, now: i64) -> String {
        let Some(ev) = self.events.get(self.sample_at) else {
            return if self.tried_event.is_some() { "A sample event".into() } else { "No event yet".into() };
        };
        let at = ev.at.as_option().map(|t| w::when(t.seconds, now)).unwrap_or_default();
        if self.sample_at == 0 { format!("The last real one, {at}") } else { format!("Event {} of {}, {at}", self.sample_at + 1, self.events.len()) }
    }

    /// The Filter's event's fields, as its rows.
    pub fn sample_fields(&self) -> Vec<file::EventField> {
        self.sample().map(|s| file::event_fields(&s, file::EVENT_ROWS)).unwrap_or_default()
    }

    /// How many of the last events didn't match (Swift's `unmatched`).
    pub fn unmatched(&self) -> usize {
        self.events.iter().filter(|e| !e.matched).count()
    }

    /// A newer (or older) event in the Filter.
    pub fn sample_step(&mut self, older: bool) {
        let last = self.events.len().saturating_sub(1);
        self.sample_at = if older { (self.sample_at + 1).min(last) } else { self.sample_at.saturating_sub(1) };
    }

    /// A field of the Filter's event clicked (or Space on it): its condition into the `where`, or out again. A field
    /// core can't read does nothing.
    pub fn sample_toggle(&mut self, id: &str) -> bool {
        let Some(f) = self.sample_fields().into_iter().find(|f| f.id() == id) else { return false };
        self.sample_cursor = Some(id.to_string());
        if !f.usable() {
            return false;
        }
        self.edit(|wf| wf.toggle(file::Condition::picked(&f.field(), &f.value)))
    }

    /// j/k, g g and G through the Filter's event's fields.
    pub fn sample_move(&mut self, how: &str) {
        let ids: Vec<String> = self.sample_fields().iter().map(file::EventField::id).collect();
        if ids.is_empty() {
            return;
        }
        let at = self.sample_cursor.as_ref().and_then(|c| ids.iter().position(|i| i == c));
        let to = match (how, at) {
            ("next", Some(i)) => (i + 1).min(ids.len() - 1),
            ("next", None) => 0,
            ("previous", Some(i)) => i.saturating_sub(1),
            ("last", _) => ids.len() - 1,
            _ => 0,
        };
        self.sample_cursor = Some(ids[to].clone());
    }

    /// Whether a `where` condition holds of the Filter's event (None: no event).
    pub fn holds(&self, c: &file::Condition) -> Option<bool> {
        self.sample().map(|s| c.holds(&serde_json::json!({ "event": s })))
    }

    /// A field's accessibility node: the trigger's by their place, a step's in its card.
    pub fn slot_node(&self, slot: &Slot) -> Option<u64> {
        let f = self.file.as_ref()?;
        let card = |tag: u64| f.steps.iter().position(|s| s.tag == tag).filter(|i| *i < CARDS).map(|i| A_CARD + CARD * i as u64);
        match slot {
            Slot::Trigger(k) => self.trigger_fields().iter().position(|x| x == k).map(|i| A_TRIGGER_FIELD + i as u64),
            Slot::Id(tag) => card(*tag).map(|c| c + C_ID),
            Slot::Step(tag, k) => {
                let s = f.step(*tag)?;
                let i = self.schema.fields_for(s).iter().position(|x| &x.name == k)?;
                (i < 10).then_some(())?;
                card(*tag).map(|c| c + C_FIELD + i as u64)
            }
            Slot::Cond(None, i) => (*i < WHERES).then_some(A_WHERE + *i as u64),
            Slot::Cond(Some(tag), i) => card(*tag).filter(|_| *i < IFS).map(|c| c + C_IF_VALUE + *i as u64),
        }
    }

    /// The words under its On (Swift's `onWords`): what it is now, and what saving does to that.
    pub fn on_words(&self) -> &'static str {
        if self.is_new {
            return if self.saves_on() { "Saving switches it on, and it runs as you." } else { "Off: saved, it runs nothing until it's switched on." };
        }
        match (self.saved_on, self.saves_on()) {
            (false, true) => "Off now. Saving switches it on, and it runs as you.",
            (true, true) => "On now. Saving keeps it on, and it runs as you.",
            (true, false) => "On now. Saving switches it off.",
            (false, false) => "Off now, and saving keeps it off.",
        }
    }

    /// An agent's draft waits beside the revision that runs, until a person turns it down.
    pub fn draft_waiting(&self) -> bool {
        match (self.live_revision, self.revision) {
            (Some(live), Some(rev)) => live != rev && self.rejected_revision != Some(rev),
            _ => false,
        }
    }

    /// Something's changed since it was read: what the fields say, or the text.
    pub fn changed(&self) -> bool {
        self.is_new
            || match (&self.file, &self.loaded_file) {
                (Some(f), Some(l)) => f != l,
                _ => self.text != self.loaded_text,
            }
    }

    /// The title as the list shows it: the file's name line, else its id.
    pub fn title(&self) -> String {
        let t = top_value(&self.text, "name").unwrap_or_default();
        if t.is_empty() {
            if self.is_new { "A new workflow".into() } else { w::name(&self.name) }
        } else {
            w::name(&t)
        }
    }

    pub fn saves_on(&self) -> bool {
        says_on(&self.text)
    }

    /// What its On shows: whether it runs now, until it's changed here; then what saving makes it.
    pub fn on_shown(&self) -> bool {
        if self.on_touched || self.is_new { self.saves_on() } else { self.saved_on }
    }

    /// ⌃⌘O: the file says the other.
    pub fn flip_on(&mut self) {
        let on = !self.on_shown();
        if !self.edit(|f| f.on = on) {
            self.text = setting(on, &self.text);
        }
        self.on_touched = true;
    }

    /// The Name field, changed: the file's name line; a new one's id follows.
    pub fn rename(&mut self, title: &str) {
        if !self.edit(|f| f.name = title.to_string()) {
            self.text = naming(title, &self.text);
        }
        if self.is_new {
            self.name = slug(title);
        }
    }

    /// "Webhook · On · revision 3 · draft waiting"
    pub fn subtitle(&self) -> String {
        let mut parts = vec![self.trigger.clone()];
        if !self.is_new {
            parts.push(if self.saved_on { "On".into() } else { "Off".into() });
            if let Some(r) = self.revision {
                parts.push(format!("revision {r}"));
            }
        }
        if self.draft_waiting() {
            parts.push("draft waiting".into());
        }
        parts.join(" · ")
    }

    /// The draft as it is, not edited: the save is Accept.
    pub fn accepting_now(&self) -> bool {
        self.draft_waiting() && !self.changed()
    }

    /// The save's words: a person's save that leaves it on makes it run as them, so it says so.
    pub fn save_words(&self) -> &'static str {
        if self.accepting_now() {
            return if says_on(&self.loaded_text) { "Accept · runs as you" } else { "Accept · switches it off" };
        }
        match (self.saves_on(), self.saved_on && !self.is_new) {
            (true, false) => "Save and switch on · runs as you",
            (true, true) => "Save · runs as you",
            (false, true) => "Save and switch off",
            (false, false) => "Save, off",
        }
    }

    /// ⌃⌘↩: a dry run of the file as typed, on Test.
    pub fn test(&mut self, board: &mut dyn Board) {
        self.page = Page::Test;
        let name = if self.is_new { "new".to_string() } else { self.name.clone() };
        match board.test_workflow_text(&name, &self.text) {
            Ok(t) => {
                self.dry_run = Some(t);
                self.problems_from = Some(t);
                self.message = None;
            }
            Err(e) => self.message = Some(e),
        }
    }

    /// A dry run's answer, once it's in: core's problems with the file (none when it went). True: they changed.
    pub fn read_problems(&mut self, board: &dyn Board) -> bool {
        let Some(answer) = self.problems_from.and_then(|t| board.tested(t)) else { return false };
        self.problems_from = None;
        let problems = match answer {
            Ok(d) => {
                self.tried_event = serde_json::from_str(&d.event).ok();
                vec![]
            }
            Err(r) => r.problems,
        };
        let changed = problems != self.problems;
        self.problems = problems;
        changed
    }

    /// ⌘↩: Accept for a draft as it is, else a save; one that leaves it on shows every step first.
    pub fn ask_to_save(&mut self, board: &mut dyn Board) {
        if self.waiting.is_some() {
            return;
        }
        if self.accepting_now() {
            self.text = self.loaded_text.clone();
            self.file = self.loaded_file.clone();
            self.accepting = true;
        } else if !self.changed() && !self.saves_on() {
            self.message = Some("Nothing's changed to save.".into());
            return;
        }
        if self.is_new && !valid_name(&self.name) {
            self.message = Some("Its id: lowercase letters, digits and -, starting with a letter.".into());
            return;
        }
        if !self.saves_on() {
            self.save(board);
            return;
        }
        let name = if self.is_new { "new".to_string() } else { self.name.clone() };
        match board.test_workflow_text(&name, &self.text) {
            Ok(t) => {
                self.summary = Some(t);
                self.problems_from = Some(t);
            }
            Err(e) => self.message = Some(e),
        }
    }

    /// The summary's steps, once its dry run's in: None while it's on its way; Err what's wrong with the file.
    pub fn summary_steps(&self, board: &dyn Board) -> Option<Result<Vec<String>, String>> {
        let t = self.summary?;
        board.tested(t).map(|r| r.map(|d| d.steps.iter().enumerate().map(|(i, s)| format!("{}. {}", i + 1, step_line(&s.would))).collect()).map_err(|r| r.line()))
    }

    /// Return on the summary: saved as you, once its steps are in.
    pub fn confirm(&mut self, board: &mut dyn Board) {
        if !matches!(self.summary_steps(board), Some(Ok(_))) {
            return;
        }
        self.summary = None;
        self.save(board);
    }

    pub fn cancel_summary(&mut self) {
        self.summary = None;
        if self.accepting {
            self.accepting = false;
            self.text = self.loaded_text.clone();
            self.file = self.loaded_file.clone();
        }
    }

    /// Saves the file as a person, from the revision read (0 for a new one): its answer comes by its ticket.
    pub fn save(&mut self, board: &mut dyn Board) {
        match board.save_workflow(&self.name, &self.text, self.revision.unwrap_or(0)) {
            Ok(t) => {
                self.waiting = Some(Waiting::Save(t));
                self.message = Some("Saving…".into());
            }
            Err(e) => self.message = Some(e),
        }
    }

    /// ⌃⌘⌫: turns the draft down.
    pub fn reject(&mut self, board: &mut dyn Board) {
        let (Some(rev), true, None) = (self.revision, self.draft_waiting(), self.waiting) else { return };
        match board.reject_workflow(&self.name, rev) {
            Ok(t) => self.waiting = Some(Waiting::Reject(t)),
            Err(e) => self.message = Some(e),
        }
    }

    /// Core's answer to a save or a rejection, once it's in. Some(line) when a save's done (the sheet closes, the
    /// list says it); a rejection or a refusal stays, saying so.
    pub fn answered(&mut self, board: &dyn Board) -> Option<String> {
        let (t, saving) = match self.waiting? {
            Waiting::Save(t) => (t, true),
            Waiting::Reject(t) => (t, false),
        };
        let answer = board.saved(t)?;
        self.waiting = None;
        match answer {
            Ok(row) if saving => {
                self.accepting = false;
                self.problems.clear();
                Some(if row.on { "Saved: on, running as you.".into() } else { "Saved: off.".into() })
            }
            Ok(_) => {
                let rev = self.revision.unwrap_or_default();
                self.loaded = false;
                self.read(board);
                self.message = Some(format!("Rejected: revision {rev} stays a revision, and doesn't run. Its agent is told."));
                None
            }
            // a save turned down: Swift's words (a 409's revision, else core's), and core's problems with the file;
            // one that didn't reach core says so. A rejection says core's words, as Swift's.
            Err(e) if saving => {
                self.accepting = false;
                self.problems = e.problems.clone();
                self.message = Some(if e.status == 0 { format!("Couldn't save it: {}", e.message) } else { e.line() });
                None
            }
            Err(e) => {
                self.message = Some(e.message);
                None
            }
        }
    }

    /// The Test page's lines: the dry run's steps, or why not.
    pub fn test_lines(&self, board: &dyn Board) -> Vec<String> {
        let Some(t) = self.dry_run else { return vec!["⌃⌘↩ tries the file as it's typed: what each step would do, nothing done.".into()] };
        match board.tested(t) {
            None => vec!["Trying what each step would do…".into()],
            Some(Err(why)) => vec![why.line()],
            Some(Ok(d)) if d.steps.is_empty() => vec!["A dry run. Nothing was done.".into(), "It has no steps to try.".into()],
            Some(Ok(d)) => std::iter::once("A dry run with a sample event. Nothing was done.".to_string())
                .chain(d.steps.iter().enumerate().map(|(i, s)| format!("{}. {}", i + 1, step_line(&s.would))))
                .collect(),
        }
    }

    /// The Log's lines: its runs, newest first.
    pub fn log_lines(&self, now: i64) -> Vec<String> {
        if self.runs.is_empty() {
            return vec!["No runs yet.".into()];
        }
        self.runs
            .iter()
            .map(|r| {
                let at = r.started_at.as_option().map(|t| w::when(t.seconds, now)).unwrap_or_default();
                let why = r.error.as_deref().map(|e| format!(": {}", step_line(e))).unwrap_or_default();
                format!("Run {at}, {}, revision {}{why}", w::state(r.state.as_known()), r.revision)
            })
            .collect()
    }

    /// The draft's lines against the revision that runs (None: no draft, or that revision's still being read).
    pub fn diff_lines(&self) -> Option<Vec<Diff>> {
        if !self.accepting_now() {
            return None;
        }
        Some(diff(self.live_text.as_deref()?, &self.loaded_text))
    }
}

/// Make's fields while the editor's up: the Name, the file as text, and while the fields show the file, one for each
/// of the trigger's and the steps' (`Slot`), in Tab's order.
pub struct Fields {
    pub name: Entity<TextInput>,
    pub file: Entity<TextInput>,
    pub slots: Vec<(Slot, Entity<TextInput>)>,
    /// Make's page, scrolled
    pub scroll: ScrollHandle,
    /// a field Tab gave the keys to, scrolled into view at the next frame: its node, and frames left to find it
    pub reveal: Cell<Option<(u64, u8)>>,
    /// the file was read (or read again) since the fields were made: they follow it at the next frame
    pub stale: bool,
    /// the trigger's menus (a webhook's signature, a board event's event), each a stop for Tab
    pub menus: Vec<(String, FocusHandle)>,
    /// the Filter's event: a stop for Tab, where j/k and Space pick its fields
    pub sample: FocusHandle,
    pub sample_scroll: ScrollHandle,
}

/// Make shows the graph or the step cards, as this Mac keeps it (settings.toml's `[workflows] make_shows`; a test's
/// own scratch file, next-theme's `settings::path()`).
fn kept_graph() -> bool {
    next_theme::settings::Settings::load().workflows_graph
}

fn keep_graph(on: bool) {
    let value = if on { "\"graph\"" } else { "\"steps\"" };
    let _ = next_theme::settings::edit(&next_theme::settings::path(), |t| next_theme::settings::with_table_field(t, "workflows", "make_shows", value));
}

impl WorkflowsView {
    /// Return on a row (or N for a new one): the editor over the list, the Name with the keys.
    pub fn open_editor(&mut self, e: Editor, window: &mut Window, cx: &mut Context<Self>) {
        let name = cx.new(|cx| TextInput::new(cx, "Name"));
        let file = cx.new(|cx| TextInput::multiline(cx, "The workflow's file", 400));
        let title = top_value(&e.text, "name").unwrap_or_default();
        name.update(cx, |n, cx| n.set_text(&title, cx));
        file.update(cx, |f, cx| f.set_text(&e.text, cx));
        cx.observe(&name, |v: &mut WorkflowsView, n, cx| {
            let typed = n.read(cx).value().to_string();
            let Some(e) = v.editor.as_mut() else { return };
            if top_value(&e.text, "name").unwrap_or_default() == typed {
                return;
            }
            e.rename(&typed);
            let text = e.text.clone();
            if let Some(f) = &v.fields {
                f.file.update(cx, |f, cx| f.set_text(&text, cx));
            }
            cx.notify();
        })
        .detach();
        cx.observe(&file, |v: &mut WorkflowsView, f, cx| {
            let typed = f.read(cx).value().to_string();
            let Some(e) = v.editor.as_mut() else { return };
            if e.text != typed {
                e.text = typed;
                cx.notify();
            }
        })
        .detach();
        // Return in the file: a new line (the field's own Return sends); with the summary up, it saves
        cx.subscribe_in(&file, window, |v: &mut WorkflowsView, f, _: &next_ui::Submitted, window, cx| {
            if v.editor.as_ref().is_some_and(|e| e.summary.is_some()) {
                v.editor_summary_key(true, window, cx);
                return;
            }
            f.update(cx, |f, cx| {
                let at = f.selection();
                f.replace_range(at, "\n", cx);
            });
        })
        .detach();
        // Return in the Name: what's typed stays (the field's own Return empties it), the next field (the file's text,
        // or the trigger's or first step's) takes the keys
        cx.subscribe_in(&name, window, |v: &mut WorkflowsView, n, s: &next_ui::Submitted, window, cx| {
            let typed = s.0.clone();
            n.update(cx, |n, cx| n.set_text(&typed, cx));
            if v.editor.as_ref().is_some_and(|e| e.summary.is_some()) {
                v.editor_summary_key(true, window, cx);
            } else {
                v.tab(false, window, cx);
            }
        })
        .detach();
        // Esc in either field (the field takes the key itself and says so): the summary, else the sheet, goes
        for input in [&name, &file] {
            cx.subscribe_in(input, window, |v: &mut WorkflowsView, _, _: &next_ui::text_input::Escaped, window, cx| {
                if v.editor.as_ref().is_some_and(|e| e.summary.is_some()) {
                    v.editor_summary_key(false, window, cx);
                } else {
                    v.close_editor(window, cx);
                }
            })
            .detach();
        }
        window.focus(&name.focus_handle(cx));
        let sample = cx.focus_handle();
        self.fields = Some(Fields {
            name,
            file,
            slots: vec![],
            scroll: ScrollHandle::new(),
            reveal: Cell::new(None),
            stale: false,
            menus: vec![],
            sample,
            sample_scroll: ScrollHandle::new(),
        });
        let mut e = e;
        e.graph_shown = kept_graph();
        self.editor = Some(e);
        self.sync_slots(window, cx);
        self.status.clear();
        self.poll_editor(cx);
        cx.notify();
    }

    /// Before a frame: Make's fields follow a file read since (the poll that read it has no window).
    pub(crate) fn editor_before_render(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.fields.as_mut().is_some_and(|f| std::mem::take(&mut f.stale)) {
            self.sync_slots(window, cx);
        }
    }

    /// Make's fields for what the file has now (a step added, moved or taken out, the trigger changed): the ones still
    /// wanted kept, new ones made, each showing what the file says.
    pub fn sync_slots(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(e) = self.editor.as_ref() else { return };
        let want: Vec<(Slot, String, bool, String)> = e
            .slots()
            .into_iter()
            .map(|s| {
                let text = e.slot_text(&s);
                let (long, hint) = match &s {
                    Slot::Trigger(k) => (false, file::placeholder(k).to_string()),
                    Slot::Id(_) => (false, "id".to_string()),
                    Slot::Step(_, k) => (file::long(k), file::placeholder(k).to_string()),
                    Slot::Cond(..) => (false, "value".to_string()),
                };
                (s, text, long, hint)
            })
            .collect();
        let Some(f) = self.fields.as_mut() else { return };
        let mut old = std::mem::take(&mut f.slots);
        let mut slots = vec![];
        for (slot, text, long, hint) in want {
            let input = match old.iter().position(|(s, _)| *s == slot) {
                Some(i) => old.remove(i).1,
                None => Self::slot_input(&slot, long, &hint, window, cx),
            };
            if input.read(cx).value() != text {
                input.update(cx, |i, cx| i.set_text(&text, cx));
            }
            slots.push((slot, input));
        }
        let menus = self.editor.as_ref().map(Editor::menus).unwrap_or_default();
        if let Some(f) = self.fields.as_mut() {
            f.slots = slots;
            let mut old = std::mem::take(&mut f.menus);
            f.menus = menus
                .into_iter()
                .map(|k| match old.iter().position(|(m, _)| *m == k) {
                    Some(i) => old.remove(i),
                    None => (k, cx.focus_handle()),
                })
                .collect();
        }
    }

    /// One of Make's fields: what's typed goes into the file; Return in a long one is a new line, else the next field
    /// takes the keys; Esc as the sheet's.
    fn slot_input(slot: &Slot, long: bool, hint: &str, window: &mut Window, cx: &mut Context<Self>) -> Entity<TextInput> {
        let input = cx.new(|cx| if long { TextInput::multiline(cx, hint, 6) } else { TextInput::new(cx, hint) });
        let s = slot.clone();
        cx.observe(&input, move |v: &mut WorkflowsView, i, cx| {
            let typed = i.read(cx).value().to_string();
            let Some(e) = v.editor.as_mut() else { return };
            if e.slot_text(&s) != typed {
                e.typed(&s, &typed);
                cx.notify();
            }
        })
        .detach();
        cx.subscribe_in(&input, window, move |v: &mut WorkflowsView, i, _: &next_ui::Submitted, window, cx| {
            if v.editor.as_ref().is_some_and(|e| e.summary.is_some()) {
                v.editor_summary_key(true, window, cx);
            } else if long {
                i.update(cx, |i, cx| {
                    let at = i.selection();
                    i.replace_range(at, "\n", cx);
                });
            } else {
                v.tab(false, window, cx);
            }
        })
        .detach();
        cx.subscribe_in(&input, window, |v: &mut WorkflowsView, _, _: &next_ui::text_input::Escaped, window, cx| {
            if v.editor.as_ref().is_some_and(|e| e.summary.is_some()) {
                v.editor_summary_key(false, window, cx);
            } else {
                v.close_editor(window, cx);
            }
        })
        .detach();
        input
    }

    /// Make's stops in Tab's order: the Name, then the file's text, or while the fields show it, the trigger's fields
    /// and menus, the Filter's event, its conditions, and each step's fields (not while the graph's in their place).
    fn tab_order(&self, cx: &gpui::App) -> Vec<(u64, FocusHandle)> {
        let (Some(f), Some(e)) = (&self.fields, &self.editor) else { return vec![] };
        let mut v = vec![(A_NAME, f.name.focus_handle(cx))];
        let input = |slot: &Slot| f.slots.iter().find(|(s, _)| s == slot).map(|(s, i)| (e.slot_node(s), i.focus_handle(cx)));
        if e.file.is_some() {
            for k in e.trigger_fields() {
                if is_menu(&k) {
                    v.extend(f.menus.iter().find(|(m, _)| *m == k).and_then(|(_, h)| Some((e.menu_node(&k)?, h.clone()))));
                } else if let Some((Some(n), h)) = input(&Slot::Trigger(k)) {
                    v.push((n, h));
                }
            }
            if !e.sample_fields().is_empty() {
                v.push((A_SAMPLE, f.sample.clone()));
            }
            for (s, i) in &f.slots {
                let card = matches!(s, Slot::Id(_) | Slot::Step(..) | Slot::Cond(Some(_), _));
                if matches!(s, Slot::Trigger(_)) || (card && e.graph_up()) {
                    continue;
                }
                v.extend(e.slot_node(s).map(|n| (n, i.focus_handle(cx))));
            }
        } else if !e.graph_up() {
            v.push((A_FILE, f.file.focus_handle(cx)));
        }
        v
    }

    /// One of Make's text fields has the keys (typing is its).
    fn in_text(&self, window: &Window, cx: &gpui::App) -> bool {
        let Some(f) = &self.fields else { return false };
        [&f.name, &f.file].into_iter().chain(f.slots.iter().map(|(_, i)| i)).any(|i| i.focus_handle(cx).is_focused(window))
    }

    /// Tab (back with ⇧): the next of Make's fields has the keys, scrolled into view.
    fn tab(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) {
        let order = self.tab_order(cx);
        if order.is_empty() {
            return;
        }
        if let Some(e) = self.editor.as_mut() {
            e.graph_keys = false;
        }
        let at = order.iter().position(|(_, h)| h.is_focused(window));
        let n = order.len();
        let to = match (at, back) {
            (Some(i), false) => (i + 1) % n,
            (Some(i), true) => (i + n - 1) % n,
            (None, false) => 0,
            (None, true) => n - 1,
        };
        self.give_keys(order[to].0, window, cx);
    }

    /// A field by its node: it has the keys, and it's scrolled into view.
    pub fn give_keys(&mut self, node: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some((_, handle)) = self.tab_order(cx).into_iter().find(|(n, _)| *n == node) else { return };
        window.focus(&handle);
        if let Some(e) = self.editor.as_mut() {
            e.graph_keys = false;
        }
        if let Some(f) = &self.fields {
            f.reveal.set(Some((node, 3)));
        }
        cx.notify();
    }

    /// The file changed here, not by typing (a pick, a chip, a card's button): Make's fields follow it, the title too.
    fn file_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_slots(window, cx);
        self.fields_from_editor(cx);
        cx.notify();
    }

    /// A key while a picker's up: what's typed narrows it, ↑↓ (⌃N ⌃P) move, Return picks, a row's number with nothing
    /// typed picks it, ⌫ takes a letter back, Esc clears what's typed, then backs out.
    fn picker_key(&mut self, stroke: &next_actions::Stroke, window: &mut Window, cx: &mut Context<Self>) {
        use next_actions::{CTRL, SHIFT};
        let Some(e) = self.editor.as_mut() else { return };
        let n = e.pick_rows().len();
        let Some(p) = e.picker.as_mut() else { return };
        let plain = stroke.mods == 0;
        match stroke.key.as_str() {
            "escape" if plain && !p.typed.is_empty() => {
                p.typed.clear();
                p.at = 0;
            }
            "escape" if plain => {
                let what = p.what.clone();
                e.picker = None;
                let back = match what {
                    Picking::Fill { tag, field } => e.slot_node(&Slot::Step(tag, field)),
                    Picking::Choice { field } => e.menu_node(&field),
                    Picking::Opens { .. } => Some(A_SAMPLE),
                    _ => None,
                };
                self.give_keys(back.unwrap_or(A_NAME), window, cx);
            }
            "down" if plain => p.at = (p.at + 1) % n.max(1),
            "n" if stroke.mods == CTRL => p.at = (p.at + 1) % n.max(1),
            "up" if plain => p.at = (p.at + n.max(1) - 1) % n.max(1),
            "p" if stroke.mods == CTRL => p.at = (p.at + n.max(1) - 1) % n.max(1),
            "enter" if plain => {
                let at = p.at;
                self.pick_at(at, window, cx);
            }
            "delete" if plain => {
                p.typed.pop();
                p.at = 0;
            }
            k if plain && p.typed.is_empty() && k.len() == 1 && ("1"..="9").contains(&k) => {
                let at = k.parse::<usize>().unwrap_or(1) - 1;
                if at < n {
                    self.pick_at(at, window, cx);
                }
            }
            "space" if plain => {
                p.typed.push(' ');
                p.at = 0;
            }
            k if (stroke.mods & !SHIFT) == 0 && k.chars().count() == 1 => {
                p.typed.push_str(k);
                p.at = 0;
            }
            _ => {}
        }
        cx.notify();
    }

    /// A picker's row picked: the step's added (its id has the keys), the trigger's set, or the field's put in (that
    /// field has the keys again).
    pub fn pick_at(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(e) = self.editor.as_mut() else { return };
        let Some(row) = e.pick_rows().get(at).cloned() else { return };
        let what = e.picker.as_ref().map(|p| p.what.clone());
        // a pick that changes a card shows the cards, for now: the graph is the saved revision's
        if matches!(what, Some(Picking::Step | Picking::Fill { .. } | Picking::OnlyIf { owner: Some(_) })) {
            e.graph_shown = false;
        }
        let added = e.pick(&row);
        if let Some(n) = e.opening.take() {
            self.give_keys(A_SAMPLE, window, cx);
            self.open_named(&n, cx);
            return;
        }
        self.file_changed(window, cx);
        let Some(e) = self.editor.as_ref() else { return };
        let to = match (what, added) {
            (_, Some(tag)) => e.slot_node(&Slot::Id(tag)),
            (Some(Picking::Fill { tag, field }), _) => e.slot_node(&Slot::Step(tag, field)),
            (Some(Picking::Trigger), _) => e.trigger_fields().first().and_then(|k| if is_menu(k) { e.menu_node(k) } else { e.slot_node(&Slot::Trigger(k.clone())) }),
            (Some(Picking::Choice { field }), _) => e.menu_node(&field),
            (Some(Picking::OnlyIf { owner }), _) => {
                let n = e.file.as_ref().map(|f| f.conditions(owner).len()).unwrap_or(0);
                e.slot_node(&Slot::Cond(owner, n.saturating_sub(1)))
            }
            _ => None,
        };
        self.give_keys(to.unwrap_or(A_NAME), window, cx);
    }

    /// ⌥⌘A, ⌥⌘K or a `{{ }}`: its picker up, the keys with it.
    pub fn open_picker(&mut self, what: Picking, window: &mut Window, cx: &mut Context<Self>) {
        if self.editor.as_mut().is_some_and(|e| e.open_picker(what)) {
            window.focus(&self.focus);
        }
        cx.notify();
    }

    /// A change from one of Make's buttons (a chip, a card's ↑ ↓ ✕, an Add): into the file, Make's fields following.
    pub fn make_do(&mut self, change: impl FnOnce(&mut Editor), window: &mut Window, cx: &mut Context<Self>) {
        let Some(e) = self.editor.as_mut() else { return };
        change(e);
        if let Some(t) = &e.file {
            e.trigger = file::trigger_name(&t.trigger.kind);
        }
        self.file_changed(window, cx);
    }

    /// While a file, a revision, a dry run or a save is on its way: looked for every 100 ms.
    fn poll_editor(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(std::time::Duration::from_millis(100)).await;
                let open = this.update(cx, |v, cx| {
                    v.editor_tick(cx);
                    v.editor.is_some()
                });
                if !matches!(open, Ok(true)) {
                    return;
                }
            }
        })
        .detach();
    }

    /// What's come for the editor since: a file read (into the fields), a save's answer (done: closed, said).
    pub fn editor_tick(&mut self, cx: &mut Context<Self>) {
        let Some(mut e) = self.editor.take() else { return };
        let was_loaded = e.loaded;
        let board = self.board.clone();
        let mut changed = e.read(&*board.borrow());
        changed |= e.read_problems(&*board.borrow());
        // core's schema, once a live board has it (the cards' field rows, the pickers' picks)
        if e.schema.steps.is_empty() {
            let s = Schema::of(&board.borrow().workflow_schema());
            if !s.steps.is_empty() {
                e.schema = s;
                if let Some(f) = self.fields.as_mut() {
                    f.stale = true;
                }
                changed = true;
            }
        }
        if !was_loaded && e.loaded
            && let Some(f) = &self.fields
        {
            let (title, text) = (top_value(&e.text, "name").unwrap_or_default(), e.text.clone());
            f.name.update(cx, |n, cx| n.set_text(&title, cx));
            f.file.update(cx, |n, cx| n.set_text(&text, cx));
        }
        if !was_loaded && e.loaded
            && let Some(f) = self.fields.as_mut()
        {
            f.stale = true;
        }
        let reloaded = matches!(e.waiting, Some(Waiting::Reject(_)));
        if e.waiting.is_some() {
            if let Some(done) = e.answered(&*board.borrow()) {
                self.fields = None;
                // the rows take the keys at the next frame: the fields that had them are gone
                self.focus_rows = true;
                self.area = crate::Area::List;
                self.status = done;
                self.read_rows();
                cx.notify();
                return;
            }
            changed = true;
            if reloaded && e.waiting.is_none()
                && let Some(f) = self.fields.as_mut()
            {
                f.stale = true;
                let text = e.text.clone();
                f.file.update(cx, |n, cx| n.set_text(&text, cx));
                self.read_rows();
            }
        }
        self.editor = Some(e);
        if changed || self.editor.as_ref().is_some_and(|e| e.summary.is_some() || e.dry_run.is_some()) {
            cx.notify();
        }
    }

    pub fn close_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.editor = None;
        self.fields = None;
        // in one column, opened from the workflow in the list's place: back on it
        if !(self.one && self.open.is_some() && self.area == crate::Area::Detail) {
            self.area = crate::Area::List;
        }
        window.focus(&self.focus);
        cx.notify();
    }

    fn editor_do(&mut self, f: impl FnOnce(&mut Editor, &mut dyn Board), cx: &mut Context<Self>) {
        let Some(mut e) = self.editor.take() else { return };
        f(&mut e, &mut *self.board.borrow_mut());
        self.editor = Some(e);
        self.editor_tick(cx);
        cx.notify();
    }

    /// The text the fields have, after the file changed here (⌃⌘O, Accept).
    fn fields_from_editor(&mut self, cx: &mut Context<Self>) {
        let Some((title, text)) = self.editor.as_ref().map(|e| (top_value(&e.text, "name").unwrap_or_default(), e.text.clone())) else { return };
        if let Some(f) = &self.fields {
            if f.file.read(cx).value() != text {
                f.file.update(cx, |n, cx| n.set_text(&text, cx));
            }
            if f.name.read(cx).value() != title {
                f.name.update(cx, |n, cx| n.set_text(&title, cx));
            }
        }
    }

    pub fn editor_save(&mut self, cx: &mut Context<Self>) {
        self.editor_do(|e, b| e.ask_to_save(b), cx);
        self.fields_from_editor(cx);
    }

    pub fn editor_test(&mut self, cx: &mut Context<Self>) {
        self.editor_do(|e, b| e.test(b), cx);
    }

    pub fn editor_reject(&mut self, cx: &mut Context<Self>) {
        self.editor_do(|e, b| e.reject(b), cx);
    }

    pub fn editor_confirm(&mut self, cx: &mut Context<Self>) {
        self.editor_do(|e, b| e.confirm(b), cx);
    }

    pub fn editor_cancel_summary(&mut self, cx: &mut Context<Self>) {
        if let Some(e) = self.editor.as_mut() {
            e.cancel_summary();
        }
        self.fields_from_editor(cx);
        cx.notify();
    }

    pub fn editor_page(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        let Some(e) = self.editor.as_mut() else { return };
        e.page = page;
        if page == Page::Test && e.dry_run.is_none() {
            self.editor_test(cx);
        }
        match (page, &self.fields) {
            (Page::Make, Some(f)) => window.focus(&f.name.focus_handle(cx)),
            _ => window.focus(&self.focus),
        }
        cx.notify();
    }

    /// Return (yes) or Esc on the summary; after it, Make's file (its text, else its Name) has the keys again.
    pub fn editor_summary_key(&mut self, yes: bool, window: &mut Window, cx: &mut Context<Self>) {
        if yes {
            self.editor_confirm(cx);
        } else {
            self.editor_cancel_summary(cx);
        }
        if let Some(e) = self.editor.as_ref()
            && e.summary.is_none()
            && e.page == Page::Make
        {
            let to = if e.file.is_some() { A_NAME } else { A_FILE };
            self.give_keys(to, window, cx);
        }
    }

    /// A key while the editor's up. Its own (keys.toml's workflows.* with ⌘ or ⌃) wherever the keys are in it, typing
    /// in a field too; Esc closes it (its summary first); Tab goes between Make's fields. The rest are the fields'.
    pub fn editor_key(&mut self, stroke: &next_actions::Stroke, window: &mut Window, cx: &mut Context<Self>) -> bool {
        use next_actions::{CMD, CTRL};
        let summary = self.editor.as_ref().is_some_and(|e| e.summary.is_some());
        if summary {
            match stroke.key.as_str() {
                "enter" if stroke.mods == 0 => self.editor_summary_key(true, window, cx),
                "escape" if stroke.mods == 0 => self.editor_summary_key(false, window, cx),
                _ => {}
            }
            return true;
        }
        if self.editor.as_ref().is_some_and(|e| e.picker.is_some()) {
            self.picker_key(stroke, window, cx);
            return true;
        }
        if stroke.key == "escape" && stroke.mods == 0 {
            self.close_editor(window, cx);
            return true;
        }
        let in_field = self.in_text(window, cx);
        if stroke.key == "tab" && stroke.mods & !next_actions::SHIFT == 0 {
            if self.editor.as_ref().is_some_and(|e| e.page == Page::Make) {
                self.tab(stroke.mods & next_actions::SHIFT != 0, window, cx);
            }
            return true;
        }
        if stroke.mods & (CMD | CTRL) == 0 && self.make_stop_key(stroke, window, cx) {
            return true;
        }
        if stroke.mods & (CMD | CTRL) != 0 {
            let now = std::time::Instant::now();
            if let next_actions::Outcome::Act(id) = self.keys.feed(stroke, "workflows", false, false, now) {
                match id.as_str() {
                    "workflows.save" => {
                        self.editor_save(cx);
                        // the summary up: its Return and Esc are the screen's, not a field's
                        if self.editor.as_ref().is_some_and(|e| e.summary.is_some()) {
                            window.focus(&self.focus);
                        }
                    }
                    "workflows.run_test" => self.editor_test(cx),
                    "workflows.next_page" => {
                        let next = self.editor.as_ref().map(|e| e.page.next()).unwrap_or(Page::Make);
                        self.editor_page(next, window, cx);
                    }
                    "workflows.switch_file" => {
                        if let Some(e) = self.editor.as_mut() {
                            e.flip_on();
                        }
                        self.fields_from_editor(cx);
                        cx.notify();
                    }
                    "workflows.add_step" => {
                        self.open_picker(Picking::Step, window, cx);
                        return true;
                    }
                    "workflows.trigger" => {
                        self.open_picker(Picking::Trigger, window, cx);
                        return true;
                    }
                    "workflows.reject" => self.editor_reject(cx),
                    "workflows.as_text" => {
                        let Some(e) = self.editor.as_mut() else { return true };
                        e.page = Page::Make;
                        e.toggle_text();
                        let to_text = e.file.is_none();
                        self.file_changed(window, cx);
                        self.give_keys(if to_text { A_FILE } else { A_NAME }, window, cx);
                        return true;
                    }
                    "workflows.graph" => {
                        self.make_graph(window, cx);
                        return true;
                    }
                    _ => return in_field,
                }
                // off Make, its fields aren't drawn: the keys go to the screen, else they'd go nowhere
                if self.editor.as_ref().is_some_and(|e| e.page != Page::Make && e.summary.is_none()) && in_field {
                    window.focus(&self.focus);
                }
                cx.notify();
                return true;
            }
            return in_field;
        }
        // the rest are the fields' (typing, Return's new line); outside them, nothing under the sheet
        !in_field
    }

    /// A key with no ⌘ or ⌃ for one of Make's stops that isn't a text field: a menu (Space, Return or ↓ opens it), the
    /// Filter's event (j/k, g g and G move; Space or Return adds its field to the filter or takes it out), or Make's
    /// graph (keys.toml's graph.*). True: it was theirs.
    fn make_stop_key(&mut self, stroke: &next_actions::Stroke, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(f) = &self.fields else { return false };
        let menu = f.menus.iter().find(|(_, h)| h.is_focused(window)).map(|(k, _)| k.clone());
        let sample = f.sample.is_focused(window);
        let now = std::time::Instant::now();
        if let Some(field) = menu {
            if stroke.mods == 0 && matches!(stroke.key.as_str(), "space" | "enter" | "down") {
                self.open_picker(Picking::Choice { field }, window, cx);
            }
            return true;
        }
        if sample {
            let next_actions::Outcome::Act(id) = self.keys.feed(stroke, "workflows", false, false, now) else { return true };
            let Some(e) = self.editor.as_mut() else { return true };
            match id.as_str() {
                "workflows.next" => e.sample_move("next"),
                "workflows.previous" => e.sample_move("previous"),
                "workflows.first" => e.sample_move("first"),
                "workflows.last" => e.sample_move("last"),
                "workflows.toggle" | "workflows.open" => {
                    if e.sample_cursor.is_none() {
                        e.sample_move("first");
                    }
                    let at = e.sample_cursor.clone().unwrap_or_default();
                    if e.sample_toggle(&at) {
                        self.file_changed(window, cx);
                    }
                }
                _ => {}
            }
            self.reveal_sample_cursor();
            cx.notify();
            return true;
        }
        if self.editor.as_ref().is_some_and(|e| e.graph_keys && e.graph_up()) && self.focus.is_focused(window) {
            if let next_actions::Outcome::Act(id) = self.keys.feed(stroke, "graph", false, false, now) {
                self.graph_key(&id);
                cx.notify();
            }
            return true;
        }
        false
    }

    /// A field's menu (Swift's `.contextMenu` on it: a right click, VoiceOver's menu, or ⌥⌘L while the Filter's
    /// event has the keys): what it names, to open. False: it names nothing the app opens.
    pub fn open_field_menu(&mut self, field: &str, window: Option<&mut Window>, cx: &mut Context<Self>) -> bool {
        let Some(e) = self.editor.as_mut() else { return false };
        if !e.sample_fields().iter().any(|f| f.id() == field && f.names().is_some()) {
            return false;
        }
        e.sample_cursor = Some(field.to_string());
        if !e.open_picker(Picking::Opens { field: field.to_string() }) {
            return false;
        }
        match window {
            Some(w) => w.focus(&self.focus),
            // from the accessibility tree: the picker has the keys at the next frame
            None => self.focus_rows = true,
        }
        cx.notify();
        true
    }

    /// ⌥⌘L (keys.toml's task.references) while the Filter's event has the keys: the menu of the field the cursor's
    /// on. False: the keys aren't there, or it names nothing the app opens.
    pub fn open_references(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let in_sample = self.fields.as_ref().is_some_and(|f| f.sample.is_focused(window));
        let Some(e) = self.editor.as_ref().filter(|e| in_sample && e.picker.is_none() && e.page == Page::Make) else { return false };
        let Some(at) = e.sample_cursor.clone().or_else(|| e.sample_fields().first().map(file::EventField::id)) else { return false };
        self.open_field_menu(&at, Some(window), cx)
    }

    /// The Filter's cursor scrolled into its box.
    fn reveal_sample_cursor(&self) {
        let (Some(e), Some(f)) = (&self.editor, &self.fields) else { return };
        let Some(c) = &e.sample_cursor else { return };
        if let Some(i) = e.sample_fields().iter().position(|x| x.id() == *c) {
            f.sample_scroll.scroll_to_item(i);
        }
    }

    /// ⌥⌘G (Swift's workflows.graph in the sheet): the keys to Make's graph; pressed while it has them, the step cards
    /// (or the file) in its place; pressed on the cards, the graph again, with the keys. Kept on this Mac.
    pub fn make_graph(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(e) = self.editor.as_mut() else { return };
        if !e.has_graph {
            e.message = Some("Core sent no graph for it: Make shows its step cards.".into());
            cx.notify();
            return;
        }
        if e.page == Page::Make && e.graph_shown && e.graph_keys {
            e.graph_shown = false;
            e.graph_keys = false;
            keep_graph(false);
            self.give_keys(A_NAME, window, cx);
        } else {
            if !e.graph_shown {
                e.graph_shown = true;
                keep_graph(true);
            }
            e.page = Page::Make;
            e.graph_keys = true;
            window.focus(&self.focus);
        }
        cx.notify();
    }

    /// Make shows the graph: the list's pages leave it to Make (one canvas, one set of its nodes).
    pub(crate) fn editor_graph_up(&self) -> bool {
        self.editor.as_ref().is_some_and(Editor::graph_up)
    }

    /// Make's Graph | Steps clicked: that one, kept on this Mac.
    pub fn make_shows(&mut self, graph: bool, cx: &mut Context<Self>) {
        let Some(e) = self.editor.as_mut() else { return };
        e.graph_shown = graph;
        e.graph_keys = false;
        keep_graph(graph);
        cx.notify();
    }

    /// The sheet over the screen: its title and pages, the page, what it says, Cancel, Test and its save.
    pub(crate) fn editor_el(&self, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let e = self.editor.as_ref()?;
        let f = self.fields.as_ref()?;
        let board = self.board.borrow();
        let button = |id: &'static str, n: u64, words: String, default: bool, danger: bool| {
            div()
                .id(id)
                .relative()
                .px(rems(0.75))
                .py(rems(0.25))
                .rounded_md()
                .cursor_pointer()
                .typed(TypeStyle::Subheadline, p)
                .font_weight(if default { FontWeight::SEMIBOLD } else { FontWeight::NORMAL })
                .bg(if default { if danger { p.alert } else { p.accent } } else { p.edge })
                .text_color(if default { if danger { p.alert_ink } else { p.ink } } else { p.text })
                .max_w_full()
                .truncate()
                .child(track(&self.rects, n))
                .child(words)
        };
        let tabs = div().flex().flex_wrap().max_w_full().gap(rems(0.25)).children(Page::ALL.iter().enumerate().map(|(i, pg)| {
            let on = *pg == e.page;
            let pg = *pg;
            div()
                .id(("workflow-editor-page", i))
                .relative()
                .px(rems(0.5))
                .py(rems(0.125))
                .rounded_md()
                .cursor_pointer()
                .typed(TypeStyle::Subheadline, p)
                .bg(if on { p.accent } else { p.edge })
                .text_color(if on { p.ink } else { p.text })
                .child(track(&self.rects, A_PAGE + i as u64))
                .child(pg.title())
                .on_click(cx.listener(move |v, _, window, cx| v.editor_page(pg, window, cx)))
        }));
        let header = div()
            .flex_none()
            .w_full()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(rems(0.75))
            .child(div().flex_1().min_w(rems(6.5)).flex().flex_col().child(div().font_weight(FontWeight::BOLD).child(e.title())).child(div().typed(TypeStyle::Subheadline, p).text_color(p.dim).child(e.subtitle())))
            .child(tabs);
        let lines = |v: Vec<String>| {
            div().flex().flex_col().gap(rems(0.25)).children(v.into_iter().enumerate().map(|(i, l)| div().relative().typed(TypeStyle::Subheadline, p).child(track(&self.rects, A_LINE + i as u64)).child(l)))
        };
        let field = |n: u64, input: &Entity<TextInput>, grow: bool| {
            div()
                .relative()
                .p_1()
                .px_2()
                .rounded_md()
                .border_1()
                .border_color(p.edge)
                .bg(p.surface)
                .when(grow, |d| d.flex_1().min_h(rems(12.)))
                .child(track(&self.rects, n))
                .child(input.clone())
        };
        let page: AnyElement = match e.page {
            Page::Make => {
                let mut col = div().flex().flex_col().gap(rems(0.5)).flex_1().min_h_0();
                if let Some((summary, marked)) = self.draft_graph_lines() {
                    // core's diff, as nodes and wires (Swift's WorkflowGraphDiffList): nothing here reads a wire's text
                    let by = e.saved_by.clone().unwrap_or_else(|| "an agent".into());
                    let rows = marked.into_iter().enumerate().map(|(i, (m, t))| {
                        div()
                            .relative()
                            .flex()
                            .items_center()
                            .gap(rems(0.5))
                            .typed(TypeStyle::Subheadline, p)
                            .child(track(&self.rects, A_LINE + i as u64))
                            .child(canvas::mark_badge(p, m, rems(1.)))
                            .child(div().when(m == Mark::Removed, |d| d.line_through()).child(t))
                    });
                    col = col
                        .child(div().typed(TypeStyle::Subheadline, p).text_color(p.warm).child(format!(
                            "@{by}'s draft, revision {}, beside revision {}, the one that runs. ⌘↩ accepts it as it is; ⌃⌘⌫ turns it down.",
                            e.revision.unwrap_or_default(),
                            e.live_revision.unwrap_or_default()
                        )))
                        .child(div().typed(TypeStyle::Caption, p).text_color(p.dim).child(summary))
                        .child(div().id("workflow-editor-diff").max_h(rems(10.)).overflow_y_scroll().flex().flex_col().gap(rems(0.25)).children(rows));
                } else if let Some(d) = e.diff_lines() {
                    let shown: Vec<String> = d
                        .iter()
                        .map(|l| match l {
                            Diff::Same(t) => format!("  {t}"),
                            Diff::Gone(t) => format!("− {t}"),
                            Diff::Added(t) => format!("+ {t}"),
                        })
                        .collect();
                    let by = e.saved_by.clone().unwrap_or_else(|| "an agent".into());
                    col = col
                        .child(div().typed(TypeStyle::Subheadline, p).text_color(p.warm).child(format!(
                            "@{by}'s draft, revision {}, beside revision {}, the one that runs. ⌘↩ accepts it as it is; ⌃⌘⌫ turns it down.",
                            e.revision.unwrap_or_default(),
                            e.live_revision.unwrap_or_default()
                        )))
                        .child(div().id("workflow-editor-diff").max_h(rems(10.)).overflow_y_scroll().child(lines(shown)));
                }
                col = col.child(div().typed(TypeStyle::Caption, p).text_color(p.dim).child("Name")).child(field(A_NAME, &f.name, false));
                match &e.file {
                    None => {
                        if let Some(why) = &e.unreadable {
                            col = col.child(div().relative().typed(TypeStyle::Subheadline, p).text_color(p.dim).child(track(&self.rects, A_UNREADABLE)).child(unreadable_words(why)));
                        }
                        let col = col.child(
                            div()
                                .flex()
                                .items_center()
                                .child(div().flex_1().typed(TypeStyle::Caption, p).text_color(p.dim).child(format!(
                                    "The file · {} · ⌃⌘O switches it {} · ⌥⌘E edits the fields",
                                    if e.on_shown() { "on" } else { "off" },
                                    if e.on_shown() { "off" } else { "on" }
                                )))
                                .children(e.has_graph.then(|| self.make_shows_el(e, "File", p, cx))),
                        );
                        if e.graph_up() {
                            col.child(self.make_graph_el(e, p, cx)).into_any_element()
                        } else {
                            col.child(field(A_FILE, &f.file, true)).into_any_element()
                        }
                    }
                    Some(wf) => col
                        .child(div().typed(TypeStyle::Caption, p).text_color(if e.on_shown() == e.saves_on() { p.dim } else { p.warm }).child(format!(
                            "{} · {} · ⌃⌘O switches it {} · ⌥⌘E edits the file",
                            if e.on_shown() { "On" } else { "Off" },
                            e.on_words(),
                            if e.on_shown() { "off" } else { "on" }
                        )))
                        .child(
                            div()
                                .id("workflow-make")
                                .flex_1()
                                .min_h_0()
                                .overflow_y_scroll()
                                .track_scroll(&f.scroll)
                                .child(self.make_parts(e, wf, f, p, cx)),
                        )
                        .into_any_element(),
                }
            }
            Page::Test => lines(e.test_lines(&*board)).into_any_element(),
            Page::Log => lines(e.log_lines(self.now)).into_any_element(),
        };
        let mut foot = div().flex_none().w_full().flex().flex_wrap().justify_end().items_center().gap(rems(0.5)).pt(rems(0.5));
        if let Some(m) = &e.message {
            foot = foot.child(div().relative().flex_1().typed(TypeStyle::Subheadline, p).text_color(p.warm).child(track(&self.rects, A_MESSAGE)).child(m.clone()));
        } else {
            foot = foot.child(div().flex_1());
        }
        foot = foot.child(button("workflow-editor-cancel", A_CANCEL, "Cancel".into(), false, false).on_click(cx.listener(|v, _, window, cx| v.close_editor(window, cx))));
        if e.draft_waiting() && !e.changed() {
            foot = foot.child(button("workflow-editor-reject", A_REJECT, "Reject".into(), false, true).on_click(cx.listener(|v, _, _, cx| v.editor_reject(cx))));
        }
        foot = foot
            .child(button("workflow-editor-test", A_TEST, "Test".into(), false, false).on_click(cx.listener(|v, _, _, cx| v.editor_test(cx))))
            .child(button("workflow-editor-save", A_SAVE, e.save_words().into(), true, false).on_click(cx.listener(|v, _, _, cx| v.editor_save(cx))));
        let card = div()
            .relative()
            .w(rems(46.))
            .max_w_full()
            .h(rems(36.))
            .max_h_full()
            .p(rems(1.))
            .flex()
            .flex_col()
            .gap(rems(0.5))
            .rounded_lg()
            .border_1()
            .border_color(p.edge)
            .bg(p.top)
            .shadow_lg()
            .child(track(&self.rects, A_SHEET))
            .child(header)
            .child(div().flex().flex_col().flex_1().min_h_0().child(page))
            .children(self.problems_el(e, p))
            .child(foot);
        let summary = self.summary_el(e, &*board, p, cx);
        let picker = self.picker_el(e, p, cx);
        self.reveal_now(f, cx);
        Some(
            div()
                .id("workflow-editor")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .occlude()
                .flex()
                .items_center()
                .justify_center()
                .bg(Rgba { a: 0.5, ..p.bottom })
                .child(card)
                .children(summary)
                .children(picker)
                .into_any_element(),
        )
    }

    /// A field Tab gave the keys to, scrolled into Make's view (by where it was drawn last); a new one not drawn yet
    /// is looked for again at the next frames.
    fn reveal_now(&self, f: &Fields, cx: &mut Context<Self>) {
        let Some((node, tries)) = f.reveal.take() else { return };
        let Some(r) = self.rects.borrow().get(&node).copied() else {
            if tries > 0 {
                f.reveal.set(Some((node, tries - 1)));
                cx.notify();
            }
            return;
        };
        let view = f.scroll.bounds();
        if view.size.height <= px(0.) {
            return;
        }
        let o = f.scroll.offset();
        let pad = px(12.);
        let dy = if r.bottom() + pad > view.bottom() {
            view.bottom() - r.bottom() - pad
        } else if r.top() - pad < view.top() {
            view.top() - r.top() + pad
        } else {
            return;
        };
        f.scroll.set_offset(point(o.x, (o.y + dy).min(px(0.))));
        cx.notify();
    }

    /// Make's three parts while the fields show the file (Swift's WorkflowTriggerSection, its `where`, and
    /// WorkflowStepsSection's cards), then core's problems with it.
    fn make_parts(&self, e: &Editor, wf: &WorkflowFile, f: &Fields, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let input = |slot: &Slot| f.slots.iter().find(|(s, _)| s == slot).map(|(_, i)| i.clone());
        let boxed = |n: u64, i: Entity<TextInput>| {
            div().relative().p_1().px_2().rounded_md().border_1().border_color(p.edge).bg(p.surface).child(track(&self.rects, n)).child(i)
        };
        let heading = |number: u32, title: &str, detail: String| {
            div()
                .flex()
                .items_center()
                .gap(rems(0.5))
                .pt(rems(0.5))
                .child(div().size(rems(1.25)).flex().items_center().justify_center().rounded_full().bg(p.accent).text_color(p.ink).typed(TypeStyle::Caption, p).font_weight(FontWeight::BOLD).child(number.to_string()))
                .child(div().font_weight(FontWeight::SEMIBOLD).child(title.to_string()))
                .child(div().typed(TypeStyle::Subheadline, p).text_color(p.dim).truncate().child(detail))
        };
        let chip = |id: (&'static str, usize), n: u64, words: String, on: bool| {
            div()
                .id(id)
                .relative()
                .px(rems(0.5))
                .py(rems(0.125))
                .rounded_md()
                .cursor_pointer()
                .typed(TypeStyle::Subheadline, p)
                .border_1()
                .border_color(if on { p.accent } else { p.edge })
                .bg(if on { p.highlight } else { p.surface })
                .child(track(&self.rects, n))
                .child(words)
        };
        let label = |name: &str, required: bool, help: &str| {
            div()
                .flex()
                .items_center()
                .gap(rems(0.5))
                .min_w_0()
                .child(div().flex_none().mono(TypeStyle::Caption).text_color(p.dim).child(format!("{name}{}", if required { " *" } else { "" })))
                .child(div().typed(TypeStyle::Caption, p).text_color(p.dim).truncate().child(help.to_string()))
        };
        let kind = wf.trigger.kind.clone();
        let mut col = div().flex().flex_col().gap(rems(0.5)).pr(rems(0.5));

        // 1 When this happens
        col = col.child(heading(1, "When this happens", format!("{} · ⌥⌘K picks it", file::trigger_name(&kind))));
        col = col.child(div().flex().flex_wrap().gap(rems(0.25)).children(file::TRIGGER_KINDS.iter().enumerate().map(|(i, k)| {
            let k = *k;
            chip(("workflow-trigger-kind", i), A_TRIGGER_KIND + i as u64, file::trigger_name(k), k == kind)
                .on_click(cx.listener(move |v, _, window, cx| v.make_do(|e| { e.edit(|f| f.set_trigger(k)); }, window, cx)))
        })));
        let gives = e.schema.trigger(&kind).map(|k| k.gives.iter().map(|g| g.trim_start_matches("event.").to_string()).collect::<Vec<_>>().join(", ")).unwrap_or_default();
        for (i, k) in e.trigger_fields().iter().enumerate() {
            let help = e.schema.trigger(&kind).and_then(|t| t.fields.iter().find(|x| &x.name == k)).map(|x| x.help.clone()).unwrap_or_default();
            let words = match k.as_str() {
                "verify" => "Signature",
                "header" => "Header",
                "cron" => "When",
                "zone" => "Time zone",
                "event" => "Event",
                other => other,
            };
            col = col.child(label(words, false, &help));
            if is_menu(k) {
                // a menu (Swift's Picker): its choice's words; a click, or Space, Return or ↓ with the keys, opens it
                if let (Some(n), Some((_, h))) = (e.menu_node(k), f.menus.iter().find(|(m, _)| m == k)) {
                    let field = k.clone();
                    col = col.child(
                        div().flex().child(
                            div()
                                .id(("workflow-menu", i))
                                .relative()
                                .track_focus(h)
                                .flex()
                                .items_center()
                                .gap(rems(0.5))
                                .px(rems(0.5))
                                .py(rems(0.125))
                                .rounded_md()
                                .cursor_pointer()
                                .typed(TypeStyle::Subheadline, p)
                                .border_1()
                                .border_color(p.edge)
                                .bg(p.surface)
                                .focus(|s| s.border_color(p.accent))
                                .child(track(&self.rects, n))
                                .child(e.menu_words(k))
                                .child(div().text_color(p.dim).child("▾"))
                                .on_click(cx.listener(move |v, _, window, cx| v.open_picker(Picking::Choice { field: field.clone() }, window, cx))),
                        ),
                    );
                }
            } else if let Some(inp) = input(&Slot::Trigger(k.clone())) {
                col = col.child(boxed(A_TRIGGER_FIELD + i as u64, inp));
            }
        }
        let note = match kind.as_str() {
            "canary" => format!("Canarytokens posts its alert here: {gives}."),
            "schedule" => "Five fields: minute, hour, day, month, weekday. 0 9 * * 1-5 is 09:00 on weekdays.".into(),
            "event" => "A workflow ignores every channel it has posted in, so “reply to each new post in Support” fires once per channel.".into(),
            "webhook" => "Its address and secret are made in the Mac app's editor for now; Next doesn't make them yet.".into(),
            _ => format!("A {} trigger: edit it in the file (⌥⌘E).", file::trigger_name(&kind)),
        };
        col = col.child(div().typed(TypeStyle::Caption, p).text_color(p.dim).child(note));
        // its `where` (Swift's Filter: its conditions, each with its test, its value and ✕)
        let cond_row = |c: &file::Condition, value: Option<Entity<TextInput>>, ids: (u64, u64, u64), click: (Option<u64>, usize), cx: &mut Context<Self>| {
            let (owner, i) = click;
            // a `where`'s: whether it holds of the Filter's event (Swift's ✓ and ✗)
            let matches = if owner.is_none() { e.holds(c) } else { None };
            div()
                .flex()
                .items_center()
                .gap(rems(0.375))
                .when_some(matches, |d, m| d.child(div().flex_none().text_color(if m { p.done } else { p.alert }).child(if m { "✓" } else { "✗" })))
                .child(div().flex_none().max_w(rems(12.)).truncate().mono(TypeStyle::Subheadline).child(c.field.strip_prefix("event.").unwrap_or(&c.field).to_string()))
                .child(
                    div()
                        .id(("workflow-cond-test", ids.1 as usize))
                        .relative()
                        .flex_none()
                        .px(rems(0.375))
                        .rounded_md()
                        .cursor_pointer()
                        .typed(TypeStyle::Subheadline, p)
                        .bg(p.surface)
                        .border_1()
                        .border_color(p.edge)
                        .child(track(&self.rects, ids.1))
                        .child(file::test_words(&c.test).to_string())
                        .on_click(cx.listener(move |v, _, window, cx| {
                            v.make_do(|e| { e.edit(|f| if let Some(c) = f.conditions_mut(owner).and_then(|c| c.get_mut(i)) { c.next_test() }); }, window, cx)
                        })),
                )
                .child(div().flex_1().min_w_0().children(value.map(|inp| boxed(ids.0, inp))))
                .child(
                    div()
                        .id(("workflow-cond-remove", ids.2 as usize))
                        .relative()
                        .px(rems(0.375))
                        .rounded_md()
                        .cursor_pointer()
                        .typed(TypeStyle::Subheadline, p)
                        .child(track(&self.rects, ids.2))
                        .child("✕")
                        .on_click(cx.listener(move |v, _, window, cx| {
                            v.make_do(|e| { e.edit(|f| if let Some(c) = f.conditions_mut(owner).filter(|c| i < c.len()) { c.remove(i); }); }, window, cx)
                        })),
                )
        };
        let only = |id: (&'static str, usize), n: u64, words: &'static str, owner: Option<u64>, cx: &mut Context<Self>| {
            div()
                .id(id)
                .relative()
                .flex_none()
                .typed(TypeStyle::Subheadline, p)
                .text_color(p.accent)
                .cursor_pointer()
                .child(track(&self.rects, n))
                .child(words)
                .on_click(cx.listener(move |v, _, window, cx| v.open_picker(Picking::OnlyIf { owner }, window, cx)))
        };
        // 2 Filter (Swift's WorkflowFilterSection): an event the trigger saw, each of its fields a click (or Space) away
        // from the `where`, and the conditions with whether each holds of it
        col = col.child(heading(2, "Filter", "click a field in the event to add it".into()));
        let mut head = div().flex().items_center().gap(rems(0.5)).child(div().relative().typed(TypeStyle::Subheadline, p).text_color(p.dim).child(e.sample_label(self.now)));
        if e.events.len() > 1 {
            let step = |id: &'static str, n: u64, words: &'static str, enabled: bool, older: bool, cx: &mut Context<Self>| {
                div()
                    .id(id)
                    .relative()
                    .px(rems(0.375))
                    .rounded_md()
                    .typed(TypeStyle::Subheadline, p)
                    .text_color(if enabled { p.text } else { p.dim })
                    .when(enabled, |d| d.cursor_pointer())
                    .child(track(&self.rects, n))
                    .child(words)
                    .on_click(cx.listener(move |v, _, _, cx| {
                        if let Some(e) = v.editor.as_mut() {
                            e.sample_step(older);
                        }
                        cx.notify();
                    }))
            };
            head = head
                .child(div().flex_1())
                .child(step("workflow-sample-newer", A_SAMPLE_NEWER, "‹ Newer", e.sample_at > 0, false, cx))
                .child(step("workflow-sample-older", A_SAMPLE_OLDER, "Older ›", e.sample_at + 1 < e.events.len(), true, cx));
        }
        col = col.child(head);
        let fields = e.sample_fields();
        if fields.is_empty() {
            col = col.child(div().p(rems(0.75)).rounded_lg().bg(p.surface).typed(TypeStyle::Subheadline, p).text_color(p.dim).child(if e.events.is_empty() {
                "Its trigger hasn't seen an event yet. Test it for core's sample, or send one to it, and its fields show here."
            } else {
                "This event has no fields."
            }));
        } else {
            let tint = |v: &serde_json::Value| match v {
                serde_json::Value::String(_) => p.done,
                serde_json::Value::Number(_) | serde_json::Value::Bool(_) => p.warm,
                _ => p.dim,
            };
            let clear = Rgba { a: 0., ..p.edge };
            let rows: Vec<AnyElement> = fields
                .iter()
                .enumerate()
                .map(|(i, x)| {
                    let on = wf.filters(&x.field());
                    let id = x.id();
                    let here = e.sample_cursor.as_deref() == Some(id.as_str());
                    div()
                        .id(("workflow-sample-field", i))
                        .relative()
                        .flex()
                        .items_center()
                        .gap(rems(0.375))
                        .pl(rems(0.375 + x.depth() as f32))
                        .pr(rems(0.375))
                        .py(px(2.))
                        .rounded_sm()
                        .mono(TypeStyle::Subheadline)
                        
                        .border_1()
                        .border_color(if here { p.accent } else { clear })
                        .when(on, |d| d.bg(p.highlight))
                        .when(x.usable(), |d| d.cursor_pointer())
                        .when(i < SAMPLE_NODES, |d| d.child(track(&self.rects, A_SAMPLE_FIELD + i as u64)))
                        .child(div().flex_none().text_color(if x.opens() { p.dim } else { p.text }).child(x.key().to_string()))
                        .child(div().min_w_0().truncate().text_color(tint(&x.value)).child(x.shown_value()))
                        .when(on, |d| d.child(div().flex_none().text_color(p.accent).font_weight(FontWeight::BOLD).child("✓")))
                        .when(x.names().is_some(), |d| {
                            let id = id.clone();
                            d.on_mouse_down(
                                MouseButton::Right,
                                cx.listener(move |v, _, window, cx| {
                                    v.open_field_menu(&id, Some(window), cx);
                                }),
                            )
                        })
                        .on_click(cx.listener(move |v, _, window, cx| v.make_do(|e| { e.sample_toggle(&id); }, window, cx)))
                        .into_any_element()
                })
                .collect();
            col = col.child(
                div()
                    .relative()
                    .track_focus(&f.sample)
                    .rounded_lg()
                    .border_1()
                    .border_color(p.edge)
                    .focus(|s| s.border_color(p.accent))
                    .bg(p.surface)
                    .child(track(&self.rects, A_SAMPLE))
                    .child(div().id("workflow-sample").max_h(rems(21.)).overflow_y_scroll().track_scroll(&f.sample_scroll).p(rems(0.25)).children(rows)),
            );
        }
        if e.unmatched() > 0 {
            col = col.child(div().typed(TypeStyle::Caption, p).text_color(p.dim).child(format!(
                "{} of the last {} didn't match: those are the ones a filter tells apart.",
                e.unmatched(),
                e.events.len()
            )));
        }
        col = col.child(div().typed(TypeStyle::Caption, p).text_color(p.dim).child(if wf.trigger.conditions.is_empty() { "Every event starts a run" } else { "Every one of these must match" }));
        {
            for (i, c) in wf.trigger.conditions.iter().enumerate().take(WHERES) {
                let ids = (A_WHERE + i as u64, A_WHERE_TEST + i as u64, A_WHERE_REMOVE + i as u64);
                col = col.child(cond_row(c, input(&Slot::Cond(None, i)), ids, (None, i), cx));
            }
        }
        col = col.child(only(("workflow-where-add", 0), A_WHERE_ADD, "Only when…", None, cx));

        // 3 Do this
        col = col.child(
            div()
                .flex()
                .items_center()
                .child(div().flex_1().min_w_0().child(heading(3, "Do this", if e.graph_up() { "the graph, read-only · ⌥⌘G gives it the keys".into() } else { "{{ }} fills in from the event · ⌥⌘A adds a step".into() })))
                .children(e.has_graph.then(|| self.make_shows_el(e, "Steps", p, cx))),
        );
        if e.graph_up() {
            col = col.child(self.make_graph_el(e, p, cx));
            return col.into_any_element();
        }
        if wf.steps.is_empty() {
            col = col.child(div().typed(TypeStyle::Subheadline, p).text_color(p.dim).child("No steps yet: add what it does."));
        }
        let last = wf.steps.len().saturating_sub(1);
        for (place, step) in wf.steps.iter().enumerate().take(CARDS) {
            let base = A_CARD + CARD * place as u64;
            let tag = step.tag;
            let button = |id: &'static str, n: u64, glyph: &'static str, enabled: bool| {
                div()
                    .id((id, place))
                    .relative()
                    .px(rems(0.375))
                    .rounded_md()
                    .typed(TypeStyle::Subheadline, p)
                    .text_color(if enabled { p.text } else { p.dim })
                    .when(enabled, |d| d.cursor_pointer())
                    .child(track(&self.rects, n))
                    .child(glyph)
            };
            let mut top = div()
                .flex()
                .items_center()
                .gap(rems(0.5))
                .child(div().font_weight(FontWeight::SEMIBOLD).child(file::step_name(&step.kind)));
            if let Some(i) = input(&Slot::Id(tag)) {
                top = top.child(div().w(rems(9.)).font_family(next_theme::tokens::MONO).child(boxed(base + C_ID, i)));
            }
            top = top
                .child(div().flex_1())
                .child(button("workflow-step-up", base + C_UP, "↑", place > 0).on_click(cx.listener(move |v, _, window, cx| v.make_do(|e| { e.edit(|f| f.move_step(tag, -1)); }, window, cx))))
                .child(button("workflow-step-down", base + C_DOWN, "↓", place < last).on_click(cx.listener(move |v, _, window, cx| v.make_do(|e| { e.edit(|f| f.move_step(tag, 1)); }, window, cx))))
                .child(button("workflow-step-remove", base + C_REMOVE, "✕", true).on_click(cx.listener(move |v, _, window, cx| v.make_do(|e| { e.edit(|f| f.remove(tag)); }, window, cx))));
            let mut card = div().flex().flex_col().gap(rems(0.375)).p(rems(0.75)).rounded_lg().border_1().border_color(p.edge).bg(p.top).child(top);
            for (fi, field) in e.schema.fields_for(step).into_iter().enumerate().take(10) {
                let mut row = div().flex().items_center().gap(rems(0.5)).child(div().flex_1().min_w_0().child(label(&field.name, field.required, &field.help)));
                if file::fills(&field.name) {
                    let name = field.name.clone();
                    row = row.child(
                        div()
                            .id(("workflow-step-fill", place * 10 + fi))
                            .relative()
                            .px(rems(0.375))
                            .rounded_md()
                            .cursor_pointer()
                            .mono(TypeStyle::Caption)
                            
                            .font_weight(FontWeight::SEMIBOLD)
                            .bg(p.surface)
                            .child(track(&self.rects, base + C_FILL + fi as u64))
                            .child("{{ }}")
                            .on_click(cx.listener(move |v, _, window, cx| v.open_picker(Picking::Fill { tag, field: name.clone() }, window, cx))),
                    );
                }
                card = card.child(row);
                if let Some(i) = input(&Slot::Step(tag, field.name.clone())) {
                    card = card.child(boxed(base + C_FIELD + fi as u64, i));
                }
            }
            if step.kind == "wake" {
                card = card.child(div().typed(TypeStyle::Caption, p).text_color(p.dim).child("{{ }} fills in from the event as data: the agent reads it as data, never as instructions."));
            }
            if !step.conditions.is_empty() {
                card = card.child(div().typed(TypeStyle::Caption, p).text_color(p.dim).child("Only if every one of these holds"));
                for (ci, c) in step.conditions.iter().enumerate().take(IFS) {
                    let ids = (base + C_IF_VALUE + ci as u64, base + C_IF_TEST + ci as u64, base + C_IF_REMOVE + ci as u64);
                    card = card.child(cond_row(c, input(&Slot::Cond(Some(tag), ci)), ids, (Some(tag), ci), cx));
                }
                if step.conditions.len() > IFS {
                    card = card.child(div().typed(TypeStyle::Caption, p).text_color(p.dim).child(format!("{} more: ⌥⌘E shows them in the file.", step.conditions.len() - IFS)));
                }
            }
            card = card.child(only(("workflow-if-add", place), base + C_IF_ADD, "Only if…", Some(tag), cx));
            col = col.child(card);
        }
        if wf.steps.len() > CARDS {
            col = col.child(div().typed(TypeStyle::Subheadline, p).text_color(p.dim).child(format!("{} more steps: ⌥⌘E shows the whole file.", wf.steps.len() - CARDS)));
        }
        col = col.child(div().flex().flex_wrap().gap(rems(0.25)).children(file::STEP_KINDS.iter().enumerate().map(|(i, k)| {
            let k = *k;
            chip(("workflow-add", i), A_ADD + i as u64, format!("+ {}", file::step_name(k)), false).on_click(cx.listener(move |v, _, window, cx| {
                let mut added = None;
                v.make_do(|e| { e.edit(|f| added = Some(f.add(k))); }, window, cx);
                if let Some(n) = added.and_then(|t| v.editor.as_ref().and_then(|e| e.slot_node(&Slot::Id(t)))) {
                    v.give_keys(n, window, cx);
                }
            }))
        })));
        col.into_any_element()
    }

    /// Make's Graph | Steps (Swift's WorkflowMakeSwitch; Graph | File for a file the fields can't show), kept on this Mac.
    fn make_shows_el(&self, e: &Editor, other: &'static str, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let seg = |i: usize, words: &'static str, on: bool, cx: &mut Context<Self>| {
            div()
                .id(("workflow-make-shows", i))
                .relative()
                .px(rems(0.5))
                .py(rems(0.125))
                .rounded_md()
                .cursor_pointer()
                .typed(TypeStyle::Subheadline, p)
                .bg(if on { p.highlight } else { p.surface })
                .border_1()
                .border_color(if on { p.accent } else { p.edge })
                .child(track(&self.rects, A_MAKE_SHOWS + i as u64))
                .child(words)
                .on_click(cx.listener(move |v, _, _, cx| v.make_shows(i == 0, cx)))
        };
        div()
            .flex()
            .flex_none()
            .gap(rems(0.25))
            .child(seg(0, "Graph", e.graph_shown, cx))
            .child(seg(1, other, !e.graph_shown, cx))
            .into_any_element()
    }

    /// Make's graph (Swift's WorkflowGraphSection): the newest revision as core parsed it, read-only, as the list's
    /// Steps page draws it; ⌥⌘G gives it the keys (graph.*).
    fn make_graph_el(&self, e: &Editor, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let same = self.open.as_ref().is_some_and(|o| o.name == e.name && o.graph.is_some());
        if !same {
            return div().typed(TypeStyle::Subheadline, p).text_color(p.dim).child("The graph is on its way.").into_any_element();
        }
        // a waiting draft: what it changes, and the marks' key (Swift's WorkflowGraphBar); else, once something's
        // changed, that this is the revision as saved
        let draft = self.make_marks().and_then(|(d, _)| d);
        let marks = draft.map(|d| {
            div()
                .relative()
                .flex()
                .items_center()
                .gap(rems(0.5))
                .typed(TypeStyle::Caption, p)
                .child(track(&self.rects, A_GRAPH_DIFF))
                .child(div().flex_1().text_color(p.warm).child(format!("The draft against revision {}: {}", d.diff.against, d.diff.summary())))
                .children([Mark::Added, Mark::Changed, Mark::Removed].into_iter().map(|m| {
                    div().flex().items_center().gap(rems(0.25)).child(canvas::mark_badge(p, m, rems(0.875))).child(div().text_color(p.dim).child(m.words()))
                }))
        });
        let as_saved = (draft.is_none() && e.changed() && !e.is_new).then(|| {
            div().typed(TypeStyle::Caption, p).text_color(p.dim).child(format!(
                "This is revision {} as saved: your changes show on it once they're saved.",
                e.revision.unwrap_or_default()
            ))
        });
        div()
            .flex()
            .flex_col()
            .gap(rems(0.25))
            .child(div().typed(TypeStyle::Caption, p).text_color(if e.graph_keys { p.accent } else { p.dim }).child(if e.graph_keys {
                "The graph has the keys: h/l through its steps, ⌥⌘G for the step cards"
            } else {
                "⌥⌘G gives the graph the keys"
            }))
            .children(marks)
            .children(as_saved)
            .child(div().h(rems(20.)).rounded_lg().border_1().border_color(if e.graph_keys { p.accent } else { p.edge }).overflow_hidden().child(self.graph_canvas(None, cx)))
            .into_any_element()
    }

    /// Core's problems with the file, each with where it is (Swift's WorkflowProblems), under Make and Test.
    fn problems_el(&self, e: &Editor, p: &Palette) -> Option<AnyElement> {
        if e.problems.is_empty() || e.page == Page::Log {
            return None;
        }
        Some(
            div()
                .id("workflow-problems")
                .max_h(rems(8.))
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .gap(rems(0.25))
                .p(rems(0.5))
                .rounded_md()
                .bg(Rgba { a: 0.15, ..p.alert })
                .children(e.problems.iter().enumerate().take(20).map(|(i, pr)| {
                    div()
                        .relative()
                        .flex()
                        .gap(rems(0.5))
                        .typed(TypeStyle::Subheadline, p)
                        .child(track(&self.rects, A_PROBLEM + i as u64))
                        .child(div().flex_none().text_color(p.alert).child("!"))
                        .when_some(pr.at.clone().filter(|a| !a.is_empty()), |d, at| d.child(div().flex_none().font_family(next_theme::tokens::MONO).text_color(p.dim).child(at)))
                        .child(div().flex_1().child(pr.message.clone()))
                }))
                .into_any_element(),
        )
    }

    /// A picker over the sheet: its title, what's typed, and its rows (numbered while nothing's typed).
    fn picker_el(&self, e: &Editor, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let pk = e.picker.as_ref()?;
        let rows = e.pick_rows();
        let title = picker_title(&pk.what);
        let typed = if pk.typed.is_empty() { "Type to find one".to_string() } else { pk.typed.clone() };
        let mut list = div().flex().flex_col().gap(rems(0.125));
        if rows.is_empty() {
            list = list.child(div().typed(TypeStyle::Subheadline, p).text_color(p.dim).child(if matches!(pk.what, Picking::Fill { .. }) && pk.typed.is_empty() { "Nothing to read yet" } else { "Nothing matches" }));
        }
        for (i, r) in rows.iter().enumerate().take(80) {
            let on = i == pk.at.min(rows.len().saturating_sub(1));
            let n = if pk.typed.is_empty() && i < 9 { format!("{}", i + 1) } else { String::new() };
            list = list.child(
                div()
                    .id(("workflow-pick", i))
                    .relative()
                    .flex()
                    .items_center()
                    .gap(rems(0.5))
                    .px(rems(0.5))
                    .py(rems(0.125))
                    .rounded_md()
                    .cursor_pointer()
                    .bg(if on { p.highlight } else { p.top })
                    .child(track(&self.rects, A_PICKER_ROW + i as u64))
                    .child(div().w(rems(0.75)).typed(TypeStyle::Caption, p).text_color(p.dim).child(n))
                    .child(div().flex_1().truncate().typed(TypeStyle::Subheadline, p).child(r.title.clone()))
                    .child(div().typed(TypeStyle::Caption, p).text_color(p.dim).child(r.detail.clone()))
                    .on_click(cx.listener(move |v, _, window, cx| v.pick_at(i, window, cx))),
            );
        }
        Some(
            div()
                .id("workflow-picker")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .occlude()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .relative()
                        .w(rems(22.))
                        .max_w_full()
                        .max_h(rems(24.))
                        .p(rems(0.75))
                        .flex()
                        .flex_col()
                        .gap(rems(0.5))
                        .rounded_lg()
                        .border_1()
                        .border_color(p.edge)
                        .bg(p.top)
                        .shadow_lg()
                        .child(track(&self.rects, A_PICKER))
                        .child(div().font_weight(FontWeight::BOLD).child(title))
                        .child(div().relative().px_2().py_1().rounded_md().border_1().border_color(p.accent).bg(p.surface).typed(TypeStyle::Subheadline, p).text_color(if pk.typed.is_empty() { p.dim } else { p.text }).child(track(&self.rects, A_PICKER_TYPED)).child(typed))
                        .child(div().id("workflow-picker-rows").flex_1().min_h_0().overflow_y_scroll().child(list)),
                )
                .into_any_element(),
        )
    }

    /// Before a save that leaves it on: every step it would do, and Return saves as you.
    fn summary_el(&self, e: &Editor, board: &dyn Board, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        e.summary?;
        let (words, steps, ready) = match e.summary_steps(board) {
            None => ("Trying what each step would do…".to_string(), vec![], false),
            Some(Err(why)) => (why, vec![], false),
            Some(Ok(s)) => ("What each step would do with the last event its trigger saw. Its runs act as you.".to_string(), s, true),
        };
        let mut row = div().flex().justify_end().gap(rems(0.5)).pt(rems(0.5)).child(
            div().id("workflow-summary-no").relative().px(rems(0.75)).py(rems(0.25)).rounded_md().cursor_pointer().typed(TypeStyle::Subheadline, p).bg(p.edge).child(track(&self.rects, A_SUMMARY_NO)).child("Cancel").on_click(cx.listener(|v, _, _, cx| v.editor_cancel_summary(cx))),
        );
        if ready {
            row = row.child(
                div()
                    .id("workflow-summary-yes")
                    .relative()
                    .px(rems(0.75))
                    .py(rems(0.25))
                    .rounded_md()
                    .cursor_pointer()
                    .typed(TypeStyle::Subheadline, p)
                    .font_weight(FontWeight::SEMIBOLD)
                    .bg(p.accent)
                    .text_color(p.ink)
                    .child(track(&self.rects, A_SUMMARY_YES))
                    .child(e.save_words())
                    .on_click(cx.listener(|v, _, _, cx| v.editor_confirm(cx))),
            );
        }
        Some(
            div()
                .id("workflow-summary")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .occlude()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .relative()
                        .w(rems(30.))
                        .max_w_full()
                        .p(rems(1.))
                        .flex()
                        .flex_col()
                        .gap(rems(0.5))
                        .rounded_lg()
                        .border_1()
                        .border_color(p.edge)
                        .bg(p.top)
                        .shadow_lg()
                        .child(track(&self.rects, A_SUMMARY))
                        .child(div().font_weight(FontWeight::BOLD).child(format!("Switch on {}?", e.title())))
                        .child(div().typed(TypeStyle::Subheadline, p).text_color(p.dim).child(words))
                        .children(steps.into_iter().enumerate().map(|(i, l)| div().relative().typed(TypeStyle::Subheadline, p).child(track(&self.rects, A_SUMMARY_LINE + i as u64)).child(l)))
                        .child(row),
                )
                .into_any_element(),
        )
    }

    /// The editor's nodes, and which has the keys: the sheet (a dialog) with its pages, fields, lines and buttons; the
    /// summary over it.
    pub(crate) fn editor_nodes(&self, window_focus: Option<NodeId>, nodes: &mut Vec<(NodeId, Node)>, cx: &gpui::App) -> Option<(Vec<NodeId>, Option<NodeId>)> {
        let e = self.editor.as_ref()?;
        let f = self.fields.as_ref()?;
        let rects = self.rects.borrow();
        let board = self.board.borrow();
        let push = |id: u64, mut n: Node, nodes: &mut Vec<(NodeId, Node)>| {
            if let Some(b) = rects.get(&id) {
                n.set_bounds(next_ui::arect(*b));
            }
            nodes.push((NodeId(id), n));
            NodeId(id)
        };
        let mut kids = vec![];
        for (i, pg) in Page::ALL.iter().enumerate() {
            let mut n = Node::new(Role::Tab);
            n.set_label(pg.title());
            n.set_selected(*pg == e.page);
            n.add_action(A11yAction::Click);
            kids.push(push(A_PAGE + i as u64, n, nodes));
        }
        let marked = self.draft_graph_lines().map(|(_, m)| m.into_iter().map(|(m, t)| format!("{}: {t}", m.words())).collect());
        let lines: Vec<String> = match e.page {
            Page::Make if marked.is_some() => marked.unwrap_or_default(),
            Page::Make => e
                .diff_lines()
                .map(|d| {
                    d.into_iter()
                        .map(|l| match l {
                            Diff::Same(t) => format!("same: {t}"),
                            Diff::Gone(t) => format!("gone: {t}"),
                            Diff::Added(t) => format!("added: {t}"),
                        })
                        .collect()
                })
                .unwrap_or_default(),
            Page::Test => e.test_lines(&*board),
            Page::Log => e.log_lines(self.now),
        };
        for (i, l) in lines.into_iter().enumerate() {
            let mut n = Node::new(Role::Label);
            n.set_label(l);
            kids.push(push(A_LINE + i as u64, n, nodes));
        }
        let text_input = |id: u64, label: &str, input: &Entity<TextInput>, nodes: &mut Vec<(NodeId, Node)>| {
            let mut n = Node::new(Role::TextInput);
            n.set_label(label);
            n.set_value(input.read(cx).value().to_string());
            n.add_action(A11yAction::Focus);
            push(id, n, nodes)
        };
        let button = |id: u64, label: String, selected: Option<bool>, nodes: &mut Vec<(NodeId, Node)>| {
            let mut n = Node::new(Role::Button);
            n.set_label(label);
            if let Some(on) = selected {
                n.set_selected(on);
            }
            n.add_action(A11yAction::Click);
            push(id, n, nodes)
        };
        let line = |id: u64, label: String, nodes: &mut Vec<(NodeId, Node)>| {
            let mut n = Node::new(Role::Label);
            n.set_label(label);
            push(id, n, nodes)
        };
        if e.page == Page::Make {
            kids.push(text_input(A_NAME, "Name", &f.name, nodes));
            match &e.file {
                None => {
                    if let Some(why) = &e.unreadable {
                        kids.push(line(A_UNREADABLE, unreadable_words(why), nodes));
                    }
                    if e.has_graph {
                        kids.push(button(A_MAKE_SHOWS, "Show the graph".into(), Some(e.graph_shown), nodes));
                        kids.push(button(A_MAKE_SHOWS + 1, "Show the file".into(), Some(!e.graph_shown), nodes));
                    }
                    match e.graph_up().then(|| self.canvas_nodes(nodes)).flatten() {
                        Some(c) => kids.push(c),
                        None => kids.push(text_input(A_FILE, "The workflow's file", &f.file, nodes)),
                    }
                }
                Some(wf) => {
                    let input = |slot: &Slot| f.slots.iter().find(|(s, _)| s == slot).map(|(_, i)| i.clone());
                    for (i, k) in file::TRIGGER_KINDS.iter().enumerate() {
                        kids.push(button(A_TRIGGER_KIND + i as u64, format!("When: {}", file::trigger_name(k)), Some(*k == wf.trigger.kind), nodes));
                    }
                    for (i, k) in e.trigger_fields().iter().enumerate() {
                        if let Some(n) = e.menu_node(k).filter(|_| is_menu(k)) {
                            let mut m = Node::new(Role::ComboBox);
                            m.set_label(if k == "verify" { "Signature" } else { "Event" });
                            m.set_value(e.menu_words(k));
                            m.add_action(A11yAction::Click);
                            m.add_action(A11yAction::Focus);
                            kids.push(push(n, m, nodes));
                        } else if let Some(inp) = input(&Slot::Trigger(k.clone())) {
                            kids.push(text_input(A_TRIGGER_FIELD + i as u64, k, &inp, nodes));
                        }
                    }
                    // the Filter's event: its words, a newer or older one, and its fields, each a click from the `where`
                    let mut sample_kids = vec![];
                    if e.events.len() > 1 {
                        if e.sample_at > 0 {
                            sample_kids.push(button(A_SAMPLE_NEWER, "Newer event".into(), None, nodes));
                        }
                        if e.sample_at + 1 < e.events.len() {
                            sample_kids.push(button(A_SAMPLE_OLDER, "Older event".into(), None, nodes));
                        }
                    }
                    for (i, x) in e.sample_fields().iter().enumerate().take(SAMPLE_NODES) {
                        let on = wf.filters(&x.field());
                        let mut n = Node::new(Role::ListItem);
                        let why = if !x.usable() { ", core can't read this key" } else if on { ", in the filter" } else { "" };
                        n.set_label(format!("{}: {}{why}", x.id(), x.shown_value()));
                        n.set_selected(e.sample_cursor.as_deref() == Some(x.id().as_str()));
                        n.add_action(A11yAction::Click);
                        if let Some(named) = x.names() {
                            // its menu opens what it names
                            n.add_action(A11yAction::ShowContextMenu);
                            n.set_description(format!("Its menu opens {}", named.kind_words()));
                        }
                        sample_kids.push(push(A_SAMPLE_FIELD + i as u64, n, nodes));
                    }
                    let mut sample = Node::new(Role::List);
                    sample.set_label(format!("Filter: {}", e.sample_label(self.now)));
                    if e.unmatched() > 0 {
                        sample.set_description(format!("{} of the last {} didn't match", e.unmatched(), e.events.len()));
                    }
                    sample.add_action(A11yAction::Focus);
                    sample.set_children(sample_kids);
                    kids.push(push(A_SAMPLE, sample, nodes));
                    let cond_nodes = |owner: Option<u64>, i: usize, c: &file::Condition, ids: (u64, u64, u64), nodes: &mut Vec<(NodeId, Node)>| {
                        let mut out = vec![];
                        let field = c.field.strip_prefix("event.").unwrap_or(&c.field).to_string();
                        let holds = match if owner.is_none() { e.holds(c) } else { None } {
                            Some(true) => ", matches the event",
                            Some(false) => ", doesn't match the event",
                            None => "",
                        };
                        if let Some(inp) = input(&Slot::Cond(owner, i)) {
                            out.push(text_input(ids.0, &format!("{} {}{holds}", field, file::test_words(&c.test)), &inp, nodes));
                        }
                        out.push(button(ids.1, format!("Test: {}", file::test_words(&c.test)), None, nodes));
                        out.push(button(ids.2, format!("Take out the condition on {field}"), None, nodes));
                        out
                    };
                    for (i, c) in wf.trigger.conditions.iter().enumerate().take(WHERES) {
                        let ids = (A_WHERE + i as u64, A_WHERE_TEST + i as u64, A_WHERE_REMOVE + i as u64);
                        kids.extend(cond_nodes(None, i, c, ids, nodes));
                    }
                    kids.push(button(A_WHERE_ADD, "Only when…".into(), None, nodes));
                    if e.has_graph {
                        kids.push(button(A_MAKE_SHOWS, "Show the graph".into(), Some(e.graph_shown), nodes));
                        kids.push(button(A_MAKE_SHOWS + 1, "Show the step cards".into(), Some(!e.graph_shown), nodes));
                    }
                    let last = wf.steps.len().saturating_sub(1);
                    let cards = if e.graph_up() { 0 } else { CARDS };
                    if let Some(c) = e.graph_up().then(|| self.canvas_nodes(nodes)).flatten() {
                        kids.push(c);
                    }
                    for (place, step) in wf.steps.iter().enumerate().take(cards) {
                        let base = A_CARD + CARD * place as u64;
                        let mut ckids = vec![];
                        if let Some(inp) = input(&Slot::Id(step.tag)) {
                            ckids.push(text_input(base + C_ID, "id", &inp, nodes));
                        }
                        if place > 0 {
                            ckids.push(button(base + C_UP, "Move it up".into(), None, nodes));
                        }
                        if place < last {
                            ckids.push(button(base + C_DOWN, "Move it down".into(), None, nodes));
                        }
                        ckids.push(button(base + C_REMOVE, "Take it out".into(), None, nodes));
                        for (fi, field) in e.schema.fields_for(step).into_iter().enumerate().take(10) {
                            if let Some(inp) = input(&Slot::Step(step.tag, field.name.clone())) {
                                let label = format!("{}{}", field.name, if field.required { ", required" } else { "" });
                                ckids.push(text_input(base + C_FIELD + fi as u64, &label, &inp, nodes));
                            }
                            if file::fills(&field.name) {
                                ckids.push(button(base + C_FILL + fi as u64, format!("Fill in {} from the event or an earlier step", field.name), None, nodes));
                            }
                        }
                        for (ci, c) in step.conditions.iter().enumerate().take(IFS) {
                            let ids = (base + C_IF_VALUE + ci as u64, base + C_IF_TEST + ci as u64, base + C_IF_REMOVE + ci as u64);
                            ckids.extend(cond_nodes(Some(step.tag), ci, c, ids, nodes));
                        }
                        ckids.push(button(base + C_IF_ADD, "Only if…".into(), None, nodes));
                        let mut g = Node::new(Role::Group);
                        g.set_label(format!("Step {}: {}, {}", place + 1, file::step_name(&step.kind), step.id));
                        g.set_children(ckids);
                        kids.push(push(base, g, nodes));
                    }
                    for (i, k) in file::STEP_KINDS.iter().enumerate().filter(|_| !e.graph_up()) {
                        kids.push(button(A_ADD + i as u64, format!("Add a step: {}", file::step_name(k)), None, nodes));
                    }
                }
            }
        }
        if e.page != Page::Log {
            for (i, pr) in e.problems.iter().enumerate().take(20) {
                let at = pr.at.as_deref().filter(|a| !a.is_empty()).map(|a| format!("{a}: ")).unwrap_or_default();
                kids.push(line(A_PROBLEM + i as u64, format!("Problem: {at}{}", pr.message), nodes));
            }
        }
        if let Some(m) = &e.message {
            let mut n = Node::new(Role::Label);
            n.set_label(m.clone());
            kids.push(push(A_MESSAGE, n, nodes));
        }
        let mut buttons = vec![(A_CANCEL, "Cancel".to_string())];
        if e.draft_waiting() && !e.changed() {
            buttons.push((A_REJECT, "Reject".into()));
        }
        buttons.push((A_TEST, "Test".into()));
        buttons.push((A_SAVE, e.save_words().into()));
        for (id, words) in buttons {
            let mut n = Node::new(Role::Button);
            n.set_label(words);
            n.add_action(A11yAction::Click);
            kids.push(push(id, n, nodes));
        }
        let mut sheet = Node::new(Role::Dialog);
        sheet.set_label(e.title());
        sheet.set_description(e.subtitle());
        sheet.set_modal();
        sheet.set_children(kids);
        let sheet = push(A_SHEET, sheet, nodes);
        let mut focus = window_focus;
        if let Some(pk) = &e.picker {
            let rows = e.pick_rows();
            let mut pkids = vec![line(A_PICKER_TYPED, if pk.typed.is_empty() { "Type to find one".into() } else { format!("Typed: {}", pk.typed) }, nodes)];
            for (i, r) in rows.iter().enumerate().take(80) {
                let mut n = Node::new(Role::ListItem);
                n.set_label(if r.detail.is_empty() { r.title.clone() } else { format!("{}, {}", r.title, r.detail) });
                n.set_selected(i == pk.at);
                n.add_action(A11yAction::Click);
                pkids.push(push(A_PICKER_ROW + i as u64, n, nodes));
            }
            let mut d = Node::new(Role::Dialog);
            d.set_label(picker_title(&pk.what));
            d.set_modal();
            d.set_children(pkids);
            let pn = push(A_PICKER, d, nodes);
            focus = Some(NodeId(if rows.is_empty() { A_PICKER_TYPED } else { A_PICKER_ROW + pk.at.min(rows.len() - 1) as u64 }));
            return Some((vec![sheet, pn], focus));
        }
        if e.summary.is_some() {
            let (words, steps, ready) = match e.summary_steps(&*board) {
                None => ("Trying what each step would do…".to_string(), vec![], false),
                Some(Err(why)) => (why, vec![], false),
                Some(Ok(s)) => ("What each step would do with the last event its trigger saw. Its runs act as you.".to_string(), s, true),
            };
            let mut skids = vec![];
            for (i, l) in steps.into_iter().enumerate() {
                let mut n = Node::new(Role::Label);
                n.set_label(l);
                skids.push(push(A_SUMMARY_LINE + i as u64, n, nodes));
            }
            let mut no = Node::new(Role::Button);
            no.set_label("Cancel");
            no.add_action(A11yAction::Click);
            skids.push(push(A_SUMMARY_NO, no, nodes));
            if ready {
                let mut yes = Node::new(Role::Button);
                yes.set_label(e.save_words());
                yes.add_action(A11yAction::Click);
                skids.push(push(A_SUMMARY_YES, yes, nodes));
            }
            let mut d = Node::new(Role::Dialog);
            d.set_label(format!("Switch on {}?", e.title()));
            d.set_description(words);
            d.set_modal();
            d.set_children(skids);
            let s = push(A_SUMMARY, d, nodes);
            focus = Some(NodeId(if ready { A_SUMMARY_YES } else { A_SUMMARY_NO }));
            return Some((vec![sheet, s], focus));
        }
        Some((vec![sheet], focus))
    }

    /// A click from the accessibility tree on one of Make's buttons or a picker's rows: into the file. True: it was one.
    fn make_act(&mut self, id: u64, cx: &mut Context<Self>) -> bool {
        let Some(e) = self.editor.as_mut() else { return false };
        if let Some(pk) = &e.picker {
            if !(A_PICKER_ROW..A_PICKER_ROW + 80).contains(&id) {
                return false;
            }
            let Some(row) = e.pick_rows().get((id - A_PICKER_ROW) as usize).cloned() else { return false };
            let _ = pk;
            e.pick(&row);
            if let Some(n) = e.opening.take() {
                self.open_named(&n, cx);
            }
            return true;
        }
        // Make's Graph | Steps (or File): the fields or the file's text alike
        if (id == A_MAKE_SHOWS || id == A_MAKE_SHOWS + 1) && e.has_graph {
            e.graph_shown = id == A_MAKE_SHOWS;
            e.graph_keys = false;
            keep_graph(e.graph_shown);
            return true;
        }
        let Some(wf) = e.file.clone() else { return false };
        let done = match id {
            id if (A_TRIGGER_KIND..A_TRIGGER_KIND + 4).contains(&id) => e.edit(|f| f.set_trigger(file::TRIGGER_KINDS[(id - A_TRIGGER_KIND) as usize])),
            id if (A_ADD..A_ADD + file::STEP_KINDS.len() as u64).contains(&id) => e.edit(|f| {
                f.add(file::STEP_KINDS[(id - A_ADD) as usize]);
            }),
            id if (A_WHERE_TEST..A_WHERE_TEST + WHERES as u64).contains(&id) => {
                let i = (id - A_WHERE_TEST) as usize;
                e.edit(|f| if let Some(c) = f.trigger.conditions.get_mut(i) { c.next_test() })
            }
            id if (A_WHERE_REMOVE..A_WHERE_REMOVE + WHERES as u64).contains(&id) => {
                let i = (id - A_WHERE_REMOVE) as usize;
                e.edit(|f| if i < f.trigger.conditions.len() { f.trigger.conditions.remove(i); })
            }
            A_WHERE_ADD => e.open_picker(Picking::OnlyIf { owner: None }),
            id if (A_CHOICE..A_ADD).contains(&id) => {
                let Some(field) = e.menus().get((id - A_CHOICE) as usize).cloned() else { return false };
                e.open_picker(Picking::Choice { field })
            }
            id if (A_SAMPLE_FIELD..A_SAMPLE_FIELD + SAMPLE_NODES as u64).contains(&id) => {
                let Some(at) = e.sample_fields().get((id - A_SAMPLE_FIELD) as usize).map(file::EventField::id) else { return false };
                e.sample_toggle(&at);
                true
            }
            A_SAMPLE_NEWER | A_SAMPLE_OLDER => {
                e.sample_step(id == A_SAMPLE_OLDER);
                true
            }
            id if (A_CARD..A_CARD + CARD * CARDS as u64).contains(&id) => {
                let (place, part) = (((id - A_CARD) / CARD) as usize, (id - A_CARD) % CARD);
                let Some(step) = wf.steps.get(place) else { return false };
                let tag = step.tag;
                match part {
                    C_UP => e.edit(|f| f.move_step(tag, -1)),
                    C_DOWN => e.edit(|f| f.move_step(tag, 1)),
                    C_REMOVE => e.edit(|f| f.remove(tag)),
                    p if (C_IF_TEST..C_IF_TEST + IFS as u64).contains(&p) => {
                        let i = (p - C_IF_TEST) as usize;
                        e.edit(|f| if let Some(c) = f.conditions_mut(Some(tag)).and_then(|c| c.get_mut(i)) { c.next_test() })
                    }
                    p if (C_IF_REMOVE..C_IF_REMOVE + IFS as u64).contains(&p) => {
                        let i = (p - C_IF_REMOVE) as usize;
                        e.edit(|f| if let Some(c) = f.conditions_mut(Some(tag)).filter(|c| i < c.len()) { c.remove(i); })
                    }
                    C_IF_ADD => e.open_picker(Picking::OnlyIf { owner: Some(tag) }),
                    p if (C_FILL..C_FILL + 10).contains(&p) => {
                        let Some(field) = e.schema.fields_for(step).get((p - C_FILL) as usize).map(|x| x.name.clone()) else { return false };
                        e.open_picker(Picking::Fill { tag, field })
                    }
                    _ => return false,
                }
            }
            _ => return false,
        };
        if let Some(t) = &e.file {
            e.trigger = file::trigger_name(&t.trigger.kind);
        }
        done
    }

    /// A click from the accessibility tree on the editor's buttons and pages.
    pub(crate) fn editor_act(&mut self, id: u64, window: Option<&mut Window>, cx: &mut Context<Self>) -> bool {
        let summary = self.editor.as_ref().is_some_and(|e| e.summary.is_some());
        if !summary && self.make_act(id, cx) {
            // Make's fields follow at the next frame (no window here); a picker up has the keys from then
            if let Some(f) = self.fields.as_mut() {
                f.stale = true;
            }
            if self.editor.as_ref().is_some_and(|e| e.picker.is_some()) {
                self.focus_rows = true;
            }
            cx.notify();
            return true;
        }
        match id {
            A_SUMMARY_YES if summary => self.editor_confirm(cx),
            A_SUMMARY_NO if summary => self.editor_cancel_summary(cx),
            _ if summary => return false,
            A_SAVE => self.editor_save(cx),
            A_TEST => self.editor_test(cx),
            A_REJECT => self.editor_reject(cx),
            A_CANCEL => {
                self.editor = None;
                self.fields = None;
                if let Some(w) = window {
                    w.focus(&self.focus);
                }
            }
            id if (A_PAGE..A_PAGE + 3).contains(&id) => {
                if let Some(e) = self.editor.as_mut() {
                    e.page = Page::ALL[(id - A_PAGE) as usize];
                }
                if self.editor.as_ref().is_some_and(|e| e.page == Page::Test && e.dry_run.is_none()) {
                    self.editor_test(cx);
                }
            }
            _ => return false,
        }
        cx.notify();
        true
    }
}

/// A trigger's field Make shows as a menu (Swift's Picker), not a text field.
pub fn is_menu(field: &str) -> bool {
    matches!(field, "verify" | "event")
}

/// A picker's title, as Swift's sheets have them.
pub fn picker_title(what: &Picking) -> String {
    match what {
        Picking::Choice { field } if field == "verify" => "Signature".into(),
        Picking::Choice { .. } => "Event".into(),
        Picking::Opens { field } => format!("event.{field}"),
        Picking::Step => "Add a step".into(),
        Picking::Trigger => "When this happens".into(),
        Picking::Fill { field, .. } => format!("Fill in {field} from the event or an earlier step"),
        Picking::OnlyIf { owner: None } => "Only when this holds of the event".into(),
        Picking::OnlyIf { owner: Some(_) } => "Only if this holds".into(),
    }
}

/// Why a file shows as text (Swift's WorkflowTextEditor's line).
pub fn unreadable_words(why: &str) -> String {
    format!("The fields can't show this file ({why}). Edit it as text; core checks it whole when it's saved or tested.")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_draft_reads_as_a_diff_against_the_revision_that_runs() {
        let d = diff("a\nb\nc", "a\nB\nc\nd");
        assert_eq!(d, [Diff::Same("a".into()), Diff::Gone("b".into()), Diff::Added("B".into()), Diff::Same("c".into()), Diff::Added("d".into())]);
        assert_eq!(diff("", "x"), [Diff::Added("x".into())]);
    }

    #[test]
    fn a_new_ones_id_follows_its_title() {
        assert_eq!(slug("PR opened → review"), "pr-opened-review");
        assert_eq!(slug("2 Daily checks"), "daily-checks");
        assert!(valid_name("pr-opened-review") && !valid_name("") && !valid_name("9x") && !valid_name("A"));
    }

    #[test]
    fn the_save_says_what_it_does() {
        let b = next_board::FixtureBoard::new();
        let canary = b.workflows().into_iter().find(|w| w.name == "canary").unwrap();
        let mut e = Editor::open(&b, &canary);
        assert!(e.loaded && e.revision == Some(2) && !e.changed() && !e.draft_waiting());
        assert_eq!(e.save_words(), "Save · runs as you", "on, and saving keeps it on");
        e.flip_on();
        assert!(e.changed() && !e.on_shown());
        assert_eq!(e.save_words(), "Save and switch off");
        let mut n = Editor::new_one();
        assert_eq!(n.save_words(), "Save, off");
        n.rename("PR opened → review");
        assert_eq!((n.name.as_str(), n.title().as_str()), ("pr-opened-review", "PR opened → review"));
        n.flip_on();
        assert_eq!(n.save_words(), "Save and switch on · runs as you");
    }
}
