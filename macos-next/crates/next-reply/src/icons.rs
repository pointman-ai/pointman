//! The SF Symbols the reply box and the sheets over the window show, by their Swift names, in one place: stand-in
//! glyphs from the system font until `next_theme::icon("<name>")` draws the symbols themselves (AppKit's NSImage);
//! then `symbol` calls it and nothing else changes.

use gpui::{AnyElement, Rgba, div, prelude::*};

use crate::looks::pt;

/// A stand-in for an SF Symbol: a glyph the system font has, never an emoji
fn stand_in(name: &str) -> &'static str {
    match name {
        "paperclip" => "\u{2295}",
        "magnifyingglass" => "\u{2315}",
        "arrow.up" => "\u{2191}",
        "number" => "#",
        "tray" => "\u{2709}",
        "text.bubble" => "\u{2261}",
        "folder" => "\u{25A4}",
        "checklist" => "\u{2611}",
        "desktopcomputer" => "\u{25AD}",
        "square.and.pencil" => "\u{270E}",
        "bubble.left.and.bubble.right" => "\u{2261}",
        "keyboard" => "\u{2328}",
        "arrow.clockwise" => "\u{21BB}",
        "person" => "\u{25CB}",
        "doc" => "\u{25A1}",
        "safari" => "\u{25CE}",
        "exclamationmark.triangle.fill" => "\u{26A0}\u{FE0E}",
        "xmark.circle.fill" | "xmark" => "\u{00D7}",
        "bolt.fill" => "\u{03DF}",
        _ => "\u{2022}",
    }
}

/// An SF Symbol at a `size` pt font, in `color`, centred in a square of that size
pub fn symbol(name: &str, size: f32, color: Rgba) -> AnyElement {
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(pt(size))
        .text_size(pt(size * 0.85))
        .line_height(pt(size))
        .text_color(color)
        .child(stand_in(name))
        .into_any_element()
}

/// `arrow.up.circle.fill`: a disc `size` pt wide in `fill`, its arrow in `cut` (what's behind the disc, as the
/// symbol's arrow is a hole in it)
pub fn send(size: f32, fill: Rgba, cut: Rgba) -> AnyElement {
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(pt(size))
        .rounded_full()
        .bg(fill)
        .font_weight(gpui::FontWeight::BOLD)
        .child(symbol("arrow.up", size * 0.8, cut))
        .into_any_element()
}
