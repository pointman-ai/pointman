//! The Swift app's sizes the reply box and the sheets over the window use, by their Swift names, in one place until
//! next-theme's tokens (`next_theme::tokens`) are on this branch's base; then each goes to its token. // vel63-token
//!
//! Points as Swift has them; `pt()` makes one a rem (16 px at 100%), so the whole-app zoom scales it.

use gpui::{FontWeight, Rems, Rgba, rems};
use next_theme::Palette;

/// one of Swift's points as a rem
pub fn pt(points: f32) -> Rems {
    rems(points / 16.)
}

/// Type.swift's text styles at the Mac's sizes, and their weights // vel63-token
pub const TITLE2: f32 = 17.;
pub const TITLE3: f32 = 15.;
pub const HEADLINE: f32 = 13.5;
pub const BODY: f32 = 14.;
pub const CALLOUT: f32 = 13.;
pub const SUBHEADLINE: f32 = 13.;
pub const CAPTION: f32 = 11.;
pub const CAPTION2: f32 = 10.5;
/// callout, caption: medium; caption2, headline, titles: semibold
pub const MEDIUM: FontWeight = FontWeight::MEDIUM;
pub const SEMIBOLD: FontWeight = FontWeight::SEMIBOLD;
/// `.mono(...)`: Geist Mono in Swift; Menlo until next-theme loads Geist // vel63-token
pub const MONO: &str = next_posts::text::MONO;

/// Tokens.swift's Space: 4, 8, 12, 16, 24, and 32 between sections // vel63-token
pub struct Space;
impl Space {
    pub const XS: f32 = 4.;
    pub const S: f32 = 8.;
    pub const M: f32 = 12.;
    pub const L: f32 = 16.;
    pub const XL: f32 = 24.;
    pub const XXL: f32 = 32.;
}

/// Tokens.swift's Radius // vel63-token
pub const RADIUS_CHIP: f32 = 6.;
pub const RADIUS_CONTROL: f32 = 8.;
pub const RADIUS_PANEL: f32 = 16.;

/// Tokens.swift's Fill.chip: a chip's background, a list's picked row // vel63-token
pub const FILL_CHIP: f32 = 0.15;
/// HoverTarget's fill under the pointer, in the text colour // vel63-token
pub const FILL_HOVER: f32 = 0.08;

/// A colour at a fraction of its own alpha, as Swift's `.opacity(_:)`
pub fn alpha(c: Rgba, a: f32) -> Rgba {
    Rgba { a: c.a * a, ..c }
}

/// `.secondary` at an opacity: the theme's quieter text
pub fn secondary(p: &Palette, a: f32) -> Rgba {
    alpha(p.dim, a)
}

/// `.tertiary`: the quieter text at half again
pub fn tertiary(p: &Palette) -> Rgba {
    alpha(p.dim, 0.5)
}

/// `.quaternary`, as an edge or a faint fill: the text colour at 10%
pub fn quaternary(p: &Palette) -> Rgba {
    Rgba { a: 0.1, ..p.text }
}
