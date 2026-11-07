//! Local patch (VEL-56): frame timing and render counts for the latency bench. Not in upstream gpui.
//!
//! A frame, as the display link drives it: `start` (the tick reaches the window, before its `on_next_frame` callbacks
//! run), `draw_done` (layout, prepaint and paint are finished: `Window::draw`), `present_done` (the present call has
//! returned: the scene is handed to the GPU). The screen showing it is up to a vsync later, and isn't observable here.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::time::Instant;

/// The newest frame that drew, with its marks.
#[derive(Clone, Copy, Debug, Default)]
pub struct FrameStats {
    /// frames drawn so far
    pub n: u64,
    /// the display link's tick reached the window
    pub start: Option<Instant>,
    /// layout, prepaint and paint finished
    pub draw_done: Option<Instant>,
    /// the present call returned
    pub present_done: Option<Instant>,
}

thread_local! {
    static LAST: Cell<FrameStats> = const { Cell::new(FrameStats { n: 0, start: None, draw_done: None, present_done: None }) };
    static TICK: Cell<Option<Instant>> = const { Cell::new(None) };
    static RENDERS: RefCell<HashMap<&'static str, u64>> = RefCell::new(HashMap::new());
}

/// the newest frame's marks
pub fn last() -> FrameStats {
    LAST.with(|l| l.get())
}

/// how many times each view type's `render` ran since the last call, most first
pub fn take_renders() -> Vec<(&'static str, u64)> {
    let mut v: Vec<_> = RENDERS.with(|r| r.borrow_mut().drain().collect());
    v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    v
}

pub(crate) fn tick() {
    TICK.with(|t| t.set(Some(Instant::now())));
}

pub(crate) fn draw_done() {
    let now = Instant::now();
    LAST.with(|l| {
        let mut s = l.get();
        s.n += 1;
        s.start = TICK.with(|t| t.get());
        s.draw_done = Some(now);
        s.present_done = None;
        l.set(s);
    });
}

pub(crate) fn present_done() {
    let now = Instant::now();
    LAST.with(|l| {
        let mut s = l.get();
        s.present_done = Some(now);
        l.set(s);
    });
}

pub(crate) fn rendered(view: &'static str) {
    RENDERS.with(|r| *r.borrow_mut().entry(view).or_default() += 1);
}

/// counts one named event (a list item built, say) with the render counts; `take_renders` returns it too
pub fn count(name: &'static str) {
    rendered(name)
}
