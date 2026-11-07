//! Mac views inside the GPUI window: a video in AVKit's player, a PDF in PDFKit's view, anything else in Quick Look's.
//!
//! GPUI draws into one NSView; these are subviews of it, kept at a GPUI element's bounds (VEL-29's risk check 1,
//! spike/vel29-risks on branch vel29/risks). `slot(id, content)` is that element: a canvas that, as it paints, puts the
//! view at its bounds, clipped to what's visible of it (the content mask: a scrolled page cuts it). A screen puts
//! `frame_start()` before its slots and `frame_end()` after them: a slot not painted this frame is hidden, and its
//! player paused. A view is drawn over GPUI's, so nothing of GPUI's can sit on top of it.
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
}

#[cfg(target_os = "macos")]
mod imp {
    use super::*;
    use objc2::MainThreadMarker;
    use objc2::rc::Retained;
    use objc2::runtime::ProtocolObject;
    use objc2_app_kit::{NSView, NSWorkspace};
    use objc2_av_foundation::AVPlayer;
    use objc2_av_kit::{AVPlayerView, AVPlayerViewControlsStyle};
    use objc2_core_media::CMTime;
    use objc2_foundation::{NSArray, NSPoint, NSRect, NSSize, NSString, NSURL};
    use objc2_pdf_kit::{PDFDocument, PDFView};
    use objc2_quick_look_ui::{QLPreviewView, QLPreviewViewStyle};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use std::cell::{Cell, RefCell};
    use std::collections::HashMap;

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
        if let Ok(h) = HasWindowHandle::window_handle(window) {
            if let RawWindowHandle::AppKit(a) = h.as_raw() {
                // SAFETY: GPUI's window handle is its content NSView, alive as long as the window
                let v: Option<Retained<NSView>> = unsafe { Retained::retain(a.ns_view.as_ptr() as *mut NSView) };
                PARENT.with(|p| *p.borrow_mut() = v);
            }
        }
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
                if s.get(id).is_some_and(|sl| sl.content != *content) {
                    if let Some(old) = s.remove(id) {
                        remove(&old);
                    }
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
        SLOTS.with(|s| s.borrow().get(id)?.player.as_ref().map(|p| unsafe { p.currentTime().seconds() }))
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
