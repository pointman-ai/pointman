//! A call's panel beside its thread (VEL-109; ios/MessageBoard/Panes/PaneCallView.swift, as the Mac draws it): how the
//! call's going, its faces (a speaking ring, a hand, your own mute; a busy agent dimmed with its run and Force Invite),
//! its captions, what's shown in it, and its controls: Mute, Raise Hand, Invite, Leave (Close once it has ended) and
//! End for All. keys.toml's `call.*` while the panel has the keys: M, H, I, → ← (J K) to pick a face, F to
//! force-invite the busy one picked, ⌥⇧⌘H to end it for everyone.
//!
//! It draws from the Board: the call as core has it (`calls()`) and its pane as this device has it (`call_feed`): the
//! path, who's in, the captions, your mute and hand there. A panel for a call this device didn't start or join here
//! (a saved layout brought it back) opens nothing and offers Join, so no mic goes on unasked.
//!
//! Not here yet: shares on the stage, the Share… menu and its keys (piece 8), and what's shown drawn as its blocks
//! (its words only for now).
//!
//! Node ids 300_000 to 309_999.

use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, App, Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight, IntoElement, KeyDownEvent, Render, SharedString, Window,
    div, prelude::*,
};
use next_actions::{Keys, Outcome, Stroke};
use next_board::call_room::{FeedNow, PathState, RoomMember, Shown};
use next_board::calls::{self, Call, CallStore, Phase};
use next_board::{CallFeed, SharedBoard, pb};
use next_theme::tokens::{Fill, Radius, Space, TypeStyle, Typed, alpha, pt};
use next_theme::{Palette, icon, palette};
use next_ui::a11y::{self, Fragment, Screen};
use next_ui::accesskit::{self, Action as A11yAction, Node, NodeId, Role};
use next_ui::{Rects, arect, forget, track};

pub const A_ROOT: u64 = 300_000;
const A_STATUS: u64 = 300_001;
const A_FACES: u64 = 300_002;
const A_CAPTIONS: u64 = 300_003;
const A_SHOWN: u64 = 300_004;
const A_NOTE: u64 = 300_005;
const A_NOT_JOINED: u64 = 300_006;
const A_INVITE_LIST: u64 = 300_007;
const A_ASK: u64 = 300_008;
/// the controls, in `CONTROLS`' order
const A_CONTROL0: u64 = 300_010;
/// a face: + its place
const A_FACE0: u64 = 300_100;
/// a caption: + its place among those shown
const A_CAPTION0: u64 = 300_300;
/// an invite picker's row: + its place
const A_INVITE0: u64 = 300_600;
const A_END: u64 = 310_000;
const FACES: usize = 100;
const CAPTIONS: usize = 200;
const INVITES: usize = 200;

/// keys.toml's place for these keys
pub const PLACE: &str = "call";
/// the `call.*` actions this panel does (share's are piece 8's)
pub const RUNS: [&str; 8] = ["call.mute", "call.hand", "call.leave", "call.end", "call.invite", "call.next_face", "call.previous_face", "call.force_invite"];

/// How often it looks at the call again: the faces' rings and the captions come this often, the clock each second.
const LOOK: Duration = Duration::from_millis(150);

// ---- Swift's words (PaneCallView.swift)

pub const NOT_JOINED_TITLE: &str = "Not in this call here";
pub const NOT_JOINED_NOTE: &str = "A call opens only when you start or join it on this device.";
pub const NO_CAPTIONS: &str = "Captions show here as people talk.";
pub const NOBODY_TO_INVITE: &str = "Every agent here is in the call or asked already.";
pub const INVITE_TITLE: &str = "Invite an agent";
pub const FORCE_NOTE: &str = "Its run stops as your Stop would, and its thread says why. It joins as soon as the run has ended.";
pub const TRANSCRIBED_HELP: &str = "Its words are kept in the thread when it ends. No sound is kept.";

/// The question Force Invite asks first.
pub fn force_title(handle: &str) -> String {
    format!("Stop @{handle}'s run and bring it into the call?")
}

/// What the panel asks of the window it's in.
#[derive(Clone, Debug, PartialEq)]
pub enum CallEvent {
    /// close the panel (Leave, Close)
    Close,
}

// ---- what it shows, as plain values

/// A busy agent's face (VOICE-40): asked in, finishing a run.
#[derive(Clone, Debug, PartialEq)]
pub struct Busy {
    /// `mem_N`
    pub agent: String,
    /// "Busy: finishing a run", "Stopping its run to join", "Joining"
    pub words: String,
    /// Force Invite still can: its run's going and nobody here stopped it yet
    pub forceable: bool,
}

/// One face in the call: someone in it, or a busy agent asked in.
#[derive(Clone, Debug, PartialEq)]
pub struct Face {
    pub handle: String,
    /// "You", or their name
    pub name: String,
    pub me: bool,
    pub agent: bool,
    pub speaking: bool,
    pub hand: bool,
    /// your own mic off (only yours shows)
    pub muted: bool,
    pub busy: Option<Busy>,
}

/// What the panel looks at, read once a draw.
#[derive(Clone, Default)]
pub struct Look {
    pub store: CallStore,
    pub call: Option<Call>,
    /// its pane, as this device has it; None while it opens (or for a call not joined here)
    pub feed: Option<FeedNow>,
    /// your handle
    pub me: String,
    pub members: Vec<pb::Member>,
}

impl Look {
    /// Read from the board, for `call`.
    pub fn of(board: &SharedBoard, call: &str) -> (Look, Option<Arc<dyn CallFeed>>) {
        let b = board.borrow();
        let store = b.calls().unwrap_or_default();
        let feed = b.call_feed(call);
        let look = Look { call: store.call(call).cloned(), feed: feed.as_ref().map(|f| f.now()), me: b.me(), members: b.members(), store };
        (look, feed)
    }

    /// this device started or joined it here, and its node has it: its pane may open
    pub fn joined_here(&self) -> bool {
        self.call.as_ref().is_some_and(|c| self.store.may_open(&c.id))
    }

    pub fn phase(&self) -> Phase {
        match (&self.call, self.feed.as_ref().and_then(|f| f.room.ended())) {
            (_, Some(_)) => Phase::Ended,
            (Some(c), None) => calls::phase(c),
            (None, None) => Phase::Ended,
        }
    }

    pub fn live(&self) -> bool {
        self.phase() == Phase::Live
    }

    /// "You" for you, else their name as the board has it, else "@handle"
    pub fn name(&self, handle: &str) -> String {
        if handle == self.me {
            return "You".into();
        }
        self.members.iter().find(|m| m.handle == handle && !m.name.is_empty()).map(|m| m.name.clone()).unwrap_or_else(|| format!("@{handle}"))
    }

    fn handle_of(&self, id: &str) -> String {
        self.members.iter().find(|m| m.id == id).map(|m| m.handle.clone()).unwrap_or_else(|| id.to_string())
    }

    /// The faces (CallFaces): who's in it as its pane says (you first while you're not listed yet and it hasn't
    /// ended), then the busy agents.
    pub fn faces(&self) -> Vec<Face> {
        let ended = self.phase() == Phase::Ended;
        let empty = Vec::new();
        let room: &[RoomMember] = self.feed.as_ref().map(|f| f.room.members()).unwrap_or(&empty);
        let (muted, hand) = self.feed.as_ref().map(|f| (f.muted, f.hand)).unwrap_or_default();
        let mut out: Vec<Face> = vec![];
        if !ended && !room.iter().any(|m| m.handle == self.me) && !self.me.is_empty() {
            out.push(Face { handle: self.me.clone(), name: "You".into(), me: true, agent: false, speaking: false, hand, muted, busy: None });
        }
        for m in room {
            let me = m.handle == self.me;
            out.push(Face {
                handle: m.handle.clone(),
                name: self.name(&m.handle),
                me,
                agent: m.role == next_board::call_room::Role::Agent,
                speaking: m.speaking,
                hand: if me { hand } else { m.hand },
                muted: me && muted,
                busy: None,
            });
        }
        if let Some(c) = &self.call {
            for w in calls::busy(c) {
                let agent = calls::wait_agent(w).to_string();
                let handle = self.handle_of(&agent);
                if out.iter().any(|f| f.handle == handle) {
                    continue;
                }
                let stopping = self.store.forced().contains(&agent);
                let forceable = w.run.as_option().is_some() && !stopping;
                let words = calls::busy_words(w, stopping, None);
                out.push(Face { name: self.name(&handle), handle, me: false, agent: true, speaking: false, hand: false, muted: false, busy: Some(Busy { agent, words, forceable }) });
            }
        }
        out
    }

    /// The invite picker's rows (CallInvite): the busy agents first, then every agent not in the call nor asked in
    /// already, by handle. Sessions, the despawned and the Mac's own aren't asked.
    pub fn invitable(&self) -> (Vec<Face>, Vec<pb::Member>) {
        let busy: Vec<Face> = self.faces().into_iter().filter(|f| f.busy.is_some()).collect();
        let Some(c) = &self.call else { return (busy, vec![]) };
        let mut rest: Vec<pb::Member> = self
            .members
            .iter()
            .filter(|m| m.kind == pb::member::Kind::KIND_AGENT && m.handle != "mac")
            .filter(|m| m.despawned_at.as_option().is_none() && m.session.as_option().is_none())
            .filter(|m| calls::member(c, &m.id).is_none() && !c.agents.iter().any(|a| a.id == m.id))
            .cloned()
            .collect();
        rest.sort_by(|a, b| a.handle.cmp(&b.handle));
        (busy, rest)
    }

    /// The status line's word and tone: "Call" before a path, "Live" with one, "Ended".
    pub fn status(&self) -> (&'static str, Dot) {
        match (self.phase(), &self.feed) {
            (Phase::Ended, _) => ("Ended", Dot::Grey),
            (_, Some(f)) if matches!(f.path, PathState::Attached { .. }) => ("Live", Dot::Green),
            _ => ("Call", Dot::Warm),
        }
    }

    /// The line beside it: the clock and the path, how it ended, or what the pane's waiting on.
    pub fn line(&self, now: i64) -> String {
        let machine = self.call.as_ref().map(calls::machine_of).unwrap_or("");
        match &self.feed {
            Some(f) => f.line(now, machine, &self.me, &|h| self.name(h)),
            None if self.phase() == Phase::Ended => "The call ended.".into(),
            None => "connecting…".into(),
        }
    }

    /// The note under the faces (PaneCall.swift's `note`): how it ended, else why the pane closed, else why the sound
    /// can't go, else the no-path line.
    pub fn note(&self) -> Option<String> {
        let f = self.feed.as_ref()?;
        if let Some(e) = f.room.ended() {
            return Some(next_board::call_room::ended_note(e, &self.me, &|h| self.name(h)));
        }
        if let Some(c) = f.closed.as_ref().filter(|c| c.as_str() != "closed") {
            return Some(c.clone());
        }
        if let Some(s) = &f.sound_problem {
            return Some(s.clone());
        }
        match &f.path {
            PathState::NoPath { problem } => Some(problem.clone().unwrap_or_else(|| "No direct path yet: it keeps trying.".into())),
            _ => None,
        }
    }
}

/// The status line's dot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dot {
    /// no path yet
    Warm,
    Green,
    Grey,
}

/// → or ← (J, K) from the face picked: round the ends; with none picked, the first or the last.
pub fn next_face(faces: &[Face], picked: Option<&str>, forward: bool) -> Option<String> {
    if faces.is_empty() {
        return None;
    }
    let n = faces.len();
    let at = picked.and_then(|h| faces.iter().position(|f| f.handle == h));
    let i = match (at, forward) {
        (None, true) => 0,
        (None, false) => n - 1,
        (Some(i), true) => (i + 1) % n,
        (Some(i), false) => (i + n - 1) % n,
    };
    Some(faces[i].handle.clone())
}

/// F's agent (PaneCallView.swift 580-592): the busy face picked, else the only busy one; else why there's none.
pub fn force_target<'a>(faces: &'a [Face], picked: Option<&str>) -> Result<&'a Face, String> {
    if let Some(f) = picked.and_then(|h| faces.iter().find(|f| f.handle == h)) {
        return match &f.busy {
            Some(b) if b.forceable => Ok(f),
            Some(_) => Err(format!("@{} is on its way in", f.handle)),
            None => Err(format!("@{} isn't busy", f.handle)),
        };
    }
    let busy: Vec<&Face> = faces.iter().filter(|f| f.busy.as_ref().is_some_and(|b| b.forceable)).collect();
    match busy.as_slice() {
        [one] => Ok(one),
        [] => Err("Nobody here is busy".into()),
        _ => Err("Select a busy face first (→)".into()),
    }
}

/// What a shown block says, for now: its words (a text block's), else what it is.
pub fn shown_words(s: &Shown) -> String {
    let b = &s.block;
    if let Some(t) = b.get("text").and_then(|t| t.get("markdown")).and_then(|m| m.as_str()) {
        return t.to_string();
    }
    for (key, what) in [("chart", "A chart"), ("list", "A list"), ("files", "A file"), ("code", "Code"), ("layout", "A layout")] {
        if b.get(key).is_some() {
            return what.into();
        }
    }
    "Something shown".into()
}

/// "You showed", "Velocity is showing"
pub fn shown_by(look: &Look, s: &Shown) -> String {
    match s.handle.as_deref() {
        Some(h) if h == look.me => "You showed".into(),
        Some(h) => format!("{} is showing", look.name(h)),
        None => "Shown".into(),
    }
}

/// A control under the call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Control {
    Mute,
    Hand,
    Invite,
    Leave,
    End,
}

const CONTROLS: [Control; 5] = [Control::Mute, Control::Hand, Control::Invite, Control::Leave, Control::End];

impl Control {
    /// its words now, its symbol, its identifier, and its key's action
    fn face(self, look: &Look) -> (&'static str, &'static str, &'static str, &'static str) {
        let (muted, hand) = look.feed.as_ref().map(|f| (f.muted, f.hand)).unwrap_or_default();
        let ended = look.phase() == Phase::Ended;
        match self {
            Control::Mute if muted => ("Unmute", "mic.slash.fill", "call-mute", "call.mute"),
            Control::Mute => ("Mute", "mic.fill", "call-mute", "call.mute"),
            Control::Hand if hand => ("Lower Hand", "hand.raised.slash", "call-hand", "call.hand"),
            Control::Hand => ("Raise Hand", "hand.raised", "call-hand", "call.hand"),
            Control::Invite => ("Invite", "person.badge.plus", "call-invite", "call.invite"),
            Control::Leave if ended => ("Close", "xmark", "call-close", "call.leave"),
            Control::Leave => ("Leave", "phone.down.fill", "call-leave", "call.leave"),
            Control::End => ("End for All", "phone.down.circle", "call-end", "call.end"),
        }
    }

    /// shown now: once it has ended, only Close
    fn shown(self, look: &Look) -> bool {
        look.phase() != Phase::Ended || self == Control::Leave
    }

    /// pressable now: all but Leave only while it's live
    fn enabled(self, look: &Look) -> bool {
        self == Control::Leave || look.live()
    }
}

// ---- the panel

pub struct CallView {
    board: SharedBoard,
    /// the call it shows (`call_N`)
    pub call: String,
    keys: Keys,
    focus: FocusHandle,
    rects: Rects,
    /// the face picked by → ← (J K), by handle
    pub picked: Option<String>,
    /// the invite picker is open
    pub inviting: bool,
    /// Force Invite's question is open, for this agent: (`mem_N`, its handle)
    pub asking: Option<(String, String)>,
    /// a line under the controls: what didn't go, or why F did nothing
    pub said: Option<String>,
    /// the time the clock counts to (unix seconds); None: the clock's
    pub now: Option<i64>,
    /// the board's and the pane's counts as last drawn, and the second the clock last showed
    seen: (u64, u64, i64),
    _look: gpui::Task<()>,
}

impl EventEmitter<CallEvent> for CallView {}

/// The panel for `call`.
pub fn view(board: SharedBoard, call: &str, cx: &mut App) -> Entity<CallView> {
    let call = call.to_string();
    cx.new(|cx| CallView::new(board, call, cx))
}

fn unix_now() -> i64 {
    next_board::unix_now()
}

impl CallView {
    pub fn new(board: SharedBoard, call: String, cx: &mut Context<Self>) -> CallView {
        let mut keys = Keys::builtin();
        keys.adopt(&board.borrow().your_keys());
        let look = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(LOOK).await;
                let Ok(()) = this.update(cx, |v, cx| {
                    if v.moved() {
                        cx.notify();
                    }
                }) else {
                    break;
                };
            }
        });
        CallView { board, call, keys, focus: cx.focus_handle(), rects: Rects::default(), picked: None, inviting: false, asking: None, said: None, now: None, seen: (0, 0, 0), _look: look }
    }

    /// Whether anything it draws has moved since it last drew: the board's calls, the pane's, the clock's second.
    fn moved(&self) -> bool {
        let b = self.board.borrow();
        let feed = b.call_feed(&self.call).map(|f| f.version()).unwrap_or(0);
        (b.version(), feed, self.now()) != self.seen
    }

    fn now(&self) -> i64 {
        self.now.unwrap_or_else(unix_now)
    }

    pub fn look(&self) -> Look {
        Look::of(&self.board, &self.call).0
    }

    fn feed(&self) -> Option<Arc<dyn CallFeed>> {
        self.board.borrow().call_feed(&self.call)
    }

    /// Your keys read again (`app.keys.*`).
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        self.keys.adopt(&self.board.borrow().your_keys());
        cx.notify();
    }

    /// The keys to the panel.
    pub fn take_keys(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus);
        cx.notify();
    }

    pub fn has_keys(&self, window: &Window, _cx: &App) -> bool {
        self.focus.is_focused(window)
    }

    fn say(&mut self, words: impl Into<String>, cx: &mut Context<Self>) {
        self.said = Some(words.into());
        cx.notify();
    }

    /// Mute or unmute: the pane at once (nothing of yours goes up), then core, so every device and the node know.
    pub fn mute(&mut self, cx: &mut Context<Self>) {
        let look = self.look();
        if !look.live() {
            return;
        }
        let on = !look.feed.as_ref().is_some_and(|f| f.muted);
        if let Some(f) = self.feed() {
            f.set_muted(on);
        }
        self.board.borrow_mut().set_call_muted(on);
        cx.notify();
    }

    /// Raise or lower your hand, the same way.
    pub fn hand(&mut self, cx: &mut Context<Self>) {
        let look = self.look();
        if !look.live() {
            return;
        }
        let up = !look.feed.as_ref().is_some_and(|f| f.hand);
        if let Some(f) = self.feed() {
            f.set_hand(up);
        }
        self.board.borrow_mut().set_call_hand(up);
        cx.notify();
    }

    /// Leave (or Close, once it has ended): the panel and its pane close, then core hears.
    pub fn leave(&mut self, cx: &mut Context<Self>) {
        let mine = self.board.borrow().calls().is_some_and(|s| s.mine().is_some_and(|m| m.id == self.call));
        if mine {
            self.board.borrow_mut().leave_call();
        }
        cx.emit(CallEvent::Close);
    }

    /// End for All: no question first, as Swift's.
    pub fn end(&mut self, cx: &mut Context<Self>) {
        if !self.look().live() {
            return;
        }
        let ended = self.board.borrow_mut().end_call();
        if let Err(e) = ended {
            self.say(format!("Couldn't end the call: {e}"), cx);
        }
    }

    /// Join, from a panel a saved layout brought back.
    pub fn join(&mut self, cx: &mut Context<Self>) {
        let joined = self.board.borrow_mut().join_call(&self.call);
        if let Err(e) = joined {
            self.say(format!("Couldn't join the call: {e}"), cx);
        }
        cx.notify();
    }

    /// The invite picker, open or shut.
    pub fn invite(&mut self, cx: &mut Context<Self>) {
        if !self.look().live() {
            return;
        }
        self.inviting = !self.inviting;
        cx.notify();
    }

    /// One agent invited from the picker; it stays open while its run is what's in the way.
    pub fn invite_one(&mut self, agent: &str, handle: &str, cx: &mut Context<Self>) {
        let asked = self.board.borrow_mut().invite_to_call(&[agent.to_string()], false);
        match asked {
            Ok(()) => self.inviting = false,
            Err(e) => self.said = Some(format!("Couldn't invite @{handle}: {e}")),
        }
        cx.notify();
    }

    /// Force Invite asks first; the picker closes and the panel asks.
    pub fn ask_force(&mut self, agent: &str, handle: &str, cx: &mut Context<Self>) {
        self.inviting = false;
        self.asking = Some((agent.to_string(), handle.to_string()));
        cx.notify();
    }

    /// Its answer: yes stops the run and brings the agent in; no leaves it be.
    pub fn answer_force(&mut self, yes: bool, cx: &mut Context<Self>) {
        let Some((agent, _)) = self.asking.take() else { return };
        if yes {
            let asked = self.board.borrow_mut().invite_to_call(&[agent], true);
            if let Err(e) = asked {
                self.said = Some(format!("Couldn't bring it in: {e}"));
            }
        }
        cx.notify();
    }

    /// F: the busy face picked, else the only busy one; else it says why not.
    pub fn force(&mut self, cx: &mut Context<Self>) {
        let look = self.look();
        if !look.live() {
            return;
        }
        let faces = look.faces();
        match force_target(&faces, self.picked.as_deref()) {
            Ok(f) => {
                let agent = f.busy.as_ref().map(|b| b.agent.clone()).unwrap_or_default();
                let handle = f.handle.clone();
                self.ask_force(&agent, &handle, cx);
            }
            Err(why) => self.say(why, cx),
        }
    }

    fn move_face(&mut self, forward: bool, cx: &mut Context<Self>) {
        let faces = self.look().faces();
        self.picked = next_face(&faces, self.picked.as_deref(), forward);
        cx.notify();
    }

    /// keys.toml's `call.*` it does. False: not one of its own, or the question's open.
    pub fn run(&mut self, id: &str, _window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.asking.is_some() {
            return false;
        }
        match id {
            "call.mute" => self.mute(cx),
            "call.hand" => self.hand(cx),
            "call.leave" => self.leave(cx),
            "call.end" => self.end(cx),
            "call.invite" => self.invite(cx),
            "call.next_face" => self.move_face(true, cx),
            "call.previous_face" => self.move_face(false, cx),
            "call.force_invite" => self.force(cx),
            _ => return false,
        }
        true
    }

    fn on_key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // the question first: ↩ says yes, Esc no (Force Invite is its default button)
        if self.asking.is_some() {
            match e.keystroke.key.as_str() {
                "enter" => self.answer_force(true, cx),
                "escape" => self.answer_force(false, cx),
                _ => return,
            }
            cx.stop_propagation();
            return;
        }
        if self.inviting && e.keystroke.key == "escape" {
            self.inviting = false;
            cx.notify();
            cx.stop_propagation();
            return;
        }
        let Some(stroke) = Stroke::from_gpui(&e.keystroke) else { return };
        match self.keys.feed(&stroke, PLACE, false, false, Instant::now()) {
            Outcome::Act(id) => {
                if self.run(&id, window, cx) {
                    cx.stop_propagation();
                }
            }
            Outcome::Hold => cx.stop_propagation(),
            Outcome::Pass => {}
        }
    }
}

/// Whether a key is the panel's own while it has the keys, so the window lets it through: one of the `call.*` it does
/// (as you've set them), or ↩ and Esc while it asks.
pub fn owns(ks: &gpui::Keystroke, v: &CallView, window: &Window, cx: &App) -> bool {
    if !v.has_keys(window, cx) {
        return false;
    }
    if (v.asking.is_some() || v.inviting) && (ks.key == "escape" || (v.asking.is_some() && ks.key == "enter")) {
        return true;
    }
    let Some(stroke) = Stroke::from_gpui(ks) else { return false };
    let alone = vec![stroke];
    RUNS.iter().flat_map(|id| v.keys.keys(id)).any(|t| t.steps == alone)
}

// ---- drawing

fn dot_color(d: Dot, p: &Palette) -> gpui::Rgba {
    match d {
        Dot::Warm => p.warm,
        Dot::Green => p.done,
        Dot::Grey => p.faint,
    }
}

/// a face's size: 68 pt, 52 with more than 6
fn face_size(n: usize) -> f32 {
    if n > 6 { 52. } else { 68. }
}

/// the first letters of a name, for a face with no picture
fn initials(name: &str) -> String {
    name.trim_start_matches('@').split(|c: char| c.is_whitespace() || c == '-' || c == '_').filter_map(|w| w.chars().next()).take(2).collect::<String>().to_uppercase()
}

impl CallView {
    fn status_el(&self, look: &Look, p: &Palette) -> AnyElement {
        let (word, dot) = look.status();
        div()
            .relative()
            .flex()
            .items_center()
            .gap(pt(Space::S))
            .child(track(&self.rects, A_STATUS))
            .child(div().w(pt(8.)).h(pt(8.)).rounded_full().bg(dot_color(dot, p)))
            .child(div().typed(TypeStyle::Headline, p).child(word))
            .child(div().typed(TypeStyle::Caption, p).text_color(p.dim).child(look.line(self.now())))
            .child(div().flex_1())
            .child(
                div()
                    .px(pt(Space::S))
                    .py(pt(Space::XXS))
                    .rounded(pt(Radius::CHIP))
                    .bg(alpha(p.alert, Fill::CHIP))
                    .typed(TypeStyle::Caption2, p)
                    .text_color(p.alert)
                    .child("Transcribed"),
            )
            .into_any_element()
    }

    fn face_el(&self, i: usize, f: &Face, size: f32, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let picked = self.picked.as_deref() == Some(f.handle.as_str());
        let handle = f.handle.clone();
        let ring = if f.speaking { Some((p.done, 3.)) } else if picked { Some((p.accent, 2.)) } else { None };
        let mut disc = div()
            .relative()
            .w(pt(size))
            .h(pt(size))
            .rounded_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(alpha(p.accent, Fill::CHIP))
            .typed(TypeStyle::Title3, p)
            .child(initials(&f.name));
        if let Some((c, w)) = ring {
            disc = disc.border(pt(w)).border_color(c);
        }
        if f.hand {
            disc = disc.child(div().absolute().top(pt(-2.)).right(pt(-2.)).child("✋"));
        }
        if f.muted {
            disc = disc.child(div().absolute().bottom(pt(0.)).right(pt(0.)).child(icon("mic.slash.fill").size(12.).color(p.alert)));
        }
        let mut col = div()
            .id(SharedString::from(format!("call-face-{}", f.handle)))
            .relative()
            .flex()
            .flex_col()
            .items_center()
            .gap(pt(Space::XS))
            .w(pt(size + 24.))
            .when(f.busy.is_some(), |d| d.opacity(0.45))
            .cursor_pointer()
            .on_click(cx.listener(move |v, _, window, cx| {
                v.picked = Some(handle.clone());
                window.focus(&v.focus);
                cx.notify();
            }))
            .when(i < FACES, |d| d.child(track(&self.rects, A_FACE0 + i as u64)))
            .child(disc)
            .child(div().typed(TypeStyle::Caption, p).when(f.speaking, |d| d.font_weight(FontWeight::SEMIBOLD)).child(f.name.clone()));
        if let Some(b) = &f.busy {
            col = col.child(div().typed(TypeStyle::Caption2, p).text_color(p.dim).child(b.words.clone()));
            if b.forceable {
                let (agent, h) = (b.agent.clone(), f.handle.clone());
                col = col.child(
                    div()
                        .id(SharedString::from(format!("call-force-{}", f.handle)))
                        .px(pt(Space::S))
                        .rounded(pt(Radius::CHIP))
                        .bg(alpha(p.warm, Fill::CHIP))
                        .typed(TypeStyle::Caption2, p)
                        .cursor_pointer()
                        .on_click(cx.listener(move |v, _, _, cx| v.ask_force(&agent, &h, cx)))
                        .child("Force Invite"),
                );
            }
        }
        col.into_any_element()
    }

    fn captions_el(&self, look: &Look, p: &Palette) -> AnyElement {
        let caps = look.feed.as_ref().map(|f| f.room.captions().to_vec()).unwrap_or_default();
        let mut col = div().id("call-captions").relative().flex().flex_col().gap(pt(Space::XS)).overflow_y_scroll().flex_1().min_h_0().child(track(&self.rects, A_CAPTIONS));
        if caps.is_empty() {
            col = col.child(div().typed(TypeStyle::Callout, p).text_color(p.dim).child(NO_CAPTIONS));
        }
        let skip = caps.len().saturating_sub(CAPTIONS);
        for (i, c) in caps.iter().skip(skip).enumerate() {
            let text = if c.cut { format!("{} —", c.text) } else { c.text.clone() };
            col = col.child(
                div()
                    .relative()
                    .child(track(&self.rects, A_CAPTION0 + i as u64))
                    .typed(TypeStyle::Callout, p)
                    .child(div().flex().gap(pt(Space::S)).child(div().font_weight(FontWeight::BOLD).child(look.name(&c.handle))).child(div().when(!c.r#final, |d| d.text_color(p.dim)).child(text))),
            );
        }
        col.into_any_element()
    }

    fn shown_el(&self, look: &Look, p: &Palette) -> Option<AnyElement> {
        let shown = look.feed.as_ref().map(|f| f.room.shown().to_vec()).unwrap_or_default();
        if shown.is_empty() {
            return None;
        }
        let mut col = div().relative().flex().flex_col().gap(pt(Space::S)).child(track(&self.rects, A_SHOWN));
        for s in shown.iter().rev().take(4) {
            col = col.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(pt(Space::XXS))
                    .p(pt(Space::S))
                    .rounded(pt(Radius::CARD))
                    .bg(alpha(p.accent, Fill::CARD))
                    .child(div().typed(TypeStyle::Caption, p).text_color(p.dim).child(shown_by(look, s)))
                    .child(div().typed(TypeStyle::Callout, p).child(shown_words(s))),
            );
        }
        Some(col.into_any_element())
    }

    fn controls_el(&self, look: &Look, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let mut row = div().flex().flex_wrap().items_center().justify_center().gap(pt(Space::S));
        for (i, c) in CONTROLS.iter().copied().enumerate() {
            if !c.shown(look) {
                continue;
            }
            let (words, symbol, id, action) = c.face(look);
            let on = c.enabled(look);
            let lit = match c {
                Control::Mute => look.feed.as_ref().is_some_and(|f| f.muted),
                Control::Hand => look.feed.as_ref().is_some_and(|f| f.hand),
                _ => false,
            };
            let red = matches!(c, Control::Leave | Control::End) && look.phase() != Phase::Ended;
            let tint = if red { p.alert } else { p.accent };
            let key = self.keys.label(action);
            let help: SharedString = if key.is_empty() { words.into() } else { format!("{words} ({key})").into() };
            row = row.child(
                div()
                    .id(id)
                    .relative()
                    .flex()
                    .items_center()
                    .gap(pt(Space::XS))
                    .px(pt(Space::M))
                    .py(pt(Space::XS))
                    .rounded(pt(Radius::CONTROL))
                    .bg(alpha(tint, if lit || red { Fill::CHIP * 1.6 } else { Fill::CHIP }))
                    .text_color(if red { p.alert } else { p.text })
                    .typed(TypeStyle::Callout, p)
                    .when(!on, |d| d.opacity(0.4))
                    .when(on, |d| {
                        d.cursor_pointer().on_click(cx.listener(move |v, _, window, cx| {
                            window.focus(&v.focus);
                            match c {
                                Control::Mute => v.mute(cx),
                                Control::Hand => v.hand(cx),
                                Control::Invite => v.invite(cx),
                                Control::Leave => v.leave(cx),
                                Control::End => v.end(cx),
                            }
                        }))
                    })
                    .tooltip(next_ui::tip::tip(help))
                    .child(track(&self.rects, A_CONTROL0 + i as u64))
                    .child(icon(symbol).size(13.).color(if red { p.alert } else { p.text }))
                    .child(words),
            );
        }
        row.into_any_element()
    }

    fn invite_el(&self, look: &Look, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let (busy, rest) = look.invitable();
        let mut list = div()
            .id("call-invite-list")
            .relative()
            .flex()
            .flex_col()
            .gap(pt(Space::XXS))
            .p(pt(Space::S))
            .rounded(pt(Radius::CARD))
            .bg(p.surface)
            .border_1()
            .border_color(p.edge)
            .max_h(pt(320.))
            .overflow_y_scroll()
            .child(track(&self.rects, A_INVITE_LIST))
            .child(div().typed(TypeStyle::Headline, p).child(INVITE_TITLE));
        let mut n = 0;
        for f in &busy {
            let Some(b) = &f.busy else { continue };
            let (agent, h) = (b.agent.clone(), f.handle.clone());
            list = list.child(
                div()
                    .id(SharedString::from(format!("call-invite-busy-{}", f.handle)))
                    .relative()
                    .flex()
                    .items_center()
                    .gap(pt(Space::S))
                    .child(track(&self.rects, A_INVITE0 + n as u64))
                    .child(div().opacity(0.45).child(icon("clock").size(12.).color(p.dim)))
                    .child(div().typed(TypeStyle::Callout, p).child(format!("{} @{}", f.name, f.handle)))
                    .child(div().typed(TypeStyle::Caption, p).text_color(p.dim).child(b.words.clone()))
                    .child(div().flex_1())
                    .when(b.forceable, |d| {
                        d.child(
                            div()
                                .id(SharedString::from(format!("call-force-{}", f.handle)))
                                .px(pt(Space::S))
                                .rounded(pt(Radius::CHIP))
                                .bg(alpha(p.warm, Fill::CHIP))
                                .typed(TypeStyle::Caption, p)
                                .cursor_pointer()
                                .on_click(cx.listener(move |v, _, _, cx| v.ask_force(&agent, &h, cx)))
                                .child("Force Invite"),
                        )
                    }),
            );
            n += 1;
        }
        if !busy.is_empty() && !rest.is_empty() {
            list = list.child(div().h(pt(1.)).bg(p.edge));
        }
        for m in rest.iter().take(INVITES.saturating_sub(n)) {
            let (agent, h) = (m.id.clone(), m.handle.clone());
            let name = if m.name.is_empty() { format!("@{}", m.handle) } else { format!("{} @{}", m.name, m.handle) };
            list = list.child(
                div()
                    .id(SharedString::from(format!("call-invite-{}", m.handle)))
                    .relative()
                    .px(pt(Space::XS))
                    .py(pt(Space::XXS))
                    .rounded(pt(Radius::CONTROL))
                    .typed(TypeStyle::Callout, p)
                    .cursor_pointer()
                    .on_click(cx.listener(move |v, _, _, cx| v.invite_one(&agent, &h, cx)))
                    .child(track(&self.rects, A_INVITE0 + n as u64))
                    .child(name),
            );
            n += 1;
        }
        if n == 0 {
            list = list.child(div().typed(TypeStyle::Callout, p).text_color(p.dim).child(NOBODY_TO_INVITE));
        }
        list.into_any_element()
    }

    fn ask_el(&self, handle: &str, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let button = |id: &'static str, words: &'static str, default: bool, yes: bool, cx: &mut Context<Self>| {
            div()
                .id(id)
                .px(pt(Space::M))
                .py(pt(Space::XS))
                .rounded(pt(Radius::CONTROL))
                .bg(if default { p.accent } else { alpha(p.accent, Fill::CHIP) })
                .text_color(if default { p.ink } else { p.text })
                .typed(TypeStyle::Callout, p)
                .cursor_pointer()
                .on_click(cx.listener(move |v, _, _, cx| v.answer_force(yes, cx)))
                .child(words)
        };
        div()
            .relative()
            .flex()
            .flex_col()
            .gap(pt(Space::S))
            .p(pt(Space::M))
            .rounded(pt(Radius::CARD))
            .bg(p.surface)
            .border_1()
            .border_color(p.edge)
            .child(track(&self.rects, A_ASK))
            .child(div().typed(TypeStyle::Headline, p).child(force_title(handle)))
            .child(div().typed(TypeStyle::Callout, p).text_color(p.dim).child(FORCE_NOTE))
            .child(div().flex().justify_end().gap(pt(Space::S)).child(button("call-force-cancel", "Cancel", false, false, cx)).child(button("call-force-yes", "Force Invite", true, true, cx)))
            .into_any_element()
    }

    fn not_joined_el(&self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let action = |id: &'static str, words: &'static str, join: bool, cx: &mut Context<Self>| {
            div()
                .id(id)
                .px(pt(Space::M))
                .py(pt(Space::XS))
                .rounded(pt(Radius::CONTROL))
                .bg(if join { p.done } else { alpha(p.accent, Fill::CHIP) })
                .text_color(if join { p.ink } else { p.text })
                .typed(TypeStyle::Callout, p)
                .cursor_pointer()
                .on_click(cx.listener(move |v, _, _, cx| if join { v.join(cx) } else { cx.emit(CallEvent::Close) }))
                .child(words)
        };
        div()
            .relative()
            .flex_1()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(pt(Space::S))
            .child(track(&self.rects, A_NOT_JOINED))
            .child(icon("phone").size(40.).color(p.dim))
            .child(div().typed(TypeStyle::Title2, p).font_weight(FontWeight::BOLD).child(NOT_JOINED_TITLE))
            .child(div().typed(TypeStyle::Callout, p).text_color(p.dim).child(NOT_JOINED_NOTE))
            .child(div().flex().gap(pt(Space::S)).child(action("call-close", "Close", false, cx)).child(action("call-join", "Join", true, cx)))
            .children(self.said.clone().map(|s| div().typed(TypeStyle::Caption, p).text_color(p.alert).child(s)))
            .into_any_element()
    }
}

impl Focusable for CallView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for CallView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        forget(&self.rects, A_ROOT..A_END);
        a11y::request(window, cx);
        let p = palette(cx).clone();
        let (look, feed) = Look::of(&self.board, &self.call);
        self.seen = (self.board.borrow().version(), feed.as_ref().map(|f| f.version()).unwrap_or(0), self.now());
        let root = div().id("call").relative().size_full().flex().flex_col().gap(pt(Space::M)).p(pt(Space::M)).track_focus(&self.focus).on_key_down(cx.listener(Self::on_key)).child(track(&self.rects, A_ROOT));
        // a panel a saved layout brought back, for a call this device didn't start or join here: no pane, no mic
        if !look.joined_here() && look.phase() != Phase::Ended {
            return root.child(self.not_joined_el(&p, cx));
        }
        let faces = look.faces();
        let size = face_size(faces.len());
        let face_els: Vec<AnyElement> = faces.iter().enumerate().map(|(i, f)| self.face_el(i, f, size, &p, cx)).collect();
        let note = self.said.clone().or_else(|| look.note());
        root.child(self.status_el(&look, &p))
            .child(
                div()
                    .id("call-faces")
                    .relative()
                    .flex()
                    .flex_wrap()
                    .justify_center()
                    .gap(pt(Space::M))
                    .child(track(&self.rects, A_FACES))
                    .children(face_els),
            )
            .child(div().h(pt(1.)).bg(p.edge))
            .child(div().flex().flex_1().min_h_0().gap(pt(Space::M)).child(self.captions_el(&look, &p)).children(self.shown_el(&look, &p).map(|s| div().w(pt(260.)).child(s))))
            .children(note.map(|n| div().relative().child(track(&self.rects, A_NOTE)).typed(TypeStyle::Caption, &p).text_color(p.dim).child(n)))
            .children(self.inviting.then(|| self.invite_el(&look, &p, cx)))
            .children(self.asking.clone().map(|(_, h)| self.ask_el(&h, &p, cx)))
            .child(self.controls_el(&look, &p, cx))
    }
}

impl Screen for CallView {
    fn rects(&self) -> Rects {
        self.rects.clone()
    }

    fn focus(&self, window: &Window, _cx: &App) -> Option<NodeId> {
        if !self.focus.is_focused(window) {
            return None;
        }
        let look = self.look();
        let at = self.picked.as_deref().and_then(|h| look.faces().iter().position(|f| f.handle == h));
        Some(NodeId(match at {
            Some(i) if i < FACES => A_FACE0 + i as u64,
            _ => A_ROOT,
        }))
    }

    fn fragment(&self, _cx: &App) -> Fragment {
        let rects = self.rects.borrow();
        let look = self.look();
        let mut nodes: Vec<(NodeId, Node)> = vec![];
        let put = |nodes: &mut Vec<(NodeId, Node)>, id: u64, mut n: Node| -> Option<NodeId> {
            let b = rects.get(&id)?;
            n.set_bounds(arect(*b));
            nodes.push((NodeId(id), n));
            Some(NodeId(id))
        };
        let label = |role: Role, label: String, author: &str| {
            let mut n = Node::new(role);
            n.set_label(label);
            n.set_author_id(author.to_string());
            n
        };
        let mut kids = vec![];
        if !look.joined_here() && look.phase() != Phase::Ended {
            let mut n = label(Role::Group, NOT_JOINED_TITLE.into(), "call-not-joined");
            n.set_description(NOT_JOINED_NOTE);
            kids.extend(put(&mut nodes, A_NOT_JOINED, n));
        } else {
            let (word, _) = look.status();
            kids.extend(put(&mut nodes, A_STATUS, label(Role::Label, format!("{word}, {}", look.line(self.now())), "call-status")));
            let faces = look.faces();
            let mut face_ids = vec![];
            for (i, f) in faces.iter().enumerate().take(FACES) {
                let mut words = f.name.clone();
                if f.speaking {
                    words.push_str(", speaking");
                }
                if f.hand {
                    words.push_str(", hand raised");
                }
                if f.muted {
                    words.push_str(", muted");
                }
                if let Some(b) = &f.busy {
                    words.push_str(&format!(", {}", b.words));
                }
                let id = if f.busy.is_some() { format!("call-busy-{}", f.handle) } else { format!("call-face-{}", f.handle) };
                let mut n = label(Role::Button, words, &id);
                n.set_selected(self.picked.as_deref() == Some(f.handle.as_str()));
                n.add_action(A11yAction::Click);
                face_ids.extend(put(&mut nodes, A_FACE0 + i as u64, n));
            }
            let mut fs = label(Role::Group, "Faces".into(), "call-faces");
            fs.set_children(face_ids);
            kids.extend(put(&mut nodes, A_FACES, fs));
            let caps = look.feed.as_ref().map(|f| f.room.captions().to_vec()).unwrap_or_default();
            let skip = caps.len().saturating_sub(CAPTIONS);
            let mut cap_ids = vec![];
            for (i, c) in caps.iter().skip(skip).enumerate() {
                cap_ids.extend(put(&mut nodes, A_CAPTION0 + i as u64, label(Role::Label, format!("{}: {}", look.name(&c.handle), c.text), &format!("call-caption-{}", c.id))));
            }
            let mut cs = label(Role::Group, if caps.is_empty() { NO_CAPTIONS.into() } else { "Captions".into() }, "call-captions");
            cs.set_children(cap_ids);
            kids.extend(put(&mut nodes, A_CAPTIONS, cs));
            let shown = look.feed.as_ref().map(|f| f.room.shown().to_vec()).unwrap_or_default();
            if !shown.is_empty() {
                let words: Vec<String> = shown.iter().rev().take(4).map(|s| format!("{}: {}", shown_by(&look, s), shown_words(s))).collect();
                kids.extend(put(&mut nodes, A_SHOWN, label(Role::Group, words.join("; "), "call-shown")));
            }
            if let Some(n) = self.said.clone().or_else(|| look.note()) {
                kids.extend(put(&mut nodes, A_NOTE, label(Role::Label, n, "call-note")));
            }
            for (i, c) in CONTROLS.iter().copied().enumerate() {
                if !c.shown(&look) {
                    continue;
                }
                let (words, _, id, _) = c.face(&look);
                let mut n = label(Role::Button, words.into(), id);
                if c.enabled(&look) {
                    n.add_action(A11yAction::Click);
                } else {
                    n.set_disabled();
                }
                kids.extend(put(&mut nodes, A_CONTROL0 + i as u64, n));
            }
            if self.inviting {
                kids.extend(put(&mut nodes, A_INVITE_LIST, label(Role::List, INVITE_TITLE.into(), "call-invite-list")));
            }
            if let Some((_, h)) = &self.asking {
                let mut n = label(Role::Dialog, force_title(h), "call-force-ask");
                n.set_description(FORCE_NOTE);
                kids.extend(put(&mut nodes, A_ASK, n));
            }
        }
        let mut root = Node::new(Role::Group);
        root.set_label("Call");
        root.set_author_id("call".to_string());
        root.set_children(kids);
        if let Some(b) = rects.get(&A_ROOT) {
            root.set_bounds(arect(*b));
        }
        nodes.push((NodeId(A_ROOT), root));
        Fragment { root: NodeId(A_ROOT), nodes, focus: None }
    }

    fn act(&mut self, req: &accesskit::ActionRequest, cx: &mut Context<Self>) -> bool {
        let id = req.target_node.0;
        if !(A_ROOT..A_END).contains(&id) {
            return false;
        }
        if req.action == A11yAction::Focus {
            return true;
        }
        if req.action != A11yAction::Click {
            return false;
        }
        if (A_CONTROL0..A_CONTROL0 + CONTROLS.len() as u64).contains(&id) {
            let c = CONTROLS[(id - A_CONTROL0) as usize];
            if !c.enabled(&self.look()) {
                return false;
            }
            match c {
                Control::Mute => self.mute(cx),
                Control::Hand => self.hand(cx),
                Control::Invite => self.invite(cx),
                Control::Leave => self.leave(cx),
                Control::End => self.end(cx),
            }
            return true;
        }
        if (A_FACE0..A_FACE0 + FACES as u64).contains(&id) {
            let faces = self.look().faces();
            let Some(f) = faces.get((id - A_FACE0) as usize) else { return false };
            self.picked = Some(f.handle.clone());
            cx.notify();
            return true;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use next_board::FixtureBoard;
    use next_board::calls_fixture::{BUSY_AGENT, LIVE_CALL};
    use serde_json::json;

    fn shared(b: FixtureBoard) -> SharedBoard {
        std::rc::Rc::new(std::cell::RefCell::new(b))
    }

    fn joined() -> SharedBoard {
        let b = shared(FixtureBoard::new());
        b.borrow_mut().join_call(LIVE_CALL).unwrap();
        b
    }

    #[test]
    fn a_call_not_joined_here_offers_join_and_shows_no_faces() {
        let b = shared(FixtureBoard::new());
        let (look, feed) = Look::of(&b, LIVE_CALL);
        assert!(!look.joined_here() && feed.is_none(), "no pane, no mic");
        assert_eq!(look.phase(), Phase::Live);
    }

    #[test]
    fn the_faces_are_whos_in_then_the_busy_agent_with_its_words() {
        let b = joined();
        let (look, _) = Look::of(&b, LIVE_CALL);
        let faces = look.faces();
        assert_eq!(faces.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["James Briggs", "Velocity", "You", "Vel29 Reply"]);
        let busy = faces.last().unwrap().busy.clone().unwrap();
        assert_eq!((busy.agent.as_str(), busy.words.as_str(), busy.forceable), (BUSY_AGENT, "Busy: finishing a run", true));
        assert_eq!(look.status(), ("Live", Dot::Green));
        assert!(look.line(next_board::unix_now()).ends_with(" · direct"), "{}", look.line(next_board::unix_now()));
        let (busy_rows, rest) = look.invitable();
        assert_eq!(busy_rows.len(), 1);
        assert_eq!(rest.iter().map(|m| m.handle.as_str()).collect::<Vec<_>>(), ["agentgone", "airlane", "vel23", "vel29-posts"], "agents not in nor asked, by handle");
    }

    #[test]
    fn your_mute_and_hand_show_on_your_face() {
        let b = joined();
        let feed = b.borrow().call_feed(LIVE_CALL).unwrap();
        feed.set_muted(true);
        feed.set_hand(true);
        let faces = Look::of(&b, LIVE_CALL).0.faces();
        let me = faces.iter().find(|f| f.me).unwrap();
        assert!(me.muted && me.hand);
        assert!(!faces.iter().any(|f| !f.me && f.muted), "only yours shows");
    }

    #[test]
    fn faces_go_round_with_the_arrows_and_f_finds_the_busy_one() {
        let b = joined();
        let faces = Look::of(&b, LIVE_CALL).0.faces();
        assert_eq!(next_face(&faces, None, true).as_deref(), Some("james-briggs"), "none picked: the first");
        assert_eq!(next_face(&faces, None, false).as_deref(), Some("vel29-reply"), "or the last");
        assert_eq!(next_face(&faces, Some("vel29-reply"), true).as_deref(), Some("james-briggs"), "round the end");
        assert_eq!(force_target(&faces, None).map(|f| f.handle.as_str()), Ok("vel29-reply"), "the only busy one");
        assert_eq!(force_target(&faces, Some("velocity")).map(|f| f.handle.clone()), Err("@velocity isn't busy".into()));
        b.borrow_mut().invite_to_call(&[BUSY_AGENT.into()], true).unwrap();
        let faces = Look::of(&b, LIVE_CALL).0.faces();
        let busy = faces.iter().find(|f| f.busy.is_some()).unwrap();
        assert_eq!(busy.busy.as_ref().map(|b| b.words.as_str()), Some("Stopping its run to join"));
        assert_eq!(force_target(&faces, Some("vel29-reply")).map(|f| f.handle.clone()), Err("@vel29-reply is on its way in".into()));
        assert_eq!(force_target(&faces, None).map(|f| f.handle.clone()), Err("Nobody here is busy".into()));
        assert_eq!(next_face(&[], None, true), None);
    }

    #[test]
    fn the_note_says_how_it_ended_and_close_is_all_that_stays() {
        let b = joined();
        b.borrow_mut().end_call().unwrap();
        let (look, _) = Look::of(&b, LIVE_CALL);
        assert_eq!(look.phase(), Phase::Ended);
        assert_eq!(look.status(), ("Ended", Dot::Grey));
        let shown: Vec<Control> = CONTROLS.iter().copied().filter(|c| c.shown(&look)).collect();
        assert_eq!(shown, [Control::Leave]);
        assert_eq!(Control::Leave.face(&look).0, "Close");
    }

    #[test]
    fn what_is_shown_says_who_showed_it_and_its_words() {
        let b = joined();
        let (look, _) = Look::of(&b, LIVE_CALL);
        let s = look.feed.as_ref().unwrap().room.shown()[0].clone();
        assert_eq!((shown_by(&look, &s), shown_words(&s)), ("Velocity is showing".into(), "**Round-u** eef859fc · 1612 pass, 0 fail".into()));
        let chart = Shown { handle: Some("james".into()), block: json!({"id": "b", "chart": {}}).as_object().unwrap().clone() };
        assert_eq!((shown_by(&look, &chart), shown_words(&chart)), ("You showed".into(), "A chart".into()));
        assert_eq!(initials("James Briggs"), "JB");
        assert_eq!(initials("@vel29-reply"), "VR");
        assert_eq!(force_title("loupe"), "Stop @loupe's run and bring it into the call?");
    }
}
