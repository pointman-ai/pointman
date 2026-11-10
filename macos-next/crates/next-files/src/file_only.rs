//! One file alone (VEL-86): a file panel beside the thread shows the file as Swift's file panel does (Navigator.open's
//! `.asset`, MB-737): its viewer filling the panel, with − Fit + floating at its bottom right, and no list, name,
//! buttons, versions or notes around it (those are the Files screen's).

use gpui::{AnyElement, Context, Window, div, prelude::*};
use next_theme::tokens::{Fill, Space, TypeStyle, Typed, alpha, pt};
use next_theme::{icon, palette};
use next_ui::track;

use crate::{FilesView, OPENING};

/// the floating controls' nodes: zoom out, Fit, zoom in
pub const A_ZOOM_OUT: u64 = 183_000;
pub const A_ZOOM_FIT: u64 = 183_001;
pub const A_ZOOM_IN: u64 = 183_002;

/// The least a file's name has beside its page's buttons (Share…, Delete…, More, its kind): narrower, the buttons go
/// under it, as a narrow panel needs.
pub const NAME_LEAST: f32 = 180.;

impl FilesView {
    /// The panel's page: the viewer, filling it, and its zoom controls over its bottom right (ZoomControls); "Opening…"
    /// until the file's there.
    pub(crate) fn file_only_page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx).clone();
        let Some(f) = self.file.clone() else {
            return div().flex_1().flex().items_center().justify_center().text_color(p.dim).child(OPENING).into_any_element();
        };
        let viewer = self.viewer(&f, window, cx);
        let button = |id: &'static str, a: u64, content: AnyElement| {
            div()
                .id(id)
                .relative()
                .flex()
                .items_center()
                .justify_center()
                .min_w(pt(28.))
                .h(pt(28.))
                .px(pt(Space::XS))
                .rounded_full()
                .cursor_pointer()
                .hover(|d| d.bg(alpha(p.text, Fill::HOVER_TARGET)))
                .child(track(&self.rects, a))
                .child(content)
        };
        let glyph = |name: &'static str| icon(name).size(TypeStyle::Body.size()).color(p.text).into_any_element();
        let controls = div()
            .absolute()
            .right(pt(Space::L + Space::M))
            .bottom(pt(Space::L + Space::M))
            .flex()
            .items_center()
            .gap(pt(2.))
            .px(pt(Space::XS))
            .py(pt(2.))
            .rounded_full()
            .bg(p.top)
            .border_1()
            .border_color(p.edge)
            .shadow_md()
            .child(button("files-zoom-out", A_ZOOM_OUT, glyph("minus.magnifyingglass")).on_click(cx.listener(|v, _, _, cx| {
                v.zoom_key(-1, cx);
            })))
            .child(
                button("files-zoom-fit", A_ZOOM_FIT, div().typed(TypeStyle::Callout, &p).font_weight(gpui::FontWeight::SEMIBOLD).child("Fit").into_any_element())
                    .on_click(cx.listener(|v, _, _, cx| {
                        v.zoom_key(0, cx);
                    })),
            )
            .child(button("files-zoom-in", A_ZOOM_IN, glyph("plus.magnifyingglass")).on_click(cx.listener(|v, _, _, cx| {
                v.zoom_key(1, cx);
            })));
        div()
            .relative()
            .flex_1()
            .size_full()
            .flex()
            .flex_col()
            .p(pt(Space::L))
            .child(div().flex_1().min_h_0().flex().flex_col().child(viewer))
            .child(controls)
            .into_any_element()
    }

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

    /// In a panel the file is its viewer alone, filling the panel's width: no name, no buttons, no versions; − Fit +
    /// float over it, and Fit puts the zoom back.
    #[gpui::test]
    fn a_file_alone_is_its_viewer_with_its_zoom_over_it(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "day"));
        let board = next_board::fixture();
        let (host, cx) = cx.add_window_view(|_, cx| Host(crate::view(board, "thr_30002", cx)));
        cx.simulate_resize(gpui::size(gpui::px(600.), gpui::px(700.)));
        let v = host.read_with(cx, |h, _| h.0.clone());
        v.update(cx, |v, cx| {
            v.file_only(true, cx);
            v.open_file("file_9001", None, cx);
        });
        let rect = |cx: &mut gpui::VisualTestContext, id: u64| {
            cx.update(|window, cx| window.draw(cx).clear());
            v.read_with(cx, |v, _| v.rects.borrow().get(&id).copied())
        };
        assert_eq!(rect(cx, crate::A_TITLE), None, "no name");
        assert_eq!(rect(cx, crate::A_SHARE), None, "no Share…");
        let viewer = rect(cx, crate::A_VIEWER).expect("its viewer");
        assert!(f32::from(viewer.size.width) > 600. - 2. * 24. - 1., "the panel's width: {viewer:?}");
        assert!(f32::from(viewer.size.height) > 500., "and its height: {viewer:?}");
        assert!(rect(cx, super::A_ZOOM_FIT).is_some() && rect(cx, super::A_ZOOM_IN).is_some() && rect(cx, super::A_ZOOM_OUT).is_some());
        v.update(cx, |v, cx| assert!(v.zoom_key(1, cx)));
        assert!(v.read_with(cx, |v, _| v.zoom().scale > 1.));
        v.update(cx, |v, cx| assert!(v.zoom_key(0, cx)));
        assert_eq!(v.read_with(cx, |v, _| v.zoom()), crate::zoom::ImageZoom::default(), "Fit");
    }
}
