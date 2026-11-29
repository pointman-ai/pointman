//! Opens one screen alone in a window with the theme, the zoom and an accessibility tree: what every screen crate's
//! `examples/demo-<crate>.rs` calls. `POINTMAN_NEXT_THEME=day` and `POINTMAN_NEXT_ZOOM=1.5` pick a theme and zoom.

use gpui::{AnyView, App, Application, Bounds, KeyBinding, Window, WindowBounds, WindowOptions, actions, div, prelude::*, px, size};

actions!(demo, [Quit]);

/// Runs the app: `build` makes the screen's view in the new window (call `next_ui::a11y::add_screen` there).
pub fn run(title: &'static str, build: impl FnOnce(&mut Window, &mut App) -> AnyView + 'static) {
    Application::new().run(move |cx: &mut App| {
        let settings = next_theme::settings::Settings::load();
        let theme = std::env::var("POINTMAN_NEXT_THEME").unwrap_or(settings.theme);
        let zoom = std::env::var("POINTMAN_NEXT_ZOOM").ok().and_then(|z| z.parse().ok()).unwrap_or(settings.zoom);
        next_theme::install(cx, &theme);
        crate::text_input::bind_keys(cx);
        cx.bind_keys([KeyBinding::new("cmd-q", Quit, None)]);
        cx.on_action(|_: &Quit, cx| cx.quit());
        let bounds = Bounds::centered(None, size(px(900.), px(700.)), cx);
        let window = cx
            .open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    titlebar: Some(gpui::TitlebarOptions { title: Some(title.into()), ..Default::default() }),
                    ..Default::default()
                },
                |window, cx| {
                    next_theme::zoom::apply(window, next_theme::zoom::snap(zoom));
                    crate::a11y::attach(window, cx, title);
                    let inner = build(window, cx);
                    cx.new(|_| Frame { inner })
                },
            )
            .unwrap();
        let _ = window.update(cx, |_, window, _| window.activate_window());
        cx.activate(true);
    });
}

/// the window's background and text, around the screen
struct Frame {
    inner: AnyView,
}

impl Render for Frame {
    fn render(&mut self, _: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        let p = next_theme::palette(cx);
        div()
            .size_full()
            .bg(p.top)
            .text_color(p.text)
            .font_family(p.font.family())
            .text_size(gpui::rems(0.875))
            .child(self.inner.clone())
    }
}
