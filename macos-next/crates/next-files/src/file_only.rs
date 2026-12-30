//! One file alone (VEL-86): a file panel beside the channel shows the file as Swift's file panel does (Navigator.open's
//! `.asset`, MB-737): its viewer filling the panel, with − Fit + floating at its bottom right, and no list, name,
//! buttons, versions or notes around it (those are the Files screen's).

use gpui::{AnyElement, Context, Window, div, prelude::*};
use next_ui::accesskit::{self, Action as A11yAction, Node, NodeId, Role};
use next_ui::arect;
use next_theme::tokens::{Fill, Space, TypeStyle, Typed, alpha, pt};
use next_theme::{icon, palette};
use next_ui::track;

use crate::{FilesView, OPENING};

/// the floating controls' nodes: zoom out, Fit, zoom in
pub const A_ZOOM_OUT: u64 = 183_000;
pub const A_ZOOM_FIT: u64 = 183_001;
pub const A_ZOOM_IN: u64 = 183_002;
/// the pins' eye after them (Swift's ZoomControls' eye): shows or hides the image's pins
pub const A_PINS_EYE: u64 = 183_003;

/// The least a file's name has beside its page's buttons (Share…, Delete…, More, its kind): narrower, the buttons go
/// under it, as a narrow panel needs.
pub const NAME_LEAST: f32 = 180.;

impl FilesView {
    /// The panel's page: the viewer, filling it, and its zoom controls over its bottom right (ZoomControls); "Opening…"
    /// until the file's there, and nothing once it's given up on it (VEL-121: the toast says why, with Retry).
    pub(crate) fn file_only_page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx).clone();
        let Some(f) = self.file.clone() else {
            let words = if self.open_lost() { "" } else { OPENING };
            return div().flex_1().flex().items_center().justify_center().text_color(p.dim).child(words).into_any_element();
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
            // VEL-165: each says its key in its help tag
            .child(
                button("files-zoom-out", A_ZOOM_OUT, glyph("minus.magnifyingglass"))
                    .tooltip(next_ui::tip(Self::zoom_help("Zoom Out", "view.zoom_out")))
                    .on_click(cx.listener(|v, _, _, cx| {
                        v.zoom_key(-1, cx);
                    })),
            )
            .child(
                button("files-zoom-fit", A_ZOOM_FIT, div().typed(TypeStyle::Callout, &p).font_weight(gpui::FontWeight::SEMIBOLD).child("Fit").into_any_element())
                    .tooltip(next_ui::tip(Self::zoom_help("Fit", "view.actual_size")))
                    .on_click(cx.listener(|v, _, _, cx| {
                        v.zoom_key(0, cx);
                    })),
            )
            .child(
                button("files-zoom-in", A_ZOOM_IN, glyph("plus.magnifyingglass"))
                    .tooltip(next_ui::tip(Self::zoom_help("Zoom In", "view.zoom_in")))
                    .on_click(cx.listener(|v, _, _, cx| {
                        v.zoom_key(1, cx);
                    })),
            )
            // the pins' eye, only while the version shown has pins
            .when(!self.pin_numbers().is_empty(), |d| {
                d.child(div().w(gpui::px(1.)).h(pt(18.)).bg(p.edge)).child(
                    button("files-pins-eye", A_PINS_EYE, glyph(if self.pins_hidden { "eye.slash" } else { "eye" }))
                        .tooltip(next_ui::tip(self.eye_help()))
                        .on_click(cx.listener(|v, _, _, cx| v.toggle_pins(cx))),
                )
            });
        // VEL-147: over a Mac view (a video, a PDF) the controls go under it. The view hides them while it shows, and
        // the frame held in its place while a menu covers it is drawn over them: the frame alone, as the view showed it.
        let (under, over) = if self.viewed.get() { (Some(controls), None) } else { (None, Some(controls)) };
        div()
            .relative()
            .flex_1()
            .size_full()
            .flex()
            .flex_col()
            .p(pt(Space::L))
            .children(under)
            .child(div().flex_1().min_h_0().flex().flex_col().child(viewer))
            .children(over)
            .into_any_element()
    }

    /// The eye: the image's pins hidden, or shown again.
    pub fn toggle_pins(&mut self, cx: &mut Context<Self>) {
        self.pins_hidden = !self.pins_hidden;
        cx.notify();
    }

    /// The eye's help tag: what it does, and its key (keys.toml's `files.toggle_pins`): "Hide Pins (P)".
    pub fn eye_help(&self) -> String {
        let what = if self.pins_hidden { "Show Pins" } else { "Hide Pins" };
        let keys = next_actions::Keys::builtin().keys("files.toggle_pins").iter().map(|k| k.symbol()).collect::<Vec<_>>().join(" or ");
        if keys.is_empty() { what.to_string() } else { format!("{what} ({keys})") }
    }

    /// A zoom button's help tag (VEL-165): what it does and its key, the View menu's action's first (keys.toml's view.*),
    /// its ⌘= said ⌘+ and its - said −, as every Mac app says them: "Zoom In (⌘+)".
    pub fn zoom_help(what: &str, action: &str) -> String {
        let key = next_actions::Keys::builtin().keys(action).first().map(|k| k.symbol().replace('=', "+").replace('-', "−"));
        match key {
            Some(k) => format!("{what} ({k})"),
            None => what.to_string(),
        }
    }

    /// Whether the eye has the pins hidden.
    pub fn pins_hidden(&self) -> bool {
        self.pins_hidden
    }

    /// The panel's buttons in the tree: − Fit + and the eye, each as drawn.
    pub(crate) fn file_only_nodes(&self, rects: &std::collections::HashMap<u64, gpui::Bounds<gpui::Pixels>>, nodes: &mut Vec<(NodeId, Node)>) -> Vec<NodeId> {
        if !self.file_only {
            return vec![];
        }
        let eye = if self.pins_hidden { "Show Pins" } else { "Hide Pins" };
        let mut out = vec![];
        for (id, label) in [(A_ZOOM_OUT, "Zoom Out"), (A_ZOOM_FIT, "Fit"), (A_ZOOM_IN, "Zoom In"), (A_PINS_EYE, eye)] {
            let Some(b) = rects.get(&id) else { continue };
            let mut n = Node::new(Role::Button);
            n.set_label(label);
            n.add_action(A11yAction::Click);
            n.set_bounds(arect(*b));
            nodes.push((NodeId(id), n));
            out.push(NodeId(id));
        }
        out
    }

    /// A click from the tree on one of the panel's buttons; None: not one of them.
    pub(crate) fn file_only_act(&mut self, req: &accesskit::ActionRequest, cx: &mut Context<Self>) -> Option<bool> {
        if !self.file_only || req.action != A11yAction::Click {
            return None;
        }
        match req.target_node.0 {
            A_ZOOM_OUT => Some(self.zoom_key(-1, cx)),
            A_ZOOM_FIT => Some(self.zoom_key(0, cx)),
            A_ZOOM_IN => Some(self.zoom_key(1, cx)),
            A_PINS_EYE => {
                self.toggle_pins(cx);
                Some(true)
            }
            _ => None,
        }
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
        let (host, cx) = cx.add_window_view(|_, cx| Host(crate::view(board, "ch_30002", cx)));
        let v = host.read_with(cx, |h, _| h.0.clone());
        v.update(cx, |v, cx| v.open_file("file_9001", None, cx));
        let rows = |cx: &mut gpui::VisualTestContext| {
            cx.update(|window, cx| window.draw(cx).clear());
            v.read_with(cx, |v, _| v.rects.borrow().keys().filter(|k| (crate::A_ROW..crate::A_ROW + crate::ROWS as u64).contains(k)).count())
        };
        assert!(rows(cx) > 0, "the Files screen lists the channel's files");
        v.update(cx, |v, cx| v.file_only(true, cx));
        assert_eq!(rows(cx), 0, "alone: no list");
        assert_eq!(v.read_with(cx, |v, _| v.file().map(|f| f.id.clone())).as_deref(), Some("file_9001"), "its file still open");
    }

    /// An image shared as it is (no kind but "other", its one original with role "file") is an image here too, as in its
    /// thread: − Fit + and the keys zoom it (VEL-235: it opened in Quick Look, where they did nothing).
    #[gpui::test]
    fn an_image_shared_as_it_is_zooms(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "day"));
        let board = next_board::fixture();
        let (host, cx) = cx.add_window_view(|_, cx| Host(crate::view(board, "ch_30002", cx)));
        let v = host.read_with(cx, |h, _| h.0.clone());
        v.update(cx, |v, cx| {
            v.file_only(true, cx);
            v.open_file("file_9001", None, cx);
            let f = v.file.as_mut().unwrap();
            f.kind = None;
            for r in f.versions.iter_mut().flat_map(|v| &mut v.renditions) {
                (r.role, r.width, r.height) = ("file".into(), None, None);
            }
        });
        cx.update(|window, cx| window.draw(cx).clear());
        v.update(cx, |v, cx| {
            assert!(v.image_bounds().is_some(), "drawn as an image");
            assert!(v.zoom_key(1, cx) && v.zoom().scale > 1.);
        });
    }

    /// MB-1239: a sound shared as it is opens in the player, not Quick Look: Space plays it, as a video, and its moment
    /// is kept for Copy Link.
    #[gpui::test]
    fn a_sound_shared_as_it_is_plays_in_the_player(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "day"));
        let board = next_board::fixture();
        let (host, cx) = cx.add_window_view(|_, cx| Host(crate::view(board, "ch_30002", cx)));
        let v = host.read_with(cx, |h, _| h.0.clone());
        v.update(cx, |v, cx| {
            v.file_only(true, cx);
            v.open_file("file_9002", None, cx);
            let f = v.file.as_mut().unwrap();
            f.kind = None;
            for r in f.versions.iter_mut().flat_map(|v| &mut v.renditions) {
                (r.role, r.mime) = ("file".into(), "audio/mpeg".into());
            }
        });
        cx.update(|window, cx| window.focus(&v.read(cx).focus));
        cx.update(|window, cx| window.draw(cx).clear());
        let hints = cx.update(|window, cx| v.read(cx).hints(window));
        assert_eq!(hints, [("Space", "play or pause"), ("Return", "player keys")]);
    }

    /// In a panel the file is its viewer alone, filling the panel's width: no name, no buttons, no versions; − Fit +
    /// float over it, and Fit puts the zoom back.
    #[gpui::test]
    fn a_file_alone_is_its_viewer_with_its_zoom_over_it(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "day"));
        let board = next_board::fixture();
        let (host, cx) = cx.add_window_view(|_, cx| Host(crate::view(board, "ch_30002", cx)));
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
        // render.jpg's newest version has pins: the eye is there, from the tree too, and hides them
        assert!(rect(cx, super::A_PINS_EYE).is_some(), "the pins' eye");
        let press = |id: u64| next_ui::accesskit::ActionRequest {
            action: next_ui::accesskit::Action::Click,
            target_tree: next_ui::accesskit::TreeId::ROOT,
            target_node: next_ui::accesskit::NodeId(id),
            data: None,
        };
        let pins_drawn = |cx: &mut gpui::VisualTestContext| {
            cx.update(|window, cx| window.draw(cx).clear());
            v.read_with(cx, |v, _| v.pin_numbers().len())
        };
        let before = pins_drawn(cx);
        assert!(before > 0);
        use next_ui::a11y::Screen as _;
        v.update(cx, |v, cx| assert!(v.act(&press(super::A_PINS_EYE), cx)));
        assert!(v.read_with(cx, |v, _| v.pins_hidden()));
        v.update(cx, |v, cx| assert!(v.act(&press(super::A_PINS_EYE), cx)));
        assert!(!v.read_with(cx, |v, _| v.pins_hidden()), "and shows them again");
        // its key, keys.toml's files.toggle_pins, and its help tag names it
        v.update(cx, |v, cx| assert!(v.run("files.toggle_pins", cx)));
        assert!(v.read_with(cx, |v, _| v.pins_hidden()), "P hides them");
        assert_eq!(v.read_with(cx, |v, _| v.eye_help()), "Show Pins (P)");
        // VEL-165: − Fit + say their keys, as the View menu does
        assert_eq!(FilesView::zoom_help("Zoom Out", "view.zoom_out"), "Zoom Out (⌘−)");
        assert_eq!(FilesView::zoom_help("Fit", "view.actual_size"), "Fit (⌘0)");
        assert_eq!(FilesView::zoom_help("Zoom In", "view.zoom_in"), "Zoom In (⌘+)");
        assert_eq!(pins_drawn(cx), before);
    }
}
