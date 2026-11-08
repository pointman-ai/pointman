//! The workflow editor (FLOW-4), as Swift's (ios/MessageBoard/Support/WorkflowEditor.swift, Workflows/WorkflowSheet.swift):
//! one workflow's file in a sheet over the list, on three pages, Make, Test and Log (⌃⇥ between them). Return on a row
//! opens it, N a new one. Make edits the file: its Name, and the file as text (Swift's ⌥⌘E view; the fields, the step
//! cards and the graph's editing aren't here). ⌃⌘↩ is a dry run of the file as typed, on Test, nothing saved; ⌃⌘O sets
//! its `on` line; ⌘↩ saves as you, from the revision read: a save that leaves it on shows every step first, and Return
//! saves. An agent's draft opens beside the revision that runs, as a diff: ⌘↩ accepts the draft's own text, ⌃⌘⌫ turns
//! it down. Esc closes the sheet (the summary first, when it's up).
//!
//! Saves wait for core's answer (`Board::save_workflow`, `saved`), as Swift's do: nothing shows as saved before it.

use gpui::{AnyElement, Context, Entity, Focusable, FontWeight, Rgba, Window, div, prelude::*, rems};
use next_board::workflow_writes::{naming, says_on, setting, step_line, top_value};
use next_board::{Board, Workflow, WorkflowRun};
use next_theme::Palette;
use next_ui::accesskit::{Action as A11yAction, Node, NodeId, Role};
use next_ui::{TextInput, track};

use crate::WorkflowsView;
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
        };
        e.read(board);
        e
    }

    /// A new one: a webhook, off, with no steps yet (Swift's `WorkflowEditor(isNew:)`).
    pub fn new_one() -> Editor {
        Editor {
            name: String::new(),
            is_new: true,
            page: Page::Make,
            text: "name = \"\"\non = false\n\n[trigger]\nkind = \"webhook\"\n".into(),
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
            changed = true;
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
    }

    /// An agent's draft waits beside the revision that runs, until a person turns it down.
    pub fn draft_waiting(&self) -> bool {
        match (self.live_revision, self.revision) {
            (Some(live), Some(rev)) => live != rev && self.rejected_revision != Some(rev),
            _ => false,
        }
    }

    pub fn changed(&self) -> bool {
        self.is_new || self.text != self.loaded_text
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
        self.text = setting(on, &self.text);
        self.on_touched = true;
    }

    /// The Name field, changed: the file's name line; a new one's id follows.
    pub fn rename(&mut self, title: &str) {
        self.text = naming(title, &self.text);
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
                self.message = None;
            }
            Err(e) => self.message = Some(e),
        }
    }

    /// ⌘↩: Accept for a draft as it is, else a save; one that leaves it on shows every step first.
    pub fn ask_to_save(&mut self, board: &mut dyn Board) {
        if self.waiting.is_some() {
            return;
        }
        if self.accepting_now() {
            self.text = self.loaded_text.clone();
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
            Ok(t) => self.summary = Some(t),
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
                Some(if row.on { "Saved: on, running as you.".into() } else { "Saved: off.".into() })
            }
            Ok(_) => {
                let rev = self.revision.unwrap_or_default();
                self.loaded = false;
                self.read(board);
                self.message = Some(format!("Rejected: revision {rev} stays a revision, and doesn't run. Its agent is told."));
                None
            }
            Err(e) => {
                self.accepting = false;
                self.message = Some(if e.status == 409 { e.line() } else { format!("Couldn't save it: {}", e.line()) });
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

/// The two fields Make has while the editor's up.
pub struct Fields {
    pub name: Entity<TextInput>,
    pub file: Entity<TextInput>,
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
        // Return in the Name: what's typed stays (the field's own Return empties it), the file takes the keys
        cx.subscribe_in(&name, window, |v: &mut WorkflowsView, n, s: &next_ui::Submitted, window, cx| {
            let typed = s.0.clone();
            n.update(cx, |n, cx| n.set_text(&typed, cx));
            if v.editor.as_ref().is_some_and(|e| e.summary.is_some()) {
                v.editor_summary_key(true, window, cx);
            } else if let Some(f) = &v.fields {
                window.focus(&f.file.focus_handle(cx));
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
        self.fields = Some(Fields { name, file });
        self.editor = Some(e);
        self.status.clear();
        self.poll_editor(cx);
        cx.notify();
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
        if !was_loaded && e.loaded
            && let Some(f) = &self.fields
        {
            let (title, text) = (top_value(&e.text, "name").unwrap_or_default(), e.text.clone());
            f.name.update(cx, |n, cx| n.set_text(&title, cx));
            f.file.update(cx, |n, cx| n.set_text(&text, cx));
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
                && let Some(f) = &self.fields
            {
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
        self.area = crate::Area::List;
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

    /// Return (yes) or Esc on the summary; after it, Make's file has the keys again.
    pub fn editor_summary_key(&mut self, yes: bool, window: &mut Window, cx: &mut Context<Self>) {
        if yes {
            self.editor_confirm(cx);
        } else {
            self.editor_cancel_summary(cx);
        }
        if self.editor.as_ref().is_some_and(|e| e.summary.is_none() && e.page == Page::Make)
            && let Some(f) = &self.fields
        {
            window.focus(&f.file.focus_handle(cx));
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
        if stroke.key == "escape" && stroke.mods == 0 {
            self.close_editor(window, cx);
            return true;
        }
        let in_field = self.fields.as_ref().is_some_and(|f| f.name.focus_handle(cx).is_focused(window) || f.file.focus_handle(cx).is_focused(window));
        if stroke.key == "tab" && stroke.mods & !next_actions::SHIFT == 0 {
            if let Some(f) = &self.fields
                && self.editor.as_ref().is_some_and(|e| e.page == Page::Make)
            {
                let to = if f.name.focus_handle(cx).is_focused(window) { &f.file } else { &f.name };
                window.focus(&to.focus_handle(cx));
            }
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
                    "workflows.reject" => self.editor_reject(cx),
                    "workflows.as_text" => {
                        if let Some(f) = &self.fields {
                            window.focus(&f.file.focus_handle(cx));
                        }
                        if let Some(e) = self.editor.as_mut() {
                            e.page = Page::Make;
                        }
                    }
                    "workflows.add_step" | "workflows.trigger" | "workflows.graph" => {
                        if let Some(e) = self.editor.as_mut() {
                            e.message = Some("Make edits the file as text here: the step and trigger pickers and the graph's editing aren't built yet.".into());
                        }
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
                .text_sm()
                .font_weight(if default { FontWeight::SEMIBOLD } else { FontWeight::NORMAL })
                .bg(if default { if danger { p.alert } else { p.accent } } else { p.edge })
                .text_color(if default { if danger { p.alert_ink } else { p.ink } } else { p.text })
                .child(track(&self.rects, n))
                .child(words)
        };
        let tabs = div().flex().gap(rems(0.25)).children(Page::ALL.iter().enumerate().map(|(i, pg)| {
            let on = *pg == e.page;
            let pg = *pg;
            div()
                .id(("workflow-editor-page", i))
                .relative()
                .px(rems(0.5))
                .py(rems(0.125))
                .rounded_md()
                .cursor_pointer()
                .text_sm()
                .bg(if on { p.accent } else { p.edge })
                .text_color(if on { p.ink } else { p.text })
                .child(track(&self.rects, A_PAGE + i as u64))
                .child(pg.title())
                .on_click(cx.listener(move |v, _, window, cx| v.editor_page(pg, window, cx)))
        }));
        let header = div()
            .flex()
            .items_center()
            .gap(rems(0.75))
            .child(div().flex_1().flex().flex_col().child(div().font_weight(FontWeight::BOLD).child(e.title())).child(div().text_sm().text_color(p.dim).child(e.subtitle())))
            .child(tabs);
        let lines = |v: Vec<String>| {
            div().flex().flex_col().gap(rems(0.25)).children(v.into_iter().enumerate().map(|(i, l)| div().relative().text_sm().child(track(&self.rects, A_LINE + i as u64)).child(l)))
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
                if let Some(d) = e.diff_lines() {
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
                        .child(div().text_sm().text_color(p.warm).child(format!(
                            "@{by}'s draft, revision {}, beside revision {}, the one that runs. ⌘↩ accepts it as it is; ⌃⌘⌫ turns it down.",
                            e.revision.unwrap_or_default(),
                            e.live_revision.unwrap_or_default()
                        )))
                        .child(div().id("workflow-editor-diff").max_h(rems(10.)).overflow_y_scroll().child(lines(shown)));
                }
                col.child(div().text_xs().text_color(p.dim).child("Name"))
                    .child(field(A_NAME, &f.name, false))
                    .child(div().text_xs().text_color(p.dim).child(format!("The file · {} · ⌃⌘O switches it {}", if e.on_shown() { "on" } else { "off" }, if e.on_shown() { "off" } else { "on" })))
                    .child(field(A_FILE, &f.file, true))
                    .into_any_element()
            }
            Page::Test => lines(e.test_lines(&*board)).into_any_element(),
            Page::Log => lines(e.log_lines(self.now)).into_any_element(),
        };
        let mut foot = div().flex().items_center().gap(rems(0.5)).pt(rems(0.5));
        if let Some(m) = &e.message {
            foot = foot.child(div().relative().flex_1().text_sm().text_color(p.warm).child(track(&self.rects, A_MESSAGE)).child(m.clone()));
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
            .h(rems(36.))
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
            .child(foot);
        let summary = self.summary_el(e, &*board, p, cx);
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
            div().id("workflow-summary-no").relative().px(rems(0.75)).py(rems(0.25)).rounded_md().cursor_pointer().text_sm().bg(p.edge).child(track(&self.rects, A_SUMMARY_NO)).child("Cancel").on_click(cx.listener(|v, _, _, cx| v.editor_cancel_summary(cx))),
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
                    .text_sm()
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
                        .child(div().text_sm().text_color(p.dim).child(words))
                        .children(steps.into_iter().enumerate().map(|(i, l)| div().relative().text_sm().child(track(&self.rects, A_SUMMARY_LINE + i as u64)).child(l)))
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
        let lines: Vec<String> = match e.page {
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
        if e.page == Page::Make {
            for (id, label, input) in [(A_NAME, "Name", &f.name), (A_FILE, "The workflow's file", &f.file)] {
                let mut n = Node::new(Role::TextInput);
                n.set_label(label);
                n.set_value(input.read(cx).value().to_string());
                n.add_action(A11yAction::Focus);
                kids.push(push(id, n, nodes));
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

    /// A click from the accessibility tree on the editor's buttons and pages.
    pub(crate) fn editor_act(&mut self, id: u64, window: Option<&mut Window>, cx: &mut Context<Self>) -> bool {
        let summary = self.editor.as_ref().is_some_and(|e| e.summary.is_some());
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
