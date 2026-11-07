//! The rows under a thread's last post: who is working, quiet, waiting, overdue or offline (the Mac's WorkingRow).
//! Two or more fold into one pill that counts them by kind, most urgent first ("1 late · 2 waiting"), in the most
//! urgent's tint (the Mac's ThreadStatusFold, MB-629: "when multiple agent actions / stuck / etc are in a single thread
//! they all pile up making it hard to read"). A click on it, or ⌥⌘S (thread.status), opens their rows above it; it stays
//! open, leaving the thread and coming back, until the set of lines changes.

use std::collections::{BTreeSet, HashMap};
use std::rc::Rc;

use gpui::{AnyElement, App, FontWeight, Global, IntoElement, SharedString, div, prelude::*, rems};
use next_board::StatusLine;
use next_theme::Palette;
use next_ui::track;

use crate::ctx::PostCtx;
use crate::fmt;
use crate::post::{A_PILL, A_STATUS0, avatar};
use crate::text::{MONO, with_alpha};

/// A line's kind as the pill counts it, most urgent first: late with what it said it'd report, gone quiet (maybe
/// stuck), its machine offline; then waiting on someone; then at work (the Mac's StatusKind).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    Late,
    Stuck,
    Offline,
    Waiting,
    Working,
}

impl Kind {
    pub const ALL: [Kind; 5] = [Kind::Late, Kind::Stuck, Kind::Offline, Kind::Waiting, Kind::Working];

    pub fn of(l: &StatusLine) -> Kind {
        match l.state.to_i32() {
            4 => Kind::Late,
            2 => Kind::Stuck,
            5 => Kind::Offline,
            3 => Kind::Waiting,
            _ => Kind::Working,
        }
    }

    /// someone may need to look
    pub fn warm(self) -> bool {
        self < Kind::Waiting
    }

    /// "2 late", "1 offline", "6 working"
    pub fn count(self, n: usize) -> String {
        let word = match self {
            Kind::Late => "late",
            Kind::Stuck => "stuck",
            Kind::Offline => "offline",
            Kind::Waiting => "waiting",
            Kind::Working => "working",
        };
        format!("{n} {word}")
    }
}

/// whose a line is, as its row says it
fn who(l: &StatusLine) -> String {
    l.member.as_option().map(|m| m.name.clone()).unwrap_or_default()
}

/// More than one: they fold into the pill.
pub fn folds(lines: &[StatusLine]) -> bool {
    lines.len() > 1
}

/// How many of each kind there are, most urgent first.
pub fn counts(lines: &[StatusLine]) -> Vec<(Kind, usize)> {
    Kind::ALL
        .into_iter()
        .map(|k| (k, lines.iter().filter(|l| Kind::of(l) == k).count()))
        .filter(|(_, n)| *n > 0)
        .collect()
}

/// "1 late · 2 waiting": what the pill says
pub fn summary(lines: &[StatusLine]) -> String {
    counts(lines).into_iter().map(|(k, n)| k.count(n)).collect::<Vec<_>>().join(" · ")
}

/// the most urgent kind there is: the pill takes its tint
pub fn urgent(lines: &[StatusLine]) -> Option<Kind> {
    lines.iter().map(Kind::of).min()
}

/// whose faces the pill shows: the most urgent first, each once
pub fn handles(lines: &[StatusLine]) -> Vec<String> {
    let mut by: Vec<(Kind, usize, String)> = lines.iter().enumerate().map(|(i, l)| (Kind::of(l), i, who(l))).collect();
    by.sort();
    let mut out: Vec<String> = vec![];
    for (_, _, h) in by {
        if !out.contains(&h) {
            out.push(h);
        }
    }
    out
}

/// which lines there are and the kind of each: an open pill stays open until this changes
pub fn key(lines: &[StatusLine]) -> BTreeSet<String> {
    lines.iter().map(|l| format!("line {} {:?}", who(l), Kind::of(l))).collect()
}

/// Which threads' pills are open, and on which set of lines: one stays open, leaving the thread and coming back, until
/// that set changes (the Mac's StatusPills). While the app runs, for every view of the thread.
#[derive(Default)]
pub struct StatusPills {
    opened: HashMap<String, BTreeSet<String>>,
}

impl Global for StatusPills {}

impl StatusPills {
    pub fn is_open(&self, thread: &str, lines: &[StatusLine]) -> bool {
        folds(lines) && self.opened.get(thread) == Some(&key(lines))
    }

    /// opens it, or folds it again; nothing with one line or none
    pub fn toggle(&mut self, thread: &str, lines: &[StatusLine]) {
        if !folds(lines) {
            return;
        }
        if self.is_open(thread, lines) {
            self.opened.remove(thread);
        } else {
            self.opened.insert(thread.to_string(), key(lines));
        }
    }

    /// The set changed: an open one folds, and stays folded if it comes back as it was. True if it folded.
    pub fn changed(&mut self, thread: &str, lines: &[StatusLine]) -> bool {
        let folded = self.opened.get(thread).is_some_and(|was| *was != key(lines));
        if folded {
            self.opened.remove(thread);
        }
        folded
    }
}

/// whether the thread's pill is open on these lines
pub fn pill_open(cx: &App, thread: &str, lines: &[StatusLine]) -> bool {
    cx.try_global::<StatusPills>().is_some_and(|p| p.is_open(thread, lines))
}

/// ⌥⌘S, or a click on the pill: opens it or folds it again. False when there's nothing to fold (one line, or none).
pub fn toggle_pill(cx: &mut App, thread: &str, lines: &[StatusLine]) -> bool {
    if !folds(lines) {
        return false;
    }
    cx.default_global::<StatusPills>().toggle(thread, lines);
    true
}

/// The thread's lines as they are now: an open pill whose lines changed folds.
pub fn status_changed(cx: &mut App, thread: &str, lines: &[StatusLine]) {
    let open_on_others = cx.try_global::<StatusPills>().and_then(|p| p.opened.get(thread)).is_some_and(|was| *was != key(lines));
    if open_on_others {
        cx.default_global::<StatusPills>().changed(thread, lines);
    }
}

/// What ⌥⌘S says when there's nothing to fold.
pub fn nothing_to_fold(lines: &[StatusLine]) -> &'static str {
    if lines.is_empty() { "No agent is at work here" } else { "Only one line here, already in full" }
}

/// The pill: up to three faces, the counts (the warm ones in the warm tint), and a chevron; filled in the accent
/// while they're at work or waiting, in the warm tint and not filled when one may need a look.
pub fn pill(lines: &[StatusLine], open: bool, ctx: &Rc<PostCtx>, p: &Palette) -> AnyElement {
    let warm = urgent(lines).is_some_and(Kind::warm);
    let ink = if warm { p.text } else { p.ink };
    let mut words = div().flex().items_center().gap(rems(0.25)).text_size(rems(0.875)).font_weight(FontWeight::MEDIUM);
    for (i, (k, n)) in counts(lines).into_iter().enumerate() {
        if i > 0 {
            words = words.child(div().text_color(ink).child("·"));
        }
        words = words.child(div().text_color(if k.warm() { p.warm } else { ink }).child(k.count(n)));
    }
    let faces = div().flex().children(handles(lines).into_iter().take(3).enumerate().map(|(i, h)| {
        avatar(&h, false, p).size(rems(1.25)).text_size(rems(0.62)).when(i > 0, |d| d.ml(rems(-0.375))).into_any_element()
    }));
    let (thread, lines2) = (ctx.thread.clone(), lines.to_vec());
    div()
        .id("status-pill")
        .relative()
        .w_full()
        .max_w(rems(41.0))
        .min_h(rems(2.5))
        .flex()
        .items_center()
        .gap(rems(0.5))
        .px(rems(0.875))
        .py(rems(0.5))
        .rounded_full()
        .bg(if warm { with_alpha(p.warm, 0.1) } else { p.accent })
        .border_1()
        .border_color(if warm { with_alpha(p.warm, 0.4) } else { with_alpha(p.accent, 0.0) })
        .cursor_pointer()
        .child(track(&ctx.rects, A_PILL))
        .child(faces)
        .when(warm, |d| d.child(div().text_color(p.warm).font_weight(FontWeight::SEMIBOLD).text_size(rems(0.8)).child("⚠")))
        .child(words)
        .child(div().flex_1())
        .child(div().text_size(rems(0.75)).text_color(with_alpha(ink, 0.8)).child(if open { "⌄" } else { "⌃" }))
        .on_click(move |_, _, cx| {
            toggle_pill(cx, &thread, &lines2);
        })
        .into_any_element()
}

/// "12 min", "2 h 5 min", "40 s"
pub fn span(seconds: i64) -> String {
    let s = seconds.max(0);
    match s {
        0..=89 => format!("{s} s"),
        90..=5399 => format!("{} min", (s + 30) / 60),
        _ => format!("{} h {} min", s / 3600, s % 3600 / 60),
    }
}

/// What the row says: its headline (what it's doing) and the line under it.
pub fn words(l: &StatusLine, now: i64) -> (String, String, bool) {
    let since = l.since.as_option().map(|t| now - t.seconds).unwrap_or(0);
    let doing = l.doing.clone().unwrap_or_default();
    let waiting: Vec<String> = l.waiting_on.iter().map(|m| format!("@{}", m.name)).collect();
    match l.state.to_i32() {
        1 => (if doing.is_empty() { "Working".into() } else { doing }, format!("working for {}", span(since)), false),
        2 => (
            if doing.is_empty() { "Quiet".into() } else { doing },
            format!("nothing for {}: maybe stuck", span(l.last_active_at.as_option().map(|t| now - t.seconds).unwrap_or(since))),
            true,
        ),
        3 => ("Waiting".into(), format!("on {} for {}", waiting.join(", "), span(since)), false),
        4 => ("Overdue".into(), format!("said it would report; {} ago", span(l.expect_by.as_option().map(|t| now - t.seconds).unwrap_or(since))), true),
        5 => ("Offline".into(), format!("its machine hasn't been seen for {}", span(since)), true),
        _ => (doing, String::new(), false),
    }
}

pub fn status_rows(lines: &[StatusLine], ctx: &Rc<PostCtx>, p: &Palette) -> Vec<AnyElement> {
    let now = fmt::now();
    lines
        .iter()
        .enumerate()
        .map(|(i, l)| {
            let name = l.member.as_option().map(|m| ctx.member_handle(&m.id, &m.name)).unwrap_or_default();
            let (headline, detail, warm) = words(l, now);
            let edge = if warm { p.warm } else if l.state.to_i32() == 3 { p.dim } else { p.accent };
            div()
                .id(SharedString::from(format!("status-{i}")))
                .relative()
                .w_full()
                .max_w(rems(41.0))
                .flex()
                .items_center()
                .gap(rems(0.75))
                .px(rems(0.75))
                .py(rems(0.5))
                .rounded(rems(0.6))
                .bg(with_alpha(edge, 0.1))
                .border_l_2()
                .border_color(edge)
                .child(track(&ctx.rects, A_STATUS0 + i as u64))
                .child(avatar(&name, true, p))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(div().flex().gap(rems(0.5)).child(div().font_weight(FontWeight::SEMIBOLD).text_size(rems(0.875)).child(format!("@{name}"))))
                        .child(div().text_size(rems(0.875)).font_weight(FontWeight::MEDIUM).child(headline))
                        .child(div().font_family(MONO).text_size(rems(0.72)).text_color(if warm { p.warm } else { p.dim }).child(detail)),
                )
                .into_any_element()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(name: &str, state: &str) -> StatusLine {
        serde_json::from_value(serde_json::json!({"member": {"id": format!("mem_{name}"), "name": name}, "state": state})).unwrap()
    }

    /// the Mac's keys-smoke's three: one late and two waiting
    fn three() -> Vec<StatusLine> {
        vec![line("typesinbox", "STATE_OVERDUE"), line("loupe", "STATE_WAITING"), line("shipwright", "STATE_WAITING")]
    }

    #[test]
    fn kinds_most_urgent_first() {
        let kinds: Vec<Kind> = ["STATE_OVERDUE", "STATE_QUIET", "STATE_OFFLINE", "STATE_WAITING", "STATE_WORKING"]
            .iter()
            .map(|s| Kind::of(&line("a", s)))
            .collect();
        assert_eq!(kinds, Kind::ALL);
        assert!(Kind::Offline.warm() && !Kind::Waiting.warm());
    }

    #[test]
    fn the_pill_counts_them_by_kind() {
        assert_eq!(summary(&three()), "1 late · 2 waiting");
        let mut more = three();
        more.push(line("cairn", "STATE_OFFLINE"));
        more.push(line("velocity", "STATE_WORKING"));
        assert_eq!(summary(&more), "1 late · 1 offline · 2 waiting · 1 working");
        assert_eq!(urgent(&more), Some(Kind::Late));
        assert_eq!(handles(&more)[..2], ["typesinbox".to_string(), "cairn".to_string()], "the most urgent's faces first");
    }

    #[test]
    fn two_or_more_fold_and_one_is_its_row() {
        assert!(folds(&three()));
        assert!(!folds(&three()[..1]));
        assert_eq!(nothing_to_fold(&three()[..1]), "Only one line here, already in full");
        assert_eq!(nothing_to_fold(&[]), "No agent is at work here");
    }

    #[test]
    fn open_it_stays_open_until_the_lines_change() {
        let mut pills = StatusPills::default();
        let lines = three();
        assert!(!pills.is_open("t", &lines), "folded to start with");
        pills.toggle("t", &lines);
        assert!(pills.is_open("t", &lines), "opened");
        assert!(!pills.is_open("u", &lines), "for that thread only");
        assert!(!pills.changed("t", &lines), "the same lines: still open");
        assert!(pills.is_open("t", &lines));
        let mut four = lines.clone();
        four.push(line("cairn", "STATE_OFFLINE"));
        assert!(!pills.is_open("t", &four), "a line coming in folds it");
        assert!(pills.changed("t", &four));
        assert!(!pills.is_open("t", &lines), "and it stays folded if they come back as they were");
        pills.toggle("t", &lines);
        pills.toggle("t", &lines);
        assert!(!pills.is_open("t", &lines), "toggled twice: folded again");
    }

    #[test]
    fn a_line_changing_its_kind_folds_it() {
        let mut pills = StatusPills::default();
        let lines = three();
        pills.toggle("t", &lines);
        let mut late = lines.clone();
        late[1] = line("loupe", "STATE_OVERDUE");
        assert!(!pills.is_open("t", &late));
    }

    #[test]
    fn one_line_never_opens() {
        let mut pills = StatusPills::default();
        let one = &three()[..1];
        pills.toggle("t", one);
        assert!(!pills.is_open("t", one));
    }

    #[test]
    fn spans() {
        assert_eq!(span(40), "40 s");
        assert_eq!(span(600), "10 min");
        assert_eq!(span(7500), "2 h 5 min");
        assert_eq!(span(-5), "0 s");
    }
}
