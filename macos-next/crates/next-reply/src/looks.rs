//! SwiftUI's hierarchical colours, as the reply box and the sheets over the window use them, on the theme's palette.
//! Sizes, radii and fills are next-theme's tokens (`next_theme::tokens`), by their Swift names.

use gpui::Rgba;
use next_theme::Palette;
use next_theme::tokens::alpha;

/// `.secondary` at an opacity (`Color.secondary.opacity(a)`): the theme's quieter text
pub fn secondary(p: &Palette, a: f32) -> Rgba {
    alpha(p.dim, a)
}

/// `.tertiary`, and a field's placeholder
pub fn tertiary(p: &Palette) -> Rgba {
    p.faint
}

/// `.quaternary`, as an edge or a faint fill: the text colour at 10%
pub fn quaternary(p: &Palette) -> Rgba {
    Rgba { a: 0.1, ..p.text }
}
