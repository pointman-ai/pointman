//! Widgets screens share, and the helpers for a screen's accessibility tree.
//!
//! A screen's tree: wrap each element a person could name or click in `track(&rects, id)` (it records where the
//! element ended up), then, once a frame, build nodes from the recorded rects and hand them to `gpui_a11y::A11y`
//! (see crates/next-example for the whole loop). Node ids are yours: give each view its own range.

pub mod a11y;
pub mod demo;
pub mod load;
pub mod pasteboard;
pub mod text_input;
pub mod tip;

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use gpui::{Bounds, IntoElement, Pixels, canvas, prelude::*};

pub use gpui_a11y::accesskit;
pub use load::{LoadFailure, stale_banner};
pub use text_input::{Submitted, TextInput};
pub use tip::tip;

/// Accessibility node id bands, one per screen, so two screens never share an id:
///
/// | band | screen |
/// |---|---|
/// | 100_000..110_000 | posts (next-posts): the on-screen posts, 20 ids a post, wrapped |
/// | 110_000..120_000 | reply box (next-reply) |
/// | 120_000..130_000 | projects (next-projects) |
/// | 130_000..140_000 | panes (next-panes) |
/// | 140_000..190_000 | later screens, 10_000 each |
/// | 200_000..210_000 | Today (next-today): its sections, todos, add and edit fields, the history sheet |
/// | 190_000..200_000 | reply box's own lists (next-reply): the "/" commands, attached files, vim mode, its errors |
/// | 1_000_000..2_000_000 | post rows (next-posts): one node per post in a thread, at 1_000_000 + its index |
///
/// Nobody else uses 1_000_000..2_000_000.
///
/// where elements ended up (window points), by node id
pub type Rects = Rc<RefCell<HashMap<u64, Bounds<Pixels>>>>;

/// Records where this element ends up. Put it inside a `relative()` element, as a child. It covers the parent's whole
/// box: its edges, not its content's (an absolute child with `size_full` and no insets starts inside the parent's padding).
pub fn track(rects: &Rects, id: u64) -> impl IntoElement + use<> {
    let rects = rects.clone();
    canvas(
        move |b, _, _| {
            rects.borrow_mut().insert(id, b);
        },
        |_, _, _, _| {},
    )
    .absolute()
    .top(gpui::px(0.))
    .left(gpui::px(0.))
    .right(gpui::px(0.))
    .bottom(gpui::px(0.))
}

pub fn arect(b: Bounds<Pixels>) -> accesskit::Rect {
    let f = |p: Pixels| f32::from(p) as f64;
    accesskit::Rect { x0: f(b.left()), y0: f(b.top()), x1: f(b.right()), y1: f(b.bottom()) }
}

/// Forgets the rects of the ids in `range`: a view does this when it renders, so only what it drew this frame is in
/// its tree.
pub fn forget(rects: &Rects, range: std::ops::Range<u64>) {
    rects.borrow_mut().retain(|k, _| !range.contains(k));
}

/// the actions a screen's accessibility tree is sent from outside (a click, a set-value), by node id
pub type Requests = std::sync::mpsc::Receiver<accesskit::ActionRequest>;

/// Calls `f(view, request)` for each request agent-desktop makes, on the main thread.
pub fn serve<V: 'static>(
    view: gpui::WeakEntity<V>,
    rx: Requests,
    cx: &mut gpui::App,
    mut f: impl FnMut(&mut V, accesskit::ActionRequest, &mut gpui::Context<V>) + 'static,
) {
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor().timer(std::time::Duration::from_millis(20)).await;
            while let Ok(req) = rx.try_recv() {
                if view.update(cx, |v, cx| f(v, req, cx)).is_err() {
                    return;
                }
            }
        }
    })
    .detach();
}

/// VEL-70: gpui's line-layout cache keeps a clamped text apart from the same text laid out with no clamp. Files' post
/// rows (`line_clamp(3)`) were handed a line wrapped at 0 px with no clamp (a wrap at every letter), and shape_text's
/// count of wrapped lines overflowed on the next line. The fix is the cache key's `max_lines` (vendored gpui,
/// text_system/line_layout.rs); this keeps it if gpui is synced again.
#[cfg(test)]
mod gpui_text_cache {
    use gpui::{TestAppContext, TextRun, font, px};

    #[gpui::test]
    fn a_clamped_text_never_gets_its_unclamped_layout(cx: &mut TestAppContext) {
        let window = cx.add_empty_window();
        window.update(|window, _| {
            let text = "Render v2 and the cut.\n[image]";
            let run = TextRun { len: text.len(), font: font(".SystemUIFont"), color: gpui::black(), background_color: None, underline: None, strikethrough: None };
            let shaped = |clamp| window.text_system().shape_text(text.into(), px(14.), std::slice::from_ref(&run), Some(px(0.)), clamp).unwrap();
            let open = shaped(None);
            assert!(open[0].wrap_boundaries.len() > 2, "at 0 px it wraps at every letter: {}", open[0].wrap_boundaries.len());
            // before the fix this panicked here: the first line came back with every-letter wraps, past the clamp
            let clamped = shaped(Some(3));
            let wraps: usize = clamped.iter().map(|l| l.wrap_boundaries.len()).sum();
            assert!(wraps <= 2, "3 lines at most, so 2 wraps: {wraps}");
        });
    }
}
