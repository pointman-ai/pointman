//! A telemetry panel's chart drawn by hand: a stat, a table, bars (a ranking across, or days up, stacked or side by
//! side), lines; anything else as its table, the fallback every renderer draws. The SwiftUI app's ChartView does this
//! for posts' charts as well; this crate's is the telemetry board's, to be folded in with next-posts' at merge.

use gpui::{AnyElement, Bounds, FontWeight, Hsla, IntoElement, PathBuilder, Pixels, Rgba, canvas, div, point, prelude::*, px, relative, rems};
use next_board::pb;
use next_theme::Palette;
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
}

pub fn form(c: &pb::Chart) -> Form {
    let enc = c.encoding.as_option();
    let y_nominal = enc.and_then(|e| e.y.as_option()).is_some_and(|y| matches!(y.r#type.as_known(), Some(FieldType::FIELD_TYPE_NOMINAL) | Some(FieldType::FIELD_TYPE_ORDINAL)));
    match c.r#type.as_known() {
        Some(Type::TYPE_STAT) => Form::Stat,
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
        Form::Stat => 5.,
        Form::Table => rows.max(2) as f32 * 1.6 + 1.8,
        Form::Ranking => rows.max(3) as f32 * 1.5 + 0.5,
        Form::Columns | Form::Lines => 10.,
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

/// The categorical colours: the theme's own first.
pub fn colors(p: &Palette) -> Vec<Rgba> {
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
        .children(label.map(|l| div().text_xs().text_color(p.dim).truncate().child(l)))
        .when(!beneath.is_empty(), |d| d.child(div().text_xs().text_color(p.dim).truncate().child(beneath.join(" · "))))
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
        .text_xs()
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
        .text_xs()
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
    div().flex().flex_wrap().gap_x_2().text_xs().text_color(p.dim).children(series.iter().enumerate().filter(|(_, s)| !s.is_empty()).map(move |(k, s)| {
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
        .child(div().text_xs().text_color(p.dim).child(number(max, fmt)))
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
        .child(div().flex().gap_1().text_xs().text_color(p.dim).children(g.xs.iter().map(|x| {
            div().flex_1().flex().justify_center().truncate().child(if temporal { day_label(x) } else { x.clone() })
        })))
        .when(g.series.len() > 1, |d| d.child(legend(p, &g.series)))
        .into_any_element()
}

fn lines(p: &Palette, c: &pb::Chart) -> AnyElement {
    let Some(g) = grid(c) else { return table(p, c) };
    let ts: Vec<f64> = g.xs.iter().enumerate().map(|(i, x)| time(x).unwrap_or(i as f64)).collect();
    let (t0, t1) = (ts.iter().copied().fold(f64::INFINITY, f64::min), ts.iter().copied().fold(f64::NEG_INFINITY, f64::max));
    let max = g.values.iter().flatten().copied().fold(0., f64::max).max(f64::MIN_POSITIVE);
    let fmt = c.encoding.as_option().and_then(|e| e.y.as_option()).and_then(|y| y.format.as_option());
    let cs: Vec<Hsla> = colors(p).into_iter().map(Hsla::from).collect();
    let grid_color = tint(p.text, 0.08);
    // each series' points, in x order; a series missing at an x leaves a gap there
    let mut order: Vec<usize> = (0..ts.len()).collect();
    order.sort_by(|a, b| ts[*a].total_cmp(&ts[*b]));
    // each series as runs of points it has, so a stretch it's missing from is a gap, not a drop to nothing
    let series: Vec<Vec<Vec<(f64, f64)>>> = (0..g.series.len())
        .map(|k| {
            let mut runs: Vec<Vec<(f64, f64)>> = vec![vec![]];
            for i in &order {
                if g.present[*i][k] {
                    runs.last_mut().unwrap().push(((ts[*i] - t0) / (t1 - t0).max(1.), g.values[*i][k] / max));
                } else if !runs.last().unwrap().is_empty() {
                    runs.push(vec![]);
                }
            }
            runs
        })
        .collect();
    let first = g.xs.iter().zip(&ts).min_by(|a, b| a.1.total_cmp(b.1)).map(|x| day_label(x.0)).unwrap_or_default();
    let last = g.xs.iter().zip(&ts).max_by(|a, b| a.1.total_cmp(b.1)).map(|x| day_label(x.0)).unwrap_or_default();
    div()
        .flex()
        .flex_col()
        .gap_1()
        .size_full()
        .child(div().text_xs().text_color(p.dim).child(number(max, fmt)))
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
                        for pts in runs.iter().filter(|r| r.len() >= 2) {
                            let mut pb = PathBuilder::stroke(px(1.5));
                            pb.move_to(at(pts[0].0, pts[0].1));
                            for (x, y) in &pts[1..] {
                                pb.line_to(at(*x, *y));
                            }
                            if let Ok(path) = pb.build() {
                                window.paint_path(path, cs[k % cs.len()]);
                            }
                        }
                    }
                })
                .absolute()
                .size_full(),
            ),
        )
        .child(div().flex().justify_between().text_xs().text_color(p.dim).child(first).child(last))
        .when(g.series.len() > 1, |d| d.child(legend(p, &g.series)))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fmt(json: &str) -> pb::chart::NumberFormat {
        serde_json::from_str(json).unwrap()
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
