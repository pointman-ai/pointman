//! dd-tasks (VEL-104): the Roadmap, every open project's plan on one chart, as Swift's (Gantt.swift's
//! `GanttRows.roadmap`, GanttChart.swift's scope B). The projects stand under their initiatives, each one bar until it's
//! opened onto its epics. Zooming a project's Timeline out past Quarter turns it into the Roadmap, with that project
//! opened; zooming back in goes back to it. A project's row opens its Timeline, and its chevron opens or folds it.

use std::collections::HashSet;

use gpui::{AnyElement, Context, div, prelude::*, relative, rems};
use next_theme::Palette;
use next_ui::accesskit::Role;

use crate::gantt::{self, Bar, Cat, Day, Item, Level, Mark, Plan, Row, RowKind, Sprint, Stop, words};
use crate::{A_EARLIER, A_LATER, A_STOP0, A_TODAY, A_ZOOM_IN, A_ZOOM_OUT, Page, ProjectsView, Tab, fade, model};

/// a row of the Roadmap, by its place in it
pub const A_RROW0: u64 = 129_000;
/// a project's chevron: open onto its epics, or fold
pub const A_RFOLD0: u64 = 129_500;
/// the zoom's fourth stop, on the Timeline and the Roadmap
pub const A_STOP_ROADMAP: u64 = A_STOP0 + 3;
/// the projects list's Roadmap button
pub const A_OPEN_ROADMAP: u64 = 120_008;

/// What the Roadmap keeps while it's open.
#[derive(Default)]
pub struct Road {
    /// the projects opened onto their epics (their keys)
    pub unfolded: HashSet<String>,
    /// the project whose Timeline it was zoomed out of: zooming back in, and Back, go there
    pub home: Option<String>,
    /// opened from the projects list: Back goes there
    pub from_list: bool,
}

/// One project on the Roadmap: its own item (its days, its state, its tasks' progress), its initiative, and its plan.
pub struct Lane {
    pub key: String,
    pub project: Item,
    pub initiative: Option<String>,
    pub items: Vec<Item>,
    pub sprints: Vec<Sprint>,
}

/// B: the open projects under their initiatives (in the initiatives' order, then "Other projects"), each one bar until
/// it's opened (`unfolded`), then a line across its epics, each a line across its tasks. Closed projects, and epics with
/// no days and no scheduled tasks, are left out. A project's row has its key as its `ref`.
pub fn rows(lanes: &[Lane], initiatives: &[(String, String)], unfolded: &HashSet<String>, today: Day) -> Vec<Row> {
    let open: Vec<&Lane> = lanes.iter().filter(|l| !matches!(l.project.cat, Cat::Done | Cat::Dropped)).collect();
    // an initiative the board hasn't named goes with the projects under none
    let under = |l: &Lane| l.initiative.clone().filter(|i| initiatives.iter().any(|(id, _)| id == i)).unwrap_or_default();
    let mut order: Vec<(String, String)> =
        initiatives.iter().filter(|(id, _)| open.iter().any(|l| &under(l) == id)).cloned().collect();
    if open.iter().any(|l| under(l).is_empty()) {
        order.push((String::new(), "Other projects".into()));
    }
    let mut rows = vec![];
    for (initiative, title) in order {
        rows.push(Row {
            id: format!("initiative:{initiative}"),
            kind: RowKind::Initiative,
            title,
            r#ref: None,
            bar: None,
            mark: None,
            words: None,
            count: 0,
            open: false,
        });
        for l in open.iter().filter(|l| under(l) == initiative) {
            let (row, epics) = lane_rows(l, unfolded.contains(&l.key), today);
            rows.push(row);
            rows.extend(epics);
        }
    }
    rows
}

/// A project's row, and its epics' rows when it's opened.
fn lane_rows(l: &Lane, open: bool, today: Day) -> (Row, Vec<Row>) {
    let plan = Plan { items: &l.items, sprints: &l.sprints };
    let mut items: Vec<&Item> = l.items.iter().collect();
    items.sort_by(|a, b| a.rank.cmp(&b.rank));
    let epics: Vec<Row> = items
        .iter()
        .filter(|i| i.level == Level::Epic)
        .filter_map(|epic| {
            let bars: Vec<Bar> = items
                .iter()
                .filter(|t| t.level == Level::Task && t.cat != Cat::Dropped && t.parent.as_deref() == Some(&epic.id) && t.scheduled())
                .map(|t| plan.bar(t, today, &[]))
                .collect();
            if !epic.scheduled() && bars.is_empty() {
                return None;
            }
            let b = plan.bar(epic, today, &bars);
            let marks: Vec<Mark> = bars.iter().map(|b| b.mark(today, None)).collect();
            Some(Row {
                id: epic.id.clone(),
                kind: RowKind::Epic,
                title: epic.title.clone(),
                r#ref: Some(epic.r#ref.clone()),
                mark: Some(Mark::summary_of(&b, epic.scheduled(), &marks, epic.done_share())),
                words: Some(words::status(&b, today).0),
                bar: Some(b),
                count: 0,
                open: false,
            })
        })
        .collect();
    let children: Vec<Bar> = epics.iter().filter_map(|r| r.bar.clone()).collect();
    let bar = l.project.bar(today, None, &children);
    let share = l.project.done_share();
    let mark = if !epics.is_empty() {
        Some(if open {
            let over: Vec<Mark> = epics.iter().filter_map(|r| r.mark.clone()).collect();
            Mark::summary_of(&bar, l.project.scheduled(), &over, share)
        } else {
            bar.mark(today, Some(share.unwrap_or(0.0)))
        })
    } else {
        l.project.scheduled().then(|| bar.mark(today, Some(share.unwrap_or(0.0))))
    };
    let row = Row {
        id: format!("project:{}", l.key),
        kind: RowKind::Project,
        title: l.project.title.clone(),
        r#ref: Some(l.key.clone()),
        words: Some(words::status(&bar, today).0),
        bar: Some(bar),
        mark,
        count: epics.len(),
        open,
    };
    (row, if open { epics } else { vec![] })
}

/// Whether a node is one of the Roadmap's (`road_click` presses it).
pub fn clicks(id: u64) -> bool {
    (A_RROW0..A_RROW0 + 1000).contains(&id) || id == A_STOP_ROADMAP || id == A_OPEN_ROADMAP
}

impl ProjectsView {
    /// Every project that isn't archived, with its epics, tasks and sprints as the board has them now (a Roadmap kept
    /// from the last launch draws before the projects come; a live board reads each project's the first time it's asked).
    fn lanes(&self) -> Vec<Lane> {
        let b = self.board.borrow();
        b.projects()
            .iter()
            .filter(|p| !next_board::project_writes::archived(p))
            .map(|p| Lane {
                key: p.key.clone(),
                project: model::project_item(p),
                initiative: p.initiative.as_option().map(|r| r.id.clone()).filter(|i| !i.is_empty()),
                items: b.epics(&p.key).iter().map(model::epic_item).chain(b.tasks(&p.key).iter().map(model::task_item)).collect(),
                sprints: b.sprints(&p.key).iter().filter_map(model::sprint).collect(),
            })
            .collect()
    }

    /// The initiatives that aren't dropped, in the board's order: (id, title).
    fn initiatives(&self) -> Vec<(String, String)> {
        self.board
            .borrow()
            .initiatives()
            .iter()
            .filter(|i| model::cat(i.work.as_option().and_then(|w| w.state.as_option()).map(|s| s.category.to_i32()).unwrap_or(0)) != Cat::Dropped)
            .map(|i| (i.id.clone(), i.work.as_option().map(|w| w.title.clone()).unwrap_or_default()))
            .collect()
    }

    /// The Roadmap's rows now.
    pub fn road_rows(&self) -> Vec<Row> {
        rows(&self.lanes(), &self.initiatives(), &self.road.unfolded, self.today)
    }

    pub fn on_roadmap(&self) -> bool {
        self.page == Page::Roadmap
    }

    /// Opens the Roadmap on its own (the sidebar's Roadmap, a panel kept on it), fitted to the work. Back goes to the
    /// projects list only when it was opened from there (`road.from_list`).
    pub fn open_roadmap(&mut self, cx: &mut Context<Self>) {
        self.projects = self.board.borrow().projects();
        self.road.home = None;
        self.road.from_list = false;
        self.page = Page::Roadmap;
        self.card = None;
        self.notice = None;
        let rows = self.road_rows();
        let (a, b) = Plan::span(&rows, self.today);
        self.days = gantt::zoom::fitted(a, b, true);
        self.origin = a;
        cx.notify();
    }

    /// The zoom's hook (`zoom_by`, `set_stop`): past Quarter a project's Timeline turns into the Roadmap, with that project
    /// opened, and under it the Roadmap goes back to the project it came from (else the first one). False: not its zoom.
    pub(crate) fn rezoom(&mut self, want: f64, mid: Day, cx: &mut Context<Self>) -> bool {
        let to = gantt::zoom::ROADMAP_FROM;
        match self.page {
            Page::Project if self.tab == Tab::Timeline && want >= to => {
                if !self.key.is_empty() {
                    self.road.home = Some(self.key.clone());
                    self.road.unfolded.insert(self.key.clone());
                }
                self.road.from_list = self.from_list;
                self.page = Page::Roadmap;
                self.centre(gantt::zoom::clamp(want, true), mid);
            }
            Page::Roadmap if want >= to => self.centre(gantt::zoom::clamp(want, true), mid),
            Page::Roadmap => {
                let first = self.lanes().into_iter().find(|l| !matches!(l.project.cat, Cat::Done | Cat::Dropped)).map(|l| l.key);
                let Some(key) = self.road.home.clone().or(first) else {
                    // no project to zoom into: the Roadmap stays at its nearest
                    self.centre(to, mid);
                    cx.notify();
                    return true;
                };
                self.into_lane(&key, cx);
                self.centre(gantt::zoom::clamp(want, false), mid);
            }
            _ => return false,
        }
        cx.notify();
        true
    }

    fn centre(&mut self, days: f64, mid: Day) {
        self.days = days;
        self.origin = mid.adding(-((days / 2.0) as i32));
    }

    /// A project's Timeline, from the Roadmap: the one it came from as it was, another one opened.
    fn into_lane(&mut self, key: &str, cx: &mut Context<Self>) {
        let from_list = self.road.from_list;
        if self.key != key || (self.tasks.is_empty() && self.epics.is_empty()) {
            self.open_project(key, cx);
            if self.page != Page::Project {
                return;
            }
        }
        self.page = Page::Project;
        self.tab = Tab::Timeline;
        self.from_list = from_list;
    }

    /// A project's row picked on the Roadmap: its Timeline, fitted to its work.
    fn open_lane(&mut self, key: &str, cx: &mut Context<Self>) {
        self.into_lane(key, cx);
        if self.page == Page::Project {
            self.fit();
        }
        cx.notify();
    }

    /// A project's chevron: opened onto its epics, or folded.
    fn fold_lane(&mut self, key: &str, cx: &mut Context<Self>) {
        if !self.road.unfolded.remove(key) {
            self.road.unfolded.insert(key.to_string());
        }
        cx.notify();
    }

    /// Back (the chevron, ⎋) from the Roadmap: to the Timeline it was zoomed out of, else the projects list it was opened
    /// from; on its own it stays.
    pub(crate) fn leave_roadmap(&mut self, cx: &mut Context<Self>) {
        if let Some(key) = self.road.home.clone() {
            self.open_lane(&key, cx);
        } else if self.road.from_list {
            self.page = Page::List;
            cx.notify();
        }
    }

    /// What Back says on the Roadmap, if it goes anywhere.
    pub(crate) fn roadmap_back(&self) -> Option<&'static str> {
        if self.road.home.is_some() {
            Some("Back to the Timeline")
        } else if self.road.from_list {
            Some("Back to Projects")
        } else {
            None
        }
    }

    /// The projects list's Roadmap button: Back comes back to the list.
    pub(crate) fn roadmap_button(&mut self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        self.button(A_OPEN_ROADMAP, "Roadmap", false, p, cx, |v, cx| {
            v.open_roadmap(cx);
            v.road.from_list = true;
        })
    }

    /// The zoom's stops for the Timeline's bar and the Roadmap's: Roadmap is the fourth.
    pub(crate) fn roadmap_stop(&mut self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let on = self.on_roadmap();
        self.button(A_STOP_ROADMAP, Stop::Roadmap.title(), on, p, cx, |v, cx| v.set_stop(Stop::Roadmap, cx))
    }

    /// A press from the accessibility tree on one of the Roadmap's nodes.
    pub(crate) fn road_click(&mut self, id: u64, cx: &mut Context<Self>) -> bool {
        match id {
            A_STOP_ROADMAP => self.set_stop(Stop::Roadmap, cx),
            A_OPEN_ROADMAP => {
                self.open_roadmap(cx);
                self.road.from_list = true;
            }
            i if (A_RROW0..A_RFOLD0).contains(&i) && self.on_roadmap() => {
                let rows = self.road_rows();
                let Some(r) = rows.get((i - A_RROW0) as usize).cloned() else { return false };
                self.road_row(&rows, (i - A_RROW0) as usize, &r, cx);
            }
            i if (A_RFOLD0..A_RFOLD0 + 500).contains(&i) && self.on_roadmap() => {
                let rows = self.road_rows();
                let Some(key) = rows.get((i - A_RFOLD0) as usize).filter(|r| r.kind == RowKind::Project).and_then(|r| r.r#ref.clone()) else {
                    return false;
                };
                self.fold_lane(&key, cx);
            }
            _ => return false,
        }
        true
    }

    /// A row picked: a project's opens its Timeline, an epic's its project's; an initiative's heading does nothing.
    fn road_row(&mut self, rows: &[Row], ix: usize, r: &Row, cx: &mut Context<Self>) {
        let key = match r.kind {
            RowKind::Project => r.r#ref.clone(),
            RowKind::Epic => rows[..ix].iter().rev().find(|r| r.kind == RowKind::Project).and_then(|r| r.r#ref.clone()),
            _ => None,
        };
        if let Some(key) = key {
            self.open_lane(&key, cx);
        }
    }

    /// The Roadmap drawn: the zoom's bar, the months across, then a row for each initiative, project and opened epic.
    pub(crate) fn roadmap_el(&mut self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let today = self.today;
        let rows = self.road_rows();
        const LABEL: f32 = 16.0;
        let mut bar = div().flex().items_center().gap_1().px_3().py_1();
        for (i, stop) in [Stop::Week, Stop::Month, Stop::Quarter].into_iter().enumerate() {
            bar = bar.child(self.button(A_STOP0 + i as u64, stop.title(), false, p, cx, move |v, cx| v.set_stop(stop, cx)));
        }
        bar = bar
            .child(self.roadmap_stop(p, cx))
            .child(self.button(A_ZOOM_OUT, "Zoom out", false, p, cx, |v, cx| v.zoom_by(gantt::zoom::STEP, cx)))
            .child(self.button(A_ZOOM_IN, "Zoom in", false, p, cx, |v, cx| v.zoom_by(1.0 / gantt::zoom::STEP, cx)))
            .child(div().flex_1())
            .child(self.button(A_EARLIER, "Earlier", false, p, cx, |v, cx| v.shift(-1, cx)))
            .child(self.button(A_TODAY, "Today", false, p, cx, |v, cx| v.go_today(cx)))
            .child(self.button(A_LATER, "Later", false, p, cx, |v, cx| v.shift(1, cx)));
        // the axis: each month's first day in the window
        let mut axis = div().relative().h(rems(1.25)).flex_1().overflow_hidden();
        let last = self.origin.adding(self.days as i32 + 1);
        let (y, m, _) = self.origin.civil();
        let mut d = Day::ymd(y, m, 1);
        while d <= last {
            if d >= self.origin {
                let (yy, mm, _) = d.civil();
                let text = if mm == 1 { format!("{} {yy}", d.month_name()) } else { d.month_name().to_string() };
                axis = axis.child(div().absolute().left(relative(self.frac(d))).text_size(rems(0.65)).text_color(p.dim).child(text));
            }
            let (yy, mm, _) = d.civil();
            d = if mm == 12 { Day::ymd(yy + 1, 1, 1) } else { Day::ymd(yy, mm + 1, 1) };
        }
        let today_x = self.frac(today);
        let mut body = div().id("projects-roadmap").flex().flex_col().flex_1().overflow_y_scroll();
        for (ix, r) in rows.iter().enumerate() {
            let h = r.height();
            let words = r.words.clone().unwrap_or_default();
            let label = match r.kind {
                RowKind::Initiative => r.title.clone(),
                RowKind::Project => {
                    let epics = match r.count {
                        0 => "no epics".to_string(),
                        1 => "1 epic".to_string(),
                        n => format!("{n} epics"),
                    };
                    [Some(r.title.clone()), r.r#ref.clone(), Some(words.clone()), Some(epics)].into_iter().flatten().collect::<Vec<_>>().join(", ")
                }
                _ => [Some(r.title.clone()), r.r#ref.clone(), Some(words.clone())].into_iter().flatten().collect::<Vec<_>>().join(", "),
            };
            let role = if r.kind == RowKind::Initiative { Role::Heading } else { Role::ListItem };
            let tag = self.node(A_RROW0 + ix as u64, role, label, false, r.kind != RowKind::Initiative);
            let mut track_el = div().relative().flex_1().h_full().overflow_hidden();
            if let Some(m) = r.mark.as_ref().and_then(|m| self.mark_el(m, h, p)) {
                track_el = track_el.child(m);
            }
            if (0.0..1.0).contains(&today_x) && r.kind != RowKind::Initiative {
                track_el = track_el.child(div().absolute().top_0().h_full().left(relative(today_x)).w(rems(0.1)).bg(fade(p.accent, 0.8)));
            }
            // the chevron stands beside the row's button, not in it, so a press on it only folds
            const FOLD: f32 = 1.4;
            let mut fold_el = div().w(rems(FOLD)).h_full().flex().items_center().justify_end().pr_1();
            if r.kind == RowKind::Project && r.count > 0 {
                let key = r.r#ref.clone().unwrap_or_default();
                let what = format!("{} {}", if r.open { "Fold" } else { "Open" }, r.title);
                let fold = self.node(A_RFOLD0 + ix as u64, Role::Button, what, r.open, true);
                fold_el = fold_el.child(
                    div()
                        .id(("roadmap-fold", ix))
                        .relative()
                        .cursor_pointer()
                        .text_size(rems(0.8))
                        .text_color(p.dim)
                        .child(fold)
                        .child(if r.open { "▾" } else { "▸" })
                        .on_click(cx.listener(move |v, _, _, cx| v.fold_lane(&key, cx))),
                );
            }
            let name = div()
                .w(rems(LABEL - FOLD))
                .pl(rems(if r.kind == RowKind::Epic { 0.75 } else { 0.0 }))
                .pr_2()
                .truncate()
                .text_size(rems(if r.kind == RowKind::Initiative { 0.7 } else { 0.8 }))
                .when(r.kind == RowKind::Initiative, |d| d.text_color(p.dim))
                .when(r.kind != RowKind::Epic, |d| d.font_weight(gpui::FontWeight::SEMIBOLD))
                .child(r.title.clone());
            body = body.child(
                div().flex().items_center().h(rems(h)).child(fold_el).child(
                    div()
                        .id(("projects-rrow", ix))
                        .relative()
                        .flex()
                        .flex_1()
                        .items_center()
                        .h_full()
                        .when(r.kind != RowKind::Initiative, |d| d.cursor_pointer())
                        .child(tag)
                        .child(name)
                        .child(track_el)
                        .on_click(cx.listener(move |v, _, _, cx| {
                            let rows = v.road_rows();
                            if let Some(r) = rows.get(ix).cloned() {
                                v.road_row(&rows, ix, &r, cx);
                            }
                        })),
                ),
            );
        }
        if rows.is_empty() {
            body = body.child(div().p_4().text_color(p.dim).child("No open projects"));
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
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use gpui::{Context, Entity, IntoElement, Render, TestAppContext, VisualTestContext, Window, div};
    use next_board::{FixtureBoard, SharedBoard};

    use super::*;

    fn d(s: &str) -> Day {
        Day::parse(s).unwrap()
    }

    fn item(id: &str, level: Level, cat: Cat) -> Item {
        Item {
            id: id.into(),
            r#ref: id.to_uppercase(),
            title: format!("{id} title"),
            level,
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

    fn lane(key: &str, initiative: Option<&str>, cat: Cat, items: Vec<Item>) -> Lane {
        Lane { key: key.into(), project: item(key, Level::Project, cat), initiative: initiative.map(str::to_string), items, sprints: vec![] }
    }

    /// VEL: one epic with a dated task and one with nothing; GTM: no epics, days of its own.
    fn lanes() -> Vec<Lane> {
        let mut e1 = item("e1", Level::Epic, Cat::Active);
        e1.start = Some(d("2026-11-02"));
        let e2 = item("e2", Level::Epic, Cat::Backlog);
        let mut t1 = item("t1", Level::Task, Cat::Active);
        t1.parent = Some("e1".into());
        t1.start = Some(d("2026-11-03"));
        t1.target = Some(d("2026-11-20"));
        let mut gtm = lane("GTM", None, Cat::Todo, vec![]);
        gtm.project.start = Some(d("2026-12-01"));
        gtm.project.target = Some(d("2027-01-15"));
        vec![lane("VEL", Some("init_1"), Cat::Active, vec![e1, e2, t1]), gtm, lane("OLD", None, Cat::Done, vec![])]
    }

    fn heads() -> Vec<(String, String)> {
        vec![("init_1".into(), "Ship Next".into()), ("init_2".into(), "Nothing under it".into())]
    }

    #[test]
    fn projects_stand_under_their_initiatives_and_closed_ones_are_left_out() {
        let rows = rows(&lanes(), &heads(), &HashSet::new(), d("2026-11-07"));
        let seen: Vec<(RowKind, &str)> = rows.iter().map(|r| (r.kind, r.title.as_str())).collect();
        assert_eq!(
            seen,
            vec![
                (RowKind::Initiative, "Ship Next"),
                (RowKind::Project, "VEL title"),
                (RowKind::Initiative, "Other projects"),
                (RowKind::Project, "GTM title"),
            ],
            "an initiative with no open project has no heading; OLD is done"
        );
        let vel = &rows[1];
        assert_eq!(vel.r#ref.as_deref(), Some("VEL"));
        assert_eq!(vel.count, 1, "e2 has no days and no scheduled task");
        assert!(!vel.open);
        let m = vel.mark.as_ref().unwrap();
        assert!(!m.summary, "folded, a project is one bar");
        assert_eq!(m.span.0, d("2026-11-02"));
        assert_eq!(rows[3].mark.as_ref().unwrap().span, (d("2026-12-01"), d("2027-01-15")), "GTM's own days");
    }

    #[test]
    fn an_opened_project_shows_its_epics_under_a_line_across_them() {
        let open: HashSet<String> = ["VEL".to_string()].into();
        let rows = rows(&lanes(), &heads(), &open, d("2026-11-07"));
        assert_eq!(rows[1].kind, RowKind::Project);
        assert!(rows[1].open);
        assert!(rows[1].mark.as_ref().unwrap().summary, "opened, a line across its epics");
        assert_eq!((rows[2].kind, rows[2].id.as_str()), (RowKind::Epic, "e1"));
        assert_eq!(rows[2].mark.as_ref().unwrap().span, (d("2026-11-02"), d("2026-11-20")));
        assert_eq!(rows[3].kind, RowKind::Initiative, "the epic with no plan isn't drawn");
    }

    #[test]
    fn an_initiative_the_board_hasnt_named_goes_with_other_projects() {
        let mut ls = lanes();
        ls[0].initiative = Some("init_9".into());
        let rows = rows(&ls, &heads(), &HashSet::new(), d("2026-11-07"));
        assert_eq!(rows[0].title, "Other projects");
        assert_eq!(rows.iter().filter(|r| r.kind == RowKind::Initiative).count(), 1);
    }

    #[test]
    fn its_node_ids_stay_in_the_screens_range() {
        for id in [A_RROW0, A_RFOLD0 - 1, A_RFOLD0, A_RFOLD0 + 499, A_STOP_ROADMAP, A_OPEN_ROADMAP] {
            assert!((120_000..130_000).contains(&id), "{id}");
        }
        assert!(clicks(A_RROW0) && clicks(A_RFOLD0 + 1) && clicks(A_STOP_ROADMAP) && !clicks(A_RROW0 - 1));
    }

    struct Host(Entity<ProjectsView>);
    impl Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size_full().child(self.0.clone())
        }
    }

    fn drawn(cx: &mut TestAppContext) -> (Entity<ProjectsView>, &mut VisualTestContext) {
        cx.update(|cx| next_theme::install(cx, "night"));
        let fixture = Rc::new(RefCell::new(FixtureBoard::new()));
        let shared: SharedBoard = fixture.clone();
        let (host, cx) = cx.add_window_view(|_, cx| Host(crate::view(shared, cx)));
        cx.simulate_resize(gpui::size(gpui::px(1400.), gpui::px(900.)));
        let v = host.read_with(cx, |h, _| h.0.clone());
        v.update(cx, |v, _| v.today = Day::ymd(2026, 11, 7));
        (v, cx)
    }

    /// Zoomed out past Quarter, VEL's Timeline turns into the Roadmap with VEL opened; zoomed back in, it's VEL's
    /// Timeline again, and Back from the Roadmap goes there too.
    #[gpui::test]
    fn zooming_out_of_a_timeline_opens_the_roadmap_and_back_in_returns(cx: &mut TestAppContext) {
        let (v, cx) = drawn(cx);
        v.update(cx, |v, cx| {
            v.open_project("VEL", cx);
            v.set_tab(Tab::Timeline, cx);
            v.set_stop(Stop::Quarter, cx);
            v.zoom_by(gantt::zoom::STEP, cx);
        });
        cx.run_until_parked();
        v.read_with(cx, |v, _| {
            assert!(v.on_roadmap(), "past Quarter is the Roadmap");
            assert_eq!(v.page_title(), "Roadmap");
            assert!(v.days >= gantt::zoom::ROADMAP_FROM);
            assert!(v.road.unfolded.contains("VEL"), "the project it came from is opened");
            assert_eq!(v.roadmap_back(), Some("Back to the Timeline"));
            let rows = v.road_rows();
            assert!(rows.iter().any(|r| r.kind == RowKind::Project && r.r#ref.as_deref() == Some("VEL") && r.open));
        });
        v.update(cx, |v, cx| v.set_stop(Stop::Month, cx));
        v.read_with(cx, |v, _| {
            assert_eq!(v.page_title(), "VEL · Timeline");
            assert_eq!(v.days, Stop::Month.days());
        });
        v.update(cx, |v, cx| {
            v.set_stop(Stop::Roadmap, cx);
            v.back(cx);
        });
        v.read_with(cx, |v, _| assert_eq!(v.page_title(), "VEL · Timeline", "Back goes to the Timeline it came from"));
    }

    /// Opened from the projects list: a project's row opens its Timeline, and its chevron opens it onto its epics.
    #[gpui::test]
    fn a_projects_row_opens_its_timeline_and_its_chevron_folds_it(cx: &mut TestAppContext) {
        let (v, cx) = drawn(cx);
        v.update(cx, |v, cx| v.road_click(A_OPEN_ROADMAP, cx));
        cx.run_until_parked();
        let (fold, row) = v.read_with(cx, |v, _| {
            assert!(v.on_roadmap());
            assert_eq!(v.roadmap_back(), Some("Back to Projects"));
            let rows = v.road_rows();
            assert!(rows.first().is_some_and(|r| r.kind == RowKind::Initiative), "{rows:?}");
            let ix = rows.iter().position(|r| r.kind == RowKind::Project && r.r#ref.as_deref() == Some("VEL")).expect("VEL's lane");
            (A_RFOLD0 + ix as u64, A_RROW0 + ix as u64)
        });
        let had = v.read_with(cx, |v, _| v.road.unfolded.contains("VEL"));
        v.update(cx, |v, cx| v.road_click(fold, cx));
        let count = v.read_with(cx, |v, _| v.road_rows().iter().find(|r| r.r#ref.as_deref() == Some("VEL")).map(|r| r.count).unwrap_or(0));
        if count > 0 {
            // the chevron is there only when it has epics to show
            v.read_with(cx, |v, _| assert_ne!(v.road.unfolded.contains("VEL"), had));
        }
        v.update(cx, |v, cx| assert!(v.road_click(row, cx)));
        v.read_with(cx, |v, _| {
            assert_eq!(v.page_title(), "VEL · Timeline");
            assert!(v.from_list, "Back from it goes to the list the Roadmap came from");
        });
        v.update(cx, |v, cx| {
            v.open_roadmap(cx);
            v.road.from_list = true;
            v.back(cx);
        });
        v.read_with(cx, |v, _| assert_eq!(v.page_title(), "Projects"));
    }
}
