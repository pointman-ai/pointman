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
    canvas(|_, _, _| {}, |bounds, _, window, cx| paint(bounds, None, 1., window, cx)).absolute().top_0().left_0().size_full()
}

/// How much of the sky's fade Swift's glass sidebar lets through to its card: Swift draws the vignette on the sky only
/// (`SkyBackground`, `skyEdgeBackground`), and its sidebar's material over the sky passes about 0.22 of the darkening
/// in light and none in dark. Measured on Swift's 60% stills, Day and Night, at six spots on the card, each 0.21 to
/// 0.24 of the full fade.
pub fn glass_share(dark: bool) -> f32 {
    if dark { 0. } else { GLASS_LIGHT }
}

/// `glass_share` in light
pub const GLASS_LIGHT: f32 = 0.22;

/// The vignette over the sidebar's card, as Swift's glass over the sky shows it (`glass_share`), cut to its corners of
/// `radius` points too, so none of it darkens what's outside them.
pub fn shade_glass(radius: f32, dark: bool) -> impl IntoElement {
    shade_corners([radius; 4], glass_share(dark))
}

/// The vignette over a piece of the sky rounded at its foot only (the sidebar's foot, square under the card's rows),
/// in full.
pub fn shade_rounded_bottom(radius: f32) -> impl IntoElement {
    shade_corners([0., radius, radius, 0.], 1.)
}

/// The vignette over a piece of the sky rounded at its top only, at the corners asked (a lone panel's header, VEL-202:
/// both, or only its outer one beside a side thread), in full.
pub fn shade_rounded_top(radius: f32, left: bool, right: bool) -> impl IntoElement {
    shade_corners([if right { radius } else { 0. }, 0., 0., if left { radius } else { 0. }], 1.)
}

/// `radii`: top right, bottom right, bottom left, top left, in points; `share`: how much of the fade shows (0 to 1)
fn shade_corners(radii: [f32; 4], share: f32) -> impl IntoElement {
    canvas(|_, _, _| {}, move |bounds, _, window, cx| paint(bounds, Some(radii), share, window, cx)).absolute().top_0().left_0().size_full()
}

fn paint(bounds: Bounds<Pixels>, radii: Option<[f32; 4]>, share: f32, window: &mut gpui::Window, cx: &mut App) {
    let Some(v) = cx.try_global::<Vignette>().filter(|v| v.strength > 0. && share > 0.) else { return };
    if v.off.iter().any(|o| inside(&bounds, o)) {
        return;
    }
    let room = window.viewport_size();
    let (w, h) = (f32::from(room.width), f32::from(room.height));
    let all = steps(w, h, v.strength, window.scale_factor());
    let rem = f32::from(window.rem_size()) / 16.;
    let r = radii.map(|r| r.map(|pt| pt * rem));
    let piece = [f32::from(bounds.origin.x), f32::from(bounds.origin.y), f32::from(bounds.size.width), f32::from(bounds.size.height)];
    window.with_content_mask(Some(ContentMask { bounds }), |window| {
        for s in all {
            let rect = Bounds { origin: point(px(s.x), px(s.y)), size: size(px(s.w), px(s.h)) };
            if !rect.intersects(&bounds) {
                continue;
            }
            let Some(r) = r else {
                let fade: Background = linear_gradient(s.angle, linear_color_stop(black(s.from * share), 0.), linear_color_stop(black(s.to * share), 1.));
                window.paint_quad(gpui::fill(rect, fade));
                continue;
            };
            // the step cut to the piece's rounded shape: a path, its fade across what's left of the step
            let Some((cut, from, to)) = cut_step(&s, piece) else { continue };
            let shape = rounded_clip(cut, piece, r);
            if shape.len() < 3 {
                continue;
            }
            let mut b = gpui::PathBuilder::fill();
            b.move_to(point(px(shape[0].0), px(shape[0].1)));
            for (x, y) in &shape[1..] {
                b.line_to(point(px(*x), px(*y)));
            }
            b.close();
            if let Ok(path) = b.build() {
                window.paint_path(path, linear_gradient(s.angle, linear_color_stop(black(from * share), 0.), linear_color_stop(black(to * share), 1.)));
            }
        }
    });
}

/// A step cut to a piece (`[x, y, w, h]`): what's left of it, and how dark it is at that part's two ends, along the
/// way its fade runs. None: none of it is on the piece.
pub fn cut_step(s: &Step, piece: [f32; 4]) -> Option<([f32; 4], f32, f32)> {
    let (x0, y0) = (s.x.max(piece[0]), s.y.max(piece[1]));
    let (x1, y1) = ((s.x + s.w).min(piece[0] + piece[2]), (s.y + s.h).min(piece[1] + piece[3]));
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    // where the cut's ends fall along the step, 0 at its start (its `from`) to 1 at its end
    let (t0, t1) = match s.angle as i32 {
        90 => ((x0 - s.x) / s.w, (x1 - s.x) / s.w),
        270 => ((s.x + s.w - x1) / s.w, (s.x + s.w - x0) / s.w),
        180 => ((y0 - s.y) / s.h, (y1 - s.y) / s.h),
        _ => ((s.y + s.h - y1) / s.h, (s.y + s.h - y0) / s.h),
    };
    let at = |t: f32| s.from + (s.to - s.from) * t;
    Some(([x0, y0, x1 - x0, y1 - y0], at(t0), at(t1)))
}

/// The part of `rect` (`[x, y, w, h]`) inside `piece` rounded by `radii` at its corners (top right, bottom right, bottom
/// left, top left; 0: square), as a polygon (each rounded corner in 8 straight pieces).
pub fn rounded_clip(rect: [f32; 4], piece: [f32; 4], radii: [f32; 4]) -> Vec<(f32, f32)> {
    let [px0, py0, pw, ph] = piece;
    let r = radii.map(|r| r.min(pw / 2.).min(ph / 2.).max(0.));
    let corners = [
        (px0 + pw - r[0], py0 + r[0], -90f32, r[0]),
        (px0 + pw - r[1], py0 + ph - r[1], 0., r[1]),
        (px0 + r[2], py0 + ph - r[2], 90., r[2]),
        (px0 + r[3], py0 + r[3], 180., r[3]),
    ];
    let mut shape: Vec<(f32, f32)> = vec![];
    for (cx, cy, start, r) in corners {
        if r <= 0. {
            shape.push((cx, cy));
            continue;
        }
        for k in 0..=8 {
            let a = (start + 90. * k as f32 / 8.).to_radians();
            shape.push((cx + r * a.cos(), cy + r * a.sin()));
        }
    }
    // clipped to the rect's four sides in turn (Sutherland–Hodgman: the shape is convex, so is what's left)
    let [x0, y0, w, h] = rect;
    let (x1, y1) = (x0 + w, y0 + h);
    let sides: [(fn(&(f32, f32), f32) -> bool, fn((f32, f32), (f32, f32), f32) -> (f32, f32), f32); 4] = [
        (|p, v| p.0 >= v, |a, b, v| (v, a.1 + (b.1 - a.1) * (v - a.0) / (b.0 - a.0)), x0),
        (|p, v| p.0 <= v, |a, b, v| (v, a.1 + (b.1 - a.1) * (v - a.0) / (b.0 - a.0)), x1),
        (|p, v| p.1 >= v, |a, b, v| (a.0 + (b.0 - a.0) * (v - a.1) / (b.1 - a.1), v), y0),
        (|p, v| p.1 <= v, |a, b, v| (a.0 + (b.0 - a.0) * (v - a.1) / (b.1 - a.1), v), y1),
    ];
    for (keep, cross, v) in sides {
        let input = std::mem::take(&mut shape);
        for (i, cur) in input.iter().enumerate() {
            let prev = input[(i + input.len() - 1) % input.len()];
            match (keep(cur, v), keep(&prev, v)) {
                (true, true) => shape.push(*cur),
                (true, false) => {
                    shape.push(cross(prev, *cur, v));
                    shape.push(*cur);
                }
                (false, true) => shape.push(cross(prev, *cur, v)),
                (false, false) => {}
            }
        }
        if shape.is_empty() {
            break;
        }
    }
    shape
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

    /// Swift's glass sidebar over the sky (Swift's 60% stills, Day): the card's darkening is about a fifth of the sky's
    /// beside it, in Night none of it. Grey levels there, 251 unshaded: Swift E0 where the full fade gives 7A (left
    /// edge, halfway down), E9 where it gives A9 (right part, 92% down).
    #[test]
    fn the_sidebar_glass_lets_a_fifth_of_the_fade_through_in_light_and_none_in_dark() {
        assert_eq!(glass_share(true), 0., "Night: the card stays as it is");
        let share = glass_share(false);
        assert!((0.2..=0.25).contains(&share), "{share}");
        let seen = |full: f32| 251. * (1. - share * (1. - full / 251.));
        for (full, swift) in [(0x7A as f32, 0xE0 as f32), (0xA4 as f32, 0xE6 as f32), (0xA9 as f32, 0xE9 as f32), (0x50 as f32, 0xD6 as f32)] {
            assert!((seen(full) - swift).abs() <= 4., "full {full}: {} where Swift has {swift}", seen(full));
        }
    }

    #[test]
    fn on_a_rounded_piece_each_step_is_cut_to_its_corners_and_keeps_its_fade() {
        // the left side's first step, 0 to 10 in, over a card from 6 to 306 across and 6 to 594 down, rounded 12
        let s = Step { x: 0., y: 0., w: 10., h: 600., angle: 90., from: 0.8, to: 0.6 };
        let card = [6., 6., 300., 588.];
        let (cut, from, to) = cut_step(&s, card).expect("on the card");
        assert_eq!(cut, [6., 6., 4., 588.], "only the part on the card");
        assert!((from - 0.68).abs() < 1e-6 && (to - 0.6).abs() < 1e-6, "its fade where the cut starts and ends: {from} {to}");
        let shape = rounded_clip(cut, card, [12.; 4]);
        let top = shape.iter().map(|p| p.1).fold(f32::MAX, f32::min);
        assert!(top > 6. + 1., "the corner's curve: nothing at the card's very corner ({top})");
        assert!(shape.iter().all(|p| p.0 >= 6. - 1e-3 && p.0 <= 10. + 1e-3 && p.1 >= 6. - 1e-3 && p.1 <= 594. + 1e-3), "inside the cut");
        // the middle of a side: the whole cut, a rectangle
        let mid = rounded_clip([100., 6., 10., 50.], card, [12.; 4]);
        let area: f32 = mid.iter().zip(mid.iter().cycle().skip(1)).map(|(a, b)| a.0 * b.1 - b.0 * a.1).sum::<f32>().abs() / 2.;
        assert!((area - 500.).abs() < 0.5, "{area}");
        assert!(cut_step(&Step { x: 400., ..s }, card).is_none(), "off the card");
        // square at its top: the whole corner of the cut
        let foot = rounded_clip(cut, card, [0., 12., 12., 0.]);
        assert!(foot.iter().any(|p| (p.0 - 6.).abs() < 1e-3 && (p.1 - 6.).abs() < 1e-3), "{foot:?}");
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
