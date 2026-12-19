//! The banner on this Mac while it's controlled from another device (EXT-60), as the Mac app's ControlledBanner
//! (macos/MessageBoardMac/Views/ControlledBanner.swift). While a grant on this Mac holds (next_board::controlled, from
//! core's `pane.controlled`), a strip across the top of the screen with the menu bar, just under it, says "James is
//! controlling this Mac from James's iPad", over every app and on every Space. It doesn't take the keys: what you're
//! typing in keeps them, and a click on it leaves them there. Its Stop ends the grant at once, and core after
//! (`Board::stop_control`, ControlPane with no grant): the banner goes. Should core turn it down, the grant is back, and
//! so is the banner, saying why under its words, as Swift's does. The person's name isn't a link yet (Next has no
//! profiles).
//!
//! A child module of root.rs, so it reaches the window's own fields.

use gpui::{
    App, AppContext, Bounds, Context, DisplayId, FontWeight, IntoElement, ParentElement, Pixels, Render, Styled, WeakEntity,
    Window, WindowBackgroundAppearance, WindowBounds, WindowHandle, WindowKind, WindowOptions, div, point, prelude::*, px,
    rgb, size,
};
use next_board::controlled;
use next_ui::Rects;
use next_ui::a11y::{Fragment, Screen};
use next_ui::accesskit::{self, Node, NodeId, Role};
use next_ui::{arect, track};

use super::Root;

/// the banner's node ids: 64_000 to 64_099
pub const A_BANNER: u64 = 64_000;
pub const A_BANNER_WORDS: u64 = 64_001;
pub const A_BANNER_STOP: u64 = 64_002;
pub const A_BANNER_PROBLEM: u64 = 64_003;

/// what Stop says to VoiceOver (Swift's help)
pub const STOP_HELP: &str = "End the control at once";

/// the strip's colours, as the Mac app's: its orange, Stop's red on white
const ORANGE: u32 = 0xdb4d21;
const STOP_RED: u32 = 0xbf381a;
/// the words' size, the strip's height, and its width besides the words (padding, the sign, gaps, Stop)
const TEXT: f32 = 13.;
const HEIGHT: f32 = 42.;
const CHROME: f32 = 128.;

/// The strip in its own window.
pub struct Banner {
    /// "James is controlling this Mac from James's iPad", and "(and 1 more)" when there are more
    pub line: String,
    /// the pane whose grant Stop ends (the first grant's, whose words these are)
    pub pane: String,
    /// Stop turned down: why
    pub problem: Option<String>,
    root: WeakEntity<Root>,
    rects: Rects,
}

impl Banner {
    /// Stop: the window's own, after this event (the banner's window closes when the grant has gone).
    fn stop(&self, cx: &mut Context<Self>) {
        let (root, pane) = (self.root.clone(), self.pane.clone());
        cx.defer(move |cx| {
            let _ = root.update(cx, |r, cx| r.stop_banner(&pane, cx));
        });
    }
}

impl Root {
    /// The banner as this Mac's grants are now: shown, changed or gone. Called from `sync_board` on every poll, so a
    /// grant that runs out goes within half a second, without a word from core.
    pub(super) fn sync_banner(&mut self, cx: &mut Context<Self>) {
        let want = self.banner_want();
        let line = want.as_ref().map(|(l, _, _)| l.clone());
        if line == self.banner_line {
            // the same words: Stop's pane and its problem as they are now
            if let (Some(w), Some((_, pane, _))) = (self.banner, want) {
                let problem = self.banner_problem.clone();
                let _ = w.update(cx, |b, _, cx| {
                    if b.pane != pane || b.problem != problem {
                        (b.pane, b.problem) = (pane, problem);
                        cx.notify();
                    }
                });
            }
            return;
        }
        if let Some(w) = self.banner.take() {
            let _ = w.update(cx, |_, window, _| window.remove_window());
        }
        self.banner_line = line;
        let Some((line, pane, title)) = want else {
            // gone: what kept it is over
            self.banner_problem = None;
            return;
        };
        match open(line, pane, title, self.banner_problem.clone(), cx.entity().downgrade(), cx) {
            Ok(w) => self.banner = Some(w),
            Err(e) => self.status = format!("This Mac's banner: {e}"),
        }
    }

    /// The banner's line for this Mac's grants that hold now, the pane Stop ends, and the window's title (what's
    /// controlled: this Mac, or Pointman's browser); None: none, or no node set up here.
    fn banner_want(&self) -> Option<(String, String, String)> {
        let b = self.board.borrow();
        let all = b.controlled();
        let here = self.machine_here.as_deref()?;
        if all.is_empty() {
            return None;
        }
        // its id among the workspace's machines, should core name it so (it sends the name today)
        let id = b.nodes().iter().filter_map(|n| n.machine.as_option()).find(|m| m.name == here).map(|m| m.id.clone());
        let grants = all.here(Some(here), id.as_deref(), next_board::unix_now());
        let first = grants.first()?;
        let members = b.members();
        let name = controlled::member(first, &members).map(|m| m.name.clone()).filter(|n| !n.is_empty());
        Some((controlled::line(first, name.as_deref(), grants.len() - 1), first.pane.clone(), controlled::title(first)))
    }
}

/// Opens the banner's window: across the top of the screen with the menu bar, just under it, as wide as its words
/// need (at least 420, at most the screen less 40). A panel that doesn't activate the app or take the keys.
fn open(line: String, pane: String, title: String, problem: Option<String>, root: WeakEntity<Root>, cx: &mut App) -> Result<WindowHandle<Banner>, String> {
    let (bounds, display_id) = place(words_width(&line, cx), cx);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: None,
        focus: false,
        show: true,
        kind: WindowKind::PopUp,
        is_movable: false,
        is_resizable: false,
        is_minimizable: false,
        display_id,
        window_background: WindowBackgroundAppearance::Transparent,
        ..Default::default()
    };
    cx.open_window(options, move |window, cx| {
        #[cfg(target_os = "macos")]
        native::as_banner(window);
        let view = cx.new(|_| Banner { line, pane, problem, root, rects: Rects::default() });
        next_ui::a11y::attach(window, cx, &title);
        next_ui::a11y::add_screen(cx, &view);
        view
    })
    .map_err(|e| e.to_string())
}

/// Where the banner goes, on the screen with the menu bar (the primary display): centred, 8 pt under the menu bar.
fn place(words: f32, cx: &App) -> (Bounds<Pixels>, Option<DisplayId>) {
    let display = cx.primary_display();
    let full = display.as_ref().map(|d| d.bounds().size).unwrap_or(size(px(1440.), px(900.)));
    // the area under the menu bar: AppKit's visible frame where there is one, else under a menu bar of 25 pt
    #[cfg(target_os = "macos")]
    let (left, top, width) = native::visible_area().unwrap_or((0., 25., full.width.to_f64()));
    #[cfg(not(target_os = "macos"))]
    let (left, top, width) = (0., 25., full.width.to_f64());
    let w = (words + CHROME).max(420.).min(width as f32 - 40.);
    let origin = point(px(left as f32 + (width as f32 - w) / 2.), px(top as f32 + 8.));
    (Bounds { origin, size: size(px(w), px(HEIGHT)) }, display.map(|d| d.id()))
}

/// How wide the words are, in the banner's font: each character's advance, added up.
fn words_width(line: &str, cx: &App) -> f32 {
    let family = next_theme::palette(cx).font.family();
    let ts = cx.text_system();
    let font = ts.resolve_font(&gpui::Font { weight: FontWeight::SEMIBOLD, ..gpui::font(family) });
    line.chars().map(|c| ts.advance(font, px(TEXT), c).map(|s| f32::from(s.width)).unwrap_or(TEXT * 0.6)).sum()
}

impl Render for Banner {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        next_ui::forget(&self.rects, A_BANNER..A_BANNER + 100);
        next_ui::a11y::request(window, cx);
        let family = next_theme::palette(cx).font.family();
        let stop = div()
            .id("controlled-stop")
            .relative()
            .flex_none()
            .flex()
            .items_center()
            .h(px(26.))
            .px(px(12.))
            .rounded_full()
            .bg(rgb(0xffffff))
            .text_color(rgb(STOP_RED))
            .cursor_pointer()
            .child(track(&self.rects, A_BANNER_STOP))
            .child("Stop")
            .on_click(cx.listener(|b, _, _, cx| b.stop(cx)));
        div()
            .id("controlled-banner")
            .relative()
            .size_full()
            .flex()
            .items_center()
            .gap(px(12.))
            .pl(px(16.))
            .pr(px(8.))
            .rounded_full()
            .bg(rgb(ORANGE))
            .text_color(rgb(0xffffff))
            .font_family(family)
            .text_size(px(TEXT))
            .font_weight(FontWeight::SEMIBOLD)
            .child(track(&self.rects, A_BANNER))
            .child(div().flex_none().text_size(px(16.)).child("↖"))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .id("controlled-banner-words")
                            .relative()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(track(&self.rects, A_BANNER_WORDS))
                            .child(self.line.clone()),
                    )
                    .children(self.problem.clone().map(|why| {
                        div()
                            .relative()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(px(11.))
                            .font_weight(FontWeight::NORMAL)
                            .child(track(&self.rects, A_BANNER_PROBLEM))
                            .child(why)
                    })),
            )
            .child(stop)
    }
}

impl Screen for Banner {
    fn rects(&self) -> Rects {
        self.rects.clone()
    }

    /// A group with the words, why Stop was turned down if it was, and Stop; ids as the Mac app's, so a check finds
    /// either app's banner.
    fn fragment(&self, _cx: &App) -> Fragment {
        let rects = self.rects.borrow();
        let mut nodes = vec![];
        let mut kids = vec![];
        let mut words = Node::new(Role::Label);
        words.set_label(self.line.as_str());
        words.set_author_id("controlled-banner-words");
        if let Some(b) = rects.get(&A_BANNER_WORDS) {
            words.set_bounds(arect(*b));
        }
        nodes.push((NodeId(A_BANNER_WORDS), words));
        kids.push(NodeId(A_BANNER_WORDS));
        if let Some(why) = &self.problem {
            let mut n = Node::new(Role::Label);
            n.set_label(why.as_str());
            if let Some(b) = rects.get(&A_BANNER_PROBLEM) {
                n.set_bounds(arect(*b));
            }
            nodes.push((NodeId(A_BANNER_PROBLEM), n));
            kids.push(NodeId(A_BANNER_PROBLEM));
        }
        let mut stop = Node::new(Role::Button);
        stop.set_label("Stop");
        stop.set_description(STOP_HELP);
        stop.set_author_id("controlled-stop");
        stop.add_action(accesskit::Action::Click);
        if let Some(b) = rects.get(&A_BANNER_STOP) {
            stop.set_bounds(arect(*b));
        }
        nodes.push((NodeId(A_BANNER_STOP), stop));
        kids.push(NodeId(A_BANNER_STOP));
        let mut root = Node::new(Role::Group);
        root.set_label(self.line.as_str());
        root.set_author_id("controlled-banner");
        root.set_children(kids);
        if let Some(b) = rects.get(&A_BANNER) {
            root.set_bounds(arect(*b));
        }
        nodes.push((NodeId(A_BANNER), root));
        Fragment { root: NodeId(A_BANNER), nodes, focus: None }
    }

    /// A press on Stop ends the grant.
    fn act(&mut self, req: &accesskit::ActionRequest, cx: &mut Context<Self>) -> bool {
        if req.action == accesskit::Action::Click && req.target_node.0 == A_BANNER_STOP {
            self.stop(cx);
            return true;
        }
        false
    }
}

#[cfg(target_os = "macos")]
mod native {
    use gpui::Window;
    use objc2::MainThreadMarker;
    use objc2::rc::Retained;
    use objc2_app_kit::{NSPanel, NSScreen, NSStatusWindowLevel, NSView, NSWindowButton, NSWindowCollectionBehavior};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    /// The strip as the Mac app's panel is: at the status bar's level, on every Space and over a full-screen app, out
    /// of ⌘` and Mission Control, with no window buttons, and only key if something in it needs the keys (nothing
    /// does), so a click on it leaves them where you're typing.
    pub fn as_banner(window: &Window) {
        // only the app's own windows, on the main thread (a test's window has no NSWindow, as next-terminal's `native`)
        if MainThreadMarker::new().is_none() {
            return;
        }
        let Ok(h) = HasWindowHandle::window_handle(window) else { return };
        let RawWindowHandle::AppKit(a) = h.as_raw() else { return };
        // SAFETY: GPUI's window handle is its content NSView, alive as long as the window
        let Some(view) = (unsafe { Retained::retain(a.ns_view.as_ptr() as *mut NSView) }) else { return };
        let Some(w) = view.window() else { return };
        if let Some(panel) = w.downcast_ref::<NSPanel>() {
            panel.setBecomesKeyOnlyIfNeeded(true);
        }
        w.setLevel(NSStatusWindowLevel);
        w.setCollectionBehavior(
            NSWindowCollectionBehavior::CanJoinAllSpaces
                | NSWindowCollectionBehavior::Stationary
                | NSWindowCollectionBehavior::FullScreenAuxiliary
                | NSWindowCollectionBehavior::IgnoresCycle,
        );
        w.setHasShadow(true);
        for b in [NSWindowButton::CloseButton, NSWindowButton::MiniaturizeButton, NSWindowButton::ZoomButton] {
            if let Some(button) = w.standardWindowButton(b) {
                button.setHidden(true);
            }
        }
    }

    /// The screen with the menu bar, under it: (left, top, width), from that screen's top left, in points.
    pub fn visible_area() -> Option<(f64, f64, f64)> {
        let mtm = MainThreadMarker::new()?;
        let screen = NSScreen::screens(mtm).firstObject()?;
        let (frame, visible) = (screen.frame(), screen.visibleFrame());
        // AppKit's y goes up from the bottom; from the top, the menu bar is the gap between the two tops
        let top = (frame.origin.y + frame.size.height) - (visible.origin.y + visible.size.height);
        Some((visible.origin.x - frame.origin.x, top, visible.size.width))
    }
}
