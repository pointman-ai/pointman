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
//! Bringing a call forward is call_panel.rs's `open_call_panel` (⌥⌘3, the Call button's time, a row's Open the Call);
//! after a start or a join its `bring_calls_forward` takes the board's `take_call_open` itself.
//!
//! A child module of root.rs, so it reaches the window's own fields.

use std::rc::Rc;

use gpui::{AnyElement, App, Context, Corner, Edges, Keystroke, Pixels, Point, Window, anchored, point, prelude::*, px};
use next_board::calls::{self as board_calls, CallStore, Phase, Toggle};
use next_call::start::{self, Asked, Click, Picker};
use next_theme::palette;
use next_ui::accesskit::{Node, NodeId};

use super::Root;

/// ⇧⌘H in an archived thread with no call (StartCall refuses one, MB-638)
pub const UNARCHIVE: &str = "Unarchive the thread to start a call in it";
/// core's line for a start it turned down (the board's `take_refused`): it goes in the picker's note
pub const START_REFUSED: &str = "Couldn't start the call";
/// what a join that fails says
pub const JOIN_FAILED: &str = "Couldn't join the call";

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

    /// CallToggle.run: leave the call you're in; else join the thread's live call; else the picker (under the Call
    /// button at `at`, else over the window). False: no thread and no call.
    pub(super) fn toggle_call(&mut self, thread: Option<String>, at: Option<Point<Pixels>>, cx: &mut Context<Self>) -> bool {
        let Some(s) = self.call_store() else {
            self.status = board_calls::NOT_ON_BOARD.into();
            cx.notify();
            return true;
        };
        match s.toggle(thread.as_deref()) {
            Some(Toggle::Leave(_)) => {
                self.call_start = None;
                self.board.borrow_mut().leave_call();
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
            let title = b.channels().iter().flat_map(|c| b.threads(&c.id)).find(|t| t.id == thread).map(|t| t.title.clone());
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
        let on: Rc<dyn Fn(Click, &mut Window, &mut App)> = Rc::new(move |c, _, cx| {
            let _ = me.update(cx, |r, cx| r.call_start_click(c, cx));
        });
        let card = start::element(k, &p, &self.rects, next_board::unix_now(), on);
        Some(match k.at {
            Some(at) => anchored()
                .anchor(Corner::TopRight)
                .position(point(at.x, at.y + px(4.)))
                .snap_to_window_with_margin(Edges::all(px(8.)))
                .child(card)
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
}
