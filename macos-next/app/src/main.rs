//! Pointman Next. The skeleton: a window, a sidebar of the board's channels, and a screen crate in the middle.
//! Stage 1 grows this into today's three-column window; screen crates are added to `Root::screen`.

use gpui::{AnyView, Context, IntoElement, Render, Window, div, prelude::*, rems};
use next_board::{SharedBoard, title};
use next_theme::palette;

struct Root {
    board: SharedBoard,
    screen: AnyView,
}

impl Render for Root {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx).clone();
        let channels = self.board.borrow().channels();
        div()
            .flex()
            .size_full()
            .child(
                div()
                    .w(rems(14.))
                    .flex()
                    .flex_col()
                    .gap_1()
                    .p_2()
                    .border_r_1()
                    .border_color(p.edge)
                    .children(channels.iter().map(|c| div().px_2().child(title(c)))),
            )
            .child(div().flex_1().child(self.screen.clone()))
    }
}

fn main() {
    next_ui::demo::run("Pointman Next", |_window, cx| {
        let board = next_live::open_from_env();
        let screen = next_example::view(board.clone(), cx);
        next_ui::a11y::add_screen(cx, &screen);
        cx.new(|_| Root { board, screen: screen.into() }).into()
    });
}
