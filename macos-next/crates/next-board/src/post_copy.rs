//! What a post's menu copies besides its text (VEL-101), as the Mac app's PostMenuItems does: Copy Table(s), its tables
//! as rows of tab-separated cells with a blank line between them (PostTables.swift's `PostSegments.tsv`), and Copy Data
//! as CSV, its chart's columns and rows as the chart holds them (ChartWindow.swift's `ChartSpec.csv`).
//!
//! A post's tables are its table charts and the markdown tables in its words, in the order it shows them. Plain data,
//! tested alone.

use serde_json::Value;

use crate::{Post, pb};
use pb::__buffa::oneof::block::Family;

/// Swift's words for what Copy Table(s) did
pub const COPIED_TABLE: &str = "Copied the table";
pub const COPIED_TABLES: &str = "Copied the tables";

/// A chart's rows as JSON values (its cells: text, numbers, times).
fn rows(c: &pb::Chart) -> (Vec<String>, Vec<Vec<Value>>) {
    let Some(d) = c.data.as_option() else { return (vec![], vec![]) };
    let rows = serde_json::to_value(&d.rows).ok().and_then(|v| v.as_array().cloned()).unwrap_or_default();
    (d.columns.clone(), rows.iter().map(|r| r.as_array().cloned().unwrap_or_default()).collect())
}

/// One cell as the spec holds it: text as itself, a whole number without its point, nothing for null, JSON for the
/// rest (Swift's `csv`'s `cell`).
fn raw(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => match n.as_f64() {
            Some(f) if f == f.trunc() && f.abs() < 1e15 => format!("{}", f as i64),
            Some(f) => format!("{f}"),
            None => n.to_string(),
        },
        Value::Bool(b) => b.to_string(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// A chart's data as CSV: its columns, then every row; a cell with a comma, a quote or a new line in quotes.
pub fn chart_csv(c: &pb::Chart) -> String {
    let quote = |s: String| if s.contains([',', '"', '\n']) { format!("\"{}\"", s.replace('"', "\"\"")) } else { s };
    let (columns, rows) = rows(c);
    let mut lines = vec![columns.into_iter().map(quote).collect::<Vec<_>>().join(",")];
    lines.extend(rows.iter().map(|r| r.iter().map(|v| quote(raw(v))).collect::<Vec<_>>().join(",")));
    lines.join("\n") + "\n"
}

/// The post's chart, for Copy Data as CSV: its first.
pub fn chart_of(post: &Post) -> Option<&pb::Chart> {
    post.blocks.iter().find_map(|b| match &b.family {
        Some(Family::Chart(c)) => {
            let c: &pb::Chart = c;
            Some(c)
        }
        _ => None,
    })
}

/// A cell on one line: a tab or a new line inside it is a space (PostTables.swift's `tsv`).
fn flat(s: &str) -> String {
    s.replace(['\t', '\n'], " ")
}

/// A table's rows, header first, as tab-separated lines.
fn tsv(header: &[String], rows: &[Vec<String>]) -> String {
    std::iter::once(header).chain(rows.iter().map(Vec::as_slice)).map(|r| r.iter().map(|c| flat(c)).collect::<Vec<_>>().join("\t")).collect::<Vec<_>>().join("\n")
}

/// The post's tables, each as tab-separated rows: its table charts and the markdown tables in its words, in order.
pub fn tables(post: &Post) -> Vec<String> {
    let mut out = vec![];
    for b in &post.blocks {
        match &b.family {
            Some(Family::Chart(c)) if c.r#type.to_i32() == 1 => {
                let (columns, rows) = rows(c);
                out.push(tsv(&columns, &rows.iter().map(|r| r.iter().map(raw).collect()).collect::<Vec<_>>()));
            }
            Some(Family::Text(t)) => out.extend(markdown_tables(&t.markdown).iter().map(|(h, r)| tsv(h, r))),
            _ => {}
        }
    }
    out
}

/// What Copy Table(s) puts on the clipboard, and what the status line says; None: no tables.
pub fn copy_tables(post: &Post) -> Option<(String, &'static str)> {
    let t = tables(post);
    let said = if t.len() == 1 { COPIED_TABLE } else { COPIED_TABLES };
    (!t.is_empty()).then(|| (t.join("\n\n"), said))
}

/// The menu item's words: Copy Table, or Copy Tables for more than one.
pub fn copy_tables_title(n: usize) -> &'static str {
    if n == 1 { "Copy Table" } else { "Copy Tables" }
}

/// How a column's cells line up: its delimiter's colons (`:--`, `:-:`, `--:`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    Leading,
    Center,
    Trailing,
}

/// A markdown row's cells, as written: between its pipes, `\|` kept as a pipe, each trimmed (PostSegments.cells).
pub fn table_cells(line: &str) -> Vec<String> {
    let s = line.trim();
    let s = s.strip_prefix('|').unwrap_or(s);
    let s = s.strip_suffix('|').filter(|r| !r.ends_with('\\')).unwrap_or(s);
    let mut out = vec![String::new()];
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' if chars.peek() == Some(&'|') => {
                out.last_mut().unwrap().push('|');
                chars.next();
            }
            '|' => out.push(String::new()),
            c => out.last_mut().unwrap().push(c),
        }
    }
    out.iter().map(|c| c.trim().to_string()).collect()
}

/// A cell's words without markdown's marks: bold, italic, code, strike, and a link's words for the link.
fn plain(s: &str) -> String {
    let mut t = s.to_string();
    // [words](url) → words
    while let Some(open) = t.find('[') {
        let Some(close) = t[open..].find("](").map(|i| open + i) else { break };
        let Some(end) = t[close..].find(')').map(|i| close + i) else { break };
        t = format!("{}{}{}", &t[..open], &t[open + 1..close], &t[end + 1..]);
    }
    for mark in ["**", "__", "~~", "`"] {
        t = t.replace(mark, "");
    }
    t
}

/// The row under a table's header (`|---|:--:|--:|`): each column's alignment, or None if it isn't one
/// (PostSegments.delimiters).
fn aligns(line: &str) -> Option<Vec<Align>> {
    let s = line.trim();
    if !s.contains('|') || !s.contains('-') {
        return None;
    }
    let one = |c: &str| {
        let dashes = c.trim_matches(':');
        (!dashes.is_empty() && dashes.chars().all(|d| d == '-')).then(|| match (c.starts_with(':'), c.ends_with(':')) {
            (true, true) => Align::Center,
            (false, true) => Align::Trailing,
            _ => Align::Leading,
        })
    };
    table_cells(s).iter().map(|c| one(c)).collect()
}

/// A table's start, as the Mac app finds one (PostSegments.split): `line` has a pipe, and `next` is a delimiter row
/// with as many cells. Its header's cells, as written, and its columns' alignments.
pub fn table_head(line: &str, next: &str) -> Option<(Vec<String>, Vec<Align>)> {
    let align = line.contains('|').then(|| aligns(next)).flatten()?;
    let header = table_cells(line);
    (header.len() == align.len()).then_some((header, align))
}

/// A row of a table whose header has `n` cells: its first `n`, filled to `n`; None: the table has ended (a blank line,
/// or one with no pipe).
pub fn table_row(line: &str, n: usize) -> Option<Vec<String>> {
    let s = line.trim();
    if s.is_empty() || !s.contains('|') {
        return None;
    }
    let mut c = table_cells(s);
    c.resize(n, String::new());
    Some(c)
}

/// The tables in some markdown, their cells' marks off: a row of cells, a delimiter row under it, then its rows to the
/// first blank line or line with no pipe; none inside fenced code.
pub fn markdown_tables(md: &str) -> Vec<(Vec<String>, Vec<Vec<String>>)> {
    let lines: Vec<&str> = md.lines().collect();
    let mut out = vec![];
    let (mut i, mut fence) = (0, None::<&str>);
    let plain_row = |r: Vec<String>| r.iter().map(|c| plain(c)).collect::<Vec<_>>();
    while i < lines.len() {
        let l = lines[i].trim_start();
        if let Some(f) = fence {
            if l.starts_with(f) {
                fence = None;
            }
            i += 1;
            continue;
        }
        if l.starts_with("```") || l.starts_with("~~~") {
            fence = Some(&l[..3]);
            i += 1;
            continue;
        }
        if let Some((header, _)) = lines.get(i + 1).and_then(|n| table_head(l, n)) {
            let mut body = vec![];
            i += 2;
            while let Some(r) = lines.get(i).and_then(|l| table_row(l, header.len())) {
                body.push(plain_row(r));
                i += 1;
            }
            out.push((plain_row(header), body));
            continue;
        }
        i += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::from;
    use serde_json::json;

    fn post(blocks: Value) -> Post {
        from(json!({"id": "post_1", "blocks": blocks}))
    }

    /// Copy Data as CSV, as ChartSpec.csv: the columns, then each row, a whole number without its point, a cell with a
    /// comma in quotes, null empty; a new line at the end.
    #[test]
    fn a_charts_data_copies_as_csv_as_swifts() {
        let p = post(json!([{"chart": {"type": "TYPE_LINE", "title": "Runs", "data": {"columns": ["day", "runs", "note"],
            "rows": [["Mon", 12, "a, b"], ["Tue", 9.5, null], ["Wed", 3, "say \"hi\""]]}}}]));
        let c = chart_of(&p).expect("its chart");
        assert_eq!(chart_csv(c), "day,runs,note\nMon,12,\"a, b\"\nTue,9.5,\nWed,3,\"say \"\"hi\"\"\"\n");
        assert!(chart_of(&post(json!([{"text": {"markdown": "no chart"}}]))).is_none());
    }

    /// Copy Table(s): a table chart and a markdown table in its words, each as tab-separated rows, header first, in the
    /// post's order, a blank line between; a tab inside a cell is a space; a table in fenced code isn't one.
    #[test]
    fn a_posts_tables_copy_as_tab_separated_rows_in_order() {
        let p = post(json!([
            {"text": {"markdown": "Before\n\n| Check | **Result** |\n|---|:-:|\n| iOS | `pass` |\n| Mac | [fail](https://x) |\n\nAfter\n```\n| a | b |\n|---|---|\n```"}},
            {"chart": {"type": "TYPE_TABLE", "title": "Checks", "data": {"columns": ["Check", "n"], "rows": [["a\tb", 2]]}}},
            {"chart": {"type": "TYPE_BAR", "title": "not a table", "data": {"columns": ["x"], "rows": [["1"]]}}}
        ]));
        assert_eq!(tables(&p), ["Check\tResult\niOS\tpass\nMac\tfail", "Check\tn\na b\t2"]);
        assert_eq!(copy_tables(&p), Some(("Check\tResult\niOS\tpass\nMac\tfail\n\nCheck\tn\na b\t2".into(), COPIED_TABLES)));
        let one = post(json!([{"text": {"markdown": "a | b\n--|--\n1 | 2"}}]));
        assert_eq!(copy_tables(&one), Some(("a\tb\n1\t2".into(), COPIED_TABLE)));
        assert_eq!(copy_tables(&post(json!([{"text": {"markdown": "a | b, no delimiter under it"}}]))), None);
        assert_eq!((copy_tables_title(1), copy_tables_title(2)), ("Copy Table", "Copy Tables"));
    }

    /// A row shorter than its header is filled to its width; `\|` is a pipe in a cell.
    #[test]
    fn a_short_row_fills_and_an_escaped_pipe_stays() {
        let t = markdown_tables("| a | b | c |\n| --- | --- | --- |\n| x \\| y | z |");
        assert_eq!(t, [(vec!["a".to_string(), "b".into(), "c".into()], vec![vec!["x | y".to_string(), "z".into(), String::new()]])]);
    }
}
