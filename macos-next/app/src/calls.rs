//! dd-calls (VEL-109): into a call from the window, as the Mac app has it (CallStart.swift's CallToggle, CallButton and
//! CallMenuItem; MacActions.swift's thread.start_call and go.call):
//!   - ⇧⌘H (thread.start_call), the Thread menu's item and a thread row's: leave the call you're in; else join the
//!     thread's live one; else Start a Call…'s picker (next-call's start.rs). On a board with no calls it says so
//!     ("Calls aren't on this board yet"); in an archived thread it starts none ("Unarchive the thread to start a call
//!     in it"). The Thread menu's item says what it would do: Start a Call…, Join the Call or Leave the Call.
//!   - the thread title bar's Call button (next-posts' call_card.rs): Call opens the picker under it, Join joins, and
//!     your call's time opens it
//!   - ⌥⌘3 (go.call): the call you're in, forward, from anywhere
//!   - a thread row's menu: Open the Call (the call you're in, there) and the toggle's item, before Archive; not in an
//!     archived thread with no call
//!   - the picker: under the Call button, or over the window (a row's menu, ⇧⌘H with no button on screen); its keys
//!     before the window's (⌘ keys go on); a start core turns down says why in it, and it stays up
//!   - a post's call card (next-posts' call_card.rs): Join joins; Open, and a "Shown in the call" line, bring the call
//!     forward where you're in it (else the line opens the call's card)
//!   - the call bar at the sidebar's foot, and the toolbar's pill while ⌘B hides the sidebar (next-call's bar.rs):
//!     Open, Mute, Raise Hand and Leave; its clock drawn again once a second
//!   - Show in Call: a post's menu's first item while you're in a call (post_menu.rs), and C on the selected post
//!     (post.show_in_call; a post with secrets takes C first, secret_keys.rs): its blocks shown in your call, "Shown in
//!     the call" once core has them; "You're not in a call", "A deleted post can't be shown"
//! Bringing a call forward is panels.rs's `open_call_panel` (⌥⌘3, the Call button's time, a row's Open the Call);
//! after a start or a join its `bring_calls_forward` takes the board's `take_call_open` itself.
//!
//! A child module of root.rs, so it reaches the window's own fields.

use std::rc::Rc;

use gpui::{AnyElement, Context, Corner, Edges, Keystroke, Pixels, Point, Window, anchored, point, prelude::*, px};
use next_board::calls::{self as board_calls, CallStore, Phase, Toggle};
use next_call::bar::{self, Bar, BarAct};
use next_call::start::{self, Asked, Click, Picker};
use next_theme::palette;
use next_theme::tokens::{Parts, Shell, Space};
use next_ui::accesskit::{Node, NodeId};

use super::Root;

/// only to lay out by, in the list toolbar's band: the pill's faces, clock and Leave as `bar::pill_sizes` measures
/// them, and the toolbar itself
pub const A_PILL_SIZES: [u64; 3] = [2055, 2056, 2057];
pub const A_LIST_BAR: u64 = 2058;
/// the least the list's title keeps beside the call's pill ("#pm-velo…"); narrower, the pill gives way
pub const TITLE_FLOOR: f32 = 96.;

/// What of the call's pill the list's toolbar draws, and whether New Thread and Mark All Read give way to it (VEL-109).
/// The default: none of it, the buttons as with no call.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct PillFit {
    pub look: Option<bar::PillLook>,
    pub hide_buttons: bool,
}

/// The list toolbar's width and the pill's faces', clock's and Leave's, in px, as last laid out (`call_pill_sizes`).
/// None until they are.
pub fn pill_sizes(rects: &next_ui::Rects) -> Option<[f32; 4]> {
    let r = rects.borrow();
    let w = |id: u64| r.get(&id).map(|b| f32::from(b.size.width));
    Some([w(A_LIST_BAR)?, w(A_PILL_SIZES[0])?, w(A_PILL_SIZES[1])?, w(A_PILL_SIZES[2])?])
}

/// The most of the pill the list's toolbar has room for (`sizes`: its width, then the faces', the clock's and Leave's,
/// in px; `rem` px to 16 pt) with its title kept at TITLE_FLOOR. As it narrows the faces give way first, then Open's
/// chip, then (`buttons`: a channel's toolbar has them) New Thread and Mark All Read, then the clock and Leave; with
/// none of it, the buttons are back as with no call (VEL-109). Not measured yet: none, for a frame.
pub fn pill_fit(sizes: Option<[f32; 4]>, rem: f32, buttons: bool) -> PillFit {
    use bar::PillLook::{All, Chip, Clock};
    let Some([toolbar, faces, clock, leave]) = sizes else { return PillFit::default() };
    let u = rem / 16.;
    // columns::toolbar_measured with the lights: their room and the sidebar's switch, a gap, the title, and the end's
    // padding; then a gap before each item after the title
    let fixed = (Shell::LIGHTS_ROOM + Parts::HOVER_TARGET + Space::S + TITLE_FLOOR + Space::M) * u;
    let gap = Space::S * u;
    let tries: &[(bar::PillLook, bool)] = if buttons { &[(All, false), (Chip, false), (Clock, false), (Clock, true)] } else { &[(All, false), (Chip, false), (Clock, false)] };
    for &(look, hide_buttons) in tries {
        let glass = if buttons && !hide_buttons { gap + super::list::buttons_width(u) } else { 0. };
        if fixed + gap + look.width(u, faces, clock, leave) + glass <= toolbar + 0.5 {
            return PillFit { look: Some(look), hide_buttons };
        }
    }
    PillFit::default()
}

/// ⇧⌘H in an archived thread with no call (StartCall refuses one, MB-638)
pub const UNARCHIVE: &str = "Unarchive the channel to start a call in it";
/// core's line for a start it turned down (the board's `take_refused`): it goes in the picker's note
pub const START_REFUSED: &str = "Couldn't start the call";
/// what a join that fails says
pub const JOIN_FAILED: &str = "Couldn't join the call";

/// Show in Call on a post that's gone (ShowInCallKeys.press)
pub const DELETED_POST: &str = "A deleted post can't be shown";

/// The actions this module does for Root::run.
pub const RUNS: [&str; 2] = ["thread.start_call", "go.call"];

/// A thread row's call items (CallMenuItem) put in its menu before Archive (else before Copy Link): the line over that
/// item goes over the first of them.
pub fn splice_row_items(items: &mut Vec<(&'static str, &'static str, bool)>, calls: Vec<(&'static str, &'static str, bool)>) {
    if calls.is_empty() {
        return;
    }
    let at = items.iter().position(|i| i.1 == "row.archive").or_else(|| items.iter().position(|i| i.1 == "row.copy_link")).unwrap_or(items.len());
    let line = items.get(at).is_some_and(|i| i.2);
    if let Some(i) = items.get_mut(at) {
        i.2 = false;
    }
    for (k, (title, run, _)) in calls.into_iter().enumerate() {
        items.insert(at + k, (title, run, line && k == 0));
    }
}

impl Root {
    /// What this board knows of calls: None, a board without them.
    pub(super) fn call_store(&self) -> Option<CallStore> {
        self.board.borrow().calls()
    }

    /// The Thread menu's item: what ⇧⌘H would do in the open thread (CallToggle.title).
    pub fn call_toggle_title(&self) -> &'static str {
        match self.call_store() {
            Some(s) => s.toggle_title(self.current_thread().as_deref()),
            None => "Start a Call…",
        }
    }

    /// ⇧⌘H and ⌥⌘3 (keys.toml's thread.start_call, go.call). False: nothing here for them to do.
    pub(super) fn run_call(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match id {
            "thread.start_call" => {
                let thread = self.current_thread();
                let at = self.posts_view.as_ref().and_then(|v| v.read(cx).call_button_at());
                self.toggle_call(thread, at, cx)
            }
            "go.call" => self.go_to_call(window, cx),
            _ => false,
        }
    }

    /// Show in Call (ShowInCallKeys.press, the post menu's ShowInCallItem): the post's words and files shown in your
    /// call, under your face, and posted in the call's thread; "Shown in the call" comes once core has it
    /// (`take_call_notice`). A post that's gone, or no call: says so.
    pub(super) fn show_post_in_call(&mut self, thread: &str, post: &str) {
        let gone = self.board.borrow().post_gone(post);
        let Some(p) = self.find(thread, post).filter(|_| !gone) else {
            self.status = DELETED_POST.into();
            return;
        };
        let done = self.board.borrow_mut().show_in_call(board_calls::show::post(&p), None);
        if let Err(why) = done {
            self.status = why;
        }
    }

    /// A call card's Join (JoinCall).
    pub(crate) fn card_join(&mut self, call: &str, cx: &mut Context<Self>) {
        self.join_call_here(call);
        cx.notify();
    }

    /// A call card's Open, or a "Shown in the call" line: the call's panel where you're in it (on the next draw, where
    /// there's a window); else the call's card, its post in its thread.
    pub(crate) fn card_open(&mut self, call: &str, cx: &mut Context<Self>) {
        let s = self.call_store().unwrap_or_default();
        if s.may_open(call) {
            self.call_open_wanted = Some(call.to_string());
        } else if let Some(post) = s.call(call).and_then(|c| c.post.as_option().map(|r| r.id.clone())) {
            self.open_link(&format!("pm:post:{post}"), cx);
        } else {
            self.status = board_calls::NOT_IN_CALL.into();
        }
        cx.notify();
    }

    /// The call bar (the sidebar's foot) or its pill (the toolbar's, `pill`, as much of it as `pill_fit` says): while
    /// you're in a call.
    pub(super) fn call_bar_element(&self, pill: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        let b = Bar::of(&self.board)?;
        let look = if pill { Some(self.pill_fit.look?) } else { None };
        let p = palette(cx).clone();
        let me = cx.entity().downgrade();
        let on: bar::OnBar = Rc::new(move |a, window, cx| {
            let _ = me.update(cx, |r, cx| r.call_bar_act(a, window, cx));
        });
        let now = next_board::unix_now();
        Some(match look {
            Some(look) => bar::pill(&b, look, &p, &self.rects, now, on),
            None => bar::sidebar(&b, &p, &self.rects, now, on),
        })
    }

    /// Whether you're in a call.
    pub(super) fn in_call(&self) -> bool {
        Bar::of(&self.board).is_some()
    }

    /// The call's clock and Leave in the thread's band (`Root::band_pill`): its least look, so the ⌘K bar keeps its room.
    pub(super) fn call_band_element(&self, shown: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        let b = Bar::of(&self.board).filter(|_| shown)?;
        let p = palette(cx).clone();
        let me = cx.entity().downgrade();
        let on: bar::OnBar = Rc::new(move |a, window, cx| {
            let _ = me.update(cx, |r, cx| r.call_bar_act(a, window, cx));
        });
        Some(bar::pill(&b, bar::PillLook::Clock, &p, &self.rects, next_board::unix_now(), on))
    }

    /// What the list's toolbar picks the pill's look by, while you're in a call: an unseen part, 0 high and as wide as
    /// the toolbar, with the pill's faces, clock and Leave at their own widths (`pill_sizes`). Once they're laid out, a
    /// check: if they now say another look than the one drawn (a face joined, the window's zoom), one more frame. They
    /// don't change with the look drawn, so it settles at once.
    pub(super) fn call_pill_sizes(&self, buttons: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        let b = Bar::of(&self.board)?;
        let p = palette(cx).clone();
        let drawn = self.pill_fit;
        let rects = self.rects.clone();
        let root = cx.entity().downgrade();
        let check = gpui::canvas(
            move |_, window, _| {
                if pill_fit(pill_sizes(&rects), f32::from(window.rem_size()), buttons) != drawn {
                    window.on_next_frame(move |_, cx| {
                        root.update(cx, |_, cx| cx.notify()).ok();
                    });
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .top(px(0.))
        .left(px(0.))
        .w(px(0.))
        .h(px(0.));
        Some(
            gpui::div()
                .absolute()
                .top(px(0.))
                .left(px(0.))
                .w_full()
                .h(px(0.))
                .child(next_ui::track(&self.rects, A_LIST_BAR))
                .child(bar::pill_sizes(&b, &p, &self.rects, next_board::unix_now(), A_PILL_SIZES))
                .child(check)
                .into_any_element(),
        )
    }

    /// A click on the bar: Open brings the call forward; Mute, Raise Hand and Leave go to the board as the call's
    /// panel sends them.
    pub(super) fn call_bar_act(&mut self, a: BarAct, window: &mut Window, cx: &mut Context<Self>) {
        match a {
            BarAct::Open => {
                self.go_to_call(window, cx);
            }
            _ => {
                if let Some(b) = Bar::of(&self.board) {
                    self.bar_act_now(&b, a);
                }
            }
        }
        cx.notify();
    }

    /// Mute, Raise Hand or Leave from the bar. Leave closes the call's panel too, as its own Leave does: its pane
    /// stops at once (the mic with it), not once the node lets it go.
    fn bar_act_now(&mut self, b: &Bar, a: BarAct) {
        bar::act(&self.board, b, a);
        if a == BarAct::Leave {
            self.call_close_wanted = Some(b.call.id.clone());
        }
    }

    /// The bar's nodes, or the pill's, while it's drawn: for their parent's children.
    pub(super) fn call_bar_nodes(&self, pill: bool, nodes: &mut Vec<(NodeId, Node)>) -> Vec<NodeId> {
        match Bar::of(&self.board) {
            Some(b) => bar::nodes(&b, &self.rects, next_board::unix_now(), pill, nodes),
            None => vec![],
        }
    }

    /// One of the bar's nodes pressed from the accessibility tree: as a click (Open on the next draw, where there's a
    /// window). False: not the bar's, or you're in no call.
    pub(super) fn call_bar_press(&mut self, id: u64, cx: &mut Context<Self>) -> bool {
        let (Some(a), Some(b)) = (bar::press(id), Bar::of(&self.board)) else { return false };
        match a {
            BarAct::Open => self.call_open_wanted = Some(b.call.id.clone()),
            _ => self.bar_act_now(&b, a),
        }
        cx.notify();
        true
    }

    /// What the sidebar and the toolbar draw of the bar: they're drawn again when it changes (its clock each second).
    pub(super) fn call_bar_sig(&self) -> String {
        Bar::of(&self.board).map(|b| b.sig(next_board::unix_now())).unwrap_or_default()
    }

    /// CallToggle.run: leave the call you're in; else join the thread's live call; else the picker (under the Call
    /// button at `at`, else over the window). False: no thread and no call.
    pub(super) fn toggle_call(&mut self, thread: Option<String>, at: Option<Point<Pixels>>, cx: &mut Context<Self>) -> bool {
        let Some(s) = self.call_store() else {
            self.status = board_calls::NOT_ON_BOARD.into();
            cx.notify();
            return true;
        };
        match s.toggle(thread.as_deref()) {
            Some(Toggle::Leave(call)) => {
                self.call_start = None;
                self.board.borrow_mut().leave_call();
                self.call_close_wanted = Some(call);
                self.status.clear();
            }
            Some(Toggle::Join(call)) => self.join_call_here(&call),
            Some(Toggle::Pick) => {
                let Some(thread) = thread else { return false };
                if self.thread_archived(&thread, cx) {
                    self.status = UNARCHIVE.into();
                } else {
                    self.ask_call_start(&thread, at, cx);
                }
            }
            None => return false,
        }
        cx.notify();
        true
    }

    /// JoinCall from the window (⇧⌘H, a card's Join): its line where the board says no at once.
    pub(super) fn join_call_here(&mut self, call: &str) {
        self.call_start = None;
        let done = self.board.borrow_mut().join_call(call);
        match done {
            Ok(()) => self.status.clear(),
            Err(why) => self.status = format!("{JOIN_FAILED}: {why}"),
        }
    }

    /// ⌥⌘3: the call you're in, forward (CallStore.open: once its node has taken it). False: you're in none.
    pub(super) fn go_to_call(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(mine) = self.call_store().and_then(|s| s.mine().cloned()) else {
            self.status = board_calls::NOT_IN_CALL.into();
            cx.notify();
            return false;
        };
        if board_calls::phase(&mine) == Phase::Live {
            self.open_call_panel(&mine.id, window, cx);
        }
        true
    }

    /// The thread title bar's Call button (CallButton.tap): Call opens the picker under it; Join joins; your call's
    /// time brings it forward, on the next draw (where there's a window).
    pub(crate) fn call_button(&mut self, thread: Option<String>, at: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(thread) = thread.or_else(|| self.current_thread()) else { return };
        let button = self.call_store().map(|s| s.button(&thread)).unwrap_or(board_calls::Button::Start);
        match button {
            board_calls::Button::Start => self.ask_call_start(&thread, Some(at), cx),
            board_calls::Button::Join(call) => self.join_call_here(&call),
            board_calls::Button::Open(call) => self.call_open_wanted = Some(call),
        }
        cx.notify();
    }

    /// Start a Call…'s picker for a thread: its agents, the thread's newest three ticked.
    pub(super) fn ask_call_start(&mut self, thread: &str, at: Option<Point<Pixels>>, cx: &mut Context<Self>) {
        let (rows, title) = {
            let b = self.board.borrow();
            let title = b.channel(thread).map(|c| next_board::title(&c));
            (start::rows(&b.posts(thread), &b.members()), title)
        };
        self.call_start = Some(Picker::new(thread, title.as_deref(), rows, at));
        self.status.clear();
        cx.notify();
    }

    /// Start Call (or Just Me): StartCall with those ticked. It closes once this device's call is there (at once on
    /// the fixture); a start turned down says why in it (`call_start_refused`), and an Err there and then.
    fn call_start_go(&mut self, alone: bool, cx: &mut Context<Self>) {
        let Some(k) = self.call_start.clone() else { return };
        if self.call_store().is_none() {
            if let Some(k) = self.call_start.as_mut() {
                k.note = Some(start::NOT_ON_BOARD.into());
            }
            cx.notify();
            return;
        }
        let done = self.board.borrow_mut().start_call(&k.thread, &k.agents(alone));
        match done {
            Ok(()) => {
                let here = self.call_store().and_then(|s| s.mine().map(|m| board_calls::thread_of(m) == k.thread)).unwrap_or(false);
                if here {
                    self.call_start = None;
                } else if let Some(k) = self.call_start.as_mut() {
                    k.starting = true;
                    k.note = None;
                }
            }
            Err(why) => {
                if let Some(k) = self.call_start.as_mut() {
                    k.note = Some(format!("{START_REFUSED}: {why}"));
                }
            }
        }
        cx.notify();
    }

    /// A start core turned down (sync_writes' refused lines): the picker, still up, says why and can start again.
    pub(super) fn call_start_refused(&mut self, line: &str) {
        if let Some(k) = self.call_start.as_mut() {
            k.starting = false;
            k.note = Some(line.to_string());
        }
    }

    /// A key while the picker is up: all of them are its, but ⌘ keys go on to the window.
    pub(super) fn call_start_key(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        let Some(k) = self.call_start.as_mut() else { return false };
        match k.key(ks) {
            Asked::Pass => return false,
            Asked::Nothing => {}
            Asked::Close => self.call_start = None,
            Asked::Start { alone } => self.call_start_go(alone, cx),
        }
        cx.notify();
        true
    }

    /// A click in the picker, or a press on one of its nodes.
    fn call_start_click(&mut self, c: Click, cx: &mut Context<Self>) {
        let Some(k) = self.call_start.as_mut() else { return };
        if let Asked::Start { alone } = k.click(c) {
            self.call_start_go(alone, cx);
        }
        cx.notify();
    }

    /// The picker, while it's up: under the Call button (its trailing edge), else over the window.
    pub(super) fn call_start_element(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let k = self.call_start.as_ref()?;
        let p = palette(cx).clone();
        let me = cx.entity().downgrade();
        let on: start::OnClick = Rc::new(move |c, _, cx| {
            let _ = me.update(cx, |r, cx| r.call_start_click(c, cx));
        });
        let card = start::element(k, &p, &self.rects, next_board::unix_now(), on);
        Some(match k.at {
            Some(at) => anchored()
                .anchor(Corner::TopRight)
                .position(point(at.x, at.y + px(4.)))
                .snap_to_window_with_margin(Edges::all(px(8.)))
                // a file's Mac view under it comes off while it's up (VEL-147)
                .child(gpui::div().relative().child(card).children(crate::terminals::Terminals::cover()))
                .into_any_element(),
            None => super::sheets::over_window(&p, card).into_any_element(),
        })
    }

    /// The picker's nodes, while it's up: its dialog in the window's, the row the cursor is on with the focus.
    pub(super) fn call_start_nodes(&self, nodes: &mut Vec<(NodeId, Node)>, kids: &mut Vec<NodeId>) -> Option<NodeId> {
        let k = self.call_start.as_ref()?;
        let (dialog, focus) = start::nodes(k, &self.rects, nodes);
        kids.push(dialog);
        Some(focus)
    }

    /// Whether `id` is one of the open picker's nodes a press acts on.
    pub(super) fn is_call_start_node(&self, id: u64) -> bool {
        self.call_start.as_ref().is_some_and(|k| start::press(k, id).is_some())
    }

    /// One of its nodes pressed from the accessibility tree: as a click on it.
    pub(super) fn call_start_press(&mut self, id: u64, cx: &mut Context<Self>) -> bool {
        let Some(c) = self.call_start.as_ref().and_then(|k| start::press(k, id)) else { return false };
        self.call_start_click(c, cx);
        true
    }

    /// A thread row's call items (CallMenuItem): Open the Call where you're in its live call; then Start a Call…, Join
    /// the Call or Leave the Call, but not in an archived thread with no call.
    pub(super) fn call_row_items(&self, thread: &str, archived: bool) -> Vec<(&'static str, &'static str, bool)> {
        let s = self.call_store().unwrap_or_default();
        let mut out = vec![];
        if s.mine().is_some_and(|m| board_calls::thread_of(m) == thread && board_calls::phase(m) == Phase::Live) {
            out.push(("Open the Call", "row.call_open", false));
        }
        if !archived || s.mine().is_some() || s.live(thread).is_some() {
            out.push((s.toggle_title(Some(thread)), "row.call", false));
        }
        out
    }

    /// A row's call item picked: Open the Call; or the toggle, its picker over the window.
    pub(super) fn call_row_run(&mut self, thread: &str, run: &str, window: &mut Window, cx: &mut Context<Self>) {
        match run {
            "row.call_open" => {
                self.go_to_call(window, cx);
            }
            _ => {
                self.toggle_call(Some(thread.to_string()), None, cx);
            }
        }
    }

    /// Each frame: a call asked for from the posts (the Call button's time) comes forward now there's a window; the
    /// board's line shows once; the picker closes once your call is there; the Thread menu's item follows what ⇧⌘H
    /// would do; a thread opened asks core for its live call; and when the calls change, the posts (their Call button)
    /// are drawn again.
    pub(super) fn call_frame(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(call) = self.call_open_wanted.take()
            && self.call_store().is_some_and(|s| s.may_open(&call))
        {
            self.open_call_panel(&call, window, cx);
        }
        if let Some(call) = self.call_close_wanted.take() {
            self.close_call_panel(&call, window, cx);
        }
        let calls = self.call_store();
        if let (Some(k), Some(s)) = (&self.call_start, &calls)
            && k.starting
            && s.mine().is_some_and(|m| board_calls::thread_of(m) == k.thread)
        {
            self.call_start = None;
        }
        let notice = self.board.borrow_mut().take_call_notice();
        if let Some(line) = notice {
            self.status = line;
        }
        let thread = self.current_thread();
        if thread.is_some() && thread != self.call_thread {
            if let Some(t) = &thread {
                self.board.borrow_mut().refresh_thread_call(t);
            }
            self.call_thread = thread;
        }
        let title = self.call_toggle_title();
        if title != self.call_menu_title {
            self.call_menu_title = title;
            let me = cx.entity();
            cx.defer(move |cx| me.update(cx, |r, cx| r.install_menus(cx)));
        }
        let seen = calls.as_ref().map_or(0, |s| s.version());
        if seen != self.call_seen {
            self.call_seen = seen;
            self.posts_stale = true;
        }
        // in a call: the bar's clock, once a second
        if calls.as_ref().is_some_and(|s| s.mine().is_some()) && self.call_tick.is_none() {
            self.call_tick = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(std::time::Duration::from_secs(1)).await;
                let _ = this.update(cx, |r, cx| {
                    r.call_tick = None;
                    cx.notify();
                });
            }));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::root::post_writes::tests::{Fixture, draw, emit, run, status};
    use crate::root::Area;
    use gpui::{TestAppContext, VisualTestContext};
    use next_board::calls_fixture::{ENDED_THREAD, LIVE_CALL, LIVE_THREAD};
    use next_board::{Board as _, FixtureBoard, SharedBoard};
    use next_theme::settings::Settings;
    use std::cell::RefCell;

    /// The window on the fixture, thread `thread` open with the keys in its posts.
    fn window<'a>(cx: &'a mut TestAppContext, thread: &str) -> (gpui::Entity<Root>, &'a mut VisualTestContext, Fixture) {
        cx.update(|cx| {
            next_theme::install(cx, "night");
            next_ui::text_input::bind_keys(cx);
        });
        let fixture: Fixture = Rc::new(RefCell::new(FixtureBoard::new()));
        let board: SharedBoard = fixture.clone();
        let (root, cx) = cx.add_window_view(|window, cx| {
            next_ui::a11y::attach_untethered(window, cx, "Pointman Next");
            Root::new(board, Settings::default(), window, cx)
        });
        let t = thread.to_string();
        root.update(cx, |r, _| {
            assert!(r.open_thread_found(&t), "{t} is in a channel");
            r.area = Area::Thread;
        });
        draw(cx);
        (root, cx, fixture)
    }

    fn key(root: &gpui::Entity<Root>, cx: &mut VisualTestContext, k: &str) -> bool {
        let done = cx.update(|window, cx| root.update(cx, |r, cx| r.on_key(&Keystroke::parse(k).unwrap(), window, cx)));
        draw(cx);
        done
    }

    fn picker(root: &gpui::Entity<Root>, cx: &mut VisualTestContext) -> Option<Picker> {
        root.read_with(cx, |r, _| r.call_start.clone())
    }

    fn acts(fixture: &Fixture) -> Vec<String> {
        fixture.borrow().acts().to_vec()
    }

    fn mine(fixture: &Fixture) -> Option<String> {
        fixture.borrow().calls().and_then(|s| s.mine().map(|m| m.id.clone()))
    }

    /// main's twice-a-second poll: the board read again, and a call started or joined here brought forward
    fn poll(root: &gpui::Entity<Root>, cx: &mut VisualTestContext) {
        cx.update(|window, cx| {
            root.update(cx, |r, cx| {
                r.sync_board(cx);
                r.bring_calls_forward(window, cx);
            })
        });
        draw(cx);
    }

    /// the call whose panel is up (panels.rs)
    fn shown(root: &gpui::Entity<Root>, cx: &mut VisualTestContext) -> Option<String> {
        root.update(cx, |r, cx| r.call_panel_shown(cx))
    }

    /// CallStartKeys.swift 1 and 2: ⇧⌘H in a thread with no call opens the picker, the thread's agents ticked; j,
    /// space and ↩ start the call with those, join it and bring it forward here. In it, the Thread menu says Leave the
    /// Call, ⌥⌘3 brings it forward again, and ⇧⌘H leaves.
    #[gpui::test]
    fn shift_cmd_h_picks_starts_joins_and_leaves(cx: &mut TestAppContext) {
        let (root, cx, fixture) = window(cx, ENDED_THREAD);
        assert_eq!(root.read_with(cx, |r, _| r.call_toggle_title()), "Start a Call…");
        assert!(run(&root, cx, "thread.start_call"));
        let k = picker(&root, cx).expect("the picker");
        assert_eq!(k.title, "Start a call in \u{201c}Spike results\u{201d}");
        let mut expect = k.picked();
        if k.rows.len() > 1
            && let Some(next) = start::toggle(&k.rows[1].member, &expect)
        {
            expect = next;
        }
        assert!(key(&root, cx, "j"));
        assert!(key(&root, cx, "space"));
        assert!(key(&root, cx, "enter"));
        poll(&root, cx);
        assert!(picker(&root, cx).is_none(), "closed: the call is there");
        let call = mine(&fixture).expect("this device's call");
        assert_eq!(acts(&fixture), [format!("StartCall {ENDED_THREAD} {}", expect.join(",")).trim_end().to_string(), format!("JoinCall {call}")]);
        assert_eq!(shown(&root, cx), Some(call.clone()), "brought forward here");
        assert_eq!(root.read_with(cx, |r, _| r.call_toggle_title()), "Leave the Call");
        assert!(run(&root, cx, "go.call"));
        assert_eq!(shown(&root, cx), Some(call.clone()), "⌥⌘3: forward again");
        assert!(run(&root, cx, "thread.start_call"));
        assert_eq!(acts(&fixture).last(), Some(&format!("LeaveCall {call}")));
        assert!(mine(&fixture).is_none(), "left");
        draw(cx);
        assert_eq!(shown(&root, cx), None, "its panel closed with it");
        assert!(!run(&root, cx, "go.call"), "in no call: nothing to bring forward");
        assert_eq!(status(&root, cx), board_calls::NOT_IN_CALL);
    }

    /// CallStartKeys.swift 3: Esc closes the picker, nothing started; ⌥↩ starts the call with just you.
    #[gpui::test]
    fn esc_closes_the_picker_and_opt_enter_starts_it_with_just_you(cx: &mut TestAppContext) {
        let (root, cx, fixture) = window(cx, ENDED_THREAD);
        assert!(run(&root, cx, "thread.start_call"));
        assert!(key(&root, cx, "escape"));
        assert!(picker(&root, cx).is_none() && acts(&fixture).is_empty(), "closed, nothing asked");
        assert!(run(&root, cx, "thread.start_call"));
        assert!(key(&root, cx, "alt-enter"));
        assert_eq!(acts(&fixture).first().map(String::as_str), Some(format!("StartCall {ENDED_THREAD}").as_str()), "with nobody else");
        assert!(mine(&fixture).is_some());
    }

    /// CallStartKeys.swift 4: a live call there says Join the Call, and ⇧⌘H joins it and brings it forward here, no
    /// picker. The title bar's button says Join; clicked, it joins too.
    #[gpui::test]
    fn a_live_call_there_is_joined(cx: &mut TestAppContext) {
        let (root, cx, fixture) = window(cx, LIVE_THREAD);
        assert_eq!(root.read_with(cx, |r, _| r.call_toggle_title()), "Join the Call");
        let s = fixture.borrow().calls().unwrap();
        assert_eq!(s.button(LIVE_THREAD), board_calls::Button::Join(LIVE_CALL.into()));
        assert!(run(&root, cx, "thread.start_call"));
        poll(&root, cx);
        assert!(picker(&root, cx).is_none(), "no picker: joined");
        assert_eq!(acts(&fixture), [format!("JoinCall {LIVE_CALL}")]);
        assert_eq!(shown(&root, cx).as_deref(), Some(LIVE_CALL));
        // the button now: the call's time, and a click brings it forward, nothing more asked
        emit(&root, cx, next_posts::PostEvent::CallButton { at: point(px(600.), px(40.)) });
        assert_eq!(shown(&root, cx).as_deref(), Some(LIVE_CALL));
        assert_eq!(acts(&fixture).len(), 1, "nothing more asked");
    }

    /// The Call button in a thread with no call opens the picker under it; a click on a row ticks it; Start Call
    /// starts. A start core turns down says why in the picker, which stays up.
    #[gpui::test]
    fn the_call_button_opens_the_picker_under_it_and_a_refusal_stays_in_it(cx: &mut TestAppContext) {
        let (root, cx, fixture) = window(cx, ENDED_THREAD);
        let at = point(px(700.), px(48.));
        emit(&root, cx, next_posts::PostEvent::CallButton { at });
        assert_eq!(picker(&root, cx).and_then(|k| k.at), Some(at), "under the button");
        fixture.borrow_mut().refuse_writes(Some("not in this thread"));
        root.update(cx, |r, cx| r.call_start_click(Click::Start { alone: true }, cx));
        draw(cx);
        let refused = fixture.borrow_mut().take_refused();
        assert_eq!(refused, ["Couldn't start the call: not in this thread"]);
        root.update(cx, |r, _| r.call_start_refused(&refused[0]));
        let k = picker(&root, cx).expect("still up");
        assert_eq!((k.starting, k.note.as_deref()), (false, Some("Couldn't start the call: not in this thread")));
        assert!(mine(&fixture).is_none());
    }

    /// An archived thread starts no call (MB-638): ⇧⌘H says so, and its row's menu has no call item.
    #[gpui::test]
    fn an_archived_thread_starts_none(cx: &mut TestAppContext) {
        let (root, cx, fixture) = window(cx, ENDED_THREAD);
        assert!(run(&root, cx, "thread.archive"));
        // the posts view keeps its own copy of the thread until main's poll reads the board again
        poll(&root, cx);
        assert!(root.update(cx, |r, cx| r.thread_archived(ENDED_THREAD, cx)), "archived");
        let before = acts(&fixture).len();
        assert!(root.update(cx, |r, cx| r.toggle_call(Some(ENDED_THREAD.into()), None, cx)));
        draw(cx);
        assert_eq!(status(&root, cx), UNARCHIVE);
        assert!(picker(&root, cx).is_none());
        assert!(root.read_with(cx, |r, _| r.call_row_items(ENDED_THREAD, true)).is_empty());
        assert_eq!(acts(&fixture).len(), before, "nothing asked");
    }

    /// A thread row's menu (CallMenuItem): Start a Call… before Archive with the line over it; in your call's thread,
    /// Open the Call first and Leave the Call.
    #[test]
    fn a_rows_call_items_go_before_archive() {
        let mut items = vec![("Mark as Read", "row.read", false), ("Archive", "row.archive", true), ("Copy Link", "row.copy_link", false)];
        splice_row_items(&mut items, vec![("Open the Call", "row.call_open", false), ("Leave the Call", "row.call", false)]);
        assert_eq!(
            items,
            [("Mark as Read", "row.read", false), ("Open the Call", "row.call_open", true), ("Leave the Call", "row.call", false), ("Archive", "row.archive", false), ("Copy Link", "row.copy_link", false)]
        );
        let mut guest = vec![("Copy Link", "row.copy_link", false)];
        splice_row_items(&mut guest, vec![("Start a Call…", "row.call", false)]);
        assert_eq!(guest, [("Start a Call…", "row.call", false), ("Copy Link", "row.copy_link", false)]);
    }

    /// The picker over the window has Swift's ids in the tree: call-start, a row per agent (call-start-<handle>),
    /// call-start-go and call-start-alone; a press on Just Me starts the call with just you.
    #[gpui::test]
    fn the_pickers_tree_has_swifts_ids(cx: &mut TestAppContext) {
        let (root, cx, fixture) = window(cx, ENDED_THREAD);
        root.update(cx, |r, cx| r.ask_call_start(ENDED_THREAD, None, cx));
        draw(cx);
        let tree = root.read_with(cx, |r, cx| {
            use next_ui::a11y::Screen;
            r.fragment(cx)
        });
        let ids: Vec<String> = tree.nodes.iter().filter_map(|(_, n)| n.author_id().map(str::to_string)).collect();
        for want in ["call-start", "call-start-go", "call-start-alone", "call-start-velocity"] {
            assert!(ids.iter().any(|i| i == want), "{want} in {ids:?}");
        }
        assert!(root.update(cx, |r, cx| r.call_start_press(start::A_START_ALONE, cx)));
        draw(cx);
        assert_eq!(acts(&fixture).first().map(String::as_str), Some(format!("StartCall {ENDED_THREAD}").as_str()));
    }

    /// A call card's Join joins (JoinCall) and brings the call forward; its Open brings it forward again, nothing more
    /// asked.
    #[gpui::test]
    fn a_cards_join_and_open(cx: &mut TestAppContext) {
        let (root, cx, fixture) = window(cx, LIVE_THREAD);
        // the keys in the sidebar, as at launch: the call's panel takes them when it comes forward (VEL-115's rule 2)
        root.update(cx, |r, _| r.area = Area::Sidebar);
        emit(&root, cx, next_posts::PostEvent::JoinCall { call: LIVE_CALL.into() });
        poll(&root, cx);
        assert_eq!(acts(&fixture), [format!("JoinCall {LIVE_CALL}")]);
        assert_eq!(shown(&root, cx).as_deref(), Some(LIVE_CALL));
        let (area, marked, keys) = cx.update(|window, cx| {
            root.read_with(cx, |r, cx| {
                let marked = r.call_tile(LIVE_CALL, cx) == Some(r.panels.tiles.focused);
                (r.area, marked, r.panels.focused_view(cx).is_some_and(|h| h.contains_focused(window, cx)))
            })
        });
        assert_eq!((area, marked, keys), (Area::Thread, true, true), "the call's panel has the outline and the keys");
        emit(&root, cx, next_posts::PostEvent::OpenCall { call: LIVE_CALL.into() });
        assert_eq!(shown(&root, cx).as_deref(), Some(LIVE_CALL));
        assert_eq!(acts(&fixture).len(), 1, "nothing more asked");
    }

    /// Show in Call (C, and the post menu's first item while you're in a call): in no call, "You're not in a call";
    /// in one, ShowCall with the post's blocks and "Shown in the call".
    #[gpui::test]
    fn show_in_call_by_c_and_the_menu(cx: &mut TestAppContext) {
        let (root, cx, fixture) = window(cx, LIVE_THREAD);
        root.update(cx, |r, _| r.post_ix = Some(0));
        assert!(run(&root, cx, "post.show_in_call"));
        assert_eq!(status(&root, cx), board_calls::NOT_IN_CALL);
        let post = fixture.borrow().posts(LIVE_THREAD)[0].id.clone();
        emit(&root, cx, next_posts::PostEvent::Menu { post: post.clone(), at: point(px(200.), px(200.)) });
        let first = root.read_with(cx, |r, _| r.post_menu.as_ref().and_then(|m| m.items.first().map(|i| i.title.clone())));
        assert_ne!(first.as_deref(), Some("Show in Call"), "in no call: not there");
        root.update(cx, |r, _| r.post_menu = None);
        fixture.borrow_mut().join_call(LIVE_CALL).unwrap();
        draw(cx);
        emit(&root, cx, next_posts::PostEvent::Menu { post: post.clone(), at: point(px(200.), px(200.)) });
        let first = root.read_with(cx, |r, _| r.post_menu.as_ref().and_then(|m| m.items.first().map(|i| (i.title.clone(), i.run.clone()))));
        assert_eq!(first, Some(("Show in Call".to_string(), crate::root::post_menu::Run::ShowInCall)), "first while you're in a call");
        root.update(cx, |r, _| r.post_menu = None);
        root.update(cx, |r, _| r.post_ix = Some(0));
        assert!(run(&root, cx, "post.show_in_call"));
        assert_eq!(acts(&fixture).last(), Some(&format!("ShowCall {LIVE_CALL} 1 block")));
        assert_eq!(status(&root, cx), "Shown in the call");
    }

    /// The call bar at the sidebar's foot while you're in a call, with Swift's ids; its Mute goes to the board. With the
    /// sidebar hidden, the toolbar's pill instead: a channel's, with no list, in the band over its posts (MB-821), the ⌘K
    /// bar clear of it.
    #[gpui::test]
    fn the_call_bar_shows_while_youre_in_a_call(cx: &mut TestAppContext) {
        let (root, cx, fixture) = window(cx, LIVE_THREAD);
        let ids = |root: &gpui::Entity<Root>, cx: &mut VisualTestContext| -> Vec<String> {
            let tree = root.read_with(cx, |r, cx| {
                use next_ui::a11y::Screen;
                r.fragment(cx)
            });
            tree.nodes.iter().filter_map(|(_, n)| n.author_id().map(str::to_string)).collect()
        };
        assert!(!ids(&root, cx).iter().any(|i| i == "call-bar"), "in no call: no bar");
        fixture.borrow_mut().join_call(LIVE_CALL).unwrap();
        draw(cx);
        draw(cx);
        let got = ids(&root, cx);
        for want in ["call-bar", "call-bar-open", "call-bar-mute", "call-bar-hand", "call-bar-leave", "call-bar-busy"] {
            assert!(got.iter().any(|i| i == want), "{want} in {got:?}");
        }
        assert!(root.update(cx, |r, cx| r.call_bar_press(bar::A_BAR_MUTE, cx)));
        assert_eq!(acts(&fixture).last(), Some(&format!("UpdateCallMember {LIVE_CALL} muted=true")));
        assert!(run(&root, cx, "view.sidebar"));
        draw(cx);
        let got = ids(&root, cx);
        assert!(got.iter().any(|i| i == "call-bar") && !got.iter().any(|i| i == "call-bar-mute"), "the pill: open and leave, {got:?}");
        // the ⌘K bar's room is the last frame's pill's
        cx.simulate_resize(gpui::size(gpui::px(900.), gpui::px(784.)));
        for _ in 0..3 {
            draw(cx);
        }
        let at = |cx: &mut VisualTestContext, id: u64| root.read_with(cx, |r, _| r.rects.borrow().get(&id).copied());
        let (pill, field) = (at(cx, bar::A_PILL).expect("the pill"), at(cx, crate::root::search::A_SEARCH_FIELD).expect("the ⌘K bar"));
        assert!(field.right() <= pill.left(), "clear of it: {field:?} {pill:?}");
        assert!(root.update(cx, |r, cx| r.call_bar_press(bar::A_PILL_LEAVE, cx)));
        draw(cx);
        assert!(mine(&fixture).is_none(), "left");
        assert!(!ids(&root, cx).iter().any(|i| i == "call-bar"), "and no pill");
    }

    /// The list's toolbar at the stills' size (a 1280 x 784 window, the sidebar hidden, the Inbox: a channel has no list):
    /// its title keeps at least TITLE_FLOOR, and the pill's clock and Leave show inside the column, its faces given way.
    /// Out of the call there's no pill (VEL-109).
    #[gpui::test]
    fn at_the_stills_size_the_pill_keeps_its_clock_and_leave(cx: &mut TestAppContext) {
        let (root, cx, fixture) = window(cx, LIVE_THREAD);
        cx.simulate_resize(gpui::size(gpui::px(1280.), gpui::px(784.)));
        draw(cx);
        fixture.borrow_mut().join_call(LIVE_CALL).unwrap();
        root.update(cx, |r, _| r.open_place(crate::root::Place::Inbox));
        assert!(run(&root, cx, "view.sidebar"));
        // the pill's look is picked by the sizes the frame before laid out
        draw(cx);
        let at = |root: &gpui::Entity<Root>, cx: &mut VisualTestContext, id: u64| root.read_with(cx, |r, _| r.rects.borrow().get(&id).copied());
        let fit = root.read_with(cx, |r, _| r.pill_fit);
        assert!(fit.look.is_some_and(|l| l != bar::PillLook::All), "the clock and Leave: {fit:?}");
        // what this frame drew (the list forgets its rects as it draws; gpui's debug_bounds keeps every frame's)
        let toolbar = at(&root, cx, A_LIST_BAR).expect("the toolbar");
        let pill = at(&root, cx, bar::A_PILL).expect("the pill");
        let clock = at(&root, cx, bar::A_PILL_CLOCK).expect("its clock");
        let leave = at(&root, cx, bar::A_PILL_LEAVE).expect("its Leave");
        assert!(at(&root, cx, bar::A_PILL_FACES).is_none(), "the faces gave way first");
        assert!(f32::from(toolbar.size.width) < 330., "the list at the stills' size: {toolbar:?}");
        // the title's box: from after the lights' room, the sidebar's switch and a gap, to a gap before the pill
        let title_starts = toolbar.left() + px(Shell::LIGHTS_ROOM + Parts::HOVER_TARGET + Space::S);
        assert!(pill.left() - px(Space::S) - title_starts >= px(TITLE_FLOOR - 0.5), "the title keeps {TITLE_FLOOR} pt: {pill:?} in {toolbar:?}");
        assert!(clock.left() >= pill.left() && leave.left() >= clock.right(), "the clock, then Leave: {clock:?} {leave:?}");
        assert!(leave.right() <= toolbar.right() - px(Space::M - 0.5), "Leave inside the column, at its end: {leave:?} in {toolbar:?}");
        let ids: Vec<String> = {
            let tree = root.read_with(cx, |r, cx| {
                use next_ui::a11y::Screen;
                r.fragment(cx)
            });
            tree.nodes.iter().filter_map(|(_, n)| n.author_id().map(str::to_string)).collect()
        };
        assert!(["call-bar", "call-bar-open", "call-bar-leave"].iter().all(|w| ids.iter().any(|i| i == w)), "the pill's clock and Leave in the tree: {ids:?}");
        // the same sizes in a list about 400 pt wide: the buttons are back; in 4 pt, none of the pill, as with no call
        let sizes = root.read_with(cx, |r, _| pill_sizes(&r.rects)).expect("measured");
        let wider = pill_fit(Some([400., sizes[1], sizes[2], sizes[3]]), 16., true);
        assert!(wider.look.is_some() && !wider.hide_buttons, "at 400 pt the pill and the buttons: {wider:?}");
        assert_eq!(pill_fit(Some([4., sizes[1], sizes[2], sizes[3]]), 16., true), PillFit::default(), "in 4 pt: nothing of it half shown");
        assert_eq!(pill_fit(None, 16., true), PillFit::default(), "not measured yet: none, for a frame");
        // out of the call: no pill
        assert!(root.update(cx, |r, cx| r.call_bar_press(bar::A_PILL_LEAVE, cx)));
        draw(cx);
        assert!(mine(&fixture).is_none(), "left");
        assert!(at(&root, cx, bar::A_PILL).is_none(), "no pill");
    }

    /// The pill's looks, the most first, as the toolbar narrows: in a channel the buttons give way after Open's chip and
    /// before the clock and Leave; where there are none, the clock and Leave go after the chip.
    #[test]
    fn the_pill_gives_way_faces_then_chip_then_buttons_then_clock_and_leave() {
        use bar::PillLook::{All, Chip, Clock};
        let (faces, clock, leave) = (60., 30., 30.);
        let fits = |width: f32, buttons: bool| pill_fit(Some([width, faces, clock, leave]), 16., buttons);
        let mut seen = vec![];
        for w in (0..=600).rev() {
            let f = fits(w as f32, true);
            if seen.last() != Some(&f) {
                seen.push(f);
            }
        }
        let fit = |look, hide_buttons| PillFit { look: Some(look), hide_buttons };
        assert_eq!(seen, [fit(All, false), fit(Chip, false), fit(Clock, false), fit(Clock, true), PillFit::default()], "in a channel");
        let mut seen = vec![];
        for w in (0..=600).rev() {
            let f = fits(w as f32, false);
            if seen.last() != Some(&f) {
                seen.push(f);
            }
        }
        assert_eq!(seen, [fit(All, false), fit(Chip, false), fit(Clock, false), PillFit::default()], "with no buttons");
        // twice the zoom: twice the room for the same points
        assert_eq!(pill_fit(Some([2. * 400., 2. * faces, 2. * clock, 2. * leave]), 32., true), fits(400., true));
    }

    /// The bar's Open brings the call's panel forward; its Leave leaves and closes that panel, as the panel's own Leave
    /// does (its pane, and the mic, stop at once).
    #[gpui::test]
    fn the_call_bars_leave_closes_the_calls_panel(cx: &mut TestAppContext) {
        let (root, cx, fixture) = window(cx, LIVE_THREAD);
        fixture.borrow_mut().join_call(LIVE_CALL).unwrap();
        draw(cx);
        assert!(root.update(cx, |r, cx| r.call_bar_press(bar::A_BAR_OPEN, cx)));
        draw(cx);
        assert_eq!(shown(&root, cx).as_deref(), Some(LIVE_CALL), "Open: forward");
        assert!(root.update(cx, |r, cx| r.call_bar_press(bar::A_BAR_LEAVE, cx)));
        assert_eq!(acts(&fixture).last(), Some(&format!("LeaveCall {LIVE_CALL}")));
        draw(cx);
        assert_eq!(shown(&root, cx), None, "Leave: its panel closed");
    }

    /// Show in Call is the post menu's first item while you're in a call, a right-click's (Swift's `full`) only.
    #[test]
    fn show_in_call_comes_first_in_a_call() {
        use crate::root::post_menu::{Facts, Run as MenuRun, items};
        let f = Facts { full: true, in_call: true, ..Default::default() };
        assert_eq!(items(&f).first().map(|i| (i.title.as_str(), i.run.clone())), Some(("Show in Call", MenuRun::ShowInCall)));
        assert!(items(&Facts { full: false, ..f.clone() }).iter().all(|i| i.run != MenuRun::ShowInCall), "not the hover's ⋯");
        assert!(items(&Facts { in_call: false, ..f }).iter().all(|i| i.run != MenuRun::ShowInCall));
    }

}
