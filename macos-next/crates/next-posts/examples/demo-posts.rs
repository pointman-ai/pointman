//! The thread alone in a window with fixtures: `cargo run -p next-posts --example demo-posts`.
//! `POINTMAN_NEXT_THREAD=thr_30003` shows the thread with one of every block (the default is Planning's first).
fn main() {
    next_ui::demo::run("Pointman Next: posts", |_window, cx| {
        let view = next_posts::view(next_board::fixture(), cx);
        next_ui::a11y::add_screen(cx, &view);
        view.into()
    });
}
