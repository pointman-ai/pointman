//! The row the pointer is on (VEL-56 round 4). It is its own view, drawn over the posts, so moving the pointer from
//! one row to the next dirties this small view and the window's root, and leaves the cached thread view (and its
//! 15 ms of layout) alone. Before, each row's `.hover()` styling notified the whole `ThreadView`.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{AnyElement, AvailableSpace, Bounds, Context, DispatchPhase, IntoElement, MouseMoveEvent, Pixels, Render, SharedString, Window, canvas, div, prelude::*, px};
use next_theme::palette;
use next_theme::tokens::{Space, TypeStyle, Typed, alpha, pt};

use crate::ctx::{Emit, PostEvent};
use crate::post::{COLUMN, FACE};
use crate::text::with_alpha;

/// The hovered row: its place in the window, its post, and the time its gutter shows (a post that continues the one
/// above).
#[derive(Clone, Debug, PartialEq)]
pub struct HoverRow {
    pub ix: usize,
    pub bounds: Bounds<Pixels>,
    pub time: Option<String>,
    /// its post's id: the quick reactions react to it
    pub post: String,
    /// dd-files (VEL-120): the file under the pointer in it, whose ⋯ shows on its corner
    pub tile: Option<HoverTile>,
}

/// dd-files (VEL-120): a file's tile or card under the pointer: where it is in the window, and what its menu is for.
#[derive(Clone, Debug, PartialEq)]
pub struct HoverTile {
    pub bounds: Bounds<Pixels>,
    pub file: String,
    pub version: Option<String>,
    /// a page (an HTML artifact): its Open as Panel opens it live
    pub page: bool,
}

/// Swift's MessageRow.quickReactions: the post menu's React has all six, R then 1 to 6 picks one (VEL-101)
pub const REACTIONS: [&str; 6] = ["👍", "👀", "✅", "❤️", "😂", "🔥"];

/// The quick reactions on a hovered post's corner (MessageViews.swift:236 and :396: the first four)
pub const QUICK_REACTIONS: [&str; 4] = [REACTIONS[0], REACTIONS[1], REACTIONS[2], REACTIONS[3]];

#[derive(Default)]
pub struct RowHover {
    row: Option<HoverRow>,
    /// where the posts it's over were last drawn, and where they were as the row was hovered: elsewhere since (a panel
    /// opened beside them, the window resized), the row isn't where it was and nothing's drawn till the pointer moves
    host: Rc<Cell<Option<Bounds<Pixels>>>>,
    hovered_in: Option<Bounds<Pixels>>,
    /// where a quick reaction goes: the thread's events (`ThreadView::on_event`)
    emit: Option<Emit>,
}

impl RowHover {
    pub fn row(&self) -> Option<&HoverRow> {
        self.row.as_ref()
    }

    /// what a quick reaction's click asks, and of whom
    pub fn set_emit(&mut self, emit: Emit) {
        self.emit = Some(emit);
    }

    /// Moves the highlight; draws again only when the row changed.
    pub fn set(&mut self, row: Option<HoverRow>, cx: &mut Context<Self>) {
        let host = self.host.get();
        if self.row != row || (row.is_some() && self.hovered_in != host) {
            self.row = row;
            self.hovered_in = host;
            cx.notify();
        }
    }
}

impl Render for RowHover {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (row, hovered_in, host) = (self.row.clone(), self.hovered_in, self.host.clone());
        let band = row.map(|r| self.band(r, cx));
        let hover = cx.weak_entity();
        // over the posts and no further: in their own box, where they're drawn now
        div().absolute().inset_0().overflow_hidden().child(
            canvas(
                move |bounds, window, cx| {
                    host.set(Some(bounds));
                    let (r, mut band) = band.filter(|_| hovered_in.is_none_or(|b| b == bounds))?;
                    band.prepaint_as_root(r.origin, r.size.map(AvailableSpace::Definite), window, cx);
                    Some(band)
                },
                move |bounds, band, window, cx| {
                    if let Some(mut band) = band {
                        band.paint(window, cx);
                    }
                    // the pointer gone from the posts: no post is hovered
                    window.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
                        if phase == DispatchPhase::Capture && !bounds.contains(&e.position) {
                            let _ = hover.update(cx, |h, cx| h.set(None, cx));
                        }
                    });
                },
            )
            .size_full(),
        )
    }
}

impl RowHover {
    /// The hovered row's band, with what's on it, and where it goes in the window.
    fn band(&self, r: HoverRow, cx: &Context<Self>) -> (Bounds<Pixels>, AnyElement) {
        let p = palette(cx);
        // dd-files (VEL-120): the hovered file's ⋯ on its top-right corner, its menu under it
        let tile_more = r.tile.clone().zip(self.emit.clone()).map(|(t, emit)| {
            let post = r.post.clone();
            crate::tiles::more_button("hover-file-more".into(), p)
                .debug_selector(|| "hover-file-more".to_string())
                .absolute()
                .top(t.bounds.top() - r.bounds.top() + px(6.))
                .right(r.bounds.right() - t.bounds.right() + px(6.))
                .on_click(move |e, _, cx| {
                    cx.stop_propagation();
                    emit(PostEvent::FileMenu { post: post.clone(), file: t.file.clone(), version: t.version.clone(), page: t.page, at: e.position() }, cx)
                })
        });
        let band = div()
            .relative()
            .w(r.bounds.size.width)
            .h(r.bounds.size.height)
            .flex()
            .justify_center()
            .px(pt(Space::L))
            .py(pt(3.))
            .bg(with_alpha(p.text, 0.04))
            .children(tile_more)
            .child(
                div()
                    .relative()
                    .w_full()
                    .max_w(pt(COLUMN))
                    .flex()
                    .gap(pt(10.))
                    // a post under one by the same person: its time in its face's room, as post.rs leaves it
                    // (MessageViews.swift:283: mono caption2, tertiary)
                    .when_some(r.time, |d, t| {
                        d.child(div().flex_none().w(pt(FACE)).pt(pt(3.)).mono(TypeStyle::Caption2).text_color(p.faint).child(t))
                    })
                    .when_some(self.emit.clone(), |d, emit| d.child(actions(&r.post, emit, p))),
            );
        (r.bounds, band.into_any_element())
    }
}

/// Slack's way, as MessageRow has it (MessageViews.swift:393): the quick reactions in a small bar over the post's
/// top corner, on the surface with a hairline and a soft shadow. At the row's top, inside it, so reaching for it keeps
/// the post hovered. Then a line and the ⋯, which opens the post's menu under it (VEL-101: `PostEvent::More`).
fn actions(post: &str, emit: Emit, p: &next_theme::Palette) -> impl IntoElement + use<> {
    let mut bar = div()
        .absolute()
        .top(pt(-3.))
        .right_0()
        .flex()
        .items_center()
        .px(pt(Space::XS))
        .py(pt(2.))
        .rounded(pt(7.))
        .bg(p.surface)
        .border_1()
        .border_color(alpha(p.text, 0.1))
        .shadow_sm();
    for e in QUICK_REACTIONS {
        let (emit, post) = (emit.clone(), post.to_string());
        bar = bar.child(
            div()
                .id(SharedString::from(format!("hover-react-{e}")))
                .debug_selector(|| format!("hover-react-{e}"))
                .flex()
                .items_center()
                .justify_center()
                .w(pt(26.))
                .h(pt(24.))
                .rounded(pt(5.))
                .cursor_pointer()
                .hover(|d| d.bg(alpha(p.text, 0.08)))
                .typed(TypeStyle::Body, p)
                .line_height(gpui::relative(1.3))
                .child(e)
                .on_click(move |_, _, cx| emit(PostEvent::React { post: post.clone(), emoji: e.to_string() }, cx)),
        );
    }
    // Swift's Divider().frame(height: 16) and its ⋯ ("More actions"): the menu opens at its foot
    let post = post.to_string();
    bar.child(div().mx(pt(2.)).w(gpui::px(1.)).h(pt(16.)).bg(alpha(p.text, 0.12))).child(
        div()
            .id("hover-more")
            .debug_selector(|| "hover-more".to_string())
            .flex()
            .items_center()
            .justify_center()
            .w(pt(26.))
            .h(pt(24.))
            .rounded(pt(5.))
            .cursor_pointer()
            .hover(|d| d.bg(alpha(p.text, 0.08)))
            .typed(TypeStyle::Body, p)
            .text_color(p.dim)
            .child("⋯")
            .on_click(move |e, _, cx| emit(PostEvent::More { post: post.clone(), at: e.position() }, cx)),
    )
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use gpui::{Context, Entity, IntoElement, Modifiers, Pixels, Point, Render, TestAppContext, VisualTestContext, Window, div, point, prelude::*, px};

    use crate::ThreadView;
    use crate::ctx::PostEvent;

    /// A thread's posts with their hover over them, as the app's thread column has them, and a panel beside them.
    struct Columns {
        posts: Entity<ThreadView>,
        beside: f32,
    }
    impl Render for Columns {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let hover = self.posts.read(cx).hover_view();
            div()
                .size_full()
                .flex()
                .child(div().relative().flex_1().min_w_0().h_full().child(self.posts.clone()).child(hover))
                .child(div().flex_none().w(px(self.beside)).h_full())
        }
    }

    /// The newest post hovered, in a 1000 pt window with a `beside` pt panel: its bar drawn, and where its 👍 is, which a
    /// click there presses.
    fn hovered(cx: &mut TestAppContext, beside: f32) -> (Entity<Columns>, Entity<ThreadView>, Point<Pixels>, &mut VisualTestContext) {
        cx.update(|cx| next_theme::install(cx, "day"));
        let board = next_board::fixture();
        let (columns, cx) = cx.add_window_view(|_, cx| Columns { posts: cx.new(|cx| ThreadView::new(board, "ch_30003", cx)), beside });
        cx.simulate_resize(gpui::size(px(1000.), px(900.)));
        draw(cx);
        let posts = columns.read_with(cx, |c, _| c.posts.clone());
        let row = posts.read_with(cx, |v, _| {
            let vp = v.list_viewport();
            v.hover_row(point(vp.center().x, vp.bottom() - px(12.)))
        });
        assert!(row.is_some(), "a post under the pointer");
        posts.read_with(cx, |v, _| v.hover_view()).update(cx, |h, cx| h.set(row, cx));
        draw(cx);
        let bar = cx.debug_bounds("hover-react-👍").expect("its bar");
        assert!(bar.right() <= px(1000. - beside), "over its post: {bar:?}");
        assert!(reacts(&posts, bar.center(), cx), "a click on it reacts: {bar:?}");
        draw(cx);
        (columns, posts, bar.center(), cx)
    }

    /// Whether a click at `at` presses a quick reaction: whether a bar is drawn there. Not `debug_bounds`, which keeps an
    /// element's bounds after it's gone (next-keys-smoke's SCENARIOS.md).
    fn reacts(posts: &Entity<ThreadView>, at: Point<Pixels>, cx: &mut VisualTestContext) -> bool {
        let reacted = Rc::new(Cell::new(false));
        let heard = reacted.clone();
        posts.update(cx, |v, _| v.on_event(move |e, _| heard.set(heard.get() || matches!(e, PostEvent::React { .. }))));
        cx.simulate_click(at, Modifiers::none());
        cx.run_until_parked();
        reacted.get()
    }

    fn draw(cx: &mut VisualTestContext) {
        cx.run_until_parked();
        cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear();
        });
        cx.run_until_parked();
    }

    /// VEL-190: a panel opened beside the posts, by a key with the pointer still: the hovered post's band and bar go, they
    /// don't stay where the post was, over the panel. Before, they were drawn at the row's old place in the window.
    #[gpui::test]
    fn a_panel_opened_beside_the_posts_isnt_under_the_hover(cx: &mut TestAppContext) {
        let (columns, posts, bar, cx) = hovered(cx, 0.);
        columns.update(cx, |c, cx| {
            c.beside = 600.;
            cx.notify();
        });
        draw(cx);
        assert!(!reacts(&posts, bar, cx), "not over the panel");
    }

    /// VEL-190: the pointer gone from the posts (into a panel beside them), no post is hovered.
    #[gpui::test]
    fn the_pointer_gone_from_the_posts_nothing_is_hovered(cx: &mut TestAppContext) {
        let (_, posts, bar, cx) = hovered(cx, 300.);
        cx.simulate_mouse_move(point(px(900.), px(400.)), None, Modifiers::none());
        draw(cx);
        assert_eq!(posts.read_with(cx, |v, cx| v.hover_view().read(cx).row().map(|r| r.post.clone())), None);
        assert!(!reacts(&posts, bar, cx), "no bar where it was");
    }
}
