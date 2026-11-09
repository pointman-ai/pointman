//! The Mac's own window colours, for a window that paints with the system's greys rather than the theme's sky, as
//! SwiftUI's grouped Form does in the Mac app's Settings window (SettingsView.swift). Resolved as the theme in force's
//! light or dark (aqua or darkAqua), the appearance its window asks for (`preferred_dark`, the app's scheme.rs), not
//! the Mac's: a Day theme on a dark Mac gets the light greys. AppKit's plain colours, without the wallpaper's tint a
//! live window adds.

use std::sync::Mutex;

use gpui::{App, Rgba, rgba};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SystemWindow {
    /// windowBackgroundColor: a window's own background (a grouped form's)
    pub window: Rgba,
    /// underPageBackgroundColor: behind a page (a settings window's sidebar)
    pub under_page: Rgba,
    /// controlBackgroundColor: a list's, a field's or a form group's background
    pub control: Rgba,
}

/// The Mac's window colours as the theme in force's light or dark has them, read from AppKit once for each.
pub fn system_window(cx: &App) -> SystemWindow {
    let dark = crate::palette(cx).dark;
    static READ: Mutex<[Option<SystemWindow>; 2]> = Mutex::new([None, None]);
    let mut read = READ.lock().unwrap_or_else(|e| e.into_inner());
    *read[dark as usize].get_or_insert_with(|| resolve(dark))
}

/// AppKit's values on macOS 26, for where AppKit can't say.
fn fallback(dark: bool) -> SystemWindow {
    if dark {
        SystemWindow { window: rgba(0x323232FF), under_page: rgba(0x282828FF), control: rgba(0x1E1E1EFF) }
    } else {
        SystemWindow { window: rgba(0xECECECFF), under_page: rgba(0xE3E3E3FF), control: rgba(0xFFFFFFFF) }
    }
}

#[cfg(not(target_os = "macos"))]
fn resolve(dark: bool) -> SystemWindow {
    fallback(dark)
}

#[cfg(target_os = "macos")]
fn resolve(dark: bool) -> SystemWindow {
    use std::cell::Cell;

    use objc2::rc::Retained;
    use objc2_app_kit::{NSAppearance, NSAppearanceNameAqua, NSAppearanceNameDarkAqua, NSColor, NSColorSpace};

    let or = fallback(dark);
    // SAFETY: AppKit's appearance names are constant NSStrings
    let name = unsafe { if dark { NSAppearanceNameDarkAqua } else { NSAppearanceNameAqua } };
    let Some(appearance) = NSAppearance::appearanceNamed(name) else { return or };
    let out = Cell::new(or);
    // a dynamic colour takes its light or dark when it's converted, under the drawing appearance of the moment
    let read = block2::RcBlock::new(|| {
        let srgb = NSColorSpace::sRGBColorSpace();
        let get = |c: Retained<NSColor>, or: Rgba| {
            c.colorUsingColorSpace(&srgb).map_or(or, |c| Rgba {
                r: c.redComponent() as f32,
                g: c.greenComponent() as f32,
                b: c.blueComponent() as f32,
                a: c.alphaComponent() as f32,
            })
        };
        out.set(SystemWindow {
            window: get(NSColor::windowBackgroundColor(), or.window),
            under_page: get(NSColor::underPageBackgroundColor(), or.under_page),
            control: get(NSColor::controlBackgroundColor(), or.control),
        });
    });
    appearance.performAsCurrentDrawingAppearance(&read);
    out.get()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn light(c: Rgba) -> f32 {
        0.2126 * c.r + 0.7152 * c.g + 0.0722 * c.b
    }

    /// Each is read as the appearance asked for, whatever the Mac's own is: on a dark Mac the light ones are still light.
    #[test]
    fn the_light_greys_are_lighter_than_the_dark_ones_whatever_the_macs_appearance() {
        let (day, night) = (resolve(false), resolve(true));
        for (what, d, n) in [("window", day.window, night.window), ("under page", day.under_page, night.under_page), ("control", day.control, night.control)] {
            assert!(light(d) > light(n) + 0.2, "{what}: light {d:?}, dark {n:?}");
            assert!(d.a > 0.99 && n.a > 0.99, "{what}: opaque");
        }
    }
}
