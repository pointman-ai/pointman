//! One file alone (VEL-86): a file panel beside the thread shows the file as Swift's file panel does (Navigator.open's
//! `.asset`, MB-737), its viewer and what's under it, with no list of the thread's files beside it.

use gpui::Context;

use crate::FilesView;

/// The least a file's name has beside its page's buttons (Share…, Delete…, More, its kind): narrower, the buttons go
/// under it, as a narrow panel needs.
pub const NAME_LEAST: f32 = 180.;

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

    /// In a narrow panel the name keeps its room and its one line, and the page's buttons go beside or under it, rather
    /// than the name breaking every four letters beside them.
    #[gpui::test]
    fn in_a_narrow_panel_the_name_keeps_its_line(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "day"));
        let board = next_board::fixture();
        let (host, cx) = cx.add_window_view(|_, cx| Host(crate::view(board, "thr_30002", cx)));
        cx.simulate_resize(gpui::size(gpui::px(440.), gpui::px(900.)));
        let v = host.read_with(cx, |h, _| h.0.clone());
        v.update(cx, |v, cx| {
            v.file_only(true, cx);
            v.open_file("file_9001", None, cx);
        });
        cx.update(|window, cx| window.draw(cx).clear());
        cx.update(|window, cx| window.draw(cx).clear());
        let (title, share) = v.read_with(cx, |v, _| {
            let r = v.rects.borrow();
            (r[&crate::A_TITLE], r[&crate::A_SHARE])
        });
        assert!(f32::from(title.size.width) >= super::NAME_LEAST, "the name has its room: {title:?}");
        // the name on one line and the path on one under it: two lines, where a name broken every few letters was four
        assert!(title.size.height < gpui::px(50.), "the name keeps its line: {title:?}");
        assert!(share.left() >= title.right() || share.top() >= title.bottom(), "Share… beside the name or under it, never over it: {title:?} {share:?}");
    }
}
