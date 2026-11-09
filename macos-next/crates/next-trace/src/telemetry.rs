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

pub const PERIODS: [(i32, &str); 3] = [(1, "Today"), (7, "7 days"), (30, "30 days")];
pub const BREAKDOWNS: [&str; 5] = ["agent", "model", "client", "machine", "total"];

pub struct TelemetryView {
    board: SharedBoard,
    days: i32,
    by: &'static str,
    data: Option<pb::Telemetry>,
    error: Option<String>,
    /// the Add Panel list is open
    adding: bool,
    rects: Rects,
    focus: FocusHandle,
    scroll: ScrollHandle,
    _ticker: gpui::Task<()>,
}

pub fn new(board: SharedBoard, cx: &mut App) -> Entity<TelemetryView> {
    cx.new(|cx| {
        // core's numbers move slowly: once a minute
        let ticker = cx.spawn(async move |this: gpui::WeakEntity<TelemetryView>, cx: &mut gpui::AsyncApp| {
            loop {
                cx.background_executor().timer(Duration::from_secs(60)).await;
                if this.update(cx, |v, cx| v.reload(cx)).is_err() {
                    return;
                }
            }
        });
        let mut v = TelemetryView {
            board,
            days: 7,
            by: "agent",
            data: None,
            error: None,
            adding: false,
            rects: Rects::default(),
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            _ticker: ticker,
        };
        v.reload(cx);
        v
    })
}

impl TelemetryView {
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        let got = self.board.borrow().telemetry(self.days, self.by);
        match got {
            Some(t) => {
                self.data = Some(t);
                self.error = None;
            }
            None => self.error = Some("Couldn't load telemetry.".into()),
        }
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
            self.reload(cx);
        }
    }

    pub fn set_breakdown(&mut self, by: &str, cx: &mut Context<Self>) {
        let Some(b) = BREAKDOWNS.iter().find(|b| **b == by) else { return };
        if self.by != *b {
            self.by = b;
            self.reload(cx);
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
        self.reload(cx);
    }

    /// Takes a panel off the board.
    pub fn remove(&mut self, panel: &str, cx: &mut Context<Self>) {
        let layout: Vec<pb::PanelPlace> = self.current().into_iter().filter(|p| p.panel != panel).collect();
        self.board.borrow_mut().set_telemetry_layout(layout);
        self.reload(cx);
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
}
