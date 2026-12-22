//! EXT-231's stills: Spacesheep's paged List block (fixture ch_30008, 24 rows, `limit: 3, page: 10`) alone in a window.
//! `cargo run -p next-posts --example demo-list-pages`; `DEMO_PAGE=1` (or 2, 3) opens it at that page, unset folded;
//! `DEMO_WIDTH=420` and `DEMO_HEIGHT=1100` set the window's size (900 × 700 unless said).
use gpui::prelude::*;

fn main() {
    next_ui::demo::run("Pointman Next: a paged list", |window, cx| {
        let board: next_board::SharedBoard = std::rc::Rc::new(std::cell::RefCell::new(next_board::FixtureBoard::new().with_page_messages(24)));
        let view = cx.new(|cx| next_posts::ThreadView::new(board, "ch_30008", cx));
        let page = std::env::var("DEMO_PAGE").ok().and_then(|p| p.parse::<usize>().ok()).filter(|p| *p > 0);
        view.update(cx, |v, cx| v.turn_pager("post_73000-b1", page.map(|p| p - 1), cx));
        let size = |name: &str, or: f32| std::env::var(name).ok().and_then(|v| v.parse::<f32>().ok()).unwrap_or(or);
        window.resize(gpui::size(gpui::px(size("DEMO_WIDTH", 900.)), gpui::px(size("DEMO_HEIGHT", 700.))));
        next_ui::a11y::add_screen(cx, &view);
        view.into()
    });
}
