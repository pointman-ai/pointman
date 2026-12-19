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
use std::time::{Duration, Instant};

use gpui::{
    Bounds, Context, FocusHandle, ImageSource, Keystroke, Modifiers, MouseButton, ObjectFit, Pixels, RenderImage,
    ScrollDelta, Window, canvas, div, img, prelude::*, px, rgb,
};
use next_board::pane_control::{Button, EscapeTwice, Pacer, Phase, controllable, mods};
use next_board::{PaneControl, RemoteEvent, SharedBoard, VideoFeed, VideoHint, VideoPhase, unix_now};

use crate::control::{self, Held};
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
    // dd-panes (VEL-103)
    /// the picture's size in pixels, as last taken
    picture: Option<(u32, u32)>,
    /// where it was last drawn, in the window: a point over it lands on the picture by this
    area: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// a screen pane's Control, when its switch shows (control.rs)
    remote: Option<Remote>,
    /// EXT-219: a browser sign-in's words for when its `opened` comes without `control`: it's in a visible window
    window: Option<String>,
}

/// A screen pane's Control from this view (Swift's RemoteCaptureView): the board it asks, its pane, and what the
/// surface keeps between events. While control is on and its surface has the focus, the window's key monitor hands it
/// every key (root.rs), so no menu or panel key takes one; the Control key and Esc twice give them back.
pub struct Remote {
    board: SharedBoard,
    pane: String,
    /// its extension's id: the screen's can always be controlled, another's once its feed says so
    ext: String,
    pacer: Pacer,
    escape: EscapeTwice,
    held: Held,
    /// a ⌘V turned into text: its V's up stays here
    pasted: bool,
    /// the modifiers as last sent, so one pressed on its own goes as its key
    mods_now: Modifiers,
    /// the surface's own focus: while control is on and it has it, the keys are the Mac's
    focus: FocusHandle,
    /// when control last came on here (the hint shows for `HINT_FOR`)
    on_since: Option<Instant>,
    /// the clock the pacer counts from
    start: Instant,
    /// the control as last drawn, so a change the node makes draws again
    drawn: PaneControl,
    /// a test's stand-in for this Mac's pasteboard
    pasteboard: Option<Box<dyn Fn() -> Option<String>>>,
    /// asked for with no window at hand (VoiceOver's press): the surface takes the focus when it next draws
    focus_wanted: bool,
    /// how to give the keys back, as the hint says it
    hint: String,
}

/// how long how to give the keys back shows after control starts (Swift's `hintFor`)
const HINT_FOR: Duration = Duration::from_secs(5);

impl VideoView {
    pub fn new(feed: Arc<dyn VideoFeed>, machine: String, cx: &mut Context<Self>) -> VideoView {
        let look = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(LOOK).await;
                let Ok(()) = this.update(cx, |v, cx| {
                    // (the pacer's turn comes whether or not a picture did)
                    let control_moved = v.remote_tick();
                    if v.feed.version() != v.seen || v.feed.pacing() || control_moved {
                        cx.notify();
                    }
                }) else {
                    break;
                };
            }
        });
        VideoView {
            feed,
            machine,
            shown: None,
            seen: u64::MAX,
            visible: true,
            told: Rc::default(),
            _look: look,
            picture: None,
            area: Rc::default(),
            remote: None,
            window: None,
        }
    }

    /// EXT-219: a browser sign-in pane. Opened without `control`, its extension signs the person in in a visible
    /// Chrome window on its machine, so it says `words` in place of video (and no Control switch shows).
    pub fn sign_in(mut self, words: String) -> VideoView {
        self.window = Some(words);
        self
    }

    /// Its sign-in is in a visible window: opened (not still opening, nor closed) without `control`.
    pub fn in_window(&self) -> bool {
        self.window.is_some()
            && !self.feed.controllable()
            && !matches!(self.feed.phase(), VideoPhase::Opening | VideoPhase::Closed(_))
    }

    // ---- dd-panes (VEL-103): a screen pane's Control

    /// Its pane can be controlled from here once it says so: the switch shows then (the tile's strip draws it: lib.rs).
    pub fn with_control(mut self, board: SharedBoard, pane: String, ext: String, cx: &mut Context<Self>) -> VideoView {
        let drawn = board.borrow().pane_control(&pane);
        let hint = control::hint(&self.machine, &next_actions::Keys::builtin().label("screen.control"));
        self.remote = Some(Remote {
            board,
            pane,
            ext,
            pacer: Pacer::default(),
            escape: EscapeTwice::default(),
            held: Held::default(),
            pasted: false,
            mods_now: Modifiers::default(),
            focus: cx.focus_handle(),
            on_since: None,
            start: Instant::now(),
            drawn,
            pasteboard: None,
            focus_wanted: false,
            hint,
        });
        self
    }

    /// its machine's name, as it says it
    pub fn machine(&self) -> &str {
        &self.machine
    }

    /// A test's text for ⌘V, in place of this Mac's pasteboard.
    pub fn set_pasteboard(&mut self, text: impl Fn() -> Option<String> + 'static) {
        if let Some(r) = &mut self.remote {
            r.pasteboard = Some(Box::new(text));
        }
    }

    /// Its pane's control now (None: it can't be controlled from here).
    pub fn control(&self) -> Option<PaneControl> {
        let r = self.remote.as_ref()?;
        controllable(&r.ext, true, self.feed.controllable()).then(|| r.board.borrow().pane_control(&r.pane))
    }

    /// The switch: (on, waiting for the node, can be pressed). Off and pressable while its picture's path is live.
    pub fn switch_state(&self) -> Option<(bool, bool, bool)> {
        let c = self.control()?;
        let (on, asking) = (c.on(unix_now()), c.asking(unix_now()));
        let live = matches!(self.feed.phase(), VideoPhase::Live { .. });
        Some((on, asking, live || on || asking))
    }

    /// Control is on and its surface has the keys: every key is the Mac's.
    pub fn controlling(&self, window: &Window) -> bool {
        self.remote.as_ref().is_some_and(|r| r.focus.is_focused(window)) && self.control().is_some_and(|c| c.on(unix_now()))
    }

    /// The switch pressed (or ⌃⌘R): on asks the Mac for an hour and gives the surface the keys; on, or asked, gives
    /// them back.
    pub fn toggle_control(&mut self, window: Option<&mut Window>, cx: &mut Context<Self>) {
        let Some(c) = self.control() else { return };
        if c.on(unix_now()) || c.asking(unix_now()) {
            self.give_back(window, cx);
            return;
        }
        let Some(r) = &mut self.remote else { return };
        let asked = r.board.borrow_mut().set_pane_control(&r.pane, true);
        if asked.is_ok() {
            match window {
                Some(window) => window.focus(&r.focus),
                None => r.focus_wanted = true,
            }
        }
        cx.notify();
    }

    /// The keys given back (the switch, the Control key, Esc twice): what's held lets go, what waited goes, and the
    /// switch is off here at once, before core hears it.
    pub fn give_back(&mut self, window: Option<&mut Window>, cx: &mut Context<Self>) {
        let Some(r) = &mut self.remote else { return };
        let mut out = r.pacer.flush(r.start.elapsed().as_secs_f64());
        out.extend(r.held.let_go());
        r.pacer.drop_waiting();
        r.pasted = false;
        r.mods_now = Modifiers::default();
        r.on_since = None;
        r.focus_wanted = false;
        {
            let mut b = r.board.borrow_mut();
            for e in out {
                let _ = b.pane_remote(&r.pane, e);
            }
            let _ = b.set_pane_control(&r.pane, false);
        }
        if let Some(window) = window
            && r.focus.is_focused(window)
        {
            window.blur();
        }
        cx.notify();
    }

    /// Each look of its timer: what the pacer let wait goes once its turn comes; true when it should draw again (the
    /// node's word moved the switch, or the hint's time is up).
    fn remote_tick(&mut self) -> bool {
        let Some(r) = &mut self.remote else { return false };
        let due = r.pacer.due(r.start.elapsed().as_secs_f64());
        if !due.is_empty() {
            let mut b = r.board.borrow_mut();
            for e in due {
                let _ = b.pane_remote(&r.pane, e);
            }
        }
        let now = r.board.borrow().pane_control(&r.pane);
        let moved = now != r.drawn;
        let hint_over = r.on_since.is_some_and(|t| t.elapsed() >= HINT_FOR && t.elapsed() < HINT_FOR + LOOK * 2);
        moved || hint_over
    }

    /// One input to the Mac, paced: moves and scrolls at most 30 a second.
    fn send(&mut self, e: RemoteEvent) {
        let Some(r) = &mut self.remote else { return };
        let out = r.pacer.take(e, r.start.elapsed().as_secs_f64());
        let mut b = r.board.borrow_mut();
        for e in out {
            let _ = b.pane_remote(&r.pane, e);
        }
    }

    /// A point in the window as x and y from 0 to 1 of the picture (None in the black beside it, unless clamped).
    fn spot(&self, at: gpui::Point<Pixels>, clamped: bool) -> Option<(f64, f64)> {
        let b = self.area.get()?;
        let (w, h) = self.picture?;
        let p = (f32::from(at.x - b.origin.x), f32::from(at.y - b.origin.y));
        control::point(p, (f32::from(b.size.width), f32::from(b.size.height)), (w as f32, h as f32), clamped)
    }

    fn names(m: &Modifiers) -> Vec<&'static str> {
        mods(m.platform, m.alt, m.control, m.shift)
    }

    /// A key down while it has the keys (root.rs hands it every one): Esc twice gives them back (the first still goes),
    /// ⌘V pastes this Mac's text there, anything else goes as its macOS code with what it types.
    pub fn remote_key(&mut self, ks: &Keystroke, window: &mut Window, cx: &mut Context<Self>) {
        let Some(r) = &mut self.remote else { return };
        let m = ks.modifiers;
        if ks.key == "escape" {
            if r.escape.press(r.start.elapsed().as_secs_f64()) {
                self.give_back(Some(window), cx);
                return;
            }
        } else {
            r.escape.other();
        }
        if ks.key == "v" && m.platform && !m.alt && !m.control {
            let text = match &r.pasteboard {
                Some(f) => f(),
                None => cx.read_from_clipboard().and_then(|c| c.text()),
            };
            if let Some(text) = text.filter(|t| !t.is_empty()) {
                r.pasted = true;
                self.send(RemoteEvent::Text(text));
                return;
            }
        }
        let Some((code, shifted)) = control::mac_code(&ks.key) else { return };
        r.held.key(code, true);
        let mut names = Self::names(&m);
        if shifted && !m.shift {
            names = mods(m.platform, m.alt, m.control, true);
        }
        let chars = ks.key_char.clone().unwrap_or_default();
        self.send(RemoteEvent::Key { code, chars, mods: names, down: true });
    }

    fn remote_key_up(&mut self, ks: &Keystroke) {
        let Some(r) = &mut self.remote else { return };
        let Some((code, shifted)) = control::mac_code(&ks.key) else { return };
        if code == control::V && r.pasted {
            r.pasted = false;
            return;
        }
        if !r.held.holds_key(code) {
            return;
        }
        r.held.key(code, false);
        let m = ks.modifiers;
        let names = mods(m.platform, m.alt, m.control, m.shift || shifted);
        self.send(RemoteEvent::Key { code, chars: String::new(), mods: names, down: false });
    }

    /// A modifier pressed or let go on its own goes as its key, so a ⇧-click or a ⌘-drag holds it on the Mac too.
    fn remote_mods(&mut self, now: Modifiers) {
        let Some(r) = &mut self.remote else { return };
        let was = r.mods_now;
        r.mods_now = now;
        let names = Self::names(&now);
        let mut out = vec![];
        for (before, after, code) in [
            (was.platform, now.platform, control::CMD),
            (was.shift, now.shift, control::SHIFT),
            (was.alt, now.alt, control::OPT),
            (was.control, now.control, control::CTRL),
        ] {
            if before != after {
                r.held.key(code, after);
                out.push(RemoteEvent::Key { code, chars: String::new(), mods: names.clone(), down: after });
            }
        }
        for e in out {
            self.send(e);
        }
    }

    fn remote_press(&mut self, at: gpui::Point<Pixels>, button: Button, clicks: usize, m: &Modifiers, window: &mut Window) {
        let Some(r) = &self.remote else { return };
        // a click on the picture brings the keys back to it
        window.focus(&r.focus);
        let Some((x, y)) = self.spot(at, false) else { return };
        if let Some(r) = &mut self.remote {
            r.held.press(button, (x, y));
        }
        let clicks = u32::try_from(clicks).unwrap_or(1);
        self.send(RemoteEvent::Pointer { x, y, phase: Phase::Down, button, clicks, mods: Self::names(m) });
    }

    fn remote_release(&mut self, at: gpui::Point<Pixels>, clicks: usize, m: &Modifiers) {
        let Some((button, last)) = self.remote.as_ref().and_then(|r| r.held.button()) else { return };
        let (x, y) = self.spot(at, true).unwrap_or(last);
        if let Some(r) = &mut self.remote {
            r.held.release();
        }
        let clicks = u32::try_from(clicks).unwrap_or(1);
        self.send(RemoteEvent::Pointer { x, y, phase: Phase::Up, button, clicks, mods: Self::names(m) });
    }

    fn remote_move(&mut self, at: gpui::Point<Pixels>) {
        let held = self.remote.as_ref().and_then(|r| r.held.button());
        let spot = self.spot(at, held.is_some());
        let Some((x, y)) = spot else { return };
        if let (Some((button, _)), Some(r)) = (held, &mut self.remote) {
            r.held.press(button, (x, y));
        }
        self.send(RemoteEvent::Pointer { x, y, phase: Phase::Move, button: Button::Left, clicks: 0, mods: vec![] });
    }

    fn remote_scroll(&mut self, at: gpui::Point<Pixels>, delta: ScrollDelta) {
        let Some((x, y)) = self.spot(at, false) else { return };
        let (Some(b), Some((w, h))) = (self.area.get(), self.picture) else { return };
        // a wheel's lines, as about 10 points each (Swift's)
        let (dx, dy) = match delta {
            ScrollDelta::Pixels(p) => (f32::from(p.x), f32::from(p.y)),
            ScrollDelta::Lines(l) => (l.x * 10., l.y * 10.),
        };
        let size = (f32::from(b.size.width), f32::from(b.size.height));
        let pic = (w as f32, h as f32);
        let (dx, dy) = (control::pixels(dx, size, pic), control::pixels(dy, size, pic));
        self.send(RemoteEvent::Scroll { dx, dy, x, y });
    }

    /// What it says over the picture about control: why it's off, or for a moment after it starts, how to give the keys
    /// back.
    pub fn control_line(&self) -> Option<String> {
        let r = self.remote.as_ref()?;
        let c = self.control()?;
        if let Some(why) = c.problem(unix_now()) {
            return Some(why);
        }
        let hinting = c.on(unix_now()) && r.on_since.is_some_and(|t| t.elapsed() < HINT_FOR);
        hinting.then(|| r.hint.clone())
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

    /// Whether it was last drawn narrower than `control::NARROW`: its tile's strip has no room for the switch.
    pub fn narrow(&self) -> bool {
        self.area.get().is_some_and(|b| control::narrow(f32::from(b.size.width)))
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
        if self.in_window() {
            return self.window.clone();
        }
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
        self.picture = Some((p.width, p.height));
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
        // dd-panes (VEL-103): control, as drawn now
        let control = self.control();
        let on = control.as_ref().is_some_and(|c| c.on(unix_now()));
        if let Some(r) = &mut self.remote {
            if on && r.on_since.is_none() {
                r.on_since = Some(Instant::now());
            } else if !on {
                r.on_since = None;
            }
            if let Some(c) = &control {
                r.drawn = c.clone();
            }
            if std::mem::take(&mut r.focus_wanted) {
                window.focus(&r.focus);
            }
        }
        let control_line = self.control_line();
        let area = self.area.clone();
        let ring = match (on, self.area.get(), self.picture) {
            (true, Some(b), Some((w, h))) => {
                Some(control::picture_rect((f32::from(b.size.width), f32::from(b.size.height)), (w as f32, h as f32)))
            }
            _ => None,
        };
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
                        // become narrow, or no longer: the tile's strip draws again, with the switch in it or not
                        let narrow = |b: Bounds<Pixels>| control::narrow(f32::from(b.size.width));
                        if area.get().is_some_and(narrow) != narrow(b) {
                            window.request_animation_frame();
                        }
                        area.set(Some(b));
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
            // dd-panes (VEL-103): while control is on, a ring round the picture and a surface over it that takes the
            // pointer, the scroll and the keys' ups (their downs come from the window's key monitor: root.rs)
            .children(ring.map(|(x, y, w, h)| {
                div()
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(w))
                    .h(px(h))
                    .border_2()
                    .border_color(p.accent)
            }))
            .children(self.remote.as_ref().filter(|_| on).map(|r| {
                div()
                    .id("pane-control-surface")
                    .absolute()
                    .inset_0()
                    .track_focus(&r.focus)
                    .cursor_default()
                    .on_mouse_down(MouseButton::Left, cx.listener(|v, e: &gpui::MouseDownEvent, window, cx| {
                        v.remote_press(e.position, Button::Left, e.click_count, &e.modifiers, window);
                        cx.stop_propagation();
                    }))
                    .on_mouse_down(MouseButton::Right, cx.listener(|v, e: &gpui::MouseDownEvent, window, cx| {
                        v.remote_press(e.position, Button::Right, e.click_count, &e.modifiers, window);
                        cx.stop_propagation();
                    }))
                    .on_mouse_up(MouseButton::Left, cx.listener(|v, e: &gpui::MouseUpEvent, _, _| {
                        v.remote_release(e.position, e.click_count, &e.modifiers);
                    }))
                    .on_mouse_up(MouseButton::Right, cx.listener(|v, e: &gpui::MouseUpEvent, _, _| {
                        v.remote_release(e.position, e.click_count, &e.modifiers);
                    }))
                    .on_mouse_move(cx.listener(|v, e: &gpui::MouseMoveEvent, _, _| v.remote_move(e.position)))
                    .on_scroll_wheel(cx.listener(|v, e: &gpui::ScrollWheelEvent, _, cx| {
                        v.remote_scroll(e.position, e.delta);
                        cx.stop_propagation();
                    }))
                    .on_key_up(cx.listener(|v, e: &gpui::KeyUpEvent, _, _| v.remote_key_up(&e.keystroke)))
                    .on_modifiers_changed(cx.listener(|v, e: &gpui::ModifiersChangedEvent, _, _| v.remote_mods(e.modifiers)))
            }))
            .children(control_line.map(|words| {
                div().absolute().inset_0().flex().flex_col().items_center().justify_end().p(pt(Space::M)).child(
                    div()
                        .id("pane-control-line")
                        .px(pt(Space::M))
                        .py(pt(Space::XS))
                        .rounded_full()
                        .bg(gpui::rgba(0x000000a6))
                        .typed(TypeStyle::Callout, &p)
                        .text_color(gpui::rgba(0xffffffe6))
                        // wrapped in a narrow tile, its lines centred (Swift's multilineTextAlignment(.center))
                        .text_center()
                        .child(words),
                )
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

    /// EXT-219: an extension's video pane offers Control once its feed says it can (`opened`'s `control`); the
    /// screen's always; any other, never.
    #[gpui::test]
    fn only_a_pane_that_says_so_or_the_screens_offers_control(cx: &mut TestAppContext) {
        use std::cell::RefCell;
        struct Flagged(Arc<dyn VideoFeed>, bool);
        impl VideoFeed for Flagged {
            fn take(&self) -> Option<VideoPicture> {
                self.0.take()
            }
            fn phase(&self) -> VideoPhase {
                self.0.phase()
            }
            fn version(&self) -> u64 {
                self.0.version()
            }
            fn hint(&self, h: VideoHint) {
                self.0.hint(h)
            }
            fn controllable(&self) -> bool {
                self.1
            }
        }
        cx.update(|cx| next_theme::install(cx, "night"));
        for (ext, flag, offered) in [("browser", false, false), ("browser", true, true), ("screen", false, true)] {
            let board: SharedBoard = Rc::new(RefCell::new(next_board::FixtureBoard::new()));
            let feed: Arc<dyn VideoFeed> = Arc::new(Flagged(next_board::video_feed::still(), flag));
            let (view, cx) = cx.add_window_view(move |_, cx| {
                VideoView::new(feed, "mac-m4".into(), cx).with_control(board, "pane_8".into(), ext.into(), cx)
            });
            draw(&view, cx);
            view.read_with(cx, |v, _| assert_eq!(v.switch_state().is_some(), offered, "{ext}, control {flag}"));
        }
    }

    /// EXT-219: a browser sign-in opened without `control` is in a visible window on its machine: it says so in place
    /// of video, with no Control switch. Still opening, it says it's connecting; with `control` (an older extension,
    /// or a headed start that failed), it's today's video and Control.
    #[gpui::test]
    fn a_sign_in_in_a_window_says_so_in_place_of_video_and_control(cx: &mut TestAppContext) {
        use std::cell::RefCell;
        struct Flagged(Arc<Fake>, bool);
        impl VideoFeed for Flagged {
            fn take(&self) -> Option<VideoPicture> {
                self.0.take()
            }
            fn phase(&self) -> VideoPhase {
                self.0.phase()
            }
            fn version(&self) -> u64 {
                self.0.version()
            }
            fn hint(&self, h: VideoHint) {
                self.0.hint(h)
            }
            fn controllable(&self) -> bool {
                self.1
            }
        }
        cx.update(|cx| next_theme::install(cx, "night"));
        let words = next_board::agents_writes::in_window("mac-m4", true);
        for flag in [false, true] {
            let fake = Arc::new(Fake { phase: Mutex::new(VideoPhase::Opening), next: Mutex::new(None), version: Mutex::new(0), hints: Mutex::new(vec![]) });
            let board: SharedBoard = Rc::new(RefCell::new(next_board::FixtureBoard::new()));
            let feed: Arc<dyn VideoFeed> = Arc::new(Flagged(fake.clone(), flag));
            let w = words.clone();
            let (view, cx) = cx.add_window_view(move |_, cx| {
                VideoView::new(feed, "mac-m4".into(), cx).sign_in(w).with_control(board, "pane_8".into(), "browser".into(), cx)
            });
            draw(&view, cx);
            view.read_with(cx, |v, _| assert_eq!(v.status().as_deref(), Some("Connecting to mac-m4…"), "control {flag}: not opened yet"));
            *fake.phase.lock().unwrap() = VideoPhase::Attaching;
            fake.moved();
            later(&view, cx);
            view.read_with(cx, |v, _| {
                assert_eq!(v.in_window(), !flag, "control {flag}");
                assert_eq!(v.switch_state().is_some(), flag, "control {flag}: a switch only with control");
                if flag {
                    assert_eq!(v.status().as_deref(), Some("Connecting to mac-m4…"), "today's video");
                } else {
                    assert_eq!(v.status().as_deref(), Some("Sign in in the Chrome window on this Mac"));
                }
            });
            *fake.phase.lock().unwrap() = VideoPhase::Closed("Signed in".into());
            fake.moved();
            later(&view, cx);
            view.read_with(cx, |v, _| assert_eq!(v.status().as_deref(), Some("Signed in"), "closed says why"));
        }
    }

    /// dd-panes (VEL-103): a screen pane's Control. On, the surface has the keys; a click lands where it is on the
    /// picture (0–1 of it); Esc twice lets go of what's held (the button, then the Esc) and gives the keys back.
    #[gpui::test]
    fn control_sends_where_the_pointer_is_on_the_picture_and_esc_twice_gives_it_back(cx: &mut TestAppContext) {
        use std::cell::RefCell;
        cx.update(|cx| next_theme::install(cx, "night"));
        let fixture = Rc::new(RefCell::new(next_board::FixtureBoard::new()));
        fixture.borrow_mut().screen.shown = true;
        let board: SharedBoard = fixture.clone();
        let feed: Arc<dyn VideoFeed> = next_board::video_feed::still();
        let (view, cx) =
            cx.add_window_view(move |_, cx| VideoView::new(feed, "mac-m4".into(), cx).with_control(board, "pane_8".into(), "screen".into(), cx));
        draw(&view, cx);
        view.read_with(cx, |v, _| assert_eq!(v.switch_state(), Some((false, false, true)), "off, and pressable: its path is live"));
        view.update_in(cx, |v, window, cx| v.toggle_control(Some(window), cx));
        draw(&view, cx);
        view.update_in(cx, |v, window, _| {
            assert!(v.controlling(window), "on, and the surface has the keys");
            assert!(v.control_line().is_some_and(|l| l.starts_with("Controlling mac-m4 · ")), "how to give them back");
            // A press maps by the area the picture was last drawn in, not by draw()'s 640 × 360: the window is the
            // test display's 1920 × 1080, and its own frame after draw() lays the view out at that size. The
            // stream is 640 × 360 too, so an area of another width also shows the press isn't divided by the
            // stream's size. Both are 16:9, so the picture fills the area: a quarter across, three quarters down.
            let b = v.area.get().expect("drawn");
            let (w, h) = (f32::from(b.size.width), f32::from(b.size.height));
            assert_ne!(w, 640., "the area isn't the stream's width, so the two can't be mixed up here");
            let at = gpui::point(b.origin.x + px(w * 0.25), b.origin.y + px(h * 0.75));
            v.remote_press(at, Button::Left, 1, &Modifiers::default(), window);
        });
        let sent = || fixture.borrow().screen.sent.iter().map(|(_, e)| e.clone()).collect::<Vec<_>>();
        assert_eq!(
            sent().last(),
            Some(&RemoteEvent::Pointer { x: 0.25, y: 0.75, phase: Phase::Down, button: Button::Left, clicks: 1, mods: vec![] })
        );
        view.update_in(cx, |v, window, cx| {
            v.remote_key(&Keystroke::parse("escape").unwrap(), window, cx);
            v.remote_key(&Keystroke::parse("escape").unwrap(), window, cx);
            assert!(!v.controlling(window), "given back");
        });
        assert!(!fixture.borrow().screen.control("pane_8").on(unix_now()), "the switch is off");
        let tail: Vec<RemoteEvent> = sent().into_iter().skip(1).collect();
        assert!(matches!(tail[0], RemoteEvent::Key { code: control::ESCAPE, down: true, .. }), "the first Esc went: {tail:?}");
        assert!(matches!(tail[1], RemoteEvent::Pointer { phase: Phase::Up, .. }), "then the button let go: {tail:?}");
        assert!(matches!(tail[2], RemoteEvent::Key { code: control::ESCAPE, down: false, .. }), "and the Esc: {tail:?}");
        assert_eq!(tail.len(), 3, "and the second Esc stayed here: {tail:?}");
    }

    /// EXT-219: a real click in the window, not a call to remote_press: with control on, the press and its release over
    /// the picture go to the Mac. The screen's pane, and the bug's own: a browser sign-in pane opened with `control`.
    #[gpui::test]
    fn a_click_in_the_window_goes_to_the_mac_while_control_is_on(cx: &mut TestAppContext) {
        use std::cell::RefCell;
        struct Controllable(Arc<dyn VideoFeed>);
        impl VideoFeed for Controllable {
            fn take(&self) -> Option<VideoPicture> {
                self.0.take()
            }
            fn phase(&self) -> VideoPhase {
                self.0.phase()
            }
            fn version(&self) -> u64 {
                self.0.version()
            }
            fn hint(&self, h: VideoHint) {
                self.0.hint(h)
            }
            fn controllable(&self) -> bool {
                true
            }
        }
        cx.update(|cx| next_theme::install(cx, "night"));
        for ext in ["screen", "browser"] {
            let fixture = Rc::new(RefCell::new(next_board::FixtureBoard::new()));
            fixture.borrow_mut().screen.shown = true;
            let board: SharedBoard = fixture.clone();
            let feed: Arc<dyn VideoFeed> = match ext {
                "browser" => Arc::new(Controllable(next_board::video_feed::still())),
                _ => next_board::video_feed::still(),
            };
            let (view, cx) = cx.add_window_view(move |_, cx| {
                let v = VideoView::new(feed, "mac-m4".into(), cx);
                // the sign-in pane as lib.rs builds it: its words for a window, unused since `opened` said `control`
                let v = if ext == "browser" { v.sign_in(next_board::agents_writes::in_window("mac-m4", true)) } else { v };
                v.with_control(board, "pane_8".into(), ext.into(), cx)
            });
            draw(&view, cx);
            view.read_with(cx, |v, _| assert!(!v.in_window(), "{ext}: video, not the window's words"));
            view.update_in(cx, |v, window, cx| v.toggle_control(Some(window), cx));
            draw(&view, cx);
            cx.run_until_parked();
            view.read_with(cx, |v, _| assert_eq!(v.switch_state().map(|s| s.0), Some(true), "{ext}: control on"));
            let at = view.read_with(cx, |v, _| {
                let b = v.area.get().expect("drawn");
                gpui::point(b.origin.x + b.size.width * 0.5, b.origin.y + b.size.height * 0.5)
            });
            cx.simulate_click(at, Modifiers::default());
            let sent: Vec<RemoteEvent> = fixture.borrow().screen.sent.iter().map(|(_, e)| e.clone()).collect();
            assert!(sent.iter().any(|e| matches!(e, RemoteEvent::Pointer { phase: Phase::Down, .. })), "{ext}: the press went: {sent:?}");
            assert!(sent.iter().any(|e| matches!(e, RemoteEvent::Pointer { phase: Phase::Up, .. })), "{ext}: and its release: {sent:?}");
        }
    }
}
