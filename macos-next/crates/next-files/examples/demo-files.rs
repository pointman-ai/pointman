//! The screen alone in a window with fixtures: `cargo run -p next-files --example demo-files`.
//! `NEXT_FILES_THREAD=thr_17421` opens another thread's files; `NEXT_FILES_OPEN=2` opens its third file.
use gpui::Focusable;

fn main() {
    next_ui::demo::run("Pointman Next: files", |window, cx| {
        next_files::native::attach(window);
        let thread = std::env::var("NEXT_FILES_THREAD").unwrap_or_else(|_| "thr_30002".into());
        let view = next_files::view(next_board::fixture(), &thread, cx);
        if let Some(ix) = std::env::var("NEXT_FILES_OPEN").ok().and_then(|s| s.parse().ok()) {
            view.update(cx, |v, cx| v.select(ix, cx));
        }
        cx.subscribe(&view, |v, e: &next_files::FilesEvent, cx| {
            let said = match e {
                next_files::FilesEvent::OpenPost { thread, post } => format!("Would open {post} in {thread}"),
                next_files::FilesEvent::Menu { file, .. } => format!("Would open {file}'s menu"),
            };
            v.update(cx, |v, cx| v.say(&said, cx));
        })
        .detach();
        next_ui::a11y::add_screen(cx, &view);
        window.focus(&view.read(cx).focus_handle(cx));
        view.into()
    });
}
