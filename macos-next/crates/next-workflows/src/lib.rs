//! The workflows screens (FLOW-4, FLOW-6, FLOW-12), as the SwiftUI app has them (ios/MessageBoard/Workflows/,
//! macos/MessageBoardMac/Views/MacWorkflows.swift): the workspace's workflows as rows, and the one open beside them on
//! three pages: Steps (its graph, laid out as its layout record says, or its step cards), Runs (the last 50, each step
//! as it ran and the event it ran with, the picked one lit on the graph) and Events (what its trigger saw, matched or
//! not, and the run each started). Read-only: making, testing, switching on or off and deleting are the editor's,
//! which isn't here yet.
//!
//! In a panel with no room for a workflow beside the list (VEL-191) there's one column: the list, or the workflow opened
//! (l, Return, a click, a link) in its place, with a chevron back to it.
//!
//! Keys are keys.toml's: workflows.* while the list or a page has them, graph.* while the graph has them; Esc goes
//! back to the list (h too, in one column). Data comes from the `Board`; sizes are rems; colours are `palette(cx)`; the
//! accessibility tree's node ids are 170,000 to 179,999.

pub mod ask;
mod canvas;
pub mod editor;
pub mod file;
pub mod graph;
pub mod words;

use next_actions::hints::Hints;
use std::cell::Cell;
use std::rc::Rc;
use std::collections::{HashMap, HashSet};
use std::time::Instant;

use gpui::{
    AnyElement, App, Bounds, Context, Entity, FocusHandle, Focusable, FontWeight, IntoElement, KeyDownEvent, ListAlignment, ListState,
    Pixels, Render, Rgba, ScrollHandle, SharedString, Window, div, list, prelude::*, px, rems,
};
use next_actions::{Action, Keys, Outcome, Stroke};
use next_board::pb::workflow_run::State;
use next_board::{ListLoad, SharedBoard, Workflow, WorkflowEvent, WorkflowRun};
use next_theme::tokens::{Fill, Radius, Space, TypeStyle, Typed, alpha, pill_color, pt};
use next_theme::{Palette, icon, palette};
use next_ui::a11y::{self, Fragment, Screen};
use next_ui::accesskit::{self, Action as A11yAction, ActionData, Node, NodeId, Role};
use next_ui::{Rects, TextInput, arect, forget, track};

use crate::graph::{At, Diff, Graph, GraphState, Kinds, Layout, Mark, Move, Trace};
use crate::words as w;

// this screen's accessibility node ids: 170,000 to 179,999
pub const A_ROOT: u64 = 170_000;
pub const A_LIST: u64 = 170_001;
pub const A_SEARCH: u64 = 170_002;
pub const A_DETAIL: u64 = 170_003;
pub const A_CANVAS: u64 = 170_004;
pub const A_LOAD: u64 = 170_005; // the list still coming, or why it didn't
pub const A_RETRY: u64 = 170_006; // its Try Again
pub const A_MAKE: u64 = 170_007; // Make a workflow
pub const A_BACK: u64 = 170_008; // one column: back to the list
pub const A_FOOT: u64 = 170_009; // the list's keys, at its foot
pub const A_TAB: u64 = 170_010; // + page
pub const A_ROW: u64 = 170_100; // + row, up to 900
pub const A_NODE: u64 = 171_000; // + node, up to 1000
pub const A_STEP: u64 = 172_000; // + step card
pub const A_RUN: u64 = 173_000; // + run
pub const A_RUN_EVENT: u64 = 174_000; // + run: its event's fold
pub const A_EVENT: u64 = 175_000; // + event
pub const A_SWITCH: u64 = 176_000; // + row: its switch
pub const A_ASK: u64 = 177_000; // the question or dry run over the list
pub const A_ASK_YES: u64 = 177_001;
pub const A_ASK_NO: u64 = 177_002;
pub const A_ASK_LINE: u64 = 177_100; // + a step's line
pub const A_END: u64 = 180_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Steps,
    Runs,
    Events,
}

impl Page {
    pub const ALL: [Page; 3] = [Page::Steps, Page::Runs, Page::Events];
    pub fn word(self) -> &'static str {
        match self {
            Page::Steps => "Steps",
            Page::Runs => "Runs",
            Page::Events => "Events",
        }
    }
}

/// The list beside a workflow, the least a workflow beside it has (else one column: the list, or the workflow in its
/// place), and a list narrower than which stacks its rows and has only the + on its button, in rems (16 points each).
const LIST: f32 = 21.;
const BESIDE: f32 = 22.5;
const TIGHT: f32 = 15.;

/// Where the keys go. In one column, what's shown: the list, or (Detail) the workflow in its place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Area {
    List,
    Search,
    Detail,
}

/// The workflow open beside the list, with everything the board has on it.
pub struct Open {
    pub name: String,
    pub workflow: Workflow,
    pub page: Page,
    /// its graph, as core parsed it; None when the board has none
    pub graph: Option<Graph>,
    pub kinds: Kinds,
    pub layout: Option<Layout>,
    /// Steps shows its step cards rather than the graph (workflows.graph)
    pub cards: bool,
    pub runs: Vec<WorkflowRun>,
    pub traces: Vec<Trace>,
    /// the run picked on Runs: lit on the graph
    pub run: usize,
    /// runs whose event is unfolded
    pub run_events: HashSet<usize>,
    pub events: Vec<WorkflowEvent>,
    pub event: usize,
    pub events_open: HashSet<usize>,
    pub state: GraphState,
    /// what of it the board had as it was read (`Stamp`)
    stamp: Stamp,
    /// an agent's draft waiting beside the revision that runs: Make's graph marks what it changes
    pub draft: Option<Draft>,
}

/// What the board had of a workflow as it was read: a live board's file, kinds, places, runs and events come after they're
/// asked for, and a newer revision later, so one that differs now is read again.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Stamp {
    /// its revision, once its file is here
    file: Option<i32>,
    kinds: usize,
    places: usize,
    runs: usize,
    events: usize,
}

impl Stamp {
    fn of(board: &SharedBoard, name: &str) -> Stamp {
        let b = board.borrow();
        Stamp {
            file: b.workflow(name).map(|g| g.workflow.as_option().map_or(0, |w| w.revision)),
            kinds: b.workflow_schema().nodes.len(),
            places: b.workflow_layout(name).map_or(0, |l| l.nodes.len()),
            runs: b.workflow_runs(name).len(),
            events: b.workflow_events(name).len(),
        }
    }
}

/// An agent's draft as Make's graph marks it (Swift's `graphDiff` and `drawn(over:)`): core's diff, the draft's graph
/// with what it removed put back, where each of those nodes sits, and the graph of the revision that runs (what a
/// changed node changed), once the board has it.
pub struct Draft {
    pub diff: Diff,
    pub graph: Graph,
    pub layout: Layout,
    pub was: Option<Graph>,
}

/// What core's problems mark on a node: an error (it won't save), else a warning.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Flag {
    Problem,
    Warning,
}

/// The worst of `problems` about node `id`.
pub fn node_flag(problems: &[next_board::workflow_writes::Problem], id: &str) -> Option<Flag> {
    let about: Vec<bool> = problems.iter().filter(|p| At::of(p.at.as_deref().unwrap_or("")).names_node(id)).map(|p| p.warning).collect();
    if about.iter().any(|w| !w) {
        Some(Flag::Problem)
    } else if about.is_empty() {
        None
    } else {
        Some(Flag::Warning)
    }
}

impl Open {
    /// The same one read again, where it was: its page, its graph's place and pick, its run and folds kept.
    fn again(self, board: &SharedBoard, w: &Workflow) -> Open {
        let new = Open::load(board, w);
        Open {
            page: self.page,
            cards: self.cards,
            run: self.run.min(new.runs.len().saturating_sub(1)),
            run_events: self.run_events,
            event: self.event.min(new.events.len().saturating_sub(1)),
            events_open: self.events_open,
            state: self.state,
            ..new
        }
    }

    fn load(board: &SharedBoard, w: &Workflow) -> Open {
        let stamp = Stamp::of(board, &w.name);
        let b = board.borrow();
        let got = b.workflow(&w.name);
        let graph = got.as_ref().and_then(|g| g.graph.as_option()).map(Graph::of).filter(|g| !g.nodes.is_empty());
        let kinds = Kinds::of(&b.workflow_schema());
        let saved: HashMap<String, (f32, f32)> = b
            .workflow_layout(&w.name)
            .map(|l| l.nodes.iter().map(|(k, p)| (k.clone(), (p.x as f32, p.y as f32))).collect())
            .unwrap_or_default();
        let layout = graph.as_ref().map(|g| Layout::make(g, &kinds, &saved));
        let draft = got.as_ref().and_then(|g| g.diff.as_option()).map(Diff::of).filter(|d| !d.is_empty()).and_then(|diff| {
            let drawn = diff.drawn(graph.as_ref()?);
            let layout = Layout::make(&drawn, &kinds, &saved);
            let was = (diff.against > 0).then(|| b.workflow_revision(&w.name, diff.against)).flatten().and_then(|r| r.graph.as_option().map(Graph::of));
            Some(Draft { diff, graph: drawn, layout, was })
        });
        let runs = b.workflow_runs(&w.name);
        let traces = runs.iter().map(Trace::of).collect();
        Open {
            name: w.name.clone(),
            workflow: got.as_ref().and_then(|g| g.workflow.as_option().cloned()).unwrap_or_else(|| w.clone()),
            page: Page::Steps,
            graph,
            kinds,
            layout,
            cards: false,
            runs,
            traces,
            run: 0,
            run_events: HashSet::new(),
            events: b.workflow_events(&w.name),
            event: 0,
            events_open: HashSet::new(),
            state: GraphState::default(),
            stamp,
            draft,
        }
    }

    /// the trace the graph shows: the picked run's on Runs, none on Steps
    pub fn trace(&self) -> Option<&Trace> {
        (self.page == Page::Runs).then(|| self.traces.get(self.run)).flatten().filter(|t| !t.is_empty())
    }

    /// "Schedule · On · revision 3 · draft waiting"
    pub fn subtitle(&self) -> String {
        let w = &self.workflow;
        let mut parts = vec![w::trigger_name(w::trigger(w)).to_string(), if w.on { "On".into() } else { "Off".into() }, format!("revision {}", w.revision)];
        if w::draft_waiting(w) {
            parts.push("draft waiting".into());
        }
        if let Some(by) = w.switched_on_by.as_option().filter(|b| w.on && !b.name.is_empty()) {
            parts.push(format!("runs as {}", w::name(&format!("@{}", by.name))));
        }
        parts.join(" · ")
    }

    /// "Schedule · 4 runs · 2 failed · 2 didn't match"
    pub fn runs_summary(&self) -> String {
        let n = self.runs.len();
        let mut parts = vec![w::trigger_name(w::trigger(&self.workflow)).to_string(), format!("{n} {}", if n == 1 { "run" } else { "runs" })];
        let failed = self.runs.iter().filter(|r| r.state.as_known() == Some(State::STATE_FAILED)).count();
        if failed > 0 {
            parts.push(format!("{failed} failed"));
        }
        let unmatched = self.unmatched();
        if unmatched > 0 {
            parts.push(format!("{unmatched} didn't match"));
        }
        parts.join(" · ")
    }

    pub fn unmatched(&self) -> usize {
        self.events.iter().filter(|e| !e.matched).count()
    }

    /// The run an event started, by its place on Runs.
    pub fn run_of(&self, e: &WorkflowEvent) -> Option<usize> {
        let id = &e.run.as_option()?.id;
        self.runs.iter().position(|r| &r.id == id)
    }
}

pub struct WorkflowsView {
    board: SharedBoard,
    /// the board's version as the rows and the open one were last read at (`follow_board`)
    board_seen: u64,
    /// how far the list has got
    load: ListLoad,
    pub keys: Keys,
    pub rows: Vec<Workflow>,
    /// the rows the search finds, by their place in `rows`
    pub shown: Vec<usize>,
    /// the row the keys are on, in `shown`
    pub cursor: usize,
    list: ListState,
    pub search: Entity<TextInput>,
    searched: String,
    pub open: Option<Open>,
    pub area: Area,
    /// no room for a workflow beside the list, and a narrow list, as the panel's width is this frame (`columns`)
    one: bool,
    tight: bool,
    /// opened by a link: in one column, it's what's shown (known once the panel's laid out)
    linked: bool,
    /// the rows take the keys at the next frame (Esc in an empty search)
    focus_rows: bool,
    /// a line at the foot: a sequence's keys so far, or what isn't built yet
    pub status: String,
    /// a question or a dry run over the list (ask.rs): Return says yes, Esc cancels
    pub ask: Option<ask::Ask>,
    /// the editor over the list (editor.rs), and its fields
    pub editor: Option<editor::Editor>,
    pub(crate) fields: Option<editor::Fields>,
    /// now, for "3 h ago": the clock's, or a test's
    pub now: i64,
    pub(crate) scroll: ScrollHandle,
    pub(crate) rects: Rects,
    /// a rem in pixels, and the graph canvas's size, as the last frame had them: what "fit" fits
    pub(crate) rem_px: Cell<f32>,
    pub(crate) canvas_px: Cell<Option<Bounds<Pixels>>>,
    focus: FocusHandle,
    /// what a link the screen opens goes to: the window, which opens a thread, a channel or a machine where it is
    on_open: Option<OnOpen>,
    /// the last link a Filter field's menu opened (`pm:channel:ch_12`)
    pub opened: Option<String>,
}

/// Where the screen's links go: the window's `open_link`.
type OnOpen = Rc<dyn Fn(&str, &mut App)>;

/// The screen: the workspace's workflows, the first one open beside them.
pub fn view(board: SharedBoard, cx: &mut App) -> Entity<WorkflowsView> {
    cx.new(|cx| {
        let search = cx.new(|cx| TextInput::new(cx, "Search").plain());
        cx.observe(&search, |v: &mut WorkflowsView, _, cx| v.searched(cx)).detach();
        cx.subscribe(&search, |v: &mut WorkflowsView, _, e: &next_ui::Submitted, cx| {
            // Return in the search: back to the rows, with what was typed
            let text = e.0.clone();
            v.search.update(cx, |s, cx| s.set_text(&text, cx));
            v.area = Area::List;
            cx.notify();
        })
        .detach();
        // Esc in the search (the input takes the key itself and says so): clear it, then back to the rows
        cx.subscribe(&search, |v: &mut WorkflowsView, _, _: &next_ui::text_input::Escaped, cx| {
            // the first Esc clears and keeps the keys here; Esc on an empty field gives them back
            if !v.searched.is_empty() {
                v.set_search("", cx);
                cx.notify();
                return;
            }
            v.area = Area::List;
            v.focus_rows = true;
            cx.notify();
        })
        .detach();
        let rows = board.borrow().workflows();
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
        let (board_seen, load) = (board.borrow().version(), board.borrow().workflows_load());
        let mut v = WorkflowsView {
            board,
            board_seen,
            load,
            keys: Keys::builtin(),
            shown: (0..rows.len()).collect(),
            list: ListState::new(rows.len(), ListAlignment::Top, px(300.)),
            rows,
            cursor: 0,
            search,
            searched: String::new(),
            open: None,
            area: Area::List,
            one: false,
            tight: false,
            linked: false,
            focus_rows: false,
            status: String::new(),
            ask: None,
            editor: None,
            fields: None,
            now,
            scroll: ScrollHandle::new(),
            rects: Rects::default(),
            on_open: None,
            opened: None,
            rem_px: Cell::new(16.),
            canvas_px: Cell::new(None),
            focus: cx.focus_handle(),
        };
        v.keys.register(actions());
        // the first with a graph, as the list opens: there's something to see beside it
        let first = v.shown.iter().position(|i| v.board.borrow().workflow(&v.rows[*i].name).is_some_and(|g| g.graph.as_option().is_some())).unwrap_or(0);
        v.cursor = first;
        v.open_row(first, cx);
        v
    })
}

/// Its own actions. The rest are keys.toml's workflows.* and graph.*.
pub fn actions() -> Vec<Action> {
    vec![
        Action::custom("workflows.reload", "Reload the Workflows", &[]),
        Action::custom("workflows.back", "Back to the Workflows", &[]),
    ]
}

impl WorkflowsView {
    pub fn selected(&self) -> Option<&Workflow> {
        self.shown.get(self.cursor).map(|i| &self.rows[*i])
    }

    /// What the board says now, when it's moved on since it was last read (a live board's answers come after it's asked,
    /// and others' changes later): the rows, the first opened beside them when they've only now come, and the open one
    /// again when there's more of it.
    fn follow_board(&mut self) {
        let now = self.board.borrow().version();
        if now == self.board_seen {
            return;
        }
        self.board_seen = now;
        let (rows, load) = (self.board.borrow().workflows(), self.board.borrow().workflows_load());
        self.load = load;
        let came = self.rows.is_empty() && !rows.is_empty();
        if rows != self.rows {
            self.read_rows();
        }
        if came && self.open.is_none() {
            self.cursor = 0;
            self.open = self.selected().cloned().map(|w| Open::load(&self.board, &w));
        }
        let Some(o) = &self.open else { return };
        let stamp = Stamp::of(&self.board, &o.name);
        // (its file gone for a moment, as a save has it read again: what's here stays till it comes)
        if stamp == o.stamp || stamp.file.is_none() {
            return;
        }
        if let Some(w) = self.rows.iter().find(|w| w.name == o.name).cloned() {
            self.open = self.open.take().map(|o| o.again(&self.board, &w));
        }
    }

    /// Try Again: the board is asked for the list again, saying so till it answers.
    pub fn retry(&mut self, cx: &mut Context<Self>) {
        self.load = ListLoad::Loading;
        self.reload(cx);
    }

    /// what `workflows.reload` does: asks the board again, the open one too
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        self.board.borrow_mut().refresh();
        self.board.borrow_mut().reload_workflows();
        let open = self.open.as_ref().map(|o| (o.name.clone(), o.page));
        self.read_rows();
        if let Some((name, page)) = open
            && let Some(w) = self.rows.iter().find(|w| w.name == name).cloned()
        {
            let mut o = Open::load(&self.board, &w);
            o.page = page;
            self.open = Some(o);
        }
        cx.notify();
    }

    /// The rows as the board has them now (a write shown, or put back), the keys where they were: on the same
    /// workflow, or at the same place when it's gone.
    fn read_rows(&mut self) {
        let at = self.cursor;
        let keep = self.selected().map(|w| w.name.clone());
        self.rows = self.board.borrow().workflows();
        self.refilter(keep.clone());
        if keep.is_some() && self.selected().map(|w| &w.name) != keep.as_ref() {
            self.cursor = at.min(self.shown.len().saturating_sub(1));
        }
        // the list starts again at its top (refilter): the row with the keys back in sight
        self.list.scroll_to_reveal_item(self.cursor);
        if let Some(o) = &self.open
            && !self.rows.iter().any(|w| w.name == o.name)
        {
            self.open = None;
            self.area = Area::List;
        }
    }

    /// A question or a dry run up over the list; while its answer's on its way, it's looked for every 100 ms.
    pub fn ask_open(&mut self, a: ask::Ask, cx: &mut Context<Self>) {
        self.ask = Some(a);
        self.status.clear();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(std::time::Duration::from_millis(100)).await;
                let waiting = this.update(cx, |v, cx| {
                    let waiting = v.ask.as_ref().is_some_and(|a| a.shown(&*v.board.borrow()).waiting);
                    cx.notify();
                    waiting
                });
                if !matches!(waiting, Ok(true)) {
                    return;
                }
            }
        })
        .detach();
        cx.notify();
    }

    /// Return on the question: switched, or deleted (shown at once); a dry run closes.
    pub fn ask_yes(&mut self, cx: &mut Context<Self>) {
        let Some(a) = self.ask.clone() else { return };
        let (line, done) = a.yes(&mut *self.board.borrow_mut());
        if done {
            self.ask = None;
        }
        if let Some(l) = line {
            self.status = l;
        }
        self.read_rows();
        cx.notify();
    }

    /// Esc (or Cancel): nothing done.
    pub fn ask_no(&mut self, cx: &mut Context<Self>) {
        self.ask = None;
        cx.notify();
    }

    /// A switch or a delete core turned down, put back already (the app takes it from the board and hands it here):
    /// says why at the foot, the rows as they are again.
    pub fn refused(&mut self, line: String, cx: &mut Context<Self>) {
        self.status = line;
        self.read_rows();
        cx.notify();
    }

    fn searched(&mut self, cx: &mut Context<Self>) {
        let text = self.search.read(cx).value().to_string();
        if text != self.searched {
            self.searched = text;
            let keep = self.selected().map(|w| w.name.clone());
            self.refilter(keep);
            cx.notify();
        }
    }

    /// The rows the search finds, the keys on `keep` (read before the rows changed: till here, `shown` is the old ones'
    /// places), else on the first.
    fn refilter(&mut self, keep: Option<String>) {
        self.shown = (0..self.rows.len()).filter(|i| w::found(&self.rows[*i], &self.searched)).collect();
        self.cursor = keep.and_then(|n| self.shown.iter().position(|i| self.rows[*i].name == n)).unwrap_or(0);
        // the same number of rows (a write shown or put back): kept where it was, its rows measured, so the one with the
        // keys can be brought into sight; else from the top
        if self.list.item_count() != self.shown.len() {
            self.list.reset(self.shown.len());
        }
    }

    /// The list hasn't come (it's still asked for, or it failed): what it'd have isn't known.
    pub fn waiting(&self) -> bool {
        self.rows.is_empty() && self.load != ListLoad::Loaded
    }

    pub fn set_search(&mut self, text: &str, cx: &mut Context<Self>) {
        self.search.update(cx, |s, cx| s.set_text(text, cx));
        self.searched(cx);
    }

    /// Puts the keys on a row (it scrolls into view).
    pub fn select(&mut self, ix: usize, cx: &mut Context<Self>) {
        if ix < self.shown.len() {
            self.cursor = ix;
            self.list.scroll_to_reveal_item(ix);
            cx.notify();
        }
    }

    /// dd-tasks (VEL-104): opens the workflow named `name`, as a link to it does, its row picked; false: the list hasn't it.
    pub fn open_by_name(&mut self, name: &str, cx: &mut Context<Self>) -> bool {
        let Some(ix) = self.shown.iter().position(|i| self.rows[*i].name == name) else { return false };
        self.open_row(ix, cx);
        self.list.scroll_to_reveal_item(ix);
        self.linked = true;
        true
    }

    /// A row's workflow opened to be looked at: beside the list, or in one column in its place, with the keys.
    fn show_row(&mut self, ix: usize, cx: &mut Context<Self>) {
        self.open_row(ix, cx);
        if self.one && ix < self.shown.len() {
            self.area = Area::Detail;
        }
    }

    /// Back to the list: in one column, on the row of the workflow that was in its place.
    fn back(&mut self, cx: &mut Context<Self>) {
        self.area = Area::List;
        if self.one
            && let Some(ix) = self.open.as_ref().and_then(|o| self.shown.iter().position(|i| self.rows[*i].name == o.name))
        {
            self.cursor = ix;
            self.list.scroll_to_reveal_item(ix);
        }
        cx.notify();
    }

    /// The open workflow's editor, over it (in one column, where Return on its row shows it first).
    fn edit_open(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(w) = self.open.as_ref().and_then(|o| self.rows.iter().find(|w| w.name == o.name)).cloned() else { return false };
        let e = editor::Editor::open(&*self.board.borrow(), &w);
        self.open_editor(e, window, cx);
        true
    }

    /// Whether the workflow shows: beside the list unless there's nothing to open, or in one column in the list's place.
    fn detail_shown(&self) -> bool {
        if self.one { self.area == Area::Detail && self.open.is_some() } else { self.open.is_some() || !self.rows.is_empty() }
    }

    fn list_shown(&self) -> bool {
        !(self.one && self.detail_shown())
    }

    /// The list and the workflow open beside it, in a panel `width` wide; with no room for both, the one `area` says.
    fn columns(&mut self, width: Pixels, cx: &mut Context<Self>) -> AnyElement {
        let width = f32::from(width) / self.rem_px.get();
        self.one = width < LIST + BESIDE;
        if std::mem::take(&mut self.linked) && self.one && self.open.is_some() {
            self.area = Area::Detail;
        }
        let beside = self.detail_shown();
        self.tight = (if beside { LIST } else { width }) < TIGHT;
        let list = self.list_shown().then(|| self.list_pane(beside, cx).into_any_element());
        let detail = beside.then(|| self.detail_pane(cx));
        div().flex().size_full().children(list).children(detail).into_any_element()
    }

    /// Opens a row's workflow beside the list, on Steps.
    pub fn open_row(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(w) = self.shown.get(ix).map(|i| self.rows[*i].clone()) else { return };
        self.cursor = ix;
        if self.open.as_ref().is_none_or(|o| o.name != w.name) {
            self.open = Some(Open::load(&self.board, &w));
            self.scroll.set_offset(gpui::point(px(0.), px(0.)));
        }
        cx.notify();
    }

    pub fn set_page(&mut self, page: Page, cx: &mut Context<Self>) {
        if let Some(o) = self.open.as_mut() {
            o.page = page;
            o.state.pass = None;
            cx.notify();
        }
    }

    /// Picks a run on Runs: the graph lights its path.
    pub fn pick_run(&mut self, ix: usize, cx: &mut Context<Self>) {
        if let Some(o) = self.open.as_mut()
            && ix < o.runs.len()
        {
            o.run = ix;
            o.state.pass = None;
            cx.notify();
        }
    }

    pub fn fold_run_event(&mut self, ix: usize, cx: &mut Context<Self>) {
        if let Some(o) = self.open.as_mut()
            && !o.run_events.remove(&ix)
        {
            o.run_events.insert(ix);
        }
        cx.notify();
    }

    pub fn fold_event(&mut self, ix: usize, cx: &mut Context<Self>) {
        if let Some(o) = self.open.as_mut() {
            o.event = ix.min(o.events.len().saturating_sub(1));
            if !o.events_open.remove(&ix) {
                o.events_open.insert(ix);
            }
        }
        cx.notify();
    }

    /// An event's run, on Runs, picked.
    pub fn show_run_of_event(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(o) = self.open.as_mut() else { return };
        let Some(run) = o.events.get(ix).and_then(|e| o.run_of(e)) else { return };
        o.page = Page::Runs;
        o.run = run;
        cx.notify();
    }

    /// Make's marks on its graph: a waiting draft's (while nothing's been changed since it was read: Swift's
    /// `editor.changed ? nil : editor.graphDiff`) and core's problems with the file. None off Make's graph.
    pub(crate) fn make_marks(&self) -> Option<(Option<&Draft>, &[next_board::workflow_writes::Problem])> {
        let e = self.editor.as_ref().filter(|e| e.graph_up())?;
        let o = self.open.as_ref().filter(|o| o.name == e.name)?;
        let draft = o.draft.as_ref().filter(|_| e.draft_waiting() && !e.changed());
        Some((draft, &e.problems))
    }

    /// A waiting draft's changes as Swift's WorkflowGraphDiffList lists them, when core sent its diff: its summary,
    /// then each node added, changed (and what moved, against the revision that runs) and removed, then each wire
    /// added and removed. None: no diff from core (an older core), so Make shows the file's lines instead.
    pub(crate) fn draft_graph_lines(&self) -> Option<(String, Vec<(Mark, String)>)> {
        let e = self.editor.as_ref().filter(|e| e.accepting_now())?;
        let d = self.open.as_ref().filter(|o| o.name == e.name)?.draft.as_ref()?;
        let node = |n: &graph::Node| format!("node {} ({})", n.id, w::node_name(&n.kind));
        let wire = |x: &graph::Wire| format!("wire {} → {}{}", x.from, x.to, if x.data { "" } else { ", run order" });
        let diff = &d.diff;
        let was = |id: &str| d.was.as_ref().and_then(|g| g.node(id));
        let lines = diff
            .nodes_added
            .iter()
            .map(|n| (Mark::Added, node(n)))
            .chain(diff.nodes_changed.iter().map(|n| (Mark::Changed, format!("{}: {}", node(n), Diff::change(n, was(&n.id))))))
            .chain(diff.nodes_removed.iter().map(|n| (Mark::Removed, node(n))))
            .chain(diff.wires_added.iter().map(|x| (Mark::Added, wire(x))))
            .chain(diff.wires_removed.iter().map(|x| (Mark::Removed, wire(x))))
            .collect();
        Some((diff.summary(), lines))
    }

    /// The graph drawn now and where its nodes sit: on Make with a draft's marks, the draft's with what it removed put
    /// back; else the open workflow's.
    pub(crate) fn drawn(&self) -> Option<(&Graph, &Layout)> {
        if let Some((Some(d), _)) = self.make_marks() {
            return Some((&d.graph, &d.layout));
        }
        let o = self.open.as_ref()?;
        Some((o.graph.as_ref()?, o.layout.as_ref()?))
    }

    /// Where a link the screen opens goes (the window's `open_link`): without one, nothing opens.
    pub fn on_open(&mut self, f: impl Fn(&str, &mut App) + 'static) {
        self.on_open = Some(Rc::new(f));
    }

    /// What a Filter field names, opened by the window, once this frame's work is done.
    pub(crate) fn open_named(&mut self, n: &file::Named, cx: &mut Context<Self>) {
        let link = n.link();
        self.opened = Some(link.clone());
        if let Some(f) = self.on_open.clone() {
            cx.defer(move |cx| f(&link, cx));
        }
        cx.notify();
    }

    pub fn pick_node(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(o) = self.open.as_mut() {
            if o.state.selected.as_deref() == Some(id) {
                o.state.details = !o.state.details;
            } else {
                o.state.selected = Some(id.to_string());
            }
            self.area = Area::Detail;
            cx.notify();
        }
    }

    // ---- keys

    /// A key pressed in the screen. The same rules as the app's: a sequence waits for its next key; the list's keys
    /// (workflows.*) while the list or a page has them, the graph's (graph.*) first while Steps shows the graph; a
    /// letter typed in the list goes to the search. True: it was ours.
    pub fn on_key(&mut self, ks: &gpui::Keystroke, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(stroke) = Stroke::from_gpui(ks) else { return false };
        if self.editor.is_some() {
            return self.editor_key(&stroke, window, cx);
        }
        if self.ask.is_some() {
            // modal, as Swift's alert and sheet: Return says yes, Esc cancels, the rest do nothing
            match stroke.key.as_str() {
                "enter" if stroke.mods == 0 => self.ask_yes(cx),
                "escape" if stroke.mods == 0 => self.ask_no(cx),
                _ => {}
            }
            return true;
        }
        let now = Instant::now();
        if self.area == Area::Search {
            // Esc is the input's (it says `Escaped`, handled once, where the field is made)
            if stroke.key == "down" {
                self.area = Area::List;
                window.focus(&self.focus);
                cx.notify();
                return true;
            }
            return false; // what you type goes on
        }
        let on_graph = self.area == Area::Detail
            && self.open.as_ref().is_some_and(|o| o.graph.is_some() && (o.page == Page::Runs || (o.page == Page::Steps && !o.cards)));
        if stroke.key == "escape" && stroke.mods == 0 && !self.keys.waiting("graph", now) && !self.keys.waiting("workflows", now) {
            if self.area == Area::Detail {
                self.back(cx);
                return true;
            }
            if !self.searched.is_empty() {
                self.set_search("", cx);
                return true;
            }
            return false;
        }
        let mut outcome = Outcome::Pass;
        if on_graph && !self.keys.waiting("workflows", now) {
            outcome = self.keys.feed(&stroke, "graph", false, false, now);
            // on Runs, j/k, the top and bottom, and Return are the runs': the graph keeps h/l and the rest
            if let Outcome::Act(id) = &outcome
                && self.open.as_ref().is_some_and(|o| o.page == Page::Runs)
            {
                let runs = match id.as_str() {
                    "graph.down" => Some("workflows.next"),
                    "graph.up" => Some("workflows.previous"),
                    "graph.first" => Some("workflows.first"),
                    "graph.last" => Some("workflows.last"),
                    "graph.details" => Some("workflows.open"),
                    _ => None,
                };
                if let Some(r) = runs {
                    outcome = Outcome::Act(r.to_string());
                }
            }
            // in one column, h with no step before the picked one goes back to the list, and Return on Steps with none
            // picked is its editor (beside the list, Return on its row is)
            if self.one
                && let Outcome::Act(id) = &outcome
            {
                let picked = self.open.as_ref().and_then(|o| o.state.selected.clone());
                let first = self.drawn().and_then(|(_, l)| l.order().first().cloned());
                let instead = match id.as_str() {
                    "graph.previous" if picked.is_none() || picked == first => Some("workflows.back"),
                    "graph.details" if picked.is_none() => Some("workflows.open"),
                    _ => None,
                };
                if let Some(i) = instead {
                    outcome = Outcome::Act(i.to_string());
                }
            }
        }
        if outcome == Outcome::Pass {
            outcome = self.keys.feed(&stroke, "workflows", false, false, now);
        }
        match outcome {
            Outcome::Hold => {
                self.status = self.keys.pending.as_ref().map(|p| p.steps.iter().map(Stroke::symbol).collect::<Vec<_>>().join(" ")).unwrap_or_default();
                cx.notify();
                true
            }
            Outcome::Act(id) => {
                self.status.clear();
                self.run(&id, window, cx);
                cx.notify();
                true
            }
            Outcome::Pass => {
                // in one column, h on a page with no graph: back to the list
                if self.one && self.area == Area::Detail && stroke.key == "h" && stroke.mods == 0 {
                    self.back(cx);
                    return true;
                }
                // a letter in the list: into the search
                let typed = ks.key_char.clone().unwrap_or_default();
                if self.area == Area::List && stroke.mods & !next_actions::SHIFT == 0 && typed.chars().count() == 1 && typed.chars().all(char::is_alphanumeric) {
                    let text = format!("{}{typed}", self.searched);
                    self.set_search(&text, cx);
                    self.area = Area::Search;
                    window.focus(&self.search.focus_handle(cx));
                    return true;
                }
                false
            }
        }
    }

    /// The keys that work here now, for the window's hints bar (MB-1254).
    pub fn key_hints<'k>(&self, keys: &'k Keys) -> Hints<'k> {
        let h = Hints::new("Workflows", keys);
        if let Some(e) = &self.editor {
            let h = Hints::new("Workflow editor", keys);
            if e.summary.is_some() {
                return h.key(&["enter"], "Save").key(&["escape"], "Back");
            }
            if e.picker.is_some() {
                return h.picker("Choose");
            }
            let make = e.page == editor::Page::Make;
            return h
                .act(&["workflows.save"], "Save")
                .when(make, |h| h.key(&["tab"], "Next field").act(&["workflows.add_step"], "Add a step").act(&["workflows.trigger"], "Trigger"))
                .act(&["workflows.run_test"], "Run a test")
                .act(&["workflows.next_page"], "Next page")
                .when(make, |h| h.act(&["workflows.as_text"], if e.file.is_some() { "As fields" } else { "As text" }))
                .key(&["escape"], "Close");
        }
        if self.ask.is_some() {
            return h.key_said(&["enter"], "Yes").key(&["escape"], "Cancel");
        }
        match self.area {
            Area::Search => h.key(&["down"], "Results").key(&["escape"], if self.searched.is_empty() { "Back" } else { "Clear" }),
            Area::List if self.failed().is_some() => h.act(&["workflows.open"], "Try again"),
            Area::List => h
                .act(&["workflows.next", "workflows.previous"], "Move")
                .when(self.selected().is_some(), |h| {
                    h.act(&["workflows.open"], "Open")
                        .act(&["workflows.toggle"], "On or off")
                        .act(&["workflows.test"], "Test")
                        .act(&["workflows.log"], "Runs")
                })
                .act(&["workflows.new"], "New")
                .act(&["workflows.search"], "Search")
                .when(self.selected().is_some(), |h| h.act_said(&["workflows.delete"], "Delete")),
            Area::Detail => {
                let Some(o) = &self.open else { return h.key(&["escape"], "Back") };
                let h = match o.page {
                    Page::Steps if o.graph.is_some() && !o.cards => Hints::new("Workflow graph", keys)
                        .act(&["graph.next", "graph.previous"], "Move")
                        .act(&["graph.details"], "Details")
                        .act(&["graph.fit"], "Fit")
                        .act(&["graph.all_values"], "All values")
                        .act(&["graph.data_wires"], "Data wires")
                        .act(&["graph.order_wires"], "Order wires"),
                    Page::Steps => Hints::new("Workflow steps", keys),
                    Page::Runs => Hints::new("Workflow runs", keys)
                        .act(&["workflows.next", "workflows.previous"], "Move")
                        .when(!o.runs.is_empty(), |h| h.act(&["workflows.open"], "Unfold or fold"))
                        .when(o.graph.is_some(), |h| h.act(&["graph.next", "graph.previous"], "Node")),
                    Page::Events => Hints::new("Workflow events", keys)
                        .act(&["workflows.next", "workflows.previous"], "Move")
                        .when(!o.events.is_empty(), |h| h.act(&["workflows.open"], "Unfold or fold").act(&["workflows.log"], "Its run")),
                };
                h.act(&["workflows.next_page"], "Next page").key(&["escape"], "Back to the list")
            }
        }
    }

    /// Does one of keys.toml's actions here. False: nothing to do (or not built yet, which the status line says).
    pub fn run(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let in_detail = self.area == Area::Detail;
        // in one column what's open isn't beside the list: its graph, pages and runs are the row's with the keys
        if self.one && !in_detail && matches!(id, "workflows.next_page" | "workflows.graph" | "workflows.log") {
            if self.selected().is_none() {
                return false;
            }
            self.open_row(self.cursor, cx);
        }
        let page = self.open.as_ref().map(|o| o.page);
        let not_yet = |v: &mut Self, what: &str| {
            v.status = format!("{what} comes with the editor, which isn't built yet");
            false
        };
        match id {
            "workflows.reload" => {
                self.reload(cx);
                true
            }
            "workflows.back" => {
                self.back(cx);
                true
            }
            "workflows.search" => {
                self.area = Area::Search;
                window.focus(&self.search.focus_handle(cx));
                true
            }
            "workflows.next_page" => {
                let Some(p) = page else { return false };
                let i = Page::ALL.iter().position(|x| *x == p).unwrap();
                self.set_page(Page::ALL[(i + 1) % 3], cx);
                self.area = Area::Detail;
                true
            }
            "workflows.graph" => {
                let Some(o) = self.open.as_mut() else { return false };
                if o.page == Page::Steps && self.area == Area::Detail {
                    o.cards = !o.cards;
                } else {
                    o.page = Page::Steps;
                    o.cards = false;
                    self.area = Area::Detail;
                }
                true
            }
            "workflows.next" | "workflows.previous" | "workflows.first" | "workflows.last" if in_detail => self.move_in_page(id, cx),
            "workflows.open" if in_detail && self.one && page == Some(Page::Steps) => self.edit_open(window, cx),
            "workflows.open" | "workflows.toggle" if in_detail => self.act_in_page(id == "workflows.open", cx),
            "workflows.log" if in_detail && page == Some(Page::Events) => {
                let at = self.open.as_ref().map(|o| o.event).unwrap_or(0);
                self.show_run_of_event(at, cx);
                true
            }
            "workflows.next" => {
                self.select((self.cursor + 1).min(self.shown.len().saturating_sub(1)), cx);
                true
            }
            "workflows.previous" => {
                self.select(self.cursor.saturating_sub(1), cx);
                true
            }
            "workflows.first" => {
                self.select(0, cx);
                true
            }
            "workflows.last" => {
                self.select(self.shown.len().saturating_sub(1), cx);
                true
            }
            // the list's Try Again, the only thing there to press
            "workflows.open" if self.failed().is_some() => {
                self.retry(cx);
                true
            }
            // in one column: the workflow, in the list's place
            "workflows.open" if self.one => {
                self.show_row(self.cursor, cx);
                self.area == Area::Detail
            }
            "workflows.open" => {
                // Swift's: Return on a row opens its editor, a sheet over the list (its graph stays beside it here)
                self.open_row(self.cursor, cx);
                let Some(w) = self.selected().cloned() else { return false };
                let e = editor::Editor::open(&*self.board.borrow(), &w);
                self.open_editor(e, window, cx);
                true
            }
            "workflows.log" => {
                self.open_row(self.cursor, cx);
                self.set_page(Page::Runs, cx);
                self.area = Area::Detail;
                true
            }
            "workflows.toggle" | "workflows.test" | "workflows.delete" => {
                let Some(w) = self.selected().cloned() else { return false };
                let asked = match id {
                    "workflows.toggle" => ask::Ask::switch(&mut *self.board.borrow_mut(), &w),
                    "workflows.test" => ask::Ask::test(&mut *self.board.borrow_mut(), &w),
                    _ => Ok(ask::Ask::delete(&w)),
                };
                match asked {
                    Ok(a) => self.ask_open(a, cx),
                    Err(e) => {
                        self.status = e;
                        return false;
                    }
                }
                true
            }
            "workflows.new" => {
                self.open_editor(editor::Editor::new_one(), window, cx);
                true
            }
            "workflows.save" | "workflows.run_test" | "workflows.add_step" | "workflows.trigger" | "workflows.as_text"
            | "workflows.switch_file" | "workflows.reject" => not_yet(self, "That, outside a workflow's editor,"),
            _ if id.starts_with("graph.") => self.graph_key(id),
            _ => false,
        }
    }

    fn graph_key(&mut self, id: &str) -> bool {
        // the graph drawn: on Make, a draft's with what it removed
        let Some(layout) = self.drawn().map(|(_, l)| l.clone()) else { return false };
        let layout = &layout;
        let Some(o) = self.open.as_mut() else { return false };
        let s = &mut o.state;
        match id {
            "graph.next" => s.go(Move::Next, layout),
            "graph.previous" => s.go(Move::Previous, layout),
            "graph.down" => s.go(Move::Down, layout),
            "graph.up" => s.go(Move::Up, layout),
            "graph.first" => s.go(Move::First, layout),
            "graph.last" => s.go(Move::Last, layout),
            "graph.details" => s.details = !s.details,
            "graph.order_wires" => s.show_order = !s.show_order,
            "graph.data_wires" => s.show_data = !s.show_data,
            "graph.all_values" => s.all_values = !s.all_values,
            "graph.fit" => s.zoomed = !s.zoomed,
            "graph.next_pass" | "graph.previous_pass" => {
                let passes = match (o.page, o.graph.as_ref(), o.traces.get(o.run)) {
                    (Page::Runs, Some(g), Some(t)) => t.passes(g),
                    _ => 0,
                };
                s.step(if id == "graph.next_pass" { 1 } else { -1 }, passes);
            }
            _ => return false,
        }
        if matches!(id, "graph.next" | "graph.previous" | "graph.down" | "graph.up" | "graph.first" | "graph.last") {
            self.reveal_selected();
        }
        true
    }

    /// j/k (and the top and bottom) on Runs and Events.
    fn move_in_page(&mut self, id: &str, cx: &mut Context<Self>) -> bool {
        let Some(o) = self.open.as_mut() else { return false };
        let (at, n) = match o.page {
            Page::Runs => (o.run, o.runs.len()),
            Page::Events => (o.event, o.events.len()),
            Page::Steps => return false,
        };
        if n == 0 {
            return false;
        }
        let to = match id {
            "workflows.next" => (at + 1).min(n - 1),
            "workflows.previous" => at.saturating_sub(1),
            "workflows.first" => 0,
            _ => n - 1,
        };
        match o.page {
            Page::Runs => self.pick_run(to, cx),
            _ => o.event = to,
        }
        true
    }

    /// Return or Space on Runs and Events: its event unfolded or folded.
    fn act_in_page(&mut self, _open: bool, cx: &mut Context<Self>) -> bool {
        let Some(o) = self.open.as_ref() else { return false };
        match o.page {
            Page::Runs if !o.runs.is_empty() => self.fold_run_event(o.run, cx),
            Page::Events if !o.events.is_empty() => self.fold_event(o.event, cx),
            _ => return false,
        }
        true
    }

    /// The picked node in view, at full size: scroll the canvas so it's in the middle.
    fn reveal_selected(&mut self) {
        let Some(o) = self.open.as_ref() else { return };
        let (Some((_, layout)), Some(sel)) = (self.drawn(), o.state.selected.as_ref()) else { return };
        let Some(p) = layout.placed.get(sel) else { return };
        let Some(view) = self.canvas_px.get() else { return };
        let rem = self.rem_px.get();
        let scale = rem / 16.;
        let x = (p.frame.x + p.frame.w / 2.) * scale - f32::from(view.size.width) / 2.;
        let y = (p.frame.y + p.frame.h / 2.) * scale - f32::from(view.size.height) / 2.;
        let max_x = (layout.size.0 * scale - f32::from(view.size.width)).max(0.);
        let max_y = (layout.size.1 * scale - f32::from(view.size.height)).max(0.);
        self.scroll.set_offset(gpui::point(px(-x.clamp(0., max_x)), px(-y.clamp(0., max_y))));
    }
}

impl Focusable for WorkflowsView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

// ---- drawing

pub(crate) fn tone(p: &Palette, s: Option<State>) -> Rgba {
    match s {
        Some(State::STATE_FAILED) => p.alert,
        Some(State::STATE_DONE) => p.done,
        Some(State::STATE_WAITING | State::STATE_RUNNING | State::STATE_QUEUED) => p.warm,
        _ => p.dim,
    }
}

/// A run's or a step's mark (WorkflowSheet.swift:1427): xmark, checkmark, else clock.
fn state_symbol(s: Option<State>) -> &'static str {
    match s {
        Some(State::STATE_FAILED) => "xmark",
        Some(State::STATE_DONE) => "checkmark",
        _ => "clock",
    }
}

impl WorkflowsView {
    fn row(&self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let Some(wf) = self.shown.get(ix).map(|i| &self.rows[*i]) else { return div().into_any_element() };
        let p = palette(cx).clone();
        let on = ix == self.cursor;
        // the one open beside the list; in one column none is, so the one with the keys
        let open = if self.one { on } else { self.open.as_ref().is_some_and(|o| o.name == wf.name) };
        let tight = self.tight;
        let kind = w::trigger(wf);
        let last = w::last_state(wf);
        // WorkflowChip (RefLink.swift:342-361, WorkflowLinks.swift:30-65): the workflow's glyph, title and state word
        // on a capsule of its tint (on green, off grey), then a draft's pencil and the last run's mark
        let tint = pill_color(if wf.on { "open" } else { "off" }, &p);
        let run_mark = match last {
            Some(State::STATE_DONE) => Some(("checkmark", "open")),
            Some(State::STATE_FAILED) => Some(("xmark", "closed")),
            Some(State::STATE_QUEUED | State::STATE_RUNNING) => Some(("progress.indicator", "pending")),
            Some(State::STATE_WAITING) => Some(("hourglass", "pending")),
            _ => None,
        };
        // it shrinks to its row, its title cut short, rather than run under the switch
        let chip = div()
            .flex()
            .min_w_0()
            .overflow_hidden()
            .items_center()
            .gap(pt(Space::XS))
            .px(pt(Space::S))
            .py(pt(2.))
            .rounded_full()
            .bg(alpha(tint, 0.16))
            .border_1()
            .border_color(alpha(tint, 0.35))
            .text_color(tint)
            .child(icon("arrow.triangle.branch").size(TypeStyle::Callout.size()).weight(FontWeight::SEMIBOLD).color(tint))
            .child(div().min_w_0().typed(TypeStyle::Body, &p).font_weight(FontWeight::MEDIUM).truncate().child(w::name(&wf.title)))
            .child(div().flex_none().typed(TypeStyle::Caption, &p).font_weight(FontWeight::SEMIBOLD).text_color(alpha(tint, 0.8)).child(if wf.on { "on" } else { "off" }))
            .when(w::draft_waiting(wf), |d| {
                d.child(icon("pencil").size(TypeStyle::Caption.size()).weight(FontWeight::BOLD).color(pill_color("pending", &p)))
            })
            .children(run_mark.map(|(m, t)| icon(m).size(TypeStyle::Caption.size()).weight(FontWeight::BOLD).color(pill_color(t, &p))));
        let chip = div().flex().min_w_0().child(chip);
        let about = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .gap(pt(2.));
        // a narrow list's chip has a line of its own, over the rest
        let (over, about) = if tight { (Some(chip.w_full()), about) } else { (None, about.child(chip)) };
        let about = about
            .child(
                div()
                    .flex()
                    .min_w_0()
                    .gap(pt(Space::XS))
                    .typed(TypeStyle::Callout, &p)
                    .font_weight(FontWeight::NORMAL)
                    .text_color(p.dim)
                    .child(div().min_w_0().truncate().child(w::trigger_name(kind)))
                    .when(w::draft_waiting(wf), |d| {
                        d.child(div().flex_none().child("·")).child(div().min_w_0().truncate().text_color(p.warm).font_weight(FontWeight::MEDIUM).child("draft waiting"))
                    }),
            )
            .child(
                div()
                    .typed(TypeStyle::Callout, &p)
                    .font_weight(FontWeight::NORMAL)
                    .truncate()
                    .text_color(if last == Some(State::STATE_FAILED) { p.alert } else { p.dim })
                    .child(w::last_run(wf, self.now)),
            );
        let trigger = (!tight).then(|| {
            div()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(pt(28.))
                .rounded(pt(Radius::CONTROL))
                .bg(alpha(p.quaternary, 0.5))
                .child(icon(w::trigger_symbol(kind)).color(if wf.on { p.accent } else { p.dim }))
        });
        // the system's switch in the accent, On or Off under it in caption medium (WorkflowsList.swift:205-218): whole,
        // however narrow the list
        let switch = div()
            .flex()
            .flex_none()
            .flex_col()
            .items_center()
            .gap(pt(2.))
            // the Mac's switch as it draws in a list row: 54 by 24, its knob a 31 by 19 capsule
            .child(
                div()
                    .relative()
                    .flex()
                    .items_center()
                    .w(pt(54.))
                    .h(pt(24.))
                    .px(pt(2.5))
                    .rounded_full()
                    .bg(if wf.on { p.accent } else { alpha(p.quaternary, 2.) })
                    .when(wf.on, |d| d.justify_end())
                    .child(track(&self.rects, A_SWITCH + ix as u64))
                    .child(div().w(pt(31.)).h(pt(19.)).rounded_full().bg(gpui::white())),
            )
            .child(div().typed(TypeStyle::Caption, &p).text_color(p.dim).child(if wf.on { "On" } else { "Off" }));
        // a row: 16 across, 12 up and down; the one picked in the accent's tint with a 3 pt bar of it at its start
        // (WorkflowsList.swift:154-166)
        div()
            .id(("workflow-row", ix))
            .relative()
            .w_full()
            .flex()
            .flex_col()
            .gap(pt(Space::XS))
            .px(pt(if tight { Space::M } else { Space::L }))
            .py(pt(Space::M))
            .border_b_1()
            .border_color(p.edge)
            .cursor_pointer()
            .when(open, |d| d.bg(alpha(p.accent, Fill::CHIP)))
            .when(open || (on && self.area == Area::List), |d| {
                d.child(div().absolute().left_0().top_0().bottom_0().w(pt(3.)).bg(p.accent))
            })
            .child(track(&self.rects, A_ROW + ix as u64))
            .children(over)
            .child(div().w_full().flex().gap(pt(if tight { Space::S } else { Space::M })).items_center().children(trigger).child(about).child(switch))
            .on_click(cx.listener(move |v, _, window, cx| {
                v.area = Area::List;
                window.focus(&v.focus);
                v.show_row(ix, cx);
            }))
            .into_any_element()
    }

    /// The list: beside the workflow at its own width, else as wide as the panel.
    fn list_pane(&mut self, beside: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = palette(cx).clone();
        let tight = self.tight;
        let me = cx.entity();
        // the window's hints bar says the list's keys while it shows (MB-1254)
        let bar = self.board.borrow().look_config().hints;
        // WorkflowsList.swift:274-278's line, a bare letter as typed ("j", "d d"): r opens what Next calls Runs (Swift's Log)
        let hints = {
            let k = |id: &str| {
                let s = self.keys.keys(id).first().map(|t| t.symbol()).unwrap_or_default();
                s.split(' ')
                    .map(|t| if t.len() == 1 && t.chars().all(|c| c.is_ascii_uppercase()) { t.to_ascii_lowercase() } else { t.to_string() })
                    .collect::<Vec<_>>()
                    .join(" ")
            };
            format!(
                "{}/{} Move · {} On/Off · {} Open · {} Make one · {} Test · {} Runs · {} Search · {} Delete",
                k("workflows.next"),
                k("workflows.previous"),
                k("workflows.toggle"),
                k("workflows.open"),
                k("workflows.new"),
                k("workflows.test"),
                k("workflows.log"),
                k("workflows.search"),
                k("workflows.delete"),
            )
        };
        // how many there are, once core has said (not "0 workflows" while it hasn't)
        let known = !self.rows.is_empty() || self.load == ListLoad::Loaded;
        let summary = known.then(|| div().w_full().typed(TypeStyle::Callout, &p).font_weight(FontWeight::NORMAL).text_color(p.dim).child(w::summary(&self.rows)));
        let empty = self.shown.is_empty();
        let stale = match &self.load {
            ListLoad::Failed { why, offline } if !self.rows.is_empty() => {
                let on_retry = cx.listener(|v, _, _, cx| v.retry(cx));
                Some(next_ui::load::stale_banner("workflows-stale-retry", why, *offline, &p, on_retry))
            }
            _ => None,
        };
        let unread = self.unread(&p, cx);
        div()
            .relative()
            .flex()
            .flex_col()
            .min_w_0()
            .when(beside, |d| d.w(rems(LIST)).flex_none().border_r_1().border_color(p.edge))
            .when(!beside, |d| d.flex_1())
            .h_full()
            .child(track(&self.rects, A_LIST))
            .child(
                // the page's top (WorkflowsList.swift:70-112), its title the panel's bar's: the summary in callout, the
                // search, 16 round
                div()
                    .flex()
                    .flex_col()
                    .gap(pt(Space::S))
                    .p(pt(Space::L))
                    .border_b_1()
                    .border_color(p.edge)
                    .flex_none()
                    .w_full()
                    .children(summary)
                    // "Make a workflow" (the ink button: the highlight, the sky's colour on it), its + alone in a narrow
                    // list, and the search beside it, or under it when there's no room: a field filled with the
                    // quaternary, the accent's edge while you type (WorkflowsList.swift:77-106)
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(pt(Space::S))
                            .child(
                                div()
                                    .id("workflows-make")
                                    .relative()
                                    .flex()
                                    .flex_none()
                                    .items_center()
                                    .gap(pt(6.))
                                    .px(pt(Space::M))
                                    .py(pt(3.))
                                    .rounded(pt(Radius::CHIP))
                                    .bg(p.highlight)
                                    .text_color(p.top)
                                    .typed(TypeStyle::Body, &p)
                                    .font_weight(FontWeight::MEDIUM)
                                    .cursor_pointer()
                                    .child(track(&self.rects, A_MAKE))
                                    .child(icon("plus").size(TypeStyle::Body.size()).weight(FontWeight::MEDIUM).color(p.top))
                                    .when(!tight, |d| d.child("Make a workflow"))
                                    .on_click(cx.listener(|v, _, window, cx| {
                                        v.run("workflows.new", window, cx);
                                        cx.notify();
                                    })),
                            )
                            .child(
                                div()
                                    .relative()
                                    .flex_1()
                                    .min_w(rems(6.5))
                                    .px(pt(6.))
                                    .py(pt(3.))
                                    .rounded(pt(Radius::CHIP))
                                    .bg(p.quaternary)
                                    .border_1()
                                    .border_color(if self.area == Area::Search { p.accent } else { alpha(p.accent, 0.) })
                                    .child(track(&self.rects, A_SEARCH))
                                    .child(self.search.clone()),
                            ),
                    ),
            )
            .children(stale)
            // still coming, or why it didn't
            .children(unread)
            // none yet: the glyph in largeTitle, the words in headline, what a workflow is in callout, centred, 24 round
            .when(known && self.rows.is_empty(), |d| {
                d.child(
                    div()
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap(pt(Space::S))
                        .p(pt(if tight { Space::M } else { Space::XL }))
                        .text_center()
                        .child(icon("arrow.triangle.branch").size(TypeStyle::LargeTitle.size()).color(p.faint))
                        .child(div().w_full().typed(TypeStyle::Headline, &p).child("No workflows yet"))
                        .child(
                            div().w_full().typed(TypeStyle::Callout, &p).font_weight(FontWeight::NORMAL).text_color(p.dim).child(
                                "A workflow is a trigger, then saved steps: a webhook, a canary, a schedule or a board event, then posts, wakes, panels and asks.",
                            ),
                        ),
                )
            })
            .when(empty && !self.rows.is_empty(), |d| {
                d.child(div().p(pt(Space::L)).typed(TypeStyle::Callout, &p).font_weight(FontWeight::NORMAL).text_color(p.dim).child("None found"))
            })
            .child(list(self.list.clone(), move |ix, _, cx| me.update(cx, |v, cx| v.row(ix, cx))).flex_1().w_full())
            .children((!bar).then(|| 
                div()
                    .relative()
                    .flex_none()
                    .w_full()
                    .px(pt(if tight { Space::M } else { Space::L }))
                    .py(pt(6.))
                    .border_t_1()
                    .border_color(p.edge)
                    .typed(TypeStyle::Caption, &p)
                    .font_weight(FontWeight::NORMAL)
                    .text_color(p.dim)
                    .child(track(&self.rects, A_FOOT))
                    .child(hints)
            ))
    }

    /// Why there's nothing to list: the load that failed, when none is here from before.
    fn failed(&self) -> Option<next_ui::load::LoadFailure> {
        match &self.load {
            ListLoad::Failed { why, offline } if self.rows.is_empty() => Some(next_ui::load::LoadFailure::of(why, *offline)),
            _ => None,
        }
    }

    /// In the list's place while there's nothing to list and core hasn't said there's none: "Loading…", or LoadFailedView's
    /// symbol, title and words (LoadStates.swift:173) and Try Again.
    fn unread(&self, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.rows.is_empty() || self.load == ListLoad::Loaded {
            return None;
        }
        let pad = if self.tight { Space::M } else { Space::XL };
        let col = div().relative().w_full().flex().flex_col().items_center().gap(pt(Space::S)).p(pt(pad)).text_center().child(track(&self.rects, A_LOAD));
        let Some(f) = self.failed() else {
            return Some(col.typed(TypeStyle::Callout, p).font_weight(FontWeight::NORMAL).text_color(p.dim).child("Loading…").into_any_element());
        };
        Some(
            col.child(icon(f.icon()).size(TypeStyle::LargeTitle.size()).color(p.faint))
                .child(div().w_full().typed(TypeStyle::Headline, p).child(f.title()))
                .child(div().w_full().typed(TypeStyle::Callout, p).font_weight(FontWeight::NORMAL).text_color(p.dim).child(load_words(&f)))
                .child(
                    div()
                        .id("workflows-retry")
                        .relative()
                        .mt(pt(Space::XS))
                        .px(pt(Space::M))
                        .py(pt(3.))
                        .rounded(pt(Radius::CHIP))
                        .bg(p.highlight)
                        .typed(TypeStyle::Body, p)
                        .text_color(p.top)
                        .cursor_pointer()
                        .child(track(&self.rects, A_RETRY))
                        .child(next_board::agent_profiles::TRY_AGAIN)
                        .on_click(cx.listener(|v, _, _, cx| v.retry(cx))),
                )
                .into_any_element(),
        )
    }

    fn detail_pane(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx).clone();
        let Some(o) = self.open.as_ref() else {
            return div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .typed(TypeStyle::Callout, &p)
                .font_weight(FontWeight::NORMAL)
                .text_color(p.dim)
                .child("No workflow open")
                .into_any_element();
        };
        let page = o.page;
        let title = w::name(&o.workflow.title);
        let subtitle = o.subtitle();
        let counts = [None, Some(o.runs.len()), Some(o.events.len())];
        // the pages as a segmented control (WorkflowSheet.swift:105-110): the picked segment raised on the track
        let tabs = div().flex().flex_wrap().max_w_full().gap(pt(2.)).p(pt(2.)).rounded(pt(Radius::CONTROL)).bg(alpha(p.quaternary, 0.6)).children(Page::ALL.iter().enumerate().map(|(i, pg)| {
            let on = *pg == page;
            let pg = *pg;
            let label = match counts[i] {
                Some(n) => format!("{} {n}", pg.word()),
                None => pg.word().to_string(),
            };
            div()
                .id(("workflow-tab", i))
                .relative()
                .px(pt(Space::M))
                .py(pt(2.))
                .rounded(pt(Radius::CHIP))
                .typed(TypeStyle::Callout, &p)
                .cursor_pointer()
                .when(on, |d| d.bg(p.surface).shadow_sm())
                .when(!on, |d| d.font_weight(FontWeight::NORMAL).text_color(p.dim))
                .child(track(&self.rects, A_TAB + i as u64))
                .child(label)
                .on_click(cx.listener(move |v, _, _, cx| {
                    v.area = Area::Detail;
                    v.set_page(pg, cx);
                }))
        }));
        // one column: back to the list, before its name (the Files panel's Up)
        let back = self.one.then(|| {
            div()
                .id("workflow-back")
                .relative()
                .flex_none()
                .px(pt(Space::XS))
                .py(pt(2.))
                .rounded(pt(Radius::CHIP))
                .cursor_pointer()
                .child(track(&self.rects, A_BACK))
                .child(icon("chevron.left").size(TypeStyle::Title3.size()).weight(FontWeight::MEDIUM).color(p.chrome))
                .on_click(cx.listener(|v, _, window, cx| {
                    window.focus(&v.focus);
                    v.back(cx);
                }))
        });
        let name = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .gap(pt(2.))
            .child(div().typed(TypeStyle::Title3, &p).truncate().child(title))
            .child(div().typed(TypeStyle::Callout, &p).font_weight(FontWeight::NORMAL).text_color(p.dim).truncate().child(subtitle));
        let header = div()
            .flex_none()
            .w_full()
            .flex()
            // its pages under its name when there's no room beside it
            .flex_wrap()
            .items_center()
            .gap(pt(Space::M))
            .px(pt(Space::L))
            .py(pt(Space::M))
            .border_b_1()
            .border_color(p.edge)
            // the sheet's top (WorkflowSheet.swift:87-104): its title in title3 semibold, what it is in callout
            .child(div().flex().flex_1().min_w(rems(6.5)).items_center().gap(pt(Space::XS)).children(back).child(name))
            .child(tabs);
        let body = match page {
            Page::Steps => self.steps_page(cx),
            Page::Runs => self.runs_page(cx),
            Page::Events => self.events_page(cx),
        };
        div()
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .h_full()
            .when(self.area == Area::Detail && !self.one, |d| d.border_t_2().border_color(p.accent))
            .child(track(&self.rects, A_DETAIL))
            .child(header)
            .child(body)
            .into_any_element()
    }

    fn steps_page(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx).clone();
        let o = self.open.as_ref().unwrap();
        if o.graph.is_none() {
            return div()
                .p(rems(1.))
                .text_color(p.dim)
                .child("The board sent no graph for it: its file didn't parse, or it isn't in the fixture.")
                .into_any_element();
        }
        if o.cards {
            return self.step_cards(cx);
        }
        // one canvas at a time: the editor's Make has it
        if self.editor_graph_up() {
            return div().p(rems(1.)).text_color(p.dim).child("The graph is in the editor's Make.").into_any_element();
        }
        let switches = self.graph_switches(cx);
        let canvas = self.graph_canvas(None, cx);
        let details = self.node_details(cx);
        div().flex().flex_col().flex_1().min_h_0().child(switches).child(canvas).children(details).into_any_element()
    }

    /// The step cards: each node in run order, its literals, and what runs it.
    fn step_cards(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx).clone();
        let o = self.open.as_ref().unwrap();
        let (Some(g), Some(layout)) = (o.graph.as_ref(), o.layout.as_ref()) else { return div().into_any_element() };
        let sel = o.state.selected.clone();
        let cards: Vec<AnyElement> = layout
            .order()
            .iter()
            .enumerate()
            .filter_map(|(i, id)| g.node(id).map(|n| (i, n.clone())))
            .map(|(i, n)| {
                let after: Vec<String> = g.wires.iter().filter(|x| !x.data && x.to_node() == n.id).map(|x| x.from.clone()).collect();
                let on = sel.as_deref() == Some(n.id.as_str());
                let id = n.id.clone();
                div()
                    .id(("workflow-step", i))
                    .relative()
                    .flex()
                    .flex_col()
                    .gap(rems(0.25))
                    .p(rems(0.75))
                    .rounded(rems(0.5))
                    .border_1()
                    .border_color(if on { p.accent } else { p.edge })
                    .bg(p.surface)
                    .child(track(&self.rects, A_STEP + i as u64))
                    .child(
                        div()
                            .flex()
                            .gap(rems(0.5))
                            .items_baseline()
                            .child(icon(w::node_symbol(&n.kind)).size(TypeStyle::Callout.size()).color(p.accent))
                            .child(div().font_weight(FontWeight::SEMIBOLD).child(n.id.clone()))
                            .child(div().typed(TypeStyle::Subheadline, &p).text_color(p.dim).child(w::node_name(&n.kind)))
                            .when(!after.is_empty(), |d| d.child(div().flex_1()).child(div().typed(TypeStyle::Caption, &p).text_color(p.dim).child(format!("after {}", after.join(", "))))),
                    )
                    .children(n.with.iter().map(|(k, v)| {
                        let text = match v {
                            serde_json::Value::String(s) => w::step_line(s),
                            other => w::value(other, w::STEP_SHOWN),
                        };
                        div().flex().flex_wrap().gap(rems(0.5)).typed(TypeStyle::Subheadline, &p).child(div().flex_none().w(rems(7.)).max_w_full().text_color(p.dim).truncate().child(k.clone())).child(div().flex_1().min_w(rems(5.)).child(text))
                    }))
                    .on_click(cx.listener(move |v, _, _, cx| v.pick_node(&id, cx)))
                    .into_any_element()
            })
            .collect();
        div().id("workflow-steps").flex().flex_col().gap(rems(0.5)).p(rems(1.)).flex_1().overflow_y_scroll().children(cards).into_any_element()
    }

    fn graph_switches(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx).clone();
        let o = self.open.as_ref().unwrap();
        let s = &o.state;
        let chip = |id: &'static str, label: String, on: bool, key: &str| {
            let key = key.to_string();
            div()
                .id(id)
                .px(rems(0.5))
                .py(rems(0.125))
                .rounded(rems(0.5))
                .typed(TypeStyle::Caption, &p)
                .cursor_pointer()
                .when(on, |d| d.bg(p.surface).border_1().border_color(p.accent))
                .when(!on, |d| d.border_1().border_color(p.edge).text_color(p.dim))
                .child(label)
                .on_click(cx.listener(move |v, _, _, cx| {
                    v.graph_key(&key);
                    cx.notify();
                }))
        };
        let passes = match (o.page, o.graph.as_ref(), o.traces.get(o.run)) {
            (Page::Runs, Some(g), Some(t)) => t.passes(g),
            _ => 0,
        };
        let traced = o.trace().is_some();
        let k = |id: &str| self.keys.keys(id).first().map(|t| t.symbol()).unwrap_or_default();
        div()
            .flex()
            .flex_wrap()
            .gap(rems(0.375))
            .items_center()
            .px(rems(1.))
            .py(rems(0.375))
            .child(chip("graph-order", format!("Run order {}", k("graph.order_wires")), s.show_order, "graph.order_wires"))
            .child(chip("graph-data", format!("Data {}", k("graph.data_wires")), s.show_data, "graph.data_wires"))
            .when(traced, |d| d.child(chip("graph-values", format!("All values {}", k("graph.all_values")), s.all_values, "graph.all_values")))
            .child(chip("graph-fit", if s.zoomed { format!("Fit {}", k("graph.fit")) } else { format!("Full size {}", k("graph.fit")) }, false, "graph.fit"))
            .when(passes > 1, |d| d.child(div().typed(TypeStyle::Caption, &p).text_color(p.dim).child(format!("time {} of {passes} · [ ]", s.pass.unwrap_or(passes)))))
            .child(div().flex_1())
            .child(div().min_w_0().typed(TypeStyle::Caption, &p).text_color(p.dim).child("solid: what runs next · dashed: where a value comes from"))
            .into_any_element()
    }

    /// The picked node's ports: each one's type, what fills it, and in a run what it carried.
    fn node_details(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = palette(cx).clone();
        let o = self.open.as_ref()?;
        let (g, sel) = (self.drawn()?.0, o.state.selected.as_ref()?);
        if !o.state.details {
            return None;
        }
        let n = g.node(sel)?;
        // on Make: what the draft did to it, and core's problems with it, each with its fix (Swift's node details)
        let (draft, problems) = self.make_marks().unwrap_or((None, &[]));
        let mark = draft.and_then(|d| d.diff.node_mark(&n.id).map(|m| (m, d)));
        let mark_line = mark.map(|(m, d)| {
            let words = match m {
                Mark::Changed => format!("Changed in the draft: {}", Diff::change(n, d.was.as_ref().and_then(|g| g.node(&n.id)))),
                Mark::Added => "Added in the draft".into(),
                Mark::Removed => "Removed in the draft: the revision that runs has it".into(),
            };
            let hue = canvas::mark_hue(&p, m);
            div().flex().gap(rems(0.5)).typed(TypeStyle::Caption, &p).child(canvas::mark_badge(&p, m, rems(1.))).child(div().text_color(hue).child(words)).into_any_element()
        });
        let problem_lines: Vec<AnyElement> = problems
            .iter()
            .filter(|pr| At::of(pr.at.as_deref().unwrap_or("")).names_node(&n.id))
            .map(|pr| {
                let fix = pr.fix.clone().filter(|f| !f.is_empty()).map(|f| format!(" {f}")).unwrap_or_default();
                div()
                    .flex()
                    .gap(rems(0.5))
                    .typed(TypeStyle::Caption, &p)
                    .child(div().flex_none().text_color(if pr.warning { p.warm } else { p.alert }).child(if pr.warning { "⚠" } else { "!" }))
                    .child(div().flex_1().child(format!("{}{fix}", pr.message)))
                    .into_any_element()
            })
            .collect();
        let trace = o.trace();
        let ports = o.kinds.ports(n, g);
        let rows: Vec<AnyElement> = ports
            .iter()
            .map(|port| {
                let fill = if port.out {
                    let carried = trace.and_then(|t| {
                        g.wires.iter().filter(|x| x.from_node() == n.id && x.from_port() == port.name).find_map(|x| t.value(x, o.state.pass)).and_then(|c| c.value.clone())
                    });
                    carried.map(|v| format!("gave {}", w::value(&v, 60))).unwrap_or_default()
                } else if let Some(v) = n.with.get(&port.name) {
                    match v {
                        serde_json::Value::String(s) => w::step_line(s),
                        other => w::value(other, 80),
                    }
                } else {
                    let from: Vec<String> = g.wires.iter().filter(|x| x.to_node() == n.id && x.to_port() == port.name).map(|x| x.from.clone()).collect();
                    if from.is_empty() { String::new() } else { format!("from {}", from.join(", ")) }
                };
                div()
                    .flex()
                    .flex_wrap()
                    .gap(rems(0.5))
                    .typed(TypeStyle::Caption, &p)
                    .child(div().flex_none().w(rems(1.)).text_color(p.dim).child(if port.out { "→" } else { "←" }))
                    .child(div().flex_none().w(rems(7.)).truncate().text_color(if port.unknown { p.alert } else { p.text }).child(port.name.clone()))
                    .child(div().flex_none().w(rems(4.)).text_color(p.dim).child(if port.order { "run order".to_string() } else { port.ty.clone() }))
                    .child(div().flex_1().min_w(rems(5.)).truncate().child(fill))
                    .into_any_element()
            })
            .collect();
        let outcome = trace.and_then(|t| t.outcome(&n.id, o.state.pass)).map(|x| format!(" · {x}")).unwrap_or_default();
        Some(
            div()
                .id("workflow-node-details")
                .flex()
                .flex_col()
                .gap(rems(0.125))
                .max_h(rems(14.))
                .overflow_y_scroll()
                .px(rems(1.))
                .py(rems(0.5))
                .border_t_1()
                .border_color(p.edge)
                .child(
                    div()
                        .flex()
                        .gap(rems(0.5))
                        .child(div().font_weight(FontWeight::SEMIBOLD).child(n.id.clone()))
                        .child(div().text_color(p.dim).child(format!("{}{outcome}", w::node_name(&n.kind))))
                        .child(div().flex_1().typed(TypeStyle::Caption, &p).text_color(p.dim).truncate().child(o.kinds.help(&n.kind).to_string())),
                )
                .children(mark_line)
                .children(problem_lines)
                .children(rows)
                .into_any_element(),
        )
    }

    fn runs_page(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx).clone();
        let o = self.open.as_ref().unwrap();
        let summary = o.runs_summary();
        let unmatched = o.unmatched();
        let events = o.events.len();
        let has_graph = o.graph.is_some() && o.trace().is_some() && !self.editor_graph_up();
        let run_title = o.runs.get(o.run).and_then(|r| r.started_at.as_option()).map(|t| format!("Run {} on the graph", w::when(t.seconds, self.now)));
        let cards: Vec<AnyElement> = (0..o.runs.len()).map(|i| self.run_card(i, cx)).collect();
        let empty = cards.is_empty();
        let switches = has_graph.then(|| self.graph_switches(cx));
        let canvas = has_graph.then(|| self.graph_canvas(Some(rems(16.)), cx));
        let details = if has_graph { self.node_details(cx) } else { None };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(div().px(rems(1.)).pt(rems(0.5)).typed(TypeStyle::Subheadline, &p).text_color(p.dim).child(summary))
            .when_some(run_title.filter(|_| has_graph), |d, t| d.child(div().px(rems(1.)).pt(rems(0.25)).font_weight(FontWeight::SEMIBOLD).child(t)))
            .children(switches)
            .children(canvas)
            .children(details)
            .child(
                div()
                    .id("workflow-runs")
                    .flex()
                    .flex_col()
                    .gap(rems(0.5))
                    .p(rems(1.))
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .when(empty, |d| d.child(div().text_color(p.dim).child("No runs yet.")))
                    .children(cards)
                    .when(unmatched > 0, |d| d.child(div().typed(TypeStyle::Subheadline, &p).text_color(p.dim).child(format!("{unmatched} of the last {events} events didn't match the filter")))),
            )
            .into_any_element()
    }

    fn run_card(&self, i: usize, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx).clone();
        let o = self.open.as_ref().unwrap();
        let r = &o.runs[i];
        let st = r.state.as_known();
        let picked = i == o.run;
        let open = o.run_events.contains(&i);
        let started = r.started_at.as_option().map(|t| w::when(t.seconds, self.now)).unwrap_or_default();
        let waiting = r.waiting.as_option().map(|wt| {
            let until = wt.until.as_option().map(|t| format!(" until {}", w::when(t.seconds, self.now))).unwrap_or_default();
            let on = match &wt.on {
                Some(next_board::pb::__buffa::oneof::workflow_run::wait::On::Ask(post)) => format!(" (the ask in post {})", post.id),
                Some(next_board::pb::__buffa::oneof::workflow_run::wait::On::Reply(post)) => format!(" (a reply to post {})", post.id),
                None => String::new(),
            };
            format!("· waiting on {}{on}{until}", wt.step)
        });
        let failed_step = r.log.iter().any(|l| l.error.is_some());
        let lines: Vec<AnyElement> = r
            .log
            .iter()
            .map(|l| {
                let bad = l.error.is_some();
                let what = l.error.clone().or_else(|| l.did.clone()).unwrap_or_default();
                let skipped = !bad && what.starts_with("skipped");
                div()
                    .flex()
                    .flex_wrap()
                    .gap(rems(0.5))
                    .typed(TypeStyle::Subheadline, &p)
                    .when(skipped, |d| d.text_color(p.dim))
                    .child(div().flex_none().w(rems(0.75)).text_color(if bad { p.alert } else if skipped { p.dim } else { p.done }).child(if bad { "✗" } else if skipped { "–" } else { "✓" }))
                    .child(div().flex_none().w(rems(7.)).max_w_full().truncate().mono(TypeStyle::Caption).text_color(p.dim).child(l.step.clone()))
                    .child(div().flex_1().min_w(rems(5.)).when(bad, |d| d.text_color(p.alert)).child(w::step_line(&what)))
                    .child(div().flex_none().mono(TypeStyle::Caption).text_color(p.dim).child(l.at.as_option().map(|t| w::clock(t.seconds)).unwrap_or_default()))
                    .into_any_element()
            })
            .collect();
        let event = r.event.as_option().map(w::json).unwrap_or(serde_json::Value::Null);
        div()
            .id(("workflow-run", i))
            .relative()
            .flex()
            .flex_col()
            .gap(rems(0.25))
            .p(rems(0.75))
            .rounded(rems(0.5))
            .bg(p.surface)
            .border_1()
            .border_color(if picked { p.accent } else { p.edge })
            .when(st == Some(State::STATE_FAILED), |d| d.border_l_2().border_color(if picked { p.accent } else { p.alert }))
            .cursor_pointer()
            .child(track(&self.rects, A_RUN + i as u64))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(rems(0.5))
                    .items_baseline()
                    .child(icon(state_symbol(st)).size(TypeStyle::Caption.size()).weight(FontWeight::BOLD).color(tone(&p, st)))
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(started))
                    .child(div().typed(TypeStyle::Subheadline, &p).text_color(p.dim).child(format!("{} · revision {}", w::state(st), r.revision)))
                    .when_some(waiting, |d, t| d.child(div().typed(TypeStyle::Subheadline, &p).text_color(p.warm).child(t)))
                    .when(r.skipped > 0, |d| d.child(div().typed(TypeStyle::Subheadline, &p).text_color(p.dim).child(format!("· {} skipped over the limit", r.skipped))))
                    .child(div().flex_1())
                    .when_some(r.acts_as.as_option().filter(|m| !m.name.is_empty()), |d, m| d.child(div().typed(TypeStyle::Caption, &p).text_color(p.dim).child(format!("as {}", w::name(&format!("@{}", m.name)))))),
            )
            .children(lines)
            // why it failed shows once: on the step that failed, else under the run
            .when_some(r.error.clone().filter(|_| !failed_step), |d, e| {
                d.child(div().typed(TypeStyle::Subheadline, &p).text_color(if st == Some(State::STATE_FAILED) { p.alert } else { p.dim }).child(w::step_line(&e)))
            })
            .child(
                div()
                    .id(("workflow-run-event", i))
                    .relative()
                    .typed(TypeStyle::Subheadline, &p)
                    .font_weight(FontWeight::MEDIUM)
                    .cursor_pointer()
                    .child(track(&self.rects, A_RUN_EVENT + i as u64))
                    .child(if open { "▾ Event" } else { "▸ Event" })
                    .on_click(cx.listener(move |v, _, _, cx| {
                        cx.stop_propagation();
                        v.fold_run_event(i, cx);
                    })),
            )
            .when(open, |d| d.child(json_lines(&event, &p)))
            .on_click(cx.listener(move |v, _, _, cx| {
                v.area = Area::Detail;
                v.pick_run(i, cx);
            }))
            .into_any_element()
    }

    fn events_page(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx).clone();
        let o = self.open.as_ref().unwrap();
        let n = o.events.len();
        let matched = o.events.iter().filter(|e| e.matched).count();
        let summary = format!("{n} {} in the last week · {matched} matched · {} didn't match", if n == 1 { "event" } else { "events" }, n - matched);
        let rows: Vec<AnyElement> = (0..n).map(|i| self.event_row(i, cx)).collect();
        div()
            .id("workflow-events")
            .flex()
            .flex_col()
            .gap(rems(0.5))
            .p(rems(1.))
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .child(div().typed(TypeStyle::Subheadline, &p).text_color(p.dim).child(summary))
            .when(n == 0, |d| d.child(div().text_color(p.dim).child("Its trigger hasn't seen anything this week.")))
            .children(rows)
            .into_any_element()
    }

    fn event_row(&self, i: usize, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx).clone();
        let o = self.open.as_ref().unwrap();
        let e = &o.events[i];
        let picked = i == o.event && self.area == Area::Detail;
        let open = o.events_open.contains(&i);
        let at = e.at.as_option().map(|t| w::when(t.seconds, self.now)).unwrap_or_default();
        let json = e.event.as_option().map(w::json).unwrap_or(serde_json::Value::Null);
        let gist = gist(&json);
        let run = o.run_of(e);
        let run_word = run.map(|r| {
            let st = o.runs[r].state.as_known();
            (format!("started {} · {}", o.runs[r].id, w::state(st)), tone(&p, st))
        });
        div()
            .id(("workflow-event", i))
            .relative()
            .flex()
            .flex_col()
            .gap(rems(0.25))
            .p(rems(0.625))
            .rounded(rems(0.5))
            .bg(p.surface)
            .border_1()
            .border_color(if picked { p.accent } else { p.edge })
            .cursor_pointer()
            .child(track(&self.rects, A_EVENT + i as u64))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(rems(0.5))
                    .items_baseline()
                    .child(div().text_color(if e.matched { p.done } else { p.dim }).child(if e.matched { "●" } else { "○" }))
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(at))
                    .child(div().typed(TypeStyle::Subheadline, &p).text_color(p.dim).child(if e.matched { "matched" } else { "didn't match the filter" }))
                    .when_some(run_word, |d, (t, c)| {
                        d.child(
                            div()
                                .id(("workflow-event-run", i))
                                .typed(TypeStyle::Subheadline, &p)
                                .text_color(c)
                                .cursor_pointer()
                                .child(format!("· {t} ›"))
                                .on_click(cx.listener(move |v, _, _, cx| {
                                    cx.stop_propagation();
                                    v.show_run_of_event(i, cx);
                                })),
                        )
                    })
                    .when(e.matched && run.is_none() && e.run.is_set(), |d| d.child(div().typed(TypeStyle::Subheadline, &p).text_color(p.dim).child("· its run is past the last 50"))),
            )
            .child(div().typed(TypeStyle::Subheadline, &p).text_color(p.dim).truncate().child(if open { "▾ ".to_string() } else { "▸ ".to_string() } + &gist))
            .when(open, |d| d.child(json_lines(&json, &p)))
            .on_click(cx.listener(move |v, _, _, cx| {
                v.area = Area::Detail;
                v.fold_event(i, cx);
            }))
            .into_any_element()
    }
}

/// An event in a line: its type, ref or branch, repo and time where it has them, else its first fields.
pub fn gist(v: &serde_json::Value) -> String {
    let Some(o) = v.as_object() else { return w::value(v, 120) };
    let keys = ["type", "repo", "branch", "ref", "at", "memo", "by"];
    let mut parts: Vec<String> = keys.iter().filter_map(|k| o.get(*k).map(|x| w::value(x, 48))).collect();
    if parts.is_empty() {
        parts = o.iter().take(3).map(|(k, x)| format!("{k} {}", w::value(x, 32))).collect();
    }
    parts.join(" · ")
}

fn json_lines(v: &serde_json::Value, p: &Palette) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .p(rems(0.5))
        .rounded(rems(0.375))
        .bg(p.top)
        .mono(TypeStyle::Caption)
        
        .children(w::lines(v).into_iter().map(|l| div().child(SharedString::from(l))))
        .into_any_element()
}

/// What a list that didn't load says under its title: why, and offline, that it comes back by itself.
fn load_words(f: &next_ui::load::LoadFailure) -> String {
    if f.offline { format!("{} It tries again by itself when you're back.", f.message) } else { f.message.clone() }
}

impl Render for WorkflowsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.follow_board();
        if std::mem::take(&mut self.focus_rows) {
            window.focus(&self.focus);
        }
        self.editor_before_render(window, cx);
        let seen = self.rects.borrow().get(&A_CANVAS).copied();
        if seen.is_some() {
            self.canvas_px.set(seen);
        }
        forget(&self.rects, A_ROOT..A_END);
        self.rem_px.set(f32::from(window.rem_size()));
        // fit follows the canvas's size: once this frame has it, draw again if it moved
        let was = self.canvas_px.get().map(|b| b.size);
        cx.on_next_frame(window, move |v, _, cx| {
            let now = v.rects.borrow().get(&A_CANVAS).map(|b| b.size);
            if now.is_some() && now != was {
                cx.notify();
            }
        });
        a11y::request(window, cx);
        let p = palette(cx).clone();
        let status = self.status.clone();
        // one column or two is the panel's width's, known once it's laid out: so it's right from the first frame
        let me = cx.entity();
        let columns = gpui::canvas(
            move |b, window, cx| {
                let mut el = me.update(cx, |v, cx| v.columns(b.size.width, cx));
                el.prepaint_as_root(b.origin, b.size.into(), window, cx);
                el
            },
            |_, mut el, window, cx| el.paint(window, cx),
        )
        .flex_1()
        .min_h_0()
        .w_full();
        div()
            .relative()
            .key_context("Workflows")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|v, e: &KeyDownEvent, window, cx| {
                if v.on_key(&e.keystroke, window, cx) {
                    cx.stop_propagation();
                }
            }))
            .flex()
            .flex_col()
            .size_full()
            .child(track(&self.rects, A_ROOT))
            .child(columns)
            .when(!status.is_empty(), |d| d.child(div().px(rems(0.75)).py(rems(0.25)).border_t_1().border_color(p.edge).typed(TypeStyle::Caption, &p).text_color(p.warm).child(status)))
            .children(self.ask_el(&p, cx))
            .children(self.editor_el(&p, cx))
    }
}

impl WorkflowsView {
    /// The question or dry run over the list: its title, words, each step's line, Cancel and its yes. Modal: a click
    /// beside it reaches nothing under it.
    fn ask_el(&self, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let a = self.ask.as_ref()?;
        let shown = a.shown(&*self.board.borrow());
        let danger = matches!(a, ask::Ask::Delete { .. } | ask::Ask::Off { .. });
        let button = |id: &'static str, n: u64, words: &'static str, default: bool| {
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
        let mut row = div().flex().flex_wrap().justify_end().gap(rems(0.5)).pt(rems(0.5)).child(
            button("workflow-ask-no", A_ASK_NO, shown.no, shown.yes.is_none()).on_click(cx.listener(|v, _, _, cx| v.ask_no(cx))),
        );
        if let Some(yes) = shown.yes {
            row = row.child(button("workflow-ask-yes", A_ASK_YES, yes, true).on_click(cx.listener(|v, _, _, cx| v.ask_yes(cx))));
        }
        let card = div()
            .relative()
            .w(rems(30.))
            .max_w_full()
            .max_h(rems(30.))
            .p(rems(1.))
            .flex()
            .flex_col()
            .gap(rems(0.5))
            .rounded_lg()
            .border_1()
            .border_color(p.edge)
            .bg(p.top)
            .shadow_lg()
            .child(track(&self.rects, A_ASK))
            .child(div().font_weight(FontWeight::BOLD).child(shown.title.clone()))
            .children(shown.words.iter().map(|t| div().typed(TypeStyle::Subheadline, p).text_color(p.dim).child(t.clone())))
            .child(
                div().id("workflow-ask-steps").flex().flex_col().gap(rems(0.25)).overflow_y_scroll().children(
                    shown.steps.iter().enumerate().map(|(i, l)| div().relative().typed(TypeStyle::Subheadline, p).child(track(&self.rects, A_ASK_LINE + i as u64)).child(l.clone())),
                ),
            )
            .child(row);
        Some(
            div()
                .id("workflow-ask")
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
                .into_any_element(),
        )
    }
}

// ---- the accessibility tree

impl Screen for WorkflowsView {
    fn rects(&self) -> Rects {
        self.rects.clone()
    }

    fn focus(&self, window: &Window, cx: &App) -> Option<NodeId> {
        if let Some(f) = &self.fields {
            if f.name.focus_handle(cx).is_focused(window) {
                return Some(NodeId(editor::A_NAME));
            }
            if f.file.focus_handle(cx).is_focused(window) {
                return Some(NodeId(editor::A_FILE));
            }
            if let Some(e) = &self.editor
                && let Some((s, _)) = f.slots.iter().find(|(_, i)| i.focus_handle(cx).is_focused(window))
            {
                return e.slot_node(s).map(NodeId);
            }
            if let Some(e) = &self.editor
                && let Some((k, _)) = f.menus.iter().find(|(_, h)| h.is_focused(window))
            {
                return e.menu_node(k).map(NodeId);
            }
            if f.sample.is_focused(window) {
                return Some(NodeId(editor::A_SAMPLE));
            }
        }
        if self.search.focus_handle(cx).is_focused(window) {
            return Some(NodeId(A_SEARCH));
        }
        if self.focus.is_focused(window) && self.editor.as_ref().is_some_and(|e| e.graph_keys && e.graph_up()) {
            return Some(NodeId(A_CANVAS));
        }
        if self.focus.is_focused(window) {
            return Some(NodeId(match self.area {
                Area::Detail if self.open.is_some() => A_DETAIL,
                _ => A_ROW + self.cursor as u64,
            }));
        }
        None
    }

    fn focus_handles(&self, cx: &App) -> Vec<(NodeId, gpui::FocusHandle)> {
        let mut v = vec![(NodeId(A_SEARCH), self.search.focus_handle(cx))];
        if let Some(f) = &self.fields {
            v.push((NodeId(editor::A_NAME), f.name.focus_handle(cx)));
            v.push((NodeId(editor::A_FILE), f.file.focus_handle(cx)));
            if let Some(e) = &self.editor {
                v.extend(f.slots.iter().filter_map(|(s, i)| Some((NodeId(e.slot_node(s)?), i.focus_handle(cx)))));
                v.extend(f.menus.iter().filter_map(|(k, h)| Some((NodeId(e.menu_node(k)?), h.clone()))));
                v.push((NodeId(editor::A_SAMPLE), f.sample.clone()));
                if e.graph_keys && e.graph_up() {
                    v.push((NodeId(A_CANVAS), self.focus.clone()));
                }
            }
        }
        v
    }

    fn fragment(&self, cx: &App) -> Fragment {
        let rects = self.rects.borrow();
        let bounds = |id: u64, n: &mut Node| {
            if let Some(b) = rects.get(&id) {
                n.set_bounds(arect(*b));
            }
        };
        let seen = |lo: u64, hi: u64| -> Vec<u64> {
            let mut v: Vec<u64> = rects.keys().copied().filter(|k| *k >= lo && *k < hi).collect();
            v.sort();
            v
        };
        let mut nodes = vec![];

        // the list, unless the workflow's in its place
        let mut root_kids = vec![];
        let mut kids = vec![NodeId(A_SEARCH)];
        for id in seen(A_ROW, A_ROW + 900) {
            let ix = (id - A_ROW) as usize;
            let Some(wf) = self.shown.get(ix).map(|i| &self.rows[*i]) else { continue };
            let mut n = Node::new(Role::ListItem);
            let draft = if w::draft_waiting(wf) { ", draft waiting" } else { "" };
            n.set_label(format!(
                "{}: {}, {}{draft}, {}",
                w::name(&wf.title),
                w::trigger_name(w::trigger(wf)),
                if wf.on { "on" } else { "off" },
                w::last_run(wf, self.now)
            ));
            // the row's own name: its words tick with the clock ("Succeeded · 4m ago"), so a check that a row is the
            // same row reads this
            n.set_author_id(format!("workflow-item-{}", wf.id));
            n.set_selected(ix == self.cursor);
            n.add_action(A11yAction::Click);
            bounds(id, &mut n);
            nodes.push((NodeId(id), n));
            kids.push(NodeId(id));
        }
        if rects.contains_key(&A_LOAD) {
            let mut n = Node::new(Role::Group);
            n.set_label(self.failed().map_or("Loading…".to_string(), |f| format!("{}. {}", f.title(), load_words(&f))));
            bounds(A_LOAD, &mut n);
            nodes.push((NodeId(A_LOAD), n));
            kids.push(NodeId(A_LOAD));
        }
        if rects.contains_key(&A_RETRY) {
            let mut n = Node::new(Role::Button);
            n.set_label(next_board::agent_profiles::TRY_AGAIN);
            n.add_action(A11yAction::Click);
            bounds(A_RETRY, &mut n);
            nodes.push((NodeId(A_RETRY), n));
            kids.push(NodeId(A_RETRY));
        }
        if self.list_shown() {
            let mut search = Node::new(Role::TextInput);
            search.set_label("Search workflows");
            search.set_value(self.search.read(cx).value().to_string());
            search.add_action(A11yAction::SetValue);
            search.add_action(A11yAction::Focus);
            bounds(A_SEARCH, &mut search);
            nodes.push((NodeId(A_SEARCH), search));
            let mut list = Node::new(Role::List);
            list.set_label(format!("Workflows: {}", w::summary(&self.rows)));
            list.set_children(kids);
            bounds(A_LIST, &mut list);
            nodes.push((NodeId(A_LIST), list));
            root_kids.push(NodeId(A_LIST));
        }

        // the open one
        if let Some(o) = self.open.as_ref().filter(|_| self.detail_shown()) {
            let mut kids = vec![];
            if rects.contains_key(&A_BACK) {
                let mut n = Node::new(Role::Button);
                n.set_label("Back to the Workflows");
                n.add_action(A11yAction::Click);
                bounds(A_BACK, &mut n);
                nodes.push((NodeId(A_BACK), n));
                kids.push(NodeId(A_BACK));
            }
            for (i, pg) in Page::ALL.iter().enumerate() {
                let id = A_TAB + i as u64;
                let mut n = Node::new(Role::Tab);
                n.set_label(pg.word());
                n.set_selected(*pg == o.page);
                n.add_action(A11yAction::Click);
                bounds(id, &mut n);
                nodes.push((NodeId(id), n));
                kids.push(NodeId(id));
            }
            // the editor's Make has the canvas while it shows the graph: its nodes go under the sheet
            if !self.editor_graph_up()
                && let Some(c) = self.canvas_nodes(&mut nodes)
            {
                kids.push(c);
            }
            for id in seen(A_STEP, A_STEP + 1000) {
                let order = o.layout.as_ref().map(|l| l.order()).unwrap_or_default();
                let Some(node) = order.get((id - A_STEP) as usize).and_then(|n| o.graph.as_ref().and_then(|g| g.node(n))) else { continue };
                let mut n = Node::new(Role::ListItem);
                n.set_label(format!("{}: {}", node.id, w::node_name(&node.kind)));
                n.add_action(A11yAction::Click);
                bounds(id, &mut n);
                nodes.push((NodeId(id), n));
                kids.push(NodeId(id));
            }
            for id in seen(A_RUN, A_RUN + 1000) {
                let i = (id - A_RUN) as usize;
                let Some(r) = o.runs.get(i) else { continue };
                let mut n = Node::new(Role::ListItem);
                let at = r.started_at.as_option().map(|t| w::when(t.seconds, self.now)).unwrap_or_default();
                let why = r.error.as_deref().map(|e| format!(": {}", w::step_line(e))).unwrap_or_default();
                n.set_label(format!("Run {at}, {}, revision {}{why}", w::state(r.state.as_known()), r.revision));
                n.set_selected(i == o.run);
                n.add_action(A11yAction::Click);
                bounds(id, &mut n);
                let fold = A_RUN_EVENT + i as u64;
                if rects.contains_key(&fold) {
                    let mut b = Node::new(Role::Button);
                    b.set_label(if o.run_events.contains(&i) { "Hide its event" } else { "Show its event" });
                    b.add_action(A11yAction::Click);
                    bounds(fold, &mut b);
                    nodes.push((NodeId(fold), b));
                    n.set_children(vec![NodeId(fold)]);
                }
                nodes.push((NodeId(id), n));
                kids.push(NodeId(id));
            }
            for id in seen(A_EVENT, A_EVENT + 1000) {
                let i = (id - A_EVENT) as usize;
                let Some(e) = o.events.get(i) else { continue };
                let mut n = Node::new(Role::ListItem);
                let at = e.at.as_option().map(|t| w::when(t.seconds, self.now)).unwrap_or_default();
                let json = e.event.as_option().map(w::json).unwrap_or(serde_json::Value::Null);
                let run = e.run.as_option().map(|r| format!(", started {}", r.id)).unwrap_or_default();
                n.set_label(format!("{at}, {}{run}: {}", if e.matched { "matched" } else { "didn't match" }, gist(&json)));
                n.set_selected(i == o.event);
                n.add_action(A11yAction::Click);
                bounds(id, &mut n);
                nodes.push((NodeId(id), n));
                kids.push(NodeId(id));
            }
            let mut detail = Node::new(Role::Group);
            detail.set_label(format!("{}: {}", w::name(&o.workflow.title), o.subtitle()));
            detail.set_children(kids);
            bounds(A_DETAIL, &mut detail);
            nodes.push((NodeId(A_DETAIL), detail));
            root_kids.push(NodeId(A_DETAIL));
        }
        let mut focus = (self.area == Area::Search).then_some(NodeId(A_SEARCH));
        if let Some(a) = &self.ask {
            let shown = a.shown(&*self.board.borrow());
            let mut kids = vec![];
            for (i, l) in shown.steps.iter().enumerate() {
                let mut n = Node::new(Role::Label);
                n.set_label(l.clone());
                bounds(A_ASK_LINE + i as u64, &mut n);
                nodes.push((NodeId(A_ASK_LINE + i as u64), n));
                kids.push(NodeId(A_ASK_LINE + i as u64));
            }
            let mut buttons = vec![(A_ASK_NO, shown.no)];
            if let Some(y) = shown.yes {
                buttons.push((A_ASK_YES, y));
            }
            for (id, words) in &buttons {
                let mut b = Node::new(Role::Button);
                b.set_label(*words);
                b.add_action(A11yAction::Click);
                bounds(*id, &mut b);
                nodes.push((NodeId(*id), b));
                kids.push(NodeId(*id));
            }
            let mut d = Node::new(Role::Dialog);
            d.set_label(shown.title.clone());
            d.set_description(shown.words.join(" "));
            d.set_children(kids);
            bounds(A_ASK, &mut d);
            nodes.push((NodeId(A_ASK), d));
            root_kids.push(NodeId(A_ASK));
            // its default has the focus, as an alert's: the yes, else Cancel or Close
            focus = Some(NodeId(if shown.yes.is_some() { A_ASK_YES } else { A_ASK_NO }));
        }
        if let Some((ids, f)) = self.editor_nodes(focus, &mut nodes, cx) {
            root_kids.extend(ids);
            focus = f;
        }
        let mut root = Node::new(Role::Group);
        root.set_label("Workflows");
        root.set_children(root_kids);
        bounds(A_ROOT, &mut root);
        nodes.push((NodeId(A_ROOT), root));
        Fragment { root: NodeId(A_ROOT), nodes, focus }
    }

    fn act(&mut self, req: &accesskit::ActionRequest, cx: &mut Context<Self>) -> bool {
        let id = req.target_node.0;
        if !(A_ROOT..A_END).contains(&id) {
            return false;
        }
        if self.editor.is_some() {
            // VoiceOver's menu on a Filter field: what it names, to open
            if req.action == A11yAction::ShowContextMenu {
                let field = self.editor.as_ref().and_then(|e| {
                    let i = id.checked_sub(editor::A_SAMPLE_FIELD).filter(|i| *i < editor::SAMPLE_NODES as u64)?;
                    e.sample_fields().get(i as usize).map(file::EventField::id)
                });
                return field.is_some_and(|f| self.open_field_menu(&f, None, cx));
            }
            return req.action == A11yAction::Click && self.editor_act(id, None, cx);
        }
        match (req.action, id) {
            (A11yAction::Click, A_RETRY) => self.retry(cx),
            (A11yAction::Click, A_BACK) if self.ask.is_none() => self.back(cx),
            (A11yAction::Click, A_ASK_YES) if self.ask.is_some() => self.ask_yes(cx),
            (A11yAction::Click, A_ASK_NO) if self.ask.is_some() => self.ask_no(cx),
            // while it's up, nothing under it
            _ if self.ask.is_some() => return false,
            (A11yAction::SetValue, A_SEARCH) => {
                if let Some(ActionData::Value(v)) = &req.data {
                    let v = v.to_string();
                    self.set_search(&v, cx);
                }
            }
            (A11yAction::Focus, A_SEARCH) => self.area = Area::Search,
            (A11yAction::Click, id) if (A_ROW..A_ROW + 900).contains(&id) => {
                self.area = Area::List;
                self.show_row((id - A_ROW) as usize, cx);
            }
            (A11yAction::Click, id) if (A_TAB..A_TAB + 3).contains(&id) => {
                self.area = Area::Detail;
                self.set_page(Page::ALL[(id - A_TAB) as usize], cx);
            }
            (A11yAction::Click, id) if (A_NODE..A_NODE + 1000).contains(&id) => {
                let node = self.drawn().and_then(|(g, _)| g.nodes.get((id - A_NODE) as usize)).map(|n| n.id.clone());
                if let Some(n) = node {
                    self.pick_node(&n, cx);
                }
            }
            (A11yAction::Click, id) if (A_STEP..A_STEP + 1000).contains(&id) => {
                let node = self.open.as_ref().and_then(|o| o.layout.as_ref()).and_then(|l| l.order().get((id - A_STEP) as usize).cloned());
                if let Some(n) = node {
                    self.pick_node(&n, cx);
                }
            }
            (A11yAction::Click, id) if (A_RUN_EVENT..A_RUN_EVENT + 1000).contains(&id) => self.fold_run_event((id - A_RUN_EVENT) as usize, cx),
            (A11yAction::Click, id) if (A_RUN..A_RUN + 1000).contains(&id) => {
                self.area = Area::Detail;
                self.pick_run((id - A_RUN) as usize, cx);
            }
            (A11yAction::Click, id) if (A_EVENT..A_EVENT + 1000).contains(&id) => {
                self.area = Area::Detail;
                self.fold_event((id - A_EVENT) as usize, cx);
            }
            _ => return false,
        }
        cx.notify();
        true
    }
}

#[cfg(test)]
mod tests;

impl WorkflowsView {
    /// The graph's canvas and its nodes in the tree, as last drawn (on Steps or Runs, or in the editor's Make): the
    /// canvas's node.
    pub(crate) fn canvas_nodes(&self, nodes: &mut Vec<(NodeId, Node)>) -> Option<NodeId> {
        let rects = self.rects.borrow();
        let o = self.open.as_ref()?;
        let (g, _) = self.drawn()?;
        let (draft, problems) = self.make_marks().unwrap_or((None, &[]));
        let at = |id: u64, n: &mut Node| {
            if let Some(b) = rects.get(&id) {
                n.set_bounds(arect(*b));
            }
        };
        if !rects.contains_key(&A_CANVAS) {
            return None;
        }
        let trace = o.trace();
        let mut ids: Vec<u64> = rects.keys().copied().filter(|k| (A_NODE..A_NODE + 1000).contains(k)).collect();
        ids.sort();
        let mut canvas_kids = vec![];
        for id in ids {
            let Some(node) = g.nodes.get((id - A_NODE) as usize) else { continue };
            let mut n = Node::new(Role::Button);
            let outcome = trace.map(|t| format!(", {}", t.outcome(&node.id, o.state.pass).unwrap_or("not reached"))).unwrap_or_default();
            // what core's problems and a draft say of it, as Swift's node card says them
            let mut more = String::new();
            match node_flag(problems, &node.id) {
                Some(Flag::Problem) => more.push_str(", has a problem"),
                Some(Flag::Warning) => more.push_str(", has a warning"),
                None => {}
            }
            if let Some(m) = draft.and_then(|d| d.diff.node_mark(&node.id)) {
                more.push_str(&format!(", {} in the draft", m.words()));
            }
            n.set_label(format!("{}: {}{outcome}{more}", node.id, w::node_name(&node.kind)));
            n.set_selected(o.state.selected.as_deref() == Some(node.id.as_str()));
            n.add_action(A11yAction::Click);
            at(id, &mut n);
            nodes.push((NodeId(id), n));
            canvas_kids.push(NodeId(id));
        }
        let mut canvas = Node::new(Role::Group);
        canvas.set_label(format!("Graph: {} nodes, {} wires", g.nodes.len(), g.wires.len()));
        if let Some(d) = draft {
            let words = format!("The draft against revision {}: {}", d.diff.against, d.diff.summary());
            canvas.set_description(words.clone());
            if let Some(b) = rects.get(&editor::A_GRAPH_DIFF) {
                let mut line = Node::new(Role::Label);
                line.set_label(words);
                line.set_bounds(arect(*b));
                nodes.push((NodeId(editor::A_GRAPH_DIFF), line));
                canvas_kids.insert(0, NodeId(editor::A_GRAPH_DIFF));
            }
        }
        canvas.set_children(canvas_kids);
        at(A_CANVAS, &mut canvas);
        nodes.push((NodeId(A_CANVAS), canvas));
        Some(NodeId(A_CANVAS))
    }
}
