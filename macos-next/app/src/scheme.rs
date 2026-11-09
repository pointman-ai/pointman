//! A window's own light or dark: its title bar, its window buttons and AppKit's controls in it. The Mac app gives each
//! window the theme's (`.lookScheme()`, `.preferredColorScheme(look.preferredScheme)`, Looks.swift:279), so Day's
//! Settings window has a light title bar on a dark Mac; Automatic asks for none and the Mac's own shows.

use gpui::{App, Window};

/// The window takes the theme in force's light or dark (`next_theme::preferred_dark`): call when it opens and when the
/// theme changes.
pub fn follow_theme(window: &Window, cx: &App) {
    let dark = next_theme::preferred_dark(cx);
    #[cfg(target_os = "macos")]
    native::set(window, dark);
    #[cfg(not(target_os = "macos"))]
    let _ = (window, dark);
}

#[cfg(target_os = "macos")]
mod native {
    use gpui::Window;
    use objc2::MainThreadMarker;
    use objc2::rc::Retained;
    use objc2_app_kit::{NSAppearance, NSAppearanceCustomization, NSAppearanceNameAqua, NSAppearanceNameDarkAqua, NSView};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    pub fn set(window: &Window, dark: Option<bool>) {
        // only the app's own windows, on the main thread (a test's window has no NSWindow, as banner.rs's `native`)
        if MainThreadMarker::new().is_none() {
            return;
        }
        let Ok(h) = HasWindowHandle::window_handle(window) else { return };
        let RawWindowHandle::AppKit(a) = h.as_raw() else { return };
        // SAFETY: GPUI's window handle is its content NSView, alive as long as the window
        let Some(view) = (unsafe { Retained::retain(a.ns_view.as_ptr() as *mut NSView) }) else { return };
        let Some(w) = view.window() else { return };
        // SAFETY: AppKit's appearance names are constant NSStrings
        let name = dark.map(|d| unsafe { if d { NSAppearanceNameDarkAqua } else { NSAppearanceNameAqua } });
        let appearance = name.and_then(NSAppearance::appearanceNamed);
        w.setAppearance(appearance.as_deref());
    }
}

#[cfg(test)]
mod tests {
    /// A window asks AppKit for the theme's light or dark, and for none with Automatic, so the Mac's own shows
    /// (Looks.swift:40 `preferredScheme`).
    #[gpui::test]
    fn a_window_asks_for_the_themes_light_or_dark_and_automatic_for_none(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            next_theme::install(cx, "day");
            assert_eq!(next_theme::preferred_dark(cx), Some(false), "Day: light");
            next_theme::install(cx, "night");
            assert_eq!(next_theme::preferred_dark(cx), Some(true), "Night: dark");
            next_theme::install(cx, "automatic");
            assert_eq!(next_theme::preferred_dark(cx), None, "Automatic: the Mac's");
        });
    }
}
