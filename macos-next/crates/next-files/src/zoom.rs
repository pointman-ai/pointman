//! Zooming into an image where it's shown (MediaZoom.swift): over the image a scroll zooms at the pointer and a drag
//! pans once zoomed in; View › Actual Size, Zoom In and Zoom Out (⌘0 ⌘+ ⌘−) are the zoom's while the file has the
//! keys. The arithmetic and the scroll's rules are here, plain; the screen draws with them (lib.rs).
//!
//! Sizes are (width, height) and points (x, y) in the viewer's points, y down, as SwiftUI's are in PinnedImage.

/// How far into an image you've looked: `scale` 1 fits it to its box; `offset` moves its centre from the box's centre,
/// in points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ImageZoom {
    pub scale: f32,
    pub offset: (f32, f32),
}

impl Default for ImageZoom {
    fn default() -> Self {
        ImageZoom { scale: 1., offset: (0., 0.) }
    }
}

/// As far in as it goes: 12 times fit.
pub const MOST: f32 = 12.;

/// How much a scroll of `dy` points zooms: in as the page would scroll up (fingers down the trackpad), out the other
/// way, a wheel's click (12 points) by an eighth.
pub fn scrolled(dy: f32) -> f32 {
    (dy * 0.01).exp()
}

impl ImageZoom {
    /// Zoomed past fit (a hair over, as Swift reads it).
    pub fn zoomed_in(&self) -> bool {
        self.scale > 1.001
    }

    /// Never smaller than the box, never so far over that the image leaves it.
    pub fn clamped(self, fit: (f32, f32), bx: (f32, f32)) -> ImageZoom {
        let s = self.scale.clamp(1., MOST);
        let room = (((fit.0 * s - bx.0) / 2.).max(0.), ((fit.1 * s - bx.1) / 2.).max(0.));
        ImageZoom { scale: s, offset: (self.offset.0.clamp(-room.0, room.0), self.offset.1.clamp(-room.1, room.1)) }
    }

    /// Zoomed to `to`, keeping what's under `at` (from the box's centre) where it is.
    pub fn zoomed(self, to: f32, at: (f32, f32), fit: (f32, f32), bx: (f32, f32)) -> ImageZoom {
        let s = to.clamp(1., MOST);
        let k = s / self.scale;
        ImageZoom { scale: s, offset: (at.0 - (at.0 - self.offset.0) * k, at.1 - (at.1 - self.offset.1) * k) }
            .clamped(fit, bx)
    }

    /// Moved `by` points, as a drag moves it.
    pub fn panned(self, by: (f32, f32), fit: (f32, f32), bx: (f32, f32)) -> ImageZoom {
        ImageZoom { scale: self.scale, offset: (self.offset.0 + by.0, self.offset.1 + by.1) }.clamped(fit, bx)
    }

    /// A zoom key's step, about the box's centre: in (1) or out (-1) by half again, or back to fit (0).
    pub fn stepped(self, by: i32, fit: (f32, f32), bx: (f32, f32)) -> ImageZoom {
        match by {
            0 => ImageZoom::default(),
            _ => self.zoomed(self.scale * if by > 0 { 1.5 } else { 1. / 1.5 }, (0., 0.), fit, bx),
        }
    }

    /// Where a spot on the image (0…1 across and down) is in the box, from its top left.
    pub fn place(&self, spot: (f32, f32), fit: (f32, f32), bx: (f32, f32)) -> (f32, f32) {
        (
            bx.0 / 2. + self.offset.0 + (spot.0 - 0.5) * fit.0 * self.scale,
            bx.1 / 2. + self.offset.1 + (spot.1 - 0.5) * fit.1 * self.scale,
        )
    }

    /// The spot on the image (0…1) at a point in the box, or None off the image.
    pub fn spot(&self, p: (f32, f32), fit: (f32, f32), bx: (f32, f32)) -> Option<(f32, f32)> {
        if fit.0 <= 0. || fit.1 <= 0. {
            return None;
        }
        let x = (p.0 - bx.0 / 2. - self.offset.0) / (fit.0 * self.scale) + 0.5;
        let y = (p.1 - bx.1 / 2. - self.offset.1) / (fit.1 * self.scale) + 0.5;
        ((0. ..=1.).contains(&x) && (0. ..=1.).contains(&y)).then_some((x, y))
    }

    /// The zoom as a transform of a layer whose own drawing fits the media to `bounds` (x, y, width, height: a
    /// video's, from AVKit), about the layer's `anchor` (0…1, as CALayer's): its y goes up unless `flipped`, where the
    /// offset's goes down. The scale, and the move after it (an affine transform's a and d, tx and ty).
    pub fn transform(&self, bounds: (f64, f64, f64, f64), anchor: (f64, f64), flipped: bool) -> (f64, f64, f64) {
        let (bx, by, bw, bh) = bounds;
        let a = (bx + anchor.0 * bw, by + anchor.1 * bh);
        let c = (bx + bw / 2., by + bh / 2.);
        let (s, ox, oy) = (self.scale as f64, self.offset.0 as f64, self.offset.1 as f64);
        (s, (1. - s) * (c.0 - a.0) + ox, (1. - s) * (c.1 - a.1) + if flipped { oy } else { -oy })
    }

    /// Where the zoomed image is drawn in the box: its (x, y, width, height) from the box's top left.
    pub fn rect(&self, fit: (f32, f32), bx: (f32, f32)) -> (f32, f32, f32, f32) {
        let (w, h) = (fit.0 * self.scale, fit.1 * self.scale);
        (bx.0 / 2. + self.offset.0 - w / 2., bx.1 / 2. + self.offset.1 - h / 2., w, h)
    }
}

/// What a scroll over a file's media does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ScrollUse {
    Zoom,
    Pan,
    Pass,
}

impl ScrollUse {
    /// Over an image: ⌥ pans it (once zoomed in), ⌘ always zooms, and else a scroll zooms, unless the page it's on has
    /// scrolled it part-way away (the page scrolls on) or it's at fit and the scroll would zoom out, which it can't:
    /// then it scrolls the page down to what's under the image (its notes). Sideways pans once zoomed in.
    pub fn over_media(
        dx: f32,
        dy: f32,
        option: bool,
        command: bool,
        zoomed_in: bool,
        page_scrolled: bool,
    ) -> ScrollUse {
        if option {
            return if zoomed_in { ScrollUse::Pan } else { ScrollUse::Pass };
        }
        if command {
            return ScrollUse::Zoom;
        }
        if page_scrolled {
            return ScrollUse::Pass;
        }
        if dx.abs() > dy.abs() {
            return if zoomed_in { ScrollUse::Pan } else { ScrollUse::Pass };
        }
        if zoomed_in || dy > 0. { ScrollUse::Zoom } else { ScrollUse::Pass }
    }

    /// Over an image in its own panel, where there's no page to scroll (VEL-165): a trackpad's two fingers pan it once
    /// zoomed in, as Preview's do, and do nothing at fit; ⌘ zooms, a wheel's clicks zoom as on the page (in at fit,
    /// sideways they pan), and ⌥ pans as there.
    pub fn in_panel(dx: f32, dy: f32, option: bool, command: bool, precise: bool, zoomed_in: bool) -> ScrollUse {
        if command {
            return ScrollUse::Zoom;
        }
        if option || precise {
            return if zoomed_in { ScrollUse::Pan } else { ScrollUse::Pass };
        }
        ScrollUse::over_media(dx, dy, false, false, zoomed_in, false)
    }
}

/// An arrow key's pan of a zoomed-in image (VEL-165, the keyboard's drag): → looks further right, so the image moves
/// left, and so on; a tenth of the box a press, ⌥ half of it. None: not an arrow.
pub fn arrow_pan(key: &str, option: bool, bx: (f32, f32)) -> Option<(f32, f32)> {
    let k = if option { 0.5 } else { 0.1 };
    let (x, y) = (bx.0 * k, bx.1 * k);
    Some(match key {
        "left" => (x, 0.),
        "right" => (-x, 0.),
        "up" => (0., y),
        "down" => (0., -y),
        _ => return None,
    })
}

/// Where a scroll event is in its gesture, as GPUI says it (its `TouchPhase`): a trackpad's gesture starts and ends;
/// a wheel's clicks, and a trackpad's momentum after the fingers lift, only move.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Phase {
    Started,
    Moved,
    Ended,
}

/// One scroll gesture's use, decided at its first move and kept to its end, momentum and all, so a page's scroll never
/// runs on into a zoom, nor a zoom into the page: one that starts away from the image (the page sliding the image under
/// a still pointer as it scrolls) is the page's throughout. A wheel's clicks have no phases: one after a pause starts
/// afresh. GPUI has no momentum phase: a trackpad's precise move after its gesture ended is its momentum.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ScrollLatch {
    used: Option<ScrollUse>,
    last: Option<f64>,
    ended: bool,
}

/// A wheel's clicks this far apart (seconds) are two gestures.
pub const PAUSE: f64 = 0.3;

/// What a scroll event does: its use, and whether it's momentum (a zoom doesn't coast).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Taken {
    pub used: ScrollUse,
    pub momentum: bool,
}

impl ScrollLatch {
    /// The gesture's use so far (None: not decided yet).
    pub fn used(&self) -> Option<ScrollUse> {
        self.used
    }

    /// What this event does, with the pointer `over` the image or not, at `at` seconds; `decide` is asked at the first
    /// move of a gesture that started over it. An event that doesn't move (a gesture's start or end) goes on, so what
    /// scrolls around the image sees its gestures begin and end.
    pub fn take(
        &mut self,
        phase: Phase,
        precise: bool,
        moved: bool,
        over: bool,
        at: f64,
        decide: impl FnOnce() -> ScrollUse,
    ) -> Taken {
        let paused = self.last.is_none_or(|t| at - t > PAUSE);
        let momentum = phase == Phase::Moved && precise && self.ended && !paused;
        if phase == Phase::Started || (phase == Phase::Moved && paused) {
            self.used = if over { None } else { Some(ScrollUse::Pass) };
            self.ended = false;
        }
        self.last = Some(at);
        if phase == Phase::Ended {
            self.ended = true;
        }
        if !moved {
            return Taken { used: ScrollUse::Pass, momentum };
        }
        let used = *self.used.get_or_insert_with(|| if momentum { ScrollUse::Pass } else { decide() });
        Taken { used, momentum }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIT: (f32, f32) = (800., 450.);
    const BOX: (f32, f32) = (800., 600.);

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-3
    }

    fn near(a: (f32, f32), b: (f32, f32)) -> bool {
        close(a.0, b.0) && close(a.1, b.1)
    }

    #[test]
    fn a_scroll_zooms_by_swifts_curve() {
        assert_eq!(scrolled(0.), 1.);
        assert!(close(scrolled(12.), 1.127_497), "a wheel's click: about an eighth in");
        assert!(close(scrolled(-12.), 1. / 1.127_497), "and as much out");
        assert!(close(scrolled(100.), std::f32::consts::E));
    }

    #[test]
    fn the_spot_under_the_pointer_stays_put() {
        let z = ImageZoom::default();
        // the pointer 100 right of and 50 above the centre: (500, 250) in the box
        let at = (100., -50.);
        let p = (BOX.0 / 2. + at.0, BOX.1 / 2. + at.1);
        let spot = z.spot(p, FIT, BOX).unwrap();
        let z2 = z.zoomed(2., at, FIT, BOX);
        assert_eq!(z2.scale, 2.);
        assert!(near(z2.offset, (-100., 50.)), "{:?}", z2.offset);
        assert!(near(z2.place(spot, FIT, BOX), p), "the same spot, the same place");
        // and again, from there
        let z3 = z2.zoomed(z2.scale * scrolled(40.), at, FIT, BOX);
        assert!(near(z3.place(spot, FIT, BOX), p));
        assert!(near(z3.spot(p, FIT, BOX).unwrap(), spot));
    }

    #[test]
    fn it_clamps_to_fit_and_twelve_times_and_never_leaves_the_box() {
        let z = ImageZoom::default();
        assert_eq!(z.zoomed(0.5, (0., 0.), FIT, BOX), ImageZoom::default(), "never under fit");
        assert_eq!(z.zoomed(40., (0., 0.), FIT, BOX).scale, MOST, "never over 12 times");
        // at 2x the picture is 1600×900 in 800×600: 400 of room each side across, 150 up and down
        let z2 = z.zoomed(2., (0., 0.), FIT, BOX);
        assert_eq!(z2.panned((1000., -1000.), FIT, BOX).offset, (400., -150.));
        // at fit there's no room: a drag doesn't move it
        assert_eq!(z.panned((30., 30.), FIT, BOX), z);
        // zooming out keeps it over the box
        let far = ImageZoom { scale: 3., offset: (800., 450.) }.clamped(FIT, BOX);
        assert_eq!(far.offset, (800., 375.));
        let back = far.zoomed(1.5, (0., 0.), FIT, BOX);
        assert_eq!(back.offset, (200., 37.5), "half as far, then clamped to 1.5x's room");
    }

    #[test]
    fn the_keys_step_by_half_again_about_the_centre() {
        let z = ImageZoom::default().stepped(1, FIT, BOX);
        assert_eq!(z.scale, 1.5);
        assert_eq!(z.offset, (0., 0.));
        let z = z.stepped(1, FIT, BOX);
        assert_eq!(z.scale, 2.25);
        assert!(close(z.stepped(-1, FIT, BOX).scale, 1.5));
        assert_eq!(z.stepped(0, FIT, BOX), ImageZoom::default(), "⌘0: back to fit");
        assert_eq!(ImageZoom::default().stepped(-1, FIT, BOX), ImageZoom::default(), "out at fit stays at fit");
        let mut top = ImageZoom::default();
        for _ in 0..10 {
            top = top.stepped(1, FIT, BOX);
        }
        assert_eq!(top.scale, MOST);
        // a step keeps the centre's spot at the centre
        let off = ImageZoom { scale: 2., offset: (100., 40.) };
        let mid = (BOX.0 / 2., BOX.1 / 2.);
        let spot = off.spot(mid, FIT, BOX).unwrap();
        assert!(near(off.stepped(1, FIT, BOX).place(spot, FIT, BOX), mid));
    }

    #[test]
    fn a_spot_and_its_place_and_the_rect() {
        let z = ImageZoom::default();
        assert_eq!(z.place((0.5, 0.5), FIT, BOX), (400., 300.));
        assert_eq!(z.place((0., 0.), FIT, BOX), (0., 75.));
        assert_eq!(z.spot((400., 50.), FIT, BOX), None, "on the bar above");
        assert_eq!(z.rect(FIT, BOX), (0., 75., 800., 450.), "at fit: where fmt::fit puts it");
        let z2 = ImageZoom { scale: 2., offset: (100., 0.) };
        assert_eq!(z2.rect(FIT, BOX), (-300., -150., 1600., 900.));
        assert_eq!(z2.spot((400., 300.), FIT, BOX), Some((0.4375, 0.5)));
        assert_eq!(z.spot((1., 1.), (0., 0.), BOX), None);
    }

    #[test]
    fn a_video_layers_transform() {
        // about its middle (AVKit's anchor): only the offset moves it, y up unless flipped
        let z = ImageZoom { scale: 2., offset: (30., 20.) };
        assert_eq!(z.transform((0., 0., 640., 360.), (0.5, 0.5), false), (2., 30., -20.));
        assert_eq!(z.transform((0., 0., 640., 360.), (0.5, 0.5), true), (2., 30., 20.));
        // about its corner: moved back so its middle stays put
        let z = ImageZoom { scale: 2., offset: (0., 0.) };
        let (s, tx, ty) = z.transform((0., 0., 100., 50.), (0., 0.), false);
        assert_eq!((s, tx, ty), (2., -50., -25.));
        assert_eq!((50. * s + tx, 25. * s + ty), (50., 25.), "the middle where it was");
        assert_eq!(ImageZoom::default().transform((10., 10., 100., 50.), (0.3, 0.7), false), (1., 0., 0.));
    }

    #[test]
    fn what_a_scroll_over_the_image_does() {
        use ScrollUse::*;
        let over = |dx, dy, opt, cmd, zoomed, scrolled| ScrollUse::over_media(dx, dy, opt, cmd, zoomed, scrolled);
        assert_eq!(over(0., 10., false, false, false, false), Zoom, "in, at fit");
        assert_eq!(over(0., -10., false, false, false, false), Pass, "out at fit: the page scrolls");
        assert_eq!(over(0., -10., false, false, true, false), Zoom, "out once zoomed in");
        assert_eq!(over(0., 10., false, false, false, true), Pass, "the page scrolled: it goes on");
        assert_eq!(over(0., -10., false, true, false, true), Zoom, "⌘ always zooms");
        assert_eq!(over(0., 10., true, false, false, false), Pass, "⌥ at fit");
        assert_eq!(over(0., 10., true, false, true, false), Pan, "⌥ zoomed in");
        assert_eq!(over(10., 2., false, false, true, false), Pan, "sideways zoomed in");
        assert_eq!(over(10., 2., false, false, false, false), Pass, "sideways at fit");
    }

    #[test]
    fn in_a_panel_two_fingers_pan_and_a_wheel_or_command_zooms() {
        use ScrollUse::*;
        let panel = |dx, dy, opt, cmd, precise, zoomed| ScrollUse::in_panel(dx, dy, opt, cmd, precise, zoomed);
        assert_eq!(panel(0., 10., false, false, true, true), Pan, "two fingers, zoomed in: pan");
        assert_eq!(panel(0., -10., false, false, true, true), Pan, "either way");
        assert_eq!(panel(10., 0., false, false, true, true), Pan, "and sideways");
        assert_eq!(panel(0., 10., false, false, true, false), Pass, "two fingers at fit: nothing to pan");
        assert_eq!(panel(0., 10., false, true, true, false), Zoom, "⌘: zoom");
        assert_eq!(panel(0., -10., false, true, true, true), Zoom, "⌘ out");
        assert_eq!(panel(0., 12., false, false, false, false), Zoom, "a wheel's click in, at fit");
        assert_eq!(panel(0., -12., false, false, false, false), Pass, "out at fit: nowhere to go");
        assert_eq!(panel(0., -12., false, false, false, true), Zoom, "out once zoomed in");
        assert_eq!(panel(12., 0., false, false, false, true), Pan, "a wheel sideways, zoomed in");
        assert_eq!(panel(0., 12., true, false, false, true), Pan, "⌥ pans");
        assert_eq!(panel(0., 12., true, false, false, false), Pass, "⌥ at fit");
    }

    #[test]
    fn an_arrow_pans_a_tenth_of_the_box_and_option_half() {
        assert_eq!(arrow_pan("right", false, BOX), Some((-80., 0.)), "→ looks right: the image goes left");
        assert_eq!(arrow_pan("left", false, BOX), Some((80., 0.)));
        assert_eq!(arrow_pan("down", false, BOX), Some((0., -60.)));
        assert_eq!(arrow_pan("up", false, BOX), Some((0., 60.)));
        assert_eq!(arrow_pan("right", true, BOX), Some((-400., 0.)), "⌥: half the box");
        assert_eq!(arrow_pan("l", false, BOX), None, "h and l stay the files'");
        // panned as a drag is: never off the box
        let z = ImageZoom { scale: 2., offset: (0., 0.) };
        let mut at = z;
        for _ in 0..20 {
            at = at.panned(arrow_pan("right", false, BOX).unwrap(), FIT, BOX);
        }
        assert_eq!(at.offset, (-400., 0.), "as far right as it goes");
    }

    #[test]
    fn a_gesture_keeps_its_use_to_the_end() {
        use Phase::*;
        let mut l = ScrollLatch::default();
        let zoom = || ScrollUse::Zoom;
        let pass = || ScrollUse::Pass;
        // a trackpad's gesture over the image: decided at its first move
        assert_eq!(l.take(Started, true, false, true, 0., pass).used, ScrollUse::Pass, "a start goes on");
        assert_eq!(l.take(Moved, true, true, true, 0.01, zoom).used, ScrollUse::Zoom);
        assert_eq!(l.take(Moved, true, true, false, 0.02, pass).used, ScrollUse::Zoom, "off the image: still a zoom");
        assert_eq!(l.take(Ended, true, false, true, 0.03, pass).used, ScrollUse::Pass);
        // its momentum: kept, and said to be momentum (a zoom doesn't coast)
        let t = l.take(Moved, true, true, true, 0.04, pass);
        assert_eq!(t, Taken { used: ScrollUse::Zoom, momentum: true });
        // a gesture that starts away from the image is the page's throughout
        l.take(Started, true, false, false, 1., zoom);
        assert_eq!(l.take(Moved, true, true, true, 1.01, zoom).used, ScrollUse::Pass);
        assert_eq!(l.take(Moved, true, true, true, 1.02, zoom).used, ScrollUse::Pass);
        // a wheel's clicks: one after a pause starts afresh
        let mut w = ScrollLatch::default();
        assert_eq!(w.take(Moved, false, true, true, 5., zoom).used, ScrollUse::Zoom);
        assert_eq!(w.take(Moved, false, true, true, 5.1, pass).used, ScrollUse::Zoom, "the same turn");
        assert_eq!(w.take(Moved, false, true, true, 5.5, pass).used, ScrollUse::Pass, "after a pause: asked again");
        assert!(!w.take(Moved, false, true, true, 5.6, pass).momentum, "a wheel has no momentum");
        // a gesture's momentum after the pointer reached the image, its gesture having started off it, stays the page's
        let mut m = ScrollLatch::default();
        m.take(Started, true, false, false, 0., zoom);
        m.take(Moved, true, true, false, 0.01, zoom);
        m.take(Ended, true, false, false, 0.02, zoom);
        assert_eq!(m.take(Moved, true, true, true, 0.03, zoom).used, ScrollUse::Pass);
    }
}
