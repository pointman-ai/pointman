//! The SF Symbols the reply box and the sheets over the window show, by their Swift names, through next-theme's
//! `icon` (AppKit's own symbols), each centred in a square as wide as its point size.

use gpui::{AnyElement, FontWeight, Rgba, div, prelude::*};
use next_theme::icon;
use next_theme::tokens::pt;

/// An SF Symbol at a `size` pt font, regular, in `color`
pub fn symbol(name: &'static str, size: f32, color: Rgba) -> AnyElement {
    weighted(name, size, FontWeight::NORMAL, color)
}

/// An SF Symbol at a `size` pt font and a weight (`.font(.system(size:weight:))`), in `color`
pub fn weighted(name: &'static str, size: f32, weight: FontWeight, color: Rgba) -> AnyElement {
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .min_w(pt(size))
        .h(pt(size))
        .child(icon(name).size(size).weight(weight).color(color))
        .into_any_element()
}
