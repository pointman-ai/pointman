//! Today alone in a window with fixtures: `cargo run -p next-today --example demo-today`.
fn main() {
    next_ui::demo::run("Pointman Next: Today", |_window, cx| {
        let view = next_today::view(next_board::fixture(), cx);
        next_ui::a11y::add_screen(cx, &view);
        view.into()
    });
}
