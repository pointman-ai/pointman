//! dd-chips (VEL-102): a post's words with its secrets as chips, as the Swift app draws them (SecretChips.swift's
//! SecretText, SecretChip and SecretDots; the pointer and the chip's state are next-board's secrets.rs):
//!
//! - lines with no pointer are the post's markdown, as ever; a line with one flows its words and chips together,
//!   wrapping by words (Swift's FlowLine). A pointer in fenced code stays code.
//! - **hidden:** a lock, the name in mono, and eight still dots, in the warm tint. Swift's light drifts along them at
//!   rest; here they stay still at rest (as Swift's do with Reduce Motion), since a drift would draw the whole window
//!   again every frame while a chip is on screen. While an ask takes longer than `SLOW`, the light passes along them.
//! - **shown:** a card with the name, Copy and an eye to hide it, the value in mono, and "Hides in N s".
//! - **can't show / failed / offline:** its icon and tint, the reason in full, and Retry where asking again can help.
//!
//! A click asks for it (`PostEvent::Secret`); the app does the asking (the board's `reveal_secret`). Each chip has an
//! accessibility node of its own (`node`): "secret NAME, hidden", pressed to reveal; shown, its Copy and Hide too.

use std::rc::Rc;
use std::time::Instant;

use gpui::{AnyElement, FontWeight, IntoElement, Rgba, SharedString, div, prelude::*, rems};
use next_board::secrets::{self, Chip, Part, Phase, Piece};
use next_theme::tokens::{Radius, TypeStyle, Typed, alpha, pt};
use next_theme::{Palette, icon};
use next_ui::track;

use crate::ctx::{PostCtx, PostEvent, SecretAct};
use crate::md::{self, Inline, Span};
use crate::post::{A_POST0, PER_POST, WRAP};
use crate::text::{Base, md_blocks, rich};

/// Chips' nodes: 50_000_000 up, 256 a post (its place among the drawn posts, as the posts' own wrap), under the
/// tables' (select.rs's 100_000_000) and above posts not drawn (1_000_000 + their index).
pub const A_SECRET0: u64 = 50_000_000;
pub const PER_POST_CHIPS: u64 = 256;
/// the ids every chip's nodes take: the chip (or its shown card), its Copy, its Hide, its value
pub const PARTS: u64 = 4;
pub const RANGE: u64 = WRAP as u64 * PER_POST_CHIPS;
pub const PART_COPY: u64 = 1;
pub const PART_HIDE: u64 = 2;
pub const PART_VALUE: u64 = 3;

/// The node of chip `j` in text block `block` of the post whose first node is `base` (a post's, post.rs's
/// `base_of`): 8 blocks of 8 chips a post; one past those has none.
pub fn node(base: u64, block: usize, j: usize) -> Option<u64> {
    if block >= 8 || j >= 8 {
        return None;
    }
    let slot = base.saturating_sub(A_POST0) / PER_POST % WRAP as u64;
    Some(A_SECRET0 + slot * PER_POST_CHIPS + (block as u64 * 8 + j as u64) * PARTS)
}

/// The chip a node in `RANGE` belongs to, and which of its parts it is.
pub fn chip_of(id: u64) -> Option<(u64, u64)> {
    (A_SECRET0..A_SECRET0 + RANGE).contains(&id).then(|| (id - (id - A_SECRET0) % PARTS, (id - A_SECRET0) % PARTS))
}

/// A text block with pointers: its lines with none as markdown, each line with one as words and chips.
pub fn words(src: &str, p: &Palette, ctx: &Rc<PostCtx>, post: &str, block_ix: usize, heading: Option<u8>, base: Option<u64>) -> AnyElement {
    let mut col = div().flex().flex_col().gap(rems(0.4)).typed(TypeStyle::Body, p);
    let mut chips = 0;
    for (k, part) in secrets::parts_outside_code(src).into_iter().enumerate() {
        col = col.child(match part {
            Part::Text(t) => md_blocks(&t, p, ctx, post, block_ix, heading, k * 100, base),
            Part::Line(pieces) => {
                let mut line = div().flex().flex_wrap().items_center().gap_y(pt(4.)).w_full();
                for (i, piece) in pieces.into_iter().enumerate() {
                    match piece {
                        Piece::Text(t) => {
                            for (w, word) in tokens(&md::inline(&t)).into_iter().enumerate() {
                                line = line.child(match word {
                                    None => div().flex_none().w(pt(4.5)).into_any_element(),
                                    Some(word) => {
                                        let id = SharedString::from(format!("{post}-{block_ix}-s{k}-{i}-{w}"));
                                        div().flex_none().child(rich(id, &word, &Base::new(p), p, ctx, None)).into_any_element()
                                    }
                                });
                            }
                        }
                        Piece::Secret(name) => {
                            let at = base.and_then(|b| node(b, block_ix, chips));
                            chips += 1;
                            if let Some(id) = at {
                                ctx.chip_nodes.borrow_mut().insert(id, (post.to_string(), name.clone()));
                            }
                            let chip = ctx.board.borrow().secret_chip(post, &name);
                            line = line.child(chip_view(&name, &chip, post, at, p, ctx));
                        }
                    }
                }
                line.into_any_element()
            }
        });
    }
    col.into_any_element()
}

/// Its words, each with the space after it, and a gap (None) where it starts with space, so a line wraps by words
/// (SecretText.words): a word's links, @names and styles stay its own.
fn tokens(inl: &Inline) -> Vec<Option<Inline>> {
    let text = &inl.text;
    let mut out = vec![];
    let mut at = 0;
    if text.starts_with(char::is_whitespace) {
        out.push(None);
        at = text.find(|c: char| !c.is_whitespace()).unwrap_or(text.len());
    }
    while at < text.len() {
        let word_end = text[at..].find(char::is_whitespace).map_or(text.len(), |i| at + i);
        let end = text[word_end..].find(|c: char| !c.is_whitespace()).map_or(text.len(), |i| word_end + i);
        let spans = inl
            .spans
            .iter()
            .filter(|s| s.range.start < end && s.range.end > at)
            .map(|s| Span { range: s.range.start.max(at) - at..s.range.end.min(end) - at, kind: s.kind.clone() })
            .collect();
        out.push(Some(Inline { text: text[at..end].to_string(), spans }));
        at = end;
    }
    out
}

/// The tint a chip is drawn in, and its icon.
pub fn look(phase: &Phase, p: &Palette) -> (Rgba, &'static str) {
    match phase {
        Phase::Failed(_) => (p.alert, "exclamationmark.triangle.fill"),
        Phase::Offline(_) => (p.dim, "bolt.horizontal.circle"),
        Phase::CantShow(_) => (p.dim, "lock.slash"),
        _ => (p.warm, "lock.fill"),
    }
}

fn emit(ctx: &Rc<PostCtx>, post: &str, name: &str, act: SecretAct) -> impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static {
    let (c, post, name) = (ctx.clone(), post.to_string(), name.to_string());
    move |_, _, cx| {
        cx.stop_propagation();
        c.emit(PostEvent::Secret { post: post.clone(), name: name.clone(), act }, cx);
    }
}

/// One chip: closed (hidden, asking, or why not), or its value's card.
pub fn chip_view(name: &str, chip: &Chip, post: &str, node: Option<u64>, p: &Palette, ctx: &Rc<PostCtx>) -> AnyElement {
    let key = format!("secret-{post}-{name}");
    match &chip.phase {
        Phase::Shown { value, .. } => shown(name, value, chip, post, node, p, ctx, &key),
        phase => {
            let (tint, symbol) = look(phase, p);
            let now = Instant::now();
            let trailing: AnyElement = match phase {
                Phase::Hidden => dots(tint, None).into_any_element(),
                Phase::Asking(since) => dots(p.warm, phase.slow(now).then(|| now.saturating_duration_since(*since).as_secs_f64())).into_any_element(),
                _ => div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(pt(6.))
                    .child(div().typed(TypeStyle::Caption, p).text_color(p.dim).child(phase.why().unwrap_or_default().to_string()))
                    .children(phase.can_ask().then(|| {
                        div().typed(TypeStyle::Caption, p).font_weight(FontWeight::SEMIBOLD).text_color(p.accent).child("Retry")
                    }))
                    .into_any_element(),
            };
            let quiet = *phase == Phase::Hidden;
            let mut el = div()
                .id(SharedString::from(key))
                .relative()
                .flex()
                .flex_none()
                .max_w_full()
                .items_center()
                .gap(pt(6.))
                .px(pt(9.))
                .py(pt(4.))
                .rounded(pt(16.))
                .bg(alpha(tint, if quiet { 0.08 } else { 0.12 }))
                .border_1()
                .border_color(alpha(tint, 0.3))
                .child(icon(symbol).size(TypeStyle::Caption.size()).weight(FontWeight::SEMIBOLD).color(tint))
                // the reason wraps, never the name
                .child(div().flex_none().whitespace_nowrap().mono(TypeStyle::Callout).font_weight(FontWeight::SEMIBOLD).text_color(p.text).child(name.to_string()))
                .child(div().min_w_0().child(trailing));
            if phase.can_ask() {
                el = el.cursor_pointer().active(|s| s.bg(alpha(tint, 0.22))).on_click(emit(ctx, post, name, SecretAct::Reveal));
            }
            if let Some(id) = node {
                el = el.child(track(&ctx.rects, id));
            }
            el.into_any_element()
        }
    }
}

/// Still dots for a hidden value (SecretDots: the dots never move, only light does). `asking`: how long the ask has
/// taken, once it's slow, for the light passing along them.
pub fn dots(color: Rgba, asking: Option<f64>) -> impl IntoElement {
    let size = 5.;
    div().flex().flex_none().items_center().gap(pt(size * 2. / 3.)).children((0..secrets::DOTS).map(move |i| {
        let lit = asking.map_or(0., |t| secrets::light(i, t, 1.2, 0.08, 0.4)) as f32;
        div().flex_none().size(pt(size)).rounded_full().bg(alpha(color, 0.28 + 0.72 * lit))
    }))
}

/// The value shown, with Copy and Hide, for 30 s.
#[allow(clippy::too_many_arguments)]
fn shown(name: &str, value: &str, chip: &Chip, post: &str, node: Option<u64>, p: &Palette, ctx: &Rc<PostCtx>, key: &str) -> AnyElement {
    let left = chip.phase.left(Instant::now());
    let (copy_color, copy_symbol, copy_word) = if chip.copied { (p.done, "checkmark", "Copied") } else { (p.accent, "doc.on.doc", "Copy") };
    let button = |id: String, part: u64| {
        let el = div().id(SharedString::from(id)).relative().flex().flex_none().items_center().gap(pt(4.)).cursor_pointer();
        match node {
            Some(n) => el.child(track(&ctx.rects, n + part)),
            None => el,
        }
    };
    let copy = button(format!("{key}-copy"), PART_COPY)
        .typed(TypeStyle::Caption, p)
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(copy_color)
        .child(icon(copy_symbol).size(TypeStyle::Caption.size()).weight(FontWeight::SEMIBOLD).color(copy_color))
        .child(copy_word)
        .on_click(emit(ctx, post, name, SecretAct::Copy));
    let hide = button(format!("{key}-hide"), PART_HIDE)
        .child(icon("eye.slash").size(TypeStyle::Caption.size()).weight(FontWeight::SEMIBOLD).color(p.dim))
        .on_click(emit(ctx, post, name, SecretAct::Hide));
    let mut value_el = div().relative().w_full().mono(TypeStyle::Callout).text_color(p.text).child(value.to_string());
    if let Some(n) = node {
        value_el = value_el.child(track(&ctx.rects, n + PART_VALUE));
    }
    let mut card = div()
        .id(SharedString::from(key.to_string()))
        .relative()
        .flex()
        .flex_col()
        .gap(pt(6.))
        .px(pt(10.))
        .py(pt(8.))
        .w(pt(520.))
        .max_w_full()
        .rounded(pt(Radius::CONTROL))
        .bg(alpha(p.warm, 0.08))
        .border_1()
        .border_color(alpha(p.warm, 0.45))
        .child(
            div()
                .flex()
                .items_center()
                .gap(pt(6.))
                .child(icon("lock.open.fill").size(TypeStyle::Caption.size()).weight(FontWeight::SEMIBOLD).color(p.warm))
                .child(div().flex_1().min_w_0().truncate().mono(TypeStyle::Callout).font_weight(FontWeight::SEMIBOLD).text_color(p.text).child(name.to_string()))
                .child(copy)
                .child(hide),
        )
        .child(value_el)
        .child(div().typed(TypeStyle::Caption2, p).text_color(p.faint).child(format!("Hides in {left} s")));
    if let Some(n) = node {
        card = card.child(track(&ctx.rects, n));
    }
    card.into_any_element()
}

/// The posts with secrets in a thread, and how their chips were last drawn: a chip that changes by itself (its value
/// came, it hid after 30 s) changes its post's height, which the list measures again only when told
/// (`ThreadView::watch_chips`).
#[derive(Default)]
pub struct Watch {
    /// the posts these were read from
    of: Option<std::sync::Arc<Vec<next_board::Post>>>,
    /// (its place, its id, the secrets it names) for each post that has any
    posts: Vec<(usize, String, Vec<String>)>,
    /// each such post's chips as last drawn: their phase's kind and words, never a value
    shapes: std::collections::HashMap<String, Vec<String>>,
    /// a redraw waiting, for a countdown
    pub tick: Option<gpui::Task<()>>,
}

/// What a chip's look depends on, besides time: its kind and words (never its value).
fn shape(c: &Chip) -> String {
    match &c.phase {
        Phase::Hidden => "hidden".into(),
        Phase::Asking(_) => "asking".into(),
        Phase::Shown { .. } => format!("shown {}", c.copied),
        p => format!("{p:?}"),
    }
}

/// What the view does after looking at its chips.
#[derive(Debug, Default, PartialEq)]
pub struct Looked {
    /// the posts to measure again: their chips' look changed
    pub changed: Vec<usize>,
    /// a chip is asking: draw every frame (its light)
    pub asking: bool,
    /// a value is shown: draw again in a moment (its countdown, and hiding at 30 s)
    pub shown: bool,
}

impl Watch {
    /// The chips of `posts` as `board` has them now, against how they were last drawn.
    pub fn look(&mut self, posts: &std::sync::Arc<Vec<next_board::Post>>, board: &dyn next_board::Board) -> Looked {
        if !self.of.as_ref().is_some_and(|o| std::sync::Arc::ptr_eq(o, posts)) {
            self.of = Some(posts.clone());
            self.posts = posts
                .iter()
                .enumerate()
                .filter_map(|(ix, p)| {
                    let text = next_board::post_text(p);
                    secrets::has(&text).then(|| (ix, p.id.clone(), secrets::names(&text)))
                })
                .collect();
            self.shapes.retain(|id, _| self.posts.iter().any(|(_, p, _)| p == id));
        }
        let mut out = Looked::default();
        for (ix, post, names) in &self.posts {
            let chips: Vec<Chip> = names.iter().map(|n| board.secret_chip(post, n)).collect();
            out.asking |= chips.iter().any(|c| matches!(c.phase, Phase::Asking(_)));
            out.shown |= chips.iter().any(|c| matches!(c.phase, Phase::Shown { .. }));
            let now: Vec<String> = chips.iter().map(shape).collect();
            if self.shapes.get(post) != Some(&now) {
                // the first look only notes them: nothing was measured with another look yet
                if self.shapes.insert(post.clone(), now).is_some() {
                    out.changed.push(*ix);
                }
            }
        }
        out
    }

    /// The posts with secrets, by id: what leaving the thread hides.
    pub fn posts(&self) -> impl Iterator<Item = &str> {
        self.posts.iter().map(|(_, p, _)| p.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chips_nodes_are_its_posts() {
        let base = crate::post::base_of(3);
        let first = node(base, 0, 0).unwrap();
        assert_eq!(first, A_SECRET0 + 3 * PER_POST_CHIPS);
        assert_eq!(node(base, 0, 1).unwrap() - first, PARTS);
        assert_eq!(node(base, 1, 0).unwrap() - first, 8 * PARTS);
        assert!(node(base, 0, 8).is_none() && node(base, 8, 0).is_none(), "past 8 blocks of 8: none");
        assert_eq!(chip_of(first + PART_COPY), Some((first, PART_COPY)));
        assert_eq!(chip_of(first), Some((first, 0)));
        assert_eq!(chip_of(A_SECRET0 - 1), None);
        assert!(node(crate::post::base_of(crate::post::WRAP - 1), 7, 7).unwrap() + PART_VALUE < A_SECRET0 + RANGE);
        assert!(A_SECRET0 + RANGE < crate::select::A_TABLE0, "below the tables'");
        assert_eq!(node(7, 0, 0), Some(A_SECRET0), "a pane's own base: no wrap below the posts'");
    }

    #[test]
    fn a_lines_words_keep_their_spaces_and_links() {
        let inl = md::inline(" use [it](https://x.y) now ");
        let words = tokens(&inl);
        assert!(words[0].is_none(), "space before the first word: a gap");
        let said: Vec<String> = words.iter().flatten().map(|w| w.text.clone()).collect();
        assert_eq!(said, ["use ", "it ", "now "]);
        let it = words[2].as_ref().unwrap();
        assert_eq!(it.spans.len(), 1);
        assert_eq!((it.spans[0].range.clone(), &it.spans[0].kind), (0..2, &md::SpanKind::Link("https://x.y".into())), "the link stays its word's");
        assert!(tokens(&md::inline("")).is_empty());
    }
}
