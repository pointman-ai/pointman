//! The screen alone in a window with fixtures: `cargo run -p next-example --example demo-example`.
fn main() {
    next_ui::demo::run("Pointman Next: example", |_window, cx| {
        let view = next_example::view(next_board::fixture(), cx);
        next_ui::a11y::add_screen(cx, &view);
        view.into()
    });
}
