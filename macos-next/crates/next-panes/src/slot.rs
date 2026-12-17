//! The slot a native view sits in: web pages are NSViews, which always draw above GPUI (vel29-risks,
//! check 1; spike/vel29-risks de8e3fb91). So nothing GPUI draws (a menu, a popover, a sheet) can cover one, they keep
//! the ⌘-keys, and they don't give focus back on a GPUI click. The slot:
//!
//!   - the tile paints a canvas where the view goes; **every frame** the canvas's bounds reach the host (`place`);
//!   - while an overlay is open the slot says it's not `visible`, so the host hides the view (and shows it again after);
//!   - a click on the tile's own chrome calls `release_focus`: the host gives the window's key view back to GPUI;
//!   - a native view that took a click calls `PanesView::slot_took_focus(tile)`, so the tiles' focus follows it.
//!
//! The owner of the native view implements `NativeHost` and gives it to `PanesView::set_native`. The view starts with
//! page_pane.rs's, which shows an extension's page.

use gpui::{Bounds, Pixels, Window};
use next_board::pb::PaneFormat;
use std::cell::RefCell;
use std::rc::Rc;

pub trait NativeHost {
    /// Called with each frame's bounds (window points) of a pane's slot. `visible` is false while something of GPUI's
    /// is drawn over the panes (an overlay), or the tile isn't on screen (another is zoomed): hide the view then, and
    /// show it again when it's true. `frame`: the edge (points) of the frame the slot sits inside, so its corners are
    /// concentric with the frame's, and whether its top is the frame's too (no strip over it).
    fn place(&mut self, pane: &str, format: PaneFormat, bounds: Bounds<Pixels>, frame: (f32, bool), visible: bool, window: &Window);
    /// The pane's slot is gone (its tile closed): drop the view.
    fn remove(&mut self, pane: &str);
    /// A tile's chrome was clicked or keyed: take the key view back to GPUI's window.
    fn release_focus(&mut self);
    /// The tile with this pane has the focus (a keyboard move to it): give its view the key view.
    fn take_focus(&mut self, pane: &str);
    /// Every 50 ms while it `showing`: what its views wait on moves on (page_pane.rs: a page's files and messages). The
    /// panes whose view was clicked since, so their tiles take the focus.
    fn tick(&mut self) -> Vec<String> {
        vec![]
    }
    /// whether it has a view now, so `tick` is wanted
    fn showing(&self) -> bool {
        false
    }
}

pub type SharedHost = Rc<RefCell<dyn NativeHost>>;

/// the slot's canvas: it takes its bounds in prepaint and tells the host in paint, every frame
pub fn canvas(host: Option<SharedHost>, pane: String, format: PaneFormat, frame: (f32, bool), visible: bool) -> impl gpui::IntoElement {
    use gpui::prelude::*;
    gpui::canvas(
        move |b, _, _| b,
        move |_, b, window, _| {
            if let Some(h) = &host {
                h.borrow_mut().place(&pane, format, b, frame, visible, window);
            }
        },
    )
    .absolute()
    .size_full()
}
