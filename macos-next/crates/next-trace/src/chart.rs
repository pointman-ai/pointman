//! A telemetry panel's chart drawn by hand: a stat, a table, bars (a ranking across, or days up, stacked or side by
//! side), lines, a pie (a donut), a scatter, a heatmap; anything else as its table, the fallback every renderer draws.
//! A chart of those kinds with no rows says "No data", as ChartView.swift does. The SwiftUI app's ChartView does this
//! for posts' charts as well; this crate's is the telemetry board's (and an extension pane's), to be folded in with
//! next-posts' at merge.

use gpui::{AnyElement, Bounds, FontWeight, Hsla, IntoElement, PathBuilder, Pixels, Rgba, canvas, div, point, prelude::*, px, relative, rems};
use next_board::pb;
use next_theme::Palette;
use next_theme::tokens::{TypeStyle, Typed};
use pb::chart::{FieldType, Type, number_format::{Notation, Style}};

use crate::tint;

type Value = buffa_types::google::protobuf::Value;

/// What kind of drawing a chart gets here.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Form {
    Stat,
    Table,
    /// one bar per row, across: a ranking
    Ranking,
    /// a column per x (days), its series stacked or side by side
    Columns,
    Lines,
    /// a donut: a slice per row, x its name and y its size
    Pie,
    /// a dot per row at its x and y, sized by `size`
    Scatter,
    /// a cell per (x, y), its colour the quantity (`size`)
    Heatmap,
    /// a kind that draws marks, with no rows to draw
    NoData,
}

pub fn form(c: &pb::Chart) -> Form {
    let enc = c.encoding.as_option();
    let y_nominal = enc.and_then(|e| e.y.as_option()).is_some_and(|y| matches!(y.r#type.as_known(), Some(FieldType::FIELD_TYPE_NOMINAL) | Some(FieldType::FIELD_TYPE_ORDINAL)));
    let has = |ch: Option<&pb::chart::Channel>| ch.is_some_and(|ch| col(c, &ch.field).is_some());
    let (x, y, z) = (enc.and_then(|e| e.x.as_option()), enc.and_then(|e| e.y.as_option()), enc.and_then(|e| e.size.as_option()));
    let marks = matches!(
        c.r#type.as_known(),
        Some(Type::TYPE_PIE | Type::TYPE_HEATMAP | Type::TYPE_LINE | Type::TYPE_AREA | Type::TYPE_BAR | Type::TYPE_SCATTER)
    );
    if marks && c.data.as_option().is_none_or(|d| d.rows.is_empty()) {
        return Form::NoData;
    }
    match c.r#type.as_known() {
        Some(Type::TYPE_STAT) => Form::Stat,
        Some(Type::TYPE_PIE) if has(x) && has(y) => Form::Pie,
        Some(Type::TYPE_SCATTER) if has(x) && has(y) => Form::Scatter,
        Some(Type::TYPE_HEATMAP) if has(x) && has(y) && has(z) => Form::Heatmap,
        Some(Type::TYPE_BAR) if y_nominal => Form::Ranking,
        Some(Type::TYPE_BAR) if enc.and_then(|e| e.x.as_option()).is_some() && enc.and_then(|e| e.y.as_option()).is_some() => Form::Columns,
        Some(Type::TYPE_LINE) | Some(Type::TYPE_AREA) if enc.and_then(|e| e.x.as_option()).is_some() => Form::Lines,
        _ => Form::Table,
    }
}

/// How tall a panel's chart wants to be, in rems: a ranking or a table gets room for each row.
pub fn height(c: &pb::Chart) -> f32 {
    let rows = c.data.as_option().map_or(0, |d| d.rows.len());
    match form(c) {
        // a stat's panel 90 pt, a plot 200 (ChartView.swift:456-473, TelemetryView.swift:253)
        Form::Stat => 90. / 16.,
        Form::Table => rows.max(2) as f32 * 1.6 + 1.8,
        Form::Ranking => rows.max(3) as f32 * 1.5 + 0.5,
        Form::Columns | Form::Lines | Form::Pie | Form::Scatter | Form::Heatmap | Form::NoData => 200. / 16.,
    }
}

fn col(c: &pb::Chart, field: &str) -> Option<usize> {
    c.data.as_option()?.columns.iter().position(|n| n == field)
}

fn cell<'a>(row: &'a buffa_types::google::protobuf::ListValue, i: Option<usize>) -> Option<&'a Value> {
    row.values.get(i?)
}

fn num(v: Option<&Value>) -> Option<f64> {
    v.and_then(|v| v.as_number())
}

/// A cell as words: text as it is, a number plainly, nothing as a dash.
pub fn words(v: Option<&Value>, f: Option<&pb::chart::NumberFormat>) -> String {
    match v {
        None => "–".into(),
        Some(v) if v.is_null() => "–".into(),
        Some(v) => {
            if let Some(s) = v.as_str() {
                s.to_string()
            } else if let Some(n) = v.as_number() {
                number(n, f)
            } else if let Some(b) = v.as_bool() {
                if b { "yes".into() } else { "no".into() }
            } else {
                "…".into()
            }
        }
    }
}

fn trim(s: String) -> String {
    if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_string() } else { s }
}

/// A number as its format says: 60.5M, $8,889, 454 h, 53%.
pub fn number(v: f64, f: Option<&pb::chart::NumberFormat>) -> String {
    let style = f.and_then(|f| f.style.as_known());
    let notation = f.and_then(|f| f.notation.as_known());
    let max = f.and_then(|f| f.maximum_fraction_digits).map(|d| d.clamp(0, 6) as usize);
    let min = f.and_then(|f| f.minimum_fraction_digits).map(|d| d.clamp(0, 6) as usize);
    let (v, percent) = if style == Some(Style::STYLE_PERCENT) { (v * 100., true) } else { (v, false) };
    let fixed = |x: f64, default: usize| -> String {
        let digits = max.unwrap_or(default);
        let s = format!("{x:.digits$}");
        if min.is_some_and(|m| m >= digits) { s } else { trim(s) }
    };
    let body = if notation == Some(Notation::NOTATION_COMPACT) {
        let a = v.abs();
        let (d, suffix) = if a >= 1e12 {
            (1e12, "T")
        } else if a >= 1e9 {
            (1e9, "B")
        } else if a >= 1e6 {
            (1e6, "M")
        } else if a >= 1e3 {
            (1e3, "k")
        } else {
            (1., "")
        };
        format!("{}{suffix}", fixed(v / d, 1))
    } else {
        let s = fixed(v, if v.fract() == 0. { 0 } else { 2 });
        let (int, frac) = s.split_once('.').map_or((s.as_str(), None), |(a, b)| (a, Some(b)));
        let n: i64 = int.parse().unwrap_or(0);
        let g = crate::model::grouped_thousands(n);
        let g = if n == 0 && int.starts_with('-') { format!("-{g}") } else { g };
        match frac {
            Some(fr) => format!("{g}.{fr}"),
            None => g,
        }
    };
    let mut out = if style == Some(Style::STYLE_CURRENCY) {
        match f.and_then(|f| f.currency.as_deref()).unwrap_or("USD") {
            "USD" => format!("${body}"),
            "GBP" => format!("£{body}"),
            "EUR" => format!("€{body}"),
            code => format!("{code} {body}"),
        }
    } else {
        body
    };
    if percent {
        out.push('%');
    }
    if let Some(u) = f.and_then(|f| f.unit.as_deref()).filter(|u| !u.is_empty()) {
        out += &format!(" {u}");
    }
    out
}

/// Unix seconds for "2026-11-01" or "2026-10-31T23:45:00+00:00".
pub fn time(s: &str) -> Option<f64> {
    let b = s.as_bytes();
    if b.len() < 10 || b[4] != b'-' || b[7] != b'-' {
        return None;
    }
    let y: i64 = s[0..4].parse().ok()?;
    let m: i64 = s[5..7].parse().ok()?;
    let d: i64 = s[8..10].parse().ok()?;
    // days from civil (Howard Hinnant)
    let y2 = if m <= 2 { y - 1 } else { y };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    let mut secs = days * 86_400;
    if s.len() >= 19 && (b[10] == b'T' || b[10] == b' ') {
        secs += s[11..13].parse::<i64>().ok()? * 3600 + s[14..16].parse::<i64>().ok()? * 60 + s[17..19].parse::<i64>().ok()?;
        let rest = &s[19..];
        let rest = rest.trim_start_matches(|c: char| c == '.' || c.is_ascii_digit());
        if rest.len() >= 6 && (rest.starts_with('+') || rest.starts_with('-')) {
            let sign = if rest.starts_with('-') { -1 } else { 1 };
            let off = rest[1..3].parse::<i64>().ok()? * 3600 + rest[4..6].parse::<i64>().ok()? * 60;
            secs -= sign * off;
        }
    }
    Some(secs as f64)
}

/// "1 Nov" for a day
pub fn day_label(s: &str) -> String {
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    if s.len() >= 10 && time(s).is_some() {
        let m: usize = s[5..7].parse().unwrap_or(1);
        let d: u32 = s[8..10].parse().unwrap_or(1);
        return format!("{d} {}", MONTHS[(m - 1).min(11)]);
    }
    s.to_string()
}

/// The categorical colours: the theme's own `series`, in order (ChartView.swift:96, Hues.series); a theme that names
/// none, its own hues and then the system's.
pub fn colors(p: &Palette) -> Vec<Rgba> {
    if !p.series.is_empty() {
        return p.series.clone();
    }
    let fixed = |hex: u32| gpui::rgba((hex << 8) | 0xFF);
    vec![p.accent, p.highlight, p.warm, p.done, p.alert, fixed(0x40C8E0), fixed(0xBF5AF2), fixed(0xFF375F), fixed(0xAC8E68), fixed(0x8E8E93)]
}

/// A chart's points as words, for the screen reader: "1 Nov, @cairn: 160k; …" (at most `n`).
pub fn summary(c: &pb::Chart, n: usize) -> String {
    let Some(d) = c.data.as_option() else { return String::new() };
    let enc = c.encoding.as_option();
    let fmt = enc.and_then(|e| e.y.as_option()).and_then(|y| y.format.as_option()).or(enc.and_then(|e| e.x.as_option()).and_then(|x| x.format.as_option()));
    let mut out: Vec<String> = d
        .rows
        .iter()
        .take(n)
        .map(|r| r.values.iter().map(|v| words(Some(v), if v.as_number().is_some() { fmt } else { None })).collect::<Vec<_>>().join(", "))
        .collect();
    if d.rows.len() > n {
        out.push(format!("and {} more", d.rows.len() - n));
    }
    out.join("; ")
}

/// The chart, at the width it's given and `height(c)` rems tall.
pub fn draw(p: &Palette, c: &pb::Chart) -> AnyElement {
    match form(c) {
        Form::Stat => stat(p, c),
        Form::Table => table(p, c),
        Form::Ranking => ranking(p, c),
        Form::Columns => columns(p, c),
        Form::Lines => lines(p, c),
        Form::Pie => pie(p, c),
        Form::Scatter => scatter(p, c),
        Form::Heatmap => heatmap(p, c),
        Form::NoData => div().size_full().flex().items_center().justify_center().typed(TypeStyle::Subheadline, p).text_color(p.dim).child("No data").into_any_element(),
    }
}

fn tone_color(p: &Palette, c: &pb::Chart) -> Option<Rgba> {
    match c.tone.as_known() {
        Some(pb::Tone::TONE_GOOD) => Some(p.done),
        Some(pb::Tone::TONE_WARN) => Some(p.warm),
        Some(pb::Tone::TONE_BAD) => Some(p.alert),
        Some(pb::Tone::TONE_INFO) => Some(p.accent),
        _ => None,
    }
}

fn stat(p: &Palette, c: &pb::Chart) -> AnyElement {
    let enc = c.encoding.as_option();
    let y = enc.and_then(|e| e.y.as_option());
    let row = c.data.as_option().and_then(|d| d.rows.first());
    let value = row.map(|r| words(cell(r, y.and_then(|y| col(c, &y.field))), y.and_then(|y| y.format.as_option()))).unwrap_or_else(|| "–".into());
    let label = row.and_then(|r| enc.and_then(|e| e.label.as_option()).and_then(|l| cell(r, col(c, &l.field)))).map(|v| words(Some(v), None));
    let beneath: Vec<String> = c
        .tooltip
        .as_option()
        .map(|t| {
            t.fields
                .iter()
                .filter_map(|f| {
                    let v = row.and_then(|r| cell(r, col(c, &f.field)))?;
                    Some(format!("{} {}", f.label.clone().unwrap_or_else(|| f.field.clone()), words(Some(v), f.format.as_option())))
                })
                .collect()
        })
        .unwrap_or_default();
    div()
        .flex()
        .flex_col()
        .gap(rems(0.1))
        .child(div().text_size(rems(1.6)).font_weight(FontWeight::SEMIBOLD).text_color(tone_color(p, c).unwrap_or(p.text)).child(value))
        .children(label.map(|l| div().typed(TypeStyle::Caption, p).text_color(p.dim).truncate().child(l)))
        .when(!beneath.is_empty(), |d| d.child(div().typed(TypeStyle::Caption, p).text_color(p.dim).truncate().child(beneath.join(" · "))))
        .into_any_element()
}

fn table(p: &Palette, c: &pb::Chart) -> AnyElement {
    let Some(d) = c.data.as_option() else { return div().into_any_element() };
    let n = d.columns.len().max(1);
    let line = |cells: Vec<(String, bool)>, head: bool| {
        div()
            .flex()
            .items_center()
            .h(rems(1.6))
            .border_b_1()
            .border_color(p.edge)
            .when(head, |d| d.text_color(p.dim).font_weight(FontWeight::SEMIBOLD))
            .children(cells.into_iter().enumerate().map(move |(k, (w, numeric))| {
                div()
                    .w(relative(if k == 0 { 1.6 / (n as f32 + 0.6) } else { 1. / (n as f32 + 0.6) }))
                    .px_1()
                    .truncate()
                    .when(numeric, |d| d.flex().justify_end())
                    .child(w)
            }))
    };
    div()
        .flex()
        .flex_col()
        .typed(TypeStyle::Caption, p)
        // a heading lines up as its column's cells do: numbers to the right
        .child(line(
            d.columns
                .iter()
                .enumerate()
                .map(|(k, h)| (h.clone(), d.rows.first().and_then(|r| r.values.get(k)).is_some_and(|v| v.as_number().is_some())))
                .collect(),
            true,
        ))
        .children(d.rows.iter().map(|r| line(r.values.iter().map(|v| (words(Some(v), None), v.as_number().is_some())).collect(), false)))
        .into_any_element()
}

fn ranking(p: &Palette, c: &pb::Chart) -> AnyElement {
    let enc = c.encoding.as_option();
    let (Some(x), Some(y)) = (enc.and_then(|e| e.x.as_option()), enc.and_then(|e| e.y.as_option())) else { return table(p, c) };
    let (xi, yi) = (col(c, &x.field), col(c, &y.field));
    let rows: Vec<(String, f64)> = c
        .data
        .as_option()
        .map(|d| d.rows.iter().map(|r| (words(cell(r, yi), None), num(cell(r, xi)).unwrap_or(0.))).collect())
        .unwrap_or_default();
    let max = rows.iter().map(|r| r.1).fold(0., f64::max).max(f64::MIN_POSITIVE);
    let fmt = x.format.as_option();
    let color = colors(p)[0];
    div()
        .flex()
        .flex_col()
        .gap(rems(0.25))
        .typed(TypeStyle::Caption, p)
        .children(rows.into_iter().map(|(name, v)| {
            div()
                .flex()
                .items_center()
                .gap_2()
                .h(rems(1.25))
                .child(div().w(relative(0.3)).flex_none().truncate().child(name))
                .child(
                    div().flex_1().h(rems(0.75)).rounded_sm().bg(tint(p.text, 0.05)).child(
                        div().h_full().rounded_sm().bg(tint(color, 0.75)).w(relative((v / max).clamp(0., 1.) as f32)),
                    ),
                )
                .child(div().w(rems(4.5)).flex_none().flex().justify_end().text_color(p.dim).child(number(v, fmt)))
        }))
        .into_any_element()
}

/// x values in order, series in order, and each (x, series)'s value
struct Grid {
    xs: Vec<String>,
    series: Vec<String>,
    values: Vec<Vec<f64>>,
    /// whether a series has a point at an x (a line leaves a gap where it hasn't)
    present: Vec<Vec<bool>>,
}

fn grid(c: &pb::Chart) -> Option<Grid> {
    let enc = c.encoding.as_option()?;
    let x = enc.x.as_option()?;
    let y = enc.y.as_option()?;
    let (xi, yi) = (col(c, &x.field), col(c, &y.field));
    let si = enc.series.as_option().and_then(|s| col(c, &s.field));
    let d = c.data.as_option()?;
    let mut xs: Vec<String> = vec![];
    let mut series: Vec<String> = vec![];
    let mut points: Vec<(usize, usize, f64)> = vec![];
    for r in &d.rows {
        let xv = words(cell(r, xi), None);
        let sv = si.map_or(String::new(), |_| words(cell(r, si), None));
        let a = xs.iter().position(|v| *v == xv).unwrap_or_else(|| {
            xs.push(xv);
            xs.len() - 1
        });
        let b = series.iter().position(|v| *v == sv).unwrap_or_else(|| {
            series.push(sv);
            series.len() - 1
        });
        points.push((a, b, num(cell(r, yi)).unwrap_or(0.)));
    }
    let mut values = vec![vec![0.; series.len()]; xs.len()];
    let mut present = vec![vec![false; series.len()]; xs.len()];
    for (a, b, v) in points {
        values[a][b] += v;
        present[a][b] = true;
    }
    Some(Grid { xs, series, values, present })
}

fn legend(p: &Palette, series: &[String]) -> impl IntoElement {
    let cs = colors(p);
    div().flex().flex_wrap().gap_x_2().typed(TypeStyle::Caption, p).text_color(p.dim).children(series.iter().enumerate().filter(|(_, s)| !s.is_empty()).map(move |(k, s)| {
        div().flex().items_center().gap_1().child(div().size(rems(0.5)).rounded_sm().bg(cs[k % cs.len()])).child(s.clone())
    }))
}

fn columns(p: &Palette, c: &pb::Chart) -> AnyElement {
    let Some(g) = grid(c) else { return table(p, c) };
    let stacked = c.options.as_option().is_some_and(|o| o.stacked);
    let max = g
        .values
        .iter()
        .map(|vs| if stacked { vs.iter().sum::<f64>() } else { vs.iter().copied().fold(0., f64::max) })
        .fold(0., f64::max)
        .max(f64::MIN_POSITIVE);
    let fmt = c.encoding.as_option().and_then(|e| e.y.as_option()).and_then(|y| y.format.as_option());
    let cs = colors(p);
    let temporal = c.encoding.as_option().and_then(|e| e.x.as_option()).is_some_and(|x| x.r#type == FieldType::FIELD_TYPE_TEMPORAL);
    let n_series = g.series.len().max(1);
    div()
        .flex()
        .flex_col()
        .gap_1()
        .size_full()
        .child(div().typed(TypeStyle::Caption, p).text_color(p.dim).child(number(max, fmt)))
        .child(
            div().flex().flex_1().min_h_0().items_end().gap_1().border_b_1().border_color(p.edge).children(g.values.iter().map(|vs| {
                let col = div().flex().flex_1().h_full().items_end();
                if stacked {
                    col.child(div().flex().flex_col_reverse().w_full().h_full().children(vs.iter().enumerate().map(|(k, v)| {
                        div().w_full().h(relative((*v / max) as f32)).bg(tint(cs[k % cs.len()], 0.85))
                    })))
                } else {
                    col.gap(px(1.)).children(vs.iter().enumerate().map(|(k, v)| {
                        div().w(relative(1. / n_series as f32)).h(relative((*v / max) as f32)).rounded_t_sm().bg(tint(cs[k % cs.len()], 0.85))
                    }))
                }
            })),
        )
        .child(div().flex().gap_1().typed(TypeStyle::Caption, p).text_color(p.dim).children(g.xs.iter().map(|x| {
            div().flex_1().flex().justify_center().truncate().child(if temporal { day_label(x) } else { x.clone() })
        })))
        .when(g.series.len() > 1, |d| d.child(legend(p, &g.series)))
        .into_any_element()
}

fn lines(p: &Palette, c: &pb::Chart) -> AnyElement {
    let Some(g) = grid(c) else { return table(p, c) };
    let ts: Vec<f64> = g.xs.iter().enumerate().map(|(i, x)| time(x).unwrap_or(i as f64)).collect();
    // an area (Swift's AreaMark, ChartView.swift:291) is filled down to its foot and has no line: stacked when the
    // chart says so, else each from nothing, at 0.85 (0.5 for several series side by side, so they show through)
    let area = c.r#type.as_known() == Some(Type::TYPE_AREA);
    let opts = c.options.as_option();
    let normalized = area && opts.is_some_and(|o| o.normalized);
    let stack = area && g.series.len() > 1 && (normalized || opts.is_some_and(|o| o.stacked));
    let fill = if g.series.len() > 1 && !stack { 0.5 } else { 0.85 };
    let (max, series) = bands(&g, &ts, stack, normalized);
    let fmt = c.encoding.as_option().and_then(|e| e.y.as_option()).and_then(|y| y.format.as_option());
    let cs: Vec<Hsla> = colors(p).into_iter().map(Hsla::from).collect();
    let grid_color = tint(p.text, 0.08);
    let first = g.xs.iter().zip(&ts).min_by(|a, b| a.1.total_cmp(b.1)).map(|x| day_label(x.0)).unwrap_or_default();
    let last = g.xs.iter().zip(&ts).max_by(|a, b| a.1.total_cmp(b.1)).map(|x| day_label(x.0)).unwrap_or_default();
    div()
        .flex()
        .flex_col()
        .gap_1()
        .size_full()
        .child(div().typed(TypeStyle::Caption, p).text_color(p.dim).child(if normalized { "100%".to_string() } else { number(max, fmt) }))
        .child(
            div().relative().flex_1().min_h_0().w_full().child(
                canvas(|b, _, _| b, move |b: Bounds<Pixels>, _: Bounds<Pixels>, window, _| {
                    let (w, h) = (f32::from(b.size.width), f32::from(b.size.height));
                    let at = |x: f64, y: f64| point(b.origin.x + px(x as f32 * w), b.origin.y + px(h - y as f32 * h));
                    for k in 0..=3 {
                        let y = k as f64 / 3.;
                        let mut gl = PathBuilder::stroke(px(1.));
                        gl.move_to(at(0., y));
                        gl.line_to(at(1., y));
                        if let Ok(path) = gl.build() {
                            window.paint_path(path, grid_color);
                        }
                    }
                    for (k, runs) in series.iter().enumerate() {
                        let color = cs[k % cs.len()];
                        for pts in runs.iter().filter(|r| r.len() >= 2) {
                            if area {
                                // along its top, then back along its foot
                                let mut edge: Vec<_> = pts.iter().map(|(x, _, top)| at(*x, *top)).collect();
                                edge.extend(pts.iter().rev().map(|(x, foot, _)| at(*x, *foot)));
                                let mut pb = PathBuilder::fill();
                                pb.add_polygon(&edge, true);
                                if let Ok(path) = pb.build() {
                                    window.paint_path(path, Hsla { a: color.a * fill, ..color });
                                }
                                continue;
                            }
                            let mut pb = PathBuilder::stroke(px(1.5));
                            pb.move_to(at(pts[0].0, pts[0].2));
                            for (x, _, y) in &pts[1..] {
                                pb.line_to(at(*x, *y));
                            }
                            if let Ok(path) = pb.build() {
                                window.paint_path(path, color);
                            }
                        }
                    }
                })
                .absolute()
                .size_full(),
            ),
        )
        .child(div().flex().justify_between().typed(TypeStyle::Caption, p).text_color(p.dim).child(first).child(last))
        .when(g.series.len() > 1, |d| d.child(legend(p, &g.series)))
        .into_any_element()
}

/// Each series' runs of points it has, in x order, as (x, foot, top), x and y from 0 to 1: a stretch it's missing from
/// is a gap, not a drop to nothing. A line's (or an area's) foot is nothing; a stacked area's sits on the series before
/// it, and a normalized one's are shares of each x's whole. And the most a y reaches, the axis's top.
type Runs = Vec<Vec<Vec<(f64, f64, f64)>>>;

fn bands(g: &Grid, ts: &[f64], stack: bool, normalized: bool) -> (f64, Runs) {
    let (t0, t1) = (ts.iter().copied().fold(f64::INFINITY, f64::min), ts.iter().copied().fold(f64::NEG_INFINITY, f64::max));
    let n = g.series.len();
    let has = |i: usize, k: usize| g.present[i][k];
    let totals: Vec<f64> = (0..ts.len()).map(|i| (0..n).filter(|k| has(i, *k)).map(|k| g.values[i][k]).sum()).collect();
    let max = if normalized {
        1.
    } else if stack {
        totals.iter().copied().fold(0., f64::max)
    } else {
        g.values.iter().flatten().copied().fold(0., f64::max)
    }
    .max(f64::MIN_POSITIVE);
    let mut order: Vec<usize> = (0..ts.len()).collect();
    order.sort_by(|a, b| ts[*a].total_cmp(&ts[*b]));
    let runs = (0..n)
        .map(|k| {
            let mut runs: Vec<Vec<(f64, f64, f64)>> = vec![vec![]];
            for &i in &order {
                if has(i, k) {
                    let foot: f64 = if stack { (0..k).filter(|j| has(i, *j)).map(|j| g.values[i][j]).sum() } else { 0. };
                    let whole = if normalized { totals[i].max(f64::MIN_POSITIVE) } else { max };
                    runs.last_mut().unwrap().push(((ts[i] - t0) / (t1 - t0).max(1.), foot / whole, (foot + g.values[i][k]) / whole));
                } else if !runs.last().unwrap().is_empty() {
                    runs.push(vec![]);
                }
            }
            runs
        })
        .collect();
    (max, runs)
}

// ---- pie, scatter, heatmap (ChartView.swift's PieChart, XYChart's PointMark, HeatmapChart)

/// The rows in the order the chart asks for (`sorted_by`, `descending`), else as they came (ChartSpec.orderedRows).
fn ordered_rows(c: &pb::Chart) -> Vec<&buffa_types::google::protobuf::ListValue> {
    let Some(d) = c.data.as_option() else { return vec![] };
    let mut rows: Vec<_> = d.rows.iter().collect();
    let Some(i) = c.options.as_option().and_then(|o| o.sorted_by.as_deref()).and_then(|k| col(c, k)) else { return rows };
    // numbers by size, nothing last, the rest by their words
    let key = |r: &buffa_types::google::protobuf::ListValue| -> (u8, f64, String) {
        match cell(r, Some(i)) {
            None => (2, 0., String::new()),
            Some(v) if v.is_null() => (2, 0., String::new()),
            Some(v) => match v.as_number() {
                Some(n) => (0, n, String::new()),
                None => (1, 0., words(Some(v), None)),
            },
        }
    };
    rows.sort_by(|a, b| {
        let (ka, kb) = (key(a), key(b));
        ka.0.cmp(&kb.0).then(ka.1.total_cmp(&kb.1)).then(ka.2.cmp(&kb.2))
    });
    if c.options.as_option().is_some_and(|o| o.descending) {
        rows.reverse();
    }
    rows
}

/// A cell as a mark's name: a whole number without separators ("2024"), as the server writes them in `focus`.
pub fn name_text(v: Option<&Value>) -> Option<String> {
    let v = v?;
    if v.is_null() {
        return None;
    }
    match v.as_number() {
        Some(n) if n == n.round() && n.abs() < 1e15 => Some(format!("{}", n as i64)),
        Some(n) => Some(n.to_string()),
        None => Some(words(Some(v), None)),
    }
}

/// How much a mark stands out: all of them fully until the chart is about some (`focus`), then the rest a third.
pub fn emphasis(c: &pb::Chart, name: Option<&str>) -> f32 {
    if c.focus.is_empty() || name.is_some_and(|n| c.focus.iter().any(|f| f == n)) { 1. } else { 0.3 }
}

/// A name's colour: its valence (good news done, bad alert), else the palette's next hue (ChartTheme.scale).
fn scale(p: &Palette, c: &pb::Chart, names: &[String]) -> Vec<Rgba> {
    let cs = colors(p);
    names
        .iter()
        .enumerate()
        .map(|(i, n)| match c.valence.get(n).and_then(|v| v.as_known()) {
            Some(pb::chart::Valence::VALENCE_POSITIVE) => p.done,
            Some(pb::chart::Valence::VALENCE_NEGATIVE) => p.alert,
            _ => cs[i % cs.len()],
        })
        .collect()
}

fn unique(names: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for n in names {
        if !out.contains(&n) {
            out.push(n);
        }
    }
    out
}

#[derive(Clone, Debug, PartialEq)]
pub struct Slice {
    pub name: String,
    pub value: f64,
    pub color: Rgba,
    pub alpha: f32,
}

/// A pie's slices, in order: a row with a name and a size above nothing (PieChart's).
pub fn slices(p: &Palette, c: &pb::Chart) -> Vec<Slice> {
    let enc = c.encoding.as_option();
    let xi = enc.and_then(|e| e.x.as_option()).and_then(|x| col(c, &x.field));
    let yi = enc.and_then(|e| e.y.as_option()).and_then(|y| col(c, &y.field));
    let raw: Vec<(String, f64)> = ordered_rows(c)
        .into_iter()
        .filter_map(|r| Some((name_text(cell(r, xi))?, num(cell(r, yi)).filter(|v| *v > 0.)?)))
        .collect();
    let names = unique(raw.iter().map(|s| s.0.clone()));
    let colors = scale(p, c, &names);
    raw.into_iter()
        .map(|(name, value)| {
            let color = colors[names.iter().position(|n| *n == name).unwrap_or(0)];
            let alpha = emphasis(c, Some(&name));
            Slice { name, value, color, alpha }
        })
        .collect()
}

/// One slice of a donut as a polygon: from `a0` to `a1` (radians clockwise from 12 o'clock), between the inner and outer
/// radius, each side drawn in by `inset` points so slices have a hairline between them (SectorMark's angularInset).
pub fn sector(center: (f32, f32), r: f32, inner: f32, a0: f32, a1: f32, inset: f32) -> Vec<(f32, f32)> {
    let at = |rad: f32, a: f32| (center.0 + rad * a.sin(), center.1 - rad * a.cos());
    let (o0, o1) = (a0 + inset / r.max(1.), a1 - inset / r.max(1.));
    let (i0, i1) = (a0 + inset / inner.max(1.), a1 - inset / inner.max(1.));
    if o1 <= o0 {
        return vec![];
    }
    let steps = (((a1 - a0) / std::f32::consts::TAU) * 96.).ceil().max(2.) as usize;
    let mut pts: Vec<(f32, f32)> = (0..=steps).map(|k| at(r, o0 + (o1 - o0) * k as f32 / steps as f32)).collect();
    if i1 > i0 {
        pts.extend((0..=steps).rev().map(|k| at(inner, i0 + (i1 - i0) * k as f32 / steps as f32)));
    } else {
        pts.push(at(inner, (a0 + a1) / 2.));
    }
    pts
}

fn swatches(items: Vec<(String, Hsla)>, p: &Palette) -> impl IntoElement {
    div().flex().flex_wrap().gap_x_2().typed(TypeStyle::Caption, p).text_color(p.dim).children(items.into_iter().map(|(name, color)| {
        div().flex().items_center().gap_1().child(div().size(rems(0.5)).rounded_full().bg(color)).child(name)
    }))
}

fn pie(p: &Palette, c: &pb::Chart) -> AnyElement {
    let ss = slices(p, c);
    let total: f64 = ss.iter().map(|s| s.value).sum::<f64>().max(f64::MIN_POSITIVE);
    let legend = c.options.as_option().is_some_and(|o| o.legend);
    let mut seen: Vec<String> = vec![];
    let keys: Vec<(String, Hsla)> = ss
        .iter()
        .filter(|s| {
            let fresh = !seen.contains(&s.name);
            seen.push(s.name.clone());
            fresh
        })
        .map(|s| (s.name.clone(), tint(s.color, s.alpha)))
        .collect();
    let marks: Vec<(f32, f32, Hsla)> = {
        let mut a = 0f64;
        ss.iter()
            .map(|s| {
                let a0 = a;
                a += s.value / total;
                ((a0 * std::f64::consts::TAU) as f32, (a * std::f64::consts::TAU) as f32, tint(s.color, s.alpha))
            })
            .collect()
    };
    div()
        .flex()
        .flex_col()
        .gap_1()
        .size_full()
        .child(
            div().relative().flex_1().min_h_0().w_full().child(
                canvas(|b, _, _| b, move |b: Bounds<Pixels>, _: Bounds<Pixels>, window, _| {
                    let (w, h) = (f32::from(b.size.width), f32::from(b.size.height));
                    let r = (w.min(h) / 2. - 1.).max(0.);
                    let center = (f32::from(b.origin.x) + w / 2., f32::from(b.origin.y) + h / 2.);
                    for (a0, a1, color) in &marks {
                        let pts: Vec<_> = sector(center, r, r * 0.55, *a0, *a1, 0.5).into_iter().map(|(x, y)| point(px(x), px(y))).collect();
                        if pts.len() < 3 {
                            continue;
                        }
                        let mut pb = PathBuilder::fill();
                        pb.add_polygon(&pts, true);
                        if let Ok(path) = pb.build() {
                            window.paint_path(path, *color);
                        }
                    }
                })
                .absolute()
                .size_full(),
            ),
        )
        .when(legend, |d| d.child(swatches(keys, p)))
        .into_any_element()
}

/// Where a cell sits along an axis (0 to 1): a number or a time on a scale from its least to its most (a number's
/// taking in nothing, as Swift Charts' does), else a category in the middle of its band.
#[derive(Clone, Debug, PartialEq)]
enum Scale {
    Numbers { lo: f64, hi: f64 },
    Times { lo: f64, hi: f64 },
    Bands(Vec<String>),
}

fn kind_of(ch: &pb::chart::Channel) -> FieldType {
    ch.r#type.as_known().unwrap_or(FieldType::FIELD_TYPE_NOMINAL)
}

fn time_of(v: Option<&Value>) -> Option<f64> {
    let v = v?;
    match v.as_number() {
        // epoch seconds, or milliseconds when it's that large (JSONValue.date)
        Some(n) => Some(if n.abs() > 1e11 { n / 1000. } else { n }),
        None => time(v.as_str()?),
    }
}

impl Scale {
    fn of(ch: &pb::chart::Channel, cells: &[Option<&Value>]) -> Scale {
        let span = |vs: Vec<f64>| (vs.iter().copied().fold(f64::INFINITY, f64::min), vs.iter().copied().fold(f64::NEG_INFINITY, f64::max));
        match kind_of(ch) {
            FieldType::FIELD_TYPE_QUANTITATIVE => {
                let (lo, hi) = span(cells.iter().filter_map(|v| num(*v)).collect());
                Scale::Numbers { lo: lo.min(0.), hi: hi.max(0.) }
            }
            FieldType::FIELD_TYPE_TEMPORAL => {
                let (lo, hi) = span(cells.iter().filter_map(|v| time_of(*v)).collect());
                Scale::Times { lo, hi }
            }
            _ => Scale::Bands(unique(cells.iter().filter_map(|v| name_text(*v)))),
        }
    }

    fn at(&self, v: Option<&Value>) -> Option<f64> {
        let lin = |x: f64, lo: f64, hi: f64| if hi > lo { (x - lo) / (hi - lo) } else { 0.5 };
        match self {
            Scale::Numbers { lo, hi } => num(v).map(|x| lin(x, *lo, *hi)),
            Scale::Times { lo, hi } => time_of(v).map(|x| lin(x, *lo, *hi)),
            Scale::Bands(names) => {
                let n = name_text(v)?;
                names.iter().position(|b| *b == n).map(|i| (i as f64 + 0.5) / names.len() as f64)
            }
        }
    }

    fn ends(&self, ch: &pb::chart::Channel) -> (String, String) {
        let f = ch.format.as_option();
        match self {
            Scale::Numbers { lo, hi } => (number(*lo, f), number(*hi, f)),
            Scale::Times { lo, hi } => (stamp_day(*lo), stamp_day(*hi)),
            Scale::Bands(b) => (b.first().cloned().unwrap_or_default(), b.last().cloned().unwrap_or_default()),
        }
    }
}

/// unix seconds as "1 Nov"
fn stamp_day(secs: f64) -> String {
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    if !secs.is_finite() {
        return String::new();
    }
    // civil from days (Howard Hinnant)
    let z = (secs / 86_400.).floor() as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    format!("{d} {}", MONTHS[(m - 1).clamp(0, 11) as usize])
}

#[derive(Clone, Debug, PartialEq)]
pub struct Dot {
    /// across, 0 to 1
    pub x: f64,
    /// up, 0 to 1
    pub y: f64,
    /// its radius in points: a symbol of 30 + 20√size square points, else 40 (XYChart's symbolSize)
    pub r: f32,
    pub series: usize,
    pub alpha: f32,
}

/// A scatter's dots, its series' names, and its axes' end labels (x's, then y's).
pub fn dots(c: &pb::Chart) -> Option<(Vec<Dot>, Vec<String>, (String, String), (String, String))> {
    let enc = c.encoding.as_option()?;
    let (x, y) = (enc.x.as_option()?, enc.y.as_option()?);
    let (xi, yi) = (col(c, &x.field)?, col(c, &y.field)?);
    let si = enc.series.as_option().and_then(|s| col(c, &s.field));
    let zi = enc.size.as_option().and_then(|s| col(c, &s.field));
    let li = enc.label.as_option().and_then(|l| col(c, &l.field));
    let rows = ordered_rows(c);
    let xs = Scale::of(x, &rows.iter().map(|r| cell(r, Some(xi))).collect::<Vec<_>>());
    let ys = Scale::of(y, &rows.iter().map(|r| cell(r, Some(yi))).collect::<Vec<_>>());
    let series = unique(rows.iter().filter_map(|r| si.and_then(|_| name_text(cell(r, si)))));
    let dots = rows
        .iter()
        .filter_map(|r| {
            let (px_, py_) = (xs.at(cell(r, Some(xi)))?, ys.at(cell(r, Some(yi)))?);
            let area = num(cell(r, zi)).map_or(40., |s| 30. + 20. * s.max(0.).sqrt()) as f32;
            let s = name_text(cell(r, si));
            let name = name_text(cell(r, li)).or_else(|| s.clone()).or_else(|| name_text(cell(r, Some(xi))));
            Some(Dot {
                x: px_,
                y: py_,
                r: (area / std::f32::consts::PI).sqrt(),
                series: s.and_then(|s| series.iter().position(|n| *n == s)).unwrap_or(0),
                alpha: emphasis(c, name.as_deref()),
            })
        })
        .collect();
    Some((dots, series, xs.ends(x), ys.ends(y)))
}

fn scatter(p: &Palette, c: &pb::Chart) -> AnyElement {
    let Some((dots, series, (x0, x1), (_, y1))) = dots(c) else { return table(p, c) };
    let colors: Vec<Hsla> = if series.is_empty() { vec![Hsla::from(colors(p)[0])] } else { scale(p, c, &series).into_iter().map(Hsla::from).collect() };
    let legend = c.options.as_option().is_some_and(|o| o.legend) && !series.is_empty();
    let keys: Vec<(String, Hsla)> = series.iter().cloned().zip(colors.iter().copied()).collect();
    let grid_color = tint(p.text, 0.08);
    div()
        .flex()
        .flex_col()
        .gap_1()
        .size_full()
        .child(div().typed(TypeStyle::Caption, p).text_color(p.dim).child(y1))
        .child(
            div().relative().flex_1().min_h_0().w_full().child(
                canvas(|b, _, _| b, move |b: Bounds<Pixels>, _: Bounds<Pixels>, window, _| {
                    let (w, h) = (f32::from(b.size.width), f32::from(b.size.height));
                    for k in 0..=3 {
                        let y = b.origin.y + px(h * k as f32 / 3.);
                        let mut gl = PathBuilder::stroke(px(1.));
                        gl.move_to(point(b.origin.x, y));
                        gl.line_to(point(b.origin.x + px(w), y));
                        if let Ok(path) = gl.build() {
                            window.paint_path(path, grid_color);
                        }
                    }
                    for d in &dots {
                        let (cx, cy) = (f32::from(b.origin.x) + d.x as f32 * w, f32::from(b.origin.y) + h - d.y as f32 * h);
                        let mut color = colors[d.series % colors.len()];
                        color.a *= d.alpha;
                        let r = Bounds::new(point(px(cx - d.r), px(cy - d.r)), gpui::size(px(d.r * 2.), px(d.r * 2.)));
                        window.paint_quad(gpui::quad(r, px(d.r), color, px(0.), color, gpui::BorderStyle::Solid));
                    }
                })
                .absolute()
                .size_full(),
            ),
        )
        .child(div().flex().justify_between().typed(TypeStyle::Caption, p).text_color(p.dim).child(x0).child(x1))
        .when(legend, |d| d.child(swatches(keys, p)))
        .into_any_element()
}

/// A heatmap's columns (x) and rows (y) in the order they came, each cell's (column, row, quantity), and the least
/// and most of those.
#[derive(Clone, Debug, PartialEq)]
pub struct Heat {
    pub xs: Vec<String>,
    pub ys: Vec<String>,
    pub cells: Vec<(usize, usize, f64)>,
    pub lo: f64,
    pub hi: f64,
}

/// HeatmapChart's cells: a row with an x, a y and a number in `size`.
pub fn heat(c: &pb::Chart) -> Option<Heat> {
    let enc = c.encoding.as_option()?;
    let (x, y, z) = (enc.x.as_option()?, enc.y.as_option()?, enc.size.as_option()?);
    let (xi, yi, zi) = (col(c, &x.field)?, col(c, &y.field)?, col(c, &z.field)?);
    let label = |v: Option<&Value>, ch: &pb::chart::Channel| -> Option<String> {
        let v = v.filter(|v| !v.is_null())?;
        Some(if kind_of(ch) == FieldType::FIELD_TYPE_TEMPORAL { day_label(&words(Some(v), None)) } else { words(Some(v), ch.format.as_option()) })
    };
    let mut h = Heat { xs: vec![], ys: vec![], cells: vec![], lo: f64::INFINITY, hi: f64::NEG_INFINITY };
    for r in ordered_rows(c) {
        let (Some(xl), Some(yl), Some(v)) = (label(cell(r, Some(xi)), x), label(cell(r, Some(yi)), y), num(cell(r, Some(zi)))) else { continue };
        let a = h.xs.iter().position(|s| *s == xl).unwrap_or_else(|| {
            h.xs.push(xl);
            h.xs.len() - 1
        });
        let b = h.ys.iter().position(|s| *s == yl).unwrap_or_else(|| {
            h.ys.push(yl);
            h.ys.len() - 1
        });
        h.cells.push((a, b, v));
        h.lo = h.lo.min(v);
        h.hi = h.hi.max(v);
    }
    Some(h)
}

fn mix(a: Hsla, b: Hsla, t: f32) -> Hsla {
    let (a, b) = (Rgba::from(a), Rgba::from(b));
    let l = |x: f32, y: f32| x + (y - x) * t;
    Hsla::from(Rgba { r: l(a.r, b.r), g: l(a.g, b.g), b: l(a.b, b.b), a: l(a.a, b.a) })
}

/// A quantity's colour, `t` its place from the least (0) to the most (1): the accent from faint to full, or for a
/// diverging palette the accent, through a faint grey, to the alert colour (HeatmapChart's gradient).
pub fn heat_color(p: &Palette, diverging: bool, t: f32) -> Hsla {
    let t = t.clamp(0., 1.);
    if diverging {
        let mid = tint(p.dim, 0.15);
        if t < 0.5 { mix(tint(p.accent, 1.), mid, t * 2.) } else { mix(mid, tint(p.alert, 1.), t * 2. - 1.) }
    } else {
        mix(tint(p.accent, 0.12), tint(p.accent, 1.), t)
    }
}

fn heatmap(p: &Palette, c: &pb::Chart) -> AnyElement {
    let Some(h) = heat(c) else { return table(p, c) };
    let diverging = c.palette.as_known() == Some(pb::chart::Palette::PALETTE_DIVERGING);
    let legend = c.options.as_option().is_some_and(|o| o.legend);
    let fmt = c.encoding.as_option().and_then(|e| e.size.as_option()).and_then(|z| z.format.as_option());
    let t = |v: f64| if h.hi > h.lo { ((v - h.lo) / (h.hi - h.lo)) as f32 } else { 1. };
    let mut grid: Vec<Vec<Option<f64>>> = vec![vec![None; h.xs.len()]; h.ys.len()];
    for (a, b, v) in &h.cells {
        grid[*b][*a] = Some(grid[*b][*a].unwrap_or(0.) + v);
    }
    let empty = tint(p.text, 0.0);
    let label_w = rems(5.);
    div()
        .flex()
        .flex_col()
        .gap_1()
        .size_full()
        .typed(TypeStyle::Caption, p)
        .text_color(p.dim)
        .child(div().flex().flex_col().flex_1().min_h_0().children(grid.into_iter().enumerate().map(|(b, row)| {
            div()
                .flex()
                .flex_1()
                .min_h_0()
                .items_center()
                .child(div().w(label_w).flex_none().truncate().pr_1().child(h.ys[b].clone()))
                .child(div().flex().flex_1().h_full().children(row.into_iter().map(|v| {
                    div()
                        .flex_1()
                        .h_full()
                        .p(px(1.))
                        .child(div().size_full().rounded_sm().bg(v.map_or(empty, |v| heat_color(p, diverging, t(v)))))
                })))
        })))
        .child(
            div()
                .flex()
                .child(div().w(label_w).flex_none())
                .child(div().flex().flex_1().children(h.xs.iter().map(|x| div().flex_1().flex().justify_center().truncate().child(x.clone())))),
        )
        .when(legend && h.lo.is_finite(), |d| {
            d.child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(number(h.lo, fmt))
                    .child(div().flex().w(rems(6.)).h(rems(0.5)).children((0..8).map(|k| div().flex_1().h_full().bg(heat_color(p, diverging, k as f32 / 7.)))))
                    .child(number(h.hi, fmt)),
            )
        })
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fmt(json: &str) -> pb::chart::NumberFormat {
        serde_json::from_str(json).unwrap()
    }

    fn chart(v: serde_json::Value) -> pb::Chart {
        serde_json::from_value(v).unwrap()
    }

    fn pal() -> Palette {
        next_theme::theme::all().remove(0)
    }

    fn pie_chart() -> pb::Chart {
        pie_with(serde_json::json!({"legend": true}))
    }

    fn pie_with(options: serde_json::Value) -> pb::Chart {
        chart(serde_json::json!({
            "type": "TYPE_PIE",
            "data": {"columns": ["model", "tokens"], "rows": [["opus", 60], ["sonnet", 30], ["haiku", 0], [2024, 10], [null, 5]]},
            "encoding": {"x": {"field": "model", "type": "FIELD_TYPE_NOMINAL"}, "y": {"field": "tokens", "type": "FIELD_TYPE_QUANTITATIVE"}},
            "options": options,
            "valence": {"sonnet": "VALENCE_NEGATIVE"},
            "focus": ["opus", "2024"]
        }))
    }

    /// An area's bands (VEL-116, as Swift's AreaMark stacks them): one series from nothing up to its value; several
    /// stacked, each on the one before; normalized, as shares of each day's whole; side by side, each from nothing.
    #[test]
    fn an_areas_bands_sit_on_nothing_or_stack_as_swifts_do() {
        let g = Grid {
            xs: vec!["Mon".into(), "Tue".into()],
            series: vec!["air".into(), "m4".into()],
            values: vec![vec![2., 6.], vec![4., 4.]],
            present: vec![vec![true, true], vec![true, true]],
        };
        let ts = [0., 1.];
        let (max, side) = bands(&g, &ts, false, false);
        assert_eq!(max, 6.);
        assert_eq!(side[1], vec![vec![(0., 0., 1.), (1., 0., 4. / 6.)]], "each from nothing");
        let (max, stacked) = bands(&g, &ts, true, false);
        assert_eq!(max, 8.);
        assert_eq!(stacked[0], vec![vec![(0., 0., 0.25), (1., 0., 0.5)]]);
        assert_eq!(stacked[1], vec![vec![(0., 0.25, 1.), (1., 0.5, 1.)]], "on the series before");
        let (max, shares) = bands(&g, &ts, true, true);
        assert_eq!(max, 1.);
        assert_eq!(shares[1], vec![vec![(0., 0.25, 1.), (1., 0.5, 1.)]], "shares of each day's whole");
        let one = Grid { xs: g.xs.clone(), series: vec![String::new()], values: vec![vec![3.], vec![6.]], present: vec![vec![true], vec![true]] };
        assert_eq!(bands(&one, &ts, false, false).1, vec![vec![vec![(0., 0., 0.5), (1., 0., 1.)]]]);
    }

    #[test]
    fn pie_scatter_and_heatmap_get_their_own_drawings_and_no_rows_says_no_data() {
        assert_eq!(form(&pie_chart()), Form::Pie);
        let xy = |t: &str, z: bool| {
            let mut enc = serde_json::json!({"x": {"field": "a", "type": "FIELD_TYPE_QUANTITATIVE"}, "y": {"field": "b", "type": "FIELD_TYPE_QUANTITATIVE"}});
            if z {
                enc["size"] = serde_json::json!({"field": "c", "type": "FIELD_TYPE_QUANTITATIVE"});
            }
            chart(serde_json::json!({"type": t, "data": {"columns": ["a", "b", "c"], "rows": [[1, 2, 3]]}, "encoding": enc}))
        };
        assert_eq!(form(&xy("TYPE_SCATTER", false)), Form::Scatter);
        assert_eq!(form(&xy("TYPE_HEATMAP", true)), Form::Heatmap);
        assert_eq!(form(&xy("TYPE_HEATMAP", false)), Form::Table, "a heatmap with no quantity is its table");
        let empty = |t: &str| chart(serde_json::json!({"type": t, "data": {"columns": ["a", "b"], "rows": []}}));
        for t in ["TYPE_PIE", "TYPE_HEATMAP", "TYPE_LINE", "TYPE_AREA", "TYPE_BAR", "TYPE_SCATTER"] {
            assert_eq!(form(&empty(t)), Form::NoData, "{t}");
        }
        assert_eq!(form(&empty("TYPE_TABLE")), Form::Table, "a table with no rows is still a table");
        assert_eq!(form(&empty("TYPE_STAT")), Form::Stat);
        let no_channels = chart(serde_json::json!({"type": "TYPE_PIE", "data": {"columns": ["a"], "rows": [[1]]}}));
        assert_eq!(form(&no_channels), Form::Table, "a pie without x and y is its table");
    }

    #[test]
    fn a_pie_s_slices_are_its_rows_above_nothing_coloured_by_valence_and_dimmed_out_of_focus() {
        let p = pal();
        let ss = slices(&p, &pie_chart());
        let names: Vec<&str> = ss.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["opus", "sonnet", "2024"], "nothing and no name are left out; 2024 is written without a comma");
        assert_eq!(ss[0].color, colors(&p)[0]);
        assert_eq!(ss[1].color, p.alert, "bad news is the alert colour");
        assert_eq!(ss[2].color, colors(&p)[2], "the third name takes the third hue");
        assert_eq!(ss.iter().map(|s| s.alpha).collect::<Vec<_>>(), [1., 0.3, 1.], "out of focus is a third");
        // sorted by size, smallest first unless descending
        let c = pie_with(serde_json::json!({"sortedBy": "tokens", "descending": true}));
        assert_eq!(slices(&p, &c).iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["opus", "sonnet", "2024"]);
        let c = pie_with(serde_json::json!({"sortedBy": "tokens"}));
        assert_eq!(slices(&p, &c).iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["2024", "sonnet", "opus"]);
    }

    #[test]
    fn a_sector_starts_at_twelve_and_goes_clockwise_with_a_hairline_each_side() {
        let quarter = sector((0., 0.), 100., 55., 0., std::f32::consts::FRAC_PI_2, 0.5);
        let (first, last_outer) = (quarter[0], quarter[quarter.len() / 2 - 1]);
        assert!(first.0 > 0. && first.0 < 1. && (first.1 + 100.).abs() < 0.01, "just right of 12 o'clock: {first:?}");
        assert!((last_outer.0 - 100.).abs() < 0.01 && last_outer.1 < 0. && last_outer.1 > -1., "just above 3 o'clock: {last_outer:?}");
        let inner = quarter[quarter.len() / 2];
        assert!(((inner.0 * inner.0 + inner.1 * inner.1).sqrt() - 55.).abs() < 0.01, "then back along the inner edge");
        assert!(sector((0., 0.), 100., 55., 0., 0.005, 0.5).is_empty(), "a sliver thinner than its hairlines draws nothing");
    }

    #[test]
    fn a_scatter_s_dots_sit_on_scales_that_take_in_nothing_and_grow_with_size() {
        let c = chart(serde_json::json!({
            "type": "TYPE_SCATTER",
            "data": {"columns": ["cost", "secs", "agent", "calls"], "rows": [[2, 10, "cairn", 4], [4, 30, "loupe", null], [null, 5, "x", 1]]},
            "encoding": {
                "x": {"field": "cost", "type": "FIELD_TYPE_QUANTITATIVE"}, "y": {"field": "secs", "type": "FIELD_TYPE_QUANTITATIVE"},
                "series": {"field": "agent", "type": "FIELD_TYPE_NOMINAL"}, "size": {"field": "calls", "type": "FIELD_TYPE_QUANTITATIVE"}},
            "options": {"legend": true}
        }));
        let (ds, series, xe, ye) = dots(&c).unwrap();
        assert_eq!(ds.len(), 2, "a row with no x isn't drawn");
        assert_eq!((ds[0].x, ds[1].x), (0.5, 1.), "x from 0 to 4");
        assert!((ds[0].y - 1. / 3.).abs() < 1e-9 && ds[1].y == 1., "y from 0 to 30");
        let area = |r: f32| std::f32::consts::PI * r * r;
        assert!((area(ds[0].r) - 70.).abs() < 0.01, "30 + 20√4 square points");
        assert!((area(ds[1].r) - 40.).abs() < 0.01, "no size: 40");
        assert_eq!(series, ["cairn", "loupe", "x"]);
        assert_eq!((ds[0].series, ds[1].series), (0, 1));
        assert_eq!(xe, ("0".to_string(), "4".to_string()));
        assert_eq!(ye.1, "30");
        // a category's dot sits in the middle of its band; a time on a scale from its first to its last
        let c = chart(serde_json::json!({
            "type": "TYPE_SCATTER",
            "data": {"columns": ["day", "who"], "rows": [["2026-11-01", "a"], ["2026-11-03", "b"], ["2026-11-02", "a"]]},
            "encoding": {"x": {"field": "day", "type": "FIELD_TYPE_TEMPORAL"}, "y": {"field": "who", "type": "FIELD_TYPE_NOMINAL"}}
        }));
        let (ds, _, xe, _) = dots(&c).unwrap();
        assert_eq!(ds.iter().map(|d| d.x).collect::<Vec<_>>(), [0., 1., 0.5]);
        assert_eq!(ds.iter().map(|d| d.y).collect::<Vec<_>>(), [0.25, 0.75, 0.25]);
        assert_eq!(xe, ("1 Nov".to_string(), "3 Nov".to_string()));
    }

    #[test]
    fn a_heatmap_s_cells_and_their_colours_from_faint_to_full_or_through_grey() {
        let c = chart(serde_json::json!({
            "type": "TYPE_HEATMAP",
            "data": {"columns": ["day", "hour", "runs"], "rows": [["2026-11-01", "09", 2], ["2026-11-01", "10", 6], ["2026-11-02", "09", 4], ["2026-11-02", null, 9], ["2026-11-02", "10", null]]},
            "encoding": {
                "x": {"field": "day", "type": "FIELD_TYPE_TEMPORAL"}, "y": {"field": "hour", "type": "FIELD_TYPE_ORDINAL"},
                "size": {"field": "runs", "type": "FIELD_TYPE_QUANTITATIVE"}}
        }));
        let h = heat(&c).unwrap();
        assert_eq!(h.xs, ["1 Nov", "2 Nov"]);
        assert_eq!(h.ys, ["09", "10"]);
        assert_eq!(h.cells, [(0, 0, 2.), (0, 1, 6.), (1, 0, 4.)], "a cell with no y or no quantity isn't one");
        assert_eq!((h.lo, h.hi), (2., 6.));
        let p = pal();
        let (faint, full) = (heat_color(&p, false, 0.), heat_color(&p, false, 1.));
        assert!((faint.a - Hsla::from(p.accent).a * 0.12).abs() < 0.01 && (full.a - Hsla::from(p.accent).a).abs() < 0.01);
        assert_eq!(Rgba::from(heat_color(&p, true, 0.)), Rgba::from(Hsla::from(p.accent)), "diverging starts at the accent");
        assert_eq!(Rgba::from(heat_color(&p, true, 1.)), Rgba::from(Hsla::from(p.alert)), "and ends at the alert colour");
        assert!((heat_color(&p, true, 0.5).a - Hsla::from(p.dim).a * 0.15).abs() < 0.01, "through a faint grey");
    }

    #[gpui::test]
    fn each_new_form_draws_in_a_window(cx: &mut gpui::TestAppContext) {
        struct Charts(Vec<pb::Chart>);
        impl gpui::Render for Charts {
            fn render(&mut self, _: &mut gpui::Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
                let p = next_theme::palette(cx).clone();
                div().flex().flex_col().size_full().children(self.0.iter().map(|c| div().h(rems(height(c))).w_full().child(draw(&p, c))))
            }
        }
        cx.update(|cx| next_theme::install(cx, "dark"));
        let scatter = chart(serde_json::json!({"type": "TYPE_SCATTER", "data": {"columns": ["a", "b"], "rows": [[1, 2], [3, 4]]},
            "encoding": {"x": {"field": "a", "type": "FIELD_TYPE_QUANTITATIVE"}, "y": {"field": "b", "type": "FIELD_TYPE_QUANTITATIVE"}}}));
        let heatmap = chart(serde_json::json!({"type": "TYPE_HEATMAP", "palette": "PALETTE_DIVERGING", "options": {"legend": true},
            "data": {"columns": ["a", "b", "c"], "rows": [["x", "y", 1], ["x", "z", 3]]},
            "encoding": {"x": {"field": "a"}, "y": {"field": "b"}, "size": {"field": "c", "type": "FIELD_TYPE_QUANTITATIVE"}}}));
        let none = chart(serde_json::json!({"type": "TYPE_PIE", "data": {"columns": [], "rows": []}}));
        let charts = vec![pie_chart(), scatter, heatmap, none];
        assert_eq!(charts.iter().map(form).collect::<Vec<_>>(), [Form::Pie, Form::Scatter, Form::Heatmap, Form::NoData]);
        let (_, vcx) = cx.add_window_view(|_, _| Charts(charts));
        vcx.run_until_parked();
        vcx.update(|w, cx| {
            w.refresh();
            w.draw(cx).clear();
        });
    }

    #[test]
    fn numbers_as_their_format_says() {
        let compact = fmt(r#"{"style":"STYLE_DECIMAL","notation":"NOTATION_COMPACT","maximumFractionDigits":1}"#);
        assert_eq!(number(60_498_923., Some(&compact)), "60.5M");
        assert_eq!(number(26_575_585_501., Some(&compact)), "26.6B");
        assert_eq!(number(105_792., Some(&compact)), "105.8k");
        assert_eq!(number(512., Some(&compact)), "512");
        let usd = fmt(r#"{"style":"STYLE_CURRENCY","currency":"USD","notation":"NOTATION_STANDARD","maximumFractionDigits":0}"#);
        assert_eq!(number(8_888.638, Some(&usd)), "$8,889");
        let hours = fmt(r#"{"notation":"NOTATION_STANDARD","maximumFractionDigits":1,"unit":"h"}"#);
        assert_eq!(number(453.8218, Some(&hours)), "453.8 h");
        assert_eq!(number(0.81, Some(&fmt(r#"{"style":"STYLE_PERCENT"}"#))), "81%");
        assert_eq!(number(10_592., None), "10,592");
        assert_eq!(number(31.6, None), "31.6");
    }

    #[test]
    fn times_and_days() {
        assert_eq!(time("1970-01-02"), Some(86_400.));
        assert_eq!(time("2026-10-31T23:45:00+00:00"), time("2026-11-01T07:45:00+08:00"));
        assert_eq!(time("2026-10-26T07:33:20Z"), Some(1_793_000_000.));
        assert_eq!(day_label("2026-11-01"), "1 Nov");
        assert_eq!(day_label("@cairn"), "@cairn");
    }

    #[test]
    fn every_fixture_panel_gets_a_drawing() {
        let t = next_board::fixture().borrow().telemetry(7, "agent").unwrap();
        let forms: Vec<(String, Form)> = t.panels.iter().map(|p| (p.panel.clone(), form(&p.chart))).collect();
        let of = |name: &str| forms.iter().find(|f| f.0 == name).unwrap().1;
        assert_eq!(of("tokens"), Form::Stat);
        assert_eq!(of("machines"), Form::Table);
        assert_eq!(of("tokens_by_day"), Form::Columns);
        assert_eq!(of("cpu"), Form::Lines);
        assert_eq!(of("who_to_whom"), Form::Ranking);
        let g = grid(&t.panels.iter().find(|p| p.panel == "tokens_by_day").unwrap().chart).unwrap();
        assert_eq!(g.xs.len(), 7);
        assert!(g.series.contains(&"@cairn".to_string()));
        // a machine that wasn't seen at a time has no point there
        let cpu = grid(&t.panels.iter().find(|p| p.panel == "gpu").unwrap().chart).unwrap();
        let nixos = cpu.series.iter().position(|s| s == "nixos");
        assert!(nixos.is_none_or(|k| cpu.present.iter().any(|row| !row[k])));
        assert!(summary(&t.panels[0].chart, 3).contains("output tokens"));
    }
}
