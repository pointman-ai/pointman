//! Mac views inside the GPUI window: a video in AVKit's player, a PDF in PDFKit's view, anything else in Quick Look's.
//!
//! GPUI draws into one NSView; these are subviews of it, kept at a GPUI element's bounds (VEL-29's risk check 1,
//! spike/vel29-risks on branch vel29/risks). `slot(id, content)` is that element: a canvas that, as it paints, puts the
//! view at its bounds, clipped to what's visible of it (the content mask: a scrolled page cuts it). A screen puts
//! `frame_start()` before its slots and `frame_end()` after them: a slot not painted this frame is hidden, and its
//! player paused. A view is drawn over GPUI's, so nothing of GPUI's can sit on top of it.
//!
//! A PDF zooms as ZoomingPDFView does (MediaViews.swift): from fit to 12 times it, its pinch too; ⌘-scroll zooms it
//! at the pointer (a scroll still scrolls its pages), and `zoom_key` is View › Actual Size, Zoom In and Zoom Out. The
//! scrolls are read from the app's queue before the view has them (an AppKit monitor, as MediaEvents.swift's), each
//! gesture's use kept to its end (zoom::ScrollLatch). The same monitor reads the window's pinches, which GPUI has no
//! event for, and hands them on (`pinches`): over an image, the files screen zooms with them.
//!
//! One window: `attach(window)` once, when it opens. Elsewhere than a Mac, a slot draws nothing.

use std::path::{Path, PathBuf};

use gpui::{IntoElement, Window, canvas, prelude::*};

/// What a slot shows.
#[derive(Clone, Debug, PartialEq)]
pub enum Content {
    Video(PathBuf),
    Pdf(PathBuf),
    QuickLook(PathBuf),
}

impl Content {
    pub fn path(&self) -> &Path {
        match self {
            Content::Video(p) | Content::Pdf(p) | Content::QuickLook(p) => p,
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

/// The element that holds a Mac view: give it a size (it fills its parent).
pub fn slot(id: &str, content: Content) -> impl IntoElement + use<> {
    let id = id.to_string();
    canvas(
        |bounds, _, _| bounds,
        move |bounds, _, window, _| {
            let clip = window.content_mask().bounds;
            imp::place(&id, &content, bounds, clip);
        },
    )
    .absolute()
    .size_full()
}

/// Put before a screen's slots: starts a frame.
pub fn frame_start() -> impl IntoElement {
    canvas(|_, _, _| (), |_, _, _, _| imp::start()).absolute().size_full()
}

/// Put after a screen's slots: hides (and pauses) those this frame didn't paint.
pub fn frame_end() -> impl IntoElement {
    canvas(|_, _, _| (), |_, _, _, _| imp::end()).absolute().size_full()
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

/// A pinch in the window: how much bigger it makes things (0.1: a tenth), and where, in GPUI's window points (from
/// the top left).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pinch {
    pub by: f32,
    pub at: gpui::Point<gpui::Pixels>,
}

/// The window's pinches since last asked, once there are some (never, elsewhere than a Mac).
pub async fn pinches() -> Vec<Pinch> {
    imp::pinches().await
}

#[cfg(not(target_os = "macos"))]
mod imp {
    use super::*;
    pub fn place(_: &str, _: &Content, _: gpui::Bounds<gpui::Pixels>, _: gpui::Bounds<gpui::Pixels>) {}
    pub fn start() {}
    pub fn end() {}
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
    pub async fn pinches() -> Vec<Pinch> {
        std::future::pending().await
    }
}

#[cfg(target_os = "macos")]
mod imp {
    use super::*;
    use crate::zoom::{self, Phase, ScrollUse};
    use block2::RcBlock;
    use objc2::MainThreadMarker;
    use objc2::rc::Retained;
    use objc2::runtime::{AnyObject, ProtocolObject};
    use objc2_app_kit::{NSEvent, NSEventMask, NSEventModifierFlags, NSEventPhase, NSEventType, NSView, NSWorkspace};
    use objc2_av_foundation::AVPlayer;
    use objc2_av_kit::{AVPlayerView, AVPlayerViewControlsStyle};
    use objc2_core_media::CMTime;
    use objc2_foundation::{NSArray, NSPoint, NSRect, NSSize, NSString, NSURL};
    use objc2_pdf_kit::{PDFDocument, PDFView};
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
        stamp: u64,
        last: Option<([f32; 4], [f32; 4])>,
    }

    thread_local! {
        static PARENT: RefCell<Option<Retained<NSView>>> = const { RefCell::new(None) };
        static SLOTS: RefCell<HashMap<String, Slot>> = RefCell::new(HashMap::new());
        static FRAME: Cell<u64> = const { Cell::new(0) };
        static MUTED: Cell<bool> = Cell::new(std::env::var("POINTMAN_NEXT_MUTE").is_ok_and(|v| v == "1"));
        /// the scrolls over a PDF, from the app's queue, and the gesture's use so far
        static MONITOR: RefCell<Option<Retained<AnyObject>>> = const { RefCell::new(None) };
        static LATCH: RefCell<zoom::ScrollLatch> = RefCell::new(zoom::ScrollLatch::default());
        /// the pinches not yet handed on, and who's waiting for them
        static PINCHES: RefCell<(Vec<Pinch>, Option<std::task::Waker>)> = const { RefCell::new((Vec::new(), None)) };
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
            // nil: taken, the view doesn't scroll; a pinch goes on as well as being handed on
            let block = RcBlock::new(|e: NonNull<NSEvent>| -> *mut NSEvent {
                let ev = unsafe { e.as_ref() };
                if ev.r#type() == NSEventType::Magnify {
                    pinched(ev);
                    return e.as_ptr();
                }
                if scrolled(ev) { std::ptr::null_mut() } else { e.as_ptr() }
            });
            let mask = NSEventMask::ScrollWheel | NSEventMask::Magnify;
            *m.borrow_mut() = unsafe { NSEvent::addLocalMonitorForEventsMatchingMask_handler(mask, &block) };
        });
    }

    /// A pinch in the slots' window, kept for `pinches`, where GPUI reads a scroll (from the content's top left).
    fn pinched(e: &NSEvent) {
        let Some(m) = mtm() else { return };
        let at = PARENT.with(|p| {
            let p = p.try_borrow().ok()?;
            let parent = p.as_ref()?;
            let here = e.window(m).zip(parent.window()).is_some_and(|(a, b)| std::ptr::eq(&*a, &*b));
            let l = e.locationInWindow();
            let h = parent.bounds().size.height;
            here.then(|| gpui::point(gpui::px(l.x as f32), gpui::px((h - l.y) as f32)))
        });
        let Some(at) = at else { return };
        let waiting = PINCHES.with(|p| {
            let mut p = p.try_borrow_mut().ok()?;
            p.0.push(Pinch { by: e.magnification() as f32, at });
            p.1.take()
        });
        // woken once it's let go of
        if let Some(w) = waiting {
            w.wake();
        }
    }

    /// Ready with the pinches kept, once there are some.
    struct Pinches;

    impl std::future::Future for Pinches {
        type Output = Vec<Pinch>;

        fn poll(self: std::pin::Pin<&mut Self>, cx: &mut std::task::Context<'_>) -> std::task::Poll<Vec<Pinch>> {
            PINCHES.with(|p| {
                let mut p = p.borrow_mut();
                if p.0.is_empty() {
                    p.1 = Some(cx.waker().clone());
                    std::task::Poll::Pending
                } else {
                    std::task::Poll::Ready(std::mem::take(&mut p.0))
                }
            })
        }
    }

    pub async fn pinches() -> Vec<Pinch> {
        Pinches.await
    }

    /// A scroll in the app, before any view has it: over a PDF that shows, ⌘ at its gesture's first move zooms it at
    /// the pointer (not its momentum: a zoom doesn't coast); anything else goes on. True: taken.
    fn scrolled(e: &NSEvent) -> bool {
        let Some(m) = mtm() else { return false };
        // the PDF under the pointer, in the window the slots are in (None: the slots are busy being placed)
        let Some((in_window, pdf)) = PARENT.with(|p| {
            let p = p.try_borrow().ok()?;
            let parent = p.as_ref()?;
            let here = e.window(m).zip(parent.window()).is_some_and(|(a, b)| std::ptr::eq(&*a, &*b));
            let at = parent.convertPoint_fromView(e.locationInWindow(), None);
            SLOTS.with(|s| {
                let s = s.try_borrow().ok()?;
                let pdf = s.values().find_map(|sl| {
                    let shows = !sl.container.isHidden() && contains(sl.container.frame(), at);
                    sl.pdf.clone().filter(|_| shows && here)
                });
                Some((here, pdf))
            })
        }) else {
            return false;
        };
        if !in_window {
            return false;
        }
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
        let command = e.modifierFlags().contains(NSEventModifierFlags::Command);
        let Ok(taken) = LATCH.with(|l| {
            l.try_borrow_mut().map(|mut l| {
                l.take(phase, precise, dx != 0. || dy != 0., pdf.is_some(), e.timestamp(), || {
                    if command { ScrollUse::Zoom } else { ScrollUse::Pass }
                })
            })
        }) else {
            return false;
        };
        if taken.used != ScrollUse::Zoom {
            return false;
        }
        if let Some(pdf) = pdf.filter(|_| !taken.momentum) {
            unsafe {
                let at = pdf.convertPoint_fromView(e.locationInWindow(), None);
                zoom_pdf(&pdf, pdf.scaleFactor() * zoom::scrolled(dy as f32) as f64, Some(at));
            }
        }
        true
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
        let Some(pdf) = pdf else { return false };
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

    type Made = (Retained<NSView>, Option<Retained<AVPlayer>>, Option<Retained<PDFView>>);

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
                (Retained::into_super(v), Some(player), None)
            },
            Content::Pdf(p) => unsafe {
                let v = PDFView::initWithFrame(m.alloc(), f);
                if let Some(doc) = PDFDocument::initWithURL(m.alloc(), &url(p)) {
                    v.setDocument(Some(&doc));
                }
                v.setDisplayMode(objc2_pdf_kit::PDFDisplayMode::SinglePageContinuous);
                (Retained::into_super(v.clone()), None, Some(v))
            },
            Content::QuickLook(p) => unsafe {
                let v = QLPreviewView::initWithFrame_style(m.alloc(), f, QLPreviewViewStyle::Normal);
                match v {
                    Some(v) => {
                        let u = url(p);
                        v.setPreviewItem(Some(ProtocolObject::from_ref(&*u)));
                        (Retained::into_super(v), None, None)
                    }
                    None => (NSView::initWithFrame(m.alloc(), f), None, None),
                }
            },
        }
    }

    fn remove(slot: &Slot) {
        if let Some(p) = &slot.player {
            unsafe { p.pause() };
        }
        slot.container.removeFromSuperview();
    }

    pub fn place(id: &str, content: &Content, bounds: gpui::Bounds<gpui::Pixels>, clip: gpui::Bounds<gpui::Pixels>) {
        let Some(m) = mtm() else { return };
        let frame = FRAME.with(|f| f.get());
        PARENT.with(|p| {
            let p = p.borrow();
            let Some(parent) = p.as_ref() else { return };
            SLOTS.with(|s| {
                let mut s = s.borrow_mut();
                if s.get(id).is_some_and(|sl| sl.content != *content)
                    && let Some(old) = s.remove(id)
                {
                    remove(&old);
                }
                let slot = s.entry(id.to_string()).or_insert_with(|| {
                    let (child, player, pdf) = make(content, m);
                    let container = NSView::initWithFrame(m.alloc(), rect([0., 0., 1., 1.]));
                    container.setClipsToBounds(true);
                    container.addSubview(&child);
                    parent.addSubview(&container);
                    Slot { content: content.clone(), container, child, player, pdf, stamp: 0, last: None }
                });
                slot.stamp = frame;
                let ph = parent.bounds().size.height as f32;
                match frames(bounds, clip, ph, parent.isFlipped()) {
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
            });
        });
    }

    pub fn start() {
        FRAME.with(|f| f.set(f.get() + 1));
    }

    pub fn end() {
        let frame = FRAME.with(|f| f.get());
        SLOTS.with(|s| {
            // gone this frame: taken out of the window, its player stopped (a new file in the slot makes a new one)
            s.borrow_mut().retain(|_, slot| {
                let keep = slot.stamp == frame;
                if !keep {
                    remove(slot);
                }
                keep
            });
        });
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

    pub fn reveal(path: &Path) -> bool {
        if mtm().is_none() || !path.exists() {
            return false;
        }
        let u = url(path);
        let ws = NSWorkspace::sharedWorkspace();
        ws.activateFileViewerSelectingURLs(&NSArray::from_retained_slice(&[u]));
        true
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
}
