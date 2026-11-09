//! The row the pointer is on (VEL-56 round 4). It is its own view, drawn over the posts, so moving the pointer from
//! one row to the next dirties this small view and the window's root, and leaves the cached thread view (and its
//! 15 ms of layout) alone. Before, each row's `.hover()` styling notified the whole `ThreadView`.

use gpui::{Bounds, Context, IntoElement, Pixels, Render, Window, anchored, deferred, div, point, prelude::*};
use next_theme::palette;
use next_theme::tokens::{Space, TypeStyle, Typed, pt};

use crate::post::{COLUMN, FACE};
use crate::text::with_alpha;

/// The hovered row: its place in the window, and the time its gutter shows (a post that continues the one above).
#[derive(Clone, Debug, PartialEq)]
pub struct HoverRow {
    pub ix: usize,
    pub bounds: Bounds<Pixels>,
    pub time: Option<String>,
}

#[derive(Default)]
pub struct RowHover {
    row: Option<HoverRow>,
}

impl RowHover {
    pub fn row(&self) -> Option<&HoverRow> {
        self.row.as_ref()
    }

    /// Moves the highlight; draws again only when the row changed.
    pub fn set(&mut self, row: Option<HoverRow>, cx: &mut Context<Self>) {
        if self.row != row {
            self.row = row;
            cx.notify();
        }
    }
}

impl Render for RowHover {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(r) = self.row.clone() else { return div().into_any_element() };
        let p = palette(cx);
        deferred(
            anchored().position(point(r.bounds.origin.x, r.bounds.origin.y)).child(
                div()
                    .w(r.bounds.size.width)
                    .h(r.bounds.size.height)
                    .flex()
                    .justify_center()
                    .px(pt(Space::L))
                    .py(pt(3.))
                    .bg(with_alpha(p.text, 0.04))
                    // a post under one by the same person: its time in its face's room, as post.rs leaves it
                    // (MessageViews.swift:283: mono caption2, tertiary)
                    .when_some(r.time, |d, t| {
                        d.child(
                            div().w_full().max_w(pt(COLUMN)).flex().gap(pt(10.)).child(
                                div().flex_none().w(pt(FACE)).pt(pt(3.)).mono(TypeStyle::Caption2).text_color(p.faint).child(t),
                            ),
                        )
                    }),
            ),
        )
        .into_any_element()
    }
}
