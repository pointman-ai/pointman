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
pub mod vignette;
pub mod zoom;

pub use icon::icon;
pub use system::{SystemWindow, system_window};
pub use theme::{Font, Palette, ThemeState, palette};

/// Installs the theme global and the window's zoom: call once at start, and again when settings change.
pub fn install(cx: &mut gpui::App, setting: &str) {
    tokens::load_fonts(cx);
    let p = theme::resolve(setting, cx);
    cx.set_global(ThemeState(p));
    cx.set_global(Automatic(setting == "automatic"));
}

/// Whether the theme in force is Automatic's (Day or Night by the Mac's appearance), as `install` was given it.
struct Automatic(bool);
impl gpui::Global for Automatic {}

/// The light or dark a window asks AppKit for, as the Mac app's `.preferredColorScheme(look.preferredScheme)`
/// (Looks.swift:40): the theme's own, or none with Automatic, so the Mac's shows.
pub fn preferred_dark(cx: &gpui::App) -> Option<bool> {
    let automatic = cx.try_global::<Automatic>().is_none_or(|a| a.0);
    (!automatic).then(|| palette(cx).dark)
}
