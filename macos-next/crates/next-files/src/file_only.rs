//! One file alone (VEL-86): a file panel beside the thread shows the file as Swift's file panel does (Navigator.open's
//! `.asset`, MB-737), its viewer and what's under it, with no list of the thread's files beside it.

use gpui::Context;

use crate::FilesView;

impl FilesView {
    /// One file alone, no list beside it (a file panel); off, the Files screen as it always is.
    pub fn file_only(&mut self, on: bool, cx: &mut Context<Self>) {
        self.file_only = on;
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use gpui::{Entity, IntoElement, Render, TestAppContext, Window, prelude::*};

    use crate::FilesView;

    struct Host(Entity<FilesView>);
    impl Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
            gpui::div().size_full().child(self.0.clone())
        }
    }

    /// A file panel's Files screen draws no list, only its file; the Files screen keeps its list.
    #[gpui::test]
    fn a_file_alone_has_no_list_beside_it(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "day"));
        let board = next_board::fixture();
        let (host, cx) = cx.add_window_view(|_, cx| Host(crate::view(board, "thr_30002", cx)));
        let v = host.read_with(cx, |h, _| h.0.clone());
        v.update(cx, |v, cx| v.open_file("file_9001", None, cx));
        let rows = |cx: &mut gpui::VisualTestContext| {
            cx.update(|window, cx| window.draw(cx).clear());
            v.read_with(cx, |v, _| v.rects.borrow().keys().filter(|k| (crate::A_ROW..crate::A_ROW + crate::ROWS as u64).contains(k)).count())
        };
        assert!(rows(cx) > 0, "the Files screen lists the thread's files");
        v.update(cx, |v, cx| v.file_only(true, cx));
        assert_eq!(rows(cx), 0, "alone: no list");
        assert_eq!(v.read_with(cx, |v, _| v.file().map(|f| f.id.clone())).as_deref(), Some("file_9001"), "its file still open");
    }
}
