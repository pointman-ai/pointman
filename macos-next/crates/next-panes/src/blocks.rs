//! A blocks pane's lines as elements (content.rs says what each is). Tables and charts are next-trace's, as the
//! telemetry board draws them; a stat and a meter next-posts' (a post's look); lists, timelines, images, code and
//! diffs next-posts' drawers. A ring, a stack, tabs, an empty block and the inputs are drawn here, as the Swift app's
//! PaneBlocksView does. Inputs are drawn disabled: the board has no way to send a pane's input yet.

use std::rc::Rc;

use gpui::{AnyElement, Bounds, FontWeight, IntoElement, PathBuilder, Pixels, Rgba, SharedString, canvas, div, point, prelude::*, px, rems};
use next_board::pb;
use next_posts::PostCtx;
use next_posts::blocks::{self as post_blocks, Bx};
use next_posts::text::with_alpha;
use next_theme::Palette;
use next_ui::{Rects, track};

use crate::content::{Kind, Line, Tab};

/// next-posts' drawers track a file tile at this + 15..19 in the pane's own `PostCtx` rects (not this view's
/// accessibility tree); inside next-panes' node range all the same.
const POST_BASE: u64 = 139_900;
/// a tile's top-level blocks have accessibility nodes, up to this many
pub const NODES: usize = 30;

/// What a pane's lines are drawn with. `key` is the pane's: it keeps one pane's element ids (and its tabs and
/// "Show all") apart from another's. Each top-level line's bounds go in `rects` at `node` + its place.
pub struct Draw<'a> {
    pub p: &'a Palette,
    pub ctx: &'a Rc<PostCtx>,
    pub key: &'a str,
    pub rects: &'a Rects,
    pub node: u64,
}

impl Draw<'_> {
    fn bx(&self) -> Bx<'_> {
        Bx { ctx: self.ctx, p: self.p, post: self.key, base: POST_BASE, index: 0 }
    }
}

/// The pane's lines, one under another.
pub fn lines(lines: &[Line], d: &Draw) -> AnyElement {
    let mut col = div().flex().flex_col().gap(rems(0.6));
    for (i, l) in lines.iter().enumerate() {
        col = col.child(div().relative().when(i < NODES, |e| e.child(track(d.rects, d.node + i as u64))).child(line(l, d, i + 1)));
    }
    col.into_any_element()
}

/// One line; `ix` numbers it in the pane (a child of block n is n*100 + its place), for element ids.
fn line(l: &Line, d: &Draw, ix: usize) -> AnyElement {
    let p = d.p;
    let key = SharedString::from(format!("{}-b{ix}", d.key));
    match l {
        Line::Heading(level, t, sub) => div()
            .flex()
            .flex_col()
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(rems(match level {
                        1 => 1.4,
                        2 => 1.15,
                        _ => 1.0,
                    }))
                    .child(t.clone()),
            )
            .children(sub.clone().map(|s| div().text_xs().text_color(p.dim).child(s)))
            .into_any_element(),
        Line::Text(t) => div().text_sm().child(t.clone()).into_any_element(),
        Line::Chart(kind, c) => chart(*kind, c, p, key),
        Line::List(_, l) => post_blocks::list_view(l, &d.bx(), &key),
        Line::Code(_, c) => post_blocks::code_view(c, p, &key),
        Line::Files(f) => post_blocks::files_view(f, &d.bx(), ix),
        Line::Stack { horizontal, gap, children } => {
            let mut el = div().flex().gap(rems(gap.map(|g| g as f32 / 16.0).unwrap_or(0.6)));
            el = if *horizontal { el.flex_row().flex_wrap().items_start() } else { el.flex_col() };
            for (i, c) in children.iter().enumerate() {
                el = el.child(line(c, d, ix * 100 + i + 1));
            }
            el.into_any_element()
        }
        Line::Tabs { tabs, selected } => tabs_view(tabs, selected.as_deref(), d, &key, ix),
        Line::Input(kind, i) => input(*kind, i, p, &key),
        Line::Empty { title, note } => div()
            .flex()
            .flex_col()
            .items_center()
            .gap(rems(0.25))
            .py(rems(1.0))
            .child(div().text_color(p.dim).text_size(rems(1.25)).child("○"))
            .when(!title.is_empty(), |e| e.child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(title.clone())))
            .children(note.clone().map(|n| div().text_xs().text_color(p.dim).text_center().child(n)))
            .into_any_element(),
        Line::Other(kind) => div().text_xs().text_color(p.dim).child(format!("({kind} block: not drawn here yet)")).into_any_element(),
    }
}

fn card(p: &Palette) -> gpui::Div {
    div().flex().flex_col().gap(rems(0.5)).p(rems(0.75)).rounded(rems(0.6)).bg(p.surface).border_1().border_color(p.edge)
}

/// a tone's colour; none: the accent, as the Swift app's `Tone.working`
fn tone(p: &Palette, t: i32) -> Rgba {
    if t == 0 { p.accent } else { post_blocks::tone_color(p, t) }
}

// ---- charts

fn chart(kind: Kind, c: &pb::Chart, p: &Palette, key: SharedString) -> AnyElement {
    match kind {
        Kind::Stat | Kind::Meter => card(p).id(key).max_w(rems(16.0)).child(post_blocks::stat_view(c, p)).into_any_element(),
        Kind::Ring => ring(c, p, key),
        _ => card(p)
            .id(key)
            .when(!c.title.is_empty(), |d| d.child(div().text_size(rems(0.8125)).font_weight(FontWeight::SEMIBOLD).child(c.title.clone())))
            .child(div().w_full().h(rems(next_trace::chart::height(c))).child(next_trace::chart::draw(p, c)))
            .into_any_element(),
    }
}

/// A stat's number (its y field's, else `value`'s, else the first column's) and its `options.max`.
pub fn stat_value(c: &pb::Chart) -> (Option<f64>, f64) {
    let t = post_blocks::table(c);
    let field = c.encoding.as_option().and_then(|e| e.y.as_option()).map(|y| y.field.clone()).unwrap_or_else(|| "value".into());
    let vi = t.columns.iter().position(|n| *n == field).unwrap_or(0);
    let v = t.rows.first().and_then(|r| r.get(vi)).and_then(|c| c.num());
    (v, c.options.as_option().and_then(|o| o.max).unwrap_or(0.0))
}

/// A ring (the Swift app's TodayRing): how full against `options.max`, the number in the middle, the title and
/// "of max" beside it.
fn ring(c: &pb::Chart, p: &Palette, key: SharedString) -> AnyElement {
    let (v, max) = stat_value(c);
    let fill = v.map(|v| (v / max.max(f64::EPSILON)).clamp(0.0, 1.0) as f32).unwrap_or(0.0);
    let f = c.encoding.as_option().and_then(|e| e.y.as_option()).and_then(|y| y.format.as_option());
    let shown = v.map(|v| next_posts::fmt::number(v, f)).unwrap_or_else(|| "–".into());
    let color = tone(p, c.tone.to_i32());
    let track_color = with_alpha(p.text, 0.1);
    let face = canvas(|b, _, _| b, move |b: Bounds<Pixels>, _: Bounds<Pixels>, window, _| {
        let (w, h) = (f32::from(b.size.width), f32::from(b.size.height));
        let stroke = 4.0_f32;
        let r = w.min(h) / 2.0 - stroke / 2.0;
        let (cx, cy) = (f32::from(b.origin.x) + w / 2.0, f32::from(b.origin.y) + h / 2.0);
        let arc = |to: f32, color: Rgba, window: &mut gpui::Window| {
            let steps = ((64.0 * to).ceil() as usize).max(1);
            let at = |k: usize| {
                let a = -std::f32::consts::FRAC_PI_2 + std::f32::consts::TAU * to * k as f32 / steps as f32;
                point(px(cx + r * a.cos()), px(cy + r * a.sin()))
            };
            let mut pb = PathBuilder::stroke(px(stroke));
            pb.move_to(at(0));
            for k in 1..=steps {
                pb.line_to(at(k));
            }
            if let Ok(path) = pb.build() {
                window.paint_path(path, color);
            }
        };
        arc(1.0, track_color, window);
        if fill > 0.0 {
            arc(fill, color, window);
        }
    })
    .absolute()
    .size_full();
    div()
        .id(key)
        .flex()
        .items_center()
        .gap(rems(0.6))
        .child(
            div()
                .relative()
                .flex_none()
                .size(rems(3.5))
                .flex()
                .items_center()
                .justify_center()
                .child(face)
                .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).text_color(color).child(shown)),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .child(div().text_sm().child(c.title.clone()))
                .when(max > 0.0, |d| d.child(div().text_xs().text_color(p.dim).child(format!("of {}", next_posts::fmt::number(max, f))))),
        )
        .into_any_element()
}

// ---- layout

/// Tabs: the one in front is the last tapped (kept in the pane's `PostCtx`), else `selected`, else the first.
fn tabs_view(tabs: &[Tab], selected: Option<&str>, d: &Draw, key: &SharedString, ix: usize) -> AnyElement {
    let p = d.p;
    let id = format!("{key}-tab");
    let shown = d
        .ctx
        .state
        .borrow()
        .tabs
        .get(&id)
        .cloned()
        .or_else(|| selected.map(str::to_string))
        .or_else(|| tabs.first().map(|t| t.id.clone()))
        .unwrap_or_default();
    let mut head = div().flex().gap(rems(0.3));
    for tab in tabs {
        let on = tab.id == shown;
        let (ctx, id, tid) = (d.ctx.clone(), id.clone(), tab.id.clone());
        head = head.child(
            div()
                .id(SharedString::from(format!("{key}-t-{}", tab.id)))
                .px(rems(0.7))
                .py(rems(0.25))
                .rounded_full()
                .text_size(rems(0.8125))
                .cursor_pointer()
                .when(on, |e| e.bg(with_alpha(p.accent, 0.16)).text_color(p.accent).font_weight(FontWeight::SEMIBOLD))
                .when(!on, |e| e.text_color(p.dim))
                .child(tab.title.clone())
                .on_click(move |_, _, cx| {
                    ctx.state.borrow_mut().tabs.insert(id.clone(), tid.clone());
                    (ctx.refresh)(0, cx);
                }),
        );
    }
    let mut body = div().flex().flex_col().gap(rems(0.5));
    if let Some(tab) = tabs.iter().find(|t| t.id == shown) {
        for (i, c) in tab.lines.iter().enumerate() {
            body = body.child(line(c, d, ix * 100 + i + 1));
        }
    }
    div().flex().flex_col().gap(rems(0.5)).child(head).child(body).into_any_element()
}

// ---- inputs, drawn disabled

fn disabled_button(p: &Palette, label: String, color: Rgba) -> gpui::Div {
    div()
        .px(rems(0.7))
        .py(rems(0.35))
        .rounded(rems(0.5))
        .border_1()
        .border_color(with_alpha(color, 0.6))
        .text_color(color)
        .text_size(rems(0.8125))
        .opacity(0.55)
        .bg(p.surface)
        .child(label)
}

fn field_box(p: &Palette, text: String, placeholder: bool) -> gpui::Div {
    div()
        .px(rems(0.5))
        .py(rems(0.3))
        .rounded(rems(0.4))
        .border_1()
        .border_color(p.edge)
        .text_size(rems(0.8125))
        .when(placeholder, |d| d.text_color(p.dim))
        .opacity(0.7)
        .child(text)
}

fn input(kind: Kind, i: &pb::Input, p: &Palette, key: &SharedString) -> AnyElement {
    use pb::__buffa::oneof::input::Kind as K;
    use pb::input::form::field::Kind as F;
    let body = match &i.kind {
        Some(K::Actions(a)) => div()
            .flex()
            .flex_wrap()
            .gap(rems(0.5))
            .children(a.buttons.iter().map(|b| disabled_button(p, b.title.clone(), tone(p, b.tone.to_i32()))))
            .into_any_element(),
        Some(K::Checklist(c)) => div()
            .flex()
            .flex_col()
            .gap(rems(0.25))
            .children(c.items.iter().map(|it| {
                div()
                    .flex()
                    .gap(rems(0.5))
                    .text_sm()
                    .child(div().flex_none().text_color(if it.done { p.done } else { p.dim }).child(if it.done { "☑" } else { "☐" }))
                    .child(div().flex_1().min_w_0().when(it.done, |d| d.text_color(p.dim).line_through()).child(it.text.clone()))
            }))
            .when(c.add, |d| d.child(field_box(p, c.placeholder.clone().unwrap_or_else(|| "Add…".into()), true)))
            .into_any_element(),
        Some(K::Form(f)) => div()
            .flex()
            .flex_col()
            .gap(rems(0.5))
            .children(f.fields.iter().map(|x| {
                let label = if x.label.is_empty() { x.id.clone() } else { x.label.clone() };
                let value = x.value.clone().filter(|v| !v.is_empty());
                match x.kind.as_known() {
                    Some(F::KIND_TOGGLE) => {
                        let on = value.as_deref() == Some("true");
                        div()
                            .flex()
                            .items_center()
                            .gap(rems(0.5))
                            .text_sm()
                            .child(div().flex_1().child(label.clone()))
                            .child(field_box(p, if on { "On" } else { "Off" }.into(), !on))
                    }
                    Some(F::KIND_SELECT) => div().flex().flex_col().gap(rems(0.15)).child(div().text_xs().text_color(p.dim).child(label.clone())).child(
                        field_box(p, format!("{} ▾", value.clone().unwrap_or_else(|| "Choose…".into())), value.is_none()),
                    ),
                    Some(F::KIND_SECRET_REF) => div().flex().flex_col().gap(rems(0.15)).child(div().text_xs().text_color(p.dim).child(label.clone())).child(
                        field_box(p, format!("🔑 {}", value.clone().unwrap_or_else(|| "a vault item".into())), value.is_none()),
                    ),
                    _ => div()
                        .flex()
                        .flex_col()
                        .gap(rems(0.15))
                        .child(div().text_xs().text_color(p.dim).child(label.clone()))
                        .child(field_box(p, value.clone().unwrap_or_else(|| label.clone()), value.is_none())),
                }
            }))
            .child(div().flex().child(disabled_button(p, if f.submit.is_empty() { "Submit".into() } else { f.submit.clone() }, p.accent)))
            .into_any_element(),
        Some(K::Credential(c)) => div()
            .flex()
            .flex_col()
            .gap(rems(0.3))
            .child(div().flex().child(disabled_button(p, if c.title.is_empty() { "Add a credential".into() } else { c.title.clone() }, p.accent)))
            .when(!c.label.is_empty(), |d| d.child(div().text_xs().text_color(p.dim).child(c.label.clone())))
            .into_any_element(),
        None => div().into_any_element(),
    };
    div()
        .id(key.clone())
        .flex()
        .flex_col()
        .gap(rems(0.3))
        .child(body)
        .child(div().text_xs().text_color(p.dim).child(format!("{} here can't be used yet", match kind {
            Kind::Actions => "Buttons",
            Kind::Checklist => "A checklist",
            Kind::Form => "A form",
            _ => "A credential",
        })))
        .into_any_element()
}
