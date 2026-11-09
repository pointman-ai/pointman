//! The graph drawn (ios/MessageBoard/Workflows/WorkflowGraphView.swift): its nodes with their ports, the run-order
//! wires solid in the text's colour, the data wires dashed in their type's colour (dotted when a `{{ }}` made them).
//! A run lights the path it took, dims what it skipped, and puts each data wire's value on it. The whole graph fits its
//! canvas as it opens; moving to a node goes to full size. Points are the layout's; 16 points a rem at full size.

use gpui::{
    AnyElement, Context, FontWeight, IntoElement, PathBuilder, Rems, Rgba, canvas, div, point, prelude::*, px, rems,
};
use next_theme::tokens::{Fill, TypeStyle, port_hue};
use next_theme::{Palette, icon, palette};
use next_ui::track;

use crate::graph::{At, FOOT, HEADER, Mark, ROW, Seg, Wire, is_trigger};
use crate::words as w;
use crate::{A_CANVAS, A_NODE, Flag, WorkflowsView, node_flag};

/// A data port's colour, by its type: the same on every node, wire and key (Tokens.swift `PortHue`).
pub(crate) fn hue(p: &Palette, ty: &str) -> Rgba {
    port_hue(ty, p)
}

/// `tint` at `a` over the window's background, as a node's `.background` with its tint over it.
fn tinted(p: &Palette, tint: Rgba, a: f32) -> Rgba {
    Rgba { r: p.top.r + (tint.r - p.top.r) * a, g: p.top.g + (tint.g - p.top.g) * a, b: p.top.b + (tint.b - p.top.b) * a, a: 1. }
}

/// A draft's mark's colour (Swift's `WorkflowDiffMark.hue`): added green, changed amber, removed red.
pub(crate) fn mark_hue(p: &Palette, m: Mark) -> Rgba {
    match m {
        Mark::Added => p.done,
        Mark::Changed => p.warm,
        Mark::Removed => p.alert,
    }
}

/// A draft's mark on a node or a line: its sign in a dot of its colour.
pub(crate) fn mark_badge(p: &Palette, m: Mark, size: Rems) -> AnyElement {
    div()
        .flex_none()
        .size(size)
        .rounded_full()
        .bg(mark_hue(p, m))
        .flex()
        .items_center()
        .justify_center()
        .font_weight(FontWeight::BLACK)
        .text_color(p.ink)
        .child(m.sign())
        .into_any_element()
}

fn faded(c: Rgba, by: f32) -> Rgba {
    Rgba { a: c.a * by, ..c }
}

struct Stroke {
    segs: Vec<Seg>,
    color: Rgba,
    width: f32,
    dash: Option<[f32; 2]>,
}

impl WorkflowsView {
    /// The open workflow's graph on a canvas: `height` fixed (Runs), else filling what's left (Steps).
    pub(crate) fn graph_canvas(&self, height: Option<Rems>, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx).clone();
        let o = self.open.as_ref().unwrap();
        let Some((g, layout)) = self.drawn() else { return div().into_any_element() };
        // on Make: a waiting draft's marks and core's problems with the file
        let (draft, problems) = self.make_marks().unwrap_or((None, &[]));
        let diff = draft.map(|d| &d.diff);
        let trace = o.trace().cloned();
        let st = o.state.clone();
        // full size, or the whole graph in the canvas (as big as the last frame had it), never past full size
        let rem = self.rem_px.get();
        let fit = self.canvas_px.get().map(|b| {
            let sw = f32::from(b.size.width) / (layout.size.0 * rem / 16.);
            let sh = f32::from(b.size.height) / (layout.size.1 * rem / 16.);
            sw.min(sh).min(1.)
        });
        let s = if st.zoomed { 1. } else { fit.unwrap_or(1.).max(0.4) };
        let u = move |pt: f32| rems(pt * s / 16.);
        let touches = |x: &Wire| st.selected.as_deref().is_some_and(|n| x.from_node() == n || x.to_node() == n);

        // wires, under the nodes
        let mut strokes = vec![];
        let mut labels = vec![];
        for x in &g.wires {
            if (x.data && !st.show_data) || (!x.data && !st.show_order) {
                continue;
            }
            let Some(route) = layout.route(x) else { continue };
            // a draft's: added green, removed red and dashed; one core's errors name, red
            let mark = diff.and_then(|d| d.wire_mark(x));
            let bad = problems.iter().any(|pr| !pr.warning && At::of(pr.at.as_deref().unwrap_or("")).names_wire(x));
            let base = if bad || mark == Some(Mark::Removed) {
                p.alert
            } else if mark == Some(Mark::Added) {
                p.done
            } else if x.data {
                hue(&p, &o.kinds.wire_type(x, g))
            } else {
                p.text
            };
            let carried = trace.as_ref().map(|t| t.carried(x));
            let color = match carried {
                Some(false) => faded(base, 0.25),
                _ if mark == Some(Mark::Removed) => faded(base, 0.7),
                _ if st.selected.is_some() && !touches(x) => faded(base, 0.6),
                _ => base,
            };
            let width = if x.data { 1.5 } else { 2. } * if carried == Some(true) || touches(x) || mark == Some(Mark::Added) { 1.5 } else { 1. };
            let dash = if mark == Some(Mark::Removed) { Some([3., 4.]) } else { x.data.then_some(if x.derived { [1.5, 4.] } else { [6., 4.] }) };
            if let Some(t) = trace.as_ref()
                && x.data
                && (st.all_values || touches(x))
                && let Some(v) = t.value(x, st.pass).and_then(|c| c.value.clone())
            {
                labels.push((route.mid, w::value(&v, 28), base));
            }
            strokes.push(Stroke { segs: route.segs, color, width, dash });
        }
        let size = layout.size;
        let wires = canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                let k = f32::from(window.rem_size()) * s / 16.;
                let at = |q: (f32, f32)| point(bounds.origin.x + px(q.0 * k), bounds.origin.y + px(q.1 * k));
                for st in &strokes {
                    let mut b = PathBuilder::stroke(px(st.width * s.max(0.6)));
                    if let Some(d) = st.dash {
                        b = b.dash_array(&[px(d[0] * s.max(0.6)), px(d[1] * s.max(0.6))]);
                    }
                    for seg in &st.segs {
                        match seg {
                            Seg::Move(q) => b.move_to(at(*q)),
                            Seg::Line(q) => b.line_to(at(*q)),
                            Seg::Cubic(c1, c2, to) => b.cubic_bezier_to(at(*to), at(*c1), at(*c2)),
                        }
                    }
                    if let Ok(path) = b.build() {
                        window.paint_path(path, st.color);
                    }
                }
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .w(u(size.0))
        .h(u(size.1));

        // nodes
        let mut nodes: Vec<AnyElement> = vec![];
        for (i, n) in g.nodes.iter().enumerate() {
            let Some(pl) = layout.placed.get(&n.id) else { continue };
            let f = pl.frame;
            let outcome = trace.as_ref().and_then(|t| t.outcome(&n.id, st.pass)).map(str::to_string);
            let traced = trace.is_some();
            let selected = st.selected.as_deref() == Some(n.id.as_str());
            let mark = diff.and_then(|d| d.node_mark(&n.id));
            let flag = node_flag(problems, &n.id);
            let edge = match outcome.as_deref() {
                _ if flag == Some(Flag::Problem) => p.alert,
                Some("failed") => p.alert,
                _ if selected => p.accent,
                _ if flag == Some(Flag::Warning) => p.warm,
                _ if mark.is_some() => mark_hue(&p, mark.unwrap()),
                Some("waiting") if traced => p.warm,
                _ => p.edge,
            };
            let removed = mark == Some(Mark::Removed);
            // WorkflowGraphView.swift:351-355: a trigger the accent, if, join and foreach the warm, the rest the secondary
            let tint = if is_trigger(&n.kind) {
                p.accent
            } else if ["if", "join", "foreach"].contains(&n.kind.as_str()) {
                p.warm
            } else {
                p.dim
            };
            let badge = outcome.as_deref().map(|o| match o {
                "ran" => ("✓", p.done),
                "failed" => ("✗", p.alert),
                "waiting" => ("◷", p.warm),
                "skipped" => ("–", p.dim),
                _ => ("·", p.dim),
            });
            let mut left: Vec<(String, Rgba)> =
                pl.left.iter().map(|q| (q.name.clone(), if q.unknown { p.alert } else if q.order { p.text } else { hue(&p, &q.ty) })).collect();
            if pl.hidden > 0 {
                left.push((format!("+{} more", pl.hidden), p.dim));
            }
            let right: Vec<(String, Rgba)> =
                pl.right.iter().map(|q| (q.name.clone(), if q.unknown { p.alert } else if q.order { p.text } else { hue(&p, &q.ty) })).collect();
            let rows = left.len().max(right.len());
            let id = n.id.clone();
            let dim = traced && matches!(outcome.as_deref(), None | Some("skipped"));
            nodes.push(
                div()
                    .id(("graph-node", i))
                    .absolute()
                    .left(u(f.x))
                    .top(u(f.y))
                    .w(u(f.w))
                    .h(u(f.h))
                    .flex()
                    .flex_col()
                    // a card, radius 12, the background with its tint at 0.07 over it (WorkflowGraphView.swift:296-306)
                    .rounded(u(12.))
                    .bg(tinted(&p, tint, Fill::CARD))
                    .border_1()
                    .border_color(edge)
                    .when(selected || outcome.as_deref() == Some("failed") || flag == Some(Flag::Problem) || mark.is_some(), |d| d.border_2())
                    .when(removed, |d| d.border_dashed().opacity(0.6))
                    .when(dim, |d| d.opacity(0.45))
                    .text_size(u(12.))
                    .cursor_pointer()
                    .child(track(&self.rects, A_NODE + i as u64))
                    .child(
                        div()
                            .h(u(HEADER))
                            .flex()
                            .items_center()
                            .gap(u(6.))
                            .px(u(10.))
                            // its symbol in its tint, 18 wide, then its kind in callout semibold and its id in mono
                            // caption, in the secondary (WorkflowGraphView.swift:316-322)
                            .child(div().flex().flex_none().justify_center().w(u(18.)).child(icon(w::node_symbol(&n.kind)).size(TypeStyle::Callout.size() * s).color(tint)))
                            .child(div().flex_none().text_size(u(TypeStyle::Callout.size())).font_weight(FontWeight::SEMIBOLD).truncate().when(removed, |d| d.line_through()).child(w::node_name(&n.kind)))
                            .child(div().flex_1().min_w_0().truncate().font_family(next_theme::tokens::MONO).text_size(u(TypeStyle::Caption.size())).text_color(p.dim).when(removed, |d| d.line_through()).child(n.id.clone()))
                            .when_some(flag, |d, f| {
                                d.child(div().font_weight(FontWeight::BOLD).text_color(if f == Flag::Problem { p.alert } else { p.warm }).child(if f == Flag::Problem { "!" } else { "⚠" }))
                            })
                            .when_some(mark, |d, m| d.child(mark_badge(&p, m, u(16.))))
                            .when_some(badge, |d, (b, c)| d.child(div().font_weight(FontWeight::BOLD).text_color(c).child(b))),
                    )
                    .children((0..rows).map(|r| {
                        let l = left.get(r).cloned();
                        let rt = right.get(r).cloned();
                        div()
                            .h(u(ROW))
                            .flex()
                            .items_center()
                            .justify_between()
                            .px(u(10.))
                            .text_size(u(TypeStyle::Caption.size()))
                            .child(div().truncate().when_some(l, |d, (t, c)| d.text_color(c).child(t)))
                            .child(div().truncate().when_some(rt, |d, (t, c)| d.text_color(c).child(t)))
                    }))
                    .child(div().h(u(FOOT)))
                    .on_click(cx.listener(move |v, _, _, cx| v.pick_node(&id, cx)))
                    .into_any_element(),
            );
        }

        // a run's values, on their wires' middles
        let labels: Vec<AnyElement> = labels
            .into_iter()
            .map(|(mid, text, c)| {
                div()
                    .absolute()
                    .left(u(mid.0 - 70.))
                    .top(u(mid.1 - 9.))
                    .w(u(140.))
                    .flex()
                    .justify_center()
                    .child(div().px(u(4.)).rounded(u(4.)).bg(p.top).border_1().border_color(c).text_size(u(10.)).truncate().child(text))
                    .into_any_element()
            })
            .collect();

        let inner = div().relative().flex_none().w(u(size.0)).h(u(size.1)).child(wires).children(nodes).children(labels);
        div()
            .relative()
            .w_full()
            .map(|d| match height {
                Some(h) => d.h(h).flex_none(),
                None => d.flex_1().min_h_0(),
            })
            .border_t_1()
            .border_b_1()
            .border_color(p.edge)
            .child(track(&self.rects, A_CANVAS))
            .child(div().id("workflow-graph").size_full().overflow_scroll().track_scroll(&self.scroll).child(inner))
            .into_any_element()
    }
}
