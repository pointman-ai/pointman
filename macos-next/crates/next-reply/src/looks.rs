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

// A SwiftUI `.sheet` is the system's, not the theme's: macOS 26 draws it and dims the window under it in its own colours,
// light or dark. Measured from Swift's stills (keys-smoke looks set, mac-jump-to and mac-new-thread, light and dark).

fn rgb(hex: u32, a: f32) -> Rgba {
    Rgba { r: ((hex >> 16) & 0xff) as f32 / 255., g: ((hex >> 8) & 0xff) as f32 / 255., b: (hex & 0xff) as f32 / 255., a }
}

/// What dims the window under a sheet: white under it is 204 by day (from 255), black is 14 by night (from 0)
pub fn sheet_scrim(p: &Palette) -> Rgba {
    if p.dark { rgb(0x171719, 0.6) } else { rgb(0xaaaaaa, 0.6) } // vel63-token
}

/// A sheet's own background (the system's window background for a sheet)
pub fn sheet_fill(p: &Palette) -> Rgba {
    if p.dark { rgb(0x24292d, 1.) } else { rgb(0xffffff, 1.) } // vel63-token
}

/// A sheet's corners: a 26 pt arc fits every row of its edge
pub const SHEET_RADIUS: f32 = 26.; // vel63-token

/// `NSColor.textBackgroundColor`: a text editor's field in a sheet (New Thread's body)
pub fn text_field_fill(p: &Palette) -> Rgba {
    if p.dark { rgb(0x1e1e1e, 1.) } else { rgb(0xffffff, 1.) } // vel63-token
}

/// A push button's or a pop-up button's fill on a sheet (Cancel, Attach Files…, Post in): the text at 7.5%, 236 on white
pub fn control_fill(p: &Palette) -> Rgba {
    Rgba { a: 0.075, ..p.text } // vel63-token
}

/// A `.roundedBorder` field's edge on a sheet (New Thread's Title): the text at 5%, 243 on white
pub fn field_edge(p: &Palette) -> Rgba {
    Rgba { a: 0.05, ..p.text } // vel63-token
}

/// A one-line TextField's prompt (Jump To's, New Thread's Title): darker than `.tertiary`, #808080 by day and #9C9EA0 by night
pub fn prompt(p: &Palette) -> Rgba {
    if p.dark { rgb(0x9c9ea0, 1.) } else { rgb(0x808080, 1.) } // vel63-token
}
