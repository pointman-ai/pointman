//! A post's markdown, as the Mac app draws it: headings, paragraphs, bullets, numbers, quotes, fenced code and rules,
//! with bold, italic, strike, `code`, links, bare URLs and @mentions inside them. Core's references (task refs, members,
//! threads…) are applied first, as links of the form `pm:<kind>:<id>` (`link_refs`), the same order as the Mac's
//! MacTextMemo: core's marks, then the app's own passes.
//!
//! Plain data and no GPUI, so it's tested alone. Spans are byte ranges into `Inline::text`.

use std::ops::Range;

pub use next_board::post_copy::Align;
use next_board::post_copy::{table_head, table_row};

#[derive(Clone, Debug, PartialEq)]
pub enum SpanKind {
    Bold,
    Italic,
    Strike,
    Code,
    /// a web link, or `pm:<kind>:<id>` for something on the board
    Link(String),
    /// `@handle`, without the @
    Mention(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Span {
    pub range: Range<usize>,
    pub kind: SpanKind,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Inline {
    pub text: String,
    pub spans: Vec<Span>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Block {
    Heading(u8, Inline),
    Para(Inline),
    /// a list item: its depth (0, 1…) and its number, for a numbered one
    Item { depth: usize, number: Option<u32>, text: Inline },
    Quote(Inline),
    Code { language: Option<String>, text: String },
    Rule,
    /// a pipe table (PostTables.swift): its header's cells, each column's alignment, its rows (as many cells each)
    Table { header: Vec<Inline>, align: Vec<Align>, rows: Vec<Vec<Inline>> },
}

impl Block {
    /// A table's cells as one run of words, a space between each: where h/l find its links (ring.rs).
    pub fn joined(&self) -> Inline {
        let mut out = Inline::default();
        let Block::Table { header, rows, .. } = self else { return out };
        for c in header.iter().chain(rows.iter().flatten()) {
            let at = out.text.len();
            out.text.push_str(&c.text);
            out.text.push(' ');
            out.spans.extend(c.spans.iter().map(|s| Span { range: s.range.start + at..s.range.end + at, kind: s.kind.clone() }));
        }
        out
    }
}

/// Core's mark on some words: where they are in the source (chars), what they say, and what they name.
#[derive(Clone, Debug, PartialEq)]
pub struct Ref {
    pub start: usize,
    pub end: usize,
    pub written: String,
    /// `<kind>:<id>`, as `pm:` links carry it
    pub target: String,
}

/// Writes core's references into `src` as links, where they match what core says is there (a stale offset is searched
/// for by its words) and aren't inside code or a link already.
pub fn link_refs(src: &str, refs: &[Ref]) -> String {
    if refs.is_empty() {
        return src.to_string();
    }
    let chars: Vec<char> = src.chars().collect();
    let mut found: Vec<(usize, usize, &Ref)> = vec![];
    for r in refs {
        let want: Vec<char> = r.written.chars().collect();
        if want.is_empty() {
            continue;
        }
        let here = r.end <= chars.len() && r.start < r.end && chars[r.start..r.end] == want[..];
        let at = if here {
            Some(r.start)
        } else {
            chars.windows(want.len()).position(|w| w == &want[..])
        };
        let Some(at) = at else { continue };
        found.push((at, at + want.len(), r));
    }
    found.sort_by_key(|f| f.0);
    let mut out = String::new();
    let mut at = 0;
    for (s, e, r) in found {
        if s < at || in_code_or_link(&chars, s) {
            continue;
        }
        out.extend(&chars[at..s]);
        out.push('[');
        out.push_str(&r.written);
        out.push_str("](pm:");
        out.push_str(&r.target);
        out.push(')');
        at = e;
    }
    out.extend(&chars[at..]);
    out
}

/// MB-1056: `src` without the words at `cuts` (a sign-in's go link or `sgn_N`, which its card draws), as iOS shows them: a
/// markdown link around one keeps its own words; else the spaces before it go too (at the start, those after it). The
/// end's whitespace goes. `refs` move to match; one inside a cut goes. Only what's shown: an edit starts from the stored words.
pub fn hide(src: &str, cuts: &[Ref], refs: Vec<Ref>) -> (String, Vec<Ref>) {
    let c: Vec<char> = src.chars().collect();
    let mut gone: Vec<Range<usize>> = vec![];
    for r in cuts {
        let (a, b) = (r.start, r.end);
        if b > c.len() || a >= b || c[a..b].iter().collect::<String>() != r.written {
            continue;
        }
        // `[PayPal](<go link>)`: its words stay, the brackets and the link go
        let in_link = a >= 2 && c[a - 2..a] == [']', '('] && c.get(b) == Some(&')');
        let open = in_link.then(|| c[..a - 2].iter().rposition(|x| *x == '[' || *x == '\n').filter(|i| c[*i] == '[')).flatten();
        if let Some(o) = open {
            gone.extend([o..o + 1, a - 2..b + 1]);
            continue;
        }
        let mut lo = a;
        while lo > 0 && c[lo - 1] == ' ' {
            lo -= 1;
        }
        let mut hi = b;
        if lo == 0 {
            while hi < c.len() && c[hi] == ' ' {
                hi += 1;
            }
        }
        gone.push(lo..hi);
    }
    if gone.is_empty() {
        return (src.to_string(), refs);
    }
    // a line left as only a label ("Mercury:", "- **PayPal:**") goes too, with its line break (the last line: the one before)
    let lines: Vec<Range<usize>> = gone.iter().map(|g| {
        let ls = c[..g.start].iter().rposition(|x| *x == '\n').map_or(0, |i| i + 1);
        ls..c[g.start..].iter().position(|x| *x == '\n').map_or(c.len(), |i| g.start + i)
    }).collect();
    for l in lines {
        let left: String = l.clone().filter(|i| !gone.iter().any(|g| g.contains(i))).map(|i| c[i]).collect();
        if only_label(left.trim()) {
            gone.push(if l.end == c.len() { l.start.saturating_sub(1)..l.end } else { l.start..l.end + 1 });
        }
    }
    let cut = |i: usize| gone.iter().any(|g| g.contains(&i));
    let before = |i: usize| (0..i).filter(|j| cut(*j)).count();
    let mut out: String = c.iter().enumerate().filter(|(i, _)| !cut(*i)).map(|(_, x)| x).collect();
    out.truncate(out.trim_end().len());
    let refs = refs
        .into_iter()
        .filter(|r| !(r.start..r.end).any(cut))
        .map(|r| Ref { start: r.start - before(r.start), end: r.end - before(r.end), ..r })
        .collect();
    (out, refs)
}

/// A line that's only a label, as iOS reads one: an optional list marker (`- `, `* `, `• `, `+ `, `1. `, `1) `), 1 to 40
/// characters with no colon, then `:` (a closing `**` allowed): `^(?:[-*•+]\s+|\d+[.)]\s+)?[^:\n]{1,40}:\**$`
fn only_label(line: &str) -> bool {
    let digits = line.trim_start_matches(|c: char| c.is_ascii_digit());
    let after = |c: char| &line[c.len_utf8()..];
    let rest = match line.chars().next() {
        Some(c @ ('-' | '*' | '•' | '+')) if after(c).starts_with(char::is_whitespace) => after(c).trim_start(),
        _ if digits.len() < line.len() && (digits.starts_with(". ") || digits.starts_with(") ")) => digits[1..].trim_start(),
        _ => line,
    };
    let Some(label) = rest.trim_end_matches('*').strip_suffix(':') else { return false };
    (1..=40).contains(&label.chars().count()) && !label.contains(':')
}

/// VEL-121: the boards' file links, as the Mac app's MessageText.linkify writes them (MessageViews.swift:121): a bare
/// `pointman://asset/5711?v=9199&t=81.5` (or an older post's `messageboard://`) becomes `[↗ name at 1:21](link)`, its
/// name the file's (`name`, given `file_5711`), else "file 5711", and "at" its moment when it has one. Only the number
/// form, as Swift's and core's (MB-923 has the `file_` form); not right after `(` or `<` (a link's address already), nor
/// in code or a link's words. Core's references to files are left to this, as Swift leaves them (PostRefs.ref): the
/// link keeps its `v` and `t`, which a `pm:file:` reference has no room for.
pub fn link_assets(src: &str, name: impl Fn(&str) -> Option<String>) -> String {
    if !src.contains("://asset/") {
        return src.to_string();
    }
    let mut out = String::with_capacity(src.len() + 32);
    let mut fenced = false;
    for line in src.split_inclusive('\n') {
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
            out.push_str(line);
            continue;
        }
        if fenced {
            out.push_str(line);
            continue;
        }
        let chars: Vec<char> = line.chars().collect();
        let mut i = 0;
        while i < chars.len() {
            match asset_at(&chars, i).filter(|_| !in_code_or_link(&chars, i)) {
                Some((end, number)) => {
                    let link: String = chars[i..end].iter().collect();
                    let mut words = name(&format!("file_{number}")).filter(|n| !n.is_empty()).unwrap_or_else(|| format!("file {number}"));
                    if let Some(t) = moment(&link) {
                        words.push_str(" at ");
                        words.push_str(&crate::tiles::timecode(t));
                    }
                    out.push_str("[↗ ");
                    for ch in words.chars() {
                        match ch {
                            '[' => out.push('('),
                            ']' => out.push(')'),
                            '\\' | '`' | '*' | '_' | '~' | '<' | '@' => {
                                out.push('\\');
                                out.push(ch);
                            }
                            '\n' => out.push(' '),
                            _ => out.push(ch),
                        }
                    }
                    out.push_str("](");
                    out.push_str(&link);
                    out.push(')');
                    i = end;
                }
                None => {
                    out.push(chars[i]);
                    i += 1;
                }
            }
        }
    }
    out
}

const ASSET_LINKS: [&str; 2] = ["pointman://asset/", "messageboard://asset/"];

/// A file link at `i`: where it ends and the file's number. Its query runs to a space, `)` or `]` (Swift's pattern),
/// less the full stop or comma that ends a sentence after it.
fn asset_at(c: &[char], i: usize) -> Option<(usize, String)> {
    let head = ASSET_LINKS.iter().find(|h| starts(c, i, h))?.chars().count();
    let digits = c[i + head..].iter().take_while(|x| x.is_ascii_digit()).count();
    if digits == 0 {
        return None;
    }
    let number: String = c[i + head..i + head + digits].iter().collect();
    let mut end = i + head + digits;
    if c.get(end) == Some(&'?') {
        let mut j = end;
        while j < c.len() && !c[j].is_whitespace() && c[j] != ')' && c[j] != ']' {
            j += 1;
        }
        while j > end + 1 && ".,;:!?'\"".contains(c[j - 1]) {
            j -= 1;
        }
        if j > end + 1 {
            end = j;
        }
    } else if c.get(end).is_some_and(|x| x.is_alphanumeric() || *x == '_') {
        // 5711abc or 5711_x: not a file's number
        return None;
    }
    Some((end, number))
}

/// A file link's moment (`t`, in seconds), when it has one that's a number at or after 0.
fn moment(link: &str) -> Option<f64> {
    let (_, query) = link.split_once('?')?;
    let t = query.split('&').find_map(|kv| kv.strip_prefix("t="))?;
    t.parse::<f64>().ok().filter(|t| t.is_finite() && *t >= 0.)
}

fn in_code_or_link(chars: &[char], at: usize) -> bool {
    let line_start = chars[..at].iter().rposition(|c| *c == '\n').map_or(0, |i| i + 1);
    let before = &chars[line_start..at];
    if before.iter().filter(|c| **c == '`').count() % 2 == 1 {
        return true;
    }
    // inside [label](…) or the label itself
    matches!(before.last(), Some('[') | Some('(') | Some('<'))
        || before.iter().rposition(|c| *c == '[').is_some_and(|i| !before[i..].contains(&']'))
}

/// The blocks of `src`.
pub fn blocks(src: &str) -> Vec<Block> {
    let mut out = vec![];
    let mut para: Vec<&str> = vec![];
    let mut lines = src.lines().peekable();
    fn flush(para: &mut Vec<&str>, out: &mut Vec<Block>) {
        if !para.is_empty() {
            out.push(Block::Para(inline(&para.join("\n"))));
            para.clear();
        }
    }
    while let Some(line) = lines.next() {
        let t = line.trim_start();
        if let Some(rest) = t.strip_prefix("```") {
            flush(&mut para, &mut out);
            let language = Some(rest.trim().to_string()).filter(|l| !l.is_empty());
            let mut code = vec![];
            for l in lines.by_ref() {
                if l.trim_start().starts_with("```") {
                    break;
                }
                code.push(l);
            }
            out.push(Block::Code { language, text: code.join("\n") });
        } else if let Some((head, align)) = lines.peek().and_then(|next| table_head(t, next)) {
            // a table cuts its paragraph where it starts, as the Mac app's PostSegments.split does
            flush(&mut para, &mut out);
            lines.next();
            let mut rows = vec![];
            while let Some(r) = lines.peek().and_then(|l| table_row(l, head.len())) {
                rows.push(r.iter().map(|c| inline(c)).collect());
                lines.next();
            }
            out.push(Block::Table { header: head.iter().map(|c| inline(c)).collect(), align, rows });
        } else if t.is_empty() {
            flush(&mut para, &mut out);
        } else if let Some((level, rest)) = heading(t) {
            flush(&mut para, &mut out);
            out.push(Block::Heading(level, inline(rest)));
        } else if is_rule(t) {
            flush(&mut para, &mut out);
            out.push(Block::Rule);
        } else if let Some(rest) = t.strip_prefix('>') {
            flush(&mut para, &mut out);
            let mut quoted = vec![rest.strip_prefix(' ').unwrap_or(rest)];
            while let Some(next) = lines.peek().and_then(|n| n.trim_start().strip_prefix('>')) {
                quoted.push(next.strip_prefix(' ').unwrap_or(next));
                lines.next();
            }
            out.push(Block::Quote(inline(&quoted.join("\n"))));
        } else if let Some((number, rest)) = item(t) {
            flush(&mut para, &mut out);
            let depth = (line.len() - t.len()) / 2;
            out.push(Block::Item { depth, number, text: inline(rest) });
        } else {
            para.push(line);
        }
    }
    flush(&mut para, &mut out);
    out
}

fn heading(t: &str) -> Option<(u8, &str)> {
    let hashes = t.chars().take_while(|c| *c == '#').count();
    if (1..=6).contains(&hashes) {
        t[hashes..].strip_prefix(' ').map(|r| (hashes as u8, r.trim()))
    } else {
        None
    }
}

fn is_rule(t: &str) -> bool {
    let s: String = t.chars().filter(|c| !c.is_whitespace()).collect();
    s.len() >= 3 && (s.chars().all(|c| c == '-') || s.chars().all(|c| c == '*') || s.chars().all(|c| c == '_'))
}

fn item(t: &str) -> Option<(Option<u32>, &str)> {
    for m in ["- ", "* ", "+ "] {
        if let Some(r) = t.strip_prefix(m) {
            return Some((None, r));
        }
    }
    let digits = t.chars().take_while(|c| c.is_ascii_digit()).count();
    if digits > 0 && digits < 8 {
        let rest = &t[digits..];
        if let Some(r) = rest.strip_prefix(". ").or_else(|| rest.strip_prefix(") ")) {
            return Some((t[..digits].parse().ok(), r));
        }
    }
    None
}

/// `src` as words and the spans over them.
pub fn inline(src: &str) -> Inline {
    let mut out = Inline::default();
    parse(src, &mut out.text, &mut out.spans, false);
    out
}

fn starts(c: &[char], i: usize, pat: &str) -> bool {
    pat.chars().enumerate().all(|(k, p)| c.get(i + k) == Some(&p))
}

fn parse(src: &str, out: &mut String, spans: &mut Vec<Span>, in_link: bool) {
    let c: Vec<char> = src.chars().collect();
    let mut i = 0;
    while i < c.len() {
        let ch = c[i];
        if ch == '\\' && i + 1 < c.len() && "\\`*_{}[]()#+-.!~>|@<".contains(c[i + 1]) {
            out.push(c[i + 1]);
            i += 2;
            continue;
        }
        if ch == '`' {
            let n = c[i..].iter().take_while(|x| **x == '`').count();
            let fence: String = "`".repeat(n);
            if let Some(j) = (i + n..c.len()).find(|j| starts(&c, *j, &fence) && c.get(j + n) != Some(&'`')) {
                let inner: String = c[i + n..j].iter().collect();
                let inner = inner.strip_prefix(' ').and_then(|s| s.strip_suffix(' ')).unwrap_or(&inner).to_string();
                let from = out.len();
                out.push_str(&inner);
                spans.push(Span { range: from..out.len(), kind: SpanKind::Code });
                i = j + n;
                continue;
            }
        }
        if ch == '[' {
            if let Some((label, url, next)) = link(&c, i) {
                let from = out.len();
                parse(&label, out, spans, true);
                spans.push(Span { range: from..out.len(), kind: SpanKind::Link(url) });
                i = next;
                continue;
            }
        }
        let mut handled = false;
        for (delim, kind) in [("**", SpanKind::Bold), ("__", SpanKind::Bold), ("~~", SpanKind::Strike)] {
            if starts(&c, i, delim) && !c.get(i + 2).is_none_or(|x| x.is_whitespace()) {
                if let Some(j) = (i + 3..c.len()).find(|j| starts(&c, *j, delim) && !c[*j - 1].is_whitespace()) {
                    let inner: String = c[i + 2..j].iter().collect();
                    let from = out.len();
                    parse(&inner, out, spans, in_link);
                    spans.push(Span { range: from..out.len(), kind });
                    i = j + 2;
                    handled = true;
                    break;
                }
            }
        }
        if handled {
            continue;
        }
        if (ch == '*' || ch == '_')
            && c.get(i + 1).is_some_and(|x| !x.is_whitespace() && *x != ch)
            && (ch == '*' || i == 0 || !c[i - 1].is_alphanumeric())
        {
            let close = (i + 2..c.len()).find(|j| {
                c[*j] == ch
                    && !c[*j - 1].is_whitespace()
                    && c.get(*j + 1) != Some(&ch)
                    && (ch == '*' || !c.get(*j + 1).is_some_and(|x| x.is_alphanumeric()))
            });
            if let Some(j) = close {
                let inner: String = c[i + 1..j].iter().collect();
                let from = out.len();
                parse(&inner, out, spans, in_link);
                spans.push(Span { range: from..out.len(), kind: SpanKind::Italic });
                i = j + 1;
                continue;
            }
        }
        let boundary = i == 0 || !c[i - 1].is_alphanumeric();
        if !in_link && boundary && (starts(&c, i, "http://") || starts(&c, i, "https://")) {
            let mut j = i;
            while j < c.len() && !c[j].is_whitespace() && !"<>\"".contains(c[j]) {
                j += 1;
            }
            while j > i && ".,;:!?)]}'".contains(c[j - 1]) {
                j -= 1;
            }
            let url: String = c[i..j].iter().collect();
            let from = out.len();
            out.push_str(&url);
            spans.push(Span { range: from..out.len(), kind: SpanKind::Link(url) });
            i = j;
            continue;
        }
        if !in_link && boundary && ch == '@' && c.get(i + 1).is_some_and(|x| x.is_ascii_alphanumeric()) {
            let mut j = i + 1;
            while j < c.len() && (c[j].is_ascii_alphanumeric() || c[j] == '_' || c[j] == '-') {
                j += 1;
            }
            while j > i + 1 && (c[j - 1] == '-' || c[j - 1] == '_') {
                j -= 1;
            }
            let handle: String = c[i + 1..j].iter().collect();
            let from = out.len();
            out.push('@');
            out.push_str(&handle);
            spans.push(Span { range: from..out.len(), kind: SpanKind::Mention(handle) });
            i = j;
            continue;
        }
        out.push(ch);
        i += 1;
    }
}

/// `[label](url)` at `i`: the label, the url, and where it ends.
fn link(c: &[char], i: usize) -> Option<(String, String, usize)> {
    let mut depth = 0;
    let mut close = None;
    for (j, x) in c.iter().enumerate().skip(i) {
        match x {
            '[' => depth += 1,
            ']' => {
                depth -= 1;
                if depth == 0 {
                    close = Some(j);
                    break;
                }
            }
            '\n' if j > i + 200 => return None,
            _ => {}
        }
    }
    let close = close?;
    if c.get(close + 1) != Some(&'(') {
        return None;
    }
    let mut parens = 0;
    for j in close + 1..c.len() {
        match c[j] {
            '(' => parens += 1,
            ')' => {
                parens -= 1;
                if parens == 0 {
                    let label: String = c[i + 1..close].iter().collect();
                    let url: String = c[close + 2..j].iter().collect();
                    let url = url.split_whitespace().next().unwrap_or("").to_string();
                    return Some((label, url, j + 1));
                }
            }
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(i: &Inline) -> Vec<(&str, SpanKind)> {
        i.spans.iter().map(|s| (&i.text[s.range.clone()], s.kind.clone())).collect()
    }

    #[test]
    fn inline_styles() {
        let i = inline("a **bold** and _it_ and `code` and ~~gone~~ x");
        assert_eq!(i.text, "a bold and it and code and gone x");
        assert_eq!(
            kinds(&i),
            vec![
                ("bold", SpanKind::Bold),
                ("it", SpanKind::Italic),
                ("code", SpanKind::Code),
                ("gone", SpanKind::Strike)
            ]
        );
    }

    #[test]
    fn snake_case_and_stars_are_left_alone() {
        assert_eq!(inline("a snake_case_name and 2 * 3 * 4").spans, vec![]);
        assert_eq!(inline("a snake_case_name").text, "a snake_case_name");
    }

    /// VEL-121: a bare file link is written as Swift's MessageText.linkify writes it, "↗ name at 1:21", its name's
    /// brackets as Swift's, its other marks as plain characters; the sentence's full stop stays outside it.
    #[test]
    fn file_links_become_their_names_and_moments_as_swift_writes_them() {
        let name = |id: &str| (id == "file_4582").then(|| "city_[full]_1.png".to_string());
        assert_eq!(
            link_assets("see pointman://asset/4582?v=1&t=81.5. and messageboard://asset/77", name),
            "see [↗ city\\_(full)\\_1.png at 1:21](pointman://asset/4582?v=1&t=81.5). and [↗ file 77](messageboard://asset/77)"
        );
        let i = inline(&link_assets("pointman://asset/4582?t=3", name));
        assert_eq!(kinds(&i), vec![("↗ city_(full)_1.png at 0:03", SpanKind::Link("pointman://asset/4582?t=3".into()))]);
        let i = inline(&link_assets("the cut, pointman://asset/9002?v=9201&t=nan, again", |_| Some("demo-cut.mp4".into())));
        assert_eq!(kinds(&i), vec![("↗ demo-cut.mp4", SpanKind::Link("pointman://asset/9002?v=9201&t=nan".into()))], "no moment that isn't one");
    }

    /// A file link in code, a link's address, the `file_` form (MB-923's) and a number that runs into letters stay as
    /// written; so does one in a fenced block, but not one after it.
    #[test]
    fn file_links_in_code_and_links_are_left_as_written() {
        let none = |_: &str| None;
        for s in ["`pointman://asset/1`", "[the cut](pointman://asset/1)", "<pointman://asset/1>", "pointman://asset/file_1", "pointman://asset/12ab", "pointman://asset/"] {
            assert_eq!(link_assets(s, none), s, "{s}");
        }
        assert_eq!(link_assets("```\npointman://asset/1\n```\npointman://asset/2", none), "```\npointman://asset/1\n```\n[↗ file 2](pointman://asset/2)");
    }

    #[test]
    fn links_bare_urls_and_mentions() {
        let i = inline("see [the plan](https://x.dev/a_b) or https://y.dev/c, ask @velocity.");
        assert_eq!(i.text, "see the plan or https://y.dev/c, ask @velocity.");
        assert_eq!(
            kinds(&i),
            vec![
                ("the plan", SpanKind::Link("https://x.dev/a_b".into())),
                ("https://y.dev/c", SpanKind::Link("https://y.dev/c".into())),
                ("@velocity", SpanKind::Mention("velocity".into()))
            ]
        );
        assert!(inline("mail me@x.dev").spans.is_empty(), "an @ inside a word isn't a mention");
    }

    #[test]
    fn code_keeps_its_marks() {
        let i = inline("`**not bold** @nobody`");
        assert_eq!(i.text, "**not bold** @nobody");
        assert_eq!(i.spans.len(), 1);
    }

    #[test]
    fn nested_in_a_link() {
        let i = inline("[**VEL-29** plan](pm:task:task_1)");
        assert_eq!(i.text, "VEL-29 plan");
        assert_eq!(i.spans.len(), 2);
    }

    #[test]
    fn the_blocks() {
        let b = blocks("## Title\n\nOne\ntwo\n\n- a\n  - b\n1. n\n\n> q\n> r\n\n```rust\nfn x() {}\n```\n---\nend");
        assert_eq!(b.len(), 9);
        assert!(matches!(&b[0], Block::Heading(2, h) if h.text == "Title"));
        assert!(matches!(&b[1], Block::Para(p) if p.text == "One\ntwo"));
        assert!(matches!(&b[2], Block::Item { depth: 0, number: None, .. }));
        assert!(matches!(&b[3], Block::Item { depth: 1, .. }));
        assert!(matches!(&b[4], Block::Item { number: Some(1), .. }));
        assert!(matches!(&b[5], Block::Quote(q) if q.text == "q\nr"));
        assert!(matches!(&b[6], Block::Code { language: Some(l), text } if l == "rust" && text == "fn x() {}"));
        assert!(matches!(&b[7], Block::Rule));
        assert!(matches!(&b[8], Block::Para(p) if p.text == "end"));
    }

    #[test]
    fn an_unfinished_fence_runs_to_the_end() {
        let b = blocks("```\nabc");
        assert_eq!(b, vec![Block::Code { language: None, text: "abc".into() }]);
    }

    /// VEL-122: a pipe table between paragraphs is a table, the words before and after it kept in place, its cells'
    /// marks drawn (bold, code, links), a delimiter's colons aligning its columns, a short row filled and a long one
    /// cut to the header's width (MacAppTests' PostSegments cases).
    #[test]
    fn a_table_between_paragraphs() {
        let b = blocks("Before it.\n| Check | **Result** |\n|:---|--:|\n| `iOS` | [pass](https://x) |\n| Mac |\n\nAfter it.");
        assert_eq!(b.len(), 3, "{b:?}");
        assert!(matches!(&b[0], Block::Para(p) if p.text == "Before it."));
        let Block::Table { header, align, rows } = &b[1] else { panic!("a table: {b:?}") };
        let words = |r: &[Inline]| r.iter().map(|c| c.text.clone()).collect::<Vec<_>>();
        assert_eq!(words(header), ["Check", "Result"]);
        assert_eq!(header[1].spans[0].kind, SpanKind::Bold);
        assert_eq!(align, &[Align::Leading, Align::Trailing]);
        assert_eq!(rows.iter().map(|r| words(r)).collect::<Vec<_>>(), [["iOS", "pass"], ["Mac", ""]]);
        assert_eq!((&rows[0][0].spans[0].kind, &rows[0][1].spans[0].kind), (&SpanKind::Code, &SpanKind::Link("https://x".into())));
        assert!(matches!(&b[2], Block::Para(p) if p.text == "After it."));
        assert!(b[1].joined().spans.iter().any(|s| s.kind == SpanKind::Link("https://x".into())), "its links ring with the post's");
        let Block::Table { rows, .. } = &blocks("a | b\n--|--\n1 |\n1 | 2 | 3")[0] else { panic!("no outer pipes: a table") };
        assert_eq!(rows.iter().map(|r| words(r)).collect::<Vec<_>>(), [["1", ""], ["1", "2"]]);
    }

    /// A malformed table stays words: no delimiter row, a delimiter with another number of cells, one that isn't
    /// dashes, and one in fenced code.
    #[test]
    fn a_malformed_table_stays_text() {
        for src in ["| a | b |\n| 1 | 2 |", "| a | b |\n|---|\n| 1 | 2 |", "| a | b |\n| x-y | z |", "a | b, no delimiter"] {
            assert!(blocks(src).iter().all(|b| matches!(b, Block::Para(_))), "{src:?}: {:?}", blocks(src));
        }
        let fenced = blocks("```\n| a | b |\n|---|---|\n```");
        assert!(matches!(&fenced[..], [Block::Code { text, .. }] if text == "| a | b |\n|---|---|"), "{fenced:?}");
    }

    #[test]
    fn refs_become_links() {
        let src = "ask @james about VEL-29 and `VEL-29`";
        let refs = vec![
            Ref { start: 4, end: 10, written: "@james".into(), target: "member:mem_2".into() },
            Ref { start: 17, end: 23, written: "VEL-29".into(), target: "task:task_1".into() },
        ];
        let out = link_refs(src, &refs);
        assert_eq!(out, "ask [@james](pm:member:mem_2) about [VEL-29](pm:task:task_1) and `VEL-29`");
        let i = inline(&out);
        assert_eq!(i.text, "ask @james about VEL-29 and VEL-29");
        assert_eq!(i.spans.len(), 3);
    }

    #[test]
    fn a_stale_offset_is_searched_for() {
        let refs = vec![Ref { start: 0, end: 3, written: "VEL-29".into(), target: "task:t".into() }];
        assert_eq!(link_refs("x VEL-29", &refs), "x [VEL-29](pm:task:t)");
        let none = vec![Ref { start: 0, end: 3, written: "GONE-1".into(), target: "task:t".into() }];
        assert_eq!(link_refs("x VEL-29", &none), "x VEL-29");
    }

    fn at_in(src: &str, w: &str) -> Ref {
        let s = src[..src.find(w).unwrap()].chars().count();
        Ref { start: s, end: s + w.chars().count(), written: w.into(), target: "sign_in:sgn_1".into() }
    }

    /// MB-1056: what a sign-in card draws goes from the words: a bare go link and the space before it, a markdown link's
    /// brackets and link (its words stay), a bare sgn_N; a task named after them is still marked where it now is.
    #[test]
    fn hide_takes_out_what_the_card_draws() {
        let go = |n: u8| format!("https://pointman.ai/oauth/go/{}", format!("{n:x}").repeat(64));
        let src = format!("Sign in to [PayPal]({}) and {} please, MB-5. sgn_9", go(1), go(2));
        let at = |w: &str, target: &str| {
            let b = src.find(w).unwrap();
            let s = src[..b].chars().count();
            Ref { start: s, end: s + w.chars().count(), written: w.into(), target: target.into() }
        };
        let cuts = [at(&go(1), "sign_in:sgn_1"), at(&go(2), "sign_in:sgn_2"), at("sgn_9", "sign_in:sgn_9")];
        let (shown, refs) = hide(&src, &cuts, vec![at("MB-5", "task:task_5")]);
        assert_eq!(shown, "Sign in to PayPal and please, MB-5.");
        assert_eq!(link_refs(&shown, &refs), "Sign in to PayPal and please, [MB-5](pm:task:task_5).");
        assert_eq!(refs[0].start, shown.find("MB-5").unwrap(), "moved to where it is now, not searched for");
        // a line left as only a short label goes, line break and all; a longer one, or one with more on it, stays
        let src = format!("Two, read only.\nPayPal: {}\nSign in so I can read the balances for the review: {}\nMercury: {} today\n- **Drive:** {}", go(1), go(2), go(3), go(4));
        let cuts: Vec<Ref> = [1, 2, 3, 4].map(|n| at_in(&src, &go(n))).into();
        assert_eq!(hide(&src, &cuts, vec![]).0, "Two, read only.\nSign in so I can read the balances for the review:\nMercury: today");
        // only a line something was cut from: the author's own "Notes:" stays
        let src = format!("Notes:\nPayPal: {}", go(1));
        assert_eq!(hide(&src, &[at_in(&src, &go(1))], vec![]).0, "Notes:");
        assert!(only_label("1) Google Drive:") && only_label("• PayPal:") && !only_label("a: b:") && !only_label(":") && !only_label(&format!("{}:", "x".repeat(41))));
        // a stale cut (the words aren't where it says) leaves them
        let stale = Ref { start: 0, end: 5, ..cuts[2].clone() };
        assert_eq!(hide("x sgn_9", &[stale], vec![]).0, "x sgn_9");
    }

    #[test]
    fn refs_inside_links_are_left() {
        let refs = vec![Ref { start: 1, end: 7, written: "VEL-29".into(), target: "task:t".into() }];
        assert_eq!(link_refs("[VEL-29](https://x)", &refs), "[VEL-29](https://x)");
    }
}
