//! A video pane's tile (docs/dev/video.md; Swift's Panes/PaneVideoView.swift): its newest picture on black, fitted,
//! and one line while there's no picture or no path. Drawn by GPUI, not an NSView, as Swift draws its frames itself:
//! so a menu or a sheet covers it, and it needs no native slot (slot.rs stays the page's).
//!
//! - Its own entity, so a new picture draws this view again, not every tile: a timer looks at the feed's count a
//!   little faster than the pane's rate and draws again when it's moved.
//! - Each picture is a RenderImage of its own; the one it replaces is dropped from GPUI's atlas at once, so a pane at
//!   15 a second doesn't fill it.
//! - Its width in pixels, and whether its tile is drawn, go to the feed as it changes (`VideoHint`): the node then
//!   sends it no wider than it's shown, and pauses it while it's out of sight (another tile zoomed, or closed).
//! - A pane with sound has a speaker button top right, on by default (Swift's `video-speaker`); while sound plays,
//!   pictures wait for their moment in it, so the view looks for one at each look of its timer (`pacing`).

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui::{Context, ImageSource, ObjectFit, RenderImage, Window, canvas, div, img, prelude::*, rgb};
use next_board::{VideoFeed, VideoHint, VideoPhase};
use next_theme::tokens::{Space, TypeStyle, Typed, pt};
use next_theme::palette;

/// how often it looks for a new picture: above any rate a pane sends at (cam's 15, a screen's 10)
const LOOK: Duration = Duration::from_millis(33);

pub struct VideoView {
    feed: Arc<dyn VideoFeed>,
    /// its machine's name, for what it says while there's no picture
    machine: String,
    shown: Option<Arc<RenderImage>>,
    /// the feed's count as last drawn
    seen: u64,
    /// its tile is drawn (PanesView says when it isn't)
    visible: bool,
    told: Rc<Cell<Option<VideoHint>>>,
    _look: gpui::Task<()>,
}

impl VideoView {
    pub fn new(feed: Arc<dyn VideoFeed>, machine: String, cx: &mut Context<Self>) -> VideoView {
        let look = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(LOOK).await;
                let Ok(()) = this.update(cx, |v, cx| {
                    if v.feed.version() != v.seen || v.feed.pacing() {
                        cx.notify();
                    }
                }) else {
                    break;
                };
            }
        });
        VideoView { feed, machine, shown: None, seen: u64::MAX, visible: true, told: Rc::default(), _look: look }
    }

    /// Its tile is drawn, or isn't (another zoomed, closed): out of sight, the node pauses it.
    pub fn set_visible(&mut self, visible: bool) {
        if self.visible != visible {
            self.visible = visible;
            if let Some(h) = self.told.get() {
                let h = VideoHint { visible, ..h };
                self.told.set(Some(h));
                self.feed.hint(h);
            }
        }
    }

    /// Whether its tile was drawn last frame.
    pub fn is_visible(&self) -> bool {
        self.visible
    }

    /// Whether a picture is drawn now.
    pub fn has_picture(&self) -> bool {
        self.shown.is_some()
    }

    /// What it says over the picture (Swift's `status`): how the path's going while there's none, nothing while
    /// pictures come.
    pub fn status(&self) -> Option<String> {
        let machine = &self.machine;
        match self.feed.phase() {
            VideoPhase::NoPath { machine } => Some(format!("No direct path to {machine} · trying again")),
            VideoPhase::Closed(why) => Some(why),
            VideoPhase::Opening | VideoPhase::Attaching if self.shown.is_none() => Some(format!("Connecting to {machine}…")),
            VideoPhase::Opening | VideoPhase::Attaching => Some("Reconnecting…".into()),
            VideoPhase::Live { .. } if self.shown.is_none() => Some("Waiting for the first frame…".into()),
            VideoPhase::Live { .. } => None,
        }
    }

    /// The newest picture, if one came since it last drew: the one it replaces leaves GPUI's atlas.
    fn take_picture(&mut self, window: &mut Window) {
        let v = self.feed.version();
        if v == self.seen && !self.feed.pacing() {
            return;
        }
        self.seen = v;
        let Some(p) = self.feed.take() else { return };
        let Some(buffer) = image::ImageBuffer::<image::Rgba<u8>, Vec<u8>>::from_raw(p.width, p.height, p.bgra) else { return };
        let made = Arc::new(RenderImage::new(vec![image::Frame::new(buffer)]));
        if let Some(old) = self.shown.replace(made) {
            let _ = window.drop_image(old);
        }
    }
}

impl Render for VideoView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.take_picture(window);
        let p = palette(cx).clone();
        let status = self.status();
        let pictured = self.shown.is_some();
        let (feed, told, visible) = (self.feed.clone(), self.told.clone(), self.visible);
        div()
            .id("video-pane")
            .relative()
            .size_full()
            .bg(rgb(0x000000))
            .overflow_hidden()
            // its width in pixels, as it's laid out, to the node
            .child(
                canvas(
                    |b, _, _| b,
                    move |b, _, window, _| {
                        let width = (f32::from(b.size.width) * window.scale_factor()).round().max(1.) as u32;
                        let h = VideoHint { width, visible };
                        if told.get() != Some(h) {
                            told.set(Some(h));
                            feed.hint(h);
                        }
                    },
                )
                .absolute()
                .size_full(),
            )
            .children(self.shown.clone().map(|i| img(ImageSource::Render(i)).size_full().object_fit(ObjectFit::Contain)))
            // the speaker, top right, when it has sound: off, the node stops its sound
            .children(self.feed.has_sound().then(|| {
                let on = self.feed.speaker();
                let feed = self.feed.clone();
                div()
                    .id("video-speaker")
                    .absolute()
                    .top(pt(Space::S))
                    .right(pt(Space::S))
                    .w(pt(34.))
                    .h(pt(30.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .bg(gpui::rgba(0x0000008c))
                    .cursor_pointer()
                    .child(next_theme::icon(if on { "speaker.wave.2.fill" } else { "speaker.slash.fill" }).size(TypeStyle::Callout.size()).color(gpui::rgb(0xffffff)))
                    .on_click(cx.listener(move |_, _, _, cx| {
                        feed.set_speaker(!on);
                        cx.notify();
                    }))
            }))
            .children(status.map(|words| {
                let line = div()
                    .id("video-status")
                    .px(pt(Space::M))
                    .py(pt(Space::XS))
                    .rounded_full()
                    .typed(TypeStyle::Callout, &p)
                    .text_color(gpui::rgba(0xffffffd9))
                    .when(pictured, |d| d.bg(gpui::rgba(0x0000008c)))
                    .child(words);
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .flex_col()
                    .items_center()
                    .when(pictured, |d| d.justify_end())
                    .when(!pictured, |d| d.justify_center())
                    .p(pt(Space::M))
                    .child(line)
            }))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use gpui::TestAppContext;
    use next_board::VideoPicture;

    use super::*;

    struct Fake {
        phase: Mutex<VideoPhase>,
        next: Mutex<Option<VideoPicture>>,
        version: Mutex<u64>,
        hints: Mutex<Vec<VideoHint>>,
    }

    impl VideoFeed for Fake {
        fn take(&self) -> Option<VideoPicture> {
            self.next.lock().unwrap().take()
        }
        fn phase(&self) -> VideoPhase {
            self.phase.lock().unwrap().clone()
        }
        fn version(&self) -> u64 {
            *self.version.lock().unwrap()
        }
        fn hint(&self, h: VideoHint) {
            self.hints.lock().unwrap().push(h);
        }
    }

    impl Fake {
        fn moved(&self) {
            *self.version.lock().unwrap() += 1;
        }
    }

    fn draw(v: &gpui::Entity<VideoView>, cx: &mut gpui::VisualTestContext) {
        let v = v.clone();
        cx.draw(gpui::point(gpui::px(0.), gpui::px(0.)), gpui::size(gpui::px(640.), gpui::px(360.)), move |_, _| div().size_full().child(v));
    }

    /// a few looks of its timer, then a frame drawn
    fn later(v: &gpui::Entity<VideoView>, cx: &mut gpui::VisualTestContext) {
        cx.executor().advance_clock(LOOK * 3);
        cx.run_until_parked();
        draw(v, cx);
    }

    #[gpui::test]
    fn it_says_how_its_path_is_going_until_a_picture_comes_then_draws_it_and_pauses_out_of_sight(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "night"));
        let fake = Arc::new(Fake { phase: Mutex::new(VideoPhase::Opening), next: Mutex::new(None), version: Mutex::new(0), hints: Mutex::new(vec![]) });
        let feed = fake.clone();
        let (view, cx) = cx.add_window_view(move |_, cx| VideoView::new(feed, "mac-m4".into(), cx));
        draw(&view, cx);
        view.read_with(cx, |v, _| assert_eq!(v.status().as_deref(), Some("Connecting to mac-m4…")));
        assert!(fake.hints.lock().unwrap().last().is_some_and(|h| h.visible && h.width > 0), "its width went to the node");
        *fake.phase.lock().unwrap() = VideoPhase::Live { path: "this Mac".into() };
        fake.moved();
        later(&view, cx);
        view.read_with(cx, |v, _| assert_eq!(v.status().as_deref(), Some("Waiting for the first frame…")));
        *fake.next.lock().unwrap() = Some(next_board::video_feed::test_card(64, 36));
        fake.moved();
        later(&view, cx);
        view.read_with(cx, |v, _| {
            assert!(v.has_picture(), "drawn");
            assert_eq!(v.status(), None, "nothing over it while pictures come");
        });
        *fake.phase.lock().unwrap() = VideoPhase::NoPath { machine: "mac-m4".into() };
        fake.moved();
        later(&view, cx);
        view.read_with(cx, |v, _| assert_eq!(v.status().as_deref(), Some("No direct path to mac-m4 · trying again")));
        view.update(cx, |v, _| v.set_visible(false));
        assert!(fake.hints.lock().unwrap().last().is_some_and(|h| !h.visible), "out of sight: the node pauses it");
    }
}
