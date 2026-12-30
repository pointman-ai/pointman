//! Mac views inside the GPUI window: a video or a sound in AVKit's player, a PDF in PDFKit's view, anything else in Quick Look's.
//!
//! GPUI draws into one NSView; these are subviews of it, kept at a GPUI element's bounds (VEL-29's risk check 1,
//! spike/vel29-risks on branch vel29/risks). `slot(id, content)` is that element: a canvas that, as it paints, puts the
//! view at its bounds, clipped to what's visible of it (the content mask: a scrolled page cuts it). The window's last
//! element is `sweep()`: a slot no screen or panel painted this frame comes off the window, its player stopped (a
//! closed panel paints nothing, so its player goes with it; VEL-147). Each screen names its own slots: two panels'
//! players are two players. A view is drawn over GPUI's, so nothing of GPUI's can sit on top of it.
//!
//! The keys (VEL-147): a slot's view is AppKit's first responder only while GPUI's focus is on that slot (`set_keys`:
//! the screen says so as it draws), as a terminal's and a web page's are. Clicking the view says so (`clicked`), and its
//! screen gives the slot GPUI's focus. Anywhere else has the focus: GPUI's view takes AppKit's keys back, at the frame's
//! end and before any key goes on, so Space, the arrows and J/K/L typed in a reply never reach a player. The keyboard
//! gets there too: the screen gives its slot the focus (Return on it), and Esc, which a player would keep, goes to GPUI's
//! view first, so the screen hears it and takes the focus back.
//!
//! What GPUI draws over a slot (VEL-147): an overlay puts `cover()` in itself (a menu, a picker, a sheet, the command
//! bar, a dragged panel), and it counts as it's laid out, before anything paints. A slot under one comes off the window
//! while it's there, and the frame it showed is drawn in its place, under the overlay: a video's picture as its player
//! last decoded it (its sound goes on), a PDF's or Quick Look's view as it drew. Once the cover's gone the view's back,
//! live, in the same frame.
//!
//! A PDF zooms as ZoomingPDFView does (MediaViews.swift): from fit to 12 times it, its pinch too; ⌘-scroll zooms it
//! at the pointer (a scroll still scrolls its pages), and `zoom_key` is View › Actual Size, Zoom In and Zoom Out. The
//! scrolls are read from the app's queue before the view has them (an AppKit monitor, as MediaEvents.swift's), each
//! gesture's use kept to its end (zoom::ScrollLatch). The same monitor reads the window's pinches, which GPUI has no
//! event for, and hands them on to every Files view (`PinchFeed`): over its image, a view zooms with them.
//!
//! A video zooms into its frame, playing or paused, as ZoomingPlayerView does: a scroll or a pinch zooms at the pointer
//! (by zoom::ScrollUse::over_media, as an image), a drag on the picture pans once zoomed in and a double-click there
//! fits it again, and `zoom_key` steps it. AVKit's own player and controls: its picture drawn bigger by the
//! AVPlayerLayer it's drawn in (found in its layers; with none there it doesn't zoom).
//!
//! One window: `attach(window)` once, when it opens. Elsewhere than a Mac, a slot draws nothing.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::{IntoElement, RenderImage, Window, canvas, prelude::*};

/// What a slot shows.
#[derive(Clone, Debug, PartialEq)]
pub enum Content {
    Video(PathBuf),
    Audio(PathBuf),
    Pdf(PathBuf),
    QuickLook(PathBuf),
}

impl Content {
    pub fn path(&self) -> &Path {
        match self {
            Content::Video(p) | Content::Audio(p) | Content::Pdf(p) | Content::QuickLook(p) => p,
        }
    }
}

/// Where a slot is, in window points, and what's visible of it: the view's frame and its container's, in AppKit's
/// coordinates (from the bottom left unless the parent is flipped). None: nothing of it is visible.
pub fn frames(
    bounds: gpui::Bounds<gpui::Pixels>,
    clip: gpui::Bounds<gpui::Pixels>,
    parent_height: f32,
    flipped: bool,
) -> Option<([f32; 4], [f32; 4])> {
    let inter = bounds.intersect(&clip);
    if inter.size.width <= gpui::px(0.) || inter.size.height <= gpui::px(0.) {
        return None;
    }
    let f = |p: gpui::Pixels| f32::from(p);
    let (bx, by, bw, bh) = (f(bounds.origin.x), f(bounds.origin.y), f(bounds.size.width), f(bounds.size.height));
    let (ix, iy, iw, ih) = (f(inter.origin.x), f(inter.origin.y), f(inter.size.width), f(inter.size.height));
    // GPUI's coordinates are from the top left; AppKit's from the bottom left
    let cy = if flipped { iy } else { parent_height - iy - ih };
    let ky = if flipped { by - iy } else { ih - (by - iy) - bh };
    Some(([ix, cy, iw, ih], [bx - ix, ky, bw, bh]))
}

/// Whether something drawn over a slot (`cover`) is over the part of it that shows.
pub fn covered(visible: gpui::Bounds<gpui::Pixels>, covers: &[gpui::Bounds<gpui::Pixels>]) -> bool {
    covers.iter().any(|c| {
        let i = c.intersect(&visible);
        i.size.width > gpui::px(0.) && i.size.height > gpui::px(0.)
    })
}

/// A slot under a cover this frame: its view is off the window, and this is drawn in its place (the frame it showed,
/// where it showed it, in window points; none when it had none to give). A video's box is black around its picture.
pub struct Covered {
    pub still: Option<(Arc<RenderImage>, gpui::Bounds<gpui::Pixels>)>,
    pub black: bool,
}

/// The element that holds a Mac view: give it a size (it fills its parent).
pub fn slot(id: &str, content: Content) -> impl IntoElement + use<> {
    let id = id.to_string();
    canvas(
        |bounds, _, _| bounds,
        move |bounds, _, window, _| {
            let clip = window.content_mask().bounds;
            if let Some(c) = imp::place(&id, &content, bounds, clip) {
                if c.black {
                    window.paint_quad(gpui::fill(bounds, gpui::black()));
                }
                if let Some((image, at)) = c.still {
                    let _ = window.paint_image(at, gpui::Corners::default(), image, 0, false);
                }
            }
        },
    )
    .absolute()
    .size_full()
}

/// Put this in any element GPUI draws over the panels (a menu, a picker, a sheet, a dragged panel): a Mac view under
/// it comes off while it's there, the frame it showed drawn in its place. It's `next_ui::cover`, which a screen's own
/// overlays mark without needing this crate. Counted as it's laid out.
pub fn cover() -> impl IntoElement {
    next_ui::cover()
}

/// The window's last element, once (after every overlay): a slot this frame didn't paint comes off the window and
/// its player stops; the keys go where GPUI's focus is (`set_keys`); the stills drawn for covered slots that aren't
/// any more leave GPUI's atlas.
pub fn sweep() -> impl IntoElement {
    gpui::deferred(
        canvas(
            |_, _, _| (),
            |_, _, window, _| {
                imp::end();
                for image in imp::take_drops() {
                    let _ = window.drop_image(image);
                }
            },
        )
        .absolute()
        .size_0(),
    )
    .with_priority(usize::MAX)
}

/// Whether the slot `id` is under a cover now (its view off the window, its still drawn): for tests and the trace.
pub fn is_covered(id: &str) -> bool {
    imp::is_covered(id)
}

/// Whether the slot `id` has GPUI's focus, as its screen draws: its view takes AppKit's keys (a video's Space, arrows,
/// J/K/L) while it has, and gives them back to GPUI's view once it hasn't.
pub fn set_keys(id: &str, on: bool) {
    imp::set_keys(id, on)
}

/// Whether the slot `id`'s view has AppKit's keys now: for tests and the trace.
pub fn has_keys(id: &str) -> bool {
    imp::has_keys(id)
}

/// The slot with GPUI's focus, as its screen last drew (its view takes AppKit's keys): for tests and the trace.
pub fn keys_slot() -> Option<String> {
    imp::keys_slot()
}

/// Ready once the slot `id`'s view is clicked (a click on a Mac view never reaches GPUI): its screen gives it the focus.
pub async fn clicked(id: &str) {
    imp::clicked(id).await
}

/// Ready with where (window points, from the top left) the slot `id`'s view was right-clicked, once its screen has
/// said it wants them (`set_menu`, VEL-166): a press on a Mac view never reaches GPUI, so its screen hears of it here and
/// opens its file's menu, and the view's own menu doesn't open. Other slots' right-clicks are their views' as ever.
pub async fn menu_asked(id: &str) -> gpui::Point<gpui::Pixels> {
    imp::menu_asked(id).await
}

/// Whether the slot `id`'s right-clicks are its screen's file menu (a file panel's video) or its view's own.
pub fn set_menu(id: &str, on: bool) {
    imp::set_menu(id, on)
}

/// Whether the slot `id`'s right-clicks are its screen's file menu now (for tests and the trace).
pub fn takes_menu(id: &str) -> bool {
    imp::takes_menu(id)
}

/// A video slot's player: whether it's playing (None: no player there).
pub fn playing(id: &str) -> Option<bool> {
    imp::playing(id)
}

/// Plays a video slot's player, or pauses it while it plays (Space on its screen); false with no player there.
pub fn play_pause(id: &str) -> bool {
    imp::play_pause(id)
}

/// Presses the slot `id`'s view as a click on it does: AppKit's keys go to it, and its screen hears of the click
/// (`clicked`). For checks in a real window; a person's click comes through AppKit.
pub fn press(id: &str) {
    imp::press(id)
}

/// Takes the slot `id` off the window now, its player stopped (its screen is gone).
pub fn forget(id: &str) {
    imp::forget(id)
}

/// The slots on the window now, shown or not: for tests and the trace.
pub fn slots() -> Vec<String> {
    imp::slots()
}

/// Finds the window's view, once, when it opens.
pub fn attach(window: &Window) {
    imp::attach(window)
}

/// A video slot's player: where it is, in seconds.
pub fn time(id: &str) -> Option<f64> {
    imp::time(id)
}

/// A video slot's player: go to `secs`, and play from there if `play`.
pub fn seek(id: &str, secs: f64, play: bool) {
    imp::seek(id, secs, play)
}

/// A slot shown this frame (not hidden): for tests and the accessibility tree.
pub fn shown(id: &str) -> bool {
    imp::shown(id)
}

/// New players start muted (a demo checked by an agent on someone's Mac): `POINTMAN_NEXT_MUTE=1` sets it too.
pub fn set_muted(muted: bool) {
    imp::set_muted(muted)
}

/// Shows a file in Finder, selected.
pub fn reveal(path: &Path) -> bool {
    imp::reveal(path)
}

/// Actual Size, Zoom In, Zoom Out (0, 1, -1) on a PDF slot that shows, about its middle: false with none.
pub fn zoom_key(id: &str, by: i32) -> bool {
    imp::zoom_key(id, by)
}

/// The page the slots are on has scrolled them part-way out of sight: a scroll over a video goes on scrolling it.
pub fn set_page_scrolled(scrolled: bool) {
    imp::set_page_scrolled(scrolled)
}

/// A pinch in the window: how much bigger it makes things (0.1: a tenth), and where, in GPUI's window points (from
/// the top left).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pinch {
    pub by: f32,
    pub at: gpui::Point<gpui::Pixels>,
}

/// One Files view's pinches (VEL-165): every pinch goes to every view, the Files screen's and each file panel's, and each
/// zooms only if it's over its own image. With one queue for all of them, whichever view had asked last took them all,
/// and a file panel's image never zoomed while another view had them.
pub struct PinchFeed(u64);

#[derive(Default)]
struct PinchFeeds {
    next: u64,
    feeds: Vec<(u64, Vec<Pinch>, Option<std::task::Waker>)>,
}

thread_local! {
    /// the views' feeds: the pinches not yet handed on to each, and its waiting
    static FEEDS: std::cell::RefCell<PinchFeeds> = std::cell::RefCell::new(PinchFeeds::default());
}

impl PinchFeed {
    #[allow(clippy::new_without_default)]
    pub fn new() -> PinchFeed {
        FEEDS.with(|f| {
            let mut f = f.borrow_mut();
            f.next += 1;
            let id = f.next;
            f.feeds.push((id, Vec::new(), None));
            PinchFeed(id)
        })
    }

    /// The window's pinches since this view last asked, once there are some (never, elsewhere than a Mac).
    pub async fn next(&self) -> Vec<Pinch> {
        std::future::poll_fn(|cx| {
            FEEDS.with(|f| {
                let mut f = f.borrow_mut();
                let Some(feed) = f.feeds.iter_mut().find(|feed| feed.0 == self.0) else { return std::task::Poll::Pending };
                if feed.1.is_empty() {
                    feed.2 = Some(cx.waker().clone());
                    std::task::Poll::Pending
                } else {
                    std::task::Poll::Ready(std::mem::take(&mut feed.1))
                }
            })
        })
        .await
    }
}

impl Drop for PinchFeed {
    fn drop(&mut self) {
        let id = self.0;
        let _ = FEEDS.try_with(|f| {
            if let Ok(mut f) = f.try_borrow_mut() {
                f.feeds.retain(|feed| feed.0 != id);
            }
        });
    }
}

/// A pinch to every view's feed; those waiting are woken once it's let go of.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn hand_on(p: Pinch) {
    let waiting: Vec<std::task::Waker> = FEEDS.with(|f| {
        let Ok(mut f) = f.try_borrow_mut() else { return vec![] };
        f.feeds
            .iter_mut()
            .filter_map(|feed| {
                feed.1.push(p);
                feed.2.take()
            })
            .collect()
    });
    for w in waiting {
        w.wake();
    }
}

#[cfg(not(target_os = "macos"))]
mod imp {
    use super::*;
    pub fn place(_: &str, _: &Content, _: gpui::Bounds<gpui::Pixels>, _: gpui::Bounds<gpui::Pixels>) -> Option<Covered> {
        None
    }
    pub fn take_drops() -> Vec<Arc<RenderImage>> {
        vec![]
    }
    pub fn is_covered(_: &str) -> bool {
        false
    }
    pub fn end() {
        next_ui::clear_covers();
    }
    pub fn set_keys(_: &str, _: bool) {}
    pub fn has_keys(_: &str) -> bool {
        false
    }
    pub fn keys_slot() -> Option<String> {
        None
    }
    pub async fn clicked(_: &str) {
        std::future::pending().await
    }
    pub async fn menu_asked(_: &str) -> gpui::Point<gpui::Pixels> {
        std::future::pending().await
    }
    pub fn set_menu(_: &str, _: bool) {}
    pub fn takes_menu(_: &str) -> bool {
        false
    }
    pub fn forget(_: &str) {}
    pub fn playing(_: &str) -> Option<bool> {
        None
    }
    pub fn press(_: &str) {}
    pub fn play_pause(_: &str) -> bool {
        false
    }
    pub fn slots() -> Vec<String> {
        vec![]
    }
    pub fn attach(_: &Window) {}
    pub fn time(_: &str) -> Option<f64> {
        None
    }
    pub fn seek(_: &str, _: f64, _: bool) {}
    pub fn shown(_: &str) -> bool {
        false
    }
    pub fn reveal(_: &Path) -> bool {
        false
    }
    pub fn set_muted(_: bool) {}
    pub fn zoom_key(_: &str, _: i32) -> bool {
        false
    }
    pub fn set_page_scrolled(_: bool) {}
}

#[cfg(target_os = "macos")]
mod imp {
    use super::*;
    use crate::zoom::{self, Phase, ScrollUse};
    use block2::RcBlock;
    use objc2::MainThreadMarker;
    use objc2::rc::Retained;
    use objc2::runtime::{AnyObject, NSObjectProtocol, ProtocolObject};
    use objc2::{Message, msg_send, sel};
    use objc2_av_foundation::AVPlayerItemVideoOutput;
    use objc2_core_foundation::{CFRetained, CFString};
    use objc2_core_video::{
        CVPixelBuffer, CVPixelBufferGetBaseAddress, CVPixelBufferGetBytesPerRow, CVPixelBufferGetHeight, CVPixelBufferGetWidth,
        CVPixelBufferLockBaseAddress, CVPixelBufferLockFlags, CVPixelBufferUnlockBaseAddress, kCVPixelBufferPixelFormatTypeKey,
        kCVPixelFormatType_32BGRA,
    };
    use objc2_app_kit::{
        NSBitmapFormat, NSEvent, NSEventMask, NSEventModifierFlags, NSEventPhase, NSEventType, NSResponder, NSView, NSWindow,
    };
    use objc2_av_foundation::{AVPlayer, AVPlayerLayer};
    use objc2_av_kit::{AVPlayerView, AVPlayerViewControlsStyle};
    use objc2_core_media::CMTime;
    use objc2_foundation::{NSDictionary, NSNumber, NSPoint, NSRect, NSSize, NSString, NSURL};
    use objc2_pdf_kit::{PDFDocument, PDFView};
    use objc2_quartz_core::{CALayer, CATransaction, CATransform3D};
    use objc2_quick_look_ui::{QLPreviewView, QLPreviewViewStyle};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use std::cell::{Cell, RefCell};
    use std::collections::HashMap;
    use std::ptr::NonNull;

    struct Slot {
        content: Content,
        container: Retained<NSView>,
        child: Retained<NSView>,
        player: Option<Retained<AVPlayer>>,
        /// a PDF's view: shown from its first page once it has its size (it opens at the bottom of a resized page)
        pdf: Option<Retained<PDFView>>,
        /// a video's view, and how far into its frame you've looked
        video: Option<Retained<AVPlayerView>>,
        zoom: zoom::ImageZoom,
        stamp: u64,
        last: Option<([f32; 4], [f32; 4])>,
        /// a video's frames as its player decodes them, for the still drawn while it's covered (AVPlayerItemVideoOutput)
        output: Option<Retained<AVPlayerItemVideoOutput>>,
        /// under a cover: the frame it showed and where, from its box's top left (none: it had none to give)
        covered: bool,
        still: Option<(Arc<RenderImage>, [f32; 4])>,
    }

    thread_local! {
        static PARENT: RefCell<Option<Retained<NSView>>> = const { RefCell::new(None) };
        static SLOTS: RefCell<HashMap<String, Slot>> = RefCell::new(HashMap::new());
        static FRAME: Cell<u64> = const { Cell::new(0) };
        static MUTED: Cell<bool> = Cell::new(std::env::var("POINTMAN_NEXT_MUTE").is_ok_and(|v| v == "1"));
        /// the scrolls over a PDF, from the app's queue, and the gesture's use so far
        static MONITOR: RefCell<Option<Retained<AnyObject>>> = const { RefCell::new(None) };
        static LATCH: RefCell<zoom::ScrollLatch> = RefCell::new(zoom::ScrollLatch::default());
        /// the slot a scroll gesture zooms or pans, and the video a drag pans (with where it was, from the top left)
        static TARGET: RefCell<Option<String>> = const { RefCell::new(None) };
        static DRAG: RefCell<Option<(String, NSPoint)>> = const { RefCell::new(None) };
        static PAGE_SCROLLED: Cell<bool> = const { Cell::new(false) };
        /// the slot with GPUI's focus (its view takes AppKit's keys), as its screen last drew
        static KEYS: RefCell<Option<String>> = const { RefCell::new(None) };
        /// the slots clicked and not yet answered, and who waits for each
        static CLICKS: RefCell<HashMap<String, (bool, Option<std::task::Waker>)>> = RefCell::new(HashMap::new());
        /// the slots whose right-clicks are their screen's file menu (set_menu), and each one's right-click not yet
        /// handed on (where), and who's waiting for it (VEL-166)
        static MENU_SLOTS: RefCell<std::collections::HashSet<String>> = RefCell::new(std::collections::HashSet::new());
        static MENUS: RefCell<HashMap<String, (Option<gpui::Point<gpui::Pixels>>, Option<std::task::Waker>)>> =
            RefCell::new(HashMap::new());
        /// the stills done with, for GPUI's atlas to let go
        static DROPS: RefCell<Vec<Arc<RenderImage>>> = const { RefCell::new(Vec::new()) };
    }

    pub fn take_drops() -> Vec<Arc<RenderImage>> {
        DROPS.with(|d| d.try_borrow_mut().map(|mut d| std::mem::take(&mut *d)).unwrap_or_default())
    }

    fn drop_still(slot: &mut Slot) {
        if let Some((image, _)) = slot.still.take() {
            DROPS.with(|d| d.borrow_mut().push(image));
        }
    }

    pub fn is_covered(id: &str) -> bool {
        SLOTS.with(|s| s.try_borrow().ok().is_some_and(|s| s.get(id).is_some_and(|sl| sl.covered)))
    }

    /// The frame a video's player shows now, in BGRA, from the output on its item: None before it's decoded one.
    fn frame_of(output: &AVPlayerItemVideoOutput, player: &AVPlayer) -> Option<Arc<RenderImage>> {
        let t = unsafe { player.currentTime() };
        let buf: *mut CVPixelBuffer =
            unsafe { msg_send![output, copyPixelBufferForItemTime: t, itemTimeForDisplay: std::ptr::null_mut::<CMTime>()] };
        // SAFETY: a copy: ours to release
        let pixels: CFRetained<CVPixelBuffer> = unsafe { CFRetained::from_raw(NonNull::new(buf)?) };
        if unsafe { CVPixelBufferLockBaseAddress(&pixels, CVPixelBufferLockFlags::ReadOnly) } != 0 {
            return None;
        }
        let (w, h, row) = (CVPixelBufferGetWidth(&pixels), CVPixelBufferGetHeight(&pixels), CVPixelBufferGetBytesPerRow(&pixels));
        let base = CVPixelBufferGetBaseAddress(&pixels) as *const u8;
        let data = (!base.is_null() && w > 0 && h > 0 && row >= w * 4).then(|| {
            let mut data = Vec::with_capacity(w * h * 4);
            for y in 0..h {
                // SAFETY: locked, and each row holds `row` bytes, of which the first w × 4 are the picture's
                data.extend_from_slice(unsafe { std::slice::from_raw_parts(base.add(y * row), w * 4) });
            }
            data
        });
        unsafe { CVPixelBufferUnlockBaseAddress(&pixels, CVPixelBufferLockFlags::ReadOnly) };
        let image = image::RgbaImage::from_raw(w as u32, h as u32, data?)?;
        Some(Arc::new(RenderImage::new(vec![image::Frame::new(image)])))
    }

    /// A view as it draws itself (a PDF's, Quick Look's), in BGRA at the window's scale: None when AppKit gives no
    /// 8-bit RGBA picture of it.
    fn picture_of(v: &NSView) -> Option<Arc<RenderImage>> {
        let r = v.bounds();
        let rep = v.bitmapImageRepForCachingDisplayInRect(r)?;
        v.cacheDisplayInRect_toBitmapImageRep(r, &rep);
        let (w, h, row) = (rep.pixelsWide(), rep.pixelsHigh(), rep.bytesPerRow());
        if rep.bitsPerPixel() != 32 || rep.bitmapFormat().contains(NSBitmapFormat::AlphaFirst) || w <= 0 || h <= 0 {
            return None;
        }
        let (w, h, row) = (w as usize, h as usize, row as usize);
        let base = rep.bitmapData() as *const u8;
        if base.is_null() || row < w * 4 {
            return None;
        }
        let mut data = Vec::with_capacity(w * h * 4);
        for y in 0..h {
            // SAFETY: the rep's own bytes, `row` to a row
            data.extend_from_slice(unsafe { std::slice::from_raw_parts(base.add(y * row), w * 4) });
        }
        for px in data.chunks_exact_mut(4) {
            px.swap(0, 2); // RGBA → GPUI's BGRA
        }
        let image = image::RgbaImage::from_raw(w as u32, h as u32, data)?;
        Some(Arc::new(RenderImage::new(vec![image::Frame::new(image)])))
    }

    /// What a slot showed as a cover came over it, and where in its box (from the top left): a video's frame where its
    /// picture is (zoomed as it was), else the whole view.
    fn still_of(slot: &Slot) -> Option<(Arc<RenderImage>, [f32; 4])> {
        match (&slot.video, &slot.player, &slot.output) {
            (Some(v), Some(p), Some(o)) => {
                let image = frame_of(o, p)?;
                let (fit, bx) = unsafe { video_geometry(v) };
                if fit.0 <= 0. || fit.1 <= 0. {
                    return None;
                }
                let (x, y, w, h) = slot.zoom.rect(fit, bx);
                Some((image, [x, y, w, h]))
            }
            _ => {
                let b = slot.child.bounds().size;
                Some((picture_of(&slot.child)?, [0., 0., b.width as f32, b.height as f32]))
            }
        }
    }

    /// whether the window's first responder is `v` or a view inside it
    fn is_responder(w: &NSWindow, v: &NSView) -> bool {
        w.firstResponder().is_some_and(|r: Retained<NSResponder>| {
            let any: &AnyObject = &r;
            any.downcast_ref::<NSView>().is_some_and(|view| std::ptr::eq(view, v) || view.isDescendantOf(v))
        })
    }

    pub fn set_keys(id: &str, on: bool) {
        let changed = KEYS.with(|k| {
            let Ok(mut k) = k.try_borrow_mut() else { return false };
            let was = k.clone();
            if on {
                *k = Some(id.to_string());
            } else if k.as_deref() == Some(id) {
                *k = None;
            }
            *k != was
        });
        if changed {
            route_keys();
        }
    }

    pub fn keys_slot() -> Option<String> {
        KEYS.with(|k| k.borrow().clone())
    }

    pub fn has_keys(id: &str) -> bool {
        PARENT.with(|p| {
            let p = p.try_borrow().ok()?;
            let w = p.as_ref()?.window()?;
            SLOTS.with(|s| Some(s.try_borrow().ok()?.get(id).is_some_and(|sl| is_responder(&w, &sl.child))))
        })
        .unwrap_or(false)
    }

    /// AppKit's keys where GPUI's focus is: the slot with it (shown) is the first responder; with none, a slot's view
    /// that has them gives them back to GPUI's view. A terminal's or a web page's keys are left alone.
    fn route_keys() {
        route_keys_to(KEYS.with(|k| k.try_borrow().ok().and_then(|k| k.clone())));
    }

    /// Esc with no modifier: GPUI's view has it whichever slot has the focus (a player keeps it), so the slot's screen
    /// hears it and gives the focus back to itself (VEL-147)
    fn is_escape(e: &NSEvent) -> bool {
        let mods = NSEventModifierFlags::Command
            | NSEventModifierFlags::Control
            | NSEventModifierFlags::Option
            | NSEventModifierFlags::Shift;
        e.keyCode() == 53 && !e.modifierFlags().intersects(mods)
    }

    /// AppKit's keys to the slot `want` (shown), or with none back to GPUI's view.
    fn route_keys_to(want: Option<String>) {
        if mtm().is_none() {
            return;
        }
        PARENT.with(|p| {
            let Ok(p) = p.try_borrow() else { return };
            let Some(parent) = p.as_ref() else { return };
            let Some(w) = parent.window() else { return };
            SLOTS.with(|s| {
                let Ok(s) = s.try_borrow() else { return };
                match want.as_deref().and_then(|id| s.get(id)).filter(|sl| !sl.container.isHidden()) {
                    Some(sl) => {
                        if !is_responder(&w, &sl.child) {
                            w.makeFirstResponder(Some(&sl.child));
                        }
                    }
                    None => {
                        if s.values().any(|sl| is_responder(&w, &sl.container)) {
                            w.makeFirstResponder(Some(parent));
                        }
                    }
                }
            });
        });
    }

    /// A press on a slot's view (any of them: a video, a PDF, Quick Look's), for `clicked`.
    fn note_click(e: &NSEvent) {
        let Some(Some(id)) = under(e, true) else { return };
        clicked_now(id);
    }

    fn clicked_now(id: String) {
        let waiting = CLICKS.with(|c| {
            let mut c = c.try_borrow_mut().ok()?;
            let w = c.entry(id).or_default();
            w.0 = true;
            w.1.take()
        });
        if let Some(w) = waiting {
            w.wake();
        }
    }

    /// Ready once its slot's been clicked.
    struct Clicked(String);

    impl std::future::Future for Clicked {
        type Output = ();

        fn poll(self: std::pin::Pin<&mut Self>, cx: &mut std::task::Context<'_>) -> std::task::Poll<()> {
            CLICKS.with(|c| {
                let mut c = c.borrow_mut();
                let w = c.entry(self.0.clone()).or_default();
                if std::mem::take(&mut w.0) {
                    std::task::Poll::Ready(())
                } else {
                    w.1 = Some(cx.waker().clone());
                    std::task::Poll::Pending
                }
            })
        }
    }

    pub async fn clicked(id: &str) {
        Clicked(id.to_string()).await
    }

    pub fn set_menu(id: &str, on: bool) {
        MENU_SLOTS.with(|m| {
            if let Ok(mut m) = m.try_borrow_mut() {
                if on {
                    m.insert(id.to_string());
                } else {
                    m.remove(id);
                }
            }
        });
    }

    pub fn takes_menu(id: &str) -> bool {
        MENU_SLOTS.with(|m| m.try_borrow().is_ok_and(|m| m.contains(id)))
    }

    /// A right-click on a slot's view whose screen wants it (`set_menu`), for `menu_asked`: taken, so the view's own menu
    /// doesn't open. Any other slot's goes on to its view.
    fn menu_click(e: &NSEvent) -> bool {
        let Some(Some(id)) = under(e, true) else { return false };
        if !takes_menu(&id) {
            return false;
        }
        let Some(at) = window_point(e) else { return false };
        let waiting = MENUS.with(|c| {
            let mut c = c.try_borrow_mut().ok()?;
            let w = c.entry(id).or_default();
            w.0 = Some(at);
            w.1.take()
        });
        if let Some(w) = waiting {
            w.wake();
        }
        true
    }

    pub async fn menu_asked(id: &str) -> gpui::Point<gpui::Pixels> {
        std::future::poll_fn(|cx| {
            MENUS.with(|c| {
                let mut c = c.borrow_mut();
                let w = c.entry(id.to_string()).or_default();
                match w.0.take() {
                    Some(at) => std::task::Poll::Ready(at),
                    None => {
                        w.1 = Some(cx.waker().clone());
                        std::task::Poll::Pending
                    }
                }
            })
        })
        .await
    }

    pub fn forget(id: &str) {
        let gone = SLOTS.with(|s| s.try_borrow_mut().ok().and_then(|mut s| s.remove(id)));
        if let Some(slot) = gone {
            remove(&slot);
        }
        CLICKS.with(|c| {
            if let Ok(mut c) = c.try_borrow_mut() {
                c.remove(id);
            }
        });
        MENUS.with(|c| {
            if let Ok(mut c) = c.try_borrow_mut() {
                c.remove(id);
            }
        });
        set_menu(id, false);
        set_keys(id, false);
    }

    pub fn slots() -> Vec<String> {
        SLOTS.with(|s| s.try_borrow().map(|s| s.keys().cloned().collect()).unwrap_or_default())
    }

    pub fn playing(id: &str) -> Option<bool> {
        SLOTS.with(|s| s.try_borrow().ok()?.get(id)?.player.as_ref().map(|p| unsafe { p.rate() } != 0.))
    }

    pub fn play_pause(id: &str) -> bool {
        let Some(p) = SLOTS.with(|s| s.try_borrow().ok()?.get(id)?.player.clone()) else { return false };
        unsafe {
            if p.rate() != 0. {
                p.pause();
            } else {
                // played to its end: from the start again, as AVKit's own Space does
                let end = p.currentItem().map(|i| i.duration().seconds()).filter(|e| e.is_finite());
                if end.is_some_and(|e| p.currentTime().seconds() >= e - 0.05) {
                    p.seekToTime(CMTime::with_seconds(0., 600));
                }
                p.play();
            }
        }
        true
    }

    pub fn press(id: &str) {
        let shown = PARENT.with(|p| {
            let p = p.try_borrow().ok()?;
            let w = p.as_ref()?.window()?;
            SLOTS.with(|s| {
                let s = s.try_borrow().ok()?;
                let sl = s.get(id).filter(|sl| !sl.container.isHidden())?;
                w.makeFirstResponder(Some(&sl.child));
                Some(())
            })
        });
        if shown.is_some() {
            clicked_now(id.to_string());
        }
    }

    pub fn set_page_scrolled(scrolled: bool) {
        PAGE_SCROLLED.with(|p| p.set(scrolled));
    }

    pub fn set_muted(muted: bool) {
        MUTED.with(|m| m.set(muted));
    }

    fn mtm() -> Option<MainThreadMarker> {
        MainThreadMarker::new()
    }

    fn rect(r: [f32; 4]) -> NSRect {
        NSRect::new(NSPoint::new(r[0] as f64, r[1] as f64), NSSize::new(r[2] as f64, r[3] as f64))
    }

    fn url(p: &Path) -> Retained<NSURL> {
        NSURL::fileURLWithPath(&NSString::from_str(&p.to_string_lossy()))
    }

    pub fn attach(window: &Window) {
        // AppKit's views and monitors are the main thread's: a test window (off it, with no platform window) has none
        if mtm().is_none() {
            return;
        }
        if let Ok(h) = HasWindowHandle::window_handle(window)
            && let RawWindowHandle::AppKit(a) = h.as_raw()
        {
            // SAFETY: GPUI's window handle is its content NSView, alive as long as the window
            let v: Option<Retained<NSView>> = unsafe { Retained::retain(a.ns_view.as_ptr() as *mut NSView) };
            PARENT.with(|p| *p.borrow_mut() = v);
        }
        MONITOR.with(|m| {
            if m.borrow().is_some() {
                return;
            }
            // nil: taken, the view under it doesn't have it; a pinch not over a video goes on as well as being handed on
            let block = RcBlock::new(|e: NonNull<NSEvent>| -> *mut NSEvent {
                let ev = unsafe { e.as_ref() };
                let taken = match ev.r#type() {
                    NSEventType::ScrollWheel => scrolled(ev),
                    NSEventType::Magnify => {
                        let zoomed = pinched_video(ev);
                        if !zoomed {
                            pinched(ev);
                        }
                        zoomed
                    }
                    // a key goes where GPUI's focus is, whatever AppKit's first responder was left as; Esc goes to GPUI's
                    // view, for the slot's screen to take the focus back (VEL-147)
                    NSEventType::KeyDown | NSEventType::KeyUp => {
                        if is_escape(ev) {
                            route_keys_to(None);
                        } else {
                            route_keys();
                        }
                        false
                    }
                    NSEventType::LeftMouseDown => {
                        note_click(ev);
                        pressed(ev)
                    }
                    // VEL-166: a right-click on a slot's view is its file's menu, the app's, not the view's
                    NSEventType::RightMouseDown => menu_click(ev),
                    _ => pressed(ev),
                };
                if taken { std::ptr::null_mut() } else { e.as_ptr() }
            });
            let mask = NSEventMask::ScrollWheel
                | NSEventMask::Magnify
                | NSEventMask::LeftMouseDown
                | NSEventMask::LeftMouseDragged
                | NSEventMask::LeftMouseUp
                | NSEventMask::RightMouseDown
                | NSEventMask::KeyDown
                | NSEventMask::KeyUp;
            *m.borrow_mut() = unsafe { NSEvent::addLocalMonitorForEventsMatchingMask_handler(mask, &block) };
        });
    }

    /// A pinch in the slots' window, handed on to every view's `PinchFeed`, where GPUI reads a scroll (from the
    /// content's top left).
    fn pinched(e: &NSEvent) {
        let Some(at) = window_point(e) else { return };
        super::hand_on(Pinch { by: e.magnification() as f32, at });
    }

    /// Where an event is in the slots' window, in GPUI's points from its content's top left: None in another window.
    fn window_point(e: &NSEvent) -> Option<gpui::Point<gpui::Pixels>> {
        let m = mtm()?;
        PARENT.with(|p| {
            let p = p.try_borrow().ok()?;
            let parent = p.as_ref()?;
            let here = e.window(m).zip(parent.window()).is_some_and(|(a, b)| std::ptr::eq(&*a, &*b));
            let l = e.locationInWindow();
            let h = parent.bounds().size.height;
            here.then(|| gpui::point(gpui::px(l.x as f32), gpui::px((h - l.y) as f32)))
        })
    }

    /// The slot whose PDF or video (`any`: or Quick Look's view) shows under an event, in the slots' window: Some(None)
    /// over none, None out of that window (or while the slots are being placed).
    fn under(e: &NSEvent, any: bool) -> Option<Option<String>> {
        let m = mtm()?;
        PARENT.with(|p| {
            let p = p.try_borrow().ok()?;
            let parent = p.as_ref()?;
            if !e.window(m).zip(parent.window()).is_some_and(|(a, b)| std::ptr::eq(&*a, &*b)) {
                return None;
            }
            let at = parent.convertPoint_fromView(e.locationInWindow(), None);
            SLOTS.with(|s| {
                let s = s.try_borrow().ok()?;
                let hit = s.iter().find(|(_, sl)| {
                    (any || sl.pdf.is_some() || sl.video.is_some())
                        && !sl.container.isHidden()
                        && contains(sl.container.frame(), at)
                });
                Some(hit.map(|(id, _)| id.clone()))
            })
        })
    }

    /// A slot's PDF, its video and the video's zoom.
    type Views = (Option<Retained<PDFView>>, Option<Retained<AVPlayerView>>, zoom::ImageZoom);

    /// A slot's views, for a moment (not borrowed while they're used).
    fn views(id: &str) -> Option<Views> {
        SLOTS.with(|s| s.try_borrow().ok()?.get(id).map(|sl| (sl.pdf.clone(), sl.video.clone(), sl.zoom)))
    }

    /// A video's zoom kept, once drawn.
    fn keep_zoom(id: &str, z: zoom::ImageZoom) {
        SLOTS.with(|s| {
            if let Ok(mut s) = s.try_borrow_mut()
                && let Some(sl) = s.get_mut(id)
            {
                sl.zoom = z;
            }
        });
    }

    /// A scroll in the app, before any view has it, as its gesture's first move over a PDF or a video decided: ⌘ zooms
    /// a PDF at the pointer (a scroll scrolls it); a video zooms at the pointer or pans as an image does. A zoom doesn't
    /// coast. Anything else goes on. True: taken.
    fn scrolled(e: &NSEvent) -> bool {
        let Some(hit) = under(e, false) else { return false };
        let phase = e.phase();
        let phase = if phase.contains(NSEventPhase::Began) || phase.contains(NSEventPhase::MayBegin) {
            Phase::Started
        } else if phase.contains(NSEventPhase::Ended) || phase.contains(NSEventPhase::Cancelled) {
            Phase::Ended
        } else {
            Phase::Moved
        };
        let precise = e.hasPreciseScrollingDeltas();
        let k = if precise { 1. } else { 12. }; // a wheel's click: 12 points
        let (dx, dy) = (e.scrollingDeltaX() * k, e.scrollingDeltaY() * k);
        let keys = e.modifierFlags();
        let (command, option) =
            (keys.contains(NSEventModifierFlags::Command), keys.contains(NSEventModifierFlags::Option));
        let found = hit.as_deref().and_then(views);
        let mut decided = false;
        let Ok(taken) = LATCH.with(|l| {
            l.try_borrow_mut().map(|mut l| {
                l.take(phase, precise, dx != 0. || dy != 0., hit.is_some(), e.timestamp(), || {
                    decided = true;
                    match &found {
                        Some((Some(_), _, _)) => {
                            if command {
                                ScrollUse::Zoom
                            } else {
                                ScrollUse::Pass
                            }
                        }
                        Some((_, Some(v), z)) if unsafe { can_zoom(v) } => {
                            let scrolled = PAGE_SCROLLED.with(|p| p.get());
                            ScrollUse::over_media(dx as f32, dy as f32, option, command, z.zoomed_in(), scrolled)
                        }
                        _ => ScrollUse::Pass,
                    }
                })
            })
        }) else {
            return false;
        };
        if decided {
            TARGET.with(|t| *t.borrow_mut() = hit.clone());
        }
        if taken.used == ScrollUse::Pass {
            return false;
        }
        // the gesture's view, under the pointer or not now
        let Some(id) = TARGET.with(|t| t.borrow().clone()) else { return true };
        let Some((pdf, video, z)) = views(&id) else { return true };
        unsafe {
            match (taken.used, pdf, video) {
                (ScrollUse::Zoom, Some(pdf), _) if !taken.momentum => {
                    let at = pdf.convertPoint_fromView(e.locationInWindow(), None);
                    zoom_pdf(&pdf, pdf.scaleFactor() * zoom::scrolled(dy as f32) as f64, Some(at));
                }
                (ScrollUse::Zoom, _, Some(v)) if !taken.momentum => {
                    let (fit, bx) = video_geometry(&v);
                    let at = from_centre(&v, e, bx);
                    keep_zoom(&id, show_zoom(&v, z.zoomed(z.scale * zoom::scrolled(dy as f32), at, fit, bx)));
                }
                (ScrollUse::Pan, _, Some(v)) => {
                    let (fit, bx) = video_geometry(&v);
                    keep_zoom(&id, show_zoom(&v, z.panned((dx as f32, dy as f32), fit, bx)));
                }
                _ => {}
            }
        }
        true
    }

    /// A pinch over a video that can zoom: zoomed at the pointer (true: taken).
    fn pinched_video(e: &NSEvent) -> bool {
        let Some(Some(id)) = under(e, false) else { return false };
        let Some((_, Some(v), z)) = views(&id) else { return false };
        unsafe {
            if !can_zoom(&v) {
                return false;
            }
            let (fit, bx) = video_geometry(&v);
            let at = from_centre(&v, e, bx);
            keep_zoom(&id, show_zoom(&v, z.zoomed(z.scale * (1. + e.magnification() as f32), at, fit, bx)));
        }
        true
    }

    /// A press, drag or release: zoomed in, a press on a video's picture (not its controls) pans it and a double-click
    /// fits it again; at fit they're AVKit's, as before. True: taken.
    fn pressed(e: &NSEvent) -> bool {
        match e.r#type() {
            NSEventType::LeftMouseDown => {
                let Some(Some(id)) = under(e, false) else { return false };
                let Some((_, Some(v), z)) = views(&id) else { return false };
                if !z.zoomed_in() || !unsafe { on_picture(&v, e) } {
                    return false;
                }
                if e.clickCount() >= 2 {
                    keep_zoom(&id, unsafe { show_zoom(&v, zoom::ImageZoom::default()) });
                }
                let at = top_left(&v, e);
                DRAG.with(|d| *d.borrow_mut() = Some((id, at))); // its release is ours too
                true
            }
            NSEventType::LeftMouseDragged => {
                let Some((id, from)) = DRAG.with(|d| d.borrow().clone()) else { return false };
                let Some((_, Some(v), z)) = views(&id) else { return false };
                let at = top_left(&v, e);
                let (fit, bx) = unsafe { video_geometry(&v) };
                let by = ((at.x - from.x) as f32, (at.y - from.y) as f32);
                keep_zoom(&id, unsafe { show_zoom(&v, z.panned(by, fit, bx)) });
                DRAG.with(|d| *d.borrow_mut() = Some((id, at)));
                true
            }
            NSEventType::LeftMouseUp => DRAG.with(|d| d.borrow_mut().take()).is_some(),
            _ => false,
        }
    }

    /// Where an event is in a view, from its top left.
    fn top_left(v: &NSView, e: &NSEvent) -> NSPoint {
        let p = v.convertPoint_fromView(e.locationInWindow(), None);
        if v.isFlipped() { p } else { NSPoint::new(p.x, v.bounds().size.height - p.y) }
    }

    fn from_centre(v: &NSView, e: &NSEvent, bx: (f32, f32)) -> (f32, f32) {
        let p = top_left(v, e);
        (p.x as f32 - bx.0 / 2., p.y as f32 - bx.1 / 2.)
    }

    /// The picture fitted in the player (AVKit's videoBounds), and the player's size.
    unsafe fn video_geometry(v: &AVPlayerView) -> ((f32, f32), (f32, f32)) {
        let (fit, b) = (unsafe { v.videoBounds() }.size, v.bounds().size);
        ((fit.width as f32, fit.height as f32), (b.width as f32, b.height as f32))
    }

    unsafe fn can_zoom(v: &AVPlayerView) -> bool {
        let (fit, _) = unsafe { video_geometry(v) };
        picture_layer(v).is_some() && fit.0 > 0. && fit.1 > 0.
    }

    /// The layer AVKit draws the picture in.
    fn picture_layer(v: &AVPlayerView) -> Option<Retained<AVPlayerLayer>> {
        fn find(l: &CALayer) -> Option<Retained<AVPlayerLayer>> {
            if let Ok(p) = l.retain().downcast::<AVPlayerLayer>() {
                return Some(p);
            }
            unsafe { l.sublayers() }?.iter().find_map(|s| find(&s))
        }
        let top = v.layer()?;
        find(&top)
    }

    /// Kept over the box and drawn: the picture's layer scaled and moved, cut to the player, its frame analysis (Live
    /// Text over a paused frame, which would sit where the frame was) off while zoomed in. The zoom as kept.
    unsafe fn show_zoom(v: &AVPlayerView, z: zoom::ImageZoom) -> zoom::ImageZoom {
        let (fit, bx) = unsafe { video_geometry(v) };
        let z = if fit.0 > 0. && fit.1 > 0. { z.clamped(fit, bx) } else { zoom::ImageZoom::default() };
        let Some(layer) = picture_layer(v) else { return z };
        let b = layer.bounds();
        let a = layer.anchorPoint();
        let (k, tx, ty) =
            z.transform((b.origin.x, b.origin.y, b.size.width, b.size.height), (a.x, a.y), layer.contentsAreFlipped());
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        layer.setMasksToBounds(true);
        layer.setSublayerTransform(CATransform3D {
            m11: k,
            m12: 0.,
            m13: 0.,
            m14: 0.,
            m21: 0.,
            m22: k,
            m23: 0.,
            m24: 0.,
            m31: 0.,
            m32: 0.,
            m33: 1.,
            m34: 0.,
            m41: tx,
            m42: ty,
            m43: 0.,
            m44: 1.,
        });
        CATransaction::commit();
        let zoomed_in = z.zoomed_in();
        if v.respondsToSelector(sel!(allowsVideoFrameAnalysis)) && unsafe { v.allowsVideoFrameAnalysis() } == zoomed_in
        {
            unsafe { v.setAllowsVideoFrameAnalysis(!zoomed_in) };
        }
        z
    }

    /// The press is on the picture, not on the controls over it: what's under it is the picture's view or holds it.
    /// Asked of the player's own views, by AppKit's sums (ZoomingPlayerView.onPicture).
    unsafe fn on_picture(v: &AVPlayerView, e: &NSEvent) -> bool {
        fn all(v: &NSView) -> Vec<Retained<NSView>> {
            let mut out = vec![v.retain()];
            for s in v.subviews().iter() {
                out.extend(all(&s));
            }
            out
        }
        let Some(host) = picture_layer(v).and_then(|l| l.superlayer()) else { return false };
        let Some(view) = all(v).into_iter().find(|s| s.layer().is_some_and(|l| std::ptr::eq(&*l, &*host))) else {
            return false;
        };
        let Some(outer) = (unsafe { v.superview() }) else { return false };
        let Some(hit) = v.hitTest(outer.convertPoint_fromView(e.locationInWindow(), None)) else { return false };
        hit.isDescendantOf(&view) || (view.isDescendantOf(&hit) && hit.isDescendantOf(v))
    }

    fn contains(r: NSRect, p: NSPoint) -> bool {
        p.x >= r.origin.x && p.x <= r.origin.x + r.size.width && p.y >= r.origin.y && p.y <= r.origin.y + r.size.height
    }

    /// Fit at the least, 12 times it at the most, the pinch's too.
    unsafe fn bound(pdf: &PDFView) {
        let fit = unsafe { pdf.scaleFactorForSizeToFit() };
        if fit <= 0. {
            return;
        }
        unsafe {
            if pdf.minScaleFactor() != fit {
                pdf.setMinScaleFactor(fit);
            }
            if pdf.maxScaleFactor() != fit * zoom::MOST as f64 {
                pdf.setMaxScaleFactor(fit * zoom::MOST as f64);
            }
        }
    }

    /// Zoomed to `to`, what's under `at` (in the view; None: its middle) kept there.
    unsafe fn zoom_pdf(pdf: &PDFView, to: f64, at: Option<NSPoint>) {
        unsafe {
            bound(pdf);
            let b = pdf.bounds();
            let at = at.unwrap_or(NSPoint::new(b.origin.x + b.size.width / 2., b.origin.y + b.size.height / 2.));
            let s = to.max(pdf.minScaleFactor()).min(pdf.maxScaleFactor());
            let clip = pdf.documentView().and_then(|d| d.enclosingScrollView()).map(|v| v.contentView());
            let (Some(page), Some(clip)) = (pdf.pageForPoint_nearest(at, true), clip) else {
                pdf.setScaleFactor(s);
                return;
            };
            let view: &NSView = pdf;
            let spot = pdf.convertPoint_toPage(at, &page);
            pdf.setScaleFactor(s);
            pdf.layoutDocumentView();
            let was = clip.convertPoint_fromView(at, Some(view));
            let now = clip.convertPoint_fromView(pdf.convertPoint_fromPage(spot, &page), Some(view));
            let mut r = clip.bounds();
            r.origin.x += now.x - was.x;
            r.origin.y += now.y - was.y;
            clip.scrollToPoint(clip.constrainBoundsRect(r).origin);
            if let Some(v) = clip.enclosingScrollView() {
                v.reflectScrolledClipView(&clip);
            }
        }
    }

    pub fn zoom_key(id: &str, by: i32) -> bool {
        let pdf = SLOTS
            .with(|s| s.try_borrow().ok()?.get(id).filter(|sl| !sl.container.isHidden()).and_then(|sl| sl.pdf.clone()));
        let Some(pdf) = pdf else { return zoom_video_key(id, by) };
        unsafe {
            if by == 0 {
                // fit, as a new size fits it
                bound(&pdf);
                pdf.setScaleFactor(pdf.scaleFactorForSizeToFit());
            } else {
                zoom_pdf(&pdf, pdf.scaleFactor() * if by > 0 { 1.5 } else { 1. / 1.5 }, None);
            }
        }
        true
    }

    type Made =
        (Retained<NSView>, Option<Retained<AVPlayer>>, Option<Retained<PDFView>>, Option<Retained<AVPlayerView>>);

    fn make(content: &Content, m: MainThreadMarker) -> Made {
        let f = rect([0., 0., 100., 100.]);
        match content {
            Content::Video(p) => unsafe {
                let v = AVPlayerView::initWithFrame(m.alloc(), f);
                let player = AVPlayer::playerWithURL(&url(p), m);
                player.setMuted(MUTED.with(|m| m.get()));
                v.setPlayer(Some(&player));
                v.setControlsStyle(AVPlayerViewControlsStyle::Floating);
                v.setShowsFullScreenToggleButton(true);
                (Retained::into_super(v.clone()), Some(player), None, Some(v))
            },
            // MB-1239: its bar always shows the time played and the length (Quick Look's shows neither on a dark window)
            Content::Audio(p) => unsafe {
                let v = AVPlayerView::initWithFrame(m.alloc(), f);
                let player = AVPlayer::playerWithURL(&url(p), m);
                player.setMuted(MUTED.with(|m| m.get()));
                v.setPlayer(Some(&player));
                v.setControlsStyle(AVPlayerViewControlsStyle::Inline);
                (Retained::into_super(v), Some(player), None, None)
            },
            Content::Pdf(p) => unsafe {
                let v = PDFView::initWithFrame(m.alloc(), f);
                if let Some(doc) = PDFDocument::initWithURL(m.alloc(), &url(p)) {
                    v.setDocument(Some(&doc));
                }
                v.setDisplayMode(objc2_pdf_kit::PDFDisplayMode::SinglePageContinuous);
                (Retained::into_super(v.clone()), None, Some(v), None)
            },
            Content::QuickLook(p) => unsafe {
                let v = QLPreviewView::initWithFrame_style(m.alloc(), f, QLPreviewViewStyle::Normal);
                match v {
                    Some(v) => {
                        let u = url(p);
                        v.setPreviewItem(Some(ProtocolObject::from_ref(&*u)));
                        (Retained::into_super(v), None, None, None)
                    }
                    None => (NSView::initWithFrame(m.alloc(), f), None, None, None),
                }
            },
        }
    }

    /// Off the window, its player stopped. AppKit's keys, if it had them, go back to GPUI's view first: taken off with
    /// them, the window itself would have them, and nothing would answer a key.
    fn remove(slot: &Slot) {
        if let Some(p) = &slot.player {
            unsafe { p.pause() };
        }
        if let Some((image, _)) = &slot.still {
            DROPS.with(|d| d.borrow_mut().push(image.clone()));
        }
        if let (Some(w), Some(parent)) = (slot.container.window(), unsafe { slot.container.superview() })
            && is_responder(&w, &slot.container)
        {
            w.makeFirstResponder(Some(&parent));
        }
        slot.container.removeFromSuperview();
    }

    /// A video's frames as its player decodes them, in BGRA, kept for a still (AVPlayerItemVideoOutput on its item).
    fn video_output(player: &AVPlayer) -> Option<Retained<AVPlayerItemVideoOutput>> {
        unsafe {
            let key: &NSString = &*(kCVPixelBufferPixelFormatTypeKey as *const CFString as *const NSString);
            let bgra = NSNumber::numberWithUnsignedInt(kCVPixelFormatType_32BGRA);
            let value: &AnyObject = &bgra;
            let attrs = NSDictionary::<NSString, AnyObject>::from_slices(&[key], &[value]);
            let out = AVPlayerItemVideoOutput::initWithPixelBufferAttributes(<AVPlayerItemVideoOutput as objc2::AnyThread>::alloc(), Some(&attrs));
            player.currentItem()?.addOutput(&out);
            Some(out)
        }
    }

    pub fn place(
        id: &str,
        content: &Content,
        bounds: gpui::Bounds<gpui::Pixels>,
        clip: gpui::Bounds<gpui::Pixels>,
    ) -> Option<Covered> {
        let m = mtm()?;
        let frame = FRAME.with(|f| f.get());
        let covers = next_ui::covers();
        PARENT.with(|p| {
            let p = p.borrow();
            let parent = p.as_ref()?;
            SLOTS.with(|s| {
                let mut s = s.borrow_mut();
                if s.get(id).is_some_and(|sl| sl.content != *content)
                    && let Some(old) = s.remove(id)
                {
                    remove(&old);
                }
                let slot = s.entry(id.to_string()).or_insert_with(|| {
                    let (child, player, pdf, video) = make(content, m);
                    let output = player.as_deref().and_then(video_output);
                    let container = NSView::initWithFrame(m.alloc(), rect([0., 0., 1., 1.]));
                    container.setClipsToBounds(true);
                    container.addSubview(&child);
                    parent.addSubview(&container);
                    let zoom = zoom::ImageZoom::default();
                    Slot {
                        content: content.clone(),
                        container,
                        child,
                        player,
                        pdf,
                        video,
                        zoom,
                        stamp: 0,
                        last: None,
                        output,
                        covered: false,
                        still: None,
                    }
                });
                slot.stamp = frame;
                let ph = parent.bounds().size.height as f32;
                let fr = frames(bounds, clip, ph, parent.isFlipped());
                // under something GPUI draws over it: off the window, the frame it showed drawn in its place (VEL-147)
                if fr.is_some() && covered(bounds.intersect(&clip), &covers) {
                    if !slot.covered {
                        slot.covered = true;
                        slot.still = still_of(slot);
                    }
                    if !slot.container.isHidden() {
                        slot.container.setHidden(true);
                    }
                    let at = |r: [f32; 4]| {
                        gpui::Bounds::new(
                            gpui::point(bounds.origin.x + gpui::px(r[0]), bounds.origin.y + gpui::px(r[1])),
                            gpui::size(gpui::px(r[2]), gpui::px(r[3])),
                        )
                    };
                    let still = slot.still.as_ref().map(|(image, r)| (image.clone(), at(*r)));
                    return Some(Covered { still, black: slot.video.is_some() });
                }
                if slot.covered {
                    slot.covered = false;
                    drop_still(slot);
                }
                match fr {
                    None => {
                        if !slot.container.isHidden() {
                            slot.container.setHidden(true);
                        }
                    }
                    Some(fr) => {
                        if slot.last != Some(fr) || slot.container.isHidden() {
                            let first = slot.last.is_none();
                            let resized = slot.last.is_none_or(|l| l.1[2..] != fr.1[2..]);
                            slot.last = Some(fr);
                            slot.container.setFrame(rect(fr.0));
                            slot.child.setFrame(rect(fr.1));
                            slot.container.setHidden(false);
                            if let Some(v) = &slot.video {
                                // a new size: still over the box, and drawn so
                                slot.zoom = unsafe { show_zoom(v, slot.zoom) };
                            }
                            if let (true, Some(pdf)) = (resized, &slot.pdf) {
                                // its scale was worked out at the frame it was made with: fit its width again
                                unsafe {
                                    pdf.layoutDocumentView();
                                    bound(pdf);
                                    pdf.setScaleFactor(pdf.scaleFactorForSizeToFit());
                                    if first {
                                        pdf.goToFirstPage(None);
                                    }
                                }
                            }
                        }
                    }
                }
                None
            })
        })
    }

    /// The window's frame is drawn: a slot it didn't paint (its panel closed, its screen left, its file not one a
    /// Mac view shows) is taken out of the window and its player stopped; the keys go where GPUI's focus is.
    pub fn end() {
        let frame = FRAME.with(|f| f.get());
        // (who waits for a slot's clicks waits on: its screen may paint it again)
        let gone: Vec<Slot> = SLOTS.with(|s| {
            let Ok(mut s) = s.try_borrow_mut() else { return vec![] };
            let stale: Vec<String> = s.iter().filter(|(_, sl)| sl.stamp != frame).map(|(id, _)| id.clone()).collect();
            stale.iter().filter_map(|id| s.remove(id)).collect()
        });
        for slot in &gone {
            remove(slot);
        }
        // the next frame's overlays count again as they're laid out
        next_ui::clear_covers();
        FRAME.with(|f| f.set(frame.wrapping_add(1)));
        route_keys();
    }

    /// A zoom key on a video slot that shows: stepped about its middle (true even when its picture can't zoom: the key
    /// was its).
    fn zoom_video_key(id: &str, by: i32) -> bool {
        let shows = SLOTS.with(|s| s.try_borrow().ok().and_then(|s| s.get(id).map(|sl| !sl.container.isHidden())));
        let Some((_, Some(v), z)) = views(id).filter(|_| shows == Some(true)) else { return false };
        unsafe {
            if can_zoom(&v) {
                let (fit, bx) = video_geometry(&v);
                keep_zoom(id, show_zoom(&v, z.stepped(by, fit, bx)));
            }
        }
        true
    }

    pub fn time(id: &str) -> Option<f64> {
        SLOTS
            .with(|s| s.borrow().get(id)?.player.as_ref().map(|p| unsafe { p.currentTime().seconds() }))
            .filter(|t| t.is_finite())
    }

    pub fn seek(id: &str, secs: f64, play: bool) {
        SLOTS.with(|s| {
            if let Some(p) = s.borrow().get(id).and_then(|sl| sl.player.clone()) {
                unsafe {
                    p.seekToTime(CMTime::with_seconds(secs, 600));
                    if play {
                        p.play();
                    }
                }
            }
        });
    }

    pub fn shown(id: &str) -> bool {
        SLOTS.with(|s| s.borrow().get(id).is_some_and(|sl| !sl.container.isHidden()))
    }

    /// VEL-173: Finder is opened from a block of its own on the main queue, never in the caller's turn. A caller is a
    /// click or a key, with gpui's App borrowed, and NSWorkspace can spin a nested run loop (the Services menu's
    /// check): the main queue drains in it, and a queued gpui task borrowing the App again aborts the app.
    /// Off the main thread it's false, as before (another crate's test, say).
    pub fn reveal(path: &Path) -> bool {
        if !(cfg!(test) || mtm().is_some()) || !path.exists() {
            return false;
        }
        let path = path.to_path_buf();
        later(Box::new(move || show_selected(&path)));
        true
    }

    #[cfg(not(test))]
    fn later(f: Box<dyn FnOnce() + Send>) {
        dispatch2::DispatchQueue::main().exec_async(f);
    }

    #[cfg(not(test))]
    fn show_selected(path: &Path) {
        let ws = objc2_app_kit::NSWorkspace::sharedWorkspace();
        ws.activateFileViewerSelectingURLs(&objc2_foundation::NSArray::from_retained_slice(&[url(path)]));
    }

    #[cfg(test)]
    thread_local! {
        /// a test's main queue: what `later` was given, run by `run_later`
        static LATER: RefCell<Vec<Box<dyn FnOnce() + Send>>> = const { RefCell::new(vec![]) };
        /// what a test's Finder was asked to show
        static SHOWN_IN_FINDER: RefCell<Vec<PathBuf>> = const { RefCell::new(vec![]) };
    }

    #[cfg(test)]
    fn later(f: Box<dyn FnOnce() + Send>) {
        LATER.with(|l| l.borrow_mut().push(f));
    }

    #[cfg(test)]
    fn show_selected(path: &Path) {
        SHOWN_IN_FINDER.with(|s| s.borrow_mut().push(path.to_path_buf()));
    }

    /// Runs what's queued for the main queue, as the run loop would once the caller's turn is over.
    #[cfg(test)]
    pub(super) fn run_later() {
        for f in LATER.with(|l| std::mem::take(&mut *l.borrow_mut())) {
            f();
        }
    }

    #[cfg(test)]
    pub(super) fn shown_in_finder() -> Vec<PathBuf> {
        SHOWN_IN_FINDER.with(|s| s.borrow().clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{Bounds, point, px, size};

    fn b(x: f32, y: f32, w: f32, h: f32) -> Bounds<gpui::Pixels> {
        Bounds { origin: point(px(x), px(y)), size: size(px(w), px(h)) }
    }

    #[test]
    fn a_slot_is_placed_from_the_bottom_left_and_cut_to_what_shows() {
        // all of it shows, in a 700-high window
        let (c, k) = frames(b(10., 100., 300., 200.), b(0., 0., 900., 700.), 700., false).unwrap();
        assert_eq!(c, [10., 400., 300., 200.]);
        assert_eq!(k, [0., 0., 300., 200.]);
        // scrolled up: its top 50 under the page's top edge (clip starts at 150)
        let (c, k) = frames(b(10., 100., 300., 200.), b(0., 150., 900., 550.), 700., false).unwrap();
        assert_eq!(c, [10., 400., 300., 150.]);
        assert_eq!(k, [0., 0., 300., 200.], "the view keeps its size; the container cuts its top");
        // flipped parent: from the top
        let (c, k) = frames(b(10., 100., 300., 200.), b(0., 150., 900., 550.), 700., true).unwrap();
        assert_eq!(c, [10., 150., 300., 150.]);
        assert_eq!(k, [0., -50., 300., 200.]);
        // scrolled out of sight
        assert!(frames(b(10., 100., 300., 200.), b(0., 400., 900., 300.), 700., false).is_none());
    }

    /// What a view's feed has now, without waiting.
    fn now(feed: &PinchFeed) -> Option<Vec<Pinch>> {
        let mut next = std::pin::pin!(feed.next());
        match next.as_mut().poll(&mut std::task::Context::from_waker(std::task::Waker::noop())) {
            std::task::Poll::Ready(pinches) => Some(pinches),
            std::task::Poll::Pending => None,
        }
    }

    /// VEL-165: every pinch goes to every Files view (the screen's and each file panel's), each once; a view gone takes
    /// its feed with it.
    #[test]
    fn every_view_gets_every_pinch() {
        let (screen, panel) = (PinchFeed::new(), PinchFeed::new());
        assert_eq!(now(&screen), None, "nothing yet");
        assert_eq!(now(&panel), None);
        let p = Pinch { by: 0.25, at: point(px(10.), px(20.)) };
        hand_on(p);
        assert_eq!(now(&panel), Some(vec![p]), "the panel, though the screen asked first");
        assert_eq!(now(&screen), Some(vec![p]), "and the screen");
        assert_eq!(now(&panel), None, "each once");
        drop(panel);
        hand_on(p);
        assert_eq!(FEEDS.with(|f| f.borrow().feeds.len()), 1, "the panel's feed went with it");
        assert_eq!(now(&screen), Some(vec![p]));
    }

    /// VEL-173: Show in Finder only queues Finder for the main queue, so a click handler (gpui's App borrowed) never
    /// runs AppKit's nested run loop; Finder is asked once that turn is over, for the file it was given.
    #[cfg(target_os = "macos")]
    #[test]
    fn finder_is_asked_after_the_callers_turn() {
        let dir = std::env::temp_dir().join(format!("next-files-vel173-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.png");
        std::fs::write(&file, b"x").unwrap();
        assert!(reveal(&file), "it's there");
        assert!(imp::shown_in_finder().is_empty(), "nothing in the caller's turn");
        imp::run_later();
        assert_eq!(imp::shown_in_finder(), vec![file.clone()], "then Finder, once");
        imp::run_later();
        assert_eq!(imp::shown_in_finder(), vec![file.clone()], "and only once");
        assert!(!reveal(&dir.join("gone.png")), "a file that isn't there");
        imp::run_later();
        assert_eq!(imp::shown_in_finder().len(), 1, "isn't queued");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
