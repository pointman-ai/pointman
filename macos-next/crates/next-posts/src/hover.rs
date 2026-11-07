//! The row the pointer is on (VEL-56 round 4). It is its own view, drawn over the posts, so moving the pointer from
//! one row to the next dirties this small view and the window's root, and leaves the cached thread view (and its
//! 15 ms of layout) alone. Before, each row's `.hover()` styling notified the whole `ThreadView`.

use gpui::{Bounds, Context, IntoElement, Pixels, Render, Window, anchored, deferred, div, point, prelude::*, rems};
use next_theme::palette;

use crate::text::{MONO, with_alpha};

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
                    .px(rems(1.0))
                    .py(rems(0.1))
                    .bg(with_alpha(p.text, 0.04))
                    .when_some(r.time, |d, t| {
                        d.child(
                            div().w_full().max_w(rems(41.0)).flex().gap(rems(0.75)).child(
                                div().flex_none().w(rems(2.2)).pt(rems(0.2)).text_size(rems(0.62)).font_family(MONO).text_color(p.dim).child(t),
                            ),
                        )
                    }),
            ),
        )
        .into_any_element()
    }
}
