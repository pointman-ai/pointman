//! What's going on in a thread, just above its reply box (ThreadStatus.swift; VEL-145): the agents' runs, each its own
//! row with Stop (MessageViews.swift's WorkingRow), and the status lines without a run row (ThreadStatusLines: waiting
//! on someone, late with what it said, its machine offline). One shows as its row. Two or more fold into one pill that
//! counts them by kind, most urgent first ("1 late · 2 waiting"), in the most urgent's tint (ThreadStatusFold, MB-629:
//! "when multiple agent actions / stuck / etc are in a single thread they all pile up making it hard to read"). A click
//! on it, or ⌥⌘S (thread.status), opens their rows above it; it stays open, leaving the thread and coming back, until
//! the set of rows changes.

use std::collections::{BTreeSet, HashMap};
use std::ops::Range;
use std::rc::Rc;

use gpui::{AnyElement, App, FontWeight, Global, HighlightStyle, InteractiveText, IntoElement, SharedString, StyledText, div, prelude::*};
use next_board::StatusLine;
use next_board::at_work::{self, Pace, Run};
use next_theme::tokens::{Fill, Radius, Space, TypeStyle, Typed, alpha, pt};
use next_theme::{Palette, icon};
use next_ui::track;

use crate::ctx::{PostCtx, PostEvent};
use crate::fmt;
use crate::post::{A_PILL, A_STATUS0, face_with};

pub use next_board::at_work::{Kind, Set};

/// Each row's Stop: A_STOP0 + the row's place (past the rows' own 109_000..109_100)
pub const A_STOP0: u64 = 109_100;
/// Each run row's terminal button, before its Stop: A_SESSION0 + the row's place (Stop's are the 50 before it)
pub const A_SESSION0: u64 = 109_150;

/// Which threads' pills are open, and on which set of rows: one stays open, leaving the thread and coming back, until
/// that set changes (the Mac's StatusPills). While the app runs, for every view of the thread.
#[derive(Default)]
pub struct StatusPills {
    opened: HashMap<String, BTreeSet<String>>,
}

impl Global for StatusPills {}

impl StatusPills {
    pub fn is_open(&self, thread: &str, set: &Set) -> bool {
        set.folds() && self.opened.get(thread) == Some(&set.key())
    }

    /// opens it, or folds it again; nothing with one row or none
    pub fn toggle(&mut self, thread: &str, set: &Set) {
        if !set.folds() {
            return;
        }
        if self.is_open(thread, set) {
            self.opened.remove(thread);
        } else {
            self.opened.insert(thread.to_string(), set.key());
        }
    }

    /// The set changed: an open one folds, and stays folded if it comes back as it was. True if it folded.
    pub fn changed(&mut self, thread: &str, set: &Set) -> bool {
        let folded = self.opened.get(thread).is_some_and(|was| *was != set.key());
        if folded {
            self.opened.remove(thread);
        }
        folded
    }
}

/// whether the thread's pill is open on these rows
pub fn pill_open(cx: &App, thread: &str, set: &Set) -> bool {
    cx.try_global::<StatusPills>().is_some_and(|p| p.is_open(thread, set))
}

/// ⌥⌘S, or a click on the pill: opens it or folds it again. False when there's nothing to fold (one row, or none).
pub fn toggle_pill(cx: &mut App, thread: &str, set: &Set) -> bool {
    if !set.folds() {
        return false;
    }
    cx.default_global::<StatusPills>().toggle(thread, set);
    true
}

/// The thread's rows as they are now: an open pill whose rows changed folds.
pub fn status_changed(cx: &mut App, thread: &str, set: &Set) {
    let open_on_others = cx.try_global::<StatusPills>().and_then(|p| p.opened.get(thread)).is_some_and(|was| *was != set.key());
    if open_on_others {
        cx.default_global::<StatusPills>().changed(thread, set);
    }
}

/// What ⌥⌘S says when there's nothing to fold.
pub fn nothing_to_fold(set: &Set) -> &'static str {
    if set.is_empty() { "No agent is at work here" } else { "Only one line here, already in full" }
}

/// "1 stuck · 1 waiting · 1 working" as one line, and the parts in the warm tint: a warm count with the " · " before
/// it, as ThreadStatus.swift's `counts` builds its AttributedString.
pub fn count_line(set: &Set) -> (String, Vec<Range<usize>>) {
    let (mut text, mut warm) = (String::new(), vec![]);
    for (i, (k, n)) in set.counts().into_iter().enumerate() {
        let start = text.len();
        if i > 0 {
            text.push_str(" · ");
        }
        text.push_str(&k.count(n));
        if k.warm() {
            warm.push(start..text.len());
        }
    }
    (text, warm)
}

/// where the pill's counts are drawn (no node of their own: the pill says them), so a test can see they stay inside it
pub const A_PILL_COUNTS: u64 = 109_994;

/// a pill's face is 14 points across, a caption's line, and the next sits 4 points over it
const PILL_FACE: f32 = 14.;
const PILL_STEP: f32 = 10.;
/// each face is ringed 1.5 points out in what's behind it (`.padding(-1.5)`)
const PILL_RING: f32 = 1.5;
/// a line's face is 20 points across (ThreadStatusLines' `Avatar(member:, size: 20)`), a run row's 26 (WorkingRow's)
const LINE_FACE: f32 = 20.;
const RUN_FACE: f32 = 26.;
/// the side margin, the same for the rows and the pill (`inset: 16` on the Mac)
pub const INSET: f32 = 16.;

/// A member's face, `size` points across, with their own name and kind. A member the thread doesn't know is an
/// agent's: status lines and runs come from agents.
pub(crate) fn member_face(ctx: &PostCtx, id: &str, handle: &str, size: f32, p: &Palette) -> gpui::Div {
    let agent = ctx.member_is_agent(id) || ctx.member_handle(id, "").is_empty();
    face_with(&ctx.member_handle(id, handle), &ctx.member_name(id, handle), agent, ctx.member_picture(id), size, p)
}

/// Where each name is in `text`: its first place at or after its `from`, unless that's empty or overlaps one already
/// found (Presence.swift's and StatusLine's `linked`, which skip a name whose first place is taken). In order.
pub fn name_ranges<'a>(text: &str, names: impl IntoIterator<Item = (usize, &'a str)>) -> Vec<Range<usize>> {
    let mut found: Vec<Range<usize>> = vec![];
    for (from, name) in names {
        let Some(at) = text.get(from..).filter(|_| !name.is_empty()).and_then(|t| t.find(name)) else { continue };
        let r = from + at..from + at + name.len();
        if !found.iter().any(|f| f.start < r.end && r.start < f.end) {
            found.push(r);
        }
    }
    found.sort_by_key(|r| r.start);
    found
}

/// Names in their own weight and the text's full colour among dimmed words (brand v2: a name isn't a colour). The
/// words around them take the text's own colour, `p.dim`: GPUI blends a highlight's colour over the text's, so a
/// see-through dim on a highlight comes out as the text's colour.
pub(crate) fn name_spans<'a>(text: &str, names: impl IntoIterator<Item = (usize, &'a str)>, p: &Palette) -> Vec<(Range<usize>, HighlightStyle)> {
    let named = HighlightStyle { font_weight: Some(FontWeight::BOLD), color: Some(p.text.into()), ..Default::default() };
    name_ranges(text, names).into_iter().map(|r| (r, named)).collect()
}

/// Whether you may open an agent's session (AppModel.canOpenTerminals): the workspace's owner.
pub fn opens_sessions(ctx: &PostCtx) -> bool {
    ctx.board.borrow().profile().is_some_and(|m| m.role == next_board::pb::member::Role::ROLE_OWNER)
}

/// The pill (ThreadStatus.swift's `pill`): up to three faces, then the counts beside them, then the chevron at the
/// end, as wide as they are. A tag (the Extensions pane's): the accent on 15% of it while they're at work or waiting;
/// the warm tint when one may need a look, with exclamationmark.circle before the counts.
pub fn pill(set: &Set, open: bool, ctx: &Rc<PostCtx>, p: &Palette) -> AnyElement {
    let warm = set.urgent().is_some_and(Kind::warm);
    let tone = if warm { p.warm } else { p.accent };
    let (text, hot) = count_line(set);
    let hot = hot.into_iter().map(|r| (r, HighlightStyle { color: Some(p.warm.into()), ..Default::default() }));
    // VEL-91: in a narrow panel the counts give way first, cut with …, so the pill stays inside its panel
    let counts = div()
        .flex()
        .min_w_0()
        .items_center()
        .gap(pt(Space::XS))
        .when(warm, |d| d.child(icon("exclamationmark.circle").size(TypeStyle::Caption.size()).weight(FontWeight::SEMIBOLD).color(p.warm)))
        .child(
            div()
                .relative()
                .min_w_0()
                .truncate()
                .child(track(&ctx.rects, A_PILL_COUNTS))
                .typed(TypeStyle::Caption, p)
                .text_color(tone)
                .child(StyledText::new(text).with_highlights(hot)),
        );
    // the faces sit in a box as wide as they are together, so the counts start after the last one
    let shown: Vec<String> = set.handles().into_iter().take(3).collect();
    let faces = div()
        .relative()
        .flex_none()
        .w(pt(PILL_FACE + PILL_STEP * shown.len().saturating_sub(1) as f32))
        .h(pt(PILL_FACE))
        .children(shown.iter().enumerate().map(|(i, who)| {
            div()
                .absolute()
                .left(pt(PILL_STEP * i as f32 - PILL_RING))
                .top(pt(-PILL_RING))
                .size(pt(PILL_FACE + 2. * PILL_RING))
                .rounded_full()
                .bg(p.top)
                .flex()
                .items_center()
                .justify_center()
                .child(member_face(ctx, &set.member_id(who), who, PILL_FACE, p))
        }));
    let (thread, set2) = (ctx.thread.clone(), set.clone());
    div()
        .id("status-pill")
        .relative()
        .min_w_0()
        .flex()
        .items_center()
        .gap(pt(Space::XS))
        .px(pt(Space::S))
        .py(pt(Space::XXS))
        .rounded_full()
        .bg(alpha(tone, Fill::CHIP))
        .cursor_pointer()
        .child(track(&ctx.rects, A_PILL))
        .child(div().flex().min_w_0().items_center().gap(pt(Space::XS)).child(faces).child(counts))
        .child(
            icon(if open { "chevron.down" } else { "chevron.up" })
                .size(TypeStyle::Caption.size())
                .weight(FontWeight::SEMIBOLD)
                .color(tone),
        )
        .tooltip(next_ui::tip(if open { "Hide them" } else { "Show each, with Stop" }))
        .on_click(move |_, _, cx| {
            toggle_pill(cx, &thread, &set2);
        })
        .into_any_element()
}

// ---------------------------------------------------------------- a line's words (StatusLine.words)

/// "25 min", "1 h 5 min", "2 h", "under a minute" (StatusLine.span)
pub fn span(seconds: i64) -> String {
    let m = seconds.max(0) / 60;
    match m {
        0 => "under a minute".into(),
        1..=59 => format!("{m} min"),
        _ if m % 60 == 0 => format!("{} h", m / 60),
        _ => format!("{} h {} min", m / 60, m % 60),
    }
}

/// "06:28" today; "Mon 06:28" on another day (StatusLine.clock)
pub fn clock(at: i64, now: i64) -> String {
    let zone = jiff::tz::TimeZone::system();
    let (Ok(t), Ok(n)) = (jiff::Timestamp::from_second(at), jiff::Timestamp::from_second(now)) else { return String::new() };
    let (t, n) = (t.to_zoned(zone.clone()), n.to_zoned(zone));
    if t.date() == n.date() { fmt::clock(at) } else { format!("{} {}", t.strftime("%a"), fmt::clock(at)) }
}

/// "A", "A and B", "A, B, and C" (ListFormatter's, in English)
fn joined(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [a] => a.clone(),
        [a, b] => format!("{a} and {b}"),
        [rest @ .., last] => format!("{}, and {last}", rest.join(", ")),
    }
}

/// What a line says after the name (StatusLine.words): "Reading the thread · 5 min. ago", "quiet for 25 min: may be
/// stuck", "waiting for Gantt since 06:28", "25 min late: said it'd report by 06:28", "its machine is offline, since
/// 06:28"; a wait or promise ends with the post that set it, " · [100245]" (MB-1124). `name` gives a member's name from
/// their id and handle.
pub fn words(l: &StatusLine, now: i64, name: impl Fn(&str, &str) -> String) -> String {
    let since = l.since.as_option().map(|t| t.seconds).unwrap_or(now);
    let last = l.last_active_at.as_option().map(|t| t.seconds);
    let w = match l.state.to_i32() {
        1 => {
            let doing = l.doing.clone().filter(|d| !d.is_empty()).unwrap_or_else(|| "working".into());
            match last {
                Some(t) => format!("{doing} · {}", next_board::agent_profiles::ago(t, now)),
                None => doing,
            }
        }
        2 => format!("quiet for {}: may be stuck", span(now - last.unwrap_or(since))),
        3 => {
            let who: Vec<String> = l.waiting_on.iter().map(|m| name(&m.id, &m.name)).collect();
            let who = if who.is_empty() { String::new() } else { format!(" for {}", joined(&who)) };
            format!("waiting{who} since {}", clock(since, now))
        }
        4 => match l.expect_by.as_option().map(|t| t.seconds) {
            Some(by) => format!("{} late: said it'd report by {}", span(now - by), clock(by, now)),
            None => "late with what it said it'd report".into(),
        },
        5 => format!("its machine is offline, since {}", clock(since, now)),
        _ => String::new(),
    };
    match post_ref(l) {
        Some((r, _)) => format!("{w} · {r}"),
        None => w,
    }
}

/// The post that set a line's wait or promise as the board writes it, "[100245]", and the link that opens it.
pub fn post_ref(l: &StatusLine) -> Option<(String, String)> {
    let id = &l.post.as_option()?.id;
    Some((format!("[{}]", id.strip_prefix("post_")?), format!("pm:post:{id}")))
}

/// What a click on a line opens: the channel it's working in when that's another one, else its run, else its post.
fn line_opens(l: &StatusLine, here: &str) -> Option<String> {
    let run = l.run.as_option().map(|r| r.id.clone()).filter(|r| !r.is_empty());
    let away = elsewhere(l, here).map(|t| format!("pm:channel:{t}"));
    away.or(run.map(|r| format!("pm:run:{r}"))).or(post_ref(l).map(|(_, link)| link))
}

/// whether a line's channel is another one than `here` (an item's owner shows in its channel wherever it works)
fn elsewhere(l: &StatusLine, here: &str) -> Option<String> {
    l.channel.as_option().map(|t| t.id.clone()).filter(|t| !t.is_empty() && t != here)
}

fn name_of(ctx: &PostCtx) -> impl Fn(&str, &str) -> String + '_ {
    move |id, handle| ctx.member_name(id, handle)
}

/// One row as the tree reads it, in the order the rows are drawn: its words, and the run its Stop stops (a running run
/// only).
#[derive(Clone, Debug, PartialEq)]
pub struct RowWords {
    pub label: String,
    pub stop: Option<String>,
    pub hint: &'static str,
}

/// Each row the rows draw (the lines without a run, then the runs), as VoiceOver reads it: a line's "Gantt, waiting for
/// Loupe since 06:28" (StatusLine.label), a run's headline and the line under it.
pub fn row_words(set: &Set, ctx: &PostCtx, end: &dyn Fn(&Run) -> Option<i64>, now: i64) -> Vec<RowWords> {
    let name = name_of(ctx);
    let lines = set.lines.iter().map(|l| {
        let who = name(&at_work::line_member_id(l), &at_work::line_handle(l));
        let away = elsewhere(l, &ctx.thread);
        let label = format!("{who}, {}{}", words(l, now, &name), if away.is_some() { ", in another channel" } else { "" });
        let hint = match line_opens(l, &ctx.thread) {
            Some(o) if o.starts_with("pm:channel:") => "Opens that channel",
            Some(o) if o.starts_with("pm:run:") => "Opens its run",
            Some(_) => "Opens its post",
            None => "",
        };
        RowWords { label, stop: None, hint }
    });
    let runs = set.runs.iter().map(|r| {
        let who = name(&at_work::run_member_id(r), &at_work::run_handle(r));
        let under = run_under(set, r, end(r), now, &name).0;
        let stop = at_work::run_running(r).then(|| r.id.clone());
        RowWords { label: format!("{}, {under}", at_work::headline(r, &who)), stop, hint: "Opens its run" }
    });
    lines.chain(runs).collect()
}

/// A run row's line under its headline, and whether it's warm: its line's words when that says it's quiet, offline or
/// late; else "14 of ~40 min · 29 steps" against its estimate, warm once it runs long, else "7:12 · 29 steps".
fn run_under(set: &Set, r: &Run, end: Option<i64>, now: i64, name: &dyn Fn(&str, &str) -> String) -> (String, bool, Option<Pace>) {
    let pace = Pace::new(r, end, now);
    match set.line(r).filter(|l| at_work::line_warm(l)) {
        Some(l) => (words(l, now, name), true, pace),
        None => (at_work::detail(r, pace.as_ref(), now), pace.as_ref().is_some_and(Pace::late), pace),
    }
}

/// The rows: the lines without a run (each a face and a few words), then the runs (each with Stop), as ThreadStatusFold's
/// `rows` stack them. `end` gives a run's estimated end from the thread's posts (Estimate.end).
pub fn rows(set: &Set, ctx: &Rc<PostCtx>, end: &dyn Fn(&Run) -> Option<i64>, p: &Palette) -> Vec<AnyElement> {
    let now = fmt::now();
    let first_running = set.running().map(|r| r.id.clone());
    let lines = set.lines.iter().enumerate().map(|(i, l)| line_row(l, i, ctx, now, p));
    let runs = set.runs.iter().enumerate().map(|(j, r)| {
        let i = set.lines.len() + j;
        run_row(set, r, i, end(r), first_running.as_deref() == Some(r.id.as_str()), ctx, now, p)
    });
    lines.chain(runs).collect()
}

/// The one status card (Tokens.swift's statusCard): a light tint of what it's about, its edge, the card radius; quiet
/// (half as strong) when nothing needs a look.
fn status_card(d: gpui::Stateful<gpui::Div>, tone: gpui::Rgba, quiet: bool) -> gpui::Stateful<gpui::Div> {
    let k = if quiet { 0.5 } else { 1. };
    d.bg(alpha(tone, Fill::CARD * k)).border_1().border_color(alpha(tone, Fill::EDGE * k)).rounded(pt(Radius::CARD))
}

/// A line without a run row (ThreadStatusLines' row): its face, the agent's name in its own weight and then its words,
/// two lines at most; ⓘ in the warm tint when it may need a look, and a chevron when a click opens something (the
/// thread it's working in, when that's another one; else its run, else its post). The post that set a wait or promise
/// ends its words as a link to it (MB-1124).
fn line_row(l: &StatusLine, i: usize, ctx: &Rc<PostCtx>, now: i64, p: &Palette) -> AnyElement {
    let (id, handle) = (at_work::line_member_id(l), at_work::line_handle(l));
    let who = ctx.member_name(&id, &handle);
    let away = elsewhere(l, &ctx.thread);
    let warm = at_work::line_warm(l);
    let rest = format!(" {}{}", words(l, now, name_of(ctx)), if away.is_some() { ", in another channel" } else { "" });
    let text = format!("{who}{rest}");
    // the agent first, then each one it's waiting for, found in its words after the agent's name (StatusLine.linked)
    // and the post that set it, last, a link styled as they are
    let waiting: Vec<String> = l.waiting_on.iter().map(|m| ctx.member_name(&m.id, &m.name)).collect();
    let post = post_ref(l);
    let at = post.as_ref().and_then(|(r, _)| text.rfind(r.as_str()).map(|i| i..i + r.len()));
    let names = std::iter::once((0, who.as_str())).chain(waiting.iter().map(|w| (who.len(), w.as_str())));
    let styles = name_spans(&text, names.chain(at.clone().map(|r| (r.start, &text[r]))), p);
    let open = line_opens(l, &ctx.thread);
    let (c2, c3) = (ctx.clone(), ctx.clone());
    let words = InteractiveText::new(SharedString::from(format!("status-words-{i}")), StyledText::new(text.clone()).with_highlights(styles))
        .on_click(at.into_iter().collect(), move |_, _, cx| {
            cx.stop_propagation();
            if let Some((_, link)) = &post {
                c3.emit(PostEvent::Open(link.clone()), cx)
            }
        });
    status_card(
        div()
            .id(SharedString::from(format!("status-{i}")))
            .relative()
            .w_full()
            .min_h(pt(32.))
            .flex()
            .items_center()
            .gap(pt(Space::S))
            .px(pt(Space::M))
            .py(pt(Space::XS)),
        if warm { p.warm } else { p.accent },
        !warm,
    )
    .child(track(&ctx.rects, A_STATUS0 + i as u64))
    .child(member_face(ctx, &id, &handle, LINE_FACE, p))
    .child(div().flex_1().min_w_0().typed(TypeStyle::Caption, p).text_color(p.dim).line_clamp(2).child(words))
    .when(warm, |d| d.child(icon("exclamationmark.circle").size(TypeStyle::Caption.size()).color(p.warm)))
    .when(open.is_some(), |d| d.child(icon("chevron.right").size(TypeStyle::Caption2.size()).weight(FontWeight::SEMIBOLD).color(p.faint)))
    .when_some(open, |d, link| d.cursor_pointer().on_click(move |_, _, cx| c2.emit(PostEvent::Open(link.clone()), cx)))
    .tooltip(next_ui::tip(format!("{who},{rest}")))
    .into_any_element()
}

/// The dots under a run row with an estimate (Estimate.swift's PaceBar, brand v1's dot progress): what's done in the
/// accent, orange once it runs long; the rest the track. 3-point dots, five points apart, up to 220 points.
fn pace_bar(pace: &Pace, p: &Palette) -> AnyElement {
    const DOT: f32 = 3.;
    const STEP: f32 = 5.;
    let n = ((220. - DOT) / STEP) as usize + 1;
    let lit = ((pace.fraction() * n as f64).round() as usize).min(n);
    let tone = if pace.late() { p.warm } else { p.accent };
    div()
        .flex()
        .gap(pt(STEP - DOT))
        .pt(pt(3.))
        .children((0..n).map(|k| div().size(pt(DOT)).rounded_full().bg(if k < lit { tone } else { alpha(p.text, 0.15) })))
        .into_any_element()
}

/// A run's row (WorkingRow): its agent's face, what it's doing ("loupe: Running the tests"), and under it how long it's
/// been at it (against its estimate, with dots, when it gave one) or, when its line says it's quiet or offline, that in
/// the warm tint; then Stop while it runs. A click on the row opens its run.
#[allow(clippy::too_many_arguments)]
fn run_row(set: &Set, r: &Run, i: usize, end: Option<i64>, first: bool, ctx: &Rc<PostCtx>, now: i64, p: &Palette) -> AnyElement {
    let (id, handle) = (at_work::run_member_id(r), at_work::run_handle(r));
    let who = ctx.member_name(&id, &handle);
    let name = name_of(ctx);
    let (under, warm, pace) = run_under(set, r, end, now, &name);
    let line_warm = set.line(r).is_some_and(at_work::line_warm);
    let link = format!("pm:run:{}", r.id);
    let (c1, c2, run, thread) = (ctx.clone(), ctx.clone(), r.id.clone(), ctx.thread.clone());
    let stop = at_work::run_running(r).then(|| {
        div()
            .id(SharedString::from(format!("status-stop-{i}")))
            .debug_selector(move || format!("status-stop-{i}"))
            .relative()
            .flex_none()
            .px(pt(Space::S))
            .py(pt(Space::XXS))
            .rounded(pt(Radius::CONTROL))
            .border_1()
            .border_color(p.edge)
            .bg(alpha(p.text, Fill::HOVER))
            .hover(|d| d.opacity(0.85))
            .cursor_pointer()
            .typed(TypeStyle::Footnote, p)
            .text_color(p.text)
            .child(track(&ctx.rects, A_STOP0 + i as u64))
            .child("Stop")
            // plain: nothing has failed (brand v2: red is for needs you); ⌘. stops the first one at work
            .tooltip(next_ui::tip(if first { format!("Stop {who} (⌘.)") } else { format!("Stop {who}") }))
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                c1.emit(PostEvent::StopRun { thread: thread.clone(), run: run.clone() }, cx)
            })
    });
    // its session, read-only until you take the keys (Terminals.swift's OpenSessionButton): owners only. Its settings
    // are asked for now, so where it runs and whether its session stays open are in by the click.
    let session = (opens_sessions(ctx) && !handle.is_empty()).then(|| {
        let _ = ctx.board.borrow().agent_settings(&handle);
        let (c3, h) = (ctx.clone(), handle.clone());
        div()
            .id(SharedString::from(format!("open-session-{i}")))
            .debug_selector(move || format!("open-session-{i}"))
            .relative()
            .flex_none()
            .p(pt(2.))
            .hover(|d| d.opacity(0.7))
            .cursor_pointer()
            .child(track(&ctx.rects, A_SESSION0 + i as u64))
            .child(icon("apple.terminal").size(TypeStyle::Subheadline.size()).weight(FontWeight::MEDIUM).color(p.dim))
            .tooltip(next_ui::tip("Open its session"))
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                c3.emit(PostEvent::OpenSession { handle: h.clone() }, cx)
            })
    });
    status_card(
        div()
            .id(SharedString::from(format!("status-{i}")))
            .relative()
            .w_full()
            .flex()
            .items_center()
            .gap(pt(Space::S))
            .px(pt(Space::M))
            .py(pt(Space::S))
            .cursor_pointer(),
        if line_warm { p.warm } else { p.accent },
        false,
    )
    .child(track(&ctx.rects, A_STATUS0 + i as u64))
    .child(member_face(ctx, &id, &handle, RUN_FACE, p))
    .child(
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(pt(1.))
            .child(div().typed(TypeStyle::Callout, p).font_weight(FontWeight::MEDIUM).text_color(p.text).line_clamp(2).child(at_work::headline(r, &who)))
            .child(if line_warm {
                div().typed(TypeStyle::Caption, p).text_color(p.warm).child(under)
            } else {
                div().mono(TypeStyle::Caption).text_color(if warm { p.warm } else { p.dim }).child(under)
            })
            .when_some(pace.filter(|_| !line_warm), |d, pace| d.child(div().max_w(pt(220.)).child(pace_bar(&pace, p)))),
    )
    .children(session)
    .children(stop)
    .tooltip(next_ui::tip(format!("What {who} has been doing")))
    .on_click(move |_, _, cx| c2.emit(PostEvent::Open(link.clone()), cx))
    .into_any_element()
}

/// What a press on a row's node does, as its click (VoiceOver's press): a run's Stop stops it, its terminal button asks
/// for its agent's session (owners only); a row opens the thread it's working in when that's another one, else its
/// run, else the post that set its wait. None: nothing there, or nothing to do.
pub fn press(set: &Set, ctx: &PostCtx, id: u64) -> Option<PostEvent> {
    if id >= A_SESSION0 {
        let r = set.runs.get(((id - A_SESSION0) as usize).checked_sub(set.lines.len())?)?;
        let handle = at_work::run_handle(r);
        return (opens_sessions(ctx) && !handle.is_empty()).then_some(PostEvent::OpenSession { handle });
    }
    let (i, stop) = if id >= A_STOP0 { ((id - A_STOP0) as usize, true) } else { (id.checked_sub(A_STATUS0)? as usize, false) };
    if let Some(l) = set.lines.get(i) {
        if stop {
            return None;
        }
        return line_opens(l, &ctx.thread).map(PostEvent::Open);
    }
    let r = set.runs.get(i - set.lines.len())?;
    if stop {
        return at_work::run_running(r).then(|| PostEvent::StopRun { thread: ctx.thread.clone(), run: r.id.clone() });
    }
    Some(PostEvent::Open(format!("pm:run:{}", r.id)))
}

/// The whole of it above the reply box (ThreadView.swift's `atWork`): one row as its row, more as the pill with their
/// rows above it while it's open; None with nothing at work.
pub fn strip(set: &Set, open: bool, ctx: &Rc<PostCtx>, end: &dyn Fn(&Run) -> Option<i64>, p: &Palette) -> Option<AnyElement> {
    if set.is_empty() {
        return None;
    }
    let mut kids = if !set.folds() || open { rows(set, ctx, end, p) } else { vec![] };
    if set.folds() {
        // in a row of its own, as wide as it says, no wider than the panel
        kids.push(div().flex().child(pill(set, open, ctx, p)).into_any_element());
    }
    Some(
        div()
            .relative()
            .flex()
            .flex_col()
            .gap(pt(Space::S))
            .px(pt(INSET))
            .pt(pt(Space::S))
            .w_full()
            // on the panel's own sky, as the reply box under it: no band of its own (James [80874]: an opaque band over
            // the see-through posts, and square past the panel's corners)
            .children(kids)
            .into_any_element(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(name: &str, state: &str) -> StatusLine {
        serde_json::from_value(serde_json::json!({"member": {"id": format!("mem_{name}"), "name": name}, "state": state})).unwrap()
    }

    /// the Mac's keys-smoke's three: one late and two waiting
    fn three() -> Set {
        Set::new(vec![line("typesinbox", "STATE_OVERDUE"), line("loupe", "STATE_WAITING"), line("shipwright", "STATE_WAITING")], vec![])
    }

    #[test]
    fn the_warm_counts_take_their_dot_with_them() {
        let set = Set::new(vec![line("a", "STATE_OVERDUE"), line("b", "STATE_QUIET"), line("c", "STATE_WAITING")], vec![]);
        let (text, warm) = count_line(&set);
        assert_eq!(text, "1 late · 1 stuck · 1 waiting");
        let parts: Vec<&str> = warm.iter().map(|r| &text[r.clone()]).collect();
        assert_eq!(parts, ["1 late", " · 1 stuck"]);
        assert_eq!(count_line(&three()).1.len(), 1, "only the late count is warm");
    }

    #[test]
    fn two_or_more_fold_and_one_is_its_row() {
        assert!(three().folds());
        let one = Set::new(three().lines[..1].to_vec(), vec![]);
        assert!(!one.folds());
        assert_eq!(nothing_to_fold(&one), "Only one line here, already in full");
        assert_eq!(nothing_to_fold(&Set::default()), "No agent is at work here");
    }

    #[test]
    fn open_it_stays_open_until_the_rows_change() {
        let mut pills = StatusPills::default();
        let set = three();
        assert!(!pills.is_open("t", &set), "folded to start with");
        pills.toggle("t", &set);
        assert!(pills.is_open("t", &set), "opened");
        assert!(!pills.is_open("u", &set), "for that thread only");
        assert!(!pills.changed("t", &set), "the same rows: still open");
        let mut lines = set.lines.clone();
        lines.push(line("cairn", "STATE_OFFLINE"));
        let four = Set::new(lines, vec![]);
        assert!(!pills.is_open("t", &four), "a line coming in folds it");
        assert!(pills.changed("t", &four));
        assert!(!pills.is_open("t", &set), "and it stays folded if they come back as they were");
        pills.toggle("t", &set);
        pills.toggle("t", &set);
        assert!(!pills.is_open("t", &set), "toggled twice: folded again");
    }

    #[test]
    fn a_line_changing_its_kind_folds_it() {
        let mut pills = StatusPills::default();
        let set = three();
        pills.toggle("t", &set);
        let mut lines = set.lines.clone();
        lines[1] = line("loupe", "STATE_OVERDUE");
        assert!(!pills.is_open("t", &Set::new(lines, vec![])));
    }

    #[test]
    fn one_row_never_opens() {
        let mut pills = StatusPills::default();
        let one = Set::new(three().lines[..1].to_vec(), vec![]);
        pills.toggle("t", &one);
        assert!(!pills.is_open("t", &one));
    }

    #[test]
    fn spans_and_lists() {
        assert_eq!(span(40), "under a minute");
        assert_eq!(span(600), "10 min");
        assert_eq!(span(7_500), "2 h 5 min");
        assert_eq!(span(7_200), "2 h");
        assert_eq!(span(-5), "under a minute");
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert_eq!(joined(&s(&["Gantt"])), "Gantt");
        assert_eq!(joined(&s(&["Gantt", "Loupe"])), "Gantt and Loupe");
        assert_eq!(joined(&s(&["A", "B", "C"])), "A, B, and C");
    }

    #[test]
    fn a_lines_words_as_the_mac_says_them() {
        let now = 1_763_280_000; // 2025-11-16 08:00 UTC
        let l = |v: serde_json::Value| -> StatusLine { serde_json::from_value(v).unwrap() };
        let name = |_: &str, h: &str| h.to_string();
        let at = |s: i64| jiff::Timestamp::from_second(s).unwrap().to_string();
        let working = l(serde_json::json!({"member": {"name": "a"}, "state": "STATE_WORKING", "doing": "Reading", "lastActiveAt": at(now - 300)}));
        assert_eq!(words(&working, now, name), "Reading · 5\u{a0}min.\u{a0}ago");
        let quiet = l(serde_json::json!({"member": {"name": "a"}, "state": "STATE_QUIET", "since": at(now - 3_600), "lastActiveAt": at(now - 1_500)}));
        assert_eq!(words(&quiet, now, name), "quiet for 25 min: may be stuck");
        let waiting = l(serde_json::json!({"member": {"name": "a"}, "state": "STATE_WAITING", "since": at(now - 60),
            "waitingOn": [{"name": "gantt"}, {"name": "loupe"}]}));
        assert!(words(&waiting, now, name).starts_with("waiting for gantt and loupe since "), "{}", words(&waiting, now, name));
        let late = l(serde_json::json!({"member": {"name": "a"}, "state": "STATE_OVERDUE", "since": at(now), "expectBy": at(now - 1_500)}));
        assert!(words(&late, now, name).starts_with("25 min late: said it'd report by "));
        let no_promise = l(serde_json::json!({"member": {"name": "a"}, "state": "STATE_OVERDUE", "since": at(now)}));
        assert_eq!(words(&no_promise, now, name), "late with what it said it'd report");
        let offline = l(serde_json::json!({"member": {"name": "a"}, "state": "STATE_OFFLINE", "since": at(now - 60)}));
        assert!(words(&offline, now, name).starts_with("its machine is offline, since "));
    }

    /// MB-1124: a wait or promise names the post that set it, as the board writes a post's ref, and opens it
    #[test]
    fn a_wait_names_its_post_and_opens_it() {
        let now = 1_763_280_000;
        let l = |v: serde_json::Value| -> StatusLine { serde_json::from_value(v).unwrap() };
        let at = |s: i64| jiff::Timestamp::from_second(s).unwrap().to_string();
        let waiting = l(serde_json::json!({"member": {"name": "a"}, "state": "STATE_WAITING", "since": at(now - 60),
            "waitingOn": [{"name": "gantt"}], "post": {"id": "post_100245"}}));
        let w = words(&waiting, now, |_, h| h.to_string());
        assert!(w.starts_with("waiting for gantt since ") && w.ends_with(" · [100245]"), "{w}");
        let late = l(serde_json::json!({"member": {"name": "a"}, "state": "STATE_OVERDUE", "since": at(now), "post": {"id": "post_7"}}));
        assert_eq!(words(&late, now, |_, h| h.to_string()), "late with what it said it'd report · [7]");
        assert_eq!(post_ref(&waiting), Some(("[100245]".into(), "pm:post:post_100245".into())));
        assert_eq!(line_opens(&waiting, "ch_1").as_deref(), Some("pm:post:post_100245"), "nothing else to open: its post");
        let away = l(serde_json::json!({"member": {"name": "a"}, "state": "STATE_WAITING", "channel": {"id": "ch_2"}, "post": {"id": "post_9"}}));
        assert_eq!(line_opens(&away, "ch_1").as_deref(), Some("pm:channel:ch_2"), "the row opens its channel, the ref its post");
        assert_eq!(post_ref(&line("b", "STATE_WAITING")), None, "no post: no ref");
    }

    #[test]
    fn names_stand_out_where_they_first_are() {
        // a line: the agent, then whoever it waits for, found after the agent's name
        let text = "loupe waiting for gantt and loupe since 06:28";
        let r = name_ranges(text, [(0, "loupe"), (5, "gantt"), (5, "loupe")]);
        assert_eq!(r, [0..5, 18..23, 28..33]);
        assert_eq!(&text[r[2].clone()], "loupe");
        // the header: each name at its first place only; one overlapping a name already found is left plain, since
        // GPUI's highlights may not overlap
        let r = name_ranges("loupe, lou and 7 more are here", [(0, "lou"), (0, "loupe")]);
        assert_eq!((r.len(), r[0].clone()), (1, 0..3));
        assert_eq!(name_ranges("2 watching", [(0, ""), (0, "cairn")]), Vec::<Range<usize>>::new(), "nothing to find");
        assert_eq!(name_ranges("a", [(5, "a")]), Vec::<Range<usize>>::new(), "past the end");
    }
}
