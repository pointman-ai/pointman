//! The telemetry board (TelemetryView.swift, ported): what the agents used (tokens, working time, woken runs), who
//! wrote to whom, and each machine's CPU, memory, GPU and temperature. The board keeps the layout (which panels, how
//! big, in what order) and turns each panel into a chart; this draws them in a grid of 4 columns (2 when narrow): a
//! small panel takes one, medium half the row, full all of it. A period (Today, 7 days, 30 days) and a breakdown
//! (agent, model, client, machine, total) pick what it asks for; panels can be added and taken off.

use std::time::Duration;

use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, Focusable, FontWeight, IntoElement, Render, ScrollHandle, Window,
    div, prelude::*, px, relative, rems,
};
use next_board::{SharedBoard, pb};
use next_theme::tokens::{Radius, Space, TypeStyle, Typed, pt};
use next_theme::{Palette, icon, palette};
use next_ui::a11y::{self, Fragment, Screen};
use next_ui::accesskit::{self, Action as A11yAction, Node, NodeId, Role};
use next_ui::{Rects, arect, forget, track};

use crate::{chart, tint};

/// this screen's node ids: 165000–169899
pub const A_ROOT: u64 = 165_000;
const A_PERIOD0: u64 = 165_001;
const A_BY0: u64 = 165_010;
const A_ADD: u64 = 165_020;
const A_RETRY: u64 = 165_021;
const A_ADDABLE0: u64 = 165_030;
const A_PANEL0: u64 = 165_100;
/// each panel's nodes: its card, then its remove button
const PANEL_STRIDE: u64 = 10;
pub const A_END: u64 = 169_900;

/// how often telemetry's count of changes is looked at for an answer from core (one number compared; the board is
/// read again only when it has moved)
const WATCH: Duration = Duration::from_millis(500);
/// the looks between two asks of core while it's shown: a minute
const RELOAD_TICKS: u32 = 120;

pub const PERIODS: [(i32, &str); 3] = [(1, "Today"), (7, "7 days"), (30, "30 days")];
pub const BREAKDOWNS: [&str; 5] = ["agent", "model", "client", "machine", "total"];

pub struct TelemetryView {
    board: SharedBoard,
    days: i32,
    by: &'static str,
    /// the grouping `data` was read for
    shown_by: &'static str,
    data: Option<pb::Telemetry>,
    error: Option<String>,
    /// the board's count of telemetry's changes when it was last read
    seen: u64,
    /// drawn since the ticker last asked whether it is: only a panel that's shown is drawn
    drawn: bool,
    /// the ticker asked to be drawn, and the next look sees whether it was (`Shown`)
    shown: Shown,
    /// looks since core was last asked by the ticker
    ticks: u32,
    /// the Add Panel list is open
    adding: bool,
    rects: Rects,
    focus: FocusHandle,
    scroll: ScrollHandle,
    _ticker: gpui::Task<()>,
}

/// Whether the panel is on screen, as its ticker knows it. Nothing tells a view it's hidden (the window keeps its
/// Telemetry screen once made, and a panel may sit behind another), so each minute it asks to be drawn and sees
/// whether it was: a hidden one isn't, and stops asking core until it's drawn again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shown {
    /// drawn when last asked (or new, and about to be)
    Yes,
    /// asked to be drawn a look ago
    Asked,
    /// wasn't drawn when asked: hidden
    No,
}

pub fn new(board: SharedBoard, cx: &mut App) -> Entity<TelemetryView> {
    cx.new(|cx| {
        // core's numbers move slowly: asked again once a minute while it's shown, as Swift's TelemetryView. Between,
        // telemetry that has changed (an answer from core is here) is read again.
        let ticker = cx.spawn(async move |this: gpui::WeakEntity<TelemetryView>, cx: &mut gpui::AsyncApp| {
            loop {
                cx.background_executor().timer(WATCH).await;
                if this.update(cx, |v, cx| v.look(cx)).is_err() {
                    return;
                }
            }
        });
        let mut v = TelemetryView {
            board,
            days: 7,
            by: "agent",
            shown_by: "agent",
            data: None,
            error: None,
            seen: 0,
            drawn: false,
            shown: Shown::Yes,
            ticks: 0,
            adding: false,
            rects: Rects::default(),
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            _ticker: ticker,
        };
        v.read(cx);
        v
    })
}

impl TelemetryView {
    /// The ticker's look, twice a second. Shown: core is asked again each minute, and telemetry that has changed is
    /// read. Hidden: core isn't asked, until the look after it's drawn again, which asks at once (its numbers may be
    /// hours old).
    fn look(&mut self, cx: &mut Context<Self>) {
        self.ticks += 1;
        match self.shown {
            Shown::Asked if self.drawn => {
                self.shown = Shown::Yes;
                self.ticks = 0;
                self.reload(cx);
            }
            Shown::Asked => self.shown = Shown::No,
            Shown::No if self.drawn => {
                self.shown = Shown::Yes;
                self.ticks = 0;
                self.reload(cx);
            }
            Shown::Yes if self.ticks >= RELOAD_TICKS => {
                // (a view that isn't in the window isn't drawn for this)
                self.drawn = false;
                self.shown = Shown::Asked;
                cx.notify();
            }
            _ => {
                if self.board.borrow().telemetry_version() != self.seen {
                    self.read(cx);
                }
            }
        }
    }

    /// Asks core again (Reload, Try Again, the minute's tick), and shows what the board has meanwhile.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        self.board.borrow_mut().reload_telemetry(self.days, self.by);
        self.read(cx);
    }

    /// Shows what the board has for these days and grouping: its telemetry, why core didn't answer, or (neither yet)
    /// that it's loading. Another period's numbers aren't left under this one's name. Numbers kept from before a
    /// read core refused stay, and say so.
    fn read(&mut self, cx: &mut Context<Self>) {
        let board = self.board.borrow();
        self.seen = board.telemetry_version();
        match board.telemetry(self.days, self.by) {
            Some(t) => {
                self.data = Some(t);
                self.error = board.telemetry_problem(self.days, self.by).map(|why| format!("Couldn't reload: {why} These are the last numbers read."));
            }
            None => {
                self.error = board.telemetry_problem(self.days, self.by);
                if self.data.as_ref().is_some_and(|t| t.days != self.days) || self.shown_by != self.by {
                    self.data = None;
                }
            }
        }
        if self.data.is_some() {
            self.shown_by = self.by;
        }
        drop(board);
        cx.notify();
    }

    pub fn data(&self) -> Option<&pb::Telemetry> {
        self.data.as_ref()
    }

    pub fn days(&self) -> i32 {
        self.days
    }

    pub fn set_days(&mut self, days: i32, cx: &mut Context<Self>) {
        if self.days != days {
            self.days = days;
            self.read(cx);
        }
    }

    pub fn set_breakdown(&mut self, by: &str, cx: &mut Context<Self>) {
        let Some(b) = BREAKDOWNS.iter().find(|b| **b == by) else { return };
        if self.by != *b {
            self.by = b;
            self.read(cx);
        }
    }

    /// The layout to change: core's, or (before it sends one) the panels shown.
    fn current(&self) -> Vec<pb::PanelPlace> {
        let Some(t) = &self.data else { return vec![] };
        if !t.layout.is_empty() {
            return t.layout.clone();
        }
        t.panels
            .iter()
            .map(|p| {
                let mut place = pb::PanelPlace::default();
                place.panel = p.panel.clone();
                place.size = p.size;
                place
            })
            .collect()
    }

    /// The panels there are that the board hasn't: (panel, title, description).
    pub fn addable(&self) -> Vec<(String, String, String)> {
        let Some(t) = &self.data else { return vec![] };
        let current = self.current();
        t.available
            .iter()
            .filter(|a| !current.iter().any(|c| c.panel == a.panel))
            .map(|a| (a.panel.clone(), a.title.clone(), a.description.clone()))
            .collect()
    }

    /// Puts a panel on the board at its own size, at the end.
    pub fn add(&mut self, panel: &str, cx: &mut Context<Self>) {
        let Some(t) = &self.data else { return };
        let size = t.available.iter().find(|a| a.panel == panel).map(|a| a.size).filter(|s| s.to_i32() != 0).unwrap_or(pb::PanelSize::PANEL_SIZE_MEDIUM.into());
        let mut layout = self.current();
        let mut place = pb::PanelPlace::default();
        place.panel = panel.to_string();
        place.size = size;
        layout.push(place);
        self.board.borrow_mut().set_telemetry_layout(layout);
        self.adding = false;
        self.read(cx);
    }

    /// Takes a panel off the board.
    pub fn remove(&mut self, panel: &str, cx: &mut Context<Self>) {
        let layout: Vec<pb::PanelPlace> = self.current().into_iter().filter(|p| p.panel != panel).collect();
        self.board.borrow_mut().set_telemetry_layout(layout);
        self.read(cx);
    }

    /// Does one of its actions (`actions()`). False: not one of its.
    pub fn run(&mut self, id: &str, cx: &mut Context<Self>) -> bool {
        match id {
            "telemetry.today" => self.set_days(1, cx),
            "telemetry.week" => self.set_days(7, cx),
            "telemetry.month" => self.set_days(30, cx),
            "telemetry.reload" => self.reload(cx),
            _ => return false,
        }
        true
    }

    /// how many columns: 2 when it's narrower than 560 points (as it was last drawn), else 4
    fn columns(&self) -> usize {
        match self.rects.borrow().get(&A_ROOT) {
            Some(b) if f32::from(b.size.width) < 560. => 2,
            _ => 4,
        }
    }

    // MARK: drawing

    fn segment(&self, p: &Palette, id: (&'static str, usize), node: u64, words: String, on: bool) -> gpui::Stateful<gpui::Div> {
        div()
            .id(id)
            .relative()
            .px_2()
            .py(rems(0.15))
            .rounded_md()
            .typed(TypeStyle::Caption, p)
            .cursor_pointer()
            .when(on, |d| d.bg(p.surface).border_1().border_color(p.edge).font_weight(FontWeight::SEMIBOLD))
            .when(!on, |d| d.text_color(p.dim))
            .child(track(&self.rects, node))
            .child(words)
    }

    fn controls(&self, p: &Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let can_add = !self.addable().is_empty();
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_3()
            .child(div().flex().gap(px(2.)).p(px(2.)).rounded_lg().bg(tint(p.text, 0.06)).children(PERIODS.iter().enumerate().map(|(k, (days, name))| {
                let days = *days;
                self.segment(p, ("telemetry-period", k), A_PERIOD0 + k as u64, name.to_string(), self.days == days)
                    .on_click(cx.listener(move |v, _, _, cx| v.set_days(days, cx)))
            })))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(div().typed(TypeStyle::Caption, p).text_color(p.dim).child("By"))
                    .child(div().flex().gap(px(2.)).p(px(2.)).rounded_lg().bg(tint(p.text, 0.06)).children(BREAKDOWNS.iter().enumerate().map(|(k, by)| {
                        let by = *by;
                        let mut name = by.to_string();
                        name[..1].make_ascii_uppercase();
                        self.segment(p, ("telemetry-by", k), A_BY0 + k as u64, name, self.by == by)
                            .on_click(cx.listener(move |v, _, _, cx| v.set_breakdown(by, cx)))
                    }))),
            )
            .child(div().flex_1())
            .when(can_add, |d| {
                d.child(
                    div()
                        .id("telemetry-add")
                        .relative()
                        .px_2()
                        .py(rems(0.15))
                        .rounded_md()
                        .border_1()
                        .border_color(if self.adding { p.accent } else { p.edge })
                        .typed(TypeStyle::Caption, p)
                        .cursor_pointer()
                        .child(track(&self.rects, A_ADD))
                        .child("＋ Add Panel")
                        .on_click(cx.listener(|v, _, _, cx| {
                            v.adding = !v.adding;
                            cx.notify();
                        })),
                )
            })
    }

    fn addable_list(&self, p: &Palette, cx: &mut Context<Self>) -> impl IntoElement {
        div().flex().flex_wrap().gap_2().children(self.addable().into_iter().enumerate().map(|(k, (panel, title, description))| {
            div()
                .id(("telemetry-addable", k))
                .relative()
                .flex()
                .flex_col()
                .max_w(rems(18.))
                .px_2()
                .py_1()
                .rounded_md()
                .border_1()
                .border_color(p.edge)
                .bg(p.surface)
                .cursor_pointer()
                .child(track(&self.rects, A_ADDABLE0 + k as u64))
                .child(div().typed(TypeStyle::Subheadline, p).font_weight(FontWeight::MEDIUM).child(title))
                .when(!description.is_empty(), |d| d.child(div().typed(TypeStyle::Caption, p).text_color(p.dim).truncate().child(description)))
                .on_click(cx.listener(move |v, _, _, cx| v.add(&panel, cx)))
        }))
    }

    fn panel(&self, p: &Palette, k: usize, panel: &pb::telemetry::Panel, cx: &mut Context<Self>) -> AnyElement {
        let c = &panel.chart;
        let name = panel.panel.clone();
        let about = c.description.clone().filter(|d| !d.is_empty());
        // a panel (ChartView.swift:61-86): 12 round it on the surface, radius 12, its edge; its title in subheadline
        // semibold and what it shows in caption under it, 6 between
        div()
            .relative()
            .flex()
            .flex_col()
            .gap(pt(6.))
            .size_full()
            .p(pt(Space::M))
            .rounded(pt(Radius::CARD))
            .bg(p.surface)
            .border_1()
            .border_color(p.edge)
            .child(track(&self.rects, A_PANEL0 + k as u64 * PANEL_STRIDE))
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap(pt(Space::S))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .gap(pt(2.))
                            .child(div().typed(TypeStyle::Subheadline, p).font_weight(FontWeight::SEMIBOLD).truncate().child(c.title.clone()))
                            .children(about.map(|d| div().typed(TypeStyle::Caption, p).text_color(p.dim).truncate().child(d))),
                    )
                    .child(
                        div()
                            .id(("telemetry-remove", k))
                            .relative()
                            .flex_none()
                            .cursor_pointer()
                            .child(track(&self.rects, A_PANEL0 + k as u64 * PANEL_STRIDE + 1))
                            .child(icon("xmark").size(TypeStyle::Caption.size()).weight(FontWeight::SEMIBOLD).color(next_theme::tokens::alpha(p.text, 0.35)))
                            .on_click(cx.listener(move |v, _, _, cx| v.remove(&name, cx))),
                    ),
            )
            .child(div().h(rems(chart::height(c))).w_full().child(chart::draw(p, c)))
            .into_any_element()
    }

    /// Panels in rows that fill the grid, in the board's order: (index, span) each.
    fn rows(&self) -> Vec<Vec<(usize, usize)>> {
        let cols = self.columns();
        let mut out: Vec<Vec<(usize, usize)>> = vec![];
        let mut row: Vec<(usize, usize)> = vec![];
        let mut used = 0;
        for (i, p) in self.data.iter().flat_map(|t| t.panels.iter()).enumerate() {
            let s = match p.size.as_known() {
                Some(pb::PanelSize::PANEL_SIZE_SMALL) => 1,
                Some(pb::PanelSize::PANEL_SIZE_FULL) => cols,
                _ => 2,
            }
            .min(cols);
            if used + s > cols && !row.is_empty() {
                out.push(std::mem::take(&mut row));
                used = 0;
            }
            row.push((i, s));
            used += s;
        }
        if !row.is_empty() {
            out.push(row);
        }
        out
    }
}

impl Focusable for TelemetryView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for TelemetryView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.drawn = true;
        forget(&self.rects, A_ROOT..A_END);
        a11y::request(window, cx);
        let p = palette(cx).clone();
        let cols = self.columns();
        let rows = self.rows();
        let panels: Vec<pb::telemetry::Panel> = self.data.as_ref().map(|t| t.panels.clone()).unwrap_or_default();
        let grid = div().flex().flex_col().children(rows.into_iter().map(|row| {
            let used: usize = row.iter().map(|r| r.1).sum();
            div()
                .flex()
                .items_start()
                .w_full()
                .children(row.into_iter().map(|(i, span)| {
                    div().w(relative(span as f32 / cols as f32)).p(rems(0.375)).child(self.panel(&p, i, &panels[i], cx))
                }))
                .when(used < cols, |d| d.child(div().w(relative((cols - used) as f32 / cols as f32))))
        }));
        div()
            .id("telemetry")
            .key_context("Telemetry")
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .child(track(&self.rects, A_ROOT))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .p_4()
                    .child(self.controls(&p, cx))
                    .when(self.adding, |d| d.child(self.addable_list(&p, cx)))
                    .children(self.error.clone().map(|e| {
                        div().flex().items_center().gap_2().typed(TypeStyle::Subheadline, &p).text_color(p.dim).child(e).child(
                            div()
                                .id("telemetry-retry")
                                .relative()
                                .px_2()
                                .rounded_md()
                                .border_1()
                                .border_color(p.edge)
                                .cursor_pointer()
                                .child(track(&self.rects, A_RETRY))
                                .child("Try Again")
                                .on_click(cx.listener(|v, _, _, cx| v.reload(cx))),
                        )
                    }))
                    .when(self.data.is_none() && self.error.is_none(), |d| d.child(div().typed(TypeStyle::Callout, &p).font_weight(FontWeight::NORMAL).text_color(p.dim).child("Loading…")))
                    .child(div().mx(rems(-0.375)).child(grid)),
            )
    }
}

impl Screen for TelemetryView {
    fn rects(&self) -> Rects {
        self.rects.clone()
    }

    fn fragment(&self, _cx: &App) -> Fragment {
        let rects = self.rects.borrow();
        let mut nodes: Vec<(NodeId, Node)> = vec![];
        let mut kids = vec![];
        let node = |id: u64, mut n: Node, nodes: &mut Vec<(NodeId, Node)>| -> Option<NodeId> {
            let b = rects.get(&id)?;
            n.set_bounds(arect(*b));
            nodes.push((NodeId(id), n));
            Some(NodeId(id))
        };
        for (k, (days, name)) in PERIODS.iter().enumerate() {
            let mut n = Node::new(Role::RadioButton);
            n.set_label(format!("Period: {name}"));
            n.set_selected(self.days == *days);
            n.add_action(A11yAction::Click);
            kids.extend(node(A_PERIOD0 + k as u64, n, &mut nodes));
        }
        for (k, by) in BREAKDOWNS.iter().enumerate() {
            let mut n = Node::new(Role::RadioButton);
            n.set_label(format!("Break down by {by}"));
            n.set_selected(self.by == *by);
            n.add_action(A11yAction::Click);
            kids.extend(node(A_BY0 + k as u64, n, &mut nodes));
        }
        let mut add = Node::new(Role::Button);
        add.set_label("Add Panel");
        add.set_expanded(self.adding);
        add.add_action(A11yAction::Click);
        kids.extend(node(A_ADD, add, &mut nodes));
        let mut retry = Node::new(Role::Button);
        retry.set_label("Try Again");
        retry.add_action(A11yAction::Click);
        kids.extend(node(A_RETRY, retry, &mut nodes));
        for (k, (_, title, description)) in self.addable().into_iter().enumerate() {
            let mut n = Node::new(Role::Button);
            n.set_label(format!("Add {title}"));
            if !description.is_empty() {
                n.set_description(description);
            }
            n.add_action(A11yAction::Click);
            kids.extend(node(A_ADDABLE0 + k as u64, n, &mut nodes));
        }
        for (k, panel) in self.data.iter().flat_map(|t| t.panels.iter()).enumerate() {
            let base = A_PANEL0 + k as u64 * PANEL_STRIDE;
            if base + 1 >= A_END {
                break;
            }
            let c = &panel.chart;
            let mut remove = Node::new(Role::Button);
            remove.set_label(format!("Remove {} from the board", c.title));
            remove.add_action(A11yAction::Click);
            let remove = node(base + 1, remove, &mut nodes);
            let mut n = Node::new(Role::Figure);
            n.set_label(c.title.clone());
            let text = chart::summary(c, 12);
            n.set_description(match &c.description {
                Some(d) if !d.is_empty() => format!("{d}. {text}"),
                _ => text,
            });
            n.set_children(remove.into_iter().collect::<Vec<_>>());
            kids.extend(node(base, n, &mut nodes));
        }
        let mut root = Node::new(Role::Group);
        root.set_label(format!("Telemetry: {} days by {}", self.days, self.by));
        root.set_children(kids);
        if let Some(b) = rects.get(&A_ROOT) {
            root.set_bounds(arect(*b));
        }
        nodes.push((NodeId(A_ROOT), root));
        Fragment { root: NodeId(A_ROOT), nodes, focus: None }
    }

    fn act(&mut self, req: &accesskit::ActionRequest, cx: &mut Context<Self>) -> bool {
        let id = req.target_node.0;
        if !(A_ROOT..A_END).contains(&id) || req.action != A11yAction::Click {
            return false;
        }
        match id {
            _ if (A_PERIOD0..A_PERIOD0 + 3).contains(&id) => self.set_days(PERIODS[(id - A_PERIOD0) as usize].0, cx),
            _ if (A_BY0..A_BY0 + 5).contains(&id) => self.set_breakdown(BREAKDOWNS[(id - A_BY0) as usize], cx),
            A_ADD => {
                self.adding = !self.adding;
                cx.notify();
            }
            A_RETRY => self.reload(cx),
            _ if (A_ADDABLE0..A_PANEL0).contains(&id) => {
                let Some((panel, _, _)) = self.addable().get((id - A_ADDABLE0) as usize).cloned() else { return false };
                self.add(&panel, cx);
            }
            _ if id >= A_PANEL0 && (id - A_PANEL0) % PANEL_STRIDE == 1 => {
                let k = ((id - A_PANEL0) / PANEL_STRIDE) as usize;
                let Some(name) = self.data.as_ref().and_then(|t| t.panels.get(k)).map(|p| p.panel.clone()) else { return false };
                self.remove(&name, cx);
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

    fn board(cx: &mut TestAppContext) -> Entity<TelemetryView> {
        cx.update(|cx| next_theme::install(cx, "night"));
        cx.update(|cx| new(next_board::fixture(), cx))
    }

    #[gpui::test]
    fn it_loads_the_board_and_packs_rows(cx: &mut TestAppContext) {
        let v = board(cx);
        v.read_with(cx, |v, _| {
            assert_eq!(v.data().unwrap().panels.len(), 20);
            let rows = v.rows();
            // four small stat cards fill the first row of 4
            assert_eq!(rows[0].iter().map(|r| r.1).collect::<Vec<_>>(), [1, 1, 1, 1]);
            // the machines table is full width
            assert_eq!(rows[1], [(4, 4)]);
            assert!(rows.iter().all(|r| r.iter().map(|x| x.1).sum::<usize>() <= 4));
        });
    }

    #[gpui::test]
    fn period_add_and_remove(cx: &mut TestAppContext) {
        let v = board(cx);
        v.update(cx, |v, cx| assert!(v.run("telemetry.today", cx)));
        v.read_with(cx, |v, _| assert_eq!(v.days(), 1));
        let addable = v.read_with(cx, |v, _| v.addable());
        v.update(cx, |v, cx| v.remove("cpu", cx));
        v.read_with(cx, |v, _| {
            assert!(!v.data().unwrap().panels.iter().any(|p| p.panel == "cpu"));
            assert_eq!(v.addable().len(), addable.len() + 1);
        });
        v.update(cx, |v, cx| v.add("cpu", cx));
        v.read_with(cx, |v, _| assert_eq!(v.data().unwrap().panels.last().unwrap().panel, "cpu"));
    }

    /// A board as a live one is to telemetry: none until core's answer comes (its version going up when it does), or
    /// why core didn't answer; a reload asks again.
    #[derive(Default)]
    struct Slow {
        here: Option<pb::Telemetry>,
        why: Option<String>,
        /// the whole board's count of changes, and telemetry's own
        version: u64,
        telemetry_version: u64,
        reloads: Vec<(i32, String)>,
        /// how often its telemetry was read
        reads: std::cell::Cell<u32>,
    }

    impl next_board::Board for Slow {
        fn me(&self) -> String {
            "james".into()
        }
        fn counts(&self) -> next_board::Counts {
            next_board::Counts::default()
        }
        fn projects(&self) -> Vec<next_board::Project> {
            vec![]
        }
        fn channels(&self) -> Vec<next_board::Channel> {
            vec![]
        }
        fn groups(&self) -> Vec<next_board::Group> {
            vec![]
        }
        fn threads(&self, _: &str) -> Vec<next_board::Thread> {
            vec![]
        }
        fn inbox(&self) -> Vec<next_board::Thread> {
            vec![]
        }
        fn needs_you(&self) -> Vec<next_board::Thread> {
            vec![]
        }
        fn tasks(&self, _: &str) -> Vec<next_board::Task> {
            vec![]
        }
        fn panes(&self) -> Vec<next_board::Pane> {
            vec![]
        }
        fn posts(&self, _: &str) -> Vec<next_board::Post> {
            vec![]
        }
        fn reply(&mut self, _: &str, _: &str) -> Option<next_board::Post> {
            None
        }
        fn read(&mut self, _: &str) {}
        fn version(&self) -> u64 {
            self.version
        }
        fn telemetry_version(&self) -> u64 {
            self.telemetry_version
        }
        fn telemetry(&self, days: i32, _: &str) -> Option<pb::Telemetry> {
            self.reads.set(self.reads.get() + 1);
            self.here.clone().filter(|t| t.days == days)
        }
        fn telemetry_problem(&self, _: i32, _: &str) -> Option<String> {
            self.why.clone()
        }
        fn reload_telemetry(&mut self, days: i32, by: &str) {
            self.reloads.push((days, by.to_string()));
            self.why = None;
        }
    }

    #[gpui::test]
    fn a_live_boards_telemetry_is_loading_until_it_comes_and_a_failure_says_why_until_a_retry(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "night"));
        let slow = std::rc::Rc::new(std::cell::RefCell::new(Slow::default()));
        let board: SharedBoard = slow.clone();
        let v = cx.update(|cx| new(board, cx));
        // asked for, not here: loading, not an error
        v.read_with(cx, |v, _| assert!(v.data().is_none() && v.error.is_none(), "loading: {:?}", v.error));
        // core's answer comes: the next look shows it
        let week = next_board::fixture().borrow().telemetry(7, "agent").unwrap();
        {
            let mut b = slow.borrow_mut();
            b.here = Some(week.clone());
            b.telemetry_version += 1;
        }
        cx.executor().advance_clock(WATCH + Duration::from_millis(10));
        cx.run_until_parked();
        v.read_with(cx, |v, _| assert_eq!(v.data().map(|t| t.days), Some(7), "shown once it's here"));
        assert!(slow.borrow().reloads.is_empty(), "a look isn't an ask of core");
        // another period: its numbers aren't here yet, and the week's aren't left under its name
        v.update(cx, |v, cx| v.set_days(30, cx));
        v.read_with(cx, |v, _| assert!(v.data().is_none() && v.error.is_none(), "the month is loading"));
        // core doesn't answer for it: why, in its words
        {
            let mut b = slow.borrow_mut();
            b.why = Some("telemetry is resting".into());
            b.telemetry_version += 1;
        }
        cx.executor().advance_clock(WATCH + Duration::from_millis(10));
        cx.run_until_parked();
        v.read_with(cx, |v, _| assert_eq!(v.error.as_deref(), Some("telemetry is resting")));
        // Try Again asks core again: loading once more
        v.update(cx, |v, cx| v.reload(cx));
        assert_eq!(slow.borrow().reloads, vec![(30, "agent".to_string())]);
        v.read_with(cx, |v, _| assert!(v.error.is_none()));
        // never drawn (no window has it): a minute on, core isn't asked for it
        let n = slow.borrow().reloads.len();
        cx.executor().advance_clock(Duration::from_secs(185));
        cx.run_until_parked();
        assert_eq!(slow.borrow().reloads.len(), n, "a panel nobody sees asks core nothing");
    }

    struct Host(Entity<TelemetryView>, bool);
    impl Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size_full().when(self.1, |d| d.child(self.0.clone()))
        }
    }

    /// `n` looks of the ticker, the window drawn after each as a window with something to draw is.
    fn looks(cx: &mut gpui::VisualTestContext, n: u32) {
        for _ in 0..n {
            cx.executor().advance_clock(WATCH);
            cx.run_until_parked();
            cx.update(|w, cx| {
                w.refresh();
                w.draw(cx).clear();
            });
            cx.run_until_parked();
        }
    }

    #[gpui::test]
    fn core_is_asked_each_minute_only_while_the_panel_is_shown_and_at_once_when_it_is_again(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "night"));
        let slow = std::rc::Rc::new(std::cell::RefCell::new(Slow::default()));
        slow.borrow_mut().here = Some(next_board::fixture().borrow().telemetry(7, "agent").unwrap());
        let board: SharedBoard = slow.clone();
        let (host, cx) = cx.add_window_view(|_, cx| Host(new(board, cx), true));
        let reloads = || slow.borrow().reloads.len();
        // (the window is drawn only round the minute's look: 900 draws of the whole board took this test past a
        // minute, beside the trace's frame-time test)
        let quiet = |cx: &mut gpui::VisualTestContext, n: u32| {
            for _ in 0..n {
                cx.executor().advance_clock(WATCH);
                cx.run_until_parked();
            }
        };
        // shown: asked again each minute, as Swift's panel
        quiet(cx, RELOAD_TICKS - 2);
        looks(cx, 4);
        assert_eq!(reloads(), 1, "a minute shown: asked once");
        quiet(cx, RELOAD_TICKS - 3);
        looks(cx, 4);
        assert_eq!(reloads(), 2, "and the next minute");
        // hidden (another screen is in the window): not asked, however long
        host.update(cx, |h, cx| {
            h.1 = false;
            cx.notify();
        });
        quiet(cx, RELOAD_TICKS - 3);
        looks(cx, 4);
        quiet(cx, RELOAD_TICKS * 4);
        looks(cx, 4);
        assert_eq!(reloads(), 2, "hidden: core isn't asked");
        // shown again: asked at the next look, not a minute on
        host.update(cx, |h, cx| {
            h.1 = true;
            cx.notify();
        });
        looks(cx, 2);
        assert_eq!(reloads(), 3, "shown again: asked at once");
        quiet(cx, RELOAD_TICKS - 2);
        looks(cx, 4);
        assert_eq!(reloads(), 4, "and each minute after");
    }

    #[gpui::test]
    fn the_board_changing_elsewhere_doesnt_read_telemetry_again(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "night"));
        let slow = std::rc::Rc::new(std::cell::RefCell::new(Slow::default()));
        slow.borrow_mut().here = Some(next_board::fixture().borrow().telemetry(7, "agent").unwrap());
        let board: SharedBoard = slow.clone();
        let v = cx.update(|cx| new(board, cx));
        let reads = slow.borrow().reads.get();
        // posts, reads, typing: the board's count goes up at every look, telemetry's doesn't
        for _ in 0..20 {
            slow.borrow_mut().version += 1;
            cx.executor().advance_clock(WATCH);
            cx.run_until_parked();
        }
        assert_eq!(slow.borrow().reads.get(), reads, "telemetry wasn't read (and copied) again");
        // telemetry's own change is read at the next look
        slow.borrow_mut().telemetry_version += 1;
        cx.executor().advance_clock(WATCH);
        cx.run_until_parked();
        assert!(slow.borrow().reads.get() > reads);
        v.read_with(cx, |v, _| assert!(v.data().is_some()));
    }

    #[gpui::test]
    fn a_reload_core_refuses_says_so_beside_the_numbers_it_keeps(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "night"));
        let slow = std::rc::Rc::new(std::cell::RefCell::new(Slow::default()));
        slow.borrow_mut().here = Some(next_board::fixture().borrow().telemetry(7, "agent").unwrap());
        let board: SharedBoard = slow.clone();
        let v = cx.update(|cx| new(board, cx));
        v.read_with(cx, |v, _| assert!(v.data().is_some() && v.error.is_none()));
        // a reload, and core says no: the week's numbers stay (the board keeps them), with why
        v.update(cx, |v, cx| v.reload(cx));
        {
            let mut b = slow.borrow_mut();
            b.why = Some("telemetry is resting.".into());
            b.telemetry_version += 1;
        }
        cx.executor().advance_clock(WATCH);
        cx.run_until_parked();
        v.read_with(cx, |v, _| {
            assert!(v.data().is_some(), "the numbers stay");
            assert_eq!(v.error.as_deref(), Some("Couldn't reload: telemetry is resting. These are the last numbers read."));
        });
        // Try Again, and core answers: the word goes
        v.update(cx, |v, cx| v.reload(cx));
        v.read_with(cx, |v, _| assert!(v.data().is_some() && v.error.is_none(), "{:?}", v.error));
    }
}
