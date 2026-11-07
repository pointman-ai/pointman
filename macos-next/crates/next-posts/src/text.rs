//! Words on screen: an `Inline` as one wrapped, clickable run of styled text, and the markdown blocks around it.

use std::collections::BTreeSet;
use std::ops::Range;
use std::rc::Rc;

use gpui::{
    AnyElement, App, Font, FontStyle, FontWeight, Hsla, InteractiveText, IntoElement, Rgba, SharedString, StrikethroughStyle,
    StyledText, TextRun, UnderlineStyle, canvas, div, prelude::*, px, relative, rems,
};
use next_theme::Palette;

use crate::ctx::{PostCtx, PostEvent, TextRegion};
use crate::md::{self, Block, Inline, SpanKind};

pub const MONO: &str = "Menlo";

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
    let c = ctx.clone();
    let text = InteractiveText::new(id, styled).on_click(ranges, move |ix, _, cx: &mut App| {
        c.emit(PostEvent::Open(targets[ix].clone()), cx);
    });
    let mut el = div().relative().child(text);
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
    let src = md::link_refs(src, refs);
    let base = Base::new(p);
    let mut col = div().flex().flex_col().gap(rems(0.4)).text_size(rems(0.9375)).line_height(relative(1.5));
    let key = format!("{post}-{block_ix}");
    for (i, b) in md::blocks(&src).into_iter().enumerate() {
        let region = Some((post, block_ix * 1000 + i));
        let id = SharedString::from(format!("{key}-{i}"));
        let el: AnyElement = match b {
            Block::Heading(level, inl) => {
                let level = heading.unwrap_or(level);
                let size = match level {
                    1 => 1.3,
                    2 => 1.12,
                    _ => 1.0,
                };
                div().text_size(rems(size)).pt(rems(0.2)).child(rich(id, &inl, &base.clone().bold(), p, ctx, region)).into_any_element()
            }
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
            Block::Quote(inl) => div()
                .flex()
                .gap(rems(0.6))
                .child(div().flex_none().w(rems(0.18)).rounded_full().bg(p.edge))
                .child(div().flex_1().min_w_0().child(rich(id, &inl, &base.clone().color(p.dim), p, ctx, region)))
                .into_any_element(),
            Block::Code { language, text } => crate::blocks::code_card(&text, language.as_deref(), None, None, p, id),
            Block::Rule => div().h(px(1.)).my(rems(0.3)).bg(p.edge).into_any_element(),
        };
        col = col.child(el);
    }
    col.into_any_element()
}
