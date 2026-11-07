//! Settings alone in a window with fixtures: `cargo run -p next-settings --example demo-settings`. Its changes go to a scratch
//! file, never your settings: `POINTMAN_NEXT_SETTINGS=<file>` picks another.
fn main() {
    let file = std::env::var("POINTMAN_NEXT_SETTINGS")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|_| next_settings::scratch_file("demo"));
    next_settings::ensure(&file);
    eprintln!("settings file: {}", file.display());
    next_ui::demo::run("Pointman Next: Settings", move |_window, cx| {
        let view = next_settings::view_with(next_board::fixture(), file, cx);
        next_ui::a11y::add_screen(cx, &view);
        view.into()
    });
}
