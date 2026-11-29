//! The screen alone in a window with fixtures: `cargo run -p next-panes --example demo-panes`.
fn main() {
    next_ui::demo::run("Pointman Next: panes", |_window, cx| {
        let view = next_panes::view(next_board::fixture(), cx);
        next_ui::a11y::add_screen(cx, &view);
        view.into()
    });
}
