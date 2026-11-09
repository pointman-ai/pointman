//! Theme tokens (colours, font, spacing, zoom) from themes/*.toml, one global a view reads, and the settings file.
//!
//! Spacing and sizes are rems: `p_2()`, `gap_1()`, `text_sm()`, `rems(1.5)`. The whole-app zoom is the window's
//! rem size (`zoom::apply`), so a view that uses rems follows it and never needs to know the zoom. Avoid `px()`
//! except for hairlines.

pub mod icon;
pub mod settings;
pub mod system;
pub mod theme;
pub mod tokens;
pub mod zoom;

pub use icon::icon;
pub use system::{SystemWindow, system_window};
pub use theme::{Font, Palette, ThemeState, palette};

/// Installs the theme global and the window's zoom: call once at start, and again when settings change.
pub fn install(cx: &mut gpui::App, setting: &str) {
    tokens::load_fonts(cx);
    let p = theme::resolve(setting, cx);
    cx.set_global(ThemeState(p));
}
