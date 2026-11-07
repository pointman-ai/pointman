//! Pinned alone in a window with fixtures: `cargo run -p next-pinned --example demo-pinned`.
fn main() {
    next_ui::demo::run("Pointman Next: Pinned", |window, cx| {
        let view = next_pinned::view(next_board::fixture(), cx);
        next_ui::a11y::add_screen(cx, &view);
        view.update(cx, |v, cx| v.take_keys(window, cx));
        view.into()
    });
}
