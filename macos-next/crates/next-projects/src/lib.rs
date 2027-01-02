//! The project screens of Pointman Next: the projects list, a project's board (columns by state, drag a card to move
//! it), a task's detail, and the Gantt (the Timeline and the Schedule), ported from the SwiftUI app's
//! ProjectViews.swift, ProjectBoard.swift, Gantt.swift and GanttSchedule.swift. The Gantt's maths is in `gantt`
//! (pure, tested); `model` reads the API's types into it. Data comes from `Board` only.
//!
//!   - `view(board, cx)`: the screen. It opens on the projects list; `open_project` goes to a board.
//!   - `actions()`: its own actions (`projects.back`, `projects.move_next`, `projects.zoom_in`, …) for the app to wire.
//!   - an accessibility tree in node ids 120_000–129_999, so agent-desktop can read and click it.
//! Sizes are rems, colours come from `palette(cx)`.

pub mod card;
/// a project's channels (MB-825)
pub mod channels;
pub mod comments;
pub mod gantt;
pub mod model;
// dd-tasks: a task's Close as and Delete… (VEL-104)
pub mod task_close;
// dd-tasks: Duplicate of… and Move to Project…'s picker (VEL-104)
pub mod task_pick;
// dd-tasks: a project's settings, ⌘I (VEL-104)
pub mod project_settings;
// dd-tasks: the Roadmap, every open project's plan on one chart (VEL-104)
pub mod roadmap;

use next_actions::hints::Hints;
use std::collections::HashMap;

use gpui::{
    AnyElement, App, Context, Entity, EventEmitter, FocusHandle, Focusable, Hsla, IntoElement, KeyDownEvent, Render, Rgba, SharedString,
    Window, div, prelude::*, relative, rems,
};
use next_actions::Action;
use next_board::{Epic, ListLoad, PlanEnd, Project, SharedBoard, Task};
use next_theme::tokens::{self, Fill, Parts, Radius, Shell, Space, TypeStyle, Typed, pt};
use next_theme::{Palette, icon, palette};
use next_ui::a11y::{self, Fragment, Screen};
use next_ui::accesskit::{self, Action as A11yAction, Node, NodeId, Role};
use next_ui::{Rects, arect, forget, track};

use gantt::{Cat, Day, End, Item, Look, Mark, Plan, Row, RowKind, Side, Sprint, Stop, Tone, words};

/// this screen's node ids (120_000–129_999)
const A_ROOT: u64 = 120_000;
const A_HEAD: u64 = 120_001;
const A_NOTICE: u64 = 120_002;
const A_UNDO: u64 = 120_003;
/// with no projects: Loading…, or why they couldn't load, and its Try Again
const A_LOAD: u64 = 120_004;
const A_RETRY: u64 = 120_005;
/// "Which project?": its title, its field, its rows (+ their place)
const A_WHICH: u64 = 120_006;
const A_FIND: u64 = 120_007;
const A_PICK0: u64 = 126_000;
const A_BACK: u64 = 120_010;
const A_TAB0: u64 = 120_020;
const A_STOP0: u64 = 120_030;
const A_ZOOM_OUT: u64 = 120_040;
const A_ZOOM_IN: u64 = 120_041;
const A_TODAY: u64 = 120_042;
const A_EARLIER: u64 = 120_043;
const A_LATER: u64 = 120_044;
const A_UNSCHED: u64 = 120_050;
const A_BURN: u64 = 120_060;
const A_PROJ0: u64 = 120_100;
const A_COL0: u64 = 120_200;
const A_CARD0: u64 = 121_000;
const A_FIELD0: u64 = 122_000;
const A_MOVE0: u64 = 122_100;
const A_GROW0: u64 = 123_000;
const A_SROW0: u64 = 124_000;
/// a bar's ends on the Timeline, two a row (left, right): drag one, or Increment and Decrement it, to move that end
const A_GRIP0: u64 = 125_000;
const A_END: u64 = 130_000;

/// KeyPicker.swift's fills: its field and rows (the text colour at 0.05), and the row Return picks (the accent at 0.22,
/// its edge at 0.6)
const FIELD: f32 = 0.05;
const PICKED: f32 = 0.22;
const PICKED_EDGE: f32 = 0.6;

/// "Which project?"'s words (ProjectChooser)
pub const WHICH: &str = "Which project?";
pub const FIND: &str = "Find a project";
pub const ADD: &str = "Add a project board";

/// What a Project panel says to the window: Esc with nothing typed in "Which project?" goes back to What goes here?.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProjectsEvent {
    Back,
}

/// One of "Which project?"'s rows (Swift's KeyPick): a project, by its key, or Add a project board (an action).
#[derive(Clone, Debug, PartialEq)]
pub struct Choice {
    /// the project's key; None: Add a project board
    pub key: Option<String>,
    pub title: String,
}

/// KeyPicks.score: what's typed at the text's start 3, at a word's start 2, anywhere in it 1; None when it isn't there.
pub fn score(text: &str, query: &str) -> Option<u8> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return Some(0);
    }
    let t = text.to_lowercase();
    if t.starts_with(&q) {
        Some(3)
    } else if t.split(|c: char| !c.is_alphanumeric()).any(|w| w.starts_with(&q)) {
        Some(2)
    } else if t.contains(&q) {
        Some(1)
    } else {
        None
    }
}

/// KeyPicks.filtered: what's typed narrows the rows (a project by its name or its key), best first, the list's own
/// order among equals; Add a project board stays last.
pub fn filtered(rows: Vec<Choice>, query: &str) -> Vec<Choice> {
    if query.trim().is_empty() {
        return rows;
    }
    let mut scored: Vec<(Choice, u8, usize)> = rows
        .into_iter()
        .enumerate()
        .filter_map(|(i, r)| {
            let key = r.key.clone().unwrap_or_default();
            [score(&r.title, query), score(&key, query)].into_iter().flatten().max().map(|s| (r, s, i))
        })
        .collect();
    scored.sort_by(|a, b| a.0.key.is_none().cmp(&b.0.key.is_none()).then(b.1.cmp(&a.1)).then(a.2.cmp(&b.2)));
    scored.into_iter().map(|(r, _, _)| r).collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    Board,
    Timeline,
    Schedule,
    /// the channels linked to it (channels.rs)
    Channels,
}

impl Tab {
    const ALL: [Tab; 4] = [Tab::Board, Tab::Timeline, Tab::Schedule, Tab::Channels];

    fn title(self) -> &'static str {
        match self {
            Tab::Board => "Board",
            Tab::Timeline => "Timeline",
            Tab::Schedule => "Schedule",
            Tab::Channels => "Channels",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Page {
    List,
    Project,
    Task(String),
    /// dd-tasks (VEL-104): every open project's plan (roadmap.rs)
    Roadmap,
}

/// What a node says, noted as the view draws it, for the accessibility tree.
struct Meta {
    role: Role,
    label: String,
    selected: bool,
    click: bool,
    /// Increment and Decrement: a day later, a day earlier (a bar's end)
    adjust: bool,
}

/// A card being dragged to another column.
#[derive(Clone)]
struct DragCard {
    id: String,
    label: String,
}

struct DragGhost(String);

impl Render for DragGhost {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx).clone();
        div().px_2().py_1().rounded_md().bg(p.surface).border_1().border_color(p.accent).text_color(p.text).child(self.0.clone())
    }
}

/// One move on screen, so Undo can take it back.
struct Moved {
    task: String,
    r#ref: String,
    from: String,
    to: String,
}

/// One end of a plan moved on the Timeline, so Undo can put it back (Swift's ShownReplan).
#[derive(Clone, Debug, PartialEq)]
struct Replanned {
    item: String,
    r#ref: String,
    end: End,
    from: Option<Day>,
    to: Option<Day>,
}

impl Replanned {
    /// the toast's words: "VEL-37 target moved to Sun 15 Nov"
    fn text(&self) -> String {
        let what = if self.end == End::Start { "start" } else { "target" };
        format!("{} {what} moved to {}", self.r#ref, self.to.map(|d| d.short()).unwrap_or_else(|| "none".into()))
    }
}

/// A bar's end held by the pointer: its item and which end. `ProjectsView::grip` has how far it's gone.
#[derive(Clone)]
struct Grip {
    item: String,
    side: Side,
}

struct NoPreview;

impl Render for NoPreview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

fn plan_end(end: End) -> PlanEnd {
    match end {
        End::Start => PlanEnd::Start,
        End::Target => PlanEnd::Target,
    }
}

pub struct ProjectsView {
    board: SharedBoard,
    today: Day,
    page: Page,
    tab: Tab,
    projects: Vec<Project>,
    /// the open project's key
    key: String,
    /// the projects list is behind its board (`open_with_list`), so Back (the chevron, ⎋) goes back to it; a panel kept
    /// on a project has none
    from_list: bool,
    /// a Project panel: with no project yet it asks "Which project?" rather than listing them (ProjectChooser)
    chooser: bool,
    /// a kept Project panel's project that isn't on the board yet: it opens when it is (`open_project` again), and until
    /// the projects have loaded the panel says it's loading it rather than asking (ProjectPane's LoadingView)
    wanted: Option<String>,
    /// what's typed in "Which project?"'s field
    query: String,
    /// the row moved to (↑↓, the pointer); None: the first project, as KeyPicker's `current`
    at: Option<usize>,
    tasks: Vec<Task>,
    epics: Vec<Epic>,
    items: Vec<Item>,
    sprints: Vec<Sprint>,
    /// the picked project (list) or card (board)
    picked: usize,
    card: Option<String>,
    /// the channel the keys are on in Channels, by its id (channels.rs)
    channel: Option<String>,
    channels_scroll: gpui::UniformListScrollHandle,
    unscheduled: bool,
    /// the Gantt's window: its first day and how many days fit across
    origin: Day,
    days: f64,
    moved: Option<Moved>,
    /// the Timeline's last moved end, with Undo there
    replanned: Option<Replanned>,
    notice: Option<String>,
    /// the notice says core turned a write down (put back already)
    failed: bool,
    /// a bar's end being dragged: its item, which end, and the days it's moved so far
    grip: Option<(String, Side, i32)>,
    rects: Rects,
    meta: HashMap<u64, Meta>,
    focus: FocusHandle,
    /// dd-tasks: the open task's comments and their box (comments.rs)
    comments: Option<comments::Comments>,
    /// dd-tasks: a task's card alone, in a panel of its own (comments.rs `card_only`): no header, no Back
    card_only: bool,
    /// dd-tasks: the card's open menu, its state pill's or ⋯ (card.rs)
    card_menu: Option<card::CardMenu>,
    /// dd-tasks: ⎋ in the comment box: the card takes the keys back at the next draw (comments.rs)
    keys_back: bool,
    /// dd-tasks: the card's scroll, for its ↓ while there's more below (card.rs)
    card_scroll: gpui::ScrollHandle,
    /// dd-tasks: Delete… asked for this task: its question shows on the next draw (task_close.rs)
    delete_asked: Option<String>,
    /// dd-tasks: Duplicate of… or Move to Project…'s picker, while it's up (task_pick.rs)
    pick: Option<task_pick::Pick>,
    /// dd-tasks: the open board's settings are up, and core's refusal of the last change (project_settings.rs)
    settings_open: bool,
    settings_failed: Option<String>,
    /// dd-tasks: the Roadmap's opened projects and where Back goes from it (roadmap.rs)
    road: roadmap::Road,
}

/// The screen: the projects list.
pub fn view(board: SharedBoard, cx: &mut App) -> Entity<ProjectsView> {
    cx.new(|cx| {
        let projects = board.borrow().projects();
        ProjectsView {
            board,
            today: gantt::today(),
            page: Page::List,
            tab: Tab::Board,
            projects,
            key: String::new(),
            from_list: false,
            chooser: false,
            wanted: None,
            query: String::new(),
            at: None,
            tasks: vec![],
            epics: vec![],
            items: vec![],
            sprints: vec![],
            picked: 0,
            card: None,
            channel: None,
            channels_scroll: Default::default(),
            unscheduled: false,
            origin: Day(0),
            days: 35.0,
            moved: None,
            replanned: None,
            notice: None,
            failed: false,
            grip: None,
            rects: Rects::default(),
            meta: HashMap::new(),
            focus: cx.focus_handle(),
            comments: None,
            card_only: false,
            card_menu: None,
            keys_back: false,
            card_scroll: gpui::ScrollHandle::new(),
            delete_asked: None,
            pick: None,
            settings_open: false,
            settings_failed: None,
            road: roadmap::Road::default(),
        }
    })
}

/// A Project panel's screen: with no project yet it asks "Which project?" (ProjectChooser, ProjectPane.swift:582), and
/// a project picked there opens its board with no list behind it.
pub fn chooser(board: SharedBoard, cx: &mut App) -> Entity<ProjectsView> {
    let v = view(board, cx);
    v.update(cx, |v, _| v.chooser = true);
    v
}

impl EventEmitter<ProjectsEvent> for ProjectsView {}

/// Its own actions: ids are `<group>.<name>`, and the group is the screen's.
pub fn actions() -> Vec<Action> {
    vec![
        Action::custom("projects.back", "Back to Projects", &["escape"]),
        Action::custom("projects.move_next", "Move Task to Next Column", &["cmd+right"]),
        Action::custom("projects.zoom_in", "Zoom Timeline In", &["cmd+="]),
        Action::custom("projects.zoom_out", "Zoom Timeline Out", &["cmd+-"]),
        Action::custom("projects.today", "Timeline to Today", &[]),
    ]
}

fn fade(c: Rgba, alpha: f32) -> Hsla {
    let h: Hsla = c.into();
    h.opacity(alpha)
}

fn task_key(t: &Task) -> String {
    t.id.clone()
}

impl ProjectsView {
    // MARK: what the actions do

    /// The project whose board is open (its key); none on the projects list.
    pub fn open_key(&self) -> Option<&str> {
        (!matches!(self.page, Page::List) && !self.key.is_empty()).then_some(self.key.as_str())
    }

    /// Opens a project's board (by key or id) with no list behind it (a panel kept on a project): no Back to the list.
    /// One the board hasn't got yet, in "Which project?", is wanted: it opens when this is called again once it has.
    pub fn open_project(&mut self, key: &str, cx: &mut Context<Self>) {
        if !self.projects.iter().any(|p| p.key == key || p.id == key) {
            // the projects as the board has them now: they may have come since this was made
            self.projects = self.board.borrow().projects();
        }
        let Some(p) = self.projects.iter().find(|p| p.key == key || p.id == key) else {
            if self.chooser && self.page == Page::List {
                self.wanted = Some(key.to_string());
                cx.notify();
            }
            return;
        };
        self.wanted = None;
        self.key = p.key.clone();
        self.from_list = false;
        self.page = Page::Project;
        self.tab = Tab::Board;
        self.card = None;
        self.channel = None;
        self.moved = None;
        self.notice = None;
        self.unscheduled = false;
        self.load();
        cx.notify();
    }

    pub fn set_tab(&mut self, tab: Tab, cx: &mut Context<Self>) {
        if self.page == Page::List {
            return;
        }
        self.page = Page::Project;
        self.tab = tab;
        if tab == Tab::Timeline {
            self.fit();
        }
        cx.notify();
    }

    /// Opens a project's board with the projects list behind it, so Back (the chevron, ⎋) goes back to the list: from
    /// its row in the list (a click, ↩), or anywhere in the main window's Project boards, where the list is always behind.
    pub fn open_with_list(&mut self, key: &str, cx: &mut Context<Self>) {
        self.open_project(key, cx);
        self.from_list = self.page == Page::Project;
    }

    /// `projects.back`: from a task to its board, from a board to the list behind it. A board with no list behind it
    /// stays.
    pub fn back(&mut self, cx: &mut Context<Self>) {
        // dd-tasks: from the Roadmap, where it was opened from (roadmap.rs)
        if self.page == Page::Roadmap {
            return self.leave_roadmap(cx);
        }
        self.page = match self.page {
            Page::Task(_) => Page::Project,
            Page::Project if self.from_list => Page::List,
            _ => return,
        };
        cx.notify();
    }

    pub fn open_task(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.tasks.iter().any(|t| t.id == id) {
            self.card = Some(id.to_string());
            self.page = Page::Task(id.to_string());
            cx.notify();
        }
    }

    /// Moves a task to a column, in the board; the toast says so and Undo puts it back.
    pub fn move_to(&mut self, id: &str, cat: Cat, cx: &mut Context<Self>) {
        let Some(t) = self.tasks.iter().find(|t| t.id == id) else { return };
        let from = model::state_name(t);
        if model::task_cat(t) == cat {
            return;
        }
        let r#ref = t.r#ref.clone();
        let moved = self.board.borrow_mut().move_task(id, cat.title());
        self.failed = false;
        match moved {
            Some(_) => {
                self.notice = Some(format!("{} moved to {}", r#ref, cat.title()));
                self.moved = Some(Moved { task: id.to_string(), r#ref, from, to: cat.title().to_string() });
                self.load_items();
            }
            None => self.notice = Some(format!("Couldn't move {}", r#ref)),
        }
        cx.notify();
    }

    /// `projects.move_next` (⌘→): the picked card to the column after its own.
    pub fn move_next(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.card.clone() else { return };
        let Some(t) = self.tasks.iter().find(|t| t.id == id) else { return };
        if let Some(next) = model::task_cat(t).next() {
            self.move_to(&id, next, cx);
        }
    }

    /// Undo in the toast: on the Timeline its last moved end (the same write, with the day it had), else the last move
    /// (core takes it back: UndoMove).
    pub fn undo(&mut self, cx: &mut Context<Self>) {
        self.failed = false;
        if self.tab == Tab::Timeline
            && self.page == Page::Project
            && let Some(r) = self.replanned.take()
        {
            let done = self.board.borrow_mut().replan(&r.item, plan_end(r.end), r.from.map(|d| d.civil()));
            self.notice = Some(match done {
                Ok(()) => format!("{} {} is back to {}", r.r#ref, if r.end == End::Start { "start" } else { "target" }, r.from.map(|d| d.short()).unwrap_or_else(|| "none".into())),
                Err(why) => why,
            });
            self.load_items();
            cx.notify();
            return;
        }
        let Some(m) = self.moved.take() else { return };
        // the state it left may be a state of its own kind (its name), or one of the columns
        let back = Cat::COLUMNS.iter().find(|c| c.title() == m.from).map(|c| c.title()).unwrap_or("Backlog");
        let ok = self.board.borrow_mut().undo_move(&m.task, back).is_some();
        self.notice = Some(if ok { format!("{} is back in {}", m.r#ref, m.from) } else { format!("Couldn't undo {}'s move to {}", m.r#ref, m.to) });
        self.load_items();
        cx.notify();
    }

    /// A write core turned down, put back already: its line, in core's words, where Undo was (Swift's toast in the
    /// needs-you tone); what's shown is read again.
    pub fn refused(&mut self, line: &str, cx: &mut Context<Self>) {
        self.notice = Some(line.to_string());
        self.failed = true;
        self.moved = None;
        self.replanned = None;
        if self.page != Page::List {
            self.load_items();
        }
        cx.notify();
    }

    /// Whether a row's plan can be moved by its ends: a task's, or an epic's own (its start and target, not its
    /// tasks'), until it's done (Swift's GanttRow.canReplan).
    fn can_replan(&self, r: &Row) -> bool {
        if !r.bar.as_ref().is_some_and(|b| b.tone != Tone::Done) {
            return false;
        }
        match r.kind {
            RowKind::Task => self.items.iter().any(|i| i.id == r.id),
            RowKind::Epic => self.items.iter().any(|i| i.id == r.id && i.scheduled()),
            RowKind::Unscheduled | RowKind::Initiative | RowKind::Project => false,
        }
    }

    /// Moves a bar's left or right end by some days: whichever of `start` and `target` it is (Swift's GanttRow.shift).
    /// It shows at once, with Undo; a refusal comes back as `refused`.
    pub fn shift_end(&mut self, item: &str, side: Side, days: i32, cx: &mut Context<Self>) {
        if days == 0 {
            return;
        }
        let rows = self.plan().timeline(self.today, self.unscheduled);
        let Some(r) = rows.iter().find(|r| r.id == item).filter(|r| self.can_replan(r)) else { return };
        let Some(bar) = r.bar.clone() else { return };
        let Some(it) = self.items.iter().find(|i| i.id == item) else { return };
        let end = if side == Side::Left { bar.left_end() } else { bar.right_end() };
        let from_day = if side == Side::Left { bar.plan_start } else { bar.plan_end.unwrap_or(bar.plan_start) };
        let to = from_day.adding(days);
        let was = if end == End::Start { it.start } else { it.target };
        let r#ref = it.r#ref.clone();
        let done = self.board.borrow_mut().replan(item, plan_end(end), Some(to.civil()));
        self.failed = false;
        match done {
            Ok(()) => {
                let shown = Replanned { item: item.to_string(), r#ref, end, from: was, to: Some(to) };
                self.notice = Some(shown.text());
                self.replanned = Some(shown);
            }
            Err(why) => {
                self.notice = Some(why);
                self.failed = true;
            }
        }
        self.load_items();
        cx.notify();
    }

    /// The days the held end has moved, from where the pointer is over its row's track (`at`: 0…1 across it).
    fn drag_to(&mut self, item: &str, side: Side, at: f32, cx: &mut Context<Self>) {
        let rows = self.plan().timeline(self.today, self.unscheduled);
        let Some(bar) = rows.iter().find(|r| r.id == item).and_then(|r| r.bar.clone()) else { return };
        // the left end is the plan's first day's left edge; the right, its last day's right edge
        let edge = self.origin.adding((at as f64 * self.days).round() as i32);
        let days = match side {
            Side::Left => Day::between(bar.plan_start, edge),
            Side::Right => Day::between(bar.plan_end.unwrap_or(bar.plan_start).adding(1), edge),
        };
        if self.grip.as_ref().map(|g| g.2) != Some(days) {
            self.grip = Some((item.to_string(), side, days));
            cx.notify();
        }
    }

    /// The pointer let go: the held end moves as far as it went.
    fn drop_grip(&mut self, cx: &mut Context<Self>) {
        if let Some((item, side, days)) = self.grip.take() {
            self.shift_end(&item, side, days, cx);
        }
        cx.notify();
    }

    /// `projects.zoom_in` / `projects.zoom_out`: the Timeline's days across, one step.
    pub fn zoom_by(&mut self, factor: f64, cx: &mut Context<Self>) {
        let mid = self.origin.adding((self.days / 2.0) as i32);
        // dd-tasks: past Quarter the Timeline turns into the Roadmap, and back (roadmap.rs)
        if self.rezoom(gantt::zoom::clamp(self.days * factor, true), mid, cx) {
            return;
        }
        self.days = gantt::zoom::clamp(self.days * factor, false);
        self.origin = mid.adding(-((self.days / 2.0) as i32));
        cx.notify();
    }

    pub fn set_stop(&mut self, stop: Stop, cx: &mut Context<Self>) {
        let mid = self.origin.adding((self.days / 2.0) as i32);
        // dd-tasks: the Roadmap's stop, or a nearer one from the Roadmap (roadmap.rs)
        if self.rezoom(stop.days(), mid, cx) {
            return;
        }
        self.days = gantt::zoom::clamp(stop.days(), false);
        self.origin = mid.adding(-((self.days / 2.0) as i32));
        cx.notify();
    }

    /// `projects.today`: the Timeline's window around today.
    pub fn go_today(&mut self, cx: &mut Context<Self>) {
        self.origin = self.today.adding(-((self.days / 3.0) as i32));
        cx.notify();
    }

    fn shift(&mut self, quarters: i32, cx: &mut Context<Self>) {
        self.origin = self.origin.adding((self.days / 4.0) as i32 * quarters);
        cx.notify();
    }

    /// asks the board again
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        self.board.borrow_mut().refresh();
        self.projects = self.board.borrow().projects();
        if self.page != Page::List {
            self.load();
        }
        cx.notify();
    }

    fn load(&mut self) {
        self.load_items();
        self.fit();
    }

    /// The open project's tasks, epics and sprints, read again (the Timeline's window stays).
    fn load_items(&mut self) {
        let b = self.board.borrow();
        self.tasks = b.tasks(&self.key);
        self.epics = b.epics(&self.key);
        self.sprints = b.sprints(&self.key).iter().filter_map(model::sprint).collect();
        drop(b);
        self.items = self.epics.iter().map(model::epic_item).chain(self.tasks.iter().map(model::task_item)).collect();
    }

    /// the Timeline opens fitted to the work
    fn fit(&mut self) {
        let rows = Plan { items: &self.items, sprints: &self.sprints }.timeline(self.today, self.unscheduled);
        let (a, b) = Plan::span(&rows, self.today);
        self.days = gantt::zoom::fitted(a, b, false);
        self.origin = a;
    }

    fn plan(&self) -> Plan<'_> {
        Plan { items: &self.items, sprints: &self.sprints }
    }

    pub fn page_title(&self) -> String {
        match &self.page {
            Page::List => "Projects".into(),
            Page::Project => format!("{} · {}", self.key, self.tab.title()),
            Page::Roadmap => "Roadmap".into(),
            Page::Task(id) => self.tasks.iter().find(|t| &t.id == id).map(|t| t.r#ref.clone()).unwrap_or_default(),
        }
    }

    /// The task the detail shows, or the picked card.
    pub fn task(&self) -> Option<&Task> {
        let id = match &self.page {
            Page::Task(id) => Some(id),
            _ => self.card.as_ref(),
        }?;
        self.tasks.iter().find(|t| &t.id == id)
    }

    pub fn tasks(&self) -> &[Task] {
        &self.tasks
    }

    pub fn in_list(&self) -> bool {
        self.page == Page::List
    }

    // "Which project?"

    /// It's asking "Which project?": a Project panel with no project yet, and none it's waiting for.
    pub fn choosing(&self) -> bool {
        self.chooser && self.page == Page::List && !self.waiting()
    }

    /// dd-tasks (VEL-115): a sheet is over the board, its settings or a Move or Duplicate picker: every key is its
    /// while it's up, as a Mac sheet's are
    pub fn sheet_up(&self) -> bool {
        self.settings_open || self.pick.is_some()
    }

    /// The kept project it's to open once the board has it (`open_project`): none once open, or once another's picked.
    pub fn wants(&self) -> Option<&str> {
        self.wanted.as_deref().filter(|_| self.page == Page::List)
    }

    /// It's waiting for its kept project while the projects load, or can't: it says so, and takes no keys, so nothing
    /// picked meanwhile is lost when its project opens. Once they've loaded without it, it asks "Which project?".
    fn waiting(&self) -> bool {
        self.wants().is_some() && !matches!(self.board.borrow().projects_load(), ListLoad::Loaded)
    }

    /// what's typed in its field
    pub fn query(&self) -> &str {
        &self.query
    }

    /// Its rows for what's typed (ProjectChooser.rows, then KeyPicks.filtered): the projects, each by its name (its key
    /// while it has none), out of the list once archived, then Add a project board.
    pub fn choices(&self) -> Vec<Choice> {
        let mut rows: Vec<Choice> = self
            .projects
            .iter()
            .filter(|p| p.archived_at.as_option().is_none())
            .map(|p| {
                let name = title_of(p);
                Choice { key: Some(p.key.clone()), title: if name.is_empty() { p.key.clone() } else { name } }
            })
            .collect();
        rows.push(Choice { key: None, title: ADD.into() });
        filtered(rows, &self.query)
    }

    /// The row Return picks (KeyPicker's `current`): the one moved to, else the first project. Add a project board only
    /// when moved to, or when it's all that's left of what's typed (James, 5179 [6036]: Return made a new project when he
    /// meant Linear's).
    pub fn current(&self, rows: &[Choice]) -> Option<usize> {
        if let Some(i) = self.at.filter(|i| *i < rows.len()) {
            return Some(i);
        }
        if let Some(i) = rows.iter().position(|r| r.key.is_some()) {
            return Some(i);
        }
        (!self.query.trim().is_empty() && !rows.is_empty()).then_some(0)
    }

    /// ↑↓: the row before or after the current one, staying put at either end (KeyPicks.step).
    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        let rows = self.choices();
        let from = self.current(&rows).map(|i| i as isize).unwrap_or(if by > 0 { -1 } else { rows.len() as isize });
        let next = from + by;
        if (0..rows.len() as isize).contains(&next) {
            self.at = Some(next as usize);
            cx.notify();
        }
    }

    /// Picks row `i`: a project opens its board in the panel, with no list behind it; Add a project board says it isn't
    /// in Next yet (Swift's AddProjectSheet).
    pub fn choose(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(row) = self.choices().get(i).cloned() else { return };
        match row.key {
            Some(key) => {
                self.query.clear();
                self.at = None;
                self.open_project(&key, cx);
            }
            None => {
                self.notice = Some(format!("{ADD}: not in Pointman yet"));
                self.failed = false;
                cx.notify();
            }
        }
    }

    /// A key while "Which project?" asks (KeyPicker's): typing narrows the rows, ↑↓ (⌃N ⌃P) move, Return picks, Esc
    /// clears what's typed, then goes back to What goes here?. False: not its own.
    fn choosing_key(&mut self, e: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let k = &e.keystroke;
        if k.modifiers.platform || k.modifiers.alt || k.modifiers.function {
            return false;
        }
        let ctrl = k.modifiers.control;
        match k.key.as_str() {
            "down" if !ctrl => self.step(1, cx),
            "n" if ctrl => self.step(1, cx),
            "up" if !ctrl => self.step(-1, cx),
            "p" if ctrl => self.step(-1, cx),
            _ if ctrl => return false,
            "enter" => {
                let rows = self.choices();
                if let Some(i) = self.current(&rows) {
                    self.choose(i, cx);
                }
            }
            "escape" if self.query.is_empty() => cx.emit(ProjectsEvent::Back),
            "escape" => {
                self.query.clear();
                self.at = None;
                cx.notify();
            }
            "backspace" => {
                self.query.pop();
                self.at = None;
                cx.notify();
            }
            _ => {
                let typed = k.key_char.clone().unwrap_or_default();
                if typed.is_empty() || typed.chars().any(char::is_control) {
                    return false;
                }
                self.query.push_str(&typed);
                self.at = None;
                cx.notify();
            }
        }
        true
    }

    // MARK: drawing

    fn node(&mut self, id: u64, role: Role, label: String, selected: bool, click: bool) -> impl IntoElement + use<> {
        self.meta.insert(id, Meta { role, label, selected, click, adjust: false });
        track(&self.rects, id)
    }

    fn button(
        &mut self,
        aid: u64,
        text: &str,
        on: bool,
        p: &Palette,
        cx: &mut Context<Self>,
        f: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> AnyElement {
        let tag = self.node(aid, if on { Role::Tab } else { Role::Button }, text.to_string(), on, true);
        div()
            .id(("projects-button", aid as usize))
            .relative()
            .px_2()
            .py_1()
            .rounded_md()
            .cursor_pointer()
            .text_color(if on { p.text } else { p.dim })
            .when(on, |d| d.bg(p.surface).border_1().border_color(p.edge))
            .child(tag)
            .child(text.to_string())
            .on_click(cx.listener(move |v, _, _, cx| f(v, cx)))
            .into_any_element()
    }

    /// Back as Swift's back chevron: an icon button (Tokens.swift HoverTarget: at least 24 pt, the text colour at 0.08
    /// under the pointer) whose help tag says where it goes and its key, as AssetDetailView's help(_:_:) words it:
    /// "Back to Projects (⎋)".
    fn back_chevron(&mut self, what: &str, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let help: SharedString = help(what).into();
        let tag = self.node(A_BACK, Role::Button, what.to_string(), false, true);
        let hover = tokens::alpha(p.text, Fill::HOVER_TARGET);
        div()
            .id("projects-back")
            .relative()
            .flex_none()
            .size(pt(Parts::HOVER_TARGET))
            .flex()
            .items_center()
            .justify_center()
            .rounded(pt(Radius::CHIP))
            .cursor_pointer()
            .hover(move |d| d.bg(hover))
            .child(tag)
            .child(icon("chevron.left").color(p.text))
            .tooltip(next_ui::tip(help))
            .on_click(cx.listener(|v, _, _, cx| v.back(cx)))
            .into_any_element()
    }

    /// The board's header is its view picker, with the back chevron before it when it was opened from the list: no
    /// title, as the panel's strip and the band name the project already. The list's and a task's keep theirs.
    fn header(&mut self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let title = match &self.page {
            Page::List => Some("Projects".to_string()),
            Page::Project => None,
            Page::Roadmap => Some("Roadmap".to_string()),
            Page::Task(_) => Some(self.task().map(|t| format!("{} · {}", t.r#ref, task_title(t))).unwrap_or_default()),
        };
        // the board's picker stands on the board with no line under it (ProjectBoard.swift, mac-board-*.png); the list's and
        // a task's header keep theirs
        let mut row = div()
            .flex()
            .items_center()
            .gap_2()
            .px_3()
            .py_2()
            .when(!matches!(self.page, Page::Project), |d| d.border_b_1().border_color(p.edge));
        let back = match self.page {
            Page::Task(_) => Some("Back to the board"),
            Page::Project if self.from_list => Some("Back to Projects"),
            Page::Roadmap => self.roadmap_back(),
            _ => None,
        };
        if let Some(what) = back {
            row = row.child(self.back_chevron(what, p, cx));
        }
        if let Some(title) = title {
            let head = self.node(A_HEAD, Role::Heading, title.clone(), false, false);
            row = row.child(
                div().relative().flex_1().min_w_0().truncate().font_weight(gpui::FontWeight::SEMIBOLD).text_size(rems(1.1)).child(head).child(title),
            );
        }
        // dd-tasks: the projects list opens the Roadmap (roadmap.rs)
        if self.page == Page::List && !self.chooser {
            row = row.child(self.roadmap_button(p, cx));
        }
        if self.page == Page::Project {
            // the view's picker as ProjectBoard's (ProjectBoard.swift:231), a segmented control: the picked segment in the
            // theme's chrome with the sky's colour on it (black on white by day, white on black by night), the others on
            // the track's quaternary
            let mut track = div().flex().items_center().p(pt(1.)).rounded(pt(Radius::CHIP)).bg(p.quaternary);
            for (i, tab) in Tab::ALL.into_iter().enumerate() {
                let on = self.tab == tab;
                let tag = self.node(A_TAB0 + i as u64, Role::Tab, tab.title().to_string(), on, true);
                track = track.child(
                    div()
                        .id(("projects-view", i))
                        .relative()
                        .px(pt(10.))
                        .py(pt(2.))
                        .rounded(pt(Radius::CHIP - 1.))
                        .typed(TypeStyle::Body, p)
                        .text_color(if on { p.top } else { p.text })
                        .when(on, |d| d.bg(p.chrome))
                        .cursor_pointer()
                        .child(tag)
                        .child(tab.title())
                        .on_click(cx.listener(move |v, _, _, cx| v.set_tab(tab, cx))),
                );
            }
            row = row.child(track);
        }
        row.into_any_element()
    }

    fn toast(&mut self, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let text = self.notice.clone()?;
        let failed = self.failed;
        let tag = self.node(A_NOTICE, Role::Status, text.clone(), false, false);
        let mut row = div()
            .relative()
            .flex()
            .items_center()
            .gap_2()
            .px_3()
            .py_1()
            .bg(p.surface)
            .border_t_1()
            .border_color(p.edge)
            .child(tag)
            .when(failed, |d| d.text_color(p.alert).border_color(p.alert))
            .child(div().flex_1().child(text));
        let replan_undo = self.tab == Tab::Timeline && self.page == Page::Project && self.replanned.is_some();
        if self.moved.is_some() || replan_undo {
            row = row.child(self.button(A_UNDO, "Undo", false, p, cx, |v, cx| v.undo(cx)));
        }
        Some(row.into_any_element())
    }

    // "Which project?"

    /// ProjectChooser (ProjectPane.swift:582) in KeyPicker's look: in the panel's middle, Space.xl in, its title in the
    /// headline, then (Space.m down, at most 320 wide) a 30 pt field on a faint chip with the magnifier, then the rows
    /// Space.xs apart, each 30 pt: a project's key tile at 22 pt and its name, then Add a project board with a plus, in
    /// the accent and on nothing. The row Return picks is the accent at 22% with its edge at 60%, the others faint; the
    /// pointer moves it, as Swift's onHover. Loading…, while core hasn't answered and there's nothing to list; why they
    /// couldn't load, in the caption over it, when there's none.
    fn which(&mut self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let empty = self.projects.is_empty();
        let load = self.board.borrow().projects_load();
        let failure = match load {
            ListLoad::Loading if empty => {
                let loading = self.loading(p);
                return div().size_full().flex().items_center().justify_center().child(loading).into_any_element();
            }
            ListLoad::Failed { why, .. } if empty => Some(why),
            _ => None,
        };
        let rows = self.choices();
        let on = self.current(&rows);
        let mut list = div().flex().flex_col().gap(pt(Space::XS)).w_full();
        for (i, r) in rows.iter().enumerate() {
            let picked = on == Some(i);
            let action = r.key.is_none();
            let tag = self.node(A_PICK0 + i as u64, Role::ListItem, r.title.clone(), picked, true);
            let mark = match &r.key {
                Some(k) => project_key(k, 22.).into_any_element(),
                None => div().flex().flex_none().justify_center().w(pt(18.)).child(icon("plus").color(p.accent)).into_any_element(),
            };
            let rest = if action { 0. } else { FIELD };
            list = list.child(
                div()
                    .id(("projects-choice", i))
                    .relative()
                    .flex()
                    .items_center()
                    .gap(pt(Space::S))
                    .px(pt(Space::S))
                    .min_h(pt(Parts::PANEL_STRIP))
                    .rounded(pt(Radius::CHIP))
                    .border_1()
                    .border_color(tokens::alpha(p.accent, if picked { PICKED_EDGE } else { 0. }))
                    .bg(if picked { tokens::alpha(p.accent, PICKED) } else { tokens::alpha(p.text, rest) })
                    .cursor_pointer()
                    .typed(TypeStyle::Body, p)
                    .text_color(if action { p.accent } else { p.text })
                    .child(tag)
                    .child(mark)
                    .child(div().flex_1().min_w_0().truncate().child(r.title.clone()))
                    .on_hover(cx.listener(move |v, inside: &bool, _, cx| {
                        if *inside && v.at != Some(i) {
                            v.at = Some(i);
                            cx.notify();
                        }
                    }))
                    .on_click(cx.listener(move |v, _, window, cx| {
                        window.focus(&v.focus);
                        v.choose(i, cx);
                    })),
            );
        }
        let typed = !self.query.is_empty();
        let find = self.node(A_FIND, Role::SearchInput, if typed { self.query.clone() } else { FIND.into() }, false, false);
        let field = div()
            .relative()
            .flex()
            .items_center()
            .gap(pt(Space::S))
            .w_full()
            .px(pt(Space::S))
            .h(pt(Parts::PANEL_STRIP))
            .rounded(pt(Radius::CHIP))
            .bg(tokens::alpha(p.text, FIELD))
            .typed(TypeStyle::Body, p)
            .text_color(if typed { p.text } else { p.dim })
            .child(find)
            .child(icon("magnifyingglass").color(p.faint))
            .child(div().flex_1().min_w_0().truncate().child(if typed { self.query.clone() } else { FIND.to_string() }));
        let title = self.node(A_WHICH, Role::Heading, WHICH.into(), false, false);
        div()
            .id("projects-which")
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(pt(Space::M))
            .p(pt(Space::XL))
            .overflow_y_scroll()
            .children(failure.map(|why| div().typed(TypeStyle::Caption, p).text_color(p.dim).text_center().child(why)))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(pt(Space::M))
                    .w_full()
                    .max_w(pt(320.))
                    .child(div().relative().typed(TypeStyle::Headline, p).text_color(p.text).child(title).child(WHICH))
                    .child(div().flex().flex_col().gap(pt(Space::XS)).w_full().child(field).child(list)),
            )
            .into_any_element()
    }

    // the projects list

    /// The projects as ProjectsView lists them (ProjectViews.swift:36), each a ProjectRow (:121): its key's tile, its
    /// name over "Active · 6 open · team mb", its lead's face and how much is done as a ring. Picked, the theme's tint
    /// behind it as a list's picked row (PaneBackdrop.swift:103): the accent while it has the keys, else the highlight.
    fn list(&mut self, p: &Palette, keys: bool, cx: &mut Context<Self>) -> AnyElement {
        let mut col = div().id("projects-list").flex().flex_col().px(pt(Shell::ROW_INSET)).py(pt(Space::S)).size_full().overflow_y_scroll();
        let people = self.board.borrow().members();
        for (ix, pr) in self.projects.clone().iter().enumerate() {
            let line = model::project_line(pr);
            let share = pr.progress.as_option().map(model::done_share);
            let lead = pr.lead.as_option().map(|l| l.name.clone()).filter(|n| !n.is_empty());
            let label = format!("{}, {}, {}", pr.key, title_of(pr), line);
            let tag = self.node(A_PROJ0 + ix as u64, Role::ListItem, label, ix == self.picked, true);
            let key = pr.key.clone();
            let tint = if keys { p.accent } else { p.highlight };
            col = col.child(
                div()
                    .id(("project-row", ix))
                    .relative()
                    .flex()
                    .items_center()
                    .gap(pt(Space::M))
                    .px(pt(Shell::ROW_INSET))
                    .py(pt(Space::XS + 2.))
                    .rounded(pt(Radius::CONTROL))
                    .cursor_pointer()
                    .when(ix == self.picked, |d| d.bg(tokens::alpha(tint, Fill::CHIP)))
                    .child(tag)
                    .child(project_key(&pr.key, 40.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(pt(2.))
                            .child(div().truncate().typed(TypeStyle::Body, p).font_weight(gpui::FontWeight::SEMIBOLD).child(title_of(pr)))
                            .child(div().truncate().typed(TypeStyle::Subheadline, p).text_color(p.dim).child(line)),
                    )
                    .when_some(lead, |d, l| d.child(face(&*self.board.borrow(), &people, &l, 24., p)))
                    .when_some(share, |d, s| d.child(progress_ring(s, 28., p)))
                    .on_click(cx.listener(move |v, _, _, cx| {
                        v.picked = ix;
                        v.open_with_list(&key, cx);
                    })),
            );
        }
        if self.projects.is_empty() {
            // with none to list, ProjectsView's overlay (ProjectViews.swift:76): why they couldn't load, else Loading…
            // until core first answers, else ContentUnavailableView; each in the middle
            let load = self.board.borrow().projects_load();
            let state = match load {
                ListLoad::Loading => self.loading(p),
                ListLoad::Failed { why, offline } => self.load_failed(&why, offline, p, cx),
                ListLoad::Loaded => div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(pt(Space::M))
                    .p(pt(Space::XL))
                    .max_w(pt(420.))
                    .child(icon("rectangle.split.3x1").size(44.).color(p.dim))
                    .child(div().typed(TypeStyle::Title2, p).font_weight(gpui::FontWeight::BOLD).child("No projects yet"))
                    .child(
                        div()
                            .typed(TypeStyle::Callout, p)
                            .text_color(p.dim)
                            .text_center()
                            .child("A project made with pointman projects apply or by an agent shows here."),
                    )
                    .into_any_element(),
            };
            return div().size_full().flex().items_center().justify_center().child(state).into_any_element();
        }
        col.into_any_element()
    }

    /// A kept Project panel while its project's still to come (ProjectPane.swift:448): Loading… in its middle, as the
    /// board's own, else why the projects couldn't load, with Try Again.
    fn waiting_for(&mut self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let load = self.board.borrow().projects_load();
        let state = match load {
            ListLoad::Failed { why, offline } => self.load_failed(&why, offline, p, cx),
            _ => self.loading(p),
        };
        div().size_full().flex().items_center().justify_center().child(state).into_any_element()
    }

    /// LoadingView (LoadStates.swift:159): "Loading…" in callout, secondary (no MarkLoader in Next yet).
    fn loading(&mut self, p: &Palette) -> AnyElement {
        let tag = self.node(A_LOAD, Role::Label, "Loading…".into(), false, false);
        div().relative().typed(TypeStyle::Callout, p).text_color(p.dim).child(tag).child("Loading…").into_any_element()
    }

    /// LoadFailedView (LoadStates.swift:173): its symbol at 44 pt, secondary; the title in title 2 bold; what happened in
    /// callout, centred; Try Again as an ink button (Tokens.swift:262: the highlight, in the sky's top colour), Space.xs
    /// further down; Space.xl in, at most 420 wide.
    fn load_failed(&mut self, why: &str, offline: bool, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let (symbol, title, note) = failed_words(why, offline);
        let tag = self.node(A_LOAD, Role::Group, format!("{title}. {note}"), false, false);
        let retry = self.node(A_RETRY, Role::Button, "Try Again".into(), false, true);
        div()
            .relative()
            .flex()
            .flex_col()
            .items_center()
            .gap(pt(Space::M))
            .p(pt(Space::XL))
            .max_w(pt(420.))
            .child(tag)
            .child(icon(symbol).size(44.).color(p.dim))
            .child(div().typed(TypeStyle::Title2, p).font_weight(gpui::FontWeight::BOLD).text_color(p.text).text_center().child(title))
            .child(div().typed(TypeStyle::Callout, p).text_color(p.dim).text_center().child(note))
            .child(
                div()
                    .id("projects-retry")
                    .relative()
                    .mt(pt(Space::XS))
                    .px(pt(10.))
                    .py(pt(3.))
                    .rounded(pt(Radius::CHIP))
                    .bg(p.highlight)
                    .typed(TypeStyle::Body, p)
                    .text_color(p.top)
                    .cursor_pointer()
                    .child(retry)
                    .child("Try Again")
                    .on_click(cx.listener(|v, _, _, cx| v.reload(cx))),
            )
            .into_any_element()
    }

    // a project's board

    /// The board as KanbanView lays it out on the Mac (ProjectBoard.swift:617): every column side by side Space.m apart,
    /// 248 wide (176 when it's empty), on the pane itself, in one scroll view; each its mark, name and count over its
    /// cards Space.s apart, or a dashed box to drop one in. A pane narrower than the columns scrolls sideways to them,
    /// they never shrink: the row is as wide and as tall as its columns (a flex item that keeps its size), since a
    /// block child would be the pane's width and the scroll view, sized by its child, would have nothing to scroll.
    fn board(&mut self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let mut cols = div().flex().flex_none().items_start().gap(pt(Space::M)).px(pt(Space::L)).pb(pt(Space::XL)).pt(pt(Space::S));
        let mut card_ix = 0usize;
        let people = self.board.borrow().members();
        for (ci, cat) in Cat::COLUMNS.into_iter().enumerate() {
            let mine: Vec<Task> = self.tasks.iter().filter(|t| model::task_cat(t) == cat).cloned().collect();
            let ctag = self.node(A_COL0 + ci as u64, Role::Group, format!("{}, {} tasks", cat.title(), mine.len()), false, false);
            let mut stack = div().flex().flex_col().gap(pt(Space::S));
            for t in &mine {
                let ix = card_ix;
                card_ix += 1;
                stack = stack.child(self.card(t, ix, &people, p, cx));
            }
            if mine.is_empty() {
                stack = stack.child(
                    div()
                        .min_h(pt(64.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(pt(Radius::CARD))
                        .border_1()
                        .border_dashed()
                        .border_color(p.edge)
                        .typed(TypeStyle::Subheadline, p)
                        .text_color(p.faint)
                        .child(if cat == Cat::Done { "Nothing done yet" } else { "Drop a card here" }),
                );
            }
            let target = cat;
            cols = cols.child(
                div()
                    .id(("projects-drop", ci))
                    .relative()
                    .flex()
                    .flex_col()
                    .gap(pt(Space::S))
                    .flex_none()
                    .w(pt(if mine.is_empty() { 176. } else { 248. }))
                    .rounded(pt(Radius::CARD))
                    .drag_over::<DragCard>({
                        let hi = tokens::alpha(p.accent, Fill::CHIP);
                        move |s, _, _, _| s.bg(hi)
                    })
                    .on_drop(cx.listener(move |v, d: &DragCard, _, cx| v.move_to(&d.id, target, cx)))
                    .child(ctag)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(pt(Space::S))
                            .px(pt(Space::XS))
                            .pt(pt(Space::S))
                            .child(column_dot(cat, 11., p))
                            .child(div().typed(TypeStyle::Subheadline, p).font_weight(gpui::FontWeight::SEMIBOLD).child(cat.title()))
                            // the count in the text face with its digits, not a code face (ProjectBoard.swift:639: .subheadline, .monospacedDigit())
                            .child(div().typed(TypeStyle::Subheadline, p).text_color(p.dim).child(format!("{}", mine.len()))),
                    )
                    .child(stack),
            );
        }
        div().id("projects-board").size_full().flex().items_start().overflow_scroll().child(cols).into_any_element()
    }

    /// A card as ProjectCard (ProjectBoard.swift:895): its ref and owner's face on top, then its title; Space.m by 10 in,
    /// on the surface, a card's corners, its edge (2 pt in the accent when it's the keys' card). Swift's one thing to know
    /// (CardStatus: waiting on you, at work, held, waiting) needs what core says of a task's people and holds, which
    /// Next's tasks don't carry yet; its dates are the Timeline's, not the card's.
    fn card(&mut self, t: &Task, ix: usize, people: &[next_board::Member], p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let item = model::task_item(t);
        let on = self.card.as_deref() == Some(t.id.as_str());
        let owner = item.owner.clone();
        let (symbol, kind) = model::kind_mark(&model::task_kind(t));
        let label = [Some(task_title(t)), Some(t.r#ref.clone()), Some(kind.clone()), owner.clone()].into_iter().flatten().collect::<Vec<_>>().join(", ");
        let tag = self.node(A_CARD0 + ix as u64, Role::ListItem, label.clone(), on, true);
        let id = task_key(t);
        let drag = DragCard { id: id.clone(), label: format!("{} {}", t.r#ref, task_title(t)) };
        div()
            .id(("projects-card", ix))
            .relative()
            .flex()
            .flex_col()
            .items_start()
            .gap(pt(6.))
            .px(pt(Space::M))
            .py(pt(10.))
            .rounded(pt(Radius::CARD))
            .bg(p.surface)
            .when(on, |d| d.border(gpui::px(2.)).border_color(p.accent))
            .when(!on, |d| d.border_1().border_color(p.edge))
            .cursor_pointer()
            .child(tag)
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(pt(6.))
                    // the ref in the text face, semibold (ProjectBoard.swift:897: .caption.weight(.semibold), .monospacedDigit()), not a code face
                    .child(div().typed(TypeStyle::Caption, p).font_weight(gpui::FontWeight::SEMIBOLD).text_color(p.dim).child(t.r#ref.clone()))
                    // KindMark (ProjectBoard.swift:1108): its symbol, small, then the kind, in caption, secondary
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(pt(3.))
                            .typed(TypeStyle::Caption, p)
                            .text_color(p.dim)
                            .child(icon(symbol).size(TypeStyle::Caption.size() * 0.8).color(p.dim))
                            .child(kind),
                    )
                    .child(div().flex_1())
                    .when_some(owner, |d, o| d.child(face(&*self.board.borrow(), people, &o, 20., p))),
            )
            .child(div().typed(TypeStyle::Subheadline, p).font_weight(gpui::FontWeight::SEMIBOLD).child(task_title(t)))
            .on_drag(drag, |d, _, _, cx| cx.new(|_| DragGhost(d.label.clone())))
            .on_click(cx.listener(move |v, _, _, cx| {
                v.card = Some(id.clone());
                v.open_task(&id, cx);
            }))
            .into_any_element()
    }

    // a task's detail

    /// dd-tasks: the task's card as Swift's (card.rs), its comments under it and the box to add one (comments.rs)
    fn detail(&mut self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let Some(t) = self.task().cloned() else { return div().p_4().child("No such task").into_any_element() };
        let card = self.card_page(&t, p, cx);
        self.with_comments(card, &t, p, cx)
    }

    // the Timeline (A)

    fn frac(&self, d: Day) -> f32 {
        (Day::between(self.origin, d) as f64 / self.days) as f32
    }

    /// A mark on a track: positions are fractions of the track's width, so a zoom is just a different window.
    fn mark_el(&self, m: &Mark, band: f32, p: &Palette) -> Option<AnyElement> {
        let l = self.frac(m.span.0);
        let r = self.frac(m.span.1.adding(1));
        if r <= 0.0 || l >= 1.0 {
            return None;
        }
        let colour = match m.look {
            Look::Done => p.done,
            Look::AtWork => p.accent,
            Look::Planned => p.dim,
            Look::Late => p.alert,
        };
        let top = (band - 0.9) / 2.0;
        if m.summary {
            return Some(
                div()
                    .absolute()
                    .top(rems((band - 0.25) / 2.0))
                    .left(relative(l))
                    .w(relative(r - l))
                    .h(rems(0.25))
                    .rounded_full()
                    .bg(fade(colour, if m.look == Look::Planned { 0.6 } else { 0.9 }))
                    .into_any_element(),
            );
        }
        if m.dot() {
            return Some(div().absolute().top(rems((band - 0.6) / 2.0)).left(relative(l)).w(rems(0.6)).h(rems(0.6)).rounded_full().bg(colour).into_any_element());
        }
        let len = (Day::between(m.span.0, m.span.1) + 1) as f32;
        let mut bar = div().absolute().top(rems(top)).left(relative(l)).w(relative(r - l)).h(rems(0.9)).rounded_md();
        bar = match m.look {
            Look::Done => bar.bg(fade(colour, 0.5)),
            Look::Planned => bar.border_1().border_color(colour),
            Look::AtWork | Look::Late => bar.bg(fade(colour, 0.25)),
        };
        // at work: the days worked so far (or an epic's done share) filled in
        let fill = match (m.worked, m.share) {
            (_, Some(s)) => Some((0.0, s as f32)),
            (Some((a, b)), None) => Some((Day::between(m.span.0, a) as f32 / len, (Day::between(a, b) + 1) as f32 / len)),
            _ => None,
        };
        if let (Some((x, w)), Look::AtWork | Look::Late) = (fill, m.look) {
            bar = bar.child(div().absolute().top_0().h_full().left(relative(x)).w(relative(w.min(1.0 - x))).rounded_md().bg(colour));
        }
        Some(bar.into_any_element())
    }

    fn timeline(&mut self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let today = self.today;
        let rows = self.plan().timeline(today, self.unscheduled);
        const LABEL: f32 = 16.0;
        // the zoom's stops and the window's moves
        let mut bar = div().flex().items_center().gap_1().px_3().py_1();
        for (i, stop) in [Stop::Week, Stop::Month, Stop::Quarter].into_iter().enumerate() {
            let on = gantt::Stop::at(self.days, false) == Some(stop);
            bar = bar.child(self.button(A_STOP0 + i as u64, stop.title(), on, p, cx, move |v, cx| v.set_stop(stop, cx)));
        }
        bar = bar
            // dd-tasks: the fourth stop, the Roadmap (roadmap.rs)
            .child(self.roadmap_stop(p, cx))
            .child(self.button(A_ZOOM_OUT, "Zoom out", false, p, cx, |v, cx| v.zoom_by(gantt::zoom::STEP, cx)))
            .child(self.button(A_ZOOM_IN, "Zoom in", false, p, cx, |v, cx| v.zoom_by(1.0 / gantt::zoom::STEP, cx)))
            .child(div().flex_1())
            .child(self.button(A_EARLIER, "Earlier", false, p, cx, |v, cx| v.shift(-1, cx)))
            .child(self.button(A_TODAY, "Today", false, p, cx, |v, cx| v.go_today(cx)))
            .child(self.button(A_LATER, "Later", false, p, cx, |v, cx| v.shift(1, cx)));
        // the axis: each Monday in the window
        let mut axis = div().relative().h(rems(1.25)).flex_1().overflow_hidden();
        let last = self.origin.adding(self.days as i32 + 1);
        let mut d = self.origin.week();
        let every = if self.days > 100.0 { 4 } else if self.days > 50.0 { 2 } else { 1 };
        let mut n = 0;
        while d <= last {
            if d >= self.origin && n % every == 0 {
                axis = axis.child(
                    div().absolute().left(relative(self.frac(d))).text_size(rems(0.65)).text_color(p.dim).child(format!("{} {}", d.civil().2, d.month_name())),
                );
            }
            d = d.adding(7);
            n += 1;
        }
        let today_x = self.frac(today);
        let mut body = div().id("projects-gantt").flex().flex_col().flex_1().overflow_y_scroll();
        for (ix, r) in rows.iter().enumerate() {
            let h = r.height();
            let words = r.words.clone().unwrap_or_default();
            let label = match r.kind {
                RowKind::Unscheduled => format!("{}, {} tasks, {}", r.title, r.count, if r.open { "shown" } else { "hidden" }),
                _ => [Some(r.title.clone()), r.r#ref.clone(), Some(words.clone())].into_iter().flatten().collect::<Vec<_>>().join(", "),
            };
            let aid = if r.kind == RowKind::Unscheduled { A_UNSCHED } else { A_GROW0 + ix as u64 };
            let tag = self.node(aid, if r.kind == RowKind::Unscheduled { Role::Button } else { Role::ListItem }, label, false, true);
            let mut track_el = div().relative().flex_1().h_full().overflow_hidden();
            // a held end: the bar as it would be, drawn while the drag lasts
            let held = self.grip.clone().filter(|g| g.0 == r.id);
            let bar_now = match (&held, &r.bar) {
                (Some((_, side, days)), Some(b)) => Some(b.moved(*side, *days)),
                _ => r.bar.clone(),
            };
            let mark = match (&held, &bar_now) {
                (Some(_), Some(b)) => Some(b.mark(today, r.mark.as_ref().and_then(|m| m.share))),
                _ => r.mark.clone(),
            };
            if let Some(m) = mark.as_ref().and_then(|m| self.mark_el(m, h, p)) {
                track_el = track_el.child(m);
            }
            if let (true, Some(b)) = (self.can_replan(r), bar_now.as_ref()) {
                let ends = [
                    (Side::Left, b.plan_start, b.left_end()),
                    (Side::Right, b.plan_end.unwrap_or(b.plan_start).adding(1), b.right_end()),
                ];
                for (k, (side, edge, end)) in ends.into_iter().enumerate() {
                    let x = self.frac(edge);
                    if !(0.0..=1.0).contains(&x) {
                        continue;
                    }
                    let day = if side == Side::Left { edge } else { edge.adding(-1) };
                    let what = if end == End::Start { "start" } else { "target" };
                    let who = r.r#ref.clone().unwrap_or_else(|| r.title.clone());
                    let gid = A_GRIP0 + ix as u64 * 2 + k as u64;
                    self.meta.insert(gid, Meta { role: Role::Slider, label: format!("{who} {what}, {}", day.short()), selected: held.is_some(), click: false, adjust: true });
                    let item = r.id.clone();
                    track_el = track_el.child(
                        div()
                            .id(("projects-grip", gid as usize))
                            .absolute()
                            .top_0()
                            .h_full()
                            .left(relative(x))
                            .ml(rems(-0.35))
                            .w(rems(0.7))
                            .cursor_col_resize()
                            .when(held.as_ref().is_some_and(|g| g.1 == side), |d| d.child(div().absolute().top_0().h_full().left(rems(0.3)).w(rems(0.1)).bg(p.accent)))
                            .child(track(&self.rects, gid))
                            .on_drag(Grip { item, side }, |_, _, _, cx| cx.new(|_| NoPreview)),
                    );
                }
                let id = r.id.clone();
                track_el = track_el.on_drag_move(cx.listener(move |v, e: &gpui::DragMoveEvent<Grip>, _, cx| {
                    let Some(g) = e.dragged_item().downcast_ref::<Grip>().filter(|g| g.item == id) else { return };
                    let at = f32::from(e.event.position.x - e.bounds.origin.x) / f32::from(e.bounds.size.width).max(1.0);
                    let (item, side) = (g.item.clone(), g.side);
                    v.drag_to(&item, side, at, cx);
                }));
            }
            if (0.0..1.0).contains(&today_x) {
                track_el = track_el.child(div().absolute().top_0().h_full().left(relative(today_x)).w(rems(0.1)).bg(fade(p.accent, 0.8)));
            }
            let id = r.id.clone();
            let kind = r.kind;
            let heading = r.kind == RowKind::Epic || r.kind == RowKind::Unscheduled;
            let text = match r.kind {
                RowKind::Unscheduled => format!("{} ({}) {}", r.title, r.count, if r.open { "▾" } else { "▸" }),
                _ => r.title.clone(),
            };
            body = body.child(
                div()
                    .id(("projects-grow", ix))
                    .relative()
                    .flex()
                    .items_center()
                    .h(rems(h))
                    .cursor_pointer()
                    .child(tag)
                    .child(
                        div()
                            .w(rems(LABEL))
                            .pl(rems(if r.kind == RowKind::Task { 1.25 } else { 0.5 }))
                            .pr_2()
                            .truncate()
                            .text_size(rems(0.8))
                            .when(heading, |d| d.font_weight(gpui::FontWeight::SEMIBOLD))
                            .when(r.mark.is_none() && kind == RowKind::Task, |d| d.text_color(p.dim))
                            .child(text),
                    )
                    .child(track_el)
                    .on_click(cx.listener(move |v, _, _, cx| match kind {
                        RowKind::Unscheduled => {
                            v.unscheduled = !v.unscheduled;
                            cx.notify();
                        }
                        RowKind::Task => v.open_task(&id, cx),
                        RowKind::Epic | RowKind::Initiative | RowKind::Project => {}
                    })),
            );
        }
        if rows.is_empty() {
            body = body.child(div().p_4().text_color(p.dim).child("Nothing scheduled yet"));
        }
        div()
            .flex()
            .flex_col()
            .size_full()
            .child(bar)
            .child(div().flex().child(div().w(rems(LABEL))).child(axis).px_0())
            .child(body)
            .into_any_element()
    }

    // the Schedule (C)

    fn schedule(&mut self, p: &Palette, _cx: &mut Context<Self>) -> AnyElement {
        let today = self.today;
        let (groups, window, burn) = {
            let plan = self.plan();
            let groups = plan.schedule(today);
            let window = gantt::window(&groups, today);
            let burn = gantt::sprint_on(&self.sprints, today).map(|s| plan.burn_up(s, today));
            (groups, window, burn)
        };
        let mut col = div().id("projects-schedule").flex().flex_col().gap_2().p_3().size_full().overflow_y_scroll();
        if let Some(b) = burn {
            col = col.child(self.burn_up(&b, p));
        }
        let total = (Day::between(window.0, window.1) + 1) as f32;
        let at = |d: Day| Day::between(window.0, d) as f32 / total;
        let mut ix = 0usize;
        for g in &groups {
            col = col.child(
                div()
                    .flex()
                    .gap_2()
                    .pt_2()
                    .px_1()
                    .text_size(rems(0.75))
                    .text_color(p.dim)
                    .child(div().font_weight(gpui::FontWeight::SEMIBOLD).child(g.title.to_uppercase()))
                    .child(format!("{}", g.rows.len())),
            );
            let mut card = div().flex().flex_col().rounded_md().bg(p.surface).border_1().border_color(p.edge);
            for (i, r) in g.rows.iter().enumerate() {
                let (said, word) = words::status(&r.bar, today);
                let colour = match word {
                    words::Word::Late => p.alert,
                    words::Word::Today => p.accent,
                    words::Word::Done => p.done,
                    words::Word::Quiet => p.dim,
                };
                let label = [Some(r.item.title.clone()), Some(r.item.r#ref.clone()), r.item.owner.clone(), Some(said.clone())]
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>()
                    .join(", ");
                let tag = self.node(A_SROW0 + ix as u64, Role::ListItem, label, false, true);
                // its bar on the one scale every row shares, today a tick
                let mut strip = div().relative().w(rems(6.)).h(rems(0.8)).flex_none().overflow_hidden().child(
                    div().absolute().top(rems(0.35)).left_0().w_full().h(rems(0.1)).bg(fade(p.dim, 0.3)),
                );
                if r.item.scheduled() {
                    let m = r.bar.mark(today, None);
                    let (l, rr) = (at(m.span.0), at(m.span.1.adding(1)));
                    let colour = match m.look {
                        Look::Done => fade(p.done, 0.6),
                        Look::AtWork => fade(p.accent, 0.9),
                        Look::Planned => fade(p.dim, 0.7),
                        Look::Late => fade(p.alert, 0.9),
                    };
                    strip = strip.child(div().absolute().top(rems(0.2)).left(relative(l)).w(relative((rr - l).max(0.04))).h(rems(0.4)).rounded_full().bg(colour));
                }
                if window.0 <= today && today <= window.1 {
                    strip = strip.child(div().absolute().top_0().h_full().left(relative(at(today))).w(rems(0.1)).bg(p.accent));
                }
                let id = r.item.id.clone();
                card = card.child(
                    div()
                        .id(("projects-srow", ix))
                        .relative()
                        .flex()
                        .items_center()
                        .gap_3()
                        .px_3()
                        .py_2()
                        .cursor_pointer()
                        .when(i > 0, |d| d.border_t_1().border_color(p.edge))
                        .child(tag)
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .child(div().truncate().font_weight(gpui::FontWeight::SEMIBOLD).child(r.item.title.clone()))
                                .child(div().truncate().text_size(rems(0.7)).text_color(p.dim).child(
                                    [Some(r.item.r#ref.clone()), r.item.owner.clone().map(|o| format!("@{o}"))].into_iter().flatten().collect::<Vec<_>>().join(" · "),
                                )),
                        )
                        .child(strip)
                        .child(
                            div()
                                .px_2()
                                .py_0p5()
                                .rounded_md()
                                .text_size(rems(0.7))
                                .text_color(colour)
                                .bg(fade(colour, 0.15))
                                .child(said),
                        )
                        .on_click(_cx.listener(move |v, _, _, cx| v.open_task(&id, cx))),
                );
                ix += 1;
            }
            col = col.child(card);
        }
        if groups.is_empty() {
            col = col.child(div().p_4().text_color(p.dim).child("Nothing scheduled: tasks with a target or a deadline show here"));
        }
        col.into_any_element()
    }

    /// The sprint's burn-up: a column a day for what is done, the scope along the top, the straight line to it in dots.
    fn burn_up(&mut self, b: &gantt::BurnUp, p: &Palette) -> AnyElement {
        let label = format!("{}, {} of {} done, {}", b.name, b.count, b.scope, b.pace);
        let tag = self.node(A_BURN, Role::Figure, label, false, false);
        let scope = b.scope.max(1) as f32;
        let mut chart = div().relative().flex().items_end().gap_0p5().w(rems(10.)).h(rems(2.6)).border_t_1().border_color(fade(p.dim, 0.6));
        for day in 0..b.days {
            let done = b.done.get(day as usize).copied();
            let ideal = b.scope as f32 * (day + 1) as f32 / b.days.max(1) as f32 / scope;
            chart = chart.child(
                div()
                    .relative()
                    .flex_1()
                    .h_full()
                    .flex()
                    .items_end()
                    .child(div().w_full().h(relative(done.map(|d| d as f32 / scope).unwrap_or(0.0))).bg(p.done))
                    .child(div().absolute().bottom(relative(ideal.min(1.0))).left_0().w_full().h(rems(0.08)).bg(fade(p.dim, 0.7))),
            );
        }
        div()
            .relative()
            .flex()
            .items_center()
            .gap_3()
            .p_3()
            .rounded_md()
            .bg(p.surface)
            .border_1()
            .border_color(p.edge)
            .child(tag)
            .child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .child(div().font_weight(gpui::FontWeight::SEMIBOLD).child(format!(
                        "{} · {}–{} {}",
                        b.name,
                        b.start.civil().2,
                        b.finish.civil().2,
                        b.finish.month_name()
                    )))
                    .child(div().text_size(rems(0.75)).text_color(p.dim).child(format!("{} of {} done · {}", b.count, b.scope, b.pace))),
            )
            .child(chart)
            .into_any_element()
    }

    /// The keys that work here now, for the window's hints bar (MB-1254).
    pub fn key_hints<'k>(&self, keys: &'k next_actions::Keys) -> Hints<'k> {
        let name = if self.key.is_empty() { "Projects".to_string() } else { self.key.clone() };
        let h = Hints::new(name, keys);
        if self.waiting() {
            return h;
        }
        if self.pick.is_some() {
            return h.picker("Choose");
        }
        if self.settings_open {
            return h.key(&["space"], "Auto mode").key(&["enter"], "Done");
        }
        if self.choosing() {
            return h.key(&["down", "up"], "Move").key(&["enter"], "Open").key(&["escape"], if self.query.is_empty() { "Back" } else { "Clear" });
        }
        if self.card_menu.is_some() {
            return h.key(&["escape"], "Close");
        }
        let task = |h: Hints<'k>| {
            h.key_said(&["cmd+right"], "Next column")
                .act_said(&["task.close_done"], "Close as done")
                .act(&["task.references"], "References")
                .act(&["task.move_project"], "Move to project")
        };
        let moves = |h: Hints<'k>, open: bool| h.key(&["down", "up"], "Move").when(open, |h| h.key(&["enter"], "Open"));
        match &self.page {
            Page::List => moves(h, !self.projects.is_empty()),
            Page::Project => match self.tab {
                Tab::Board => moves(h, self.card.is_some()).when(self.card.is_some(), task),
                Tab::Channels => moves(h, true),
                Tab::Timeline | Tab::Schedule => h,
            }
            .act(&["project.settings"], "Settings")
            .key(&["escape"], "Projects"),
            Page::Task(_) => task(h).when(!self.card_only, |h| h.key(&["escape"], "Back to the board")),
            Page::Roadmap => h.key(&["escape"], "Projects"),
        }
    }

    // MARK: keys

    fn key(&mut self, e: &KeyDownEvent, cx: &mut Context<Self>) {
        // waiting for its kept project: nothing to pick yet, so nothing it opens can replace
        if self.waiting() {
            return;
        }
        // dd-tasks: the picker's keys first while it's up (task_pick.rs)
        if self.pick.is_some() && self.pick_key(e, cx) {
            return;
        }
        // dd-tasks: the settings' keys while they're up (project_settings.rs)
        if self.settings_open && self.settings_key(e, cx) {
            return;
        }
        if self.choosing() && self.choosing_key(e, cx) {
            return;
        }
        let k = e.keystroke.key.as_str();
        let cmd = e.keystroke.modifiers.platform;
        match (k, cmd, self.page.clone()) {
            // dd-tasks: a card's open menu closes first (card.rs)
            ("escape", _, _) if self.card_menu.is_some() => {
                self.card_menu = None;
                cx.notify();
            }
            ("escape", _, Page::List) => {}
            // dd-tasks: a card alone has no board behind it to go back to
            ("escape", _, _) if self.card_only => {}
            ("escape", _, _) => self.back(cx),
            ("right", true, Page::Project) | ("right", true, Page::Task(_)) => self.move_next(cx),
            ("=", true, _) | ("+", true, _) => self.zoom_by(1.0 / gantt::zoom::STEP, cx),
            ("-", true, _) => self.zoom_by(gantt::zoom::STEP, cx),
            ("down", false, Page::List) => {
                self.picked = (self.picked + 1).min(self.projects.len().saturating_sub(1));
                cx.notify();
            }
            ("up", false, Page::List) => {
                self.picked = self.picked.saturating_sub(1);
                cx.notify();
            }
            ("enter", _, Page::List) => {
                if let Some(key) = self.projects.get(self.picked).map(|p| p.key.clone()) {
                    self.open_with_list(&key, cx);
                }
            }
            ("enter", _, Page::Project) if self.tab == Tab::Board => {
                if let Some(id) = self.card.clone() {
                    self.open_task(&id, cx);
                }
            }
            ("enter", _, Page::Project) if self.tab == Tab::Channels => self.open_picked_channel(cx),
            ("down", false, Page::Project) if self.tab == Tab::Channels => self.step_channel(1, cx),
            ("up", false, Page::Project) if self.tab == Tab::Channels => self.step_channel(-1, cx),
            ("down", false, Page::Project) | ("up", false, Page::Project) if self.tab == Tab::Board => {
                let ids: Vec<String> = Cat::COLUMNS
                    .iter()
                    .flat_map(|c| self.tasks.iter().filter(move |t| model::task_cat(t) == *c).map(task_key))
                    .collect();
                let at = self.card.as_ref().and_then(|c| ids.iter().position(|i| i == c));
                let next = match (at, k) {
                    (None, _) => 0,
                    (Some(i), "down") => (i + 1).min(ids.len().saturating_sub(1)),
                    (Some(i), _) => i.saturating_sub(1),
                };
                self.card = ids.get(next).cloned();
                cx.notify();
            }
            _ => {}
        }
    }
}

/// A project's key in a rounded tile, coloured from the key so it's the same everywhere (ProjectKey, ProjectBoard.swift:811).
fn project_key(key: &str, size: f32) -> gpui::Div {
    let tint = key_tint(key);
    div()
        .flex_none()
        .size(pt(size))
        .flex()
        .items_center()
        .justify_center()
        .rounded(pt(size * 0.26))
        .bg(tokens::alpha(tint, Fill::CHIP))
        .text_color(tint)
        .font_family(tokens::SANS)
        .font_weight(gpui::FontWeight::BOLD)
        .text_size(pt(size * if key.chars().count() > 2 { 0.28 } else { 0.34 }))
        .child(key.to_string())
}

/// The key's own colour: a hue from its letters, at Swift's saturation 0.55 and brightness 0.75.
fn key_tint(key: &str) -> Rgba {
    let hash = key.chars().fold(0i64, |h, c| (h.wrapping_mul(31).wrapping_add(c as i64)) & 0xFFFF);
    let hue = (hash % 360) as f32 / 360.0;
    let (s, v) = (0.55_f32, 0.75_f32);
    let l = v * (1.0 - s / 2.0);
    let sl = if l == 0.0 || l == 1.0 { 0.0 } else { (v - l) / l.min(1.0 - l) };
    gpui::hsla(hue, sl, l, 1.0).into()
}

/// How much of a project is done (ProgressRing, ProjectBoard.swift:831): a ring `size` points across, its track 3.5 pt
/// wide in the theme's track colour, done's share of it in green from the top.
fn progress_ring(share: f32, size: f32, p: &Palette) -> AnyElement {
    let (track, done) = (p.track, p.done);
    let share = share.clamp(0.0, 1.0);
    let face = gpui::canvas(
        |b, _, _| b,
        move |b: gpui::Bounds<gpui::Pixels>, _: gpui::Bounds<gpui::Pixels>, window, _| {
            let (w, h) = (f32::from(b.size.width), f32::from(b.size.height));
            let stroke = w * 3.5 / 28.0;
            let r = w.min(h) / 2.0 - stroke / 2.0;
            let (cx, cy) = (f32::from(b.origin.x) + w / 2.0, f32::from(b.origin.y) + h / 2.0);
            let arc = |to: f32, color: Rgba, window: &mut Window| {
                let steps = ((64.0 * to).ceil() as usize).max(1);
                let at = |k: usize| {
                    let a = -std::f32::consts::FRAC_PI_2 + std::f32::consts::TAU * to * k as f32 / steps as f32;
                    gpui::point(gpui::px(cx + r * a.cos()), gpui::px(cy + r * a.sin()))
                };
                let mut pb = gpui::PathBuilder::stroke(gpui::px(stroke));
                pb.move_to(at(0));
                for k in 1..=steps {
                    pb.line_to(at(k));
                }
                if let Ok(path) = pb.build() {
                    window.paint_path(path, color);
                }
            };
            arc(1.0, track, window);
            if share > 0.0 {
                arc(share, done, window);
            }
        },
    )
    .size_full();
    div().flex_none().size(pt(size)).child(face).into_any_element()
}

/// LoadFailedView's symbol, title and words (LoadStates.swift:173, LoadFailure.title): core out of reach is "You're offline",
/// and it tries again by itself; anything else is "Can't load" and core's words.
pub fn failed_words(why: &str, offline: bool) -> (&'static str, &'static str, String) {
    if offline {
        ("wifi.slash", "You're offline", format!("{why} It tries again by itself when you're back."))
    } else {
        ("exclamationmark.triangle", "Can't load", why.to_string())
    }
}

/// A column's mark (ColumnDot, ProjectBoard.swift:854): not started a dashed ring, to do a ring, in progress and in
/// review a ring filling in the accent, done a green dot. SF Symbols stand in for Swift's drawn shapes.
fn column_dot(cat: Cat, size: f32, p: &Palette) -> AnyElement {
    let (name, color) = match cat {
        Cat::Triage | Cat::Backlog => ("circle.dashed", p.dim),
        Cat::Todo => ("circle", p.dim),
        Cat::Active => ("circle.lefthalf.filled", p.accent),
        Cat::Review => ("circle.inset.filled", p.accent),
        Cat::Done => ("circle.fill", p.done),
        Cat::Dropped => ("xmark.circle", p.dim),
    };
    icon(name).size(size).weight(gpui::FontWeight::SEMIBOLD).color(color).into_any_element()
}

/// A lead's or owner's face, from only their handle: their picture, an agent's rounded square (files::handle_face).
fn face(board: &dyn next_board::Board, people: &[next_board::Member], handle: &str, size: f32, p: &Palette) -> gpui::Div {
    let (picture, agent) = next_board::files::handle_face(board, people, handle);
    next_posts::post::face_with(handle, handle, agent, picture, size, p)
}

fn title_of(p: &Project) -> String {
    p.work.as_option().map(|w| w.title.clone()).unwrap_or_default()
}

fn task_title(t: &Task) -> String {
    t.work.as_option().map(|w| w.title.clone()).unwrap_or_default()
}

/// Back's help: where it goes, then `projects.back`'s keys, as AssetDetailView's help(_:_:) words a control's.
fn help(what: &str) -> String {
    let keys = actions().into_iter().find(|a| a.id == "projects.back").map(|a| a.defaults.iter().map(|t| t.symbol()).collect::<Vec<_>>().join(" or "));
    match keys.filter(|k| !k.is_empty()) {
        Some(k) => format!("{what} ({k})"),
        None => what.to_string(),
    }
}

impl Focusable for ProjectsView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for ProjectsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        forget(&self.rects, A_ROOT..A_END);
        self.meta.clear();
        a11y::request(window, cx);
        // dd-tasks: ⎋ in the comment box gives the keys back to the card (comments.rs)
        if std::mem::take(&mut self.keys_back) {
            window.focus(&self.focus);
        }
        // dd-tasks: Delete…'s question (task_close.rs)
        self.ask_delete_now(window, cx);
        if self.grip.is_some() && !cx.has_active_drag() {
            self.grip = None;
        }
        let p = palette(cx).clone();
        if self.chooser && self.page == Page::List {
            // the projects as the board has them now: "Which project?" lists those that came after it opened
            self.projects = self.board.borrow().projects();
        }
        // "Which project?" stands alone in its panel, as ProjectChooser does, and so does a kept project's Loading…:
        // no header over either
        let choosing = self.choosing();
        let waiting = self.waiting();
        let head = (!choosing && !waiting && !self.card_only).then(|| self.header(&p, cx));
        let body = match (&self.page, self.tab) {
            (Page::List, _) if waiting => self.waiting_for(&p, cx),
            (Page::List, _) if choosing => self.which(&p, cx),
            (Page::List, _) => self.list(&p, self.focus.is_focused(window), cx),
            (Page::Task(_), _) => self.detail(&p, cx),
            (Page::Project, Tab::Board) => self.board(&p, cx),
            (Page::Project, Tab::Timeline) => self.timeline(&p, cx),
            (Page::Project, Tab::Schedule) => self.schedule(&p, cx),
            (Page::Project, Tab::Channels) => self.channels_el(&p, self.focus.is_focused(window), cx),
            // dd-tasks (roadmap.rs)
            (Page::Roadmap, _) => self.roadmap_el(&p, cx),
        };
        let toast = self.toast(&p, cx);
        let root = self.node(A_ROOT, Role::Group, self.page_title(), false, false);
        div()
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .key_context("Projects")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|v, e: &KeyDownEvent, window, cx| {
                // dd-tasks: a comment being typed has the keys (comments.rs)
                if !v.typing_comment(window, cx) {
                    v.key(e, cx)
                }
            }))
            .on_mouse_down(gpui::MouseButton::Left, cx.listener(|v, _, window, _| window.focus(&v.focus)))
            .on_drop(cx.listener(|v, _: &Grip, _, cx| v.drop_grip(cx)))
            .child(root)
            .children(head)
            .child(div().flex_1().min_h_0().child(body))
            .children(toast)
            // dd-tasks: Duplicate of… and Move to Project…'s picker over it all (task_pick.rs)
            .children(self.pick_el(&p, cx))
            .children(self.settings_el(&p, cx))
    }
}

impl Screen for ProjectsView {
    fn rects(&self) -> Rects {
        self.rects.clone()
    }

    fn focus(&self, window: &Window, _cx: &App) -> Option<NodeId> {
        self.focus.is_focused(window).then_some(NodeId(A_ROOT))
    }

    fn fragment(&self, _cx: &App) -> Fragment {
        let rects = self.rects.borrow();
        let mut ids: Vec<u64> = self.meta.keys().copied().filter(|id| rects.contains_key(id)).collect();
        ids.sort();
        let mut nodes = vec![];
        for id in &ids {
            let m = &self.meta[id];
            let mut n = Node::new(m.role);
            n.set_label(m.label.clone());
            if m.selected {
                n.set_selected(true);
            }
            if m.click {
                n.add_action(A11yAction::Click);
            }
            if m.adjust {
                n.add_action(A11yAction::Increment);
                n.add_action(A11yAction::Decrement);
            }
            if let Some(b) = rects.get(id) {
                n.set_bounds(arect(*b));
            }
            nodes.push((NodeId(*id), n));
        }
        let mut root = Node::new(Role::Group);
        root.set_label(self.page_title());
        root.set_children(ids.iter().filter(|i| **i != A_ROOT).map(|i| NodeId(*i)).collect::<Vec<_>>());
        if let Some(b) = rects.get(&A_ROOT) {
            root.set_bounds(arect(*b));
        }
        nodes.retain(|(id, _)| id.0 != A_ROOT);
        nodes.push((NodeId(A_ROOT), root));
        Fragment { root: NodeId(A_ROOT), nodes, focus: None }
    }

    fn act(&mut self, req: &accesskit::ActionRequest, cx: &mut Context<Self>) -> bool {
        let id = req.target_node.0;
        if !(A_ROOT..A_END).contains(&id) {
            return false;
        }
        // a bar's end: a day later (Increment) or earlier (Decrement), as Swift's "End a day later"…
        if (A_GRIP0..A_GRIP0 + 2000).contains(&id) {
            let days = match req.action {
                A11yAction::Increment => 1,
                A11yAction::Decrement => -1,
                _ => return false,
            };
            let rows = self.plan().timeline(self.today, self.unscheduled);
            let Some(r) = rows.get(((id - A_GRIP0) / 2) as usize) else { return false };
            let side = if (id - A_GRIP0).is_multiple_of(2) { Side::Left } else { Side::Right };
            let item = r.id.clone();
            self.shift_end(&item, side, days, cx);
            return true;
        }
        if req.action != A11yAction::Click {
            return false;
        }
        match id {
            A_BACK => self.back(cx),
            A_UNDO => self.undo(cx),
            A_RETRY => self.reload(cx),
            A_ZOOM_OUT => self.zoom_by(gantt::zoom::STEP, cx),
            A_ZOOM_IN => self.zoom_by(1.0 / gantt::zoom::STEP, cx),
            A_TODAY => self.go_today(cx),
            A_EARLIER => self.shift(-1, cx),
            A_LATER => self.shift(1, cx),
            A_UNSCHED => {
                self.unscheduled = !self.unscheduled;
                cx.notify();
            }
            i if (A_TAB0..A_TAB0 + 4).contains(&i) => self.set_tab(Tab::ALL[(i - A_TAB0) as usize], cx),
            i if (A_STOP0..A_STOP0 + 3).contains(&i) => self.set_stop([Stop::Week, Stop::Month, Stop::Quarter][(i - A_STOP0) as usize], cx),
            // only while it asks: a panel waiting for its kept project has no rows to pick
            i if (A_PICK0..A_PICK0 + 1000).contains(&i) && self.choosing() => self.choose((i - A_PICK0) as usize, cx),
            i if (A_PICK0..A_PICK0 + 1000).contains(&i) => return false,
            i if (A_PROJ0..A_PROJ0 + 100).contains(&i) => {
                if let Some(key) = self.projects.get((i - A_PROJ0) as usize).map(|p| p.key.clone()) {
                    self.picked = (i - A_PROJ0) as usize;
                    self.open_with_list(&key, cx);
                }
            }
            i if (A_CARD0..A_CARD0 + 1000).contains(&i) => {
                // cards are numbered in the board's order: column by column
                let ids: Vec<String> = Cat::COLUMNS
                    .iter()
                    .flat_map(|c| self.tasks.iter().filter(move |t| model::task_cat(t) == *c).map(task_key))
                    .collect();
                if let Some(id) = ids.get((i - A_CARD0) as usize).cloned() {
                    self.open_task(&id, cx);
                }
            }
            i if (A_MOVE0..A_MOVE0 + 6).contains(&i) => {
                if let Page::Task(id) = self.page.clone() {
                    self.card_menu = None;
                    self.move_to(&id, Cat::COLUMNS[(i - A_MOVE0) as usize], cx);
                }
            }
            // dd-tasks: the card's state pill and ⋯ (card.rs)
            card::A_STATE => self.toggle_card_menu(card::CardMenu::State, cx),
            card::A_CARD_MORE => self.toggle_card_menu(card::CardMenu::More, cx),
            i if card::clicks(i) => return self.card_click(i, cx),
            i if task_pick::clicks(i) => return self.pick_click(i, cx),
            i if project_settings::clicks(i) => return self.settings_click(i, cx),
            i if roadmap::clicks(i) => return self.road_click(i, cx),
            i if channels::clicks(i) => return self.channel_click(i, cx),
            i if (A_GROW0..A_GROW0 + 1000).contains(&i) => {
                let rows = self.plan().timeline(self.today, self.unscheduled);
                if let Some(r) = rows.get((i - A_GROW0) as usize).filter(|r| r.kind == RowKind::Task) {
                    let id = r.id.clone();
                    self.open_task(&id, cx);
                }
            }
            i if (A_SROW0..A_SROW0 + 1000).contains(&i) => {
                let groups = self.plan().schedule(self.today);
                if let Some(r) = groups.iter().flat_map(|g| &g.rows).nth((i - A_SROW0) as usize) {
                    let id = r.item.id.clone();
                    self.open_task(&id, cx);
                }
            }
            _ => return false,
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::TestAppContext;

    fn setup(cx: &mut TestAppContext) -> Entity<ProjectsView> {
        cx.update(|cx| next_theme::install(cx, "night"));
        let board = next_board::fixture();
        let day = Day::ymd(2026, 11, 7);
        let v = cx.update(|cx| view(board, cx));
        v.update(cx, |v, _| v.today = day);
        v
    }

    #[gpui::test]
    fn the_list_opens_a_projects_board(cx: &mut TestAppContext) {
        let v = setup(cx);
        v.read_with(cx, |v, _| {
            assert!(v.in_list());
            assert_eq!(v.projects.len(), 4);
        });
        v.update(cx, |v, cx| v.open_with_list("VEL", cx));
        v.read_with(cx, |v, _| {
            assert_eq!(v.page_title(), "VEL · Board");
            assert_eq!(v.tasks().len(), 14);
        });
        v.update(cx, |v, cx| v.back(cx));
        v.read_with(cx, |v, _| assert!(v.in_list()));
    }

    /// The board's header (Swift's back chevron, no title): opened from the list, the chevron before the view picker,
    /// and it and ⎋ go back to the list; opened with no list behind it (a panel kept on a project), no chevron, and ⎋
    /// leaves the board where it is. A task keeps its title, with the chevron back to the board.
    #[gpui::test]
    fn the_board_has_back_only_when_it_was_opened_from_the_list(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "day"));
        let (host, cx) = cx.add_window_view(|_, cx| Host(view(next_board::fixture(), cx)));
        let v = host.read_with(cx, |h, _| h.0.clone());
        cx.update(|window, cx| window.focus(&v.read(cx).focus));
        let shown = |cx: &mut gpui::VisualTestContext, id: u64| {
            cx.update(|window, cx| window.draw(cx).clear());
            v.read_with(cx, |v, _| v.rects.borrow().contains_key(&id).then(|| v.meta[&id].label.clone()))
        };
        let left = |cx: &mut gpui::VisualTestContext, id: u64| v.read_with(cx, |v, _| f32::from(v.rects.borrow()[&id].left()));
        let press = |id: u64| accesskit::ActionRequest { action: A11yAction::Click, target_tree: accesskit::TreeId::ROOT, target_node: NodeId(id), data: None };
        let vel = v.read_with(cx, |v, _| v.projects.iter().position(|p| p.key == "VEL").expect("VEL in the fixture")) as u64;
        assert_eq!(shown(cx, A_BACK), None, "the list has nothing to go back to");
        assert_eq!(shown(cx, A_HEAD).as_deref(), Some("Projects"));

        // from its row in the list
        v.update(cx, |v, cx| assert!(v.act(&press(A_PROJ0 + vel), cx)));
        assert_eq!(shown(cx, A_BACK).as_deref(), Some("Back to Projects"));
        assert_eq!(shown(cx, A_HEAD), None, "no title: the panel's strip and the band name the project");
        assert_eq!(shown(cx, A_TAB0).as_deref(), Some("Board"));
        assert!(left(cx, A_BACK) < left(cx, A_TAB0), "the chevron comes before the view picker");
        assert_eq!(help("Back to Projects"), "Back to Projects (⎋)", "its help tag names ⎋");
        cx.simulate_keystrokes("escape");
        v.read_with(cx, |v, _| assert!(v.in_list(), "⎋ goes back to the list"));
        v.update(cx, |v, cx| assert!(v.act(&press(A_PROJ0 + vel), cx)));
        v.update(cx, |v, cx| assert!(v.act(&press(A_BACK), cx)));
        v.read_with(cx, |v, _| assert!(v.in_list(), "and so does the chevron"));

        // with no list behind it (a panel kept on a project)
        v.update(cx, |v, cx| v.open_project("VEL", cx));
        assert_eq!(shown(cx, A_BACK), None, "no list behind it");
        assert_eq!(shown(cx, A_HEAD), None);
        cx.simulate_keystrokes("escape");
        v.read_with(cx, |v, _| assert_eq!(v.open_key(), Some("VEL"), "⎋ leaves the board as it is"));

        // a task keeps its title; its chevron goes back to the board
        v.update(cx, |v, cx| v.open_task("task_1837", cx));
        assert_eq!(shown(cx, A_BACK).as_deref(), Some("Back to the board"));
        assert!(shown(cx, A_HEAD).is_some_and(|t| t.starts_with("VEL-37 · ")));
        cx.simulate_keystrokes("escape");
        v.read_with(cx, |v, _| assert_eq!(v.page_title(), "VEL · Board"));
        assert_eq!(shown(cx, A_BACK), None, "still none: it wasn't opened from the list");
    }

    #[gpui::test]
    fn dropping_a_card_moves_its_task_and_undo_puts_it_back(cx: &mut TestAppContext) {
        let v = setup(cx);
        v.update(cx, |v, cx| v.open_project("VEL", cx));
        v.update(cx, |v, cx| v.move_to("task_1838", Cat::Active, cx));
        v.read_with(cx, |v, _| {
            let t = v.tasks().iter().find(|t| t.id == "task_1838").unwrap();
            assert_eq!(model::task_cat(t), Cat::Active);
            assert_eq!(v.notice.as_deref(), Some("VEL-38 moved to In progress"));
        });
        v.update(cx, |v, cx| v.undo(cx));
        v.read_with(cx, |v, _| {
            let t = v.tasks().iter().find(|t| t.id == "task_1838").unwrap();
            assert_eq!(model::task_cat(t), Cat::Todo);
            assert_eq!(v.notice.as_deref(), Some("VEL-38 is back in Todo"));
        });
        // ⌘→ moves the picked card one column on
        v.update(cx, |v, cx| {
            v.card = Some("task_1838".into());
            v.move_next(cx);
        });
        v.read_with(cx, |v, _| assert_eq!(model::task_cat(v.task().unwrap()), Cat::Active));
        // moving to where it is does nothing
        v.update(cx, |v, cx| {
            v.notice = None;
            v.move_to("task_1838", Cat::Active, cx);
        });
        v.read_with(cx, |v, _| assert!(v.notice.is_none()));
    }

    #[gpui::test]
    fn a_task_opens_its_detail_and_the_gantt_follows_the_zoom(cx: &mut TestAppContext) {
        let v = setup(cx);
        v.update(cx, |v, cx| {
            v.open_project("VEL", cx);
            v.open_task("task_1837", cx);
        });
        v.read_with(cx, |v, _| {
            assert_eq!(v.page_title(), "VEL-37");
            assert_eq!(v.task().unwrap().r#ref, "VEL-37");
        });
        v.update(cx, |v, cx| {
            v.back(cx);
            v.set_tab(Tab::Timeline, cx);
        });
        let (days, origin) = v.read_with(cx, |v, _| (v.days, v.origin));
        assert!((7.0..=104.7).contains(&days));
        v.update(cx, |v, cx| v.zoom_by(gantt::zoom::STEP, cx));
        v.read_with(cx, |v, _| assert!(v.days > days || v.days == gantt::Stop::Quarter.days() * 1.15));
        v.update(cx, |v, cx| v.set_stop(Stop::Week, cx));
        v.read_with(cx, |v, _| assert_eq!(v.days, 14.0));
        v.update(cx, |v, cx| v.go_today(cx));
        v.read_with(cx, |v, _| assert!(v.origin <= v.today && v.today <= v.origin.adding(14)));
        let _ = origin;
    }

    #[test]
    fn its_actions_are_named() {
        let ids: Vec<String> = actions().into_iter().map(|a| a.id).collect();
        assert!(ids.iter().all(|i| i.starts_with("projects.")));
        assert!(ids.contains(&"projects.move_next".to_string()));
    }

    #[test]
    fn its_node_ids_stay_in_its_range() {
        for id in [A_ROOT, A_BACK, A_UNDO, A_LOAD, A_RETRY, A_PROJ0, A_COL0, A_CARD0 + 999, A_FIELD0, A_MOVE0 + 5, A_GROW0 + 999, A_SROW0 + 999, A_GRIP0 + 1999] {
            assert!((120_000..130_000).contains(&id), "{id}");
        }
        assert_eq!(A_END, 130_000);
    }

    struct Host(Entity<ProjectsView>);
    impl Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            gpui::div().size_full().child(self.0.clone())
        }
    }

    /// A drawn window on the fixture's VEL Timeline, the fixture's board kept to tell it what core says.
    fn timeline(cx: &mut TestAppContext) -> (Entity<ProjectsView>, std::rc::Rc<std::cell::RefCell<next_board::FixtureBoard>>, &mut gpui::VisualTestContext) {
        cx.update(|cx| next_theme::install(cx, "night"));
        let fixture = std::rc::Rc::new(std::cell::RefCell::new(next_board::FixtureBoard::new()));
        let board: SharedBoard = fixture.clone();
        let (host, cx) = cx.add_window_view(|_, cx| Host(view(board, cx)));
        cx.simulate_resize(gpui::size(gpui::px(1400.), gpui::px(900.)));
        let v = host.read_with(cx, |h, _| h.0.clone());
        v.update(cx, |v, cx| {
            v.today = Day::ymd(2026, 11, 7);
            v.open_project("VEL", cx);
            v.set_tab(Tab::Timeline, cx);
            v.set_stop(Stop::Month, cx);
            v.go_today(cx);
        });
        cx.update(|window, cx| {
            next_ui::a11y::attach_untethered(window, cx, "test");
            next_ui::a11y::add_screen(cx, &v);
            window.draw(cx).clear();
        });
        (v, fixture, cx)
    }

    fn row_of(v: &Entity<ProjectsView>, cx: &mut gpui::VisualTestContext, r: &str) -> usize {
        v.read_with(cx, |v, _| v.plan().timeline(v.today, v.unscheduled).iter().position(|x| x.r#ref.as_deref() == Some(r)).expect("the row"))
    }

    fn day_of(t: &Task, end: End) -> Option<Day> {
        let w = t.work.as_option()?;
        let d = if end == End::Start { w.start.as_option() } else { w.target.as_option() }?;
        Some(Day::ymd(d.year, d.month as u32, d.day as u32))
    }

    fn vel(fixture: &std::rc::Rc<std::cell::RefCell<next_board::FixtureBoard>>, r: &str) -> Task {
        use next_board::Board;
        fixture.borrow().tasks("VEL").into_iter().find(|t| t.r#ref == r).unwrap()
    }

    #[gpui::test]
    fn a_bars_end_drags_to_a_day_shows_as_it_goes_and_undo_puts_it_back(cx: &mut TestAppContext) {
        use gpui::{Modifiers, MouseButton, point};
        let (v, fixture, cx) = timeline(cx);
        assert_eq!(day_of(&vel(&fixture, "VEL-37"), End::Target), Some(Day::ymd(2026, 11, 13)));
        let ix = row_of(&v, cx, "VEL-37");
        let rect = |cx: &mut gpui::VisualTestContext, id: u64| v.read_with(cx, |v, _| v.rects.borrow().get(&id).copied()).unwrap_or_else(|| panic!("{id} drawn"));
        let grip = rect(cx, A_GRIP0 + ix as u64 * 2 + 1);
        let label = v.read_with(cx, |v, _| v.meta[&(A_GRIP0 + ix as u64 * 2 + 1)].label.clone());
        assert_eq!(label, "VEL-37 target, Fri 13 Nov", "its right end is its target");
        // a day's width on the track: the track is the row less its name
        let row = rect(cx, A_GROW0 + ix as u64);
        let days = v.read_with(cx, |v, _| v.days) as f32;
        let track = f32::from(row.size.width) - 16.0 * 16.0;
        let day = gpui::px(track / days);
        let at = grip.center();
        let none = Modifiers::default();
        cx.simulate_mouse_down(at, MouseButton::Left, none);
        cx.simulate_mouse_move(point(at.x + gpui::px(4.), at.y), Some(MouseButton::Left), none);
        cx.simulate_mouse_move(point(at.x + day * 2.0, at.y + gpui::px(10.)), Some(MouseButton::Left), none);
        cx.update(|window, cx| window.draw(cx).clear());
        let held = v.read_with(cx, |v, _| v.grip.clone());
        assert_eq!(held, Some(("task_1837".to_string(), Side::Right, 2)), "two days on, the pointer off the row's middle");
        assert_eq!(day_of(&vel(&fixture, "VEL-37"), End::Target), Some(Day::ymd(2026, 11, 13)), "nothing written while it's held");
        let held_label = v.read_with(cx, |v, _| v.meta[&(A_GRIP0 + ix as u64 * 2 + 1)].label.clone());
        assert_eq!(held_label, "VEL-37 target, Sun 15 Nov", "the bar drawn as it would be");
        cx.simulate_mouse_up(point(at.x + day * 2.0, at.y), MouseButton::Left, none);
        cx.update(|window, cx| window.draw(cx).clear());
        assert_eq!(day_of(&vel(&fixture, "VEL-37"), End::Target), Some(Day::ymd(2026, 11, 15)), "let go: written");
        v.read_with(cx, |v, _| {
            assert!(v.grip.is_none());
            assert_eq!(v.notice.as_deref(), Some("VEL-37 target moved to Sun 15 Nov"));
            assert_eq!(v.page_title(), "VEL · Timeline", "a drag doesn't open the task");
        });
        assert_eq!(fixture.borrow().acts(), ["UpdateTask VEL-37 work.target=2026-11-15 revision=1"]);
        v.update(cx, |v, cx| v.undo(cx));
        assert_eq!(day_of(&vel(&fixture, "VEL-37"), End::Target), Some(Day::ymd(2026, 11, 13)), "Undo: the day it had");
        assert_eq!(fixture.borrow().acts()[1], "UpdateTask VEL-37 work.target=2026-11-13 revision=2");
        v.read_with(cx, |v, _| assert_eq!(v.notice.as_deref(), Some("VEL-37 target is back to Fri 13 Nov")));
    }

    #[gpui::test]
    fn a_bars_ends_move_a_day_at_a_time_from_the_accessibility_tree(cx: &mut TestAppContext) {
        let (v, fixture, cx) = timeline(cx);
        let ix = row_of(&v, cx, "VEL-37");
        let left = NodeId(A_GRIP0 + ix as u64 * 2);
        let nodes = cx.update(|window, cx| next_ui::a11y::nodes(cx, window.window_handle().window_id()));
        let n = nodes.iter().find(|(id, _)| *id == left).map(|(_, n)| n.clone()).expect("the left end is in the tree");
        assert_eq!(n.label(), Some("VEL-37 start, Fri 6 Nov"));
        assert!(n.supports_action(A11yAction::Increment) && n.supports_action(A11yAction::Decrement));
        let ask = |action| accesskit::ActionRequest { action, target_tree: accesskit::TreeId::ROOT, target_node: left, data: None };
        v.update(cx, |v, cx| assert!(v.act(&ask(A11yAction::Increment), cx)));
        assert_eq!(day_of(&vel(&fixture, "VEL-37"), End::Start), Some(Day::ymd(2026, 11, 7)), "a day later");
        v.update(cx, |v, cx| assert!(v.act(&ask(A11yAction::Decrement), cx)));
        v.update(cx, |v, cx| assert!(v.act(&ask(A11yAction::Decrement), cx)));
        assert_eq!(day_of(&vel(&fixture, "VEL-37"), End::Start), Some(Day::ymd(2026, 11, 5)), "then two earlier");
        // a done task's bar has no ends to move
        let done = row_of(&v, cx, "VEL-29");
        cx.update(|window, cx| window.draw(cx).clear());
        let has = v.read_with(cx, |v, _| v.meta.contains_key(&(A_GRIP0 + done as u64 * 2)));
        assert!(!has, "done: what happened, not a plan");
    }

    #[gpui::test]
    fn a_write_core_turns_down_goes_back_and_says_why_where_undo_was(cx: &mut TestAppContext) {
        use next_board::Board;
        let (v, fixture, cx) = timeline(cx);
        fixture.borrow_mut().refuse_writes(Some("not yours to change"));
        let ix = row_of(&v, cx, "VEL-37");
        let ask = accesskit::ActionRequest { action: A11yAction::Increment, target_tree: accesskit::TreeId::ROOT, target_node: NodeId(A_GRIP0 + ix as u64 * 2 + 1), data: None };
        v.update(cx, |v, cx| assert!(v.act(&ask, cx)));
        assert_eq!(day_of(&vel(&fixture, "VEL-37"), End::Target), Some(Day::ymd(2026, 11, 14)), "shown at once");
        // the app's next look: what core turned down comes back, put back already
        let lines = fixture.borrow_mut().take_refused();
        assert_eq!(lines, ["Couldn't move VEL-37's target: not yours to change"]);
        v.update(cx, |v, cx| v.refused(&lines[0], cx));
        cx.update(|window, cx| window.draw(cx).clear());
        v.read_with(cx, |v, _| {
            assert_eq!(v.notice.as_deref(), Some("Couldn't move VEL-37's target: not yours to change"));
            assert!(v.failed && v.replanned.is_none(), "nothing to undo");
            assert!(!v.rects.borrow().contains_key(&A_UNDO), "no Undo by it");
            let it = v.items.iter().find(|i| i.r#ref == "VEL-37").unwrap();
            assert_eq!(it.target, Some(Day::ymd(2026, 11, 13)), "the bar is back");
        });
        // a move on the board, the same
        v.update(cx, |v, cx| {
            v.set_tab(Tab::Board, cx);
            v.move_to("task_1838", Cat::Active, cx);
        });
        let lines = fixture.borrow_mut().take_refused();
        assert_eq!(lines, ["Couldn't move VEL-38: not yours to change"]);
        v.update(cx, |v, cx| v.refused(&lines[0], cx));
        v.read_with(cx, |v, _| {
            let t = v.tasks().iter().find(|t| t.id == "task_1838").unwrap();
            assert_eq!(model::task_cat(t), Cat::Todo, "back in its column");
            assert!(v.moved.is_none());
        });
    }

    #[gpui::test]
    fn the_trees_focus_is_the_board_while_it_has_the_keys(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "night"));
        let (host, cx) = cx.add_window_view(|_, cx| Host(view(next_board::fixture(), cx)));
        let v = host.read_with(cx, |h, _| h.0.clone());
        cx.update(|window, cx| {
            next_ui::a11y::attach_untethered(window, cx, "test");
            next_ui::a11y::add_screen(cx, &v);
            window.focus(&v.read(cx).focus);
            window.draw(cx).clear();
            assert_eq!(next_ui::a11y::focused(cx, window), NodeId(A_ROOT));
        });
    }

    /// With no projects, as ProjectsView's overlay (ProjectViews.swift:76): "Loading…" until core first answers, then why
    /// they couldn't load with Try Again (LoadFailedView), and once core has answered with none, "No projects yet".
    #[gpui::test]
    fn with_no_projects_the_list_says_its_loading_or_why_it_couldnt(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "night"));
        let fixture = std::rc::Rc::new(std::cell::RefCell::new(next_board::FixtureBoard::new().with_mode(next_board::FixtureMode::Empty)));
        fixture.borrow_mut().loads.insert("projects".into(), ListLoad::Loading);
        let board: SharedBoard = fixture.clone();
        let (host, cx) = cx.add_window_view(|_, cx| Host(view(board, cx)));
        let v = host.read_with(cx, |h, _| h.0.clone());
        let shown = |cx: &mut gpui::VisualTestContext, id: u64| {
            cx.update(|window, cx| window.draw(cx).clear());
            v.read_with(cx, |v, _| v.rects.borrow().contains_key(&id).then(|| v.meta[&id].label.clone()))
        };
        assert_eq!(shown(cx, A_LOAD).as_deref(), Some("Loading…"));
        assert_eq!(shown(cx, A_RETRY), None, "nothing to try again yet");
        fixture.borrow_mut().loads.insert("projects".into(), ListLoad::Failed { why: "The board isn't answering.".into(), offline: true });
        assert_eq!(shown(cx, A_LOAD).as_deref(), Some("You're offline. The board isn't answering. It tries again by itself when you're back."));
        assert_eq!(shown(cx, A_RETRY).as_deref(), Some("Try Again"));
        // core answers, none yet: Try Again reads it
        fixture.borrow_mut().loads.remove("projects");
        let ask = accesskit::ActionRequest { action: A11yAction::Click, target_tree: accesskit::TreeId::ROOT, target_node: NodeId(A_RETRY), data: None };
        v.update(cx, |v, cx| assert!(v.act(&ask, cx)));
        assert_eq!((shown(cx, A_LOAD), shown(cx, A_RETRY)), (None, None), "No projects yet");
        assert_eq!(failed_words("not yours", false), ("exclamationmark.triangle", "Can't load", "not yours".to_string()));
    }

    /// A board in a pane narrower than its columns (a project panel beside a thread): each column stays 248 wide (176
    /// when it's empty) and the board scrolls sideways to the last one, as KanbanView does (ProjectBoard.swift:617).
    #[gpui::test]
    fn a_narrow_boards_columns_keep_their_width_and_it_scrolls_sideways(cx: &mut TestAppContext) {
        use gpui::{Modifiers, ScrollDelta, ScrollWheelEvent, TouchPhase, point, px};
        cx.update(|cx| next_theme::install(cx, "night"));
        let (host, cx) = cx.add_window_view(|_, cx| Host(view(next_board::fixture(), cx)));
        let pane = 520.;
        cx.simulate_resize(gpui::size(px(pane), px(700.)));
        let v = host.read_with(cx, |h, _| h.0.clone());
        v.update(cx, |v, cx| v.open_project("VEL", cx));
        cx.update(|window, cx| window.draw(cx).clear());
        let col = |cx: &mut gpui::VisualTestContext, ci: usize| {
            v.read_with(cx, |v, _| v.rects.borrow().get(&(A_COL0 + ci as u64)).copied()).unwrap_or_else(|| panic!("column {ci} drawn"))
        };
        let want: Vec<f32> = v.read_with(cx, |v, _| {
            Cat::COLUMNS.iter().map(|c| if v.tasks().iter().any(|t| model::task_cat(t) == *c) { 248. } else { 176. }).collect()
        });
        assert!(want.contains(&248.), "the fixture's VEL has cards");
        for (ci, w) in want.iter().enumerate() {
            let got = f32::from(col(cx, ci).size.width);
            assert!((got - w).abs() < 0.5, "column {ci} is {got} wide, not {w}: it shrank to the pane");
        }
        let last = Cat::COLUMNS.len() - 1;
        assert!(f32::from(col(cx, last).left()) > pane, "the last column starts off the pane");
        // a long sideways swipe over the board
        let at = point(px(pane / 2.), px(400.));
        cx.simulate_mouse_move(at, None, Modifiers::default());
        cx.simulate_event(ScrollWheelEvent {
            position: at,
            delta: ScrollDelta::Pixels(point(px(-5000.), px(0.))),
            modifiers: Modifiers::default(),
            touch_phase: TouchPhase::Moved,
        });
        cx.update(|window, cx| window.draw(cx).clear());
        let first = f32::from(col(cx, 0).right());
        assert!(first < 0., "the first column has gone off to the left (its right edge at {first})");
        let right = f32::from(col(cx, last).right());
        assert!((right - (pane - Space::L)).abs() < 0.5, "the last column is on the pane, Space.l from its edge: {right}");
    }

    /// KeyPicks.score and filtered: a start beats a word's start beats anywhere; a key matches as a name does; Add a
    /// project board stays last whatever it scores.
    #[test]
    fn what_is_typed_narrows_the_projects_best_first_with_add_last() {
        assert_eq!((score("Velocity", "vel"), score("Go to market", "mar"), score("Message Board", "ssa"), score("Velocity", "x")), (Some(3), Some(2), Some(1), None));
        let row = |key: &str, title: &str| Choice { key: Some(key.into()), title: title.into() };
        let rows = vec![row("MB", "Message Board"), row("AGC", "Agent clients"), row("GTM", "Go to market"), Choice { key: None, title: ADD.into() }];
        let titles = |q: &str| filtered(rows.clone(), q).into_iter().map(|c| c.title).collect::<Vec<_>>();
        assert_eq!(titles(""), ["Message Board", "Agent clients", "Go to market", ADD]);
        assert_eq!(titles("gtm"), ["Go to market"], "by its key");
        // "a": Agent clients at its start (3), the others somewhere in them (1) in the list's order; Add (3) still last
        assert_eq!(titles("a"), ["Agent clients", "Message Board", "Go to market", ADD]);
        assert_eq!(titles("add"), [ADD]);
    }

    /// "Which project?" (ProjectChooser in KeyPicker's look): a Project panel with no project yet asks for one, with no
    /// header over it. Return picks the first project until ↑↓ move it, never Add a project board on its own; typing
    /// narrows the rows and puts the pick back on the first; Add, picked, says it isn't in Next yet; Esc clears what's
    /// typed, then says Back (to What goes here?); a project picked opens its board with no list behind it.
    #[gpui::test]
    fn a_project_panel_asks_which_project_by_keyboard(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "day"));
        let (host, cx) = cx.add_window_view(|_, cx| Host(chooser(next_board::fixture(), cx)));
        let v = host.read_with(cx, |h, _| h.0.clone());
        cx.update(|window, cx| window.focus(&v.read(cx).focus));
        let heard = std::rc::Rc::new(std::cell::RefCell::new(vec![]));
        let h2 = heard.clone();
        cx.update(|_, cx| cx.subscribe(&v, move |_, e: &ProjectsEvent, _| h2.borrow_mut().push(e.clone())).detach());
        let shown = |cx: &mut gpui::VisualTestContext, id: u64| {
            cx.update(|window, cx| window.draw(cx).clear());
            v.read_with(cx, |v, _| v.rects.borrow().contains_key(&id).then(|| v.meta[&id].label.clone()))
        };
        let keys = |cx: &mut gpui::VisualTestContext| v.read_with(cx, |v, _| v.choices().into_iter().map(|c| c.key).collect::<Vec<_>>());
        let picked = |cx: &mut gpui::VisualTestContext| {
            v.read_with(cx, |v, _| {
                let rows = v.choices();
                v.current(&rows).map(|i| rows[i].key.clone())
            })
        };

        assert!(v.read_with(cx, |v, _| v.choosing()));
        assert_eq!(shown(cx, A_WHICH).as_deref(), Some(WHICH));
        assert_eq!(shown(cx, A_FIND).as_deref(), Some(FIND));
        assert_eq!(shown(cx, A_HEAD), None, "no header over it");
        let all = keys(cx);
        assert_eq!(all.len(), 5, "the fixture's 4 projects, then Add: {all:?}");
        assert_eq!(all.last(), Some(&None), "Add a project board is last");
        assert_eq!(shown(cx, A_PICK0 + 4).as_deref(), Some(ADD));
        let first = all[0].clone();
        assert_eq!(picked(cx), Some(first.clone()), "Return picks the first project");

        // ↑ at the top stays; ↓ to the end lands on Add, and goes no further
        cx.simulate_keystrokes("up");
        assert_eq!(picked(cx), Some(first.clone()));
        cx.simulate_keystrokes("down down down down down down");
        assert_eq!(picked(cx), Some(None));

        // typing narrows (a key as a name) and puts the pick back on the first
        cx.simulate_keystrokes("g t m");
        assert_eq!(v.read_with(cx, |v, _| v.query().to_string()), "gtm");
        assert_eq!(keys(cx), [Some("GTM".to_string())]);
        assert_eq!(shown(cx, A_FIND).as_deref(), Some("gtm"));
        cx.simulate_keystrokes("backspace backspace backspace");
        assert_eq!(keys(cx), all, "all of them again");

        // Add, when it's all that's left of what's typed: Return picks it, and it says it isn't in Next yet
        cx.simulate_keystrokes("a d d");
        assert_eq!(keys(cx), [None]);
        cx.simulate_keystrokes("enter");
        v.read_with(cx, |v, _| {
            assert_eq!(v.notice.as_deref(), Some("Add a project board: not in Pointman yet"));
            assert!(v.choosing(), "still asking");
        });

        // Esc clears what's typed, then goes back to What goes here?
        cx.simulate_keystrokes("escape");
        assert_eq!(v.read_with(cx, |v, _| v.query().to_string()), "");
        assert!(heard.borrow().is_empty());
        cx.simulate_keystrokes("escape");
        assert_eq!(*heard.borrow(), [ProjectsEvent::Back]);

        // Return opens the first project's board, with no list behind it
        cx.simulate_keystrokes("enter");
        v.read_with(cx, |v, _| {
            assert_eq!(v.open_key().map(str::to_string), first);
            assert!(!v.choosing());
        });
        assert_eq!(shown(cx, A_BACK), None, "no list behind it");
        assert_eq!(shown(cx, A_TAB0).as_deref(), Some("Board"));
    }

    /// A drawn "Which project?" on a fixture whose projects haven't come yet (Loading), the fixture kept to change
    /// what the board has.
    #[allow(clippy::type_complexity)]
    fn waiting(
        cx: &mut TestAppContext,
    ) -> (Entity<ProjectsView>, std::rc::Rc<std::cell::RefCell<next_board::FixtureBoard>>, &mut gpui::VisualTestContext) {
        cx.update(|cx| next_theme::install(cx, "day"));
        let fixture = std::rc::Rc::new(std::cell::RefCell::new(next_board::FixtureBoard::new().with_mode(next_board::FixtureMode::Empty)));
        fixture.borrow_mut().loads.insert("projects".into(), ListLoad::Loading);
        let board: SharedBoard = fixture.clone();
        let (host, cx) = cx.add_window_view(|_, cx| Host(chooser(board, cx)));
        let v = host.read_with(cx, |h, _| h.0.clone());
        cx.update(|window, cx| window.focus(&v.read(cx).focus));
        (v, fixture, cx)
    }

    /// A Project panel kept on a project the board hasn't got yet says it's loading it (ProjectPane.swift:448), not
    /// "Which project?", and takes no keys meanwhile, so nothing picked there is replaced when its project opens; if the
    /// projects can't load, it says why, with Try Again; once the board has it, it opens (as the panels' sync asks).
    #[gpui::test]
    fn a_kept_panel_waiting_for_its_project_says_its_loading_not_which_project(cx: &mut TestAppContext) {
        let (v, fixture, cx) = waiting(cx);
        let shown = |cx: &mut gpui::VisualTestContext, id: u64| {
            cx.update(|window, cx| window.draw(cx).clear());
            v.read_with(cx, |v, _| v.rects.borrow().contains_key(&id).then(|| v.meta[&id].label.clone()))
        };
        v.update(cx, |v, cx| v.open_project("VEL", cx));
        v.read_with(cx, |v, _| {
            assert_eq!(v.wants(), Some("VEL"), "it waits for its project");
            assert_eq!(v.open_key(), None);
            assert!(!v.choosing(), "not asking");
        });
        assert_eq!(shown(cx, A_LOAD).as_deref(), Some("Loading…"));
        assert_eq!(shown(cx, A_WHICH), None, "no Which project? while it waits");
        assert_eq!(shown(cx, A_FIND), None);
        assert_eq!(shown(cx, A_HEAD), None, "no header over it");

        // keys meanwhile do nothing: nothing's typed or picked; nor does VoiceOver's press on a row
        cx.simulate_keystrokes("g t m enter down enter");
        let press = accesskit::ActionRequest { action: A11yAction::Click, target_tree: accesskit::TreeId::ROOT, target_node: NodeId(A_PICK0), data: None };
        v.update(cx, |v, cx| assert!(!v.act(&press, cx), "no row to press"));
        v.read_with(cx, |v, _| {
            assert_eq!(v.query(), "");
            assert_eq!((v.open_key(), v.wants()), (None, Some("VEL")));
        });

        // the projects can't load: why, with Try Again, still no Which project?
        fixture.borrow_mut().loads.insert("projects".into(), ListLoad::Failed { why: "The board isn't answering.".into(), offline: false });
        assert_eq!(shown(cx, A_RETRY).as_deref(), Some("Try Again"));
        assert_eq!(shown(cx, A_WHICH), None);

        // the board has it now: asked again, it opens its board, with no list behind it, and wants nothing more
        *fixture.borrow_mut() = next_board::FixtureBoard::new();
        v.update(cx, |v, cx| v.open_project("VEL", cx));
        v.read_with(cx, |v, _| assert_eq!((v.open_key(), v.wants()), (Some("VEL"), None)));
        assert_eq!(shown(cx, A_TAB0).as_deref(), Some("Board"));
        assert_eq!(shown(cx, A_BACK), None, "no list behind it");
    }

    /// Once the projects have loaded without the kept one, it asks "Which project?" with the projects that came since it
    /// opened; one picked ends the wait, so the panels' sync doesn't open the kept one over it.
    #[gpui::test]
    fn loaded_without_its_kept_project_it_asks_and_a_pick_ends_the_wait(cx: &mut TestAppContext) {
        let (v, fixture, cx) = waiting(cx);
        let shown = |cx: &mut gpui::VisualTestContext, id: u64| {
            cx.update(|window, cx| window.draw(cx).clear());
            v.read_with(cx, |v, _| v.rects.borrow().contains_key(&id).then(|| v.meta[&id].label.clone()))
        };
        v.update(cx, |v, cx| v.open_project("GONE", cx));
        assert_eq!(shown(cx, A_LOAD).as_deref(), Some("Loading…"));

        *fixture.borrow_mut() = next_board::FixtureBoard::new();
        assert_eq!(shown(cx, A_WHICH).as_deref(), Some(WHICH), "loaded without it: it asks");
        v.read_with(cx, |v, _| {
            assert!(v.choosing());
            assert_eq!(v.wants(), Some("GONE"), "still its project, should it come");
            assert_eq!(v.choices().len(), 5, "the fixture's 4 projects, come since it opened, then Add");
        });
        let first = v.read_with(cx, |v, _| v.choices()[0].key.clone());
        cx.simulate_keystrokes("enter");
        v.read_with(cx, |v, _| {
            assert_eq!(v.open_key().map(str::to_string), first, "the one picked");
            assert_eq!(v.wants(), None, "the wait's over");
        });
    }
}
