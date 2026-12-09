//! Words on screen: an `Inline` as one wrapped, clickable run of styled text, and the markdown blocks around it.

use std::collections::BTreeSet;
use std::ops::Range;
use std::rc::Rc;

use gpui::{
    AnyElement, App, Font, FontStyle, FontWeight, Hsla, InteractiveText, IntoElement, Rgba, SharedString, StrikethroughStyle,
    StyledText, TextRun, UnderlineStyle, canvas, div, prelude::*, px, rems,
};
use next_theme::Palette;
use next_theme::tokens::{TypeStyle, Typed};

use crate::ctx::{PostCtx, PostEvent, TextRegion};
use crate::md::{self, Block, Inline, SpanKind};

/// code, times and ids: Geist Mono, as Type.swift's `.mono` styles
pub const MONO: &str = next_theme::tokens::MONO;

pub fn hsla(c: Rgba) -> Hsla {
    c.into()
}

pub fn with_alpha(mut c: Rgba, a: f32) -> Rgba {
    c.a = a;
    c
}

/// How a run of words starts out: the theme's face, a weight, a colour.
#[derive(Clone)]
pub struct Base {
    pub family: SharedString,
    pub weight: FontWeight,
    pub italic: bool,
    pub color: Rgba,
}

impl Base {
    pub fn new(p: &Palette) -> Base {
        Base { family: p.font.family().into(), weight: FontWeight::NORMAL, italic: false, color: p.text }
    }
    pub fn color(mut self, c: Rgba) -> Base {
        self.color = c;
        self
    }
    pub fn bold(mut self) -> Base {
        self.weight = FontWeight::SEMIBOLD;
        self
    }
}

#[derive(Default, Clone, Copy)]
struct Flags {
    bold: bool,
    italic: bool,
    strike: bool,
    code: bool,
    link: bool,
    pill: bool,
    mention: bool,
    mine: bool,
}

/// The runs a text is drawn with: one per stretch where the same styles apply.
pub fn runs(inl: &Inline, base: &Base, p: &Palette, me: &str) -> Vec<TextRun> {
    let len = inl.text.len();
    let mut cuts: BTreeSet<usize> = BTreeSet::from([0, len]);
    for s in &inl.spans {
        cuts.insert(s.range.start);
        cuts.insert(s.range.end);
    }
    let cuts: Vec<usize> = cuts.into_iter().collect();
    let mut out = vec![];
    for w in cuts.windows(2) {
        let (a, b) = (w[0], w[1]);
        if a == b {
            continue;
        }
        let mut f = Flags::default();
        for s in inl.spans.iter().filter(|s| s.range.start <= a && b <= s.range.end) {
            match &s.kind {
                SpanKind::Bold => f.bold = true,
                SpanKind::Italic => f.italic = true,
                SpanKind::Strike => f.strike = true,
                SpanKind::Code => f.code = true,
                SpanKind::Link(u) if u.starts_with("pm:") => {
                    f.link = true;
                    f.pill = true;
                }
                SpanKind::Link(_) => f.link = true,
                SpanKind::Mention(h) => {
                    f.mention = true;
                    f.mine = h == me;
                }
            }
        }
        let mut color = base.color;
        let mut background = None;
        if f.link || f.pill {
            color = p.accent;
        }
        if f.pill {
            background = Some(hsla(with_alpha(p.accent, 0.14)));
        }
        if f.mention {
            color = p.accent;
            if f.mine {
                background = Some(hsla(with_alpha(p.highlight, 0.28)));
            }
        }
        if f.code {
            background = Some(hsla(with_alpha(p.text, 0.08)));
        }
        out.push(TextRun {
            len: b - a,
            font: Font {
                family: if f.code { MONO.into() } else { base.family.clone() },
                features: Default::default(),
                fallbacks: None,
                weight: if f.bold || f.pill || f.mention { FontWeight::SEMIBOLD } else { base.weight },
                style: if f.italic || base.italic { FontStyle::Italic } else { FontStyle::Normal },
            },
            color: hsla(color),
            background_color: background,
            underline: (f.link && !f.pill).then(|| UnderlineStyle {
                thickness: px(1.),
                color: Some(hsla(with_alpha(p.accent, 0.5))),
                wavy: false,
            }),
            strikethrough: f.strike.then(|| StrikethroughStyle { thickness: px(1.), color: Some(hsla(base.color)) }),
        });
    }
    out
}

/// A run of words as a test's last draw painted it: its words, and the layout it was painted from.
#[cfg(test)]
pub(crate) type Painted = (String, gpui::TextLayout);
#[cfg(test)]
thread_local! {
    pub(crate) static PAINTED: std::cell::RefCell<Vec<Painted>> = const { std::cell::RefCell::new(vec![]) };
}

/// The words as an element. A click on a link or an @name raises `PostEvent::Open` (a name as `pm:member:<handle>`).
/// `region` is where the text map learns about it: (post id, block number).
pub fn rich(
    id: impl Into<gpui::ElementId>,
    inl: &Inline,
    base: &Base,
    p: &Palette,
    ctx: &Rc<PostCtx>,
    region: Option<(&str, usize)>,
) -> AnyElement {
    if inl.text.is_empty() {
        return div().into_any_element();
    }
    let styled = StyledText::new(inl.text.clone()).with_runs(runs(inl, base, p, &ctx.me));
    let mut ranges: Vec<Range<usize>> = vec![];
    let mut targets: Vec<String> = vec![];
    for s in &inl.spans {
        match &s.kind {
            SpanKind::Link(u) => {
                ranges.push(s.range.clone());
                targets.push(u.clone());
            }
            SpanKind::Mention(h) => {
                ranges.push(s.range.clone());
                targets.push(format!("pm:member:{h}"));
            }
            _ => {}
        }
    }
    // the link or @name h/l have ringed on this post (ring.rs): a ring round its words, where they were laid out
    let ringed = region.and_then(|(post, _)| {
        let r = ctx.ring.borrow();
        let (_, item) = r.as_ref().filter(|(on, _)| on == post)?;
        let want = item.strip_prefix("words ")?;
        inl.spans.iter().find(|s| crate::ring::target(&s.kind).as_deref() == Some(want)).map(|s| s.range.clone())
    });
    let layout = styled.layout().clone();
    #[cfg(test)]
    let painted = (inl.text.clone(), layout.clone());
    let c = ctx.clone();
    let text = InteractiveText::new(id, styled).on_click(ranges, move |ix, _, cx: &mut App| {
        c.emit(PostEvent::Open(targets[ix].clone()), cx);
    });
    let mut el = div().relative();
    // a post's words select by drag (select.rs): their part of the selection behind them, a press starting one
    if let Some((post, block)) = region {
        let (c, at) = (ctx.clone(), post.to_string());
        let color = hsla(with_alpha(p.accent, 0.3));
        el = el
            .child(crate::select::behind(ctx, post, block, layout.clone(), inl.text.clone(), color))
            .on_mouse_down(gpui::MouseButton::Left, move |e, _, cx| crate::select::press(&c, &at, e, cx));
    }
    let mut el = el.child(text);
    if let Some(range) = ringed {
        let (rects, color) = (ctx.rects.clone(), p.accent);
        el = el.child(
            canvas(
                move |whole, _, _| {
                    let (a, b) = (layout.position_for_index(range.start)?, layout.position_for_index(range.end));
                    let lh = layout.line_height();
                    let pad = px(2.);
                    let r = match b.filter(|b| b.y == a.y) {
                        Some(b) => gpui::Bounds::from_corners(gpui::point(a.x - pad, a.y), gpui::point(b.x + pad, a.y + lh)),
                        // wrapped: from its first line to its last, the text's width
                        None => {
                            let end = b.map_or(a.y, |b| b.y);
                            gpui::Bounds::from_corners(gpui::point(whole.left() - pad, a.y), gpui::point(whole.right() + pad, end + lh))
                        }
                    };
                    rects.borrow_mut().insert(crate::ring::A_RING, r);
                    Some(r)
                },
                move |_, r, window, _| {
                    if let Some(r) = r {
                        window.paint_quad(gpui::outline(r, color, gpui::BorderStyle::Solid).border_widths(px(2.)).corner_radii(px(4.)));
                    }
                },
            )
            .absolute()
            .size_full(),
        );
    }
    if let Some((post, block)) = region {
        el = el.child(track_text(ctx, post, block, inl.text.clone()));
    }
    #[cfg(test)]
    {
        el = el.child(canvas(|_, _, _| {}, move |_, _, _, _| PAINTED.with_borrow_mut(|l| l.push(painted))).absolute().size_full());
    }
    el.into_any_element()
}

/// Records where a run of words ended up, for the text map.
pub fn track_text(ctx: &Rc<PostCtx>, post: &str, block: usize, text: String) -> impl IntoElement + use<> {
    let map = ctx.text_map.clone();
    let post = post.to_string();
    canvas(
        move |bounds, _, _| {
            let mut m = map.borrow_mut();
            m.retain(|r| !(r.post == post && r.block == block));
            m.push(TextRegion { post: post.clone(), block, text: text.clone(), bounds });
        },
        |_, _, _, _| {},
    )
    .absolute()
    .size_full()
}

/// A text block's markdown: its blocks, one under the other. `first_block` numbers the text map's regions.
pub fn markdown(
    src: &str,
    refs: &[md::Ref],
    p: &Palette,
    ctx: &Rc<PostCtx>,
    post: &str,
    block_ix: usize,
    heading: Option<u8>,
) -> AnyElement {
    markdown_at(src, refs, p, ctx, post, block_ix, heading, None)
}

/// dd-chips (VEL-102): `markdown`, its secrets' pointers drawn as chips (secret.rs); `node` is the post's first
/// accessibility node, which its chips' nodes are numbered from (none: chips with no node, as the reply box's preview).
#[allow(clippy::too_many_arguments)]
pub fn markdown_at(
    src: &str,
    refs: &[md::Ref],
    p: &Palette,
    ctx: &Rc<PostCtx>,
    post: &str,
    block_ix: usize,
    heading: Option<u8>,
    node: Option<u64>,
) -> AnyElement {
    let src = words_source(src, refs, ctx);
    if next_board::secrets::has(&src) {
        return crate::secret::words(&src, p, ctx, post, block_ix, heading, node);
    }
    md_blocks(&src, p, ctx, post, block_ix, heading, 0, node)
}

/// A text block's markdown with core's references and the board's file links written in as links (`md::link_refs`,
/// then `md::link_assets` with the files' names, VEL-121), as it's drawn and as h/l ring its links.
pub(crate) fn words_source(src: &str, refs: &[md::Ref], ctx: &PostCtx) -> String {
    md::link_assets(&md::link_refs(src, refs), |id| ctx.file_name(id))
}

/// A text's markdown blocks, one under the other; `first`: the number of its first in the text map's regions (a
/// secret's line takes a number of its own between them); `node`: its post's first node, which its code's Wrap and
/// Copy are numbered from (VEL-232).
#[allow(clippy::too_many_arguments)]
pub(crate) fn md_blocks(src: &str, p: &Palette, ctx: &Rc<PostCtx>, post: &str, block_ix: usize, heading: Option<u8>, first: usize, node: Option<u64>) -> AnyElement {
    let base = Base::new(p);
    // body: 14 pt on 1.55 (MessageViews.swift:327, Type.swift's body)
    let mut col = div().flex().flex_col().gap(rems(0.4)).typed(TypeStyle::Body, p);
    let key = format!("{post}-{block_ix}");
    for (i, b) in md::blocks(src).into_iter().enumerate() {
        let i = first + i;
        let region = Some((post, block_ix * 1000 + i));
        let id = SharedString::from(format!("{key}-{i}"));
        let el: AnyElement = match b {
            // a heading block in the title styles (PaneBlocksView.swift:456: title2 bold, title3 semibold, headline);
            // "## …" in a post's words is only bold, at the words' size (PostBody.swift:312)
            Block::Heading(_, inl) if heading.is_some() => {
                let (style, weight) = match heading {
                    Some(1) => (TypeStyle::Title2, FontWeight::BOLD),
                    Some(2) => (TypeStyle::Title3, FontWeight::SEMIBOLD),
                    _ => (TypeStyle::Headline, FontWeight::SEMIBOLD),
                };
                let mut b = base.clone();
                b.weight = weight;
                div().typed(style, p).child(rich(id, &inl, &b, p, ctx, region)).into_any_element()
            }
            Block::Heading(_, inl) => rich(id, &inl, &base.clone().bold(), p, ctx, region),
            Block::Para(inl) => rich(id, &inl, &base, p, ctx, region),
            Block::Item { depth, number, text } => div()
                .flex()
                .gap(rems(0.5))
                .pl(rems(0.4 + depth as f32 * 1.2))
                .child(
                    div()
                        .flex_none()
                        .w(rems(1.2))
                        .text_color(p.dim)
                        .child(match number {
                            Some(n) => format!("{n}."),
                            None => if depth == 0 { "•" } else { "◦" }.to_string(),
                        }),
                )
                .child(div().flex_1().min_w_0().child(rich(id, &text, &base, p, ctx, region)))
                .into_any_element(),
            // a quote behind a bar in the secondary colour, its words as the rest (PostBody.swift:323)
            Block::Quote(inl) => div()
                .flex()
                .gap(rems(0.6))
                .child(div().flex_none().w(rems(0.18)).rounded_full().bg(p.dim))
                .child(div().flex_1().min_w_0().child(rich(id, &inl, &base, p, ctx, region)))
                .into_any_element(),
            Block::Code { language, text } => crate::blocks::code_card_in(&text, language.as_deref(), p, id, region.map(|(post, r)| (ctx, post, r, node))),
            Block::Rule => div().h(px(1.)).my(rems(0.3)).bg(p.edge).into_any_element(),
            // a table, as wide as its cells or its rows stacked (table.rs)
            Block::Table { header, align, rows } => div()
                .flex()
                .flex_col()
                .items_start()
                .child(crate::table::table(header, rows, align, p, ctx, format!("{post}-b{block_ix}-t{i}"), false))
                .into_any_element(),
        };
        col = col.child(el);
    }
    col.into_any_element()
}
