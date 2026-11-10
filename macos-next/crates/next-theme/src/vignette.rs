//! The vignette (`app.vignette`; Backdrops.swift's Vignette, James, thread 649 [6942]): for the app through VR or AR
//! glasses, the window's background fades to black toward its edges, so the window has no edges, just panels and cards
//! floating. Only backgrounds wear it: the sky behind every column, and the bars painted in the sky's own colour over it
//! (SkyEdge: a thread's title bar, the reply box). Each of those puts a `shade()` over its background, under what's on
//! it, and each draws the window's one fade cut to where it sits, so together they read as one. Panels with several on
//! screen float on it as it is: a piece inside one draws none (`Vignette::off`).
//!
//! The fade is the same band along all four edges, a fifth of the window's shorter side (not a circle: James, 649
//! [6991]), easing from `strength` of black at the edge to nothing; the sides' fade over the top and bottom's, so the
//! corners round off softly and are darkest. Drawn as Swift's two gradients are, in 12 steps each.

use gpui::{App, Background, Bounds, ContentMask, Global, IntoElement, Pixels, Rgba, Styled, canvas, linear_color_stop, linear_gradient, point, px, size};

/// How far in from each edge the fade reaches, as a share of the window's shorter side (Vignette.band)
pub const BAND: f32 = 0.2;
/// the steps each edge's fade is drawn in (Vignette.gradient's `steps`)
pub const STEPS: usize = 12;

/// The window's vignette as its pieces draw it: how strong (0: none), and where it's off (the panels' rects, in the
/// window, with several panels). The window sets it as it draws (`set`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Vignette {
    pub strength: f32,
    pub off: Vec<Bounds<Pixels>>,
}

impl Global for Vignette {}

/// The window's vignette from now on: set only when it changes, so nothing else is told twice.
pub fn set(v: Vignette, cx: &mut App) {
    if cx.try_global::<Vignette>() != Some(&v) {
        cx.set_global(v);
    }
}

/// How dark one edge's fade is `d` in from it (Vignette.edge): `strength` at the edge, easing out to nothing at
/// `depth`.
pub fn edge(d: f32, depth: f32, strength: f32) -> f32 {
    let x = (1. - d / depth).clamp(0., 1.);
    strength * x * x * (3. - 2. * x)
}

/// How dark it is at (`x`, `y`) of a window `w` by `h` (Vignette.darkness): the sides' fade over the top and bottom's.
pub fn darkness(x: f32, y: f32, w: f32, h: f32, strength: f32) -> f32 {
    if strength <= 0. || w <= 0. || h <= 0. {
        return 0.;
    }
    let depth = w.min(h) * BAND;
    let across = edge(x.min(w - x), depth, strength);
    let down = edge(y.min(h - y), depth, strength);
    1. - (1. - across) * (1. - down)
}

/// One step of an edge's fade: where it is in the window, the way its fade runs (a gradient's angle: 90 rightward, 270
/// leftward, 180 downward, 0 upward) and how dark it is at its start and its end.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Step {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub angle: f32,
    pub from: f32,
    pub to: f32,
}

/// Every step of a window `w` by `h`'s fade, each edge's from the edge in, the sides first (`darkness` is what they
/// make together). Each step's ends fall on the screen's pixels (`scale` of them a point), so no seam shows between
/// two.
pub fn steps(w: f32, h: f32, strength: f32, scale: f32) -> Vec<Step> {
    if strength <= 0. || w <= 0. || h <= 0. || scale <= 0. {
        return vec![];
    }
    let depth = w.min(h) * BAND;
    let snap = |d: f32| (d * scale).round() / scale;
    let mut out = vec![];
    for i in 0..STEPS {
        let (d0, d1) = (snap(depth * i as f32 / STEPS as f32), snap(depth * (i + 1) as f32 / STEPS as f32));
        if d1 <= d0 {
            continue;
        }
        let (from, to, t) = (edge(d0, depth, strength), edge(d1, depth, strength), d1 - d0);
        out.push(Step { x: d0, y: 0., w: t, h, angle: 90., from, to });
        out.push(Step { x: w - d1, y: 0., w: t, h, angle: 270., from, to });
        out.push(Step { x: 0., y: d0, w, h: t, angle: 180., from, to });
        out.push(Step { x: 0., y: h - d1, w, h: t, angle: 0., from, to });
    }
    out
}

fn black(a: f32) -> Rgba {
    Rgba { r: 0., g: 0., b: 0., a }
}

fn inside(piece: &Bounds<Pixels>, of: &Bounds<Pixels>) -> bool {
    let slack = px(1.);
    piece.origin.x >= of.origin.x - slack
        && piece.origin.y >= of.origin.y - slack
        && piece.origin.x + piece.size.width <= of.origin.x + of.size.width + slack
        && piece.origin.y + piece.size.height <= of.origin.y + of.size.height + slack
}

/// The vignette over one piece of the window's background, cut to the piece: put it in the piece, filling it
/// (`.child(shade())` on a `.relative()` piece, before what's on it). Draws nothing at 0, or inside a panel that
/// floats on it. Takes no clicks.
pub fn shade() -> impl IntoElement {
    canvas(
        |_, _, _| {},
        |bounds, _, window, cx| {
            let Some(v) = cx.try_global::<Vignette>().filter(|v| v.strength > 0.) else { return };
            if v.off.iter().any(|o| inside(&bounds, o)) {
                return;
            }
            let room = window.viewport_size();
            let (w, h) = (f32::from(room.width), f32::from(room.height));
            let all = steps(w, h, v.strength, window.scale_factor());
            window.with_content_mask(Some(ContentMask { bounds }), |window| {
                for s in all {
                    let rect = Bounds { origin: point(px(s.x), px(s.y)), size: size(px(s.w), px(s.h)) };
                    if rect.intersects(&bounds) {
                        let fade: Background = linear_gradient(s.angle, linear_color_stop(black(s.from), 0.), linear_color_stop(black(s.to), 1.));
                        window.paint_quad(gpui::fill(rect, fade));
                    }
                }
            });
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fade_is_strength_at_the_edge_and_nothing_a_fifth_of_the_shorter_side_in() {
        // a 1000 × 600 window: the band is 120 in from every edge
        assert_eq!(darkness(0., 300., 1000., 600., 0.6), 0.6, "the left edge");
        assert_eq!(darkness(500., 0., 1000., 600., 0.6), 0.6, "the top edge, the same");
        assert_eq!(darkness(500., 300., 1000., 600., 0.6), 0., "the middle");
        assert_eq!(darkness(120., 300., 1000., 600., 1.), 0., "a band's width in");
        assert!((darkness(60., 300., 1000., 600., 1.) - 0.5).abs() < 1e-6, "half way in: half, as smoothstep");
        assert!(darkness(30., 300., 1000., 600., 1.) > darkness(90., 300., 1000., 600., 1.), "darker toward the edge");
        // the corner: both fades, so darker than either
        let corner = darkness(30., 30., 1000., 600., 0.5);
        assert!(corner > darkness(30., 300., 1000., 600., 0.5) && corner < 1.);
        assert_eq!(darkness(0., 0., 1000., 600., 1.), 1., "black at the corner at full strength");
        assert_eq!(darkness(0., 0., 1000., 600., 0.), 0., "0: off, as it's always been");
    }

    #[test]
    fn each_edge_is_twelve_steps_meeting_on_whole_pixels() {
        assert!(steps(1000., 600., 0., 2.).is_empty(), "nothing drawn at 0");
        let all = steps(1000., 600., 0.8, 2.);
        assert_eq!(all.len(), 4 * STEPS);
        let left: Vec<&Step> = all.iter().filter(|s| s.angle == 90.).collect();
        assert_eq!((left[0].x, left[0].from), (0., 0.8), "from the edge, at its strength");
        let last = left.last().unwrap();
        assert!((last.x + last.w - 120.).abs() < 0.5 && last.to == 0., "to nothing at the band's end");
        for pair in left.windows(2) {
            assert_eq!(pair[0].x + pair[0].w, pair[1].x, "no gap and no overlap");
            assert_eq!(pair[0].to, pair[1].from, "no step in the fade");
            assert_eq!((pair[1].x * 2.).fract(), 0., "on the screen's pixels");
        }
        let right: Vec<&Step> = all.iter().filter(|s| s.angle == 270.).collect();
        assert_eq!(right[0].x + right[0].w, 1000., "the right side's from its edge");
        let bottom: Vec<&Step> = all.iter().filter(|s| s.angle == 0.).collect();
        assert_eq!((bottom[0].y + bottom[0].h, bottom[0].w), (600., 1000.), "the bottom's, the whole width");
    }

    #[test]
    fn a_piece_inside_a_panel_draws_none_and_the_window_does() {
        let b = |x: f32, y: f32, w: f32, h: f32| Bounds { origin: point(px(x), px(y)), size: size(px(w), px(h)) };
        let panel = b(300., 40., 400., 500.);
        assert!(inside(&b(300., 40., 400., 60.), &panel), "its title bar");
        assert!(!inside(&b(0., 0., 1000., 600.), &panel), "the window's sky");
        assert!(!inside(&b(0., 40., 290., 60.), &panel), "the list's, beside it");
    }
}
