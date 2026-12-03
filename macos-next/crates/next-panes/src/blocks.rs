//! A blocks pane's lines as elements (content.rs says what each is). Tables and charts are next-trace's, as the
//! telemetry board draws them; a stat and a meter next-posts' (a post's look); lists, timelines, images, code and
//! diffs next-posts' drawers. A ring, a stack, tabs, an empty block and the inputs are drawn here, as the Swift app's
//! PaneBlocksView does. The inputs are inputs.rs's, and so are what a table's and a list's rows, a list's end and a
//! tab take (VEL-103): each made a control there, its look here.

use std::collections::HashMap;
use std::rc::Rc;

use gpui::{AnyElement, AnyView, Bounds, FontWeight, HighlightStyle, IntoElement, Pixels, Rgba, SharedString, StyledText, canvas, div, point, prelude::*, px, rems};
use next_board::pb;
use next_posts::blocks::{self as post_blocks, Bx};
use next_posts::text::with_alpha;
use next_posts::{PostCtx, PostEvent, fmt, md};
use next_theme::tokens::{Radius, Space, TypeStyle, Typed, pt, status_card};
use next_theme::{Palette, icon};
use next_ui::{Rects, track};

use crate::content::{Kind, Line, Tab};
use crate::inputs::{self, InputDraw, RowOf};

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
    /// what the pane's inputs need: their state, the control the keys are on, where a click goes
    pub inputs: &'a InputDraw<'a>,
    /// VEL-103: the views of the pane's own blocks (a trace, the navigator's list), by their blocks' names: made and
    /// given their blocks by whoever holds them (PanesView); a block with none here is drawn as a summary
    pub views: &'a HashMap<String, AnyView>,
}

impl Draw<'_> {
    fn bx(&self) -> Bx<'_> {
        Bx { ctx: self.ctx, p: self.p, post: self.key, base: POST_BASE, index: 0, files: Default::default(), chart: None }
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
        Line::Chart(kind, c, name) => chart(*kind, c, name, d, key),
        Line::List(_, l, name) if l.style.as_known() == Some(pb::list::Style::STYLE_LINES) => {
            inputs::with_answer(done_lines(l, name, d, &key), Kind::List, name, p, &key, d.inputs)
        }
        // Today's own Waiting on you (its section `needs_you`, drawn under the key "today-needs_you") is lit, as Swift's
        // PaneCardList lights its `needs_you` block's cards
        Line::List(_, l, name) if l.style.as_known() == Some(pb::list::Style::STYLE_CARDS) => {
            let lit = d.key.rsplit('-').next() == Some("needs_you");
            inputs::with_answer(cards(l, name, d, &key, lit), Kind::List, name, p, &key, d.inputs)
        }
        Line::List(Kind::Timeline, l, _) => post_blocks::list_view(l, &d.bx(), &key),
        Line::List(_, l, name) => rows(l, name, d, &key),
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
        Line::Tabs { tabs, selected, name } => inputs::with_answer(tabs_view(tabs, selected.as_deref(), name, d, &key, ix), Kind::Tabs, name, p, &key, d.inputs),
        Line::Input(kind, i, name) => inputs::draw(*kind, i, name, p, &key, d.inputs),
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
        // VEL-103: a pane's trace, or the navigator's list, among other blocks: its view at Swift's height for one (the
        // navigator's minHeight 420), else (where none is held, as in Today) a compact trace's line and bars
        Line::Waterfall(w, name) => match d.views.get(name) {
            Some(v) if !w.compact => div().h(pt(420.)).w_full().child(v.clone()).into_any_element(),
            _ => crate::traces::compact(p, w),
        },
        Line::Traces(t, name) => match d.views.get(name) {
            Some(v) => div().h(pt(420.)).w_full().child(v.clone()).into_any_element(),
            None => div().text_xs().text_color(p.dim).child(format!("Traces: {} listed", t.items.len())).into_any_element(),
        },
        Line::Other(kind) => div().text_xs().text_color(p.dim).child(format!("({kind} block: not drawn here yet)")).into_any_element(),
    }
}

// ---- rows

/// A row's words for a screen reader: its title, then its subtitle.
fn row_words(title: &str, subtitle: Option<&str>) -> String {
    match subtitle.filter(|s| !s.is_empty()) {
        Some(s) => format!("{title}. {s}"),
        None => title.to_string(),
    }
}

/// A `rows` list, as Swift's PaneList: next-posts' rows, each a control where it opens something or offers `swipe`
/// actions (inputs::row); with `more`, every item (no "Show all") and the loader at its end, which asks for more once
/// it's seen; what came of its last input under it.
fn rows(l: &pb::List, name: &str, d: &Draw, key: &SharedString) -> AnyElement {
    let (p, inp) = (d.p, d.inputs);
    let every;
    let l = if l.more && l.limit.is_some() {
        let mut all = l.clone();
        all.limit = None;
        every = all;
        &every
    } else {
        l
    };
    let tap = l.tap;
    let row = |_: usize, it: &pb::list::Item, el: gpui::Stateful<gpui::Div>| {
        let r = RowOf { id: &it.id, label: row_words(&it.title, it.subtitle.as_deref()), link: it.link.is_some(), swipe: it.swipe.len() };
        inputs::row(el, name, r, tap, format!("pane-row-{name}-{}", it.id), p, inp)
    };
    let mut body = post_blocks::list_rows(l, &d.bx(), key, &row);
    if l.more {
        body = div().flex().flex_col().child(body).child(inputs::more(name, p, key, inp)).into_any_element();
    }
    inputs::with_answer(body, Kind::List, name, p, key, inp)
}

// ---- lines

/// A `lines` list (Today's Done today) as the Swift app's PaneLines draws one outside a post: a line each, no box,
/// Space.s apart, the first `limit` then "Show all N". An item with an icon is a task closed (TodayClosedRow): the
/// icon, the title as it is, its owner's face, the time. Else a result (TodayDoneRow): the face, the title as a
/// headline, the time. The title keeps to one line, cut short, so the face and the time never squeeze it into a
/// column of words. A line with a link opens it through `PostEvent::Open`; one without, in a block that takes taps,
/// sends `tap`; one that offers `swipe` actions has them in its menu (inputs::row, `pane-line-`).
fn done_lines(l: &pb::List, name: &str, d: &Draw, key: &SharedString) -> AnyElement {
    let (p, ctx) = (d.p, d.ctx);
    let id = format!("{key}-all");
    let all = ctx.state.borrow().expanded.contains(&id);
    let limit = l.limit.filter(|n| *n > 0).map(|n| n as usize);
    let shown = if all { l.items.len() } else { limit.map_or(l.items.len(), |n| n.min(l.items.len())) };
    let members = ctx.board.borrow().members();
    let mut col = div().flex().flex_col().gap(pt(Space::S));
    for (i, it) in l.items.iter().take(shown).enumerate() {
        // the member's face at the row's size (Avatar(member:), and HandleAvatar's member for a closed task's owner)
        let who = it.who.as_option().map(|w| (ctx.member_handle(&w.id, &w.name), ctx.member_name(&w.id, &w.name), ctx.member_is_agent(&w.id)));
        let face = |size: f32| {
            let (handle, name, agent) = who.clone().unwrap_or_default();
            let picture = next_board::files::handle_face(&*ctx.board.borrow(), &members, &handle).0;
            next_posts::post::face_with(&handle, &name, agent, picture, size, p)
        };
        let (lead, title, owner) = match it.icon.as_deref() {
            Some(name) => {
                let tint = if it.tone.to_i32() == 0 { p.done } else { post_blocks::tone_color(p, it.tone.to_i32()) };
                let mark = div().flex_none().size(pt(28.)).flex().items_center().justify_center().child(icon(name.to_string()).size(22.).color(tint));
                (mark, it.title.clone(), who.is_some().then(|| face(20.)))
            }
            None => (face(28.), headline(&it.title), None),
        };
        // the clock only, as Swift's `formatted(date: .omitted, time: .shortened)`: a time on its own day says no date
        let at = it.at.as_option().map(|t| fmt::time(t.seconds, t.seconds));
        let (link, c2) = (it.link.clone(), ctx.clone());
        let words = RowOf { id: &it.id, label: title.clone(), link: link.is_some(), swipe: it.swipe.len() };
        let el = div()
            .id(SharedString::from(format!("{key}-{i}")))
            .flex()
            .items_center()
            .gap(pt(Space::M))
            .py(pt(Space::XS))
            .when(link.is_some(), |e| e.cursor_pointer())
            .child(lead)
            // Swift's Spacer(minLength: Space.s) between it and what's after, with the row's Space.m each side; one
            // line (lineLimit(1))
            .child(div().flex_1().min_w_0().mr(pt(Space::S + Space::M)).typed(TypeStyle::Subheadline, p).text_color(p.text).truncate().child(title))
            .children(owner)
            .children(at.map(|t| div().flex_none().mono(TypeStyle::Caption).text_color(p.dim).child(t)))
            .on_click(move |_, _, cx| {
                if let Some(l) = &link {
                    c2.emit(PostEvent::Open(l.clone()), cx);
                }
            });
        col = col.child(inputs::row(el, name, words, l.tap, format!("pane-line-{name}-{}", it.id), p, d.inputs));
    }
    if limit.is_some_and(|n| l.items.len() > n) {
        col = col.child(show_all(l.items.len(), all, id, d));
    }
    col.into_any_element()
}

/// Swift's ShowAll under a list cut at its limit: "Show all N", or "Show fewer" once it's open; the subheadline,
/// semibold, in the accent, 44 points tall.
fn show_all(n: usize, all: bool, id: String, d: &Draw) -> AnyElement {
    let (p, c2) = (d.p, d.ctx.clone());
    let label = if all { "Show fewer".to_string() } else { format!("Show all {n}") };
    div()
        .id(SharedString::from(id.clone()))
        .min_h(pt(44.))
        .flex()
        .items_center()
        .typed(TypeStyle::Subheadline, p)
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(p.accent)
        .cursor_pointer()
        .child(label)
        .on_click(move |_, _, cx| {
            {
                let mut s = c2.state.borrow_mut();
                if !s.expanded.remove(&id) {
                    s.expanded.insert(id.clone());
                }
            }
            (c2.refresh)(0, cx);
        })
        .into_any_element()
}

/// a card's face (NeedsYouRow's avatarSize on the Mac)
const CARD_FACE: f32 = 28.;

/// Waiting on you's cards, and any `cards` list's (PaneCardList, TodayBlocks.swift:81), Space.m apart, each a
/// NeedsYouRow (NeedsYou.swift:76) Space.m in from its card's edge: who asked's face; the kind's symbol in its tone, the
/// kind (semibold), "· where", then how long ago in mono; the title, semibold, on one line; who asked (medium, in the
/// text's colour) and what they said, secondary, two lines at most, a mention of you in red; the options on a line.
/// Today's own (`needs_you`, waiting on you) on Needs you's lit card, NeedsYouLit; any other list's on the surface. A
/// card opens its link, else sends `tap` in a block that takes taps; what it offers (`swipe`) is in its menu
/// (inputs::row, `pane-card-`).
fn cards(l: &pb::List, name: &str, d: &Draw, key: &SharedString, lit: bool) -> AnyElement {
    let (p, ctx) = (d.p, d.ctx);
    let id = format!("{key}-all");
    let all = ctx.state.borrow().expanded.contains(&id);
    let limit = l.limit.filter(|n| *n > 0).map(|n| n as usize);
    let shown = if all { l.items.len() } else { limit.map_or(l.items.len(), |n| n.min(l.items.len())) };
    let now = fmt::now();
    let members = ctx.board.borrow().members();
    let mut col = div().flex().flex_col().gap(pt(Space::M));
    for (i, it) in l.items.iter().take(shown).enumerate() {
        let (handle, who, agent) = it.who.as_option().map(|w| card_who(ctx, &members, w)).unwrap_or_else(|| (String::new(), "Someone".to_string(), false));
        let tint = if it.tone.to_i32() == 0 { p.alert } else { post_blocks::tone_color(p, it.tone.to_i32()) };
        let what = div()
            .flex()
            .items_center()
            .gap(pt(5.))
            .typed(TypeStyle::Caption, p)
            .text_color(p.dim)
            .child(icon(it.icon.clone().unwrap_or_else(|| "questionmark.bubble.fill".to_string())).size(TypeStyle::Caption2.size()).color(tint))
            .children(it.badge.clone().map(|b| div().flex_none().whitespace_nowrap().font_weight(FontWeight::SEMIBOLD).child(b)))
            .children(it.context.clone().map(|c| div().min_w_0().flex_shrink().truncate().child(format!("· {c}"))))
            .child(div().flex_1().min_w(pt(4.)))
            .children(
                it.at.as_option().map(|t| div().flex_none().whitespace_nowrap().mono(TypeStyle::Caption).child(next_pinned::ago(t.seconds, now))),
            );
        let title = div().truncate().typed(TypeStyle::Body, p).font_weight(FontWeight::SEMIBOLD).text_color(p.text).child(it.title.clone());
        // what they said as a line of words (its marks gone), after their name; a mention of you in red, as the thread has it
        let inl = md::inline(it.markdown.as_deref().or(it.subtitle.as_deref()).unwrap_or_default());
        let off = who.len() + 2;
        let words = format!("{who}  {}", inl.text.replace('\n', " "));
        let mut lit_runs = vec![(0..who.len(), HighlightStyle { font_weight: Some(FontWeight::MEDIUM), color: Some(p.text.into()), ..Default::default() })];
        for sp in &inl.spans {
            if let md::SpanKind::Mention(h) = &sp.kind
                && h.eq_ignore_ascii_case(&ctx.me)
            {
                lit_runs.push((sp.range.start + off..sp.range.end + off, HighlightStyle { color: Some(p.alert.into()), ..Default::default() }));
            }
        }
        // two lines at most, the second ending in "…" when there's more (gpui's clamp alone clips it mid-letter)
        let said = div()
            .line_clamp(2)
            .text_ellipsis()
            .typed(TypeStyle::Subheadline, p)
            .text_color(p.dim)
            .child(StyledText::new(words).with_highlights(lit_runs));
        let note = it.note.clone().map(|n| div().truncate().typed(TypeStyle::Caption, p).text_color(p.dim).child(n));
        let (fill, edge) = if lit { status_card(p.alert, false, true, p) } else { (p.surface, p.surface) };
        let link = it.link.clone();
        let c2 = ctx.clone();
        let words = RowOf { id: &it.id, label: row_words(&it.title, Some(&format!("{who}: {}", inl.text.replace('\n', " ")))), link: link.is_some(), swipe: it.swipe.len() };
        let el = div()
            .id(SharedString::from(format!("{key}-{i}")))
            .flex()
            .items_start()
            .gap(pt(10.))
            .p(pt(Space::M))
            .rounded(pt(Radius::CARD))
            .bg(fill)
            .when(lit, |d| d.border_1().border_color(edge))
            .when(link.is_some(), |d| d.cursor_pointer())
            .child(div().pt(px(4.)).child(next_posts::post::face_with(&handle, &who, agent, next_board::files::handle_face(&*ctx.board.borrow(), &members, &handle).0, CARD_FACE, p)))
            .child(div().flex_1().min_w_0().flex().flex_col().gap(pt(Space::XS)).py(px(4.)).child(what).child(title).child(said).children(note))
            .on_click(move |_, _, cx| {
                if let Some(l) = &link {
                    c2.emit(PostEvent::Open(l.clone()), cx);
                }
            });
        col = col.child(inputs::row(el, name, words, l.tap, format!("pane-card-{name}-{}", it.id), p, d.inputs));
    }
    if limit.is_some_and(|n| l.items.len() > n) {
        col = col.child(show_all(l.items.len(), all, id, d));
    }
    col.into_any_element()
}

/// Who asked, as a thread's header shows them: (handle, name, an agent?). A thread's own members first; else the
/// workspace's, by id or handle, since Today's cards come with an id and a handle only and Today has no thread's
/// members (so velocity drew as a person's circle saying "velocity", not an agent's square saying "Velocity").
fn card_who(ctx: &PostCtx, members: &[pb::Member], w: &pb::MemberRef) -> (String, String, bool) {
    if ctx.linked().members.iter().any(|m| !w.id.is_empty() && m.id == w.id) {
        return (ctx.member_handle(&w.id, &w.name), ctx.member_name(&w.id, &w.name), ctx.member_is_agent(&w.id));
    }
    match members.iter().find(|m| (!w.id.is_empty() && m.id == w.id) || (!w.name.is_empty() && m.handle == w.name)) {
        Some(m) => (m.handle.clone(), if m.name.is_empty() { m.handle.clone() } else { m.name.clone() }, m.kind.as_known() == Some(pb::member::Kind::KIND_AGENT)),
        None => (w.name.clone(), w.name.clone(), false),
    }
}

/// A post's first line as a line of its own, as Swift's TodayText.headline: no ✅, @mentions or markdown marks, no
/// leading punctuation left, at most 80 characters. Nothing left: the line as it was.
fn headline(body: &str) -> String {
    let first = body.lines().next().unwrap_or(body);
    let mut plain = first.trim_start().trim_start_matches('#').to_string();
    for mark in ["**", "__", "`", "✅ ", "✅"] {
        plain = plain.replace(mark, "");
    }
    // @handles, with the spaces, commas and colons after them
    let mut out = String::new();
    let mut chars = plain.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '@' && chars.peek().is_some_and(|n| n.is_ascii_alphanumeric() || *n == '_' || *n == '-') {
            while chars.peek().is_some_and(|n| n.is_ascii_alphanumeric() || *n == '_' || *n == '-') {
                chars.next();
            }
            while chars.peek().is_some_and(|n| n.is_whitespace() || *n == ',' || *n == ':') {
                chars.next();
            }
        } else {
            out.push(c);
        }
    }
    let words = out.trim().trim_start_matches(|c: char| ",:;.-–".contains(c) || c.is_whitespace());
    let words = if words.is_empty() { first.trim() } else { words };
    if words.chars().count() > 80 { format!("{}…", words.chars().take(79).collect::<String>()) } else { words.to_string() }
}

fn card(p: &Palette) -> gpui::Div {
    div().flex().flex_col().gap(rems(0.5)).p(rems(0.75)).rounded(rems(0.6)).bg(p.surface).border_1().border_color(p.edge)
}

/// a tone's colour; none: the accent, as the Swift app's `Tone.working`
fn tone(p: &Palette, t: i32) -> Rgba {
    if t == 0 { p.accent } else { post_blocks::tone_color(p, t) }
}

// ---- charts

fn chart(kind: Kind, c: &pb::Chart, name: &str, d: &Draw, key: SharedString) -> AnyElement {
    let p = d.p;
    match kind {
        Kind::Stat | Kind::Meter => card(p).id(key).max_w(rems(16.0)).child(post_blocks::stat_view(c, p)).into_any_element(),
        Kind::Ring => ring(c, p, key),
        _ => {
            let taps = kind == Kind::Table && c.tap;
            let el = card(p)
                .id(key.clone())
                .when(!c.title.is_empty(), |d| d.child(div().text_size(rems(0.8125)).font_weight(FontWeight::SEMIBOLD).child(c.title.clone())))
                .child(
                    div()
                        .relative()
                        .w_full()
                        .h(rems(next_trace::chart::height(c)))
                        .child(next_trace::chart::draw(p, c))
                        .when(taps, |e| e.child(table_rows(c, name, d, &key))),
                )
                .into_any_element();
            if taps { inputs::with_answer(el, Kind::Table, name, p, &key, d.inputs) } else { el }
        }
    }
}

/// next-trace's table rows: its header, then each row, 1.6 rem tall
const TABLE_ROW: f32 = 1.6;

/// A table whose rows tap (`tap`), as Swift's PostTable given a tap: over next-trace's table, each row a button sending
/// `tap` with its id (`data.row_ids`, else its place), its cells its words (inputs::row, `pane-row-`).
fn table_rows(c: &pb::Chart, name: &str, d: &Draw, key: &SharedString) -> AnyElement {
    let t = post_blocks::table(c);
    let ids = c.data.as_option().map(|x| x.row_ids.clone()).unwrap_or_default();
    let mut col = div().absolute().top_0().left_0().size_full().flex().flex_col().child(div().flex_none().h(rems(TABLE_ROW)));
    for (i, r) in t.rows.iter().enumerate() {
        let id = ids.get(i).cloned().unwrap_or_else(|| i.to_string());
        let label = r.iter().map(cell_words).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(", ");
        let el = div().id(SharedString::from(format!("{key}-row-{i}"))).flex_none().w_full().h(rems(TABLE_ROW));
        col = col.child(inputs::row(el, name, RowOf { id: &id, label, link: false, swipe: 0 }, true, format!("pane-row-{name}-{id}"), d.p, d.inputs));
    }
    col.into_any_element()
}

/// a table cell's words
fn cell_words(c: &post_blocks::Cell) -> String {
    match c {
        post_blocks::Cell::Text(s) => s.clone(),
        post_blocks::Cell::Num(n) => next_posts::fmt::number(*n, None),
        post_blocks::Cell::Empty => String::new(),
    }
}

/// A stat's number (its y field's, else `value`'s, else the first column's) and its `options.max`.
/// A ring's line under its title: its `label` channel's value (core's "2 decisions, 1 stuck run"), else none.
pub fn ring_detail(c: &pb::Chart) -> Option<String> {
    let t = post_blocks::table(c);
    let field = c.encoding.as_option().and_then(|e| e.label.as_option()).map(|l| l.field.clone())?;
    let i = t.columns.iter().position(|n| *n == field)?;
    let words = match t.rows.first()?.get(i)? {
        post_blocks::Cell::Text(s) => s.clone(),
        post_blocks::Cell::Num(n) => next_posts::fmt::number(*n, None),
        post_blocks::Cell::Empty => String::new(),
    };
    Some(words).filter(|s| !s.is_empty())
}

/// How full a ring is, 0 to 1: its own `fill` where it has one (Today's Needs you: a third for each), else value/max.
pub fn ring_fill(c: &pb::Chart) -> f32 {
    let (v, max) = stat_value(c);
    match c.options.as_option().and_then(|o| o.fill) {
        Some(f) => f.clamp(0.0, 1.0) as f32,
        None => v.map(|v| (v / max.max(f64::EPSILON)).clamp(0.0, 1.0) as f32).unwrap_or(0.0),
    }
}

pub fn stat_value(c: &pb::Chart) -> (Option<f64>, f64) {
    let t = post_blocks::table(c);
    let field = c.encoding.as_option().and_then(|e| e.y.as_option()).map(|y| y.field.clone()).unwrap_or_else(|| "value".into());
    let vi = t.columns.iter().position(|n| *n == field).unwrap_or(0);
    let v = t.rows.first().and_then(|r| r.get(vi)).and_then(|c| c.num());
    (v, c.options.as_option().and_then(|o| o.max).unwrap_or(0.0))
}

/// How many of a ring's dots are lit (DotRing.lit, Dots.swift:171): one for anything above nothing, all of them only when
/// it's full.
pub fn ring_lit(fill: f32) -> usize {
    if !fill.is_finite() || fill <= 0.0 {
        0
    } else if fill >= 1.0 {
        RING_DOTS
    } else {
        ((fill * RING_DOTS as f32).round() as usize).clamp(1, RING_DOTS - 1)
    }
}

/// a ring's dots (DotRing.count)
pub const RING_DOTS: usize = 24;
/// across a ring: a size of its own, not a share of its row. Four sit in one row in the window's list column (320 pt,
/// 288 inside Today's margins). A square sized from its row's width (`w_full` with an aspect ratio) came out at another
/// size whenever the list column was laid out in the window's tree rather than as its cached view (the frame where the
/// keys come to Today, say): two by two, so for that frame everything under the rings sat 126 pt lower, and a click
/// whose mouse-up fell in that frame missed what it was on.
pub const RING_SIDE: f32 = 64.;

/// A ring, the Swift app's TodayRing (Today.swift:97), wherever a `ring` block is: DotRing's 24 dots round the number,
/// lit from the top in its tone, brightening to the head, which glows, the rest the mark at 20% (Dots.swift:164); the
/// number with "/max" after it, smaller and secondary, where it has a max; the title under it and its line under that,
/// centred. `RING_SIDE` square, in an equal share of its row (a basis of nought, so rings never wrap).
pub fn ring(c: &pb::Chart, p: &Palette, key: SharedString) -> AnyElement {
    let (v, max) = stat_value(c);
    let lit = ring_lit(ring_fill(c));
    let detail = ring_detail(c);
    let f = c.encoding.as_option().and_then(|e| e.y.as_option()).and_then(|y| y.format.as_option());
    let shown = v.map(|v| next_posts::fmt::number(v, f)).unwrap_or_else(|| "–".into());
    let of = (max > 0.0).then(|| next_posts::fmt::number(max, f));
    let color = tone(p, c.tone.to_i32());
    let unlit = with_alpha(p.text, 0.2);
    let dots = canvas(|b, _, _| b, move |b: Bounds<Pixels>, _: Bounds<Pixels>, window, _| {
        let (w, h) = (f32::from(b.size.width), f32::from(b.size.height));
        let side = w.min(h);
        let (cx, cy) = (f32::from(b.origin.x) + w / 2.0, f32::from(b.origin.y) + h / 2.0);
        // a dot's radius, and the circle they sit on, with the head's glow inside the square
        let r = side * 3.1 / 96.0;
        let around = side / 2.0 - 3.0 * r;
        for i in 0..RING_DOTS {
            let a = -std::f32::consts::FRAC_PI_2 + std::f32::consts::TAU * i as f32 / RING_DOTS as f32;
            let (x, y) = (cx + around * a.cos(), cy + around * a.sin());
            let mut disc = |rad: f32, color: Rgba| {
                let at = Bounds::new(point(px(x - rad), px(y - rad)), gpui::size(px(2.0 * rad), px(2.0 * rad)));
                window.paint_quad(gpui::fill(at, color).corner_radii(px(rad)));
            };
            if i + 1 == lit {
                // the head's glow (DotPaint.glow, 3 dots' radius, 55% at its middle), as discs fading outwards
                for (k, a) in [(3.0, 0.1), (2.3, 0.14), (1.7, 0.2)] {
                    disc(k * r, with_alpha(color, a));
                }
                disc(r, color);
            } else if i < lit {
                disc(r, with_alpha(color, 0.55 + 0.45 * i as f32 / lit as f32));
            } else {
                disc(r, unlit);
            }
        }
    })
    .absolute()
    .size_full();
    let number = div()
        .flex()
        .items_baseline()
        .typed(TypeStyle::LargeTitle, p)
        .font_weight(FontWeight::NORMAL)
        .text_color(p.text)
        .child(shown)
        .when_some(of, |d, of| d.child(div().typed(TypeStyle::Title3, p).font_weight(FontWeight::NORMAL).text_color(p.dim).child(format!("/{of}"))));
    // VEL-91: as wide as its share allows, up to RING_SIDE, so in a narrow panel the dots (drawn on the shorter side)
    // stay inside it, clear of its edge
    let square = div().relative().w_full().max_w(pt(RING_SIDE)).h(pt(RING_SIDE)).flex().items_center().justify_center().child(dots).child(number);
    div()
        .id(key)
        // its share: a basis of nought points (not 0%, which a pass with no width yet can't resolve)
        .flex_grow()
        .flex_shrink()
        .flex_basis(px(0.))
        .min_w_0()
        .flex()
        .flex_col()
        .items_center()
        .gap(pt(Space::XS))
        .child(square)
        .child(
            div()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(2.))
                .child(div().whitespace_nowrap().typed(TypeStyle::Subheadline, p).font_weight(FontWeight::SEMIBOLD).text_color(p.text).child(c.title.clone()))
                .when_some(detail, |d, line| d.child(div().text_center().typed(TypeStyle::Caption, p).text_color(p.dim).child(line))),
        )
        .into_any_element()
}

// ---- layout

/// Tabs, as Swift's PaneTabs: the one in front is the one picked here while the block is as it was picked on (the
/// pane's inputs, `PaneState::tab`), else `selected`, else the first. Picking one (a click, Space or ↩ on its head:
/// inputs::tab) shows it at once and sends `select`; a refusal puts the one before back.
fn tabs_view(tabs: &[Tab], selected: Option<&str>, name: &str, d: &Draw, key: &SharedString, ix: usize) -> AnyElement {
    let p = d.p;
    let ids: Vec<String> = tabs.iter().map(|t| t.id.clone()).collect();
    let shown = d.inputs.state.tab(name, selected, &ids).unwrap_or_default();
    let mut head = div().flex().gap(rems(0.3));
    for tab in tabs {
        let on = tab.id == shown;
        let el = div()
            .id(SharedString::from(format!("{key}-t-{}", tab.id)))
            .px(rems(0.7))
            .py(rems(0.25))
            .rounded_full()
            .text_size(rems(0.8125))
            .when(on, |e| e.bg(with_alpha(p.accent, 0.16)).text_color(p.accent).font_weight(FontWeight::SEMIBOLD))
            .when(!on, |e| e.text_color(p.dim))
            .child(tab.title.clone());
        head = head.child(inputs::tab(el, name, &tab.id, &tab.title, on, p, d.inputs));
    }
    let mut body = div().flex().flex_col().gap(rems(0.5));
    if let Some(tab) = tabs.iter().find(|t| t.id == shown) {
        for (i, c) in tab.lines.iter().enumerate() {
            body = body.child(line(c, d, ix * 100 + i + 1));
        }
    }
    div().flex().flex_col().gap(rems(0.5)).child(head).child(body).into_any_element()
}

#[cfg(test)]
mod tests {
    use super::headline;

    /// A card's face and name come from the workspace's members when its thread's aren't there (Today's): velocity
    /// is an agent called Velocity, found by handle or by id
    #[test]
    fn a_cards_who_is_the_workspaces_member() {
        use super::{card_who, pb};
        use next_board::SharedBoard;
        let board: SharedBoard = std::rc::Rc::new(std::cell::RefCell::new(next_board::FixtureBoard::new()));
        let ctx = next_posts::PostCtx::new(board.clone(), "");
        let members = board.borrow().members();
        let by = |id: &str, name: &str| card_who(&ctx, &members, &pb::MemberRef { id: id.into(), name: name.into(), ..Default::default() });
        let velocity = ("velocity".to_string(), "Velocity".to_string(), true);
        assert_eq!(by("", "velocity"), velocity, "by handle, as the fixture's cards come");
        assert_eq!(by("mem_20805", ""), velocity, "by id, as core's do");
        assert_eq!(by("", "nobody-here"), ("nobody-here".to_string(), "nobody-here".to_string(), false), "unknown: its handle, a person's face");
    }

    /// Done today's results as Swift's TodayText.headline says them
    #[test]
    fn a_result_as_a_headline() {
        assert_eq!(headline("✅ Terminal settings rows and Ghostty's look"), "Terminal settings rows and Ghostty's look");
        assert_eq!(headline("@james ✅ the Mac's node is back\nmore below"), "the Mac's node is back");
        assert_eq!(headline("**✅ Fixed:** the pill"), "Fixed: the pill");
        assert_eq!(headline("@loupe, @vel63-look: ✅ `next-theme` lands"), "next-theme lands");
        assert_eq!(headline("## Release 18"), "Release 18");
        assert_eq!(headline("✅"), "✅", "nothing left: the line as it was");
        let long = format!("✅ {}", "a".repeat(100));
        assert_eq!(headline(&long).chars().count(), 80);
        assert!(headline(&long).ends_with('…'));
    }

    /// A card's "what they said" (`line_clamp(2).text_ellipsis()`) as drawn at a card's width, a line each
    fn said_lines(cx: &mut gpui::TestAppContext, words: &'static str, width: f32) -> (Vec<String>, Vec<f32>) {
        use gpui::{AvailableSpace, ParentElement, Styled, StyledText, div, point, px, size};
        let cx = cx.add_empty_window();
        let said = StyledText::new(words);
        let layout = said.layout().clone();
        cx.draw(point(px(0.), px(0.)), size(AvailableSpace::Definite(px(width)), AvailableSpace::MinContent), |_, _| {
            div().w(px(width)).line_clamp(2).text_ellipsis().child(said)
        });
        let lines: Vec<String> = layout.wrapped_text().lines().map(str::to_string).collect();
        let widths = cx.update(|window, _| {
            let style = window.text_style();
            let size = style.font_size.to_pixels(window.rem_size());
            lines.iter().map(|l| f32::from(window.text_system().layout_line(l.trim_end(), size, &[style.to_run(l.trim_end().len())], None).width)).collect()
        });
        (lines, widths)
    }

    /// Waiting on you's cards: what they said wraps inside the card, and its second line ends in "…" when there's
    /// more, as Swift's lineLimit(2); gpui's line_clamp alone left the rest on that line, clipped mid-letter
    #[gpui::test]
    fn a_cards_second_line_ends_in_an_ellipsis_inside_the_card(cx: &mut gpui::TestAppContext) {
        let words = "velocity  @vel23-gpui you've just been spawned by @velocity to take one part of the work: Claude Code on jamess-macbook-air, working in ~/Documents/message-board.";
        let (lines, widths) = said_lines(cx, words, 240.);
        assert_eq!(lines.len(), 2, "two lines: {lines:?}");
        assert!(lines[1].ends_with('…'), "the second ends in an ellipsis: {lines:?}");
        assert!(widths.iter().all(|w| *w <= 240.), "every line fits the card's 240 px: {widths:?} {lines:?}");
        let shown = lines.concat();
        assert!(words.starts_with(shown.trim_end_matches('…').trim_end()), "the start of what they said: {shown}");
    }

    #[gpui::test]
    fn a_short_said_is_left_as_it_is(cx: &mut gpui::TestAppContext) {
        let (lines, _) = said_lines(cx, "james-briggs  Thanks.", 240.);
        assert_eq!(lines, vec!["james-briggs  Thanks.".to_string()]);
    }
}
