//! VEL-145: the agents in a thread now, as faces at its top (Presence.swift's PresenceRow, under the header's
//! where-line). A green ring: active, reading, posting or working here, and it stays a couple of minutes after its last
//! touch (`until`). Dimmed: watching, in the thread with its session open but doing nothing here. As many faces as fit,
//! six at most, then "+N" (MB-863: a dozen agents ran past the thread's edge), and beside them who's here: one active
//! agent's doing, else their names. Nobody here: nothing at all, not an empty line.

use std::rc::Rc;

use gpui::{AnyElement, FontWeight, SharedString, StyledText, div, prelude::*};
use next_board::at_work::{self, Presence};
use next_theme::Palette;
use next_theme::tokens::{TypeStyle, Typed, alpha, pt};
use next_ui::track;

use crate::ctx::{PostCtx, PostEvent};
use crate::status::{member_face, name_spans};

/// the row's node: one for the whole row, as Swift's `thread-presence` (children ignored, the labels joined)
pub const A_PRESENT: u64 = 109_200;

/// a face is 24 points across with 2 points round it (the ring's room), so 28; the next sits 7 points over it
const FACE: f32 = 24.;
const PAD: f32 = 2.;
const STEP: f32 = FACE + 2. * PAD - 7.;
/// the "+N" capsule's least size, and the summary's least width before a face gives way
const MORE: f32 = 28.;
const SUMMARY: f32 = 60.;

/// a face's name, as the board knows them, else their handle
fn name(ctx: &PostCtx, p: &Presence) -> String {
    ctx.member_name(&at_work::member_id(p), &at_work::handle(p))
}

/// How wide `n` faces are, with "+N" after them when there are more.
fn faces_width(n: usize, more: bool) -> f32 {
    let faces = FACE + 2. * PAD + STEP * n.saturating_sub(1) as f32;
    if more { faces - 7. + MORE } else { faces }
}

/// The most faces that fit `width` with the summary's least beside them (ViewThatFits over faceCounts).
pub fn faces_that_fit(count: usize, width: Option<f32>) -> usize {
    let tries = at_work::face_counts(count);
    let Some(width) = width else { return tries[0] };
    tries.iter().copied().find(|n| faces_width(*n, count > *n) + 8. + SUMMARY <= width).unwrap_or(*tries.last().unwrap_or(&1))
}

/// What the tree says of the row: each one's "loupe: reading", joined.
pub fn label(here: &[Presence], ctx: &PostCtx) -> String {
    here.iter().map(|p| at_work::label(p, &name(ctx, p))).collect::<Vec<_>>().join(", ")
}

/// The row, or None with nobody here. `width` is what it had last time it was drawn (None: the first time), `bg` what
/// it's drawn on (each face sits on a disc of it).
pub fn row(here: &[Presence], ctx: &Rc<PostCtx>, width: Option<f32>, bg: gpui::Rgba, p: &Palette) -> Option<AnyElement> {
    if here.is_empty() {
        return None;
    }
    let n = faces_that_fit(here.len(), width);
    let more = here.len().saturating_sub(n);
    let summary = at_work::summary(here, |x| name(ctx, x));
    // each name in it in its own weight, the rest dimmed (Presence.swift's `linked`)
    let names: Vec<String> = here.iter().map(|x| name(ctx, x)).collect();
    let styles = name_spans(&summary, names.iter().map(|n| (0, n.as_str())), p);
    // the faces sit in a box as wide as they are together, each placed in it, so the summary starts after the last
    // (as the pill's faces: in a flex row with their overlap the summary was drawn over them)
    let faces = div()
        .relative()
        .flex_none()
        .w(pt(faces_width(n, more > 0)))
        .h(pt(FACE + 2. * PAD))
        .debug_selector(|| "presence-faces".to_string())
        .children(here.iter().take(n).enumerate().map(|(i, x)| {
            let (id, handle, active) = (at_work::member_id(x), at_work::handle(x), at_work::is_active(x));
            let c = ctx.clone();
            let link = format!("pm:member:{handle}");
            div()
                .id(SharedString::from(format!("presence-{i}")))
                .absolute()
                .left(pt(STEP * i as f32))
                .top_0()
                .size(pt(FACE + 2. * PAD))
                .rounded_full()
                .bg(bg)
                .border_2()
                .border_color(if active { p.done } else { alpha(p.done, 0.) })
                .flex()
                .items_center()
                .justify_center()
                .child(div().opacity(if active { 1. } else { 0.4 }).child(member_face(ctx, &id, &handle, FACE, p)))
                .cursor_pointer()
                .tooltip(next_ui::tip(at_work::label(x, &name(ctx, x))))
                // their profile (MB-610)
                .on_click(move |_, _, cx| c.emit(PostEvent::Open(link.clone()), cx))
        }))
        .when(more > 0, |d| {
            let rest: Vec<String> = here[n..].iter().map(|x| name(ctx, x)).collect();
            d.child(
                div()
                    .id("presence-more")
                    .absolute()
                    .left(pt(STEP * n.saturating_sub(1) as f32 + FACE + 2. * PAD - 7.))
                    .top_0()
                    .min_w(pt(MORE))
                    .min_h(pt(MORE))
                    .px(pt(5.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .bg(bg)
                    .border_1()
                    .border_color(alpha(p.dim, 0.4))
                    .typed(TypeStyle::Caption2, p)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.dim)
                    .child(format!("+{more}"))
                    .tooltip(next_ui::tip(rest.join(", "))),
            )
        });
    Some(
        div()
            .relative()
            .w_full()
            .flex()
            .items_center()
            .gap(pt(8.))
            .child(track(&ctx.rects, A_PRESENT))
            .child(faces)
            .child(
                div()
                    .flex_1()
                    .min_w(pt(SUMMARY))
                    .truncate()
                    .debug_selector(|| "presence-summary".to_string())
                    .typed(TypeStyle::Caption, p)
                    .text_color(p.dim)
                    .child(StyledText::new(summary).with_highlights(styles)),
            )
            .into_any_element(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn faces_give_way_as_the_room_goes() {
        assert_eq!(faces_that_fit(12, None), 6, "the first draw: all it may show");
        assert_eq!(faces_that_fit(12, Some(700.)), 6);
        // six faces and +6: 28 + 5 × 21 − 7 + 28 = 154, with 8 + 60 beside them = 222
        assert_eq!(faces_that_fit(12, Some(222.)), 6);
        assert_eq!(faces_that_fit(12, Some(221.)), 4);
        assert_eq!(faces_that_fit(12, Some(100.)), 1, "the least is one face and +N");
        assert_eq!(faces_that_fit(3, Some(400.)), 3, "all three, no +N");
    }
}
