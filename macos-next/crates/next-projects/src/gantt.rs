//! The Gantt's maths, ported from the SwiftUI app (Gantt.swift, GanttSchedule.swift, GanttChart.swift's GanttWords):
//! days as the chart counts them, one item's bar and how it is drawn, the zoom stops, the Timeline's rows, the
//! Schedule's groups and window, the sprint's burn-up. Pure: no GPUI, no Board; `model.rs` feeds it.
//!
//! Every view draws the same facts. The plan runs from `start` (else its sprint's start, else its first day of work,
//! else when it was made) to `target` (else its deadline); what happened runs from `started_at` to `closed_at`, or to
//! today while it is open. One bar language: done a muted solid bar, at work the accent with how far along it is
//! filled, planned an outline, late in red; a day or less a dot; an epic a thin line across what is under it.

use std::cmp::Ordering;

/// A day as the chart counts them: whole days since 1970-01-01 (UTC), the week starting on Monday.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Day(pub i32);

impl Day {
    pub const FAR: Day = Day(i32::MAX / 2);

    pub fn ymd(y: i32, m: u32, d: u32) -> Day {
        // Howard Hinnant's days_from_civil
        let y = if m <= 2 { y - 1 } else { y } as i64;
        let era = y.div_euclid(400);
        let yoe = y.rem_euclid(400);
        let mp = (m as i64 + 9) % 12;
        let doy = (153 * mp + 2) / 5 + d as i64 - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        Day((era * 146_097 + doe - 719_468) as i32)
    }

    /// "2026-10-05" (a `start`, `target` or deadline, or the start of a timestamp) as a day.
    pub fn parse(text: &str) -> Option<Day> {
        let head = text.get(..10)?;
        let mut parts = head.split('-').map(|p| p.parse::<i64>().ok());
        let (y, m, d) = (parts.next()??, parts.next()??, parts.next()??);
        if parts.next().is_some() || !(1..=12).contains(&m) || !(1..=31).contains(&d) {
            return None;
        }
        Some(Day::ymd(y as i32, m as u32, d as u32))
    }

    /// A time (seconds since the epoch) as the day it fell on.
    pub fn of_secs(secs: i64) -> Day {
        Day(secs.div_euclid(86_400) as i32)
    }

    pub fn civil(self) -> (i32, u32, u32) {
        let z = self.0 as i64 + 719_468;
        let era = z.div_euclid(146_097);
        let doe = z.rem_euclid(146_097);
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
        let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
        let y = (yoe + era * 400) as i32 + if m <= 2 { 1 } else { 0 };
        (y, m, d)
    }

    pub fn text(self) -> String {
        let (y, m, d) = self.civil();
        format!("{y:04}-{m:02}-{d:02}")
    }

    pub fn adding(self, days: i32) -> Day {
        Day(self.0 + days)
    }

    /// Whole days from one day to another.
    pub fn between(a: Day, b: Day) -> i32 {
        b.0 - a.0
    }

    /// 0 for Monday … 6 for Sunday (1970-01-01 was a Thursday).
    pub fn weekday(self) -> u32 {
        (self.0 as i64 + 3).rem_euclid(7) as u32
    }

    /// The Monday of its week.
    pub fn week(self) -> Day {
        Day(self.0 - self.weekday() as i32)
    }

    pub fn weekday_name(self) -> &'static str {
        ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"][self.weekday() as usize]
    }

    pub fn month_name(self) -> &'static str {
        ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"][self.civil().1 as usize - 1]
    }

    /// "Fri 9 Oct"
    pub fn short(self) -> String {
        format!("{} {} {}", self.weekday_name(), self.civil().2, self.month_name())
    }
}

/// Today, or the day `POINTMAN_NEXT_TODAY=2026-11-07` pins, so screenshots and tests line up.
pub fn today() -> Day {
    if let Some(d) = std::env::var("POINTMAN_NEXT_TODAY").ok().and_then(|v| Day::parse(&v)) {
        return d;
    }
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    Day::of_secs(secs)
}

/// Where a bar stands, as its look: one meaning per colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    /// planned, not begun: an outline
    NotStarted,
    /// at work: the accent
    AtWork,
    Done,
    /// past its target or deadline and not done: red
    Late,
}

/// A workflow category, as the board's columns are.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Cat {
    Triage,
    Backlog,
    Todo,
    Active,
    Review,
    Done,
    Dropped,
}

impl Cat {
    pub const COLUMNS: [Cat; 6] = [Cat::Triage, Cat::Backlog, Cat::Todo, Cat::Active, Cat::Review, Cat::Done];

    pub fn title(self) -> &'static str {
        match self {
            Cat::Triage => "Triage",
            Cat::Backlog => "Backlog",
            Cat::Todo => "Todo",
            Cat::Active => "In progress",
            Cat::Review => "In review",
            Cat::Done => "Done",
            Cat::Dropped => "Dropped",
        }
    }

    /// the column after this one (⌘→)
    pub fn next(self) -> Option<Cat> {
        let i = Cat::COLUMNS.iter().position(|c| *c == self)?;
        Cat::COLUMNS.get(i + 1).copied()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Task,
    Epic,
    Project,
}

/// What the maths needs of an item (a task, an epic or a project), already read from the API's types.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub id: String,
    pub r#ref: String,
    pub title: String,
    pub level: Level,
    pub cat: Cat,
    pub start: Option<Day>,
    pub target: Option<Day>,
    pub deadline: Option<Day>,
    pub started_at: Option<Day>,
    pub closed_at: Option<Day>,
    pub created_at: Option<Day>,
    /// the epic it is under (its id)
    pub parent: Option<String>,
    /// its sprint (an id)
    pub sprint: Option<String>,
    pub rank: String,
    pub owner: Option<String>,
    /// an epic's or a project's tasks by category: triage, backlog, todo, active, review, done, dropped
    pub progress: Option<[i32; 7]>,
}

impl Item {
    /// Whether it has a place on the chart: days of its own, or, for a task, work begun or done. Else it waits in the
    /// Timeline's Not scheduled list.
    pub fn scheduled(&self) -> bool {
        if self.start.is_some() || self.target.is_some() || self.deadline.is_some() {
            return true;
        }
        self.level == Level::Task && (self.started_at.is_some() || (self.cat == Cat::Done && self.closed_at.is_some()))
    }

    /// How much of an epic's or a project's tasks is done, 0…1 (None when it has none).
    pub fn done_share(&self) -> Option<f64> {
        let p = self.progress?;
        let total: i32 = p.iter().take(6).sum();
        if total == 0 { None } else { Some(p[5] as f64 / total as f64) }
    }

    /// Its bar as drawn today. `sprint_start`: the first day of its sprint, the plan's stand-in start. Epics and
    /// projects without days of their own take their span from what is under them (`children`).
    pub fn bar(&self, today: Day, sprint_start: Option<Day>, children: &[Bar]) -> Bar {
        let own = self.start;
        let due = self.target.or(self.deadline);
        let mut started = self.started_at;
        let mut plan_start = own.or(sprint_start).or(started).or(self.created_at).unwrap_or(today);
        let mut plan_end = due;
        let mut finished = if matches!(self.cat, Cat::Done | Cat::Dropped) { self.closed_at } else { None };
        let mut guessed = own.is_none();
        if !children.is_empty() && self.level != Level::Task {
            if own.is_none() {
                plan_start = children.iter().map(|c| c.plan_start).min().unwrap_or(plan_start);
                guessed = children.iter().all(|c| c.guessed_start);
            }
            if due.is_none() {
                plan_end = children.iter().filter_map(|c| c.plan_end.map(|e| e.max(plan_start))).max();
            }
            if started.is_none() {
                started = children.iter().filter_map(|c| c.started).min();
            }
            if finished.is_none() && self.cat == Cat::Done {
                finished = children.iter().filter_map(|c| c.finished).max();
            }
        }
        // a `start` after its `target` is allowed (mirrors move targets): drawn from the earlier day
        let mut swapped = false;
        if let Some(end) = plan_end {
            if end < plan_start {
                if own.is_some() {
                    swapped = true;
                    plan_end = Some(plan_start);
                    plan_start = end;
                } else {
                    plan_start = end;
                }
            }
        }
        let tone = if self.cat == Cat::Done {
            Tone::Done
        } else if due.is_some_and(|d| d < today) {
            Tone::Late
        } else if matches!(self.cat, Cat::Active | Cat::Review) || (self.level != Level::Task && started.is_some()) {
            Tone::AtWork
        } else {
            Tone::NotStarted
        };
        Bar {
            plan_start,
            plan_end,
            guessed_start: guessed,
            swapped,
            started,
            finished,
            tone,
            progress: if self.level == Level::Task { None } else { self.done_share() },
        }
    }
}

/// One item's bar: the plan, what happened, and where it stands.
#[derive(Clone, Debug, PartialEq)]
pub struct Bar {
    /// the plan's first day: `start`, else its sprint's start, else its first day of work, else when it was made
    pub plan_start: Day,
    /// the plan's last day: `target`, else the deadline (None: no date to aim at yet)
    pub plan_end: Option<Day>,
    /// no `start` yet, so the plan's first day is a stand-in
    pub guessed_start: bool,
    /// `start` is after `target`: drawn from the earlier to the later, so the left end is the target
    pub swapped: bool,
    pub started: Option<Day>,
    pub finished: Option<Day>,
    pub tone: Tone,
    pub progress: Option<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
}

/// Which field an end of the plan is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    Start,
    Target,
}

impl Bar {
    /// The day the bar reaches: the plan's end, the work's end, or today while it is at work.
    pub fn last_day(&self, today: Day) -> Day {
        let mut end = self.plan_end.unwrap_or(self.plan_start);
        if let Some(f) = self.finished {
            end = end.max(f);
        } else if self.started.is_some() {
            end = end.max(today);
        }
        end
    }

    /// The bar's first day: the plan's or the work's, whichever came first.
    pub fn first_day(&self) -> Day {
        self.plan_start.min(self.started.unwrap_or(self.plan_start))
    }

    /// What happened, as days: from the first day of work to the close, or to today.
    pub fn actual(&self, today: Day) -> Option<(Day, Day)> {
        let s = self.started?;
        Some((s, s.max(self.finished.unwrap_or(today))))
    }

    /// The due day (`target`, else the deadline); a swapped plan's due day is still its target.
    pub fn due(&self) -> Option<Day> {
        if self.swapped { Some(self.plan_start) } else { self.plan_end }
    }

    pub fn left_end(&self) -> End {
        if self.swapped { End::Target } else { End::Start }
    }

    pub fn right_end(&self) -> End {
        if self.swapped { End::Start } else { End::Target }
    }

    /// How it is drawn: what happened once it is done, else the plan, run on to today while it is at work. `share`: an
    /// epic's or a project's done share fills it, rather than the days worked so far.
    pub fn mark(&self, today: Day, share: Option<f64>) -> Mark {
        let (mut a, mut b) = (self.plan_start, self.plan_end.unwrap_or(self.plan_start));
        let look = match self.tone {
            Tone::Done => {
                a = self.started.or(self.finished).unwrap_or(self.plan_start);
                b = self.finished.or(self.plan_end).unwrap_or(a);
                Look::Done
            }
            Tone::NotStarted => Look::Planned,
            Tone::AtWork | Tone::Late => {
                a = self.first_day();
                b = self.last_day(today);
                if self.tone == Tone::Late { Look::Late } else { Look::AtWork }
            }
        };
        let span = (a.min(b), a.max(b));
        let mut worked = None;
        if share.is_none() && look != Look::Done {
            if let Some(s) = self.started.filter(|s| *s <= today) {
                worked = Some((s.max(span.0), s.max(today).min(span.1)));
            }
        }
        Mark { span, look, worked, share, summary: false }
    }

    /// The plan with one end dragged some days, as it is drawn while the drag lasts.
    pub fn moved(&self, side: Side, days: i32) -> Bar {
        let mut b = self.clone();
        match side {
            Side::Left => b.plan_start = self.plan_start.adding(days),
            Side::Right => b.plan_end = Some(self.plan_end.unwrap_or(self.plan_start).adding(days)),
        }
        if let Some(end) = b.plan_end {
            if end < b.plan_start {
                b.plan_end = Some(b.plan_start);
                b.plan_start = end;
            }
        }
        b
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    Done,
    AtWork,
    Planned,
    Late,
}

/// How a row is drawn, in the chart's one bar language.
#[derive(Clone, Debug, PartialEq)]
pub struct Mark {
    /// the days it covers, first to last
    pub span: (Day, Day),
    pub look: Look,
    /// at work: the days worked so far, filled in
    pub worked: Option<(Day, Day)>,
    /// an epic's or a project's done share, filled from its start: 0…1
    pub share: Option<f64>,
    /// a thin line across what is under it, not a bar
    pub summary: bool,
}

impl Mark {
    /// a day or less: a dot
    pub fn dot(&self) -> bool {
        self.span.0 == self.span.1 && !self.summary
    }

    /// A thin line across what is under it and its own plan, if it has one.
    pub fn summary_of(bar: &Bar, own: bool, over: &[Mark], share: Option<f64>) -> Mark {
        let mut a = over.iter().map(|m| m.span.0).min().unwrap_or(bar.plan_start);
        let mut b = over.iter().map(|m| m.span.1).max().unwrap_or(bar.plan_end.unwrap_or(bar.plan_start));
        if own {
            a = a.min(bar.plan_start);
            b = b.max(bar.plan_end.unwrap_or(bar.plan_start));
        }
        let look = match bar.tone {
            Tone::Done => Look::Done,
            Tone::AtWork => Look::AtWork,
            Tone::Late => Look::Late,
            Tone::NotStarted => Look::Planned,
        };
        Mark { span: (a, b), look, worked: None, share, summary: true }
    }
}

/// How far out the chart is: the days that fit across it.
pub mod zoom {
    use super::{Day, Stop};

    pub const NEAREST: f64 = 7.0;
    pub const FARTHEST: f64 = 420.0;
    /// past this the project's Timeline turns into the Roadmap
    pub const ROADMAP_FROM: f64 = 112.0;
    /// one step of ⌘− or ⌘+
    pub const STEP: f64 = 1.5;

    pub fn clamp(days: f64, roadmap: bool) -> f64 {
        days.max(NEAREST).min(if roadmap { FARTHEST } else { Stop::Quarter.days() * 1.15 })
    }

    /// The zoom that shows some days whole, with a little room either side: the chart's first look.
    pub fn fitted(first: Day, last: Day, roadmap: bool) -> f64 {
        let count = (Day::between(first, last) + 1) as f64;
        let want = (count * 1.08).ceil() + 2.0;
        if roadmap { want.max(ROADMAP_FROM).min(FARTHEST) } else { clamp(want, false) }
    }
}

/// The zoom picker's stops.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stop {
    Week,
    Month,
    Quarter,
    Roadmap,
}

impl Stop {
    pub const ALL: [Stop; 4] = [Stop::Week, Stop::Month, Stop::Quarter, Stop::Roadmap];

    pub fn title(self) -> &'static str {
        match self {
            Stop::Week => "Week",
            Stop::Month => "Month",
            Stop::Quarter => "Quarter",
            Stop::Roadmap => "Roadmap",
        }
    }

    pub fn days(self) -> f64 {
        match self {
            Stop::Week => 14.0,
            Stop::Month => 35.0,
            Stop::Quarter => 91.0,
            Stop::Roadmap => 160.0,
        }
    }

    /// The stop a zoom is at (within a few percent), else none. On the Roadmap, Roadmap.
    pub fn at(days: f64, roadmap: bool) -> Option<Stop> {
        if roadmap && days >= zoom::ROADMAP_FROM {
            return Some(Stop::Roadmap);
        }
        [Stop::Week, Stop::Month, Stop::Quarter].into_iter().find(|s| (s.days() / days).ln().abs() < 0.06)
    }
}

/// The words a bar or a row says about where it stands ("2 days late", "due Wed", "done Mon").
pub mod words {
    use super::{Bar, Day, Tone};

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Word {
        Late,
        Today,
        Done,
        Quiet,
    }

    pub fn status(bar: &Bar, today: Day) -> (String, Word) {
        if let (Tone::Done, Some(done)) = (bar.tone, bar.finished) {
            return (format!("done {}", when(done, today)), Word::Done);
        }
        let Some(due) = bar.due() else { return ("no date".into(), Word::Quiet) };
        let left = Day::between(today, due);
        if left < 0 {
            return (format!("{} day{} late", -left, if left == -1 { "" } else { "s" }), Word::Late);
        }
        if left == 0 {
            return ("due today".into(), Word::Today);
        }
        (format!("due {}", when(due, today)), Word::Quiet)
    }

    /// "Mon" within a week either side, else "Fri 16 Oct"
    pub fn when(day: Day, today: Day) -> String {
        if Day::between(today, day).abs() < 7 { day.weekday_name().to_string() } else { day.short() }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowKind {
    Epic,
    Task,
    Unscheduled,
    /// dd-tasks (VEL-104): the Roadmap's heading over an initiative's projects (roadmap.rs)
    Initiative,
    /// dd-tasks (VEL-104): a project's lane on the Roadmap, one bar until it's opened onto its epics
    Project,
}

/// One row of the Timeline: an epic, a task, or the heading of Not scheduled.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub id: String,
    pub kind: RowKind,
    pub title: String,
    pub r#ref: Option<String>,
    pub bar: Option<Bar>,
    /// how it is drawn (None: nothing to draw: a heading, or a row not scheduled)
    pub mark: Option<Mark>,
    /// where it stands, in words, for the accessibility tree
    pub words: Option<String>,
    /// Not scheduled's tasks: how many are under it
    pub count: usize,
    pub open: bool,
}

impl Row {
    /// the row's height, in rems
    pub fn height(&self) -> f32 {
        match self.kind {
            RowKind::Epic => 1.9,
            RowKind::Task => 1.75,
            RowKind::Unscheduled => 2.25,
            RowKind::Initiative => 1.9,
            RowKind::Project => 2.125,
        }
    }
}

/// What a project's chart is made from: its items, and the sprints for the plan's stand-in start.
pub struct Plan<'a> {
    pub items: &'a [Item],
    pub sprints: &'a [Sprint],
}

#[derive(Clone, Debug, PartialEq)]
pub struct Sprint {
    pub id: String,
    pub name: String,
    pub start: Day,
    pub finish: Day,
}

impl Plan<'_> {
    /// An item's bar, with its sprint's first day as the plan's stand-in start.
    pub fn bar(&self, item: &Item, today: Day, children: &[Bar]) -> Bar {
        let start = item.sprint.as_ref().and_then(|id| self.sprints.iter().find(|s| &s.id == id)).map(|s| s.start);
        item.bar(today, start, children)
    }

    fn sorted(&self) -> Vec<&Item> {
        let mut all: Vec<&Item> = self.items.iter().collect();
        all.sort_by(|a, b| a.rank.cmp(&b.rank));
        all
    }

    /// A: a project's epics, each with its tasks under it, then the tasks with no epic; then, under the chart, Not
    /// scheduled: what has no days and no work yet (its tasks shown when `unscheduled`).
    pub fn timeline(&self, today: Day, unscheduled: bool) -> Vec<Row> {
        let all = self.sorted();
        let tasks: Vec<&Item> = all.iter().copied().filter(|i| i.level == Level::Task && i.cat != Cat::Dropped).collect();
        let mut rows = vec![];
        let mut later: Vec<Row> = vec![];
        let task_row = |t: &Item| {
            let bar = self.bar(t, today, &[]);
            let words = words::status(&bar, today).0;
            Row {
                id: t.id.clone(),
                kind: RowKind::Task,
                title: t.title.clone(),
                r#ref: Some(t.r#ref.clone()),
                mark: t.scheduled().then(|| bar.mark(today, None)),
                bar: Some(bar),
                words: Some(words),
                count: 0,
                open: false,
            }
        };
        for epic in all.iter().filter(|i| i.level == Level::Epic) {
            let under: Vec<Row> = tasks.iter().filter(|t| t.parent.as_deref() == Some(&epic.id)).map(|t| task_row(t)).collect();
            let dated: Vec<&Row> = under.iter().filter(|r| r.mark.is_some()).collect();
            let bars: Vec<Bar> = dated.iter().filter_map(|r| r.bar.clone()).collect();
            let bar = self.bar(epic, today, &bars);
            let words = words::status(&bar, today).0;
            let mut row = Row {
                id: epic.id.clone(),
                kind: RowKind::Epic,
                title: epic.title.clone(),
                r#ref: Some(epic.r#ref.clone()),
                bar: Some(bar.clone()),
                mark: None,
                words: Some(words),
                count: 0,
                open: false,
            };
            if !dated.is_empty() || epic.scheduled() {
                let marks: Vec<Mark> = dated.iter().filter_map(|r| r.mark.clone()).collect();
                row.mark = Some(Mark::summary_of(&bar, epic.scheduled(), &marks, epic.done_share()));
                rows.push(row);
                rows.extend(dated.into_iter().cloned());
            } else {
                later.push(row);
            }
            later.extend(under.iter().filter(|r| r.mark.is_none()).cloned());
        }
        let epics: std::collections::HashSet<&str> = all.iter().filter(|i| i.level == Level::Epic).map(|i| i.id.as_str()).collect();
        for t in tasks.iter().filter(|t| !t.parent.as_deref().is_some_and(|p| epics.contains(p))) {
            let row = task_row(t);
            if row.mark.is_some() { rows.push(row) } else { later.push(row) }
        }
        if !later.is_empty() {
            rows.push(Row {
                id: "unscheduled".into(),
                kind: RowKind::Unscheduled,
                title: "Not scheduled".into(),
                r#ref: None,
                bar: None,
                mark: None,
                words: None,
                count: later.iter().filter(|r| r.kind == RowKind::Task).count(),
                open: unscheduled,
            });
            if unscheduled {
                rows.extend(later);
            }
        }
        rows
    }

    /// The days the chart covers: the rows' marks and today, with a little room.
    pub fn span(rows: &[Row], today: Day) -> (Day, Day) {
        let a = rows.iter().filter_map(|r| r.mark.as_ref()).map(|m| m.span.0).min().unwrap_or(today).min(today);
        let b = rows.iter().filter_map(|r| r.mark.as_ref()).map(|m| m.span.1).max().unwrap_or(today).max(today);
        (a.adding(-2), b.adding(2))
    }
}

/// One of the Schedule's sections: the tasks due in it, in the order they are due.
#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    pub id: &'static str,
    pub title: &'static str,
    pub rows: Vec<ScheduleRow>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ScheduleRow {
    pub item: Item,
    pub bar: Bar,
}

impl Plan<'_> {
    /// This week (and anything late, and what closed this week), next week, later, and no date yet. Done before this
    /// week: gone from the schedule (the board's Done column has it).
    pub fn schedule(&self, today: Day) -> Vec<Group> {
        let monday = today.week();
        let next = monday.adding(7);
        let after = monday.adding(14);
        let mut buckets: [Vec<ScheduleRow>; 4] = Default::default();
        for item in self.sorted().into_iter().filter(|i| i.level == Level::Task && i.cat != Cat::Dropped) {
            let bar = self.bar(item, today, &[]);
            let bucket = if bar.tone == Tone::Done {
                if bar.finished.unwrap_or(Day(i32::MIN / 2)) >= monday { Some(0) } else { None }
            } else if let Some(due) = bar.due() {
                Some(if due < next { 0 } else if due < after { 1 } else { 2 })
            } else {
                Some(3)
            };
            if let Some(b) = bucket {
                buckets[b].push(ScheduleRow { item: item.clone(), bar });
            }
        }
        let when = |r: &ScheduleRow| {
            if r.bar.tone == Tone::Done { r.bar.finished.unwrap_or(today) } else { r.bar.due().unwrap_or(Day::FAR) }
        };
        let meta = [("week", "This week"), ("next", "Next week"), ("later", "Later"), ("undated", "No date yet")];
        meta.into_iter()
            .zip(buckets)
            .filter(|(_, rows)| !rows.is_empty())
            .map(|((id, title), mut rows)| {
                rows.sort_by(|a, b| match when(a).cmp(&when(b)) {
                    Ordering::Equal => a.item.rank.cmp(&b.item.rank),
                    o => o,
                });
                Group { id, title, rows }
            })
            .collect()
    }
}

/// The one date scale every Schedule row's bar is drawn on: the days the rows' bars cover, with today, kept between
/// two weeks and eight (from two weeks back), so a bar is never a sliver.
pub fn window(groups: &[Group], today: Day) -> (Day, Day) {
    let spans: Vec<(Day, Day)> =
        groups.iter().flat_map(|g| &g.rows).filter(|r| r.item.scheduled()).map(|r| r.bar.mark(today, None).span).collect();
    let mut a = spans.iter().map(|s| s.0).min().unwrap_or(today);
    let mut b = spans.iter().map(|s| s.1).max().unwrap_or(today);
    a = a.min(today).max(today.adding(-14));
    b = b.max(today).max(a.adding(13)).min(a.adding(55));
    (a, b)
}

/// The sprint a project's team is in on a day, if any.
pub fn sprint_on(sprints: &[Sprint], day: Day) -> Option<&Sprint> {
    sprints.iter().find(|s| s.start <= day && day <= s.finish)
}

/// The sprint's burn-up: done against its scope, beside the straight line from nothing to all of it.
#[derive(Clone, Debug, PartialEq)]
pub struct BurnUp {
    pub name: String,
    pub start: Day,
    pub finish: Day,
    /// the days of the sprint
    pub days: i32,
    /// tasks done by the end of each day so far (to today)
    pub done: Vec<usize>,
    pub scope: usize,
    /// done as of today
    pub count: usize,
    pub pace: &'static str,
}

impl Plan<'_> {
    pub fn burn_up(&self, sprint: &Sprint, today: Day) -> BurnUp {
        let (start, finish) = (sprint.start, sprint.finish);
        let tasks = self.sprint_tasks(sprint);
        let total = Day::between(start, finish) + 1;
        let elapsed = (Day::between(start, today) + 1).clamp(0, total);
        let done: Vec<usize> =
            (0..elapsed).map(|d| tasks.iter().filter(|(_, c)| c.is_some_and(|c| c <= start.adding(d))).count()).collect();
        let count = tasks.iter().filter(|(_, c)| c.is_some_and(|c| c <= today)).count();
        let line = tasks.len() as f64 * elapsed as f64 / total.max(1) as f64;
        let pace = if count as f64 >= line + 0.5 {
            "ahead of the line"
        } else if count as f64 <= line - 0.5 {
            "behind the line"
        } else {
            "on the line"
        };
        BurnUp { name: sprint.name.clone(), start, finish, days: total, done, scope: tasks.len(), count, pace }
    }

    /// The sprint's tasks, each with the day it closed: those in the sprint, else those due in its days.
    fn sprint_tasks(&self, sprint: &Sprint) -> Vec<(&Item, Option<Day>)> {
        let all: Vec<&Item> = self.items.iter().filter(|i| i.level == Level::Task && i.cat != Cat::Dropped).collect();
        let mut picked: Vec<&Item> = all.iter().copied().filter(|i| i.sprint.as_deref() == Some(&sprint.id)).collect();
        if picked.is_empty() {
            picked = all
                .into_iter()
                .filter(|i| i.target.or(i.deadline).is_some_and(|due| sprint.start <= due && due <= sprint.finish))
                .collect();
        }
        picked.into_iter().map(|i| (i, if i.cat == Cat::Done { Some(i.closed_at.unwrap_or(sprint.start)) } else { None })).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(s: &str) -> Day {
        Day::parse(s).unwrap()
    }

    fn task(id: &str, cat: Cat) -> Item {
        Item {
            id: id.into(),
            r#ref: format!("X-{id}"),
            title: format!("Task {id}"),
            level: Level::Task,
            cat,
            start: None,
            target: None,
            deadline: None,
            started_at: None,
            closed_at: None,
            created_at: None,
            parent: None,
            sprint: None,
            rank: id.into(),
            owner: None,
            progress: None,
        }
    }

    #[test]
    fn days_count_as_the_chart_does() {
        assert_eq!(Day::ymd(1970, 1, 1), Day(0));
        assert_eq!(d("2026-10-05").civil(), (2026, 10, 5));
        assert_eq!(d("2026-10-05").text(), "2026-10-05");
        assert_eq!(Day::parse("2026-10-05T12:00:00Z"), Some(d("2026-10-05")));
        assert_eq!(Day::parse("nope"), None);
        assert_eq!(Day::parse("2026-13-01"), None);
        assert_eq!(d("2026-10-05").weekday_name(), "Mon");
        assert_eq!(d("2026-10-09").short(), "Fri 9 Oct");
        assert_eq!(d("2026-10-11").week(), d("2026-10-05"), "Sunday is in the week that began on Monday");
        assert_eq!(d("2026-10-05").week(), d("2026-10-05"));
        assert_eq!(Day::between(d("2026-02-27"), d("2026-03-02")), 3);
        assert_eq!(d("2028-02-28").adding(1).text(), "2028-02-29");
        assert_eq!(Day::of_secs(1_793_000_000).text(), "2026-10-26");
        assert_eq!(Day::of_secs(-1), Day(-1));
    }

    #[test]
    fn a_bar_runs_from_the_plans_start_to_its_target() {
        let today = d("2026-10-20");
        let mut t = task("1", Cat::Todo);
        t.start = Some(d("2026-10-22"));
        t.target = Some(d("2026-10-28"));
        let bar = t.bar(today, None, &[]);
        assert_eq!((bar.plan_start, bar.plan_end), (d("2026-10-22"), Some(d("2026-10-28"))));
        assert_eq!(bar.tone, Tone::NotStarted);
        assert!(!bar.guessed_start);
        let m = bar.mark(today, None);
        assert_eq!((m.look, m.span), (Look::Planned, (d("2026-10-22"), d("2026-10-28"))));
        assert!(m.worked.is_none() && !m.dot());
    }

    #[test]
    fn the_plans_start_falls_back_to_the_sprint_then_work_then_creation() {
        let today = d("2026-10-20");
        let mut t = task("1", Cat::Todo);
        t.created_at = Some(d("2026-10-01"));
        t.target = Some(d("2026-10-30"));
        assert_eq!(t.bar(today, None, &[]).plan_start, d("2026-10-01"));
        t.started_at = Some(d("2026-10-10"));
        assert_eq!(t.bar(today, None, &[]).plan_start, d("2026-10-10"));
        let b = t.bar(today, Some(d("2026-10-05")), &[]);
        assert_eq!((b.plan_start, b.guessed_start), (d("2026-10-05"), true));
        t.start = Some(d("2026-10-08"));
        assert_eq!(t.bar(today, Some(d("2026-10-05")), &[]).plan_start, d("2026-10-08"));
        assert_eq!(task("2", Cat::Todo).bar(today, None, &[]).plan_start, today, "nothing known: today");
    }

    #[test]
    fn tone_is_done_late_at_work_or_not_started() {
        let today = d("2026-10-20");
        let mut t = task("1", Cat::Active);
        t.target = Some(d("2026-10-25"));
        assert_eq!(t.bar(today, None, &[]).tone, Tone::AtWork);
        t.cat = Cat::Review;
        assert_eq!(t.bar(today, None, &[]).tone, Tone::AtWork);
        t.target = Some(d("2026-10-19"));
        assert_eq!(t.bar(today, None, &[]).tone, Tone::Late);
        t.cat = Cat::Done;
        assert_eq!(t.bar(today, None, &[]).tone, Tone::Done, "done is never late");
        t.cat = Cat::Todo;
        t.target = Some(d("2026-10-20"));
        assert_eq!(t.bar(today, None, &[]).tone, Tone::NotStarted, "due today is not late");
    }

    #[test]
    fn an_at_work_bar_runs_on_to_today_and_fills_the_days_worked() {
        let today = d("2026-10-20");
        let mut t = task("1", Cat::Active);
        t.start = Some(d("2026-10-12"));
        t.target = Some(d("2026-10-16"));
        t.started_at = Some(d("2026-10-14"));
        let bar = t.bar(today, None, &[]);
        assert_eq!(bar.tone, Tone::Late);
        let m = bar.mark(today, None);
        assert_eq!(m.look, Look::Late);
        assert_eq!(m.span, (d("2026-10-12"), d("2026-10-20")), "to today, past the target");
        assert_eq!(m.worked, Some((d("2026-10-14"), d("2026-10-20"))));
        assert_eq!(bar.actual(today), Some((d("2026-10-14"), today)));
        // with a share (an epic's), the days worked are not drawn
        assert!(bar.mark(today, Some(0.5)).worked.is_none());
    }

    #[test]
    fn a_done_bar_is_what_happened() {
        let today = d("2026-10-20");
        let mut t = task("1", Cat::Done);
        t.start = Some(d("2026-10-01"));
        t.target = Some(d("2026-10-10"));
        t.started_at = Some(d("2026-10-03"));
        t.closed_at = Some(d("2026-10-07"));
        let bar = t.bar(today, None, &[]);
        let m = bar.mark(today, None);
        assert_eq!((m.look, m.span), (Look::Done, (d("2026-10-03"), d("2026-10-07"))));
        assert_eq!(bar.finished, Some(d("2026-10-07")));
        // closed in a day: a dot
        t.started_at = Some(d("2026-10-07"));
        assert!(t.bar(today, None, &[]).mark(today, None).dot());
    }

    #[test]
    fn a_start_after_its_target_is_drawn_from_the_earlier_day() {
        let today = d("2026-10-01");
        let mut t = task("1", Cat::Todo);
        t.start = Some(d("2026-10-20"));
        t.target = Some(d("2026-10-10"));
        let bar = t.bar(today, None, &[]);
        assert!(bar.swapped);
        assert_eq!((bar.plan_start, bar.plan_end), (d("2026-10-10"), Some(d("2026-10-20"))));
        assert_eq!(bar.due(), Some(d("2026-10-10")), "the due day is still the target");
        assert_eq!((bar.left_end(), bar.right_end()), (End::Target, End::Start));
        // no start of its own: the stand-in start moves to the target instead
        let mut u = task("2", Cat::Todo);
        u.created_at = Some(d("2026-10-20"));
        u.target = Some(d("2026-10-10"));
        let bar = u.bar(today, None, &[]);
        assert!(!bar.swapped);
        assert_eq!(bar.plan_start, d("2026-10-10"));
    }

    #[test]
    fn dragging_an_end_moves_that_field_and_flips_when_it_crosses() {
        let mut t = task("1", Cat::Todo);
        t.start = Some(d("2026-10-10"));
        t.target = Some(d("2026-10-14"));
        let bar = t.bar(d("2026-10-01"), None, &[]);
        let longer = bar.moved(Side::Right, 3);
        assert_eq!(longer.plan_end, Some(d("2026-10-17")));
        let later = bar.moved(Side::Left, 2);
        assert_eq!(later.plan_start, d("2026-10-12"));
        let crossed = bar.moved(Side::Right, -6);
        assert_eq!((crossed.plan_start, crossed.plan_end), (d("2026-10-08"), Some(d("2026-10-10"))));
    }

    #[test]
    fn scheduled_means_days_of_its_own_or_work() {
        let mut t = task("1", Cat::Backlog);
        assert!(!t.scheduled());
        t.deadline = Some(d("2026-10-30"));
        assert!(t.scheduled());
        let mut u = task("2", Cat::Active);
        assert!(!u.scheduled());
        u.started_at = Some(d("2026-10-03"));
        assert!(u.scheduled());
        let mut v = task("3", Cat::Done);
        v.closed_at = Some(d("2026-10-03"));
        assert!(v.scheduled());
        let mut e = task("4", Cat::Active);
        e.level = Level::Epic;
        e.started_at = Some(d("2026-10-03"));
        assert!(!e.scheduled(), "an epic needs days of its own");
    }

    #[test]
    fn an_epics_span_comes_from_its_tasks() {
        let today = d("2026-10-20");
        let mut a = task("1", Cat::Done);
        a.start = Some(d("2026-10-05"));
        a.target = Some(d("2026-10-09"));
        a.started_at = Some(d("2026-10-05"));
        a.closed_at = Some(d("2026-10-08"));
        let mut b = task("2", Cat::Active);
        b.start = Some(d("2026-10-12"));
        b.target = Some(d("2026-10-26"));
        b.started_at = Some(d("2026-10-13"));
        let kids = [a.bar(today, None, &[]), b.bar(today, None, &[])];
        let mut epic = task("e", Cat::Active);
        epic.level = Level::Epic;
        epic.progress = Some([0, 0, 0, 1, 0, 1, 0]);
        let bar = epic.bar(today, None, &kids);
        assert_eq!((bar.plan_start, bar.plan_end), (d("2026-10-05"), Some(d("2026-10-26"))));
        assert_eq!(bar.started, Some(d("2026-10-05")));
        assert_eq!(bar.tone, Tone::AtWork);
        assert_eq!(bar.progress, Some(0.5));
        let marks: Vec<Mark> = kids.iter().map(|k| k.mark(today, None)).collect();
        let line = Mark::summary_of(&bar, false, &marks, epic.done_share());
        assert!(line.summary && !line.dot());
        assert_eq!(line.span, (d("2026-10-05"), d("2026-10-26")));
        // dropped tasks don't count towards the share
        epic.progress = Some([1, 0, 0, 0, 0, 1, 9]);
        assert_eq!(epic.done_share(), Some(0.5));
        epic.progress = Some([0, 0, 0, 0, 0, 0, 3]);
        assert_eq!(epic.done_share(), None);
    }

    #[test]
    fn the_words_say_where_a_bar_stands() {
        let today = d("2026-10-20"); // a Tuesday
        let mut t = task("1", Cat::Todo);
        let say = |t: &Item| words::status(&t.bar(today, None, &[]), today);
        assert_eq!(say(&t), ("no date".to_string(), words::Word::Quiet));
        t.target = Some(d("2026-10-18"));
        assert_eq!(say(&t), ("2 days late".to_string(), words::Word::Late));
        t.target = Some(d("2026-10-19"));
        assert_eq!(say(&t).0, "1 day late");
        t.target = Some(d("2026-10-20"));
        assert_eq!(say(&t), ("due today".to_string(), words::Word::Today));
        t.target = Some(d("2026-10-23"));
        assert_eq!(say(&t), ("due Fri".to_string(), words::Word::Quiet));
        t.target = Some(d("2026-10-30"));
        assert_eq!(say(&t).0, "due Fri 30 Oct");
        t.cat = Cat::Done;
        t.closed_at = Some(d("2026-10-19"));
        assert_eq!(say(&t), ("done Mon".to_string(), words::Word::Done));
    }

    #[test]
    fn the_zoom_has_stops_and_fits_the_work() {
        assert_eq!(zoom::clamp(1.0, false), 7.0);
        assert_eq!(zoom::clamp(1000.0, false), 91.0 * 1.15);
        assert_eq!(zoom::clamp(1000.0, true), 420.0);
        // 30 days whole: 30 × 1.08 = 32.4, up to 33, plus 2
        assert_eq!(zoom::fitted(d("2026-10-01"), d("2026-10-30"), false), 35.0);
        assert_eq!(zoom::fitted(d("2026-10-01"), d("2026-10-30"), true), 112.0, "the Roadmap stays past Quarter");
        assert_eq!(Stop::at(35.5, false), Some(Stop::Month));
        assert_eq!(Stop::at(91.0, false), Some(Stop::Quarter));
        assert_eq!(Stop::at(60.0, false), None);
        assert_eq!(Stop::at(200.0, true), Some(Stop::Roadmap));
        assert_eq!(Stop::at(200.0, false), None);
    }

    fn project() -> Vec<Item> {
        let mut e = task("e1", Cat::Active);
        e.level = Level::Epic;
        e.r#ref = "X-30".into();
        e.title = "Epic".into();
        e.rank = "0".into();
        let mut a = task("a", Cat::Active);
        a.parent = Some("e1".into());
        a.start = Some(d("2026-10-19"));
        a.target = Some(d("2026-10-23"));
        a.started_at = Some(d("2026-10-19"));
        let mut b = task("b", Cat::Todo);
        b.parent = Some("e1".into()); // under an epic, no days
        let mut c = task("c", Cat::Todo);
        c.target = Some(d("2026-11-10")); // loose, dated
        let u = task("u", Cat::Backlog); // loose, undated
        let mut x = task("x", Cat::Dropped);
        x.target = Some(d("2026-10-21"));
        vec![e, a, b, c, u, x]
    }

    #[test]
    fn the_timeline_lists_epics_then_tasks_then_not_scheduled() {
        let items = project();
        let plan = Plan { items: &items, sprints: &[] };
        let today = d("2026-10-20");
        let rows = plan.timeline(today, false);
        let kinds: Vec<(RowKind, &str)> = rows.iter().map(|r| (r.kind, r.id.as_str())).collect();
        assert_eq!(
            kinds,
            [(RowKind::Epic, "e1"), (RowKind::Task, "a"), (RowKind::Task, "c"), (RowKind::Unscheduled, "unscheduled")],
            "a dropped task is left out"
        );
        let epic = &rows[0];
        assert!(epic.mark.as_ref().unwrap().summary);
        assert_eq!(epic.mark.as_ref().unwrap().span, (d("2026-10-19"), d("2026-10-23")));
        assert_eq!(rows[1].words.as_deref(), Some("due Fri"));
        assert_eq!(rows[3].count, 2, "b and u wait");
        assert!(!rows[3].open);
        let open = plan.timeline(today, true);
        assert_eq!(open.iter().filter(|r| r.kind == RowKind::Task).count(), 4);
        assert_eq!(open.last().unwrap().id, "u");
        let (a, b) = Plan::span(&rows, today);
        assert_eq!((a, b), (d("2026-10-17"), d("2026-11-12")));
    }

    #[test]
    fn the_schedule_groups_by_when_things_are_due() {
        let today = d("2026-10-21"); // Wednesday; this week began Monday the 19th
        let mut items = vec![];
        let mut mk = |id: &str, cat: Cat, f: &dyn Fn(&mut Item)| {
            let mut t = task(id, cat);
            f(&mut t);
            items.push(t);
        };
        mk("late", Cat::Active, &|t| t.target = Some(d("2026-10-14")));
        mk("fri", Cat::Todo, &|t| t.target = Some(d("2026-10-23")));
        mk("sun", Cat::Todo, &|t| t.deadline = Some(d("2026-10-25")));
        mk("nextwk", Cat::Todo, &|t| t.target = Some(d("2026-10-28")));
        mk("later", Cat::Todo, &|t| t.target = Some(d("2026-11-20")));
        mk("none", Cat::Backlog, &|_| {});
        mk("doneNow", Cat::Done, &|t| t.closed_at = Some(d("2026-10-20")));
        mk("doneOld", Cat::Done, &|t| t.closed_at = Some(d("2026-10-10")));
        mk("dropped", Cat::Dropped, &|t| t.target = Some(d("2026-10-22")));
        let plan = Plan { items: &items, sprints: &[] };
        let groups = plan.schedule(today);
        fn ids(g: &Group) -> Vec<&str> { g.rows.iter().map(|r| r.item.id.as_str()).collect() }
        assert_eq!(groups.iter().map(|g| g.id).collect::<Vec<_>>(), ["week", "next", "later", "undated"]);
        assert_eq!(ids(&groups[0]), ["late", "doneNow", "fri", "sun"], "by the day it is due or closed");
        assert_eq!(ids(&groups[1]), ["nextwk"]);
        assert_eq!(ids(&groups[2]), ["later"]);
        assert_eq!(ids(&groups[3]), ["none"]);
        assert_eq!(groups[0].title, "This week");
    }

    #[test]
    fn the_schedules_window_keeps_every_bar_from_being_a_sliver() {
        let today = d("2026-10-21");
        let empty = window(&[], today);
        assert_eq!(empty, (today, today.adding(13)), "at least two weeks");
        let mut t = task("far", Cat::Todo);
        t.start = Some(d("2026-09-01"));
        t.target = Some(d("2026-12-31"));
        let mut u = task("near", Cat::Todo);
        u.target = Some(d("2026-10-25"));
        let items = [t, u];
        let plan = Plan { items: &items, sprints: &[] };
        let w = window(&plan.schedule(today), today);
        assert_eq!(w.0, today.adding(-14), "from two weeks back at most");
        assert_eq!(w.1, w.0.adding(55), "eight weeks at most");
        let items = [items[1].clone()];
        let plan = Plan { items: &items, sprints: &[] };
        let w = window(&plan.schedule(today), today);
        assert_eq!(w.0, today.min(w.0));
        assert!(Day::between(w.0, w.1) >= 13);
    }

    #[test]
    fn the_burn_up_counts_done_against_the_line() {
        let sprint = Sprint { id: "s1".into(), name: "Sprint 12".into(), start: d("2026-11-02"), finish: d("2026-11-15") };
        assert_eq!(sprint_on(&[sprint.clone()], d("2026-11-07")).unwrap().name, "Sprint 12");
        assert!(sprint_on(&[sprint.clone()], d("2026-11-16")).is_none());
        let mut items = vec![];
        for (i, closed) in [Some("2026-11-04"), Some("2026-11-06"), None, None].into_iter().enumerate() {
            let mut t = task(&i.to_string(), if closed.is_some() { Cat::Done } else { Cat::Active });
            t.sprint = Some("s1".into());
            t.closed_at = closed.map(d);
            items.push(t);
        }
        let plan = Plan { items: &items, sprints: std::slice::from_ref(&sprint) };
        let b = plan.burn_up(&sprint, d("2026-11-07"));
        assert_eq!((b.days, b.scope, b.count), (14, 4, 2));
        assert_eq!(b.done, [0, 0, 1, 1, 2, 2], "6 days so far, by each day's end");
        // the line at day 6 of 14 is 4 × 6/14 = 1.7; 2 done is on it
        assert_eq!(b.pace, "on the line");
        assert_eq!(plan.burn_up(&sprint, d("2026-11-14")).pace, "behind the line");
        let early = plan.burn_up(&sprint, d("2026-11-03"));
        assert_eq!(early.done, [0, 0]);
        assert_eq!(early.pace, "behind the line", "2 days: the line is 0.57, none done");
        assert_eq!(plan.burn_up(&sprint, d("2026-10-30")).done, Vec::<usize>::new(), "not begun");
        // no task in the sprint: those due in its days stand in
        let mut stray = task("z", Cat::Todo);
        stray.target = Some(d("2026-11-10"));
        let items = [stray];
        let plan = Plan { items: &items, sprints: std::slice::from_ref(&sprint) };
        assert_eq!(plan.burn_up(&sprint, d("2026-11-07")).scope, 1);
    }
}
