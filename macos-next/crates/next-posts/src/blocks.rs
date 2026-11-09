//! Every block a post can hold, as the Mac app draws it: code, charts, lists, files, asks, spawns, layouts.
//! (Words are text.rs.) Each returns an element; a click raises a `PostEvent` through the post's `PostCtx`.

use std::rc::Rc;

use gpui::{
    AnyElement, FontWeight, IntoElement, ObjectFit, Rgba, SharedString, StyledImage, div, img, prelude::*, px, relative, rems,
};
use next_board::pb::{self, Ask, Chart, Code, Files, List, Spawn};
use next_theme::tokens::{Radius, Space, TypeStyle, Typed, alpha, pt};
use next_theme::{Palette, icon};
use next_ui::track;

use crate::ctx::{PostCtx, PostEvent};
use crate::fmt;
use crate::md;
use crate::text::{Base, MONO, rich, with_alpha};

type Family = pb::__buffa::oneof::block::Family;

/// a node-id offset from the post's base (see lib.rs for the map)
pub const OFF_SIDE: u64 = 1;
pub const OFF_REACT: u64 = 2; // 2..=7
pub const OFF_OPTION: u64 = 8; // 8..=12
pub const OFF_APPROVE: u64 = 13;
pub const OFF_DECLINE: u64 = 14;
pub const OFF_FILE: u64 = 15; // 15..=19

/// What a block is drawn with. `post` is the id of what holds the blocks: a post's, or a pane's key (next-panes
/// draws its lists and files with these).
pub struct Bx<'a> {
    pub ctx: &'a Rc<PostCtx>,
    pub p: &'a Palette,
    pub post: &'a str,
    pub base: u64,
    pub index: usize,
}

pub fn tone_color(p: &Palette, tone: i32) -> Rgba {
    match tone {
        2 => p.done,
        3 => p.warm,
        4 => p.alert,
        5 => p.accent,
        _ => p.text,
    }
}

/// the colours a chart's series take, in order
pub fn series_color(p: &Palette, i: usize) -> Rgba {
    [p.accent, p.done, p.warm, p.highlight, p.alert, p.dim][i % 6]
}

fn card(p: &Palette) -> gpui::Div {
    div().flex().flex_col().gap(rems(0.4)).p(rems(0.75)).rounded(rems(0.6)).bg(p.surface).border_1().border_color(p.edge)
}

fn small(p: &Palette, text: impl Into<SharedString>) -> gpui::Div {
    div().text_size(rems(0.75)).text_color(p.dim).child(text.into())
}

fn pill(text: impl Into<SharedString>, color: Rgba) -> AnyElement {
    div()
        .px(rems(0.45))
        .py(rems(0.05))
        .rounded_full()
        .bg(with_alpha(color, 0.16))
        .text_color(color)
        .text_size(rems(0.7))
        .font_weight(FontWeight::SEMIBOLD)
        .child(text.into())
        .into_any_element()
}

// ---- the block switch

/// One block of a post.
pub fn block_view(b: &pb::Block, bx: &Bx, block_ix: usize) -> AnyElement {
    let (p, ctx) = (bx.p, bx.ctx);
    let key = SharedString::from(format!("{}-b{}", bx.post, block_ix));
    match &b.family {
        Some(Family::Text(t)) => {
            let refs = refs_in(&b.id, bx);
            let heading = t.heading.as_option().map(|h| h.level.clamp(1, 3) as u8);
            let el = crate::text::markdown(&t.markdown, &refs, p, ctx, bx.post, block_ix, heading);
            match t.heading.as_option().and_then(|h| h.subtitle.clone()) {
                Some(sub) => div().flex().flex_col().child(el).child(small(p, sub)).into_any_element(),
                None => el,
            }
        }
        Some(Family::Chart(c)) => chart_view(c, bx, &key),
        Some(Family::List(l)) => list_view(l, bx, &key),
        Some(Family::Files(f)) => files_view(f, bx, block_ix),
        Some(Family::Code(c)) => code_view(c, p, &key),
        Some(Family::Layout(l)) => layout_view(l, bx, &key, block_ix),
        Some(Family::Ask(a)) => ask_view(a, bx, &key),
        Some(Family::Spawn(s)) => spawn_view(s, bx, &key),
        Some(Family::ExtensionAnswer(a)) => extension_view(a, p),
        Some(Family::Custom(_)) => small(p, "[an extension's block]").into_any_element(),
        _ => div().into_any_element(),
    }
}

/// core's references for one text block, as links
fn refs_in(block: &str, bx: &Bx) -> Vec<md::Ref> {
    block_refs(bx.ctx, bx.post, block)
}

/// core's references for one text block of a post, as links (h/l ring them too)
pub(crate) fn block_refs(ctx: &PostCtx, post: &str, block: &str) -> Vec<md::Ref> {
    let Some(a) = ctx.board.borrow().activity(&ctx.thread).into_iter().find(|a| a.post.as_option().is_some_and(|p| p.id == post)) else {
        return vec![];
    };
    a.refs
        .iter()
        .filter(|r| r.block.as_option().is_some_and(|b| b.id == block))
        .filter_map(|r| {
            Some(md::Ref {
                start: r.start.max(0) as usize,
                end: r.end.max(0) as usize,
                written: r.written.clone(),
                target: object_target(r.object.as_option()?, ctx)?,
            })
        })
        .collect()
}

/// `<kind>:<id>` for what a reference names (a member by handle)
pub fn object_target(o: &pb::ObjectRef, ctx: &PostCtx) -> Option<String> {
    use pb::__buffa::oneof::object_ref::Kind as K;
    Some(match o.kind.as_ref()? {
        K::Member(m) => format!("member:{}", ctx.member_handle(&m.id, &m.name)),
        K::Task(t) => format!("task:{}", t.id),
        K::Thread(t) => format!("thread:{}", t.id),
        K::Post(p) => format!("post:{}", p.id),
        K::Channel(c) => format!("channel:{}", c.id),
        K::File(f) => format!("file:{}", f.id),
        K::Project(p) => format!("project:{}", p.id),
        K::Epic(e) => format!("epic:{}", e.id),
        K::Machine(m) => format!("machine:{}", m.id),
        K::Run(r) => format!("run:{}", r.id),
        K::Workflow(w) => format!("workflow:{}", w.id),
        _ => return None,
    })
}

// ---- code

/// Lines of code in a card: an optional header (a path), numbers from `first_line`.
pub fn code_card(text: &str, language: Option<&str>, header: Option<&str>, first_line: Option<i32>, p: &Palette, id: SharedString) -> AnyElement {
    let lines: Vec<&str> = text.split('\n').collect();
    let first = first_line.unwrap_or(1).max(0) as usize;
    let width = (first + lines.len()).to_string().len();
    let mut col = div().flex().flex_col().text_size(rems(0.8125)).font_family(MONO).line_height(relative(1.45));
    for (i, l) in lines.iter().enumerate() {
        col = col.child(
            div()
                .flex()
                .gap(rems(0.75))
                .when(first_line.is_some(), |d| {
                    d.child(div().flex_none().w(rems(0.6 * width as f32)).text_color(p.dim).text_right().child((first + i).to_string()))
                })
                .child(div().flex_1().min_w_0().child(if l.is_empty() { " ".to_string() } else { l.to_string() })),
        );
    }
    let head = match (header, language) {
        (Some(h), Some(l)) => Some(format!("{h} · {l}")),
        (Some(h), None) => Some(h.to_string()),
        (None, Some(l)) => Some(l.to_string()),
        _ => None,
    };
    div()
        .id(id)
        .flex()
        .flex_col()
        .gap(rems(0.3))
        .px(rems(0.75))
        .py(rems(0.55))
        .rounded(rems(0.5))
        .bg(p.surface)
        .border_1()
        .border_color(p.edge)
        .when_some(head, |d, h| d.child(small(p, h)))
        .child(col)
        .into_any_element()
}

/// A code block: a file's lines, or a diff's files with their patches.
pub fn code_view(c: &Code, p: &Palette, key: &SharedString) -> AnyElement {
    use pb::__buffa::oneof::code::Kind;
    match &c.kind {
        Some(Kind::Source(s)) => code_card(&s.text, s.language.as_deref(), s.path.as_deref(), s.first_line, p, key.clone()),
        Some(Kind::Diff(d)) => {
            let mut col = div().flex().flex_col().gap(rems(0.5));
            for (fi, f) in d.files.iter().enumerate() {
                let mut lines = div().flex().flex_col().text_size(rems(0.8125)).font_family(MONO).line_height(relative(1.45));
                for l in f.patch.split('\n') {
                    let (bg, fg) = match l.chars().next() {
                        Some('+') => (Some(with_alpha(p.done, 0.16)), p.text),
                        Some('-') => (Some(with_alpha(p.alert, 0.16)), p.text),
                        Some('@') => (None, p.accent),
                        _ => (None, p.text),
                    };
                    lines = lines.child(
                        div()
                            .px(rems(0.3))
                            .text_color(fg)
                            .when_some(bg, |d, b| d.bg(b))
                            .child(if l.is_empty() { " ".to_string() } else { l.to_string() }),
                    );
                }
                let adds = f.additions.map(|a| format!("+{a}")).unwrap_or_default();
                let dels = f.deletions.map(|a| format!("−{a}")).unwrap_or_default();
                col = col.child(
                    div()
                        .id(SharedString::from(format!("{key}-f{fi}")))
                        .flex()
                        .flex_col()
                        .gap(rems(0.3))
                        .px(rems(0.5))
                        .py(rems(0.5))
                        .rounded(rems(0.5))
                        .bg(p.surface)
                        .border_1()
                        .border_color(p.edge)
                        .child(
                            div()
                                .flex()
                                .gap(rems(0.5))
                                .text_size(rems(0.75))
                                .child(div().font_weight(FontWeight::SEMIBOLD).child(f.path.clone()))
                                .child(div().text_color(p.dim).child(f.status.clone()))
                                .child(div().text_color(p.done).child(adds))
                                .child(div().text_color(p.alert).child(dels)),
                        )
                        .child(lines),
                );
            }
            col.into_any_element()
        }
        None => div().into_any_element(),
    }
}

// ---- charts

#[derive(Clone, Debug, PartialEq)]
pub enum Cell {
    Num(f64),
    Text(String),
    Empty,
}

impl Cell {
    pub fn num(&self) -> Option<f64> {
        match self {
            Cell::Num(n) => Some(*n),
            Cell::Text(t) => t.trim().parse().ok(),
            Cell::Empty => None,
        }
    }
}

/// A chart's rows, as plain cells
pub struct Table {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<Cell>>,
}

pub fn table(c: &Chart) -> Table {
    let Some(d) = c.data.as_option() else { return Table { columns: vec![], rows: vec![] } };
    let rows = serde_json::to_value(&d.rows).ok().and_then(|v| v.as_array().cloned()).unwrap_or_default();
    let rows = rows
        .iter()
        .map(|r| {
            r.as_array()
                .map(|cells| {
                    cells
                        .iter()
                        .map(|v| match v {
                            serde_json::Value::Number(n) => Cell::Num(n.as_f64().unwrap_or(0.0)),
                            serde_json::Value::String(s) => Cell::Text(s.clone()),
                            serde_json::Value::Bool(b) => Cell::Text(b.to_string()),
                            serde_json::Value::Null => Cell::Empty,
                            other => Cell::Text(other.to_string()),
                        })
                        .collect()
                })
                .unwrap_or_default()
        })
        .collect();
    Table { columns: d.columns.clone(), rows }
}

fn channel_of<'a>(c: &'a Chart, field: &str) -> Option<&'a pb::chart::Channel> {
    let e = c.encoding.as_option()?;
    [&e.x, &e.y, &e.series, &e.size, &e.label, &e.x2].into_iter().filter_map(|c| c.as_option()).find(|ch| ch.field == field)
}

fn column_ix(t: &Table, field: &str) -> Option<usize> {
    t.columns.iter().position(|c| c == field)
}

fn cell_text(c: &Cell, fmt_: Option<&pb::chart::NumberFormat>) -> String {
    match c {
        Cell::Num(n) => fmt::number(*n, fmt_),
        Cell::Text(t) => t.clone(),
        Cell::Empty => String::new(),
    }
}

fn chart_view(c: &Chart, bx: &Bx, key: &SharedString) -> AnyElement {
    let p = bx.p;
    let t = table(c);
    let body = match c.r#type.to_i32() {
        7 => stat_body(c, &t, p),
        4 => bar_body(c, &t, p),
        _ => table_body(c, &t, bx, key),
    };
    let stat = c.r#type.to_i32() == 7;
    div()
        .id(key.clone())
        .flex()
        .flex_col()
        .gap(rems(0.5))
        .p(rems(0.75))
        .rounded(rems(0.6))
        .bg(p.surface)
        .border_1()
        .border_color(p.edge)
        .max_w(rems(if stat { 16.0 } else { 40.0 }))
        .when(!c.title.is_empty() && !stat, |d| d.child(div().text_size(rems(0.8125)).font_weight(FontWeight::SEMIBOLD).child(c.title.clone())))
        .child(body)
        .into_any_element()
}

/// A stat on its own: its title, its number in its tone, what sits beneath, and against `options.max` a bar (a meter).
pub fn stat_view(c: &Chart, p: &Palette) -> AnyElement {
    stat_body(c, &table(c), p)
}

fn stat_body(c: &Chart, t: &Table, p: &Palette) -> AnyElement {
    let field = c.encoding.as_option().and_then(|e| e.y.as_option()).map(|y| y.field.clone()).unwrap_or_else(|| "value".into());
    let vi = column_ix(t, &field).unwrap_or(0);
    let row = t.rows.first();
    let f = channel_of(c, &field).and_then(|ch| ch.format.as_option());
    let value = row.and_then(|r| r.get(vi)).map(|v| cell_text(v, f)).unwrap_or_else(|| "–".into());
    let color = tone_color(p, c.tone.to_i32());
    let mut col = div().flex().flex_col().gap(rems(0.15));
    col = col.child(small(p, c.title.clone()));
    col = col.child(div().text_size(rems(1.9)).font_weight(FontWeight::BOLD).text_color(color).child(value));
    // what sits beneath the number: the tooltip's fields, else the other columns
    let beneath: Vec<(String, Option<String>)> = match c.tooltip.as_option().filter(|t| !t.fields.is_empty()) {
        Some(tt) => tt.fields.iter().map(|f| (f.field.clone(), f.label.clone())).collect(),
        None => t.columns.iter().filter(|n| **n != field).map(|n| (n.clone(), None)).collect(),
    };
    for (name, label) in beneath {
        if let Some(cell) = column_ix(t, &name).and_then(|i| row.and_then(|r| r.get(i))) {
            let text = cell_text(cell, channel_of(c, &name).and_then(|ch| ch.format.as_option()));
            if !text.is_empty() {
                col = col.child(small(p, label.map(|l| format!("{l}: {text}")).unwrap_or(text)));
            }
        }
    }
    if let (Some(max), Some(v)) = (c.options.as_option().and_then(|o| o.max).filter(|m| *m > 0.0), row.and_then(|r| r.get(vi)).and_then(Cell::num)) {
        col = col.child(
            div().mt(rems(0.3)).h(rems(0.35)).w_full().rounded_full().bg(with_alpha(p.text, 0.1)).child(
                div().h_full().w(relative((v / max).clamp(0.0, 1.0) as f32)).rounded_full().bg(color),
            ),
        );
    }
    col.into_any_element()
}

fn table_body(c: &Chart, t: &Table, bx: &Bx, key: &SharedString) -> AnyElement {
    let p = bx.p;
    const SHOWN: usize = 12;
    let id = format!("{key}-rows");
    let all = bx.ctx.state.borrow().expanded.contains(&id);
    let shown = if all { t.rows.len() } else { t.rows.len().min(SHOWN) };
    let numeric: Vec<bool> = (0..t.columns.len())
        .map(|i| t.rows.iter().all(|r| matches!(r.get(i), Some(Cell::Num(_)) | Some(Cell::Empty) | None)) && !t.rows.is_empty())
        .collect();
    // one element for the header and the rows shown (grid.rs): laid out as a whole, not a measured div per cell (VEL-61)
    let header: Vec<SharedString> =
        t.columns.iter().map(|name| channel_of(c, name).and_then(|ch| ch.label.clone()).unwrap_or_else(|| name.clone()).into()).collect();
    let rows: Vec<Vec<SharedString>> = t
        .rows
        .iter()
        .take(shown)
        .map(|r| {
            (0..t.columns.len())
                .map(|i| {
                    let f = channel_of(c, &t.columns[i]).and_then(|ch| ch.format.as_option());
                    r.get(i).map(|v| cell_text(v, f)).unwrap_or_default().into()
                })
                .collect()
        })
        .collect();
    let mut col = div().flex().flex_col().text_size(rems(0.8125));
    col = col.child(crate::grid::grid(header, rows, numeric, p.dim.into(), p.edge.into()));
    if t.rows.len() > SHOWN {
        let (ctx, index) = (bx.ctx.clone(), bx.index);
        let label = if all { "Show fewer".to_string() } else { format!("Show all {}", t.rows.len()) };
        col = col.child(more_button(p, SharedString::from(id.clone()), label, move |_, cx| {
            {
                let mut s = ctx.state.borrow_mut();
                if !s.expanded.remove(&id) {
                    s.expanded.insert(id.clone());
                }
            }
            (ctx.refresh)(index, cx);
        }));
    }
    col.into_any_element()
}

fn more_button(p: &Palette, id: SharedString, label: String, f: impl Fn(&gpui::ClickEvent, &mut gpui::App) + 'static) -> AnyElement {
    div()
        .id(id)
        .pt(rems(0.3))
        .text_size(rems(0.75))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(p.accent)
        .cursor_pointer()
        .child(label)
        .on_click(move |e, _, cx| f(e, cx))
        .into_any_element()
}

/// The data a bar chart draws: its x categories in order, its series in order, and the value of each.
pub struct Bars {
    pub categories: Vec<String>,
    pub series: Vec<String>,
    /// [category][series]
    pub values: Vec<Vec<Option<f64>>>,
    pub max: f64,
    pub min: f64,
}

pub fn bars(c: &Chart, t: &Table) -> Bars {
    let enc = c.encoding.as_option();
    let field = |ch: Option<&pb::chart::Channel>| ch.map(|c| c.field.clone());
    let xf = enc.and_then(|e| field(e.x.as_option()));
    let yf = enc.and_then(|e| field(e.y.as_option()));
    let sf = enc.and_then(|e| field(e.series.as_option()));
    let xi = xf.as_deref().and_then(|f| column_ix(t, f)).unwrap_or(0);
    let yi = yf
        .as_deref()
        .and_then(|f| column_ix(t, f))
        .or_else(|| (0..t.columns.len()).find(|i| *i != xi && t.rows.iter().any(|r| r.get(*i).and_then(Cell::num).is_some())))
        .unwrap_or(1);
    let si = sf.as_deref().and_then(|f| column_ix(t, f));
    let (mut categories, mut series): (Vec<String>, Vec<String>) = (vec![], vec![]);
    for r in &t.rows {
        let x = r.get(xi).map(|c| cell_text(c, None)).unwrap_or_default();
        if !categories.contains(&x) {
            categories.push(x);
        }
        let s = si.and_then(|i| r.get(i)).map(|c| cell_text(c, None)).unwrap_or_default();
        if !series.contains(&s) {
            series.push(s);
        }
    }
    let mut values = vec![vec![None; series.len()]; categories.len()];
    for r in &t.rows {
        let x = r.get(xi).map(|c| cell_text(c, None)).unwrap_or_default();
        let s = si.and_then(|i| r.get(i)).map(|c| cell_text(c, None)).unwrap_or_default();
        let (Some(a), Some(b)) = (categories.iter().position(|c| *c == x), series.iter().position(|c| *c == s)) else { continue };
        if let Some(v) = r.get(yi).and_then(Cell::num) {
            values[a][b] = Some(values[a][b].unwrap_or(0.0) + v);
        }
    }
    let all: Vec<f64> = values.iter().flatten().flatten().copied().collect();
    let max = all.iter().cloned().fold(0.0, f64::max);
    let min = all.iter().cloned().fold(0.0, f64::min);
    Bars { categories, series, values, max, min }
}

fn bar_body(c: &Chart, t: &Table, p: &Palette) -> AnyElement {
    let b = bars(c, t);
    if b.categories.is_empty() || (b.max <= 0.0 && b.min >= 0.0) {
        return small(p, "No data").into_any_element();
    }
    let enc = c.encoding.as_option();
    let xty = enc.and_then(|e| e.x.as_option()).map(|x| x.r#type.to_i32()).unwrap_or(1);
    let temporal = xty == 4 || xty == 2;
    let yfmt = enc.and_then(|e| e.y.as_option()).and_then(|y| y.format.as_option());
    let multi = b.series.len() > 1;
    let span = (b.max - b.min.min(0.0)).max(f64::EPSILON);
    let frac = |v: f64| (v.abs() / span).clamp(0.0, 1.0) as f32;
    let valence = |name: &str, v: f64| -> Option<Rgba> {
        c.valence.get(name).map(|x| x.to_i32()).map(|x| if x == 2 { p.alert } else { p.done }).or((v < 0.0).then_some(p.alert))
    };
    let mut out = div().flex().flex_col().gap(rems(0.5));
    if temporal {
        let height = 8.5_f32;
        let mut row = div().flex().items_end().gap(rems(0.5)).h(rems(height + 1.6));
        for (ci, cat) in b.categories.iter().enumerate() {
            let mut bars_row = div().flex().items_end().justify_center().gap(rems(0.15)).h(rems(height));
            for (si, v) in b.values[ci].iter().enumerate() {
                let Some(v) = v else { continue };
                let color = valence(cat, *v).unwrap_or_else(|| series_color(p, si));
                bars_row = bars_row.child(
                    div()
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_end()
                        .h_full()
                        .when(!multi, |d| d.child(small(p, fmt::number(*v, yfmt))))
                        .child(div().w(rems(if multi { 0.9 } else { 1.4 })).h(rems(((height - 1.0) * frac(*v)).max(0.1))).rounded_t(rems(0.15)).bg(color)),
                );
            }
            row = row.child(
                div().flex().flex_col().items_center().justify_end().flex_1().min_w_0().child(bars_row).child(small(p, fmt::period(cat))),
            );
        }
        out = out.child(row);
    } else {
        for (ci, cat) in b.categories.iter().enumerate() {
            let mut tracks = div().flex().flex_col().gap(rems(0.12)).flex_1();
            let mut label_value = String::new();
            for (si, v) in b.values[ci].iter().enumerate() {
                let Some(v) = v else { continue };
                let color = valence(cat, *v).unwrap_or_else(|| series_color(p, si));
                label_value = fmt::number(*v, yfmt);
                tracks = tracks.child(
                    div().h(rems(if multi { 0.55 } else { 1.0 })).w_full().rounded_r(rems(0.2)).bg(with_alpha(p.text, 0.05)).child(
                        div().h_full().w(relative(frac(*v))).rounded_r(rems(0.2)).bg(color),
                    ),
                );
            }
            out = out.child(
                div()
                    .flex()
                    .items_center()
                    .gap(rems(0.6))
                    .text_size(rems(0.8125))
                    .child(div().flex_none().w(rems(8.5)).truncate().text_color(p.dim).text_right().child(cat.clone()))
                    .child(tracks)
                    .child(div().flex_none().w(rems(3.6)).child(if multi { String::new() } else { label_value })),
            );
        }
    }
    if multi && c.options.as_option().is_none_or(|o| o.legend || true) {
        out = out.child(div().flex().flex_wrap().gap(rems(0.9)).children(b.series.iter().enumerate().map(|(i, s)| {
            div()
                .flex()
                .items_center()
                .gap(rems(0.3))
                .child(div().size(rems(0.6)).rounded_sm().bg(series_color(p, i)))
                .child(small(p, s.clone()))
        })));
    }
    out.into_any_element()
}

// ---- lists

/// A list: rows, cards, lines or a timeline; a row's link opens through `PostEvent::Open`.
pub fn list_view(l: &List, bx: &Bx, key: &SharedString) -> AnyElement {
    let p = bx.p;
    let ctx = bx.ctx;
    let id = format!("{key}-all");
    let all = ctx.state.borrow().expanded.contains(&id);
    let limit = l.limit.filter(|n| *n > 0).map(|n| n as usize);
    let shown = match limit {
        Some(n) if !all => l.items.len().min(n),
        _ => l.items.len(),
    };
    let style = l.style.to_i32();
    let now = fmt::now();
    let mut col = div().flex().flex_col().gap(rems(if style == 2 { 0.5 } else { 0.0 }));
    let base = Base::new(p);
    for (i, it) in l.items.iter().take(shown).enumerate() {
        let sub = it
            .markdown
            .as_deref()
            .or(it.subtitle.as_deref())
            .map(|s| rich(SharedString::from(format!("{key}-{i}-s")), &md::inline(s), &base.clone().color(p.dim), p, ctx, None));
        let title = rich(SharedString::from(format!("{key}-{i}-t")), &md::inline(&it.title), &base.clone().bold(), p, ctx, None);
        let when = it.at.as_option().map(|t| fmt::time(t.seconds, now));
        let who = it.who.as_option().map(|w| ctx.member_handle(&w.id, &w.name));
        let tone = tone_color(p, it.tone.to_i32());
        let bcol = if it.tone.to_i32() == 0 { p.accent } else { tone };
        let badge = || it.badge.clone().map(|b| pill(b, bcol));
        let link = it.link.clone();
        let c2 = ctx.clone();
        let el = div()
            .id(SharedString::from(format!("{key}-{i}")))
            .flex()
            .gap(rems(0.6))
            .text_size(rems(0.875))
            .when(style == 4, |d| {
                d.child(
                    div().flex().flex_col().items_center().flex_none().w(rems(0.7)).pt(rems(0.4)).child(
                        div().size(rems(0.55)).rounded_full().bg(if it.tone.to_i32() == 0 { p.accent } else { tone }),
                    ).child(div().flex_1().w(px(1.)).bg(p.edge)),
                )
            })
            .when(style == 2, |d| d.p(rems(0.7)).rounded(rems(0.6)).bg(p.surface).border_1().border_color(p.edge))
            .when(style == 1 && i > 0, |d| d.border_t_1().border_color(p.edge))
            .when(style == 1, |d| d.py(rems(0.5)))
            .when(style == 3, |d| d.py(rems(0.15)))
            .when(style == 4, |d| d.pb(rems(0.6)))
            .when(link.is_some(), |d| d.cursor_pointer())
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(rems(0.1))
                    .when(style == 2 && (it.badge.is_some() || it.context.is_some()), |d| {
                        d.child(div().flex().items_center().gap(rems(0.4)).children(badge()).when_some(it.context.clone(), |d, c| d.child(small(p, c))))
                    })
                    .child(title)
                    .children(sub)
                    .when_some(it.note.clone(), |d, n| d.child(small(p, n))),
            )
            .when(style != 2, |d| d.children(badge()))
            .when_some(who, |d, w| d.child(small(p, format!("@{w}"))))
            .when_some(when, |d, t| d.child(small(p, t).flex_none()))
            .on_click(move |_, _, cx| {
                if let Some(l) = &link {
                    c2.emit(PostEvent::Open(l.clone()), cx);
                }
            });
        col = col.child(el);
    }
    if limit.is_some_and(|n| l.items.len() > n) {
        let (c2, index) = (ctx.clone(), bx.index);
        let label = if all { "Show fewer".to_string() } else { format!("Show all {}", l.items.len()) };
        col = col.child(more_button(p, SharedString::from(id.clone()), label, move |_, cx| {
            {
                let mut s = c2.state.borrow_mut();
                if !s.expanded.remove(&id) {
                    s.expanded.insert(id.clone());
                }
            }
            (c2.refresh)(index, cx);
        }));
    }
    col.max_w(rems(40.0)).into_any_element()
}

// ---- files

/// A PNG's width and height from its header
pub fn png_size(b: &[u8]) -> Option<(u32, u32)> {
    if b.len() > 24 && b.starts_with(b"\x89PNG") {
        let w = u32::from_be_bytes(b[16..20].try_into().ok()?);
        let h = u32::from_be_bytes(b[20..24].try_into().ok()?);
        Some((w, h))
    } else {
        None
    }
}

/// Files as a strip; a single image is drawn large. A tile opens through `PostEvent::OpenFile`.
pub fn files_view(f: &Files, bx: &Bx, block_ix: usize) -> AnyElement {
    let (p, ctx) = (bx.p, bx.ctx);
    let single = f.files.len() == 1;
    let mut row = div().flex().flex_wrap().gap(rems(0.5));
    for (i, fr) in f.files.iter().enumerate() {
        let Some(file) = fr.file.as_option().map(|x| x.id.clone()) else { continue };
        let name = ctx.file_name(&file).unwrap_or_else(|| file.clone());
        let is_image = ctx.file_kind(&file).map(|k| k == "image").unwrap_or_else(|| ctx.board.borrow().image(&file).is_some());
        let node = bx.base + OFF_FILE + (i.min(4)) as u64;
        let tile_id = SharedString::from(format!("{}-f{block_ix}-{i}", bx.post));
        let c2 = ctx.clone();
        let f2 = file.clone();
        let tile = div()
            .id(tile_id)
            .relative()
            .cursor_pointer()
            .on_click(move |_, _, cx| c2.emit(PostEvent::OpenFile(f2.clone()), cx))
            .child(track(&ctx.rects, node))
            .when(crate::ring::is_ringed(ctx, bx.post, &format!("file {file}")), |d| d.child(crate::ring::mark(ctx, p, false)));
        let el = if is_image {
            match ctx.image(&file) {
                Some(image) => {
                    let size = ctx.board.borrow().image(&file).and_then(|b| png_size(&b));
                    let (w, h) = match (fr.width, fr.height, size) {
                        (Some(w), Some(h), _) => (w as f32, h as f32),
                        (_, _, Some((w, h))) => (w as f32, h as f32),
                        _ => (400.0, 250.0),
                    };
                    if single {
                        let rw = (w / 16.0).min(28.0);
                        let rh = rw * h / w;
                        tile.child(img(image).w(rems(rw)).h(rems(rh)).object_fit(ObjectFit::Contain).rounded(rems(0.5)).border_1().border_color(p.edge))
                    } else {
                        tile.child(img(image).w(rems(9.0)).h(rems(6.5)).object_fit(ObjectFit::Cover).rounded(rems(0.5)).border_1().border_color(p.edge))
                    }
                }
                None => tile.child(
                    div().w(rems(if single { 20.0 } else { 9.0 })).h(rems(if single { 12.0 } else { 6.5 })).rounded(rems(0.5)).bg(p.surface).flex().items_center().justify_center().child(small(p, "Loading…")),
                ),
            }
        } else {
            tile.child(
                div()
                    .flex()
                    .items_center()
                    .gap(rems(0.5))
                    .px(rems(0.75))
                    .py(rems(0.5))
                    .rounded(rems(0.5))
                    .bg(p.surface)
                    .border_1()
                    .border_color(p.edge)
                    .text_size(rems(0.8125))
                    .child("📄")
                    .child(name),
            )
        };
        row = row.child(el);
    }
    row.into_any_element()
}

// ---- asks

fn button(p: &Palette, id: SharedString, node: Option<(&Rc<PostCtx>, u64)>, label: String, on: bool, enabled: bool, primary: bool, f: impl Fn(&mut gpui::App) + 'static) -> AnyElement {
    let (fg, bg, edge) = if primary {
        (p.ink, p.accent, p.accent)
    } else if on {
        (p.accent, with_alpha(p.accent, 0.14), p.accent)
    } else {
        (p.text, p.surface, p.edge)
    };
    div()
        .id(id)
        .relative()
        .flex()
        .gap(rems(0.5))
        .px(rems(0.7))
        .py(rems(0.4))
        .rounded(rems(0.5))
        .bg(bg)
        .border_1()
        .border_color(edge)
        .text_color(fg)
        .text_size(rems(0.8125))
        .when(on, |d| d.font_weight(FontWeight::SEMIBOLD))
        .when(!enabled, |d| d.opacity(0.55))
        .when(enabled, |d| d.cursor_pointer().on_click(move |_, _, cx| f(cx)))
        .when_some(node, |d, (ctx, id)| d.child(track(&ctx.rects, id)))
        .child(label)
        .into_any_element()
}

fn ask_view(a: &Ask, bx: &Bx, key: &SharedString) -> AnyElement {
    use pb::__buffa::oneof::ask::Kind;
    let (p, ctx) = (bx.p, bx.ctx);
    let state = a.state.to_i32();
    let me_decides = a.decides.is_empty() || a.decides.iter().any(|m| m.name == ctx.me || ctx.member_handle(&m.id, &m.name) == ctx.me);
    let open = state == 1;
    let asker = ctx.member_handle(&a.asker.as_option().map(|m| m.id.clone()).unwrap_or_default(), &a.asker.as_option().map(|m| m.name.clone()).unwrap_or_default());
    let who: Vec<String> = a.decides.iter().map(|m| format!("@{}", ctx.member_handle(&m.id, &m.name))).collect();
    let status = match state {
        1 if who.is_empty() => format!("@{asker} is waiting for an answer"),
        1 => format!("@{asker} is waiting on {}", who.join(", ")),
        2 | 3 => match a.answer.as_option() {
            Some(ans) => {
                let by = ans.by.as_option().map(|m| ctx.member_handle(&m.id, &m.name)).unwrap_or_default();
                let how = if state == 3 { "decided in the thread" } else { "answered" };
                format!("{how} by @{by}")
            }
            None => "answered".into(),
        },
        4 => "declined".into(),
        5 => "no longer needed".into(),
        _ => String::new(),
    };
    let mut col = card(p).id(key.clone()).max_w(rems(36.0));
    match &a.kind {
        Some(Kind::Choice(c)) => {
            let chosen = a.answer.as_option().and_then(|x| x.choice);
            for (i, opt) in c.options.iter().enumerate() {
                let n = i as i32 + 1;
                let on = chosen == Some(n);
                let rec = c.pick == Some(n) && open;
                let (c2, post) = (ctx.clone(), bx.post.to_string());
                let label = format!("{n}  {opt}{}{}", if rec { "  ★ recommended" } else { "" }, if on { "  ✓" } else { "" });
                col = col.child(button(
                    p,
                    SharedString::from(format!("{key}-o{i}")),
                    Some((ctx, bx.base + OFF_OPTION + (i.min(4)) as u64)),
                    label,
                    on || rec,
                    open && me_decides,
                    false,
                    move |cx| c2.emit(PostEvent::Answer { post: post.clone(), option: n }, cx),
                ));
            }
            if let Some(text) = a.answer.as_option().and_then(|x| x.text.clone()).filter(|_| chosen.is_none()) {
                col = col.child(small(p, format!("“{text}”")));
            }
        }
        Some(Kind::Permission(pm)) => {
            col = col
                .child(div().flex().items_center().gap(rems(0.5)).child(div().font_weight(FontWeight::SEMIBOLD).text_size(rems(0.8125)).child("Permission")).child(small(
                    p,
                    format!("{} · {}", pm.machine.as_option().map(|m| m.name.clone()).unwrap_or_default(), pm.list),
                )))
                .child(code_card(&pm.rule, None, None, None, p, SharedString::from(format!("{key}-rule"))))
                .when(!pm.why.is_empty(), |d| d.child(small(p, pm.why.clone())));
            if open {
                let (c1, c2, post) = (ctx.clone(), ctx.clone(), bx.post.to_string());
                let post2 = post.clone();
                col = col.child(
                    div()
                        .flex()
                        .gap(rems(0.5))
                        .child(button(p, SharedString::from(format!("{key}-ok")), Some((ctx, bx.base + OFF_APPROVE)), "Approve".into(), false, me_decides, true, move |cx| {
                            c1.emit(PostEvent::Decide { post: post.clone(), approve: true }, cx)
                        }))
                        .child(button(p, SharedString::from(format!("{key}-no")), Some((ctx, bx.base + OFF_DECLINE)), "Decline".into(), false, me_decides, false, move |cx| {
                            c2.emit(PostEvent::Decide { post: post2.clone(), approve: false }, cx)
                        })),
                );
            } else if let Some(r) = pm.result.clone() {
                col = col.child(small(p, r));
            }
        }
        Some(Kind::Secret(s)) => {
            col = col
                .child(div().font_weight(FontWeight::SEMIBOLD).text_size(rems(0.8125)).child(format!("A secret is needed: {}", s.name)))
                .child(small(p, s.why.clone()));
        }
        Some(Kind::Question(q)) => {
            col = col.child(div().text_size(rems(0.875)).child(q.text.clone()));
            for (i, o) in q.options.iter().enumerate() {
                let n = i as i32 + 1;
                let (c2, post) = (ctx.clone(), bx.post.to_string());
                col = col.child(button(p, SharedString::from(format!("{key}-q{i}")), Some((ctx, bx.base + OFF_OPTION + (i.min(4)) as u64)), format!("{}  {}", o.key, o.label), false, open && me_decides, false, move |cx| {
                    c2.emit(PostEvent::Answer { post: post.clone(), option: n }, cx)
                }));
            }
        }
        None => {}
    }
    col.child(small(p, status)).into_any_element()
}

// ---- spawn, extension answers

/// An agent's /spawn as SpawnCard draws it (SpawnCard.swift:46): one line on a quiet fill, its face and @handle, what it
/// runs, on which machine, and its state in its colour; a click folds its task, note and folder open under it.
fn spawn_view(s: &Spawn, bx: &Bx, key: &SharedString) -> AnyElement {
    let (p, ctx) = (bx.p, bx.ctx);
    let agent = s.agent.as_option();
    let handle = agent.map(|a| ctx.member_handle(&a.id, &a.name)).unwrap_or_default();
    let name = agent.map(|a| ctx.member_name(&a.id, &handle)).unwrap_or_else(|| handle.clone());
    let state = s.state.to_i32();
    let despawned = state == 4;
    let (words, symbol, color) = match state {
        2 => ("Ready", "checkmark.circle.fill", p.done),
        3 => ("Couldn't start", "exclamationmark.triangle.fill", p.warm),
        4 => ("Despawned", "moon.zzz.fill", p.dim),
        5 => ("Waiting for its setup", "person.badge.clock", p.warm),
        _ => ("Spawning…", "hourglass", p.accent),
    };
    let task = s.task.clone().filter(|t| !t.is_empty() && !despawned);
    let note = s.note.clone().filter(|n| !n.is_empty());
    let folder = s.folder.clone().filter(|f| !f.is_empty());
    let folds = task.is_some() || note.is_some() || folder.is_some();
    let id = format!("{key}-open");
    let open = folds && ctx.state.borrow().expanded.contains(&id);
    let kind = s.label.clone().or(s.client.clone()).filter(|k| !k.is_empty());
    let machine = s.machine.as_option().map(|m| m.name.clone()).filter(|m| !m.is_empty());
    let dot = || div().text_color(p.faint).child("·");

    // the handle and the state keep their room; what it runs and where give way first
    let line = div()
        .flex()
        .items_center()
        .gap(pt(6.))
        .typed(TypeStyle::Callout, p)
        .child(crate::post::face(&handle, &name, true, 18., p).when(despawned, |d| d.opacity(0.5)))
        .child(div().flex_none().font_weight(FontWeight::SEMIBOLD).child(format!("@{handle}")))
        .when_some(kind.clone(), |d, k| d.child(dot()).child(div().min_w_0().truncate().text_color(p.dim).child(k)))
        .when_some(machine, |d, m| {
            d.when(kind.is_none(), |d| d.child(dot())).child(div().flex_none().text_color(p.dim).child("on")).child(machine_chip(&m, p))
        })
        .child(dot())
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(pt(3.))
                .text_color(color)
                .child(icon(symbol).size(TypeStyle::Callout.size()).color(color))
                .child(words),
        )
        .child(div().flex_1())
        .when(folds, |d| {
            d.child(icon(if open { "chevron.down" } else { "chevron.right" }).size(TypeStyle::Caption2.size()).weight(FontWeight::SEMIBOLD).color(p.faint))
        });
    let line = if folds {
        let (c2, index, id) = (ctx.clone(), bx.index, id.clone());
        div().id(SharedString::from(id.clone())).cursor_pointer().child(line).on_click(move |_, _, cx| {
            {
                let mut s = c2.state.borrow_mut();
                if !s.expanded.remove(&id) {
                    s.expanded.insert(id.clone());
                }
            }
            (c2.refresh)(index, cx);
        })
    } else {
        div().id(key.clone()).child(line)
    };
    let failed_note = (state == 3).then(|| note.clone()).flatten();
    // under the handle, past the face: its note, its task (its refs and links open), its folder
    let details = open.then(|| {
        div()
            .flex()
            .flex_col()
            .gap(pt(Space::XS))
            .pl(pt(24.))
            .typed(TypeStyle::Caption, p)
            .when_some(note.clone().filter(|_| state != 3), |d, n| d.child(div().text_color(p.dim).child(n)))
            .when_some(task.clone(), |d, t| {
                d.child(rich(SharedString::from(format!("{key}-task")), &md::inline(&t), &Base::new(p), p, ctx, None))
            })
            .when_some(folder.clone(), |d, f| d.child(div().mono(TypeStyle::Caption).text_color(p.dim).truncate().child(f)))
    });
    div()
        .flex()
        .flex_col()
        .gap(pt(Space::XS))
        .px(pt(Space::S))
        .py(pt(5.))
        .rounded(pt(Radius::CONTROL))
        .bg(alpha(p.text, 0.05))
        .max_w(pt(560.))
        .child(line)
        .when_some(failed_note, |d, n| d.child(div().typed(TypeStyle::Callout, p).text_color(p.dim).child(n)))
        .children(details)
        .into_any_element()
}

/// A machine as a small chip (RefLink.swift:342's RefChip, small): its icon and name in the accent, on the accent at
/// 16% with an edge at 35%
fn machine_chip(name: &str, p: &Palette) -> AnyElement {
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(pt(3.))
        .px(pt(6.))
        .py(pt(1.))
        .rounded_full()
        .bg(alpha(p.accent, 0.16))
        .border(px(0.75))
        .border_color(alpha(p.accent, 0.35))
        .text_color(p.accent)
        .child(icon("desktopcomputer").size(TypeStyle::Caption2.size()).weight(FontWeight::SEMIBOLD).color(p.accent))
        .child(div().mono(TypeStyle::Caption).font_weight(FontWeight::MEDIUM).child(name.to_string()))
        .into_any_element()
}

fn extension_view(a: &pb::ExtensionAnswer, p: &Palette) -> AnyElement {
    let state = format!("{:?}", a.state).trim_start_matches("STATE_").to_lowercase();
    let machine = a.machine.as_option().map(|m| m.name.clone()).unwrap_or_default();
    card(p)
        .max_w(rems(36.0))
        .child(
            div()
                .flex()
                .items_center()
                .gap(rems(0.5))
                .child(div().font_weight(FontWeight::SEMIBOLD).text_size(rems(0.875)).child(a.name.clone()))
                .child(small(p, a.command.clone()))
                .child(pill(state, p.accent)),
        )
        .child(small(p, machine))
        .into_any_element()
}

// ---- layouts

fn layout_view(l: &pb::Layout, bx: &Bx, key: &SharedString, block_ix: usize) -> AnyElement {
    use pb::__buffa::oneof::layout::Kind;
    let p = bx.p;
    match &l.kind {
        Some(Kind::Stack(s)) => {
            let gap = rems(s.gap.map(|g| g as f32 / 16.0).unwrap_or(0.6));
            let mut d = div().flex().gap(gap);
            d = if s.horizontal { d.flex_row().flex_wrap().items_start() } else { d.flex_col() };
            for (i, c) in s.children.iter().enumerate() {
                d = d.child(block_view(c, bx, block_ix * 100 + i + 1));
            }
            d.into_any_element()
        }
        Some(Kind::Tabs(t)) => {
            let id = format!("{key}-tab");
            let shown = bx
                .ctx
                .state
                .borrow()
                .tabs
                .get(&id)
                .cloned()
                .or_else(|| t.selected.clone())
                .or_else(|| t.tabs.first().map(|x| x.id.clone()))
                .unwrap_or_default();
            let mut head = div().flex().gap(rems(0.3));
            for tab in &t.tabs {
                let on = tab.id == shown;
                let (ctx, index, id, tid) = (bx.ctx.clone(), bx.index, id.clone(), tab.id.clone());
                head = head.child(
                    div()
                        .id(SharedString::from(format!("{key}-t-{}", tab.id)))
                        .px(rems(0.7))
                        .py(rems(0.25))
                        .rounded_full()
                        .text_size(rems(0.8125))
                        .cursor_pointer()
                        .when(on, |d| d.bg(with_alpha(p.accent, 0.16)).text_color(p.accent).font_weight(FontWeight::SEMIBOLD))
                        .when(!on, |d| d.text_color(p.dim))
                        .child(tab.title.clone())
                        .on_click(move |_, _, cx| {
                            ctx.state.borrow_mut().tabs.insert(id.clone(), tid.clone());
                            (ctx.refresh)(index, cx);
                        }),
                );
            }
            let mut body = div().flex().flex_col().gap(rems(0.5));
            if let Some(tab) = t.tabs.iter().find(|x| x.id == shown) {
                for (i, c) in tab.children.iter().enumerate() {
                    body = body.child(block_view(c, bx, block_ix * 100 + i + 1));
                }
            }
            div().flex().flex_col().gap(rems(0.5)).child(head).child(body).into_any_element()
        }
        None => div().into_any_element(),
    }
}
