//! The workflows screens alone in a window with fixtures: `cargo run -p next-workflows --example demo-workflows`.
use gpui::Focusable;

fn main() {
    next_ui::demo::run("Pointman Next: workflows", |window, cx| {
        let view = next_workflows::view(next_board::fixture(), cx);
        next_ui::a11y::add_screen(cx, &view);
        window.focus(&view.focus_handle(cx));
        view.into()
    });
}
