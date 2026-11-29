//! The API's types (what `Board` hands out) as what the screens and the Gantt's maths read.

use crate::gantt::{Cat, Day, Item, Level, Sprint};
use next_board::{Epic, Task, pb};

type Date = next_board::types::google::r#type::Date;

fn date(d: Option<&Date>) -> Option<Day> {
    d.filter(|d| d.year > 0).map(|d| Day::ymd(d.year, d.month as u32, d.day as u32))
}

fn secs(seconds: Option<i64>) -> Option<Day> {
    seconds.filter(|s| *s > 0).map(Day::of_secs)
}

pub fn cat(c: i32) -> Cat {
    match c {
        1 => Cat::Triage,
        2 => Cat::Backlog,
        3 => Cat::Todo,
        4 => Cat::Active,
        5 => Cat::Review,
        6 => Cat::Done,
        7 => Cat::Dropped,
        _ => Cat::Backlog,
    }
}

fn work_item(id: &str, r#ref: &str, level: Level, w: Option<&pb::Work>) -> Item {
    let w = w.cloned().unwrap_or_default();
    let progress = None;
    Item {
        id: id.to_string(),
        r#ref: r#ref.to_string(),
        title: w.title.clone(),
        level,
        cat: cat(w.state.as_option().map(|s| s.category.to_i32()).unwrap_or(0)),
        start: date(w.start.as_option()),
        target: date(w.target.as_option()),
        deadline: date(w.deadline.as_option()),
        started_at: secs(w.started_at.as_option().map(|t| t.seconds)),
        closed_at: secs(w.closed_at.as_option().map(|t| t.seconds)),
        created_at: secs(w.created_at.as_option().map(|t| t.seconds)),
        parent: None,
        sprint: None,
        rank: String::new(),
        owner: w.owner.as_option().map(|o| o.name.clone()).filter(|n| !n.is_empty()),
        progress,
    }
}

pub fn task_item(t: &Task) -> Item {
    let mut i = work_item(&t.id, &t.r#ref, Level::Task, t.work.as_option());
    i.parent = t.epic.as_option().map(|e| e.id.clone()).filter(|e| !e.is_empty());
    i.sprint = t.sprint.as_option().map(|s| s.id.clone()).filter(|s| !s.is_empty());
    i.rank = t.rank.clone();
    i
}

/// A task's kind, as ProjectCard's KindMark has it (BoardV1+Projects.swift:752): its work's, else its level's, "task".
pub fn task_kind(t: &Task) -> String {
    t.work.as_option().map(|w| w.kind.clone()).filter(|k| !k.is_empty()).unwrap_or_else(|| "task".into())
}

/// KindMark's symbol and words (ProjectBoard.swift:1108): a bug's ladybug, a feature's sparkle, any other kind a circle;
/// the kind with each word capitalised, as Swift's `capitalized`.
pub fn kind_mark(kind: &str) -> (&'static str, String) {
    let symbol = match kind {
        "bug" => "ladybug",
        "feature" => "sparkle",
        _ => "circle",
    };
    let words: Vec<String> = kind
        .split(' ')
        .map(|w| {
            let mut c = w.chars();
            c.next().map(|f| f.to_uppercase().chain(c.flat_map(char::to_lowercase)).collect()).unwrap_or_default()
        })
        .collect();
    (symbol, words.join(" "))
}

pub fn epic_item(e: &Epic) -> Item {
    let mut i = work_item(&e.id, &e.r#ref, Level::Epic, e.work.as_option());
    i.sprint = e.sprint.as_option().map(|s| s.id.clone()).filter(|s| !s.is_empty());
    i.rank = e.rank.clone();
    i.progress = e.progress.as_option().map(|p| [p.triage, p.backlog, p.todo, p.active, p.review, p.done, p.dropped]);
    i
}

/// dd-tasks (VEL-104): a project as the Roadmap's maths reads it (roadmap.rs): its own days, its state, and its tasks'
/// progress
pub fn project_item(p: &next_board::Project) -> Item {
    let mut i = work_item(&p.id, &p.key, Level::Project, p.work.as_option());
    if i.title.is_empty() {
        i.title = p.key.clone();
    }
    i.rank = p.rank.clone();
    i.progress = p.progress.as_option().map(|g| [g.triage, g.backlog, g.todo, g.active, g.review, g.done, g.dropped]);
    i
}

pub fn sprint(s: &pb::Sprint) -> Option<Sprint> {
    Some(Sprint {
        id: s.id.clone(),
        name: s.name.clone(),
        start: date(s.start.as_option())?,
        finish: date(s.finish.as_option())?,
    })
}

/// A task's priority, in a word.
pub fn priority(t: &Task) -> Option<&'static str> {
    match t.priority.map(|p| p.to_i32()) {
        Some(1) => Some("Urgent"),
        Some(2) => Some("High"),
        Some(3) => Some("Normal"),
        Some(4) => Some("Low"),
        _ => None,
    }
}

/// A `google.type.Date` as "Fri 9 Oct".
pub fn date_text(d: Option<&Date>) -> Option<String> {
    date(d).map(|d| d.short())
}

/// A project's progress: done of all its tasks, in a word.
pub fn progress_line(p: &pb::Progress) -> String {
    let total = p.triage + p.backlog + p.todo + p.active + p.review + p.done;
    format!("{} of {} done", p.done, total)
}

/// How much is done, from core's progress (its tasks by category; dropped ones aren't counted): ProgressRing's fraction.
pub fn done_share(g: &pb::Progress) -> f32 {
    let total = g.triage + g.backlog + g.todo + g.active + g.review + g.done;
    if total == 0 { 0.0 } else { g.done as f32 / total as f32 }
}

/// A project's line under its name, "Active · 6 open · team mb" (ProjectRow.line, ProjectViews.swift:148).
pub fn project_line(p: &next_board::Project) -> String {
    let state = p.work.as_option().and_then(|w| w.state.as_option()).map(|s| s.name.clone()).filter(|s| !s.is_empty());
    let open = p.progress.as_option().map(|g| format!("{} open", g.triage + g.backlog + g.todo + g.active + g.review));
    let team = p.team.clone().filter(|t| !t.is_empty()).map(|t| format!("team {t}"));
    [state, open, team].into_iter().flatten().collect::<Vec<_>>().join(" · ")
}

/// What a task says about its state: the state's name.
pub fn state_name(t: &Task) -> String {
    t.work.as_option().and_then(|w| w.state.as_option()).map(|s| s.name.clone()).unwrap_or_default()
}

pub fn task_cat(t: &Task) -> Cat {
    cat(t.work.as_option().and_then(|w| w.state.as_option()).map(|s| s.category.to_i32()).unwrap_or(0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use next_board::{Board, FixtureBoard};

    #[test]
    fn the_fixtures_tasks_read_as_items() {
        let b = FixtureBoard::new();
        let tasks = b.tasks("VEL");
        let items: Vec<Item> = tasks.iter().map(task_item).collect();
        let t = items.iter().find(|i| i.r#ref == "VEL-37").unwrap();
        assert_eq!(t.title, "Projects: board, task, Gantt");
        assert_eq!(t.cat, Cat::Active);
        assert_eq!(t.start, Some(Day::ymd(2026, 11, 6)));
        assert_eq!(t.target, Some(Day::ymd(2026, 11, 13)));
        assert_eq!(t.started_at, Some(Day::ymd(2026, 11, 6)));
        assert_eq!(t.parent.as_deref(), Some("epic_2"));
        assert_eq!(t.sprint.as_deref(), Some("sprint_1"));
        assert_eq!(t.owner.as_deref(), Some("vel29-projects"));
        let done = items.iter().find(|i| i.r#ref == "VEL-29").unwrap();
        assert_eq!((done.cat, done.closed_at), (Cat::Done, Some(Day::ymd(2026, 11, 6))));
        let epics: Vec<Item> = b.epics("VEL").iter().map(epic_item).collect();
        assert_eq!(epics.len(), 2);
        assert_eq!(epics[0].done_share(), Some(0.5));
        let sprints: Vec<Sprint> = b.sprints("VEL").iter().filter_map(sprint).collect();
        assert_eq!((sprints[0].start, sprints[0].finish), (Day::ymd(2026, 11, 2), Day::ymd(2026, 11, 15)));
        assert_eq!(priority(&tasks[0]), Some("High"));
    }

    #[test]
    fn a_cards_kind_is_its_works_with_swifts_marks() {
        assert_eq!(kind_mark("feature"), ("sparkle", "Feature".to_string()));
        assert_eq!(kind_mark("bug"), ("ladybug", "Bug".to_string()));
        assert_eq!(kind_mark("task"), ("circle", "Task".to_string()));
        assert_eq!(kind_mark("spike work"), ("circle", "Spike Work".to_string()));
        let b = FixtureBoard::new();
        let t = b.tasks("VEL").into_iter().next().unwrap();
        assert_eq!(task_kind(&t), "task");
        assert_eq!(task_kind(&Task::default()), "task", "no work: its level");
    }

    #[test]
    fn the_fixtures_chart_reads_through_the_maths() {
        use crate::gantt::{Plan, RowKind, Tone};
        let b = FixtureBoard::new();
        let items: Vec<Item> =
            b.epics("VEL").iter().map(epic_item).chain(b.tasks("VEL").iter().map(task_item)).collect();
        let sprints: Vec<Sprint> = b.sprints("VEL").iter().filter_map(sprint).collect();
        let plan = Plan { items: &items, sprints: &sprints };
        let today = Day::ymd(2026, 11, 7);
        let rows = plan.timeline(today, false);
        assert_eq!(rows.iter().filter(|r| r.kind == RowKind::Epic).count(), 2);
        let updater = rows.iter().find(|r| r.r#ref.as_deref() == Some("VEL-44")).unwrap();
        assert_eq!(updater.bar.as_ref().unwrap().tone, Tone::Late);
        assert_eq!(updater.words.as_deref(), Some("3 days late"));
        let groups = plan.schedule(today);
        assert_eq!(groups[0].id, "week");
        let burn = plan.burn_up(&sprints[0], today);
        assert_eq!((burn.scope, burn.count), (7, 2));
    }
}
