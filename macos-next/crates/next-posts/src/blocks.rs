//! Every block a post can hold, as the Mac app draws it: code, charts, lists, files, asks, spawns, layouts.
//! (Words are text.rs.) Each returns an element; a click raises a `PostEvent` through the post's `PostCtx`.

use std::rc::Rc;

use gpui::{
    AnyElement, Font, FontWeight, IntoElement, Pixels, Rgba, SharedString, TextRun, Window, canvas, div, prelude::*, px,
    relative, rems,
};
use next_board::pb::{self, Ask, Chart, Code, Files, List, Spawn};
use next_theme::tokens::{Fill, Parts, Radius, Space, TypeStyle, Typed, alpha, pt, status_card};
use next_theme::{Palette, icon};
use next_ui::track;

use crate::ctx::{PostCtx, PostEvent};
use crate::fmt;
use crate::md;
use crate::text::{Base, rich, with_alpha};

type Family = pb::__buffa::oneof::block::Family;

/// a node-id offset from the post's base (see lib.rs for the map)
pub const OFF_SIDE: u64 = 1;
pub const OFF_REACT: u64 = 2; // 2..=7
pub const OFF_OPTION: u64 = 8; // 8..=12
pub const OFF_APPROVE: u64 = 13;
pub const OFF_DECLINE: u64 = 14;
pub const OFF_FILE: u64 = 15; // 15..=28
/// a node for each of a post's first 14 files, numbered across its blocks (a grid shows 8)
pub const FILE_NODES: u64 = 14;
/// dd-files: a chart post's open-in-window button (chart_post.rs)
pub const OFF_CHART: u64 = 29;

/// What a block is drawn with. `post` is the id of what holds the blocks: a post's, or a pane's key (next-panes
/// draws its lists and files with these).
pub struct Bx<'a> {
    pub ctx: &'a Rc<PostCtx>,
    pub p: &'a Palette,
    pub post: &'a str,
    pub base: u64,
    pub index: usize,
    /// the post's files drawn so far, this frame: a Files block's tiles take the nodes after them
    pub files: std::cell::Cell<usize>,
    /// dd-files: the block of a chart post's chart, whose card opens in a window (chart_post.rs)
    pub chart: Option<&'a str>,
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
    div().flex().flex_col().gap(pt(Space::S)).p(pt(Space::M)).rounded(pt(Radius::CARD)).bg(p.surface).border_1().border_color(p.edge)
}

fn small(p: &Palette, text: impl Into<SharedString>) -> gpui::Div {
    div().typed(TypeStyle::Caption, p).text_color(p.dim).child(text.into())
}

/// A badge as PaneList's (PaneBlocksView.swift:620): caption2 semibold in its colour, on its colour at the chip fill,
/// 6 x 2 pt in a capsule; its own height, centred in a taller row
fn pill(text: impl Into<SharedString>, color: Rgba) -> AnyElement {
    div()
        .flex()
        .flex_none()
        .items_center()
        .child(
            div()
                .px(pt(6.))
                .py(pt(2.))
                .rounded_full()
                .bg(alpha(color, Fill::CHIP))
                .text_color(color)
                .mono(TypeStyle::Caption2)
                .font_family(next_theme::tokens::SANS)
                .child(text.into()),
        )
        .into_any_element()
}

// ---- the block switch

/// One block of a post.
pub fn block_view(b: &pb::Block, bx: &Bx, block_ix: usize) -> AnyElement {
    let (p, ctx) = (bx.p, bx.ctx);
    let key = SharedString::from(format!("{}-b{}", bx.post, block_ix));
    match &b.family {
        Some(Family::Text(t)) => {
            let (words, refs) = shown_words(ctx, bx.post, &b.id, &t.markdown);
            let heading = t.heading.as_option().map(|h| h.level.clamp(1, 3) as u8);
            // dd-chips (VEL-102): its secrets' chips take nodes from the post's
            let el = crate::text::markdown_at(&words, &refs, p, ctx, bx.post, block_ix, heading, Some(bx.base));
            // PaneHeading's subtitle: subheadline, secondary, 2 pt under it (PaneBlocksView.swift:456)
            match t.heading.as_option().and_then(|h| h.subtitle.clone()) {
                Some(sub) => div()
                    .flex()
                    .flex_col()
                    .gap(pt(2.))
                    .child(el)
                    .child(div().typed(TypeStyle::Subheadline, p).text_color(p.dim).child(sub))
                    .into_any_element(),
                None => el,
            }
        }
        Some(Family::Chart(c)) => chart_view(c, bx, &key, &b.id),
        Some(Family::List(l)) => list_view(l, bx, &key),
        Some(Family::Files(f)) => files_view(f, bx, block_ix),
        Some(Family::Code(c)) => post_code_view(c, bx, &key, block_ix),
        Some(Family::Layout(l)) => layout_view(l, bx, &key, block_ix),
        Some(Family::Ask(a)) => ask_view(a, bx, &key),
        Some(Family::Spawn(s)) => spawn_view(s, bx, &key),
        Some(Family::ExtensionAnswer(a)) => extension_view(a, p),
        // an extension's own block: its standard fallback blocks, as the apps draw it where its page doesn't fit
        // (blocks.proto's Custom); none to fall back on, a word for it
        Some(Family::Custom(c)) if !c.fallback.is_empty() => div()
            .flex()
            .flex_col()
            .gap(rems(0.5))
            .children(c.fallback.iter().enumerate().map(|(j, f)| block_view(f, bx, block_ix * 100 + 50 + j)))
            .into_any_element(),
        Some(Family::Custom(_)) => small(p, "[an extension's block]").into_any_element(),
        _ => div().into_any_element(),
    }
}

/// A text block's words as they're shown, with core's references: without the go links and `sgn_N` its post's sign-in
/// card draws (MB-1056, `md::hide`). An edit starts from the stored words (`posts::editable_text`), links and all.
pub(crate) fn shown_words(ctx: &PostCtx, post: &str, block: &str, words: &str) -> (String, Vec<md::Ref>) {
    let refs = block_refs(ctx, post, block);
    match crate::sign_in_card::drawn(ctx, post, block, words) {
        cuts if cuts.is_empty() => (words.to_string(), refs),
        cuts => md::hide(words, &cuts, refs),
    }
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
            let o = r.object.as_option()?;
            // a file's link is the app's own pass's (md::link_assets, VEL-121), as Swift's PostRefs leaves it: its
            // `v` and `t` stay in the link
            if matches!(o.kind, Some(pb::__buffa::oneof::object_ref::Kind::File(_))) {
                return None;
            }
            Some(md::Ref {
                start: r.start.max(0) as usize,
                end: r.end.max(0) as usize,
                written: r.written.clone(),
                target: object_target(o, ctx)?,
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

// ---- code (PostBody.swift:185's PostCode, CodeBoxes.swift's file and diff boxes)

/// a code line's text: mono callout, 2 pt between lines (CodeBoxes.swift:41, PostBody.swift:191)
fn code_text(d: gpui::Div) -> gpui::Div {
    d.mono(TypeStyle::Callout).font_weight(FontWeight::NORMAL).line_height(relative(1.45))
}

/// the width of `digits` digits of mono callout, for a column of line numbers
fn digits_w(digits: usize) -> gpui::Rems {
    pt(TypeStyle::Callout.size() * 0.6 * digits.max(1) as f32)
}

/// added and removed lines' colour (the theme's syntax added and removed; vel63-token: done and alert stand in)
fn added(p: &Palette) -> Rgba {
    p.done
}
fn removed(p: &Palette) -> Rgba {
    p.alert
}

/// A button over a code block (PostBody.swift:270's CopyCode): its symbol and word in the caption, at least the 24 pt
/// target (HoverTarget), filled under the pointer and deeper pressed; `on` (a Wrap that's on) in the accent. `node`:
/// its accessibility node, where it's drawn (VEL-232).
fn code_button(p: &Palette, id: SharedString, symbol: &'static str, word: &'static str, on: bool, node: Option<(&PostCtx, u64)>) -> gpui::Stateful<gpui::Div> {
    let (tint, hover) = if on { (p.accent, alpha(p.accent, 0.22)) } else { (p.dim, alpha(p.text, Fill::HOVER_TARGET)) };
    div()
        .id(id)
        .relative()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .gap(pt(Space::XS))
        .px(pt(Space::S))
        .h(pt(Parts::HOVER_TARGET))
        .min_w(pt(Parts::HOVER_TARGET))
        .rounded(pt(Radius::CONTROL))
        .cursor_pointer()
        .typed(TypeStyle::Caption2, p)
        .text_color(tint)
        .when(on, |d| d.bg(alpha(p.accent, Fill::CHIP)))
        .hover(move |s| s.bg(hover))
        .active(move |s| s.bg(alpha(tint, 0.3)))
        .child(icon(symbol).size(TypeStyle::Caption2.size()).weight(FontWeight::SEMIBOLD).color(tint))
        .child(word)
        .when_some(node, |d, (ctx, n)| d.child(track(&ctx.rects, n)))
}

/// Copy over a code block: all of it to the clipboard
fn copy_button(p: &Palette, id: SharedString, text: String, node: Option<(&PostCtx, u64)>) -> AnyElement {
    code_button(p, id, "doc.on.doc", "Copy", false, node)
        .on_click(move |_, _, cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string(text.clone())))
        .into_any_element()
}

/// VEL-232: a post's code blocks' Wrap and Copy nodes: 70_000_000 up, 256 a post (its place among the drawn posts, as
/// the posts' own wrap), past the call cards' (60_000_000 + 290 × 8) and under the tables' (100_000_000).
pub const A_CODE0: u64 = 70_000_000;
pub const PER_POST_CODE: u64 = 256;
pub const CODE_RANGE: u64 = crate::post::WRAP as u64 * PER_POST_CODE;
/// a code block's Copy: the node after its Wrap
pub const PART_COPY: u64 = 1;
/// what VoiceOver says of them
pub const WRAP_LABEL: &str = "Wrap lines";
pub const COPY_LABEL: &str = "Copy code";

/// The Wrap node of the code in `region` (select.rs's: a block's `block * 1000 + i`) of the post whose first node is
/// `base` (post.rs's `base_of`): a post's first 8 blocks' first 16 pieces; past those, none.
pub fn code_node(base: u64, region: usize) -> Option<u64> {
    let (block, i) = (region / 1000, region % 1000);
    if block >= 8 || i >= 16 {
        return None;
    }
    let slot = base.saturating_sub(crate::post::A_POST0) / crate::post::PER_POST % crate::post::WRAP as u64;
    Some(A_CODE0 + slot * PER_POST_CODE + (block * 16 + i) as u64 * 2)
}

/// What a code block's Wrap and Copy nodes press, as it was drawn: its id, its words, its post's first node
#[derive(Clone, Debug)]
pub struct CodeNode {
    pub key: String,
    pub text: String,
    pub base: u64,
}

/// VEL-232: Wrap on or off for code block `key`, and its post measured again, since its height changes
pub fn toggle_wrap(ctx: &PostCtx, key: &str, base: Option<u64>, cx: &mut gpui::App) {
    {
        let mut s = ctx.state.borrow_mut();
        if !s.wrapped.remove(key) {
            s.wrapped.insert(key.to_string());
        }
    }
    match base.and_then(|b| ctx.seen.borrow().get(&b).copied()) {
        Some(ix) => (ctx.refresh)(ix, cx),
        None => (ctx.redraw)(cx),
    }
}

/// a code box's sideways scroll, kept in the posts' state by its id (VEL-232)
fn scroll_of(ctx: &PostCtx, id: &str) -> gpui::ScrollHandle {
    ctx.state.borrow_mut().scrolls.entry(id.to_string()).or_default().clone()
}

/// How wide a sideways box's fade is, at most a quarter of the box
const FADE_W: f32 = 28.;

/// Which of a sideways box's edges fade, (leading, trailing): each only while there's more beyond it. `scrolled` is
/// how far it's scrolled in, `max` how far it can go (VEL-122's open note).
pub fn fades(scrolled: f32, max: f32) -> (bool, bool) {
    (max > 0.5 && scrolled > 0.5, max > 0.5 && max - scrolled > 0.5)
}

/// VEL-232: rows that scroll sideways together when they're wider than their box. It's a flex row with its rows at
/// the start, so they keep their own width and it has something to scroll: as a block, they took the box's width,
/// gpui measured nothing past it, and the lines were cut at its edge. Only a sideways swipe (or shift+wheel) scrolls
/// it; the wheel's up and down go on to the thread. With `scroll`, its offset is kept there and an edge with more
/// beyond it fades into `bg`, its outer corners rounded as the box's.
fn sideways(bg: Rgba, id: &SharedString, scroll: Option<gpui::ScrollHandle>, rows: gpui::Div) -> AnyElement {
    let mut x = div().id(SharedString::from(format!("{id}-x"))).flex().items_start().w_full().overflow_x_scroll();
    x.style().restrict_scroll_to_axis = Some(true);
    let Some(h) = scroll else { return x.child(rows.flex_none().min_w_full()).into_any_element() };
    let x = x.track_scroll(&h);
    let fade = canvas(
        |_, _, _| (),
        move |b, _, window, _| {
            let (lead, trail) = fades(f32::from(-h.offset().x), f32::from(h.max_offset().width));
            let w = px(FADE_W).min(b.size.width / 4.);
            let r = pt(Radius::CONTROL).to_pixels(window.rem_size());
            let clear = gpui::Rgba { a: 0., ..bg };
            if trail {
                let at = gpui::Bounds::new(gpui::point(b.right() - w, b.top()), gpui::size(w, b.size.height));
                let g = gpui::linear_gradient(90., gpui::linear_color_stop(clear, 0.), gpui::linear_color_stop(bg, 1.));
                window.paint_quad(gpui::fill(at, g).corner_radii(gpui::Corners { bottom_right: r, ..Default::default() }));
            }
            if lead {
                let at = gpui::Bounds::new(b.origin, gpui::size(w, b.size.height));
                let g = gpui::linear_gradient(270., gpui::linear_color_stop(clear, 0.), gpui::linear_color_stop(bg, 1.));
                window.paint_quad(gpui::fill(at, g).corner_radii(gpui::Corners { bottom_left: r, ..Default::default() }));
            }
        },
    )
    .absolute()
    .top(px(0.))
    .left(px(0.))
    .right(px(0.))
    .bottom(px(0.));
    div().relative().w_full().child(x.child(rows.flex_none().min_w_full())).child(fade).into_any_element()
}

/// A box of code: a header on the theme's track, then its rows on the surface, which scroll sideways together
/// (CodeBoxes.swift:322's CodeBox). `rows` None: folded to its header.
fn code_box(p: &Palette, id: SharedString, header: AnyElement, rows: Option<gpui::Div>, scroll: Option<gpui::ScrollHandle>) -> AnyElement {
    div()
        .id(id.clone())
        .flex()
        .flex_col()
        .w_full()
        .rounded(pt(Radius::CONTROL))
        .bg(p.surface)
        .border_1()
        .border_color(p.edge)
        .overflow_hidden()
        .child(div().flex().items_center().gap(pt(Space::S)).px(pt(Space::S)).py(pt(6.)).bg(p.track).child(header))
        .when_some(rows, |d, r| d.child(sideways(p.surface, &id, scroll, r)))
        .into_any_element()
}

/// One row of a box: its numbers in a gutter, a marker, the code; tinted by what happened to it (CodeBoxes.swift:382)
#[allow(clippy::too_many_arguments)]
fn code_row(p: &Palette, numbers: &[Option<i64>], digits: usize, marker: Option<(&str, Rgba)>, text: &str, tint: Option<Rgba>, gutter: Option<Rgba>, dimmed: bool) -> gpui::Div {
    let mut nums = div().flex().flex_none().gap(pt(Space::S)).px(pt(Space::S)).text_color(p.dim);
    for n in numbers {
        nums = nums.child(div().w(digits_w(digits)).text_right().child(n.map(|n| n.to_string()).unwrap_or_default()));
    }
    let line = if text.is_empty() { " ".to_string() } else { text.replace('\t', "    ") };
    code_text(div())
        .flex()
        .whitespace_nowrap()
        .when_some(tint, |d, t| d.bg(t))
        .child(nums.when_some(gutter, |d, g| d.bg(g)))
        .when_some(marker, |d, (m, c)| d.child(div().flex_none().w(pt(14.)).text_center().text_color(c).child(m.to_string())))
        .child(div().pr(pt(Space::M)).when(marker.is_none(), |d| d.pl(pt(Space::XS))).when(dimmed, |d| d.text_color(p.dim)).child(line))
}

/// Lines of code. With a path or line numbers, a file's box (CodeBoxes.swift:176's CodeFileBox): its path over
/// numbered lines, the lines `picked` tinted in the highlight. Without, a post's fenced code (PostBody.swift:185):
/// its language and Copy over the lines, on the theme's track.
pub fn code_card(text: &str, language: Option<&str>, header: Option<&str>, first_line: Option<i32>, p: &Palette, id: SharedString) -> AnyElement {
    file_or_code(text, language, header, first_line, None, p, id, None)
}

/// A post's code (dd-posts, VEL-101): its words selectable by drag, as the post's run `region` (select.rs), with a
/// Wrap beside its Copy (VEL-232) whose nodes are numbered from its post's first, `base`.
pub fn code_card_in(text: &str, language: Option<&str>, p: &Palette, id: SharedString, sel: Option<(&Rc<PostCtx>, &str, usize, Option<u64>)>) -> AnyElement {
    file_or_code(text, language, None, None, None, p, id, sel)
}

#[allow(clippy::too_many_arguments)]
fn file_or_code(
    text: &str,
    language: Option<&str>,
    path: Option<&str>,
    first_line: Option<i32>,
    picked: Option<(i32, i32)>,
    p: &Palette,
    id: SharedString,
    sel: Option<(&Rc<PostCtx>, &str, usize, Option<u64>)>,
) -> AnyElement {
    let text = text.strip_suffix('\n').unwrap_or(text);
    let lines: Vec<&str> = text.split('\n').collect();
    let scroll = sel.map(|(ctx, ..)| scroll_of(ctx, &id));
    // VEL-232: its Wrap's node, and its Copy's after it
    let node = sel.and_then(|(ctx, _, region, base)| Some((&**ctx, code_node(base?, region)?)));
    if path.is_none() && first_line.is_none() && picked.is_none() {
        // VEL-232: wrapped, its lines wrap in the box and it grows; else they scroll sideways
        let wrap = sel.is_some_and(|(ctx, ..)| ctx.state.borrow().wrapped.contains(id.as_ref()));
        let mut col = code_text(div()).flex().flex_col().when(!wrap, |d| d.whitespace_nowrap()).px(pt(Space::M)).pb(pt(Space::S));
        match sel {
            // in a post: its words one run, selectable by drag as the post's words are (select.rs)
            Some((ctx, post, region, _)) => {
                let words = lines.iter().map(|l| l.replace('\t', "    ")).collect::<Vec<_>>().join("\n");
                let styled = gpui::StyledText::new(words.clone());
                let layout = styled.layout().clone();
                let (c, at) = (ctx.clone(), post.to_string());
                let color = crate::text::hsla(with_alpha(p.accent, 0.3));
                col = col.child(
                    div()
                        .relative()
                        .child(crate::select::behind(ctx, post, region, layout, words, color))
                        .on_mouse_down(gpui::MouseButton::Left, move |e, _, cx| crate::select::press(&c, &at, e, cx))
                        .child(styled),
                );
            }
            None => {
                for l in &lines {
                    col = col.child(div().child(if l.is_empty() { " ".to_string() } else { l.replace('\t', "    ") }));
                }
            }
        }
        return div()
            .id(id.clone())
            .flex()
            .flex_col()
            .w_full()
            .rounded(pt(Radius::CONTROL))
            .bg(p.track)
            .border_1()
            .border_color(p.edge)
            .overflow_hidden()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(pt(Space::S))
                    .pl(pt(Space::M))
                    .pr(pt(Space::XS))
                    .pt(pt(2.))
                    .when_some(language, |d, l| d.child(div().mono(TypeStyle::Caption2).text_color(p.dim).child(l.to_string())))
                    .child(div().flex_1())
                    .when_some(sel, |d, (ctx, .., base)| d.child(wrap_button(p, ctx, &id, text, wrap, base, node.map(|(_, n)| n))))
                    .child(copy_button(p, SharedString::from(format!("{id}-copy")), text.to_string(), node.map(|(ctx, n)| (ctx, n + PART_COPY)))),
            )
            .child(if wrap { div().w_full().child(col.w_full()).into_any_element() } else { sideways(p.track, &id, scroll, col) })
            .into_any_element();
    }
    let first = first_line.unwrap_or(1).max(0) as i64;
    let digits = (first + lines.len() as i64).to_string().len();
    let mut rows = div().flex().flex_col();
    for (i, l) in lines.iter().enumerate() {
        let n = first + i as i64;
        let on = picked.is_some_and(|(a, b)| n >= a as i64 && n <= b as i64);
        let (tint, gutter) = if on { (Some(alpha(p.highlight, Fill::CHIP)), Some(alpha(p.highlight, Fill::EDGE))) } else { (None, None) };
        rows = rows.child(code_row(p, &[Some(n)], digits, None, l, tint, gutter, false));
    }
    let header = div()
        .flex()
        .flex_1()
        .min_w_0()
        .items_center()
        .gap(pt(Space::S))
        .child(icon("doc.text").color(p.dim))
        .child(code_text(div()).font_weight(FontWeight::SEMIBOLD).min_w_0().truncate().child(path.unwrap_or(language.unwrap_or("")).to_string()))
        .child(div().flex_1())
        .when_some(picked, |d, (a, b)| {
            let words = if a == b { format!("line {a}") } else { format!("lines {a}–{b}") };
            d.child(div().flex_none().typed(TypeStyle::Caption, p).text_color(p.highlight).child(words))
        })
        .into_any_element();
    code_box(p, id, header, Some(rows), scroll)
}

/// VEL-232: a post's code's Wrap, left of its Copy (only in a post, which keeps its state): on, its lines wrap in the
/// box. Its node, and so its Copy's, is kept with what they press (`CodeNode`).
#[allow(clippy::too_many_arguments)]
fn wrap_button(p: &Palette, ctx: &Rc<PostCtx>, id: &SharedString, text: &str, on: bool, base: Option<u64>, node: Option<u64>) -> AnyElement {
    if let (Some(b), Some(n)) = (base, node) {
        ctx.code_nodes.borrow_mut().insert(n, CodeNode { key: id.to_string(), text: text.to_string(), base: b });
    }
    let (c, key) = (ctx.clone(), id.to_string());
    code_button(p, SharedString::from(format!("{id}-wrap")), "arrow.turn.down.left", "Wrap", on, node.map(|n| (&**ctx, n)))
        .on_click(move |_, _, cx| toggle_wrap(&c, &key, base, cx))
        .into_any_element()
}

/// A diff's line, numbered from its hunk's header
#[derive(Clone, Debug, PartialEq)]
pub enum DiffLine {
    Hunk(String),
    Note(String),
    Added(i64, String),
    Removed(i64, String),
    Context(i64, i64, String),
}

/// A unified diff's lines, each with its old and new numbers from the "@@ -a,b +c,d @@" before it
pub fn diff_lines(patch: &str) -> Vec<DiffLine> {
    let (mut old, mut new) = (0i64, 0i64);
    let mut out = vec![];
    let patch = patch.strip_suffix('\n').unwrap_or(patch);
    for l in patch.split('\n') {
        if let Some(rest) = l.strip_prefix("@@") {
            let num = |sign: char| {
                rest.split_whitespace().find_map(|w| w.strip_prefix(sign)).and_then(|w| w.split(',').next()).and_then(|n| n.parse::<i64>().ok())
            };
            old = num('-').unwrap_or(0);
            new = num('+').unwrap_or(0);
            out.push(DiffLine::Hunk(l.to_string()));
        } else if l.starts_with('\\') {
            out.push(DiffLine::Note(l.to_string()));
        } else if let Some(t) = l.strip_prefix('+') {
            out.push(DiffLine::Added(new, t.to_string()));
            new += 1;
        } else if let Some(t) = l.strip_prefix('-') {
            out.push(DiffLine::Removed(old, t.to_string()));
            old += 1;
        } else {
            out.push(DiffLine::Context(old, new, l.strip_prefix(' ').unwrap_or(l).to_string()));
            old += 1;
            new += 1;
        }
    }
    out
}

/// In a post, a changed file over this many lines starts folded to its header (CodeBoxes.swift:123)
pub const DIFF_FOLDS: usize = 20;

/// One changed file (CodeBoxes.swift:251's CodeDiffBox): a header with its status, path and +/− counts, then its
/// lines numbered old and new, added and removed ones tinted. `folded`: Some(true) folded to its header, Some(false)
/// open with a chevron, None no chevron.
fn diff_box(f: &pb::code::diff::FileDiff, p: &Palette, id: SharedString, folded: Option<bool>, scroll: Option<gpui::ScrollHandle>) -> gpui::Stateful<gpui::Div> {
    let lines = diff_lines(&f.patch);
    let digits = lines
        .iter()
        .map(|l| match l {
            DiffLine::Added(n, _) | DiffLine::Removed(n, _) => *n,
            DiffLine::Context(a, b, _) => (*a).max(*b),
            _ => 0,
        })
        .max()
        .unwrap_or(0)
        .to_string()
        .len();
    let (symbol, tone) = match f.status.as_str() {
        "added" => ("plus.square", added(p)),
        "removed" => ("minus.square", removed(p)),
        "renamed" | "copied" => ("arrow.right.square", p.dim),
        _ => ("square.and.pencil", p.dim),
    };
    let name = match f.previous_path.as_deref() {
        Some(was) if was != f.path => format!("{was} → {}", f.path),
        _ => f.path.clone(),
    };
    let header = div()
        .flex()
        .flex_1()
        .min_w_0()
        .items_center()
        .gap(pt(Space::S))
        .typed(TypeStyle::Callout, p)
        .when_some(folded, |d, folded| {
            d.child(icon(if folded { "chevron.right" } else { "chevron.down" }).size(TypeStyle::Caption.size()).weight(FontWeight::SEMIBOLD).color(p.dim))
        })
        .child(icon(symbol).color(tone))
        .child(code_text(div()).font_weight(FontWeight::SEMIBOLD).min_w_0().truncate().child(name))
        .child(div().flex_1())
        .child(div().flex_none().mono(TypeStyle::Callout).font_weight(FontWeight::NORMAL).text_color(added(p)).child(format!("+{}", f.additions.unwrap_or(0))))
        .child(div().flex_none().mono(TypeStyle::Callout).font_weight(FontWeight::NORMAL).text_color(removed(p)).child(format!("−{}", f.deletions.unwrap_or(0))))
        .into_any_element();
    let rows = (folded != Some(true)).then(|| {
        let mut rows = div().flex().flex_col();
        if f.patch.is_empty() {
            let words = if f.status == "renamed" && f.additions.unwrap_or(0) + f.deletions.unwrap_or(0) == 0 {
                "Renamed, with no changes."
            } else {
                "No diff to show: a binary file, or too big for GitHub to send."
            };
            return rows.child(div().p(pt(Space::S)).typed(TypeStyle::Caption, p).text_color(p.dim).child(words));
        }
        for l in &lines {
            rows = rows.child(match l {
                DiffLine::Hunk(t) => code_row(p, &[None, None], digits, None, t, Some(alpha(p.text, 0.05)), None, true),
                DiffLine::Note(t) => code_row(p, &[None, None], digits, None, t, None, None, true),
                DiffLine::Added(n, t) => {
                    code_row(p, &[None, Some(*n)], digits, Some(("+", added(p))), t, Some(alpha(added(p), 0.13)), Some(alpha(added(p), 0.22)), false)
                }
                DiffLine::Removed(n, t) => {
                    code_row(p, &[Some(*n), None], digits, Some(("−", removed(p))), t, Some(alpha(removed(p), 0.13)), Some(alpha(removed(p), 0.22)), false)
                }
                DiffLine::Context(a, b, t) => code_row(p, &[Some(*a), Some(*b)], digits, Some((" ", p.dim)), t, None, None, false),
            });
        }
        rows
    });
    div().id(SharedString::from(format!("{id}-box"))).w_full().child(code_box(p, id, header, rows, scroll))
}

/// A code block: a file's lines, or a diff's files with their patches. As a pane draws it: every file open.
pub fn code_view(c: &Code, p: &Palette, key: &SharedString) -> AnyElement {
    use pb::__buffa::oneof::code::Kind;
    match &c.kind {
        Some(Kind::Source(s)) => source_view(s, p, key),
        Some(Kind::Diff(d)) => {
            let mut col = div().flex().flex_col().gap(pt(Space::M));
            for (fi, f) in d.files.iter().enumerate() {
                col = col.child(diff_box(f, p, SharedString::from(format!("{key}-f{fi}")), None, None));
            }
            col.into_any_element()
        }
        None => div().into_any_element(),
    }
}

fn source_view(s: &pb::code::Source, p: &Palette, key: &SharedString) -> AnyElement {
    let picked = s.from_line.map(|a| (a, s.to_line.unwrap_or(a)));
    file_or_code(&s.text, s.language.as_deref(), s.path.as_deref(), s.first_line, picked, p, key.clone(), None)
}

/// dd-posts (VEL-101): a post's changed files over DIFF_FOLDS lines, each by the id its fold is kept under (the one
/// `post_code_view` gives it): what z opens and folds again (CodeBoxes.swift's FoldKeys).
pub fn long_files(post: &next_board::Post) -> Vec<String> {
    use pb::__buffa::oneof::code::Kind;
    let mut out = vec![];
    for (bi, b) in post.blocks.iter().enumerate() {
        if let Some(Family::Code(c)) = &b.family
            && let Some(Kind::Diff(d)) = &c.kind
        {
            for (fi, f) in d.files.iter().enumerate() {
                if diff_lines(&f.patch).len() > DIFF_FOLDS {
                    out.push(format!("{}-b{bi}-f{fi}", post.id));
                }
            }
        }
    }
    out
}

/// A code block in a post: a changed file over 20 lines starts folded to its header, and a click on a header folds or
/// opens it (CodeBoxes.swift:290, PaneBlocksView.swift:656's PaneDiff).
fn post_code_view(c: &Code, bx: &Bx, key: &SharedString, block_ix: usize) -> AnyElement {
    use pb::__buffa::oneof::code::Kind;
    let (p, ctx) = (bx.p, bx.ctx);
    // plain code, no file or lines to it: its words selectable by drag (dd-posts), the block's own run
    if let Some(Kind::Source(s)) = &c.kind
        && s.path.is_none()
        && s.first_line.is_none()
        && s.from_line.is_none()
    {
        return code_card_in(&s.text, s.language.as_deref(), p, key.clone(), Some((ctx, bx.post, block_ix * 1000, Some(bx.base))));
    }
    let Some(Kind::Diff(d)) = &c.kind else { return code_view(c, p, key) };
    let mut col = div().flex().flex_col().gap(pt(Space::M));
    for (fi, f) in d.files.iter().enumerate() {
        let id = format!("{key}-f{fi}");
        let long = diff_lines(&f.patch).len() > DIFF_FOLDS;
        let flipped = ctx.state.borrow().expanded.contains(&id);
        let folded = long != flipped;
        let (c2, index, id2) = (ctx.clone(), bx.index, id.clone());
        let scroll = scroll_of(ctx, &id);
        col = col.child(diff_box(f, p, SharedString::from(id), Some(folded), Some(scroll)).cursor_pointer().on_click(move |_, _, cx| {
            {
                let mut s = c2.state.borrow_mut();
                if !s.expanded.remove(&id2) {
                    s.expanded.insert(id2.clone());
                }
            }
            (c2.refresh)(index, cx);
        }));
    }
    col.into_any_element()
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

fn chart_view(c: &Chart, bx: &Bx, key: &SharedString, block: &str) -> AnyElement {
    let p = bx.p;
    // dd-files: a chart post's card opens in a window, by a button at its top right (chart_post.rs)
    let opens = bx.chart == Some(block);
    let t = table(c);
    // dd-posts (VEL-101): lines, areas, scatters, pies and heatmaps as the telemetry board draws them
    let plot = matches!(c.r#type.to_i32(), 2 | 3 | 5 | 6 | 8);
    let body = match c.r#type.to_i32() {
        7 => stat_body(c, &t, p),
        4 => bar_body(c, &t, p),
        _ if plot => plot_body(c, p, key),
        _ => table_body(c, &t, bx, key),
    };
    let stat = c.r#type.to_i32() == 7;
    if stat {
        // PaneBlocksView.swift:475's PaneStat: 12 pt in, at least 96 wide, on the status card of its tone (quiet
        // without one)
        let tone = c.tone.to_i32();
        let quiet = tone <= 1;
        let (fill, edge) = status_card(if quiet { p.dim } else { tone_color(p, tone) }, quiet, false, p);
        return div()
            .id(key.clone())
            .flex()
            .flex_col()
            .p(pt(Space::M))
            .min_w(pt(96.))
            .max_w(rems(16.0))
            .rounded(pt(Radius::CARD))
            .bg(fill)
            .border_1()
            .border_color(edge)
            .child(body)
            .when(opens, |d| d.relative().child(crate::chart_post::open_button(bx, block, key)))
            .into_any_element();
    }
    if !plot && c.r#type.to_i32() != 4 {
        // VEL-122: a table block is the posts' one table look (table.rs) with no card round it; its title, words
        // someone wrote, one line in headline semibold above it (a chart post's open button beside it)
        let (k, t) = (format!("{key}-block"), format!("{key}-title"));
        return div()
            .id(key.clone())
            .debug_selector(move || k.clone())
            .relative()
            .flex()
            .flex_col()
            .gap(rems(0.4))
            .max_w(rems(40.0))
            .when(!c.title.is_empty() || opens, |d| {
                d.child(
                    div()
                        .debug_selector(move || t.clone())
                        .typed(TypeStyle::Headline, p)
                        .font_weight(FontWeight::SEMIBOLD)
                        .when(opens, |d| d.flex().items_center().min_h(pt(28.)).pr(pt(32.)))
                        .child(c.title.clone()),
                )
            })
            .child(body)
            .when(opens, |d| d.child(crate::chart_post::open_button(bx, block, key)))
            .into_any_element();
    }
    div()
        .id(key.clone())
        .flex()
        .flex_col()
        .gap(pt(Space::S))
        .p(pt(Space::M))
        .rounded(pt(Radius::CARD))
        .bg(p.surface)
        .border_1()
        .border_color(p.edge)
        .max_w(rems(40.0))
        // a plot has no width of its own: the card's, up to its most
        .when(plot, |d| d.w_full())
        .when(!c.title.is_empty() && !stat, |d| d.child(div().typed(TypeStyle::Callout, p).child(c.title.clone())))
        .child(body)
        .when(opens, |d| d.relative().child(crate::chart_post::open_button(bx, block, key)))
        .into_any_element()
}

/// A line, area, scatter, pie or heatmap chart (ChartView.swift's marks): next-trace's `chart::draw`, the telemetry
/// board's, at its plot's height (200 pt); one with no rows says "No data" there.
fn plot_body(c: &Chart, p: &Palette, key: &SharedString) -> AnyElement {
    let id = format!("{key}-plot");
    div().debug_selector(move || id.clone()).w_full().h(rems(next_trace::chart::height(c))).child(next_trace::chart::draw(p, c)).into_any_element()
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
    let tone = c.tone.to_i32();
    let color = if tone <= 1 { p.accent } else { tone_color(p, tone) };
    // PaneStat (PaneBlocksView.swift:475): its label in caption secondary, its value in title2 semibold, and what
    // changed (`delta`) in caption medium in its tone; the rest beneath in caption secondary
    let mut col = div().flex().flex_col().gap(pt(2.));
    col = col.child(div().typed(TypeStyle::Caption, p).text_color(p.dim).truncate().child(c.title.clone()));
    col = col.child(div().typed(TypeStyle::Title2, p).truncate().child(value));
    // what sits beneath the number: the tooltip's fields, else the other columns
    let beneath: Vec<(String, Option<String>)> = match c.tooltip.as_option().filter(|t| !t.fields.is_empty()) {
        Some(tt) => tt.fields.iter().map(|f| (f.field.clone(), f.label.clone())).collect(),
        None => t.columns.iter().filter(|n| **n != field).map(|n| (n.clone(), None)).collect(),
    };
    for (name, label) in beneath {
        if let Some(cell) = column_ix(t, &name).and_then(|i| row.and_then(|r| r.get(i))) {
            let text = cell_text(cell, channel_of(c, &name).and_then(|ch| ch.format.as_option()));
            if !text.is_empty() {
                let delta = name == "delta" && tone > 1;
                col = col.child(
                    div()
                        .typed(TypeStyle::Caption, p)
                        .text_color(if delta { tone_color(p, tone) } else { p.dim })
                        .child(label.map(|l| format!("{l}: {text}")).unwrap_or(text)),
                );
            }
        }
    }
    if let (Some(max), Some(v)) = (c.options.as_option().and_then(|o| o.max).filter(|m| *m > 0.0), row.and_then(|r| r.get(vi)).and_then(Cell::num)) {
        col = col.child(
            div().mt(pt(Space::XS)).h(rems(0.35)).w_full().rounded_full().bg(p.track).child(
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
    // the header and the rows shown, as a post's own tables (table.rs: the Mac's one PostTable for both), its cells'
    // words as markdown; too wide, it scrolls sideways
    let header: Vec<md::Inline> =
        t.columns.iter().map(|name| md::inline(&channel_of(c, name).and_then(|ch| ch.label.clone()).unwrap_or_else(|| name.clone()))).collect();
    let rows: Vec<Vec<md::Inline>> = t
        .rows
        .iter()
        .take(shown)
        .map(|r| {
            (0..t.columns.len())
                .map(|i| {
                    let f = channel_of(c, &t.columns[i]).and_then(|ch| ch.format.as_option());
                    md::inline(&r.get(i).map(|v| cell_text(v, f)).unwrap_or_default())
                })
                .collect()
        })
        .collect();
    let align = vec![md::Align::Leading; header.len()];
    let table = crate::table::table(header, rows, align, p, bx.ctx, key.to_string(), true);
    let mut sideways = div().id(SharedString::from(format!("{key}-scroll"))).flex().flex_col().items_start().overflow_x_scroll();
    // only a sideways swipe scrolls it: the wheel's up and down go on to the thread
    sideways.style().restrict_scroll_to_axis = Some(true);
    let mut col = div().flex().flex_col().typed(TypeStyle::Body, p).child(sideways.child(table));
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
    list_rows(l, bx, key, &|_, _, el| el)
}

/// `list_view`, each row as `row` makes it from the drawer's (its place and its item): a pane's row that taps or has a
/// menu, as a control (next-panes' inputs.rs).
pub fn list_rows(
    l: &List,
    bx: &Bx,
    key: &SharedString,
    row: &dyn Fn(usize, &pb::list::Item, gpui::Stateful<gpui::Div>) -> gpui::Stateful<gpui::Div>,
) -> AnyElement {
    let p = bx.p;
    let ctx = bx.ctx;
    let id = format!("{key}-all");
    let all = ctx.state.borrow().expanded.contains(&id);
    let limit = l.limit.filter(|n| *n > 0).map(|n| n as usize);
    // EXT-231: with `page` too, the spawn roster's pager: `limit` rows, then "Show N more" opens pages of `page`
    let paged = limit.zip(l.page.filter(|n| *n > 0).map(|n| (n as usize).min(100)));
    let shown = match (paged, limit) {
        (Some((few, per)), _) => {
            let (s, k): (_, &str) = (ctx.state.borrow(), key.as_ref());
            let open = s.expanded.contains(&crate::roster::open_key(k));
            crate::roster::shown_in(l.items.len(), open, s.roster_page.get(k).copied().unwrap_or(0), few, per)
        }
        (None, Some(n)) if !all => 0..l.items.len().min(n),
        _ => 0..l.items.len(),
    };
    let style = l.style.to_i32();
    let now = fmt::now();
    let mut col = div().flex().flex_col().gap(rems(if style == 2 { 0.5 } else { 0.0 }));
    let base = Base::new(p);
    for (i, it) in l.items.iter().enumerate().skip(shown.start).take(shown.len()) {
        let sub = it
            .markdown
            .as_deref()
            .or(it.subtitle.as_deref())
            .map(|s| rich(SharedString::from(format!("{key}-{i}-s")), &md::inline(s), &base.clone().color(p.dim), p, ctx, None));
        let title = rich(SharedString::from(format!("{key}-{i}-t")), &md::inline(&it.title), &base.clone().bold(), p, ctx, None);
        let when = it.at.as_option().map(|t| fmt::time(t.seconds, now));
        let who = it.who.as_option().map(|w| ctx.member_handle(&w.id, &w.name));
        let tone = tone_color(p, it.tone.to_i32());
        // a badge with no tone is in the secondary colour (PaneBlocksView.swift:620)
        let bcol = if it.tone.to_i32() == 0 { p.dim } else { tone };
        let badge = || it.badge.clone().map(|b| pill(b, bcol));
        let link = it.link.clone();
        let c2 = ctx.clone();
        let el = div()
            .id(SharedString::from(format!("{key}-{i}")))
            .debug_selector(|| format!("list-row {key}-{i}"))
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
            .when(style == 1 && i > shown.start, |d| d.border_t_1().border_color(p.edge))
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
        col = col.child(row(i, it, el));
    }
    if let Some((few, per)) = paged {
        col = col.children(crate::roster::pager(key, l.items.len(), few, per, ctx, bx.index, p));
    } else if limit.is_some_and(|n| l.items.len() > n) {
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
/// A Files block: one file as a card, several as a grid of tiles (tiles.rs, dd-files VEL-102).
pub fn files_view(f: &Files, bx: &Bx, block_ix: usize) -> AnyElement {
    crate::tiles::files_view(f, bx, block_ix)
}

// ---- asks

#[allow(clippy::too_many_arguments)]
fn button(p: &Palette, id: SharedString, node: Option<(&Rc<PostCtx>, u64)>, label: String, on: bool, enabled: bool, primary: bool, ringed: bool, f: impl Fn(&mut gpui::App) + 'static) -> AnyElement {
    button_of(p, id, node, label, on, enabled, primary, true, ringed, f)
}

/// `button`, or with `wraps` false one sized to its words on one line, for buttons side by side (a permission's Approve
/// and Not now): a label that wraps has no width of its own, so a row of them would squeeze each to its padding.
/// `ringed`: h/l have it (VEL-178), drawn with the ring round it as a chip or a file is.
#[allow(clippy::too_many_arguments)]
fn button_of(p: &Palette, id: SharedString, node: Option<(&Rc<PostCtx>, u64)>, label: String, on: bool, enabled: bool, primary: bool, wraps: bool, ringed: bool, f: impl Fn(&mut gpui::App) + 'static) -> AnyElement {
    let selector = format!("ask-button {id}");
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
        .debug_selector(move || selector)
        .when(wraps, |d| d.min_w_0())
        .when(!wraps, |d| d.flex_none())
        .when(on, |d| d.font_weight(FontWeight::SEMIBOLD))
        .when(!enabled, |d| d.opacity(0.55))
        .when(enabled, |d| d.cursor_pointer().on_click(move |_, _, cx| f(cx)))
        .when_some(node, |d, (ctx, id)| d.child(track(&ctx.rects, id)).when(ringed, |d| d.child(crate::ring::mark(ctx, p, false, 1.))))
        // a long option wraps inside its row rather than running past the card
        .child(if wraps { div().flex_1().min_w_0().child(label) } else { div().whitespace_nowrap().child(label) })
        .into_any_element()
}

/// Whether the reader is one the decision waits on (or it names nobody), as DecisionCard.swift's `yours`: by member id
/// first, then by handle. Who you are is read from the board as the card draws, not from when the thread was opened:
/// a board that learns it late (its first load failed, VEL-170) makes the options clickable the next frame. Not
/// known yet: not yours, so nothing is sent that core would refuse.
pub(crate) fn decides_me(decides: &[pb::MemberRef], ctx: &PostCtx) -> bool {
    let (me, me_id) = {
        let b = ctx.board.borrow();
        (b.me(), b.me_id())
    };
    decides.is_empty()
        || decides.iter().any(|m| {
            (!me_id.is_empty() && m.id == me_id) || (!me.is_empty() && (m.name == me || ctx.member_handle(&m.id, &m.name) == me))
        })
}

fn ask_view(a: &Ask, bx: &Bx, key: &SharedString) -> AnyElement {
    use pb::__buffa::oneof::ask::Kind;
    let (p, ctx) = (bx.p, bx.ctx);
    let state = a.state.to_i32();
    let me_decides = decides_me(&a.decides, ctx);
    let open = state == 1;
    let asker = ctx.member_handle(&a.asker.as_option().map(|m| m.id.clone()).unwrap_or_default(), &a.asker.as_option().map(|m| m.name.clone()).unwrap_or_default());
    let who: Vec<String> = a.decides.iter().map(|m| format!("@{}", ctx.member_handle(&m.id, &m.name))).collect();
    // MB-944: an ask that's no longer open says so in one line, who answered or why it closed, and when ("Answered by
    // @x, 13:01", "Closed: asked again below, 05:01"), its options dimmed: before, a closed card's options only went dim, which read as broken
    let closed = next_board::posts::closed_why(a, |m| ctx.member_handle(&m.id, &m.name));
    let status = match (state, &closed) {
        (1, _) if who.is_empty() => format!("@{asker} is waiting for an answer"),
        (1, _) => format!("@{asker} is waiting on {}", who.join(", ")),
        (_, Some((line, Some(at)))) => format!("{line}, {}", crate::fmt::time(*at, crate::fmt::now())),
        (_, Some((line, None))) => line.clone(),
        _ => String::new(),
    };
    // MB-944: a tap core turned down (it closed first, most often) says so here, where it was made, not only on the
    // status line: before, the card went back as it was and the tap looked lost
    let refused = ctx.board.borrow().answer_refused(bx.post);
    let mut col = card(p).id(key.clone()).max_w(rems(36.0));
    match &a.kind {
        Some(Kind::Choice(c)) => {
            let chosen = a.answer.as_option().and_then(|x| x.choice);
            // VEL-158, VEL-178: the option ringed (by its number key, or h/l), filled, until ↩ sends it or Esc lets go
            let ring_on = |id: &str| open && me_decides && crate::ring::is_ringed(ctx, bx.post, id);
            let picked = (1..=c.options.len() as i32).find(|n| ring_on(&crate::ring::option_id(*n)));
            for (i, opt) in c.options.iter().enumerate() {
                let n = i as i32 + 1;
                let on = chosen == Some(n);
                let rec = c.pick == Some(n) && open;
                let pick = picked == Some(n);
                let (c2, post) = (ctx.clone(), bx.post.to_string());
                let label = format!("{n}  {opt}{}{}{}", if rec { "  ★ recommended" } else { "" }, if on { "  ✓" } else { "" }, if pick { "  ↩ to send" } else { "" });
                col = col.child(button(
                    p,
                    SharedString::from(format!("{key}-o{i}")),
                    Some((ctx, bx.base + OFF_OPTION + (i.min(4)) as u64)),
                    label,
                    on || rec,
                    open && me_decides,
                    pick,
                    pick,
                    move |cx| c2.emit(PostEvent::Answer { post: post.clone(), option: n }, cx),
                ));
            }
            // Other…: your own words as the answer, in the reply box (DecisionCard.swift's yourWords). An open card holds
            // its line from the first frame, empty while it isn't yours: a board that learns late who you are (VEL-170)
            // only fills it, so the card keeps its height and its options stay where the pointer is. Before, the line
            // came in then, the card grew by it and the list moved the options (23px on the Air) under a click aimed at one.
            if open {
                let (c3, post) = (ctx.clone(), bx.post.to_string());
                let k = key.clone();
                let ringed = ring_on(crate::ring::OTHER_ID);
                col = col.child(
                    div()
                        .id(SharedString::from(format!("{key}-other")))
                        .relative()
                        .when(ringed, |d| d.child(crate::ring::mark(ctx, p, false, 0.)))
                        .debug_selector(move || if me_decides { format!("decision-other {k}") } else { format!("decision-other-held {k}") })
                        .pl(pt(8.))
                        .text_size(rems(0.8125))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(p.accent)
                        .when(me_decides, |d| d.cursor_pointer().child("Other…").on_click(move |_, _, cx| c3.emit(PostEvent::Other { post: post.clone() }, cx)))
                        .when(!me_decides, |d| d.invisible().child("\u{a0}")),
                );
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
                // the rule wraps, at most 6 lines, on a faint box (PermissionCard.swift's `Text(p.rule)`, lineLimit 6): not
                // a code card, whose one line runs sideways for a long rule (VEL-97)
                .child(
                    div()
                        .id(SharedString::from(format!("{key}-rule")))
                        .debug_selector(|| format!("permission-rule {key}"))
                        .w_full()
                        .min_w_0()
                        .px(pt(8.))
                        .py(pt(6.))
                        .rounded(pt(Radius::CONTROL))
                        .bg(with_alpha(p.text, 0.05))
                        .child(code_text(div()).text_color(if open { p.text } else { p.dim }).line_clamp(6).child(pm.rule.clone())),
                )
                .when(!pm.why.is_empty(), |d| d.child(small(p, pm.why.clone())));
            if open && !ctx.board.borrow().signs() {
                // no key to sign with: where to approve it instead of buttons that can't work (PermissionCard.swift's `buttons`)
                col = col.child(small(p, format!("{}.", next_board::posts::NO_KEY)).debug_selector(|| format!("permission-nokey {key}")));
            } else if open {
                let (c1, c2, post) = (ctx.clone(), ctx.clone(), bx.post.to_string());
                let post2 = post.clone();
                col = col.child(
                    div()
                        .flex()
                        .gap(rems(0.5))
                        .child(button_of(p, SharedString::from(format!("{key}-ok")), Some((ctx, bx.base + OFF_APPROVE)), "Approve".into(), false, me_decides, true, false, me_decides && crate::ring::is_ringed(ctx, bx.post, crate::ring::APPROVE_ID), move |cx| {
                            c1.emit(PostEvent::Decide { post: post.clone(), approve: true }, cx)
                        }))
                        .child(button_of(p, SharedString::from(format!("{key}-no")), Some((ctx, bx.base + OFF_DECLINE)), "Not now".into(), false, me_decides, false, false, me_decides && crate::ring::is_ringed(ctx, bx.post, crate::ring::DECLINE_ID), move |cx| {
                            c2.emit(PostEvent::Decide { post: post2.clone(), approve: false }, cx)
                        })),
                );
            } else if let Some(r) = pm.result.clone() {
                col = col.child(small(p, r));
            }
        }
        // VEL-181: an agent's form, its Continue opening it in a panel beside the thread (secret_ask.rs)
        Some(Kind::Secret(_)) => return crate::secret_ask::card(a, bx, key),
        Some(Kind::Question(q)) => {
            col = col.child(div().text_size(rems(0.875)).child(q.text.clone()));
            let (answer, chosen) = (a.answer.as_option(), next_board::posts::question_chosen(a));
            for (i, o) in q.options.iter().enumerate() {
                let n = i as i32 + 1;
                let on = chosen == Some(n);
                let (c2, post) = (ctx.clone(), bx.post.to_string());
                col = col.child(button(p, SharedString::from(format!("{key}-q{i}")), Some((ctx, bx.base + OFF_OPTION + (i.min(4)) as u64)), format!("{}  {}{}", o.key, o.label, if on { "  ✓" } else { "" }), on, open && me_decides, false, open && me_decides && crate::ring::is_ringed(ctx, bx.post, &crate::ring::option_id(n)), move |cx| {
                    c2.emit(PostEvent::Answer { post: post.clone(), option: n }, cx)
                }));
            }
            // no machine or pane to sign for (with a key to sign with): say so, where Swift says nothing
            // held, empty, while it isn't yours, as Other… is: the card's height doesn't change when who you are arrives
            if open && ctx.board.borrow().signs() && !next_board::posts::signs_answer(q, &ctx.board.borrow().nodes()) {
                col = col.child(if me_decides {
                    small(p, format!("{}.", next_board::posts::UNSIGNED)).debug_selector(|| format!("question-unsigned {key}"))
                } else {
                    small(p, format!("{}.", next_board::posts::UNSIGNED)).invisible().debug_selector(|| format!("question-unsigned-held {key}"))
                });
            }
            // who chose what, as Swift's QuestionCard says it
            if let (2, Some(ans), Some(n)) = (state, answer, chosen) {
                let by = ans.by.as_option().map(|m| ctx.member_handle(&m.id, &m.name)).unwrap_or_default();
                let label = q.options.get((n - 1) as usize).map(|o| o.label.clone()).unwrap_or_default();
                return col.child(small(p, format!("@{by} chose “{label}”"))).into_any_element();
            }
        }
        None => {}
    }
    let key2 = key.clone();
    col.when_some(refused, |c, line| c.child(small(p, line).text_color(p.alert).debug_selector(move || format!("ask-refused {key2}"))))
        .child(small(p, status).debug_selector({
            let k = key.clone();
            move || format!("ask-status {k}")
        }))
        .into_any_element()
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
    // MB-1153: one look for a spawn's state everywhere: the same dot and words as its roster row (roster::live_view)
    let (words, mark, _, strong) = crate::roster::live_look(s, p);
    let task = s.task.clone().filter(|t| !t.is_empty() && !despawned);
    let note = s.note.clone().filter(|n| !n.is_empty());
    let folder = s.folder.clone().filter(|f| !f.is_empty());
    let folds = task.is_some() || note.is_some() || folder.is_some();
    let id = format!("{key}-open");
    let open = folds && ctx.state.borrow().expanded.contains(&id);
    let kind = s.label.clone().or(s.harness.clone()).filter(|k| !k.is_empty());
    let machine = s.machine.as_option().map(|m| m.name.clone()).filter(|m| !m.is_empty());
    let dot = || div().text_color(p.faint).child("·");

    // the handle and the state keep their room; what it runs and where give way first (SpawnCard.swift's layoutPriority:
    // 3 for those two, 1 for its kind and its machine chip). They're one piece, with the "·" after it: as the line
    // narrows its kind and machine name end in "…". Where even that can't fit, a piece goes whole, never half a word
    // (Mail drops a whole piece of a row too): its kind first, then "on" and the chip with the "·", so the line reads
    // "@handle · Ready". The line measures itself as it's laid out (`SpawnLine::fit`) and is drawn again if that changed.
    let fit_id = format!("{key}-fit");
    let fit = ctx.state.borrow().spawn_fit.get(&fit_id).copied().unwrap_or(FIT_ALL);
    let shown_kind = kind.clone().filter(|_| fit == FIT_ALL);
    let shown_machine = machine.clone().filter(|_| fit != FIT_NONE);
    let runs = (shown_kind.is_some() || shown_machine.is_some()).then(|| {
        div()
            .debug_selector(|| format!("spawn-runs {key}"))
            .flex()
            .min_w_0()
            .overflow_hidden()
            .items_center()
            .gap(pt(6.))
            .when_some(shown_kind, |d, k| d.child(div().debug_selector(|| format!("spawn-kind {key}")).min_w(pt(KIND_LEAST)).truncate().text_color(p.dim).child(k)))
            .when_some(shown_machine, |d, m| d.child(div().flex_none().text_color(p.dim).child("on")).child(machine_chip(&m, p, key)))
            .child(dot())
    });
    let measure = {
        let need = SpawnLine { handle: format!("@{handle}"), words, dot: mark != crate::roster::Dot::None, strong, kind: kind.is_some(), machine: machine.is_some(), folds };
        let (c2, index) = (ctx.clone(), bx.index);
        canvas(
            move |bounds, window, cx| {
                let want = need.fit(bounds.size.width, window);
                let mut s = c2.state.borrow_mut();
                if s.spawn_fit.get(&fit_id).copied().unwrap_or(FIT_ALL) != want {
                    s.spawn_fit.insert(fit_id, want);
                    let refresh = c2.refresh.clone();
                    cx.defer(move |cx| refresh(index, cx));
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full()
    };
    let line = div()
        .relative()
        .flex()
        .min_w_0()
        .items_center()
        .gap(pt(6.))
        .typed(TypeStyle::Callout, p)
        .child(crate::post::face(&handle, &name, true, 18., p).when(despawned, |d| d.opacity(0.5)))
        .child(div().flex_none().font_weight(FontWeight::SEMIBOLD).child(format!("@{handle}")))
        .child(dot())
        .children(runs)
        .child(div().debug_selector(|| format!("spawn-state {key}")).flex().flex_none().child(crate::roster::live_view(s, key, p, crate::reduce_motion())))
        .child(div().flex_1())
        .when(folds, |d| {
            d.child(icon(if open { "chevron.down" } else { "chevron.right" }).size(TypeStyle::Caption2.size()).weight(FontWeight::SEMIBOLD).color(p.faint))
        })
        .child(measure);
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
            // one line, clipped at the card's edge: `.truncate()` keeps its first layout, measured before the card's
            // width is known, and a short folder came out as a lone "…" (VEL-65)
            .when_some(folder.clone(), |d, f| d.child(div().mono(TypeStyle::Caption).text_color(p.dim).whitespace_nowrap().overflow_hidden().child(f)))
    });
    div()
        .debug_selector(|| format!("spawn-card {key}"))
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

/// The narrowest a machine chip goes, in points: its icon (Caption2, 10.5), its padding (6 each side) and its edge
const CHIP_LEAST: f32 = 24.5;
/// The narrowest a spawn's kind goes, in points: a letter and its "…"
const KIND_LEAST: f32 = 24.;
/// How much of a spawn card's line fits its width: all of it, all but its kind, or neither its kind nor its machine
const FIT_ALL: u8 = 0;
const FIT_NO_KIND: u8 = 1;
const FIT_NONE: u8 = 2;

/// What a spawn card's line holds, to measure how much of it fits
struct SpawnLine {
    handle: String,
    words: &'static str,
    /// its state has a dot before its words, and its words are semibold (roster::live_look)
    dot: bool,
    strong: bool,
    kind: bool,
    machine: bool,
    folds: bool,
}

impl SpawnLine {
    /// At the line's width, in its own text (Callout): all of it if its kind and chip fit at their narrowest; else all
    /// but its kind if "on" and the chip's icon fit; else neither, the handle and the state alone.
    fn fit(&self, width: Pixels, window: &mut Window) -> u8 {
        let rem = window.rem_size();
        let at = |points: f32| pt(points).to_pixels(rem);
        let ts = window.text_style();
        let size = ts.font_size.to_pixels(rem);
        let wide = |text: &str, weight: FontWeight, window: &mut Window| {
            let run = TextRun { len: text.len(), font: Font { weight, ..ts.font() }, color: ts.color, background_color: None, underline: None, strikethrough: None };
            window.text_system().shape_line(SharedString::from(text.to_string()), size, &[run], None).width
        };
        let gap = at(6.);
        let dot = wide("·", ts.font_weight, window);
        // without the piece: its face, @handle, "·", its state (dot, 6 pt, words), the spacer, the chevron, their gaps
        let items = 5 + self.folds as usize;
        let mark = if self.dot { at(Parts::DOT + 6.) } else { px(0.) };
        let state = mark + wide(self.words, if self.strong { FontWeight::SEMIBOLD } else { ts.font_weight }, window);
        let chevron = if self.folds { at(TypeStyle::Caption2.size() * 1.2) } else { px(0.) };
        let fixed = at(18.) + wide(&self.handle, FontWeight::SEMIBOLD, window) + dot + state + chevron + gap * (items - 1) as f32;
        // what's left for the piece, past its own gap, with 2 px to spare
        let room = width - fixed - gap - px(2.);
        let on = if self.machine { wide("on", ts.font_weight, window) } else { px(0.) };
        let least = |kind: bool| {
            let n = 1 + kind as usize + if self.machine { 2 } else { 0 };
            let kind_w = if kind { at(KIND_LEAST) } else { px(0.) };
            let machine_w = if self.machine { on + at(CHIP_LEAST) } else { px(0.) };
            dot + kind_w + machine_w + gap * (n - 1) as f32
        };
        if room >= least(self.kind) {
            FIT_ALL
        } else if self.kind && self.machine && room >= least(false) {
            FIT_NO_KIND
        } else {
            FIT_NONE
        }
    }
}

/// A machine as a small chip (RefLink.swift:342's RefChip, small): its icon and name in the accent, on the accent at
/// 16% with an edge at 35%. In a line too narrow for it, it gives way and its name ends in "…", as the Mac's chip does.
fn machine_chip(name: &str, p: &Palette, key: &str) -> AnyElement {
    div()
        .debug_selector(|| format!("spawn-machine {key}"))
        .flex()
        // no narrower than its icon, so "on" never points at nothing (spawn_view drops the chip whole before that)
        .min_w(pt(CHIP_LEAST))
        .overflow_hidden()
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
        .child(div().min_w_0().truncate().mono(TypeStyle::Caption).font_weight(FontWeight::MEDIUM).child(name.to_string()))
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

#[cfg(test)]
mod tests {
    use gpui::{TestAppContext, px};
    use next_board::Post;
    use serde_json::json;

    use crate::ThreadView;
    use crate::text::PAINTED;

    /// The words the post's `rich` runs painted, each with how many lines they were wrapped to and how many fit the
    /// height they were given, drawn in a window `width` wide: at rest, landed on (marked), or under a "N new" line too.
    fn drawn(cx: &mut TestAppContext, blocks: &serde_json::Value, width: f32, landed: bool, new: bool) -> Vec<(String, usize, usize)> {
        let post = |id: &str, at: &str, blocks: serde_json::Value| -> Post {
            serde_json::from_value(json!({"id": id, "channel": {"id": "ch_30003"}, "author": {"id": "mem_20805", "name": "velocity"},
                "createdAt": at, "blocks": blocks}))
            .unwrap()
        };
        cx.update(|cx| next_theme::install(cx, "day"));
        let mut f = next_board::FixtureBoard::new();
        f.arrive(post("post_79601", "2026-11-12T04:00:00Z", json!([{"text": {"markdown": "One before it."}}])));
        f.arrive(post("post_79602", "2026-11-12T04:01:00Z", blocks.clone()));
        let board: next_board::SharedBoard = std::rc::Rc::new(std::cell::RefCell::new(f));
        let (view, vcx) = cx.add_window_view(|_, cx| ThreadView::new(board, "ch_30003", cx));
        vcx.simulate_resize(gpui::size(px(width), px(1600.)));
        view.update(vcx, |v, cx| {
            if new {
                v.mark_new_in_draw(1);
                assert_eq!(v.new_line().map(|(id, _)| id.to_string()), Some("post_79602".into()));
            }
            if landed {
                let at = v.posts().iter().position(|p| p.id == "post_79602").unwrap();
                v.land(at, cx);
            }
        });
        for _ in 0..2 {
            vcx.run_until_parked();
            PAINTED.with_borrow_mut(Vec::clear);
            vcx.update(|window, cx| window.draw(cx).clear());
        }
        PAINTED.with_borrow_mut(std::mem::take)
            .into_iter()
            .map(|(words, layout)| {
                let lines = layout.wrapped_text().lines().count();
                (words, lines, (f32::from(layout.bounds().size.height) / f32::from(layout.line_height())).round() as usize)
            })
            .collect()
    }

    /// VEL-187: a post with a list, alone, among words and over a diff wider than any panel, paints each run of words in
    /// as many lines as its place has room for: in a wide window and a narrow panel, at rest, marked (landed on), and
    /// either under the "N new" line. Marked and under the line, its list's rows were painted from a layout measured at
    /// no width: a character a line, over the blocks below (the mark's block was measured again with no width, after the
    /// post was laid out).
    #[gpui::test]
    fn a_marked_posts_list_under_the_new_line_is_painted_as_wide_as_its_row(cx: &mut TestAppContext) {
        let long = "let sum = rows.iter().filter(|r| r.open).map(|r| r.width + r.gap).fold(0, |a, b| a + b) + margin + border + padding; ".repeat(3);
        let list = json!({"list": {"style": "STYLE_ROWS", "items": [
            {"id": "a", "title": "Orchard: the gate opens on the left", "subtitle": "Three crates wide, checked twice, and the hinge was oiled"},
            {"id": "b", "title": "Meadow: the path keeps to the wall", "subtitle": "Shorter than the old one by a field, with a stile where it runs"}]}});
        let words = json!({"text": {"markdown": "Both, as they stand.\n\n- one way round the pond\n- another way round the pond\n\nThe line that changed:"}});
        let diff = json!({"code": {"diff": {"files": [{"path": "src/rows.rs", "status": "modified", "additions": 1, "deletions": 1,
            "patch": format!("@@ -1,1 +1,1 @@\n-{long}\n+{long}")}]}}});
        let after = json!({"text": {"markdown": "And what it was like after that, in enough words to take more than one line of a post's column at any width it has."}});
        let mut wrong = vec![];
        for (name, blocks) in [
            ("a list alone", json!([list])),
            ("a list and words", json!([words, list, after])),
            ("a list and a wide diff", json!([words, list, words, diff, after])),
        ] {
            for width in [1400., 900., 700., 420., 320.] {
                for (landed, new) in [(false, false), (true, false), (false, true), (true, true)] {
                    let drawn = drawn(cx, &blocks, width, landed, new);
                    let rows = drawn.iter().filter(|(w, ..)| w.starts_with("Orchard") || w.starts_with("Meadow")).count();
                    assert_eq!(rows, 2, "{name}, {width} wide: its rows are painted: {drawn:?}");
                    wrong.extend(drawn.into_iter().filter(|(_, lines, room)| lines != room).map(|(w, lines, room)| {
                        format!("{name}, {width} wide, landed {landed}, new {new}: {lines} lines in room for {room}: {w:?}")
                    }));
                }
            }
        }
        assert!(wrong.is_empty(), "{} runs of words painted in lines their place has no room for:\n{}", wrong.len(), wrong.join("\n"));
    }
}
