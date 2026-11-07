//! Pointman Next: the Mac app on GPUI, beside the SwiftUI one. The window is root.rs, the sidebar's rows sidebar.rs,
//! the menu bar menus.rs; keys come from keys/keys.toml (next-actions), themes from themes/*.toml (next-theme).

mod menus;
#[cfg(test)]
mod esc_rule;
mod layout;
mod root;
mod sidebar;
mod terminals;
mod thread;

use std::time::Duration;

use gpui::{App, Application, Bounds, TitlebarOptions, WindowBounds, WindowOptions, prelude::*, px, size};
use next_theme::settings::Settings;

use crate::root::Root;

fn main() {
    Application::new().run(|cx: &mut App| {
        let settings = Settings::load();
        let theme = std::env::var("POINTMAN_NEXT_THEME").unwrap_or_else(|_| settings.theme.clone());
        next_theme::install(cx, &theme);
        cx.on_action(|_: &menus::Quit, cx| cx.quit());
        cx.on_action(|_: &menus::About, _| {});
        let bounds = Bounds::centered(None, size(px(1280.), px(800.)), cx);
        let board = next_live::open_from_env();
        let window = cx
            .open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    titlebar: Some(TitlebarOptions { title: Some("Pointman Next".into()), ..Default::default() }),
                    ..Default::default()
                },
                move |window, cx| {
                    next_ui::a11y::attach(window, cx, "Pointman Next");
                    let root = cx.new(|cx| {
                        let mut root = Root::new(board, settings, window, cx);
                        root.layouts = layout::Layouts::load_from(&layout::path());
                        root
                    });
                    next_ui::a11y::add_screen(cx, &root);
                    root
                },
            )
            .unwrap();
        window
            .update(cx, |root, window, cx| {
                root.install_menus(cx);
                window.focus(&root.focus);
                cx.activate(true);
            })
            .unwrap();
        // every key goes to the window's key monitor first
        let handle = window;
        let root = window.entity(cx).unwrap();
        cx.intercept_keystrokes(move |ev, window, cx| {
            let ks = ev.keystroke.clone();
            let handled = root.update(cx, |r, cx| r.on_key(&ks, window, cx));
            if handled {
                cx.stop_propagation();
            }
        })
        .detach();
        // a live board changes by itself: look at its version twice a second
        cx.spawn(async move |cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(500)).await;
                if handle.update(cx, |root, _, cx| root.sync_board(cx)).is_err() {
                    return;
                }
            }
        })
        .detach();
        // yours, from the settings file
        cx.spawn(async move |cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(2)).await;
                if handle.update(cx, |root, window, cx| root.check_settings(window, cx)).is_err() {
                    return;
                }
            }
        })
        .detach();
    });
}
