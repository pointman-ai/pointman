//! VEL-210: the one small capsule of words every pill, count and status line uses: the Extensions pane's tag (its
//! `draw.rs`, the look James picked as calm). A tint draws it in that colour on 15% of it; none, text on the
//! quaternary fill. Caption, medium, fully rounded, 8 pt across.

use gpui::{Div, FontWeight, Rgba, SharedString, div, prelude::*};
use next_theme::Palette;
use next_theme::tokens::{Fill, Space, TypeStyle, Typed, alpha, pt};

/// A small capsule of words: `tint`'s colour on 15% of it, else text on the quaternary fill.
pub fn tag(words: impl Into<SharedString>, tint: Option<Rgba>, p: &Palette) -> Div {
    div()
        .flex_none()
        .px(pt(Space::S))
        .py(pt(1.))
        .rounded_full()
        .bg(tint.map_or(p.quaternary, |c| alpha(c, Fill::CHIP)))
        .typed(TypeStyle::Caption, p)
        .font_weight(FontWeight::MEDIUM)
        .text_color(tint.unwrap_or(p.text))
        .child(words.into())
}
